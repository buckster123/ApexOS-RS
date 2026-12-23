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

/// Format Vast.ai status JSON (`GET /api/telemetry` `vast` block) into `(vast_state, banner)` (`UB-19`).
pub(crate) fn format_vast_telemetry(v: &Value) -> (String, String) {
    let status = v["status"].as_str().unwrap_or("idle");
    if status == "idle" || status.is_empty() {
        return ("idle".into(), String::new());
    }
    let recipe = v["recipe"].as_str().unwrap_or("");
    let rec_part = if recipe.is_empty() {
        String::new()
    } else {
        format!(" ({recipe})")
    };
    let rate = v["cost_per_hr"].as_f64().unwrap_or(0.0);
    let rate_part = if rate > 0.0 {
        format!(" · ${rate:.2}/hr")
    } else {
        String::new()
    };
    match status {
        "launching" => {
            let phase = v["launch_phase"].as_str().unwrap_or("");
            let ph = if phase.is_empty() {
                String::new()
            } else {
                format!(" [{phase}]")
            };
            (
                "launching".into(),
                format!("⚡ Vast.ai GPU Booting{rec_part}{ph}{rate_part}"),
            )
        }
        "destroying" => (
            "destroying".into(),
            format!("⚡ Vast.ai GPU Destroying{rec_part}…"),
        ),
        _ => (
            "ready".into(),
            format!("⚡ Vast.ai GPU Active{rec_part}{rate_part}"),
        ),
    }
}

/// Format `cerebro` telemetry block (`GET /api/telemetry`) into `(online, headline, jepa, l5, topo)`.
pub(crate) fn format_cerebro_telemetry(c: &Value) -> (bool, String, String, String, String) {
    if c["online"].as_bool() != Some(true) {
        return (
            false,
            String::new(),
            String::new(),
            String::new(),
            String::new(),
        );
    }
    let mems = c["total_memories"].as_i64().unwrap_or(0);
    let links = c["total_links"].as_i64().unwrap_or(0);
    let embed = c["embed_model"].as_str().unwrap_or("");
    let embed_short = embed.rsplit('/').next().unwrap_or(embed);
    let headline = if embed_short.is_empty() {
        format!("{mems} memories · {links} links")
    } else {
        format!("{mems} memories · {links} links · {embed_short}")
    };

    let jepa = &c["jepa"];
    let jepa_line = if jepa["enabled"].as_bool() == Some(false) {
        "Micro-JEPA: disabled".to_string()
    } else {
        let steps = jepa["step_count"].as_i64().unwrap_or(0);
        let gamma = jepa["maturity_gamma"].as_f64().unwrap_or(0.0);
        let z_part = jepa["last_surprise_z"]
            .as_f64()
            .map(|z| format!(" · z {z:.2}"))
            .unwrap_or_default();
        format!("Micro-JEPA: {steps} steps · γ {gamma:.2}{z_part}")
    };

    let l5 = &c["l5"];
    let l5_line = if l5["enabled"].as_bool() == Some(false) {
        "Layer-5: disabled".to_string()
    } else {
        let btsp = l5["btsp_memories"].as_i64().unwrap_or(0);
        let nasc = l5["nascent_spines"].as_i64().unwrap_or(0);
        let mat = l5["mature_rem_spines"].as_i64().unwrap_or(0);
        let rpe = l5["rpe_alerts"].as_i64().unwrap_or(0);
        let rpe_part = if rpe > 0 {
            format!(" · {rpe} RPE")
        } else {
            String::new()
        };
        format!("Layer-5: {btsp} BTSP · {nasc} nascent · {mat} mature{rpe_part}")
    };

    let topo = &c["topology"];
    let topo_line = if topo["enabled"].as_bool() != Some(true) {
        String::new()
    } else {
        let dim = topo["max_dim"].as_i64().unwrap_or(0);
        let s4 = topo["four_simplices"].as_i64().unwrap_or(0);
        let cav = topo["unconed_cavities"].as_i64().unwrap_or(0);
        format!("Topology: dim {dim} · {s4} 4-simplices · {cav} cavities")
    };

    (true, headline, jepa_line, l5_line, topo_line)
}

/// Pure-Rust `GET /api/telemetry` fetch (`UB-07` — replaces the 5s `POST /api/run` shell storm).
pub(crate) async fn fetch_telemetry_snapshot(
    client: &reqwest::Client,
    base_url: &str,
) -> Option<Value> {
    let resp = client
        .get(format!("{base_url}/api/telemetry"))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body: Value = resp.json().await.ok()?;
    (body["ok"].as_bool() == Some(true)).then_some(body)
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
            let when = ev["_time"]
                .as_str()
                .or_else(|| ev["_date"].as_str())
                .unwrap_or("");
            EventLogItem {
                ev_type: ty.into(),
                summary: event_summary(ev).into(),
                accent: event_accent(ty),
                when: when.into(),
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
    pub(crate) thinking_label: String,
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
    let thinking = usage_resp["tokens"]["thinking"].as_u64().unwrap_or(0) as i64;
    let thinking_label = if thinking > 0 {
        format!("{} thinking", humanize_tokens(thinking))
    } else {
        String::new()
    };
    InferenceData {
        backend: backend_resp["backend"].as_str().unwrap_or("—").to_string(),
        base_url: backend_resp["oai_base_url"]
            .as_str()
            .unwrap_or("")
            .to_string(),
        models,
        usage: build_usage(&usage_resp),
        thinking_label,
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
    // ── Pure-Rust telemetry polling (zero shell subprocesses, `UB-07`, `UB-19`) ──
    let ui_weak_poll = ui.as_weak();
    let client_poll = Arc::clone(&http_client);
    let http_base_poll = http_base.clone();
    rt.spawn(async move {
        let mut interval = tokio::time::interval(std::time::Duration::from_secs(5));
        loop {
            interval.tick().await;
            if let Some(doc) = fetch_telemetry_snapshot(&client_poll, &http_base_poll).await {
                let cpu = doc["cpu_pct"].as_f64().unwrap_or(0.0) as f32;
                let ram = doc["ram_pct"].as_f64().unwrap_or(0.0) as f32;
                let disk = doc["disk_pct"].as_f64().unwrap_or(0.0) as f32;
                let cpu_temp = doc["cpu_temp_c"].as_f64().map(|v| v as f32);
                let (v_state, v_banner) = format_vast_telemetry(&doc["vast"]);
                let (c_on, c_head, c_jepa, c_l5, c_topo) =
                    format_cerebro_telemetry(&doc["cerebro"]);
                let w = ui_weak_poll.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        let mut s = ui.get_sys_stats();
                        s.cpu_pct = cpu;
                        s.ram_pct = ram;
                        s.disk_pct = disk;
                        s.online = true;
                        ui.set_sys_stats(s);

                        let tb = ui.global::<TelemetryBridge>();
                        if let Some(tc) = cpu_temp {
                            tb.set_cpu_temp_c(tc);
                        }
                        // Preserve sticky red `tunnel-lost` alert until Vast goes `idle`!
                        let cur_vast = tb.get_vast_state();
                        if cur_vast != "tunnel-lost" || v_state == "idle" {
                            tb.set_vast_state(v_state.into());
                            tb.set_vast_banner(v_banner.into());
                        }
                        tb.set_cerebro_online(c_on);
                        tb.set_cerebro_headline(c_head.into());
                        tb.set_cerebro_jepa_line(c_jepa.into());
                        tb.set_cerebro_l5_line(c_l5.into());
                        tb.set_cerebro_topo_line(c_topo.into());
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
                    ui.global::<TelemetryBridge>()
                        .set_thinking_tokens_label(data.thinking_label.into());
                    replace_infer_models(data.models);
                }
            })
            .ok();
        });
    });

    // Quick Backend Switcher from `InferenceView` (`U5`)
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<TelemetryBridge>()
            .on_switch_inference_backend(move |backend| {
                let backend = backend.to_string();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let res = post_json_checked(
                        &client,
                        format!("{base}/api/backend"),
                        serde_json::json!({ "backend": backend }),
                    )
                    .await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            match res {
                                Ok(_) => {
                                    notify(
                                        ToastKind::Success,
                                        format!("⚡ Switched backend to {backend}"),
                                    );
                                    ui.invoke_refresh_inference();
                                    ui.invoke_refresh_settings();
                                }
                                Err(e) => {
                                    notify(
                                        ToastKind::Error,
                                        format!("Failed to switch backend to {backend}: {e}"),
                                    );
                                }
                            }
                        }
                    })
                    .ok();
                });
            });
    }

    // Sensor Alert Profile hydration & switcher (`SensorView`, `U5`, `UB-20`)
    {
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        rt.spawn(async move {
            let v = json_get(&client, format!("{base}/api/sensors/config")).await;
            if let Some(p) = v["profile"].as_str() {
                let p = p.to_string();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.global::<TelemetryBridge>().set_sensor_profile(p.into());
                    }
                })
                .ok();
            }
        });
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<TelemetryBridge>()
            .on_set_sensor_profile(move |profile| {
                let p = profile.to_string();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let res = post_json_checked(
                        &client,
                        format!("{base}/api/sensors/config"),
                        serde_json::json!({ "profile": p }),
                    )
                    .await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            match res {
                                Ok(_) => {
                                    ui.global::<TelemetryBridge>()
                                        .set_sensor_profile(p.clone().into());
                                    ui.set_settings_sensor_profile(p.clone().into());
                                    notify(
                                        ToastKind::Success,
                                        format!("🌡 Sensor alert profile: {p}"),
                                    );
                                }
                                Err(e) => {
                                    notify(
                                        ToastKind::Error,
                                        format!("Failed to save sensor profile: {e}"),
                                    );
                                }
                            }
                        }
                    })
                    .ok();
                });
            });
    }

    // Colony Web & Observatories Hub (`WebView` + `GET /api/colony/surfaces`, `U5`)
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<ColonyBridge>().on_refresh_surfaces(move || {
            let Some(ui) = uw.upgrade() else { return };
            ui.global::<ColonyBridge>().set_probing(true);
            let cerebro_url = ui.get_web_cerebro_url().to_string();
            let sensor_url = ui.get_web_sensorhead_url().to_string();
            let host = web_host(&base);
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let doc = json_get(&client, format!("{base}/api/colony/surfaces")).await;
                let mut rows = Vec::new();
                if let Some(arr) = doc["surfaces"].as_array() {
                    for s in arr {
                        let id = s["id"].as_str().unwrap_or("").to_string();
                        let glyph = s["glyph"].as_str().unwrap_or("🌐").to_string();
                        let name = s["name"].as_str().unwrap_or(&id).to_string();
                        let port = s["port"].as_u64().unwrap_or(80);
                        let path = s["path"].as_str().unwrap_or("/");
                        let online = s["online"].as_bool().unwrap_or(false);
                        let desc = s["description"].as_str().unwrap_or("").to_string();
                        let url = if id == "lucida" && !cerebro_url.is_empty() {
                            cerebro_url.clone()
                        } else if id == "sensorhead" && !sensor_url.is_empty() {
                            sensor_url.clone()
                        } else {
                            format!("http://{host}:{port}{path}")
                        };
                        rows.push((id, glyph, name, url, desc, online));
                    }
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        let cb = ui.global::<ColonyBridge>();
                        cb.set_probing(false);
                        let items: Vec<ColonySurfaceItem> = rows
                            .into_iter()
                            .map(|(id, glyph, name, url, desc, online)| ColonySurfaceItem {
                                id: id.into(),
                                glyph: glyph.into(),
                                name: name.into(),
                                url: url.into(),
                                desc: desc.into(),
                                online,
                            })
                            .collect();
                        cb.set_surfaces(slint::ModelRc::from(Rc::new(slint::VecModel::from(
                            items,
                        ))));
                    }
                })
                .ok();
            });
        });
    }
    {
        let rt_h = rt.clone();
        ui.global::<ColonyBridge>().on_copy_url(move |url| {
            let u = url.to_string();
            if u.is_empty() {
                return;
            }
            rt_h.spawn_blocking(move || {
                if copy_to_system_clipboard(u.clone()) {
                    notify(ToastKind::Success, format!("Copied URL: {u}"));
                } else {
                    notify(ToastKind::Info, format!("URL: {u}"));
                }
            });
        });
    }
    // Seed Colony surfaces once at boot so `WebView` opens pre-populated.
    ui.global::<ColonyBridge>().invoke_refresh_surfaces();

    // ── 4-Tier ApexNET Connectivity, BLE Brainstem & USB Courier (`MeshBridge`, `U6`) ──
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<MeshBridge>().on_refresh_apexnet(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let (conn_doc, cour_doc) = tokio::join!(
                    json_get(&client, format!("{base}/api/connectivity")),
                    json_get(&client, format!("{base}/api/courier/status")),
                );
                let (tier, transports, bs_up, bs_head, bs_det) =
                    format_apexnet_connectivity(&conn_doc);
                let (c_head, c_det) = format_courier_telemetry(&cour_doc);
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        let mb = ui.global::<MeshBridge>();
                        mb.set_connectivity_tier(tier.into());
                        mb.set_transports_line(transports.into());
                        mb.set_brainstem_up(bs_up);
                        mb.set_brainstem_headline(bs_head.into());
                        mb.set_brainstem_detail(bs_det.into());
                        mb.set_courier_headline(c_head.into());
                        mb.set_courier_detail(c_det.into());
                    }
                })
                .ok();
            });
        });
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<MeshBridge>()
            .on_send_radio_ping(move |target_str, text| {
                let target_id: u16 = match target_str.trim().parse::<u16>() {
                    Ok(n) if n > 0 && n < u16::MAX => n,
                    _ => {
                        notify(ToastKind::Warn, "Enter a valid unicast radio ID (1..65534)");
                        return;
                    }
                };
                let msg = text.trim().to_string();
                if msg.is_empty() {
                    return;
                }
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let res = post_json_checked(
                        &client,
                        format!("{base}/api/mesh/gossip"),
                        serde_json::json!({
                            "to": target_id,
                            "text": msg,
                        }),
                    )
                    .await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            match res {
                                Ok(_) => {
                                    notify(
                                        ToastKind::Success,
                                        format!("📡 Queued BLE gossip frame to radio #{target_id}"),
                                    );
                                    ui.global::<MeshBridge>().invoke_refresh_apexnet();
                                }
                                Err(e) => {
                                    notify(ToastKind::Error, format!("Radio gossip failed: {e}"))
                                }
                            }
                        }
                    })
                    .ok();
                });
            });
    }
    ui.global::<MeshBridge>().invoke_refresh_apexnet();
}

/// Pure formatter for `GET /api/connectivity` (`U6`, `UB-18`).
pub(crate) fn format_apexnet_connectivity(doc: &Value) -> (String, String, bool, String, String) {
    let tier = doc["state"].as_str().unwrap_or("full").to_string();
    let transports = doc["transports"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|t| {
                    let id = t["id"].as_str()?;
                    let h = t["health"].as_str().unwrap_or("?");
                    Some(format!("{id}: {h}"))
                })
                .collect::<Vec<_>>()
                .join("  ·  ")
        })
        .unwrap_or_default();

    let ml = &doc["mesh_link"];
    let bridges = ml["connected_bridges"]
        .as_u64()
        .or_else(|| ml["connected"].as_u64())
        .unwrap_or(0);
    let rx = ml["rx_frames"].as_u64().unwrap_or(0);
    let tx = ml["tx_frames"].as_u64().unwrap_or(0);
    let bs = &ml["brainstem"];
    if bridges == 0 && bs.is_null() {
        return (
            tier,
            transports,
            false,
            "Tier 2a BLE Brainstem: link down".into(),
            "No ESP32-S3 radio bridge connected on /mesh-bridge".into(),
        );
    }
    let radio_id = bs["node_id"].as_u64().unwrap_or(0);
    let neighbors = bs["neighbors"].as_u64().unwrap_or(0);
    let queued = bs["outbox_queued"]
        .as_u64()
        .or_else(|| bs["queued"].as_u64())
        .unwrap_or(0);
    let head = if radio_id > 0 {
        format!("Tier 2a ESP32-S3 BLE Brainstem · radio #{radio_id} online")
    } else {
        format!("Tier 2a BLE Brainstem · {bridges} bridge(s) online")
    };
    let detail = format!("{neighbors} air neighbor(s) · rx {rx} · tx {tx} · flash outbox {queued}");
    (tier, transports, bridges > 0, head, detail)
}

/// Pure formatter for `GET /api/courier/status` (`U6`).
pub(crate) fn format_courier_telemetry(doc: &Value) -> (String, String) {
    let psk = doc["psk_present"].as_bool().unwrap_or(false);
    let outbox = doc["outbox_pending"]
        .as_u64()
        .or_else(|| doc["outbox"].as_array().map(|a| a.len() as u64))
        .unwrap_or(0);
    let delivered = doc["delivered_count"]
        .as_u64()
        .or_else(|| doc["inbox_count"].as_u64())
        .unwrap_or(0);
    let sticks = doc["mounted_sticks"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0);
    let head = format!("Tier 4 USB Courier · {outbox} queued · {sticks} stick(s) mounted");
    let detail = format!(
        "Colony PSK: {} · {delivered} delivered cargo item(s)",
        if psk { "ready" } else { "not provisioned" }
    );
    (head, detail)
}
