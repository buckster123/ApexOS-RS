//! Native `AstroView` (`🔭`, `U7`, `AppKind::Astro`, ordinal `23`, slug `"astro"`):
//! KMS-safe Cosmic Discovery & Nordic Space-Weather Deck:
//! - Fennoscandian INTERMAGNET magnetometer selector (`ABK` Abisko, `SOD` Sodankylä,
//!   `NUR` Nurmijärvi 60.5°N Oslo-band, `LER` Lerwick 60.1°N Oslo-band)
//! - Substorm onset detector (`|dB/dt| >= 50 nT/min`, `Kp >= 5.0`, or `SpaceWeatherAlertLevel`)
//! - Off-thread `SharedPixelBuffer<Rgba8Pixel>` FITS/ZTF/DESI sky-plate triplet viewer (`CHARTER.md` `D9`)
//! - 1-click NOAA Space Weather, Morning Digest, NASA DSN, and Kongsberg (`IU.KONO`) FDSN seismology triggers.

use std::sync::Arc;

use serde_json::Value;

use crate::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct ParsedAstroSnapshot {
    pub(crate) hud_online: bool,
    pub(crate) station: String,
    pub(crate) aurora_alert: bool,
    pub(crate) aurora_banner: String,
    pub(crate) mag_dbdt_label: String,
    pub(crate) kp_label: String,
    pub(crate) bz_label: String,
    pub(crate) wind_label: String,
    pub(crate) weather_summary: String,
    pub(crate) plate_name: String,
    pub(crate) plate_title: String,
    pub(crate) dsn_line: String,
    pub(crate) seismo_line: String,
    pub(crate) digest_line: String,
}

fn unwrap_aux_data(v: &Value) -> &Value {
    let inner = v.get("data").unwrap_or(v);
    inner.get("report").unwrap_or(inner)
}

fn aux_summary_or_empty(v: &Value) -> Option<String> {
    v.get("summary")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| trunc_chars(s, 220))
}

/// Pure `Send` parser for `/api/astro/state` (handles both Desktop `astro-hud :7420/state`
/// and headless/kiosk `astro-mcp` `AuxResponse` envelopes).
pub(crate) fn parse_astro_state_snapshot(doc: &Value) -> ParsedAstroSnapshot {
    let hud_online = doc["hud_online"].as_bool().unwrap_or(false);
    let station = match doc["station"]
        .as_str()
        .unwrap_or("ABK")
        .trim()
        .to_ascii_uppercase()
        .as_str()
    {
        "SOD" => "SOD".to_string(),
        "NUR" => "NUR".to_string(),
        "LER" => "LER".to_string(),
        _ => "ABK".to_string(),
    };

    let mut aurora_alert = false;
    let mut aurora_banner = doc["banner"]
        .as_str()
        .or_else(|| doc["banner"]["text"].as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let mut mag_dbdt_label = "— nT/min".to_string();
    let mut kp_label = "Kp —".to_string();
    let mut bz_label = "IMF Bz — nT".to_string();
    let mut wind_label = "Solar Wind — km/s".to_string();
    let mut weather_summary =
        "Tap ⟳ SPACE WX to poll NOAA SWPC + Nordic INTERMAGNET magnetometers.".to_string();

    let sw_raw = &doc["space_weather"];
    if !sw_raw.is_null() {
        let sw = unwrap_aux_data(sw_raw);
        let mag = sw.get("magnetometer").unwrap_or(sw);
        let dbdt_opt = mag["latest_db_dt_nt_min"]
            .as_f64()
            .or_else(|| mag["max_abs_db_dt_60m_nt_min"].as_f64())
            .or_else(|| sw["db_dt_nt_min"].as_f64());
        let max_dbdt = mag["max_abs_db_dt_60m_nt_min"]
            .as_f64()
            .or_else(|| dbdt_opt.map(f64::abs))
            .unwrap_or(0.0);
        if let Some(dbdt) = dbdt_opt {
            mag_dbdt_label = format!("{:.1} nT/min", dbdt.abs());
        }

        let kp_opt = sw["latest_kp"]["kp"].as_f64().or_else(|| sw["kp"].as_f64());
        if let Some(kp) = kp_opt {
            kp_label = format!("Kp {kp:.1}");
        }

        let bz_opt = sw["latest_mag"]["bz_gsm_nt"]
            .as_f64()
            .or_else(|| sw["bz_gsm_nt"].as_f64())
            .or_else(|| sw["imf_bz"].as_f64());
        if let Some(bz) = bz_opt {
            bz_label = format!("{bz:+.1} nT");
        }

        let wind_opt = sw["latest_plasma"]["speed_kms"]
            .as_f64()
            .or_else(|| sw["speed_kms"].as_f64());
        if let Some(spd) = wind_opt {
            wind_label = format!("{spd:.0} km/s");
        }

        let level = sw["alert_level"].as_str().unwrap_or("quiet");
        let kiosk_rec = sw["kiosk_alert_recommended"].as_bool().unwrap_or(false);
        if kiosk_rec
            || matches!(
                level,
                "aurora_watch" | "substorm_alert" | "severe_geomagnetic_storm"
            )
            || max_dbdt >= 50.0
            || kp_opt.unwrap_or(0.0) >= 5.0
        {
            aurora_alert = true;
            if aurora_banner.is_empty() {
                aurora_banner = format!(
                    "NORDIC AURORA / SUBSTORM ALERT ({station}) · level={} · |dB/dt|={} · {}",
                    level.replace('_', " "),
                    mag_dbdt_label,
                    kp_label
                );
            }
        }

        if let Some(sum) = aux_summary_or_empty(sw_raw) {
            weather_summary = sum;
        } else {
            let st_name = mag["station_name"].as_str().unwrap_or(&station);
            let flags = sw["flags"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", ")
                })
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "nominal L1 + ground field".to_string());
            weather_summary = format!(
                "Station {st_name} · alert={} · {flags}",
                level.replace('_', " ")
            );
        }
    }

    let dsn_line = if !doc["dsn"].is_null() {
        aux_summary_or_empty(&doc["dsn"])
            .or_else(|| doc["dsn"].as_str().map(|s| trunc_chars(s, 200)))
            .unwrap_or_else(|| "NASA DSN telemetry synced".to_string())
    } else {
        "NASA DSN: tap 📡 DSN for live deep-space dish telemetry".to_string()
    };

    let seismo_line = if !doc["seismo"].is_null() {
        aux_summary_or_empty(&doc["seismo"])
            .or_else(|| doc["seismo"].as_str().map(|s| trunc_chars(s, 200)))
            .unwrap_or_else(|| "FDSN Kongsberg (IU.KONO) waveform synced".to_string())
    } else {
        "FDSN Kongsberg (IU.KONO): tap 🌋 SEISMO for Nordic waveform RMS".to_string()
    };

    let digest_line = if !doc["digest"].is_null() {
        aux_summary_or_empty(&doc["digest"])
            .or_else(|| doc["digest"].as_str().map(|s| trunc_chars(s, 220)))
            .unwrap_or_default()
    } else {
        String::new()
    };

    let plate_name = doc["plate_name"].as_str().unwrap_or("").trim().to_string();
    let plate_title_raw = doc["plate_title"].as_str().unwrap_or("").trim();
    let plate_title = if !plate_title_raw.is_empty() {
        plate_title_raw.to_string()
    } else if !plate_name.is_empty() {
        plate_name.clone()
    } else {
        "No sky-plate triplet rendered yet".to_string()
    };

    ParsedAstroSnapshot {
        hud_online,
        station,
        aurora_alert,
        aurora_banner,
        mag_dbdt_label,
        kp_label,
        bz_label,
        wind_label,
        weather_summary,
        plate_name,
        plate_title,
        dsn_line,
        seismo_line,
        digest_line,
    }
}

/// Decode sky-plate PNG bytes OFF the Slint UI thread into a `Send`
/// `slint::SharedPixelBuffer<slint::Rgba8Pixel>` (`CHARTER.md` `D9`, `H-22`).
pub(crate) fn decode_astro_plate_rgba(
    bytes: &[u8],
) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    Some(slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(rgba.as_raw(), w, h))
}

/// Detect an `astro_*` MCP `Event::ToolResult` for WS follow-along auto-reveal (`U7`).
pub(crate) fn astro_follow_along_detected(tool_name: &str) -> bool {
    tool_name.starts_with("astro_")
}

pub(crate) fn apply_astro_follow_along(ui: &AppWindow) {
    WINDOWS.with(|w| {
        if let Some(model) = w.borrow(UiThread::current()).as_ref() {
            if wm_index_by_kind(model, AppKind::Astro).is_none() {
                agent_open_window(ui, model, AppKind::Astro, false);
            }
        }
    });
    ui.global::<AstroBridge>().invoke_refresh();
}

async fn refresh_astro_snapshot(
    client: Arc<reqwest::Client>,
    base: String,
    uw: slint::Weak<AppWindow>,
) {
    let Ok(resp) = client
        .get(format!("{base}/api/astro/state"))
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await
    else {
        return;
    };
    let Ok(doc) = resp.json::<Value>().await else {
        return;
    };
    if doc["ok"].as_bool() != Some(true) {
        return;
    }
    let snap = parse_astro_state_snapshot(&doc);
    let plate_buf = if !snap.plate_name.is_empty() {
        let plate_url = format!(
            "{base}/api/astro/plate?name={}",
            percent_encode_component(&snap.plate_name)
        );
        match client
            .get(plate_url)
            .timeout(std::time::Duration::from_secs(6))
            .send()
            .await
        {
            Ok(r) if r.status().is_success() => r
                .bytes()
                .await
                .ok()
                .and_then(|b| decode_astro_plate_rgba(&b)),
            _ => None,
        }
    } else {
        None
    };

    slint::invoke_from_event_loop(move || {
        let Some(ui) = uw.upgrade() else { return };
        let ab = ui.global::<AstroBridge>();
        ab.set_hud_online(snap.hud_online);
        ab.set_station(snap.station.into());
        ab.set_aurora_alert(snap.aurora_alert);
        ab.set_aurora_banner(snap.aurora_banner.into());
        ab.set_mag_dbdt_label(snap.mag_dbdt_label.into());
        ab.set_kp_label(snap.kp_label.into());
        ab.set_bz_label(snap.bz_label.into());
        ab.set_wind_label(snap.wind_label.into());
        ab.set_weather_summary(snap.weather_summary.into());
        ab.set_plate_title(snap.plate_title.into());
        ab.set_dsn_line(snap.dsn_line.into());
        ab.set_seismo_line(snap.seismo_line.into());
        ab.set_digest_line(snap.digest_line.into());
        if let Some(buf) = plate_buf {
            ab.set_sky_plate(slint::Image::from_rgba8(buf));
            ab.set_has_plate(true);
        } else {
            ab.set_has_plate(false);
        }
    })
    .ok();
}

pub(crate) fn wire_astro(ui: &AppWindow, shared: &SharedCtx) {
    // 1. Refresh `/api/astro/state` + sky plate
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        ui.global::<AstroBridge>().on_refresh(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                refresh_astro_snapshot(client, base, uw2).await;
            });
        });
    }

    // 2. Switch Fennoscandian INTERMAGNET station (`ABK` / `SOD` / `NUR` / `LER`)
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        ui.global::<AstroBridge>().on_select_station(move |st| {
            let st_s = st.trim().to_ascii_uppercase();
            if let Some(ui_now) = uw.upgrade() {
                ui_now
                    .global::<AstroBridge>()
                    .set_station(st_s.clone().into());
                ui_now.global::<AstroBridge>().set_busy(true);
            }
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let _ = post_json_checked(
                    &client,
                    format!("{base}/api/astro/action"),
                    serde_json::json!({ "action": "set_station", "station": st_s }),
                )
                .await;
                let _ = post_json_checked(
                    &client,
                    format!("{base}/api/astro/action"),
                    serde_json::json!({ "action": "space_weather", "station": st_s }),
                )
                .await;
                refresh_astro_snapshot(Arc::clone(&client), base, uw2.clone()).await;
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        ui.global::<AstroBridge>().set_busy(false);
                    }
                })
                .ok();
            });
        });
    }

    // 3. Run 1-click cosmic telemetry action (`space_weather` | `morning_digest` | `spacecraft_dsn` | `seismo`)
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        ui.global::<AstroBridge>().on_run_action(move |action| {
            let act_s = action.trim().to_string();
            if act_s.is_empty() {
                return;
            }
            let station = uw
                .upgrade()
                .map(|ui| ui.global::<AstroBridge>().get_station().to_string())
                .unwrap_or_else(|| "ABK".to_string());
            if let Some(ui_now) = uw.upgrade() {
                ui_now.global::<AstroBridge>().set_busy(true);
            }
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let res = post_json_checked(
                    &client,
                    format!("{base}/api/astro/action"),
                    serde_json::json!({ "action": act_s, "station": station }),
                )
                .await;
                refresh_astro_snapshot(Arc::clone(&client), base, uw2.clone()).await;
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        ui.global::<AstroBridge>().set_busy(false);
                    }
                    if let Err(e) = res {
                        notify(ToastKind::Warn, format!("ApexAstro action: {e}"));
                    }
                })
                .ok();
            });
        });
    }

    // 4. Open Desktop `astro-hud` bridge (`:7420`, `H-21` token-scrubbed)
    {
        let host = web_host(&shared.http_base);
        ui.global::<AstroBridge>().on_open_hud_browser(move || {
            let url = format!("http://{host}:7420/state");
            let is_desktop = std::env::var_os("DISPLAY").is_some()
                || std::env::var_os("WAYLAND_DISPLAY").is_some();
            if is_desktop {
                let mut cmd = std::process::Command::new("xdg-open");
                cmd.env_remove("AGENTD_TOKEN")
                    .env_remove("CEREBRO_API_TOKEN")
                    .env_remove("IMAGINARIUM_TOKEN")
                    .arg(&url)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                let _ = cmd.spawn();
            }
            notify(ToastKind::Info, format!("🔭 Astro HUD bridge: {url}"));
        });
    }
}
