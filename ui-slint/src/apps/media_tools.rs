//! Audio Editor (`🎛`) waveform/processor and Sonus (`🎵`) track browser.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use slint::Model;

use crate::*;

thread_local! {
    pub(crate) static AUDIO_FILES: UiCell<Option<Rc<slint::VecModel<AudioFileItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static WAVEFORM: UiCell<Option<Rc<slint::VecModel<f32>>>> =
        const { UiCell::new(None) };
    pub(crate) static SONUS_FILES: UiCell<Option<Rc<slint::VecModel<SonusFileItem>>>> =
        const { UiCell::new(None) };
}
pub(crate) fn replace_audio_files(items: Vec<AudioFileItem>) {
    AUDIO_FILES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for item in items {
                model.push(item);
            }
        }
    });
}

pub(crate) fn replace_waveform(samples: Vec<f32>) {
    WAVEFORM.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for s in samples {
                model.push(s);
            }
        }
    });
}

pub(crate) fn replace_sonus_files(items: Vec<SonusFileItem>) {
    SONUS_FILES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for item in items {
                model.push(item);
            }
        }
    });
}

pub(crate) async fn fetch_audio_files(
    client: &reqwest::Client,
    base_url: &str,
) -> Vec<AudioFileItem> {
    let body = json_get(client, format!("{base_url}/api/audio/files")).await;
    body["files"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|f| AudioFileItem {
            path: f["path"].as_str().unwrap_or("").into(),
            name: f["name"].as_str().unwrap_or("").into(),
            size_label: human_size(f["size"].as_u64().unwrap_or(0)).into(),
        })
        .collect()
}

// POST /api/audio/waveform → (normalised 0..1 envelope, duration label).
pub(crate) async fn fetch_waveform(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
) -> (Vec<f32>, String) {
    let resp = client
        .post(format!("{base_url}/api/audio/waveform"))
        .json(&serde_json::json!({"path": path, "samples": 240}))
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await;
    let body: Value = match resp {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    let raw: Vec<f32> = body["samples"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|v| v.as_f64().unwrap_or(0.0) as f32)
        .collect();
    // Normalise to the peak so quiet tracks still fill the view.
    let peak = raw.iter().cloned().fold(0.0f32, f32::max).max(1e-6);
    let norm: Vec<f32> = raw.iter().map(|s| (s / peak).clamp(0.0, 1.0)).collect();
    let dur = body["duration_s"].as_f64().unwrap_or(0.0);
    let dur_label = if dur > 0.0 {
        format!("{}:{:02}", (dur as u64) / 60, (dur as u64) % 60)
    } else {
        String::new()
    };
    (norm, dur_label)
}

// POST /api/audio/analyze → one-line loudness summary.
pub(crate) async fn fetch_audio_stats(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
) -> String {
    let resp = client
        .post(format!("{base_url}/api/audio/analyze"))
        .json(&serde_json::json!({"path": path}))
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await;
    let body: Value = match resp {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    if !body["error"].is_null() {
        return format!("analyze failed: {}", body["error"].as_str().unwrap_or("?"));
    }
    let fmt = body["format"].as_str().unwrap_or("?");
    let sr = body["sample_rate"].as_u64().unwrap_or(0);
    let ch = body["channels"].as_u64().unwrap_or(0);
    let lufs = body["lufs_integrated"].as_f64().unwrap_or(-99.0);
    let peak = body["peak_db"].as_f64().unwrap_or(-99.0);
    let rms = body["rms_db"].as_f64().unwrap_or(-99.0);
    let clip = body["has_clipping"].as_bool().unwrap_or(false);
    format!(
        "{fmt} · {} kHz · {}ch    LUFS {lufs:.1} · peak {peak:.1} dB · RMS {rms:.1} dB{}",
        sr / 1000,
        ch,
        if clip { " · ⚠ clipping" } else { "" },
    )
}

// Map a one-click op name to the /api/audio/process ops array.
pub(crate) fn audio_op_chain(op: &str) -> Vec<Value> {
    match op {
        "normalize" => vec![serde_json::json!({"type": "normalize"})],
        "trim_silence" => vec![serde_json::json!({"type": "trim_silence"})],
        "peak_limit" => vec![serde_json::json!({"type": "peak_limit"})],
        // Composite "clean": strip silence, normalise loudness, then limit peaks.
        "clean" => vec![
            serde_json::json!({"type": "trim_silence"}),
            serde_json::json!({"type": "normalize"}),
            serde_json::json!({"type": "peak_limit"}),
        ],
        _ => Vec::new(),
    }
}

// GET /api/sonus/files → SonusFileItem list (bare JSON array).
pub(crate) async fn fetch_sonus_files(
    client: &reqwest::Client,
    base_url: &str,
) -> Vec<SonusFileItem> {
    let body = json_get(client, format!("{base_url}/api/sonus/files")).await;
    body.as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|f| SonusFileItem {
            name: f["name"].as_str().unwrap_or("").into(),
            size_label: human_size(f["size"].as_u64().unwrap_or(0)).into(),
        })
        .collect()
}

pub(crate) fn wire_audio_and_sonus(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    // ── Audio Editor (🎛️) — list / select (waveform+analyze) / process ─────────
    let rt_h_audio = rt.clone();
    let client_audio = Arc::clone(&http_client);
    let base_audio = http_base.clone();
    ui.on_refresh_audio(move || {
        let client = Arc::clone(&client_audio);
        let base = base_audio.clone();
        rt_h_audio.spawn(async move {
            let items = fetch_audio_files(&client, &base).await;
            slint::invoke_from_event_loop(move || replace_audio_files(items)).ok();
        });
    });

    let rt_h_asel = rt.clone();
    let client_asel = Arc::clone(&http_client);
    let base_asel = http_base.clone();
    let ui_weak_asel = ui.as_weak();
    ui.on_select_audio(move |path, name| {
        let client = Arc::clone(&client_asel);
        let base = base_asel.clone();
        let ui_w = ui_weak_asel.clone();
        let p = path.to_string();
        // Immediate UI feedback: set selection, clear stale waveform, mark busy.
        if let Some(ui) = ui_w.upgrade() {
            ui.set_audio_selected_path(path.clone());
            ui.set_audio_selected_name(name.clone());
            ui.set_audio_stats("".into());
            ui.set_audio_duration("".into());
            ui.set_audio_busy(true);
        }
        replace_waveform(Vec::new());
        rt_h_asel.spawn(async move {
            let (samples, dur) = fetch_waveform(&client, &base, &p).await;
            let stats = fetch_audio_stats(&client, &base, &p).await;
            slint::invoke_from_event_loop(move || {
                replace_waveform(samples);
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_audio_duration(dur.into());
                    ui.set_audio_stats(stats.into());
                    ui.set_audio_busy(false);
                }
            })
            .ok();
        });
    });

    let rt_h_aproc = rt.clone();
    let client_aproc = Arc::clone(&http_client);
    let base_aproc = http_base.clone();
    let ui_weak_aproc = ui.as_weak();
    ui.on_process_audio(move |path, op| {
        let ops = audio_op_chain(&op);
        if ops.is_empty() {
            return;
        }
        let client = Arc::clone(&client_aproc);
        let base = base_aproc.clone();
        let ui_w = ui_weak_aproc.clone();
        let p = path.to_string();
        if let Some(ui) = ui_w.upgrade() {
            ui.set_audio_busy(true);
        }
        rt_h_aproc.spawn(async move {
            let resp = client
                .post(format!("{base}/api/audio/process"))
                .json(&serde_json::json!({"path": p, "ops": ops}))
                .timeout(std::time::Duration::from_secs(120))
                .send()
                .await;
            let body: Value = match resp {
                Ok(r) => r.json().await.unwrap_or(Value::Null),
                Err(_) => Value::Null,
            };
            let ok = body["output_path"].as_str().is_some();
            if ok {
                notify(ToastKind::Success, "Audio processed → _edit file");
            } else {
                notify(ToastKind::Error, "Audio processing failed");
            }
            // Re-scan so the new _edit file appears in the list.
            let items = fetch_audio_files(&client, &base).await;
            slint::invoke_from_event_loop(move || {
                replace_audio_files(items);
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_audio_busy(false);
                }
            })
            .ok();
        });
    });

    // ── Sonus player (🎵) — list / play (server-side) / stop ───────────────────
    let rt_h_son = rt.clone();
    let client_son = Arc::clone(&http_client);
    let base_son = http_base.clone();
    ui.on_refresh_sonus(move || {
        let client = Arc::clone(&client_son);
        let base = base_son.clone();
        rt_h_son.spawn(async move {
            let items = fetch_sonus_files(&client, &base).await;
            slint::invoke_from_event_loop(move || replace_sonus_files(items)).ok();
        });
    });

    let rt_h_splay = rt.clone();
    let client_splay = Arc::clone(&http_client);
    let base_splay = http_base.clone();
    let ui_weak_splay = ui.as_weak();
    ui.on_play_sonus(move |name| {
        let client = Arc::clone(&client_splay);
        let base = base_splay.clone();
        let ui_w = ui_weak_splay.clone();
        let n = name.to_string();
        // Optimistic now-playing; cleared if the server rejects it.
        if let Some(ui) = ui_w.upgrade() {
            ui.set_sonus_now_playing(name.clone());
        }
        rt_h_splay.spawn(async move {
            let ok = client
                .post(format!("{base}/api/sonus/play"))
                .json(&serde_json::json!({"name": n}))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if !ok {
                notify(ToastKind::Error, "Playback failed (ffplay/track missing?)");
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_w.upgrade() {
                        ui.set_sonus_now_playing("".into());
                    }
                })
                .ok();
            }
        });
    });

    let rt_h_sstop = rt.clone();
    let client_sstop = Arc::clone(&http_client);
    let base_sstop = http_base.clone();
    let ui_weak_sstop = ui.as_weak();
    ui.on_stop_sonus(move || {
        let client = Arc::clone(&client_sstop);
        let base = base_sstop.clone();
        let ui_w = ui_weak_sstop.clone();
        if let Some(ui) = ui_w.upgrade() {
            ui.set_sonus_now_playing("".into());
        }
        rt_h_sstop.spawn(async move {
            let _ = client
                .post(format!("{base}/api/sonus/stop"))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await;
        });
    });
}
