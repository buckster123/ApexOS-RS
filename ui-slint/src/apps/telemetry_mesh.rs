//! System Dashboard, MLX90640 Thermal Heatmap, Event Log, Colony Mesh/Inbox, and Inference views.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use slint::Model;

use crate::*;

thread_local! {
    pub(crate) static EVENTS: UiCell<Option<Rc<slint::VecModel<EventLogItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static MESH: UiCell<Option<Rc<slint::VecModel<MeshNode>>>> =
        const { UiCell::new(None) };
    pub(crate) static INBOX: UiCell<Option<Rc<slint::VecModel<InboxThread>>>> =
        const { UiCell::new(None) };
    pub(crate) static INFER_MODELS: UiCell<Option<Rc<slint::VecModel<ModelItem>>>> =
        const { UiCell::new(None) };
}
pub(crate) fn replace_events(items: Vec<EventLogItem>) {
    EVENTS.with(|e| {
        if let Some(model) = e.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for item in items {
                model.push(item);
            }
        }
    });
}

pub(crate) fn replace_mesh(items: Vec<MeshNode>) {
    MESH.with(|m| {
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

// ── Mesh INBOX (per-peer a2a threads) ───────────────────────────────────────────
// Event-driven (the `mesh_message` stream), not HTTP-polled like the roster. The
// unread counts are UI-session-scoped (the messages themselves persist in each
// peer's thread JSONL — only the "since you last looked" count is ephemeral).

/// Epoch seconds (UI-side wall clock) for relative inbox timestamps.
pub(crate) fn now_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// "just now" / "5m ago" / "3h ago" / "2d ago" from a seconds delta.
pub(crate) fn ago_label(delta: i64) -> String {
    let d = delta.max(0);
    if d < 45 {
        "just now".into()
    } else if d < 5_400 {
        format!("{}m ago", (d + 30) / 60)
    } else if d < 86_400 {
        format!("{}h ago", (d + 1_800) / 3_600)
    } else {
        format!("{}d ago", d / 86_400)
    }
}

/// Total unread across inbox threads → the Mesh badge (header pill + start menu).
/// Slint thread only.
pub(crate) fn inbox_refresh_badge() {
    let total: i32 = INBOX.with(|m| {
        m.borrow(UiThread::current())
            .as_ref()
            .map(|model| {
                (0..model.row_count())
                    .filter_map(|i| model.row_data(i))
                    .map(|t| t.unread)
                    .sum()
            })
            .unwrap_or(0)
    });
    UI_WEAK.with(|u| {
        if let Some(ui) = u
            .borrow(UiThread::current())
            .as_ref()
            .and_then(|w| w.upgrade())
        {
            ui.set_mesh_unread(total);
        }
    });
}

/// A mesh a2a message from `from` (its thread = `session`) arrived: bump that
/// peer's unread, refresh preview/time, float it to the top. Marshals onto the
/// Slint thread (called from the WS receive task).
pub(crate) fn inbox_upsert(from: String, session: String, preview: String) {
    slint::invoke_from_event_loop(move || {
        INBOX.with(|m| {
            if let Some(model) = m.borrow(UiThread::current()).as_ref() {
                let existing = (0..model.row_count()).find(|&i| {
                    model
                        .row_data(i)
                        .map(|t| t.node_id.as_str() == from)
                        .unwrap_or(false)
                });
                let prior_unread = existing
                    .and_then(|i| model.row_data(i))
                    .map(|t| t.unread)
                    .unwrap_or(0);
                if let Some(i) = existing {
                    model.remove(i);
                }
                model.insert(
                    0,
                    InboxThread {
                        node_id: from.as_str().into(),
                        preview: preview.as_str().into(),
                        unread: prior_unread + 1,
                        last_seen: ago_label(0).into(),
                        last_ts: now_secs() as i32,
                        session: session.into(),
                    },
                );
            }
        });
        inbox_refresh_badge();
    })
    .ok();
}

/// User opened the thread for `session` → clear that peer's unread. Slint thread.
pub(crate) fn inbox_clear_session(session: &str) {
    INBOX.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            for i in 0..model.row_count() {
                if let Some(mut t) = model.row_data(i) {
                    if t.session.as_str() == session && t.unread != 0 {
                        t.unread = 0;
                        model.set_row_data(i, t);
                    }
                }
            }
        }
    });
    inbox_refresh_badge();
}

/// Re-stamp every thread's relative-time label (called on the 1 s clock tick).
/// Only writes a row when its label actually changes, so most ticks are no-ops.
pub(crate) fn inbox_restamp() {
    INBOX.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            let now = now_secs();
            for i in 0..model.row_count() {
                if let Some(mut t) = model.row_data(i) {
                    let lbl = ago_label(now - t.last_ts as i64);
                    if t.last_seen.as_str() != lbl.as_str() {
                        t.last_seen = lbl.into();
                        model.set_row_data(i, t);
                    }
                }
            }
        }
    });
}

pub(crate) fn replace_infer_models(items: Vec<ModelItem>) {
    INFER_MODELS.with(|m| {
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

// ── SysStats helpers ──────────────────────────────────────────────────────────

pub(crate) fn empty_sys_stats() -> SysStats {
    SysStats {
        cpu_pct: 0.0,
        ram_pct: 0.0,
        disk_pct: 0.0,
        iaq_score: 0.0,
        iaq_label: "—".into(),
        temp_c: 0.0,
        humidity_pct: 0.0,
        online: false,
        thermal_min_c: 0.0,
        thermal_max_c: 0.0,
        thermal_mean_c: 0.0,
        thermal_active: false,
    }
}

pub(crate) fn iaq_label(score: f32) -> &'static str {
    match score as u32 {
        0..=50 => "Good",
        51..=100 => "Moderate",
        101..=150 => "Unhealthy (Sensitive)",
        151..=200 => "Unhealthy",
        201..=300 => "Very Unhealthy",
        _ => "Hazardous",
    }
}

pub(crate) async fn fetch_sys_stats(
    client: &reqwest::Client,
    base_url: &str,
) -> Option<(f32, f32, f32)> {
    // One command: mem_pct on line 1, disk_pct on line 2, nproc on line 3, load_1m on line 4
    let cmd = concat!(
        "awk '/^MemTotal/{t=$2}/^MemAvailable/{a=$2}END{printf \"%.0f\\n\",100*(t-a)/t}' /proc/meminfo",
        " && df / | awk 'NR==2{gsub(/%/,\"\",$5);print $5}'",
        " && nproc",
        " && awk '{print $1}' /proc/loadavg",
    );
    let resp = client
        .post(format!("{base_url}/api/run"))
        .json(&serde_json::json!({"command": cmd}))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
        .ok()?;
    let body: Value = resp.json().await.ok()?;
    if body["ok"].as_bool() != Some(true) {
        return None;
    }
    let stdout = body["stdout"].as_str()?;
    let lines: Vec<&str> = stdout.lines().collect();
    let ram_pct: f32 = lines.first()?.trim().parse().ok()?;
    let disk_pct: f32 = lines.get(1)?.trim().parse().ok()?;
    let nproc: f32 = lines.get(2)?.trim().parse::<f32>().ok()?.max(1.0);
    let loadavg: f32 = lines.get(3)?.trim().parse().ok()?;
    let cpu_pct = (loadavg / nproc * 100.0).min(100.0);
    Some((cpu_pct, ram_pct, disk_pct))
}

// ── Thermal heatmap (MLX90640) ──────────────────────────────────────────────

/// Ironbow thermal palette: black → purple → magenta → red → orange → yellow →
/// white, piecewise-linear over the stops below.
pub(crate) fn ironbow(t: f32) -> (u8, u8, u8) {
    const STOPS: [(f32, f32, f32, f32); 7] = [
        (0.00, 0.0, 0.0, 0.0),
        (0.15, 40.0, 0.0, 80.0),
        (0.35, 140.0, 0.0, 120.0),
        (0.55, 220.0, 40.0, 40.0),
        (0.75, 255.0, 140.0, 0.0),
        (0.90, 255.0, 230.0, 60.0),
        (1.00, 255.0, 255.0, 255.0),
    ];
    let t = t.clamp(0.0, 1.0);
    for w in STOPS.windows(2) {
        let (t0, r0, g0, b0) = w[0];
        let (t1, r1, g1, b1) = w[1];
        if t <= t1 {
            let f = if (t1 - t0).abs() < 1e-6 {
                0.0
            } else {
                (t - t0) / (t1 - t0)
            };
            return (
                (r0 + (r1 - r0) * f) as u8,
                (g0 + (g1 - g0) * f) as u8,
                (b0 + (b1 - b0) * f) as u8,
            );
        }
    }
    (255, 255, 255)
}

/// Build a 32×24 ironbow image from an MLX90640 frame (≥768 °C floats, row-major),
/// auto-ranged min→max. None if the frame is too short.
pub(crate) fn build_thermal_image(frame: &[f32]) -> Option<slint::Image> {
    const W: usize = 32;
    const H: usize = 24;
    if frame.len() < W * H {
        return None;
    }
    let (min, max) = frame
        .iter()
        .take(W * H)
        .fold((f32::MAX, f32::MIN), |(lo, hi), &v| (lo.min(v), hi.max(v)));
    let range = (max - min).max(0.1);
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(W as u32, H as u32);
    let px = buf.make_mut_slice();
    for (i, &v) in frame.iter().take(W * H).enumerate() {
        let (r, g, b) = ironbow((v - min) / range);
        px[i] = slint::Rgba8Pixel { r, g, b, a: 255 };
    }
    Some(slint::Image::from_rgba8(buf))
}

/// GET /api/thermal/frame → the SensorHead's raw MLX90640 grid (768 °C floats).
/// None on any non-sensor node / dashboard-down (the endpoint 503s with an empty frame).
pub(crate) async fn fetch_thermal_frame(
    client: &reqwest::Client,
    base_url: &str,
) -> Option<Vec<f32>> {
    let resp = client
        .get(format!("{base_url}/api/thermal/frame"))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    let arr = body["frame"].as_array()?;
    if arr.is_empty() {
        return None;
    }
    Some(
        arr.iter()
            .map(|v| v.as_f64().unwrap_or(0.0) as f32)
            .collect(),
    )
}

// ── Tier-A parity app fetchers ──────────────────────────────────────────────

pub(crate) fn event_accent(ty: &str) -> slint::Color {
    let hex: u32 = match ty {
        t if t.contains("error") || t.contains("denied") || t.contains("reject") => 0xef4444,
        "tool_requested" | "approval_pending" => 0xeab308,
        "tool_result" => 0x39ff14,
        "wake_triggered" => 0x00d4ff,
        "sensor_reading" | "thermal_frame" => 0x6c8aff,
        _ => 0x8b93a7,
    };
    slint::Color::from_rgb_u8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

// One-line detail from an event's notable fields; falls back to compacting the
// top-level scalar fields so unknown event shapes still read sensibly.
pub(crate) fn event_summary(ev: &Value) -> String {
    let trunc = |s: &str, n: usize| -> String {
        let t: String = s.chars().take(n).collect();
        if s.chars().count() > n {
            format!("{t}…")
        } else {
            t
        }
    };
    if let Some(tool) = ev["call"]["tool"].as_str() {
        return tool.to_string();
    }
    if let Some(kind) = ev["reading"]["kind"].as_str() {
        return kind.to_string();
    }
    if let Some(text) = ev["text"].as_str().filter(|s| !s.is_empty()) {
        return trunc(text, 120);
    }
    let Some(obj) = ev.as_object() else {
        return String::new();
    };
    let parts: Vec<String> = obj
        .iter()
        .filter(|(k, _)| k.as_str() != "type")
        .filter_map(|(k, v)| match v {
            Value::String(s) => Some(format!("{k}={}", trunc(s, 40))),
            Value::Number(n) => Some(format!("{k}={n}")),
            Value::Bool(b) => Some(format!("{k}={b}")),
            _ => None,
        })
        .take(4)
        .collect();
    parts.join("  ")
}

// GET /api/events/recent → newest-first EventLogItem list.
// `types` = CSV of Event "type" tags to keep (empty = all; server still strips
// the noisy streaming events). `hours` = lookback window (server caps at 168).
pub(crate) async fn fetch_events(
    client: &reqwest::Client,
    base_url: &str,
    types: &str,
    hours: i32,
) -> Vec<EventLogItem> {
    let mut url = format!("{base_url}/api/events/recent?max=200&hours={hours}");
    let types = types.trim();
    if !types.is_empty() {
        // type tags are snake_case CSV ([a-z_,]) — query-safe, no encoding; the
        // server splits the value on a literal comma.
        url.push_str("&types=");
        url.push_str(types);
    }
    let body = json_get(client, url).await;
    let arr = match body.as_array() {
        Some(a) => a.clone(),
        None => return Vec::new(),
    };
    arr.iter()
        .rev()
        .map(|ev| {
            let ty = ev["type"].as_str().unwrap_or("event");
            EventLogItem {
                ev_type: ty.into(),
                summary: event_summary(ev).into(),
                accent: event_accent(ty),
            }
        })
        .collect()
}

// GET /api/mesh/{peers,nodes} → saved peers first, then discovered-but-unsaved.
// GET /api/mesh/inbox → the persisted per-peer unread threads, used to SEED the
// inbox at launch so unread + previews survive a restart (the live `mesh_message`
// stream takes over from there). Relative-time labels are re-derived from last_ts.
pub(crate) async fn fetch_inbox(client: &reqwest::Client, base_url: &str) -> Vec<InboxThread> {
    let body = json_get(client, format!("{base_url}/api/mesh/inbox")).await;
    let now = now_secs();
    body["threads"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| {
                    let node_id = t["node_id"].as_str().unwrap_or("");
                    if node_id.is_empty() {
                        return None;
                    }
                    let last_ts = t["last_ts"].as_i64().unwrap_or(0);
                    Some(InboxThread {
                        node_id: node_id.into(),
                        preview: t["preview"].as_str().unwrap_or("").into(),
                        unread: t["unread"].as_i64().unwrap_or(0) as i32,
                        last_seen: ago_label(now - last_ts).into(),
                        last_ts: last_ts as i32,
                        session: t["session"].as_u64().unwrap_or(0).to_string().into(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Seed the inbox model wholesale from the persisted threads (launch only). Safe
/// against a racing live event: the server already counted it, so its snapshot is
/// authoritative. Slint thread only.
pub(crate) fn seed_inbox(rows: Vec<InboxThread>) {
    INBOX.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for r in rows {
                model.push(r);
            }
        }
    });
    inbox_refresh_badge();
}

/// Render a peer's inbound-federation counters ("federation" from
/// GET /api/mesh/peers) into one dim roster line; "" when no traffic yet
/// (the row hides). Pure.
pub(crate) fn fed_stats_line(f: &serde_json::Value) -> String {
    let recv = f["memories_received"].as_u64().unwrap_or(0);
    let dup = f["duplicates"].as_u64().unwrap_or(0);
    let srv = f["recall_served"].as_u64().unwrap_or(0);
    let hits = f["recall_hits"].as_u64().unwrap_or(0);
    if recv == 0 && dup == 0 && srv == 0 {
        return String::new();
    }
    format!("fed ↓{recv} mem · {dup} dup · {srv} recall ({hits} hits)")
}

pub(crate) async fn fetch_mesh(client: &reqwest::Client, base_url: &str) -> Vec<MeshNode> {
    let (peers_resp, nodes_resp) = tokio::join!(
        json_get(client, format!("{base_url}/api/mesh/peers")),
        json_get(client, format!("{base_url}/api/mesh/nodes")),
    );
    let mut out: Vec<MeshNode> = Vec::new();
    if let Some(peers) = peers_resp["peers"].as_array() {
        for p in peers {
            out.push(MeshNode {
                node_id: p["node_id"].as_str().unwrap_or("").into(),
                detail: p["ws_url"].as_str().unwrap_or("").into(),
                role: p["role"].as_str().unwrap_or("full").into(),
                // Prefer the downtime beacon's live status (alive/dark) over the
                // static peers.toml status — it's the real-time truth.
                status: p["live"]
                    .as_str()
                    .or_else(|| p["status"].as_str())
                    .unwrap_or("online")
                    .into(),
                is_peer: true,
                has_token: p["has_token"].as_bool().unwrap_or(false),
                fed_line: fed_stats_line(&p["federation"]).into(),
            });
        }
    }
    if let Some(nodes) = nodes_resp["nodes"].as_array() {
        for n in nodes {
            // Skip nodes already saved as peers (server flags them "known").
            if n["known"].as_bool() == Some(true) {
                continue;
            }
            let ip = n["ip"].as_str().unwrap_or("");
            let port = n["port"].as_u64().unwrap_or(8787);
            out.push(MeshNode {
                node_id: n["node_id"].as_str().unwrap_or("").into(),
                detail: n["ws_url"]
                    .as_str()
                    .map(|s| s.to_string())
                    .unwrap_or_else(|| format!("{ip}:{port}"))
                    .into(),
                role: "—".into(),
                status: "discovered".into(),
                is_peer: false,
                has_token: false,
                fed_line: "".into(),
            });
        }
    }
    out
}

pub(crate) struct InferenceData {
    pub(crate) backend: String,
    pub(crate) base_url: String,
    pub(crate) models: Vec<ModelItem>,
    pub(crate) usage: Usage,
}

// GET /api/backend + /api/models + /api/usage → backend + model list + cache-bank stats.
pub(crate) async fn fetch_inference(client: &reqwest::Client, base_url: &str) -> InferenceData {
    let (backend_resp, models_resp, usage_resp) = tokio::join!(
        json_get(client, format!("{base_url}/api/backend")),
        json_get(client, format!("{base_url}/api/models")),
        json_get(client, format!("{base_url}/api/usage")),
    );
    let models: Vec<ModelItem> = models_resp["models"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|m| ModelItem {
            model_id: m["id"].as_str().unwrap_or("").into(),
            model_name: m["name"].as_str().unwrap_or("").into(),
        })
        .collect();
    InferenceData {
        backend: backend_resp["backend"].as_str().unwrap_or("—").to_string(),
        base_url: backend_resp["oai_base_url"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        models,
        usage: build_usage(&usage_resp),
    }
}

/// Humanize a token count: 2_770_000 → "2.8M", 31_200 → "31K", 412 → "412". Negative-safe.
pub(crate) fn humanize_tokens(n: i64) -> String {
    let a = n.unsigned_abs() as f64;
    let s = if a >= 1e6 {
        format!("{:.1}M", a / 1e6)
    } else if a >= 1e3 {
        format!("{:.0}K", a / 1e3)
    } else {
        format!("{}", a as u64)
    };
    if n < 0 {
        format!("-{s}")
    } else {
        s
    }
}

/// Format a USD estimate: ≥1¢ → "$1.79"/"$0.05"; sub-cent → "$0.0021"; ≤0 → "$0.00".
pub(crate) fn fmt_money(x: f64) -> String {
    if x <= 0.0 {
        "$0.00".to_string()
    } else if x >= 0.01 {
        format!("${x:.2}")
    } else {
        format!("${x:.4}")
    }
}

/// Build the Inference view's cache-bank readout from a GET /api/usage body. Returns the
/// all-empty default before any turn has run (the view renders an empty-state for that).
pub(crate) fn build_usage(r: &serde_json::Value) -> Usage {
    let turns = r["turns"].as_u64().unwrap_or(0);
    if turns == 0 {
        return Usage::default();
    }
    let hit = r["cache_hit_rate"].as_f64().unwrap_or(0.0);
    let banked = r["banked_tokens"].as_i64().unwrap_or(0);
    let saved = r["cost_usd"]["saved"].as_f64().unwrap_or(0.0);
    let spent = r["cost_usd"]["spent"].as_f64().unwrap_or(0.0);
    let cache_read = r["tokens"]["cache_read"].as_u64().unwrap_or(0) as i64;
    let input = r["tokens"]["input"].as_u64().unwrap_or(0) as i64;
    let output = r["tokens"]["output"].as_u64().unwrap_or(0) as i64;
    Usage {
        turns: turns.to_string().into(),
        hit_rate: format!("{:.1}%", hit * 100.0).into(),
        banked: humanize_tokens(banked).into(),
        saved: fmt_money(saved).into(),
        spent: fmt_money(spent).into(),
        detail: format!(
            "{} cached · {} fresh · {} out",
            humanize_tokens(cache_read),
            humanize_tokens(input),
            humanize_tokens(output)
        )
        .into(),
        model: r["model"].as_str().unwrap_or("").into(),
    }
}

pub(crate) fn spawn_telemetry_pollers(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    // ── System stats polling (every 5 s) ─────────────────────────────────────
    let ui_weak_poll = ui.as_weak();
    let client_poll = Arc::clone(&http_client);
    let http_base_poll = http_base.clone();
    rt.spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            interval.tick().await;
            if let Some((cpu, ram, disk)) = fetch_sys_stats(&client_poll, &http_base_poll).await {
                let w = ui_weak_poll.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        let mut s = ui.get_sys_stats();
                        s.cpu_pct = cpu;
                        s.ram_pct = ram;
                        s.disk_pct = disk;
                        s.online = true;
                        ui.set_sys_stats(s);
                    }
                })
                .ok();
            }
        }
    });

    // ── Thermal heatmap polling (adaptive cadence) ───────────────────────────
    // The sensor_reading WS events carry only min/max/mean, so fetch the full 32×24
    // grid from /api/thermal/frame and build an ironbow image (on the UI thread —
    // the Vec<f32> is Send, the slint::Image isn't). Polls fast (2s) while a sensor
    // answers, backs off to 30s otherwise so a non-sensor node barely touches it.
    let ui_weak_therm = ui.as_weak();
    let client_therm = Arc::clone(&http_client);
    let http_base_therm = http_base.clone();
    rt.spawn(async move {
        loop {
            let frame = fetch_thermal_frame(&client_therm, &http_base_therm).await;
            let had_frame = frame.as_ref().is_some_and(|f| f.len() >= 768);
            if let Some(frame) = frame {
                let w = ui_weak_therm.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        if let Some(img) = build_thermal_image(&frame) {
                            ui.set_thermal_image(img);
                        }
                    }
                })
                .ok();
            }
            tokio::time::sleep(std::time::Duration::from_secs(if had_frame {
                2
            } else {
                30
            }))
            .await;
        }
    });
}

pub(crate) fn wire_telemetry_and_mesh(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let rt_h_ev = rt.clone();
    let client_ev = Arc::clone(&http_client);
    let base_ev = http_base.clone();
    ui.on_refresh_events(move |types, hours| {
        let client = Arc::clone(&client_ev);
        let base = base_ev.clone();
        rt_h_ev.spawn(async move {
            let items = fetch_events(&client, &base, types.as_str(), hours).await;
            slint::invoke_from_event_loop(move || replace_events(items)).ok();
        });
    });

    let rt_h_mesh = rt.clone();
    let client_mesh = Arc::clone(&http_client);
    let base_mesh = http_base.clone();
    ui.on_refresh_mesh(move || {
        let client = Arc::clone(&client_mesh);
        let base = base_mesh.clone();
        rt_h_mesh.spawn(async move {
            let items = fetch_mesh(&client, &base).await;
            slint::invoke_from_event_loop(move || replace_mesh(items)).ok();
        });
    });

    // One-shot at launch: seed the inbox from agentd's persisted unread so the
    // badge + threads survive a restart. The live `mesh_message` stream then drives
    // it as before (the server also persisted each, so the two stay in step).
    {
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        rt.spawn(async move {
            let rows = fetch_inbox(&client, &base).await;
            slint::invoke_from_event_loop(move || seed_inbox(rows)).ok();
        });
    }

    // Tap a mesh inbox thread → clear its unread + restore the peer's session
    // (the exact replay path the notification click uses).
    {
        let uw = ui.as_weak();
        let rt_h_read = rt.clone();
        let client_read = Arc::clone(&http_client);
        let base_read = http_base.clone();
        ui.on_open_mesh_thread(move |session| {
            let sess_str = session.to_string();
            inbox_clear_session(&sess_str);
            if let Ok(sess_u64) = sess_str.parse::<u64>() {
                let client = Arc::clone(&client_read);
                let base = base_read.clone();
                rt_h_read.spawn(async move {
                    let _ = client
                        .post(format!("{base}/api/mesh/inbox/read"))
                        .json(&serde_json::json!({ "session": sess_u64 }))
                        .timeout(std::time::Duration::from_secs(8))
                        .send()
                        .await;
                });
            }
            if let Some(ui) = uw.upgrade() {
                ui.invoke_restore_session(session);
            }
        });
    }

    let rt_h_addp = rt.clone();
    let client_addp = Arc::clone(&http_client);
    let base_addp = http_base.clone();
    ui.on_add_peer(move |node_id, ws_url, token| {
        let client = Arc::clone(&client_addp);
        let base = base_addp.clone();
        let id = node_id.to_string();
        let url = ws_url.to_string();
        let tok = token.trim().to_string();
        rt_h_addp.spawn(async move {
            // token is the peer's AGENTD_TOKEN, needed for cross-node a2a. Optional —
            // omit for an auth-disabled peer. Send it only when non-empty.
            let mut body = serde_json::json!({"node_id": id, "ws_url": url});
            if !tok.is_empty() {
                body["token"] = serde_json::Value::String(tok);
            }
            // The handler returns {ok:false} as HTTP 200, so check the body, not the
            // status — otherwise a failed save() (e.g. EPERM on peers.toml) would
            // flash "Peer added" while the row never moves to saved.
            let ok = match client
                .post(format!("{base}/api/mesh/peers"))
                .json(&body)
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
            {
                Ok(r) => r
                    .json::<serde_json::Value>()
                    .await
                    .map(|v| v["ok"].as_bool().unwrap_or(false))
                    .unwrap_or(false),
                Err(_) => false,
            };
            if ok {
                notify(ToastKind::Success, "Peer added");
            } else {
                notify(ToastKind::Error, "Failed to add peer");
            }
            // Re-scan so the row moves from discovered → saved.
            let items = fetch_mesh(&client, &base).await;
            slint::invoke_from_event_loop(move || replace_mesh(items)).ok();
        });
    });

    let rt_h_rmp = rt.clone();
    let client_rmp = Arc::clone(&http_client);
    let base_rmp = http_base.clone();
    ui.on_remove_peer(move |node_id| {
        let client = Arc::clone(&client_rmp);
        let base = base_rmp.clone();
        let id = node_id.to_string();
        rt_h_rmp.spawn(async move {
            let ok = match client
                .delete(format!("{base}/api/mesh/peers/{id}"))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
            {
                Ok(r) => r
                    .json::<serde_json::Value>()
                    .await
                    .map(|v| v["ok"].as_bool().unwrap_or(false))
                    .unwrap_or(false),
                Err(_) => false,
            };
            if ok {
                notify(ToastKind::Info, "Peer removed");
            } else {
                notify(ToastKind::Error, "Failed to remove peer");
            }
            let items = fetch_mesh(&client, &base).await;
            slint::invoke_from_event_loop(move || replace_mesh(items)).ok();
        });
    });

    // PAIR (host): generate a code on THIS node, show it for another node to enter.
    let rt_h_spair = rt.clone();
    let client_spair = Arc::clone(&http_client);
    let base_spair = http_base.clone();
    let ui_weak_spair = ui.as_weak();
    ui.on_start_pairing(move || {
        let client = Arc::clone(&client_spair);
        let base = base_spair.clone();
        let ui_w = ui_weak_spair.clone();
        rt_h_spair.spawn(async move {
            let (code, ttl) = match client
                .post(format!("{base}/api/mesh/pair/start"))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
            {
                Ok(r) => {
                    let v = r.json::<serde_json::Value>().await.unwrap_or_default();
                    (
                        v["code"].as_str().unwrap_or("").to_string(),
                        v["ttl_secs"].as_i64().unwrap_or(300) as i32,
                    )
                }
                Err(_) => (String::new(), 0),
            };
            if code.is_empty() {
                notify(ToastKind::Error, "Couldn't start pairing");
                return;
            }
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_mesh_pair_code(code.into());
                    ui.set_mesh_pair_remaining(ttl);
                }
            })
            .ok();
        });
    });

    // Redeem a pairing code shown on a discovered peer (exchanges tokens both ways).
    let rt_h_rdm = rt.clone();
    let client_rdm = Arc::clone(&http_client);
    let base_rdm = http_base.clone();
    ui.on_redeem_pairing(move |ws_url, code| {
        let client = Arc::clone(&client_rdm);
        let base = base_rdm.clone();
        let url = ws_url.to_string();
        let code = code.trim().to_string();
        rt_h_rdm.spawn(async move {
            let ok = match client
                .post(format!("{base}/api/mesh/pair/redeem"))
                .json(&serde_json::json!({"ws_url": url, "code": code}))
                .timeout(std::time::Duration::from_secs(12))
                .send()
                .await
            {
                Ok(r) => r
                    .json::<serde_json::Value>()
                    .await
                    .map(|v| v["ok"].as_bool().unwrap_or(false))
                    .unwrap_or(false),
                Err(_) => false,
            };
            if ok {
                notify(ToastKind::Success, "Paired — peer added");
            } else {
                notify(ToastKind::Error, "Pairing failed (bad or expired code?)");
            }
            let items = fetch_mesh(&client, &base).await;
            slint::invoke_from_event_loop(move || replace_mesh(items)).ok();
        });
    });

    let rt_h_inf = rt.clone();
    let client_inf = Arc::clone(&http_client);
    let base_inf = http_base.clone();
    let ui_weak_inf = ui.as_weak();
    ui.on_refresh_inference(move || {
        let client = Arc::clone(&client_inf);
        let base = base_inf.clone();
        let ui_w = ui_weak_inf.clone();
        rt_h_inf.spawn(async move {
            let data = fetch_inference(&client, &base).await;
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_inference_backend(data.backend.into());
                    ui.set_inference_base_url(data.base_url.into());
                    ui.set_inference_usage(data.usage);
                    replace_infer_models(data.models);
                }
            })
            .ok();
        });
    });
}
