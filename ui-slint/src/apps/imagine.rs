//! Imaginarium Studio (`🖼`), Cutting Room timeline, bounded poster cache (`UB-05`), and video player.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use slint::Model;

use crate::*;
// ── Imagine (🖼) — the Imaginarium studio window (docs/imaginarium.md) ────────
// ui-slint is a thin HTTP client of the node-local Imaginarium daemon. Base URL
// and LAN token ride the SAME env vars the agentd MCP proxy uses
// (IMAGINARIUM_URL / IMAGINARIUM_TOKEN — agentd's env reaches the MCP proxy;
// the kiosk unit loads only ui.env, so this UI fetches reach via
// GET /api/imaginarium). The xAI key never appears here — that's the whole seam.

pub(crate) fn imagine_base_url() -> String {
    std::env::var("IMAGINARIUM_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8791".to_string())
}

/// The resolved (base, token) the Imagine callbacks use per call. Seeded from
/// env at boot; on a DESKTOP node (winit window in the user's session — no
/// /etc/agentd/env in sight, the file is 0600 root) the token arrives later
/// from agentd's `GET /api/imaginarium`, so callbacks must re-read every
/// invocation instead of baking a client at boot. Env wins when set.
pub(crate) static IMAGINE_REACH: std::sync::OnceLock<std::sync::Mutex<(String, String)>> =
    std::sync::OnceLock::new();

pub(crate) fn imagine_reach_cell() -> &'static std::sync::Mutex<(String, String)> {
    IMAGINE_REACH.get_or_init(|| {
        let token = std::env::var("IMAGINARIUM_TOKEN")
            .map(|t| imagine_token_clean(&t))
            .unwrap_or_default();
        std::sync::Mutex::new((imagine_base_url(), token))
    })
}

pub(crate) fn imagine_reach() -> (String, String) {
    imagine_reach_cell()
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|e| e.into_inner().clone())
}

/// Heal the operator-footgun forms a hand-set token can take: surrounding
/// whitespace and one pair of matching quotes (a shell `export T="…"` keeps
/// them; systemd strips them — this makes both paths agree). Pure, tested.
pub(crate) fn imagine_token_clean(raw: &str) -> String {
    let t = raw.trim();
    let t = if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        &t[1..t.len() - 1]
    } else {
        t
    };
    t.trim().to_string()
}

/// A jobs-rail row in Send form: (id, mode, status, model, when, err, prompt).
pub(crate) type ImagineRow = (String, String, String, String, String, String, String);

/// Rows for the jobs rail from a `GET /v1/jobs` body (array of JobListItem).
/// Pure — malformed entries are skipped, a non-array yields no rows. Model is
/// shown without the shared "grok-imagine-" stem; created_at keeps its
/// date+minute prefix (RFC3339 "T" and SQLite " " both read fine).
pub(crate) fn imagine_job_rows(v: &Value) -> Vec<ImagineRow> {
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|j| {
            let id = j.get("job_id")?.as_str()?.to_string();
            let status = j
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("?")
                .to_string();
            let mode = j
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let model_full = j.get("model").and_then(Value::as_str).unwrap_or("");
            let model = model_full
                .strip_prefix("grok-imagine-")
                .unwrap_or(model_full)
                .to_string();
            let when = j
                .get("created_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .replace('T', " ")
                .chars()
                .take(16)
                .collect::<String>();
            let err = j
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let prompt = j
                .get("prompt")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            Some((id, mode, status, model, when, err, prompt))
        })
        .collect()
}

/// One line summarizing a finished generation for the note strip: cost when the
/// JobResult carries usage, plus a multi-image reminder (only 00 previews here).
pub(crate) fn imagine_done_note(job: &Value, n: u32) -> String {
    let cost = job
        .get("usage")
        .and_then(|u| u.get("estimated_usd"))
        .and_then(Value::as_f64)
        .map(|c| format!(" · ~${c:.2}"))
        .unwrap_or_default();
    let extra = if n > 1 {
        format!(" · {n} images in the node library (first shown)")
    } else {
        String::new()
    };
    format!("done{cost}{extra}")
}

/// Attach the LAN token (when present) to a request — every /v1 call carries
/// auth explicitly; there is no default-header client to forget it in.
pub(crate) fn imagine_auth(req: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    if token.is_empty() {
        req
    } else {
        req.bearer_auth(token)
    }
}

/// GET /v1/jobs?limit=40 → Ok(rows) | Err("auth"|"offline"). 401/403 = the
/// token is wrong; anything else unreachable/broken = offline (the view says
/// which). Never panics — an unparsable 200 is just zero rows.
pub(crate) async fn imagine_fetch_jobs(
    client: &reqwest::Client,
    base: &str,
    token: &str,
) -> Result<Vec<ImagineRow>, String> {
    let req = imagine_auth(client.get(format!("{base}/v1/jobs?limit=40")), token)
        .timeout(std::time::Duration::from_secs(6));
    match req.send().await {
        Ok(resp) if resp.status().as_u16() == 401 || resp.status().as_u16() == 403 => {
            Err("auth".into())
        }
        Ok(resp) if resp.status().is_success() => {
            let body = resp.json::<Value>().await.unwrap_or(Value::Null);
            Ok(imagine_job_rows(&body))
        }
        _ => Err("offline".into()),
    }
}

/// GET /v1/jobs/{id} → the full JobResult (Null on any failure).
pub(crate) async fn imagine_fetch_job(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    id: &str,
) -> Value {
    let req = imagine_auth(client.get(format!("{base}/v1/jobs/{id}")), token)
        .timeout(std::time::Duration::from_secs(8));
    match req.send().await {
        Ok(resp) => resp.json::<Value>().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

/// GET /v1/library/{job_id}/content → decoded RGBA (w, h, pixels), ready to
/// cross to the Slint thread (the slint::Image itself is not Send — the pixel
/// buffer is built inside the invoke closure, the thermal-heatmap idiom).
pub(crate) async fn imagine_fetch_preview(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    job_id: &str,
) -> Result<(u32, u32, Vec<u8>), String> {
    let resp = imagine_auth(
        client.get(format!("{base}/v1/library/{job_id}/content")),
        token,
    )
    .timeout(std::time::Duration::from_secs(30))
    .send()
    .await
    .map_err(|e| format!("fetch failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("content HTTP {}", resp.status().as_u16()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read failed: {e}"))?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("decode failed: {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    Ok((w, h, rgba.into_raw()))
}

/// POST a generation body to the node and unwrap the JobResult envelope —
/// shared by image gen (synchronous upstream) and video submit (`no_wait`).
pub(crate) async fn imagine_post_job(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    path: &str,
    body: &Value,
) -> Result<Value, String> {
    let resp = imagine_auth(client.post(format!("{base}{path}")), token)
        .json(body)
        // Image gen is synchronous upstream — a quality 4-image batch takes a
        // while; be patient rather than strand a paid render. no_wait video
        // submits return in seconds regardless.
        .timeout(std::time::Duration::from_secs(180))
        .send()
        .await
        .map_err(|e| format!("node unreachable: {e}"))?;
    let code = resp.status().as_u16();
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    if code == 401 || code == 403 {
        return Err("token rejected — check IMAGINARIUM_TOKEN".into());
    }
    if !(200..300).contains(&code) {
        let msg = body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("generation failed");
        return Err(format!("HTTP {code}: {msg}"));
    }
    Ok(body)
}

/// POST /v1/images/generations. `model` is the chip slug — "auto" omits the
/// field (server default), "image"/"quality" pass through (ModelId aliases).
pub(crate) async fn imagine_generate_call(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    prompt: &str,
    model: &str,
    aspect: &str,
    n: u32,
) -> Result<Value, String> {
    let mut body = serde_json::json!({ "prompt": prompt, "n": n, "aspect_ratio": aspect });
    if model != "auto" {
        body["model"] = Value::String(model.to_string());
    }
    imagine_post_job(client, base, token, "/v1/images/generations", &body).await
}

/// Build the video submit request. Pure — returns (route, body). A "video"
/// source = an extension (continue the clip); an "image" source = I2V via a
/// `library:` ref (U1 — resolved on the node, never expires); no source = T2V.
/// Always `no_wait` — the rail polls, the human keeps working.
pub(crate) fn imagine_video_body(
    prompt: &str,
    model: &str,
    duration: i32,
    resolution: &str,
    aspect: &str,
    source_id: &str,
    source_kind: &str,
) -> (&'static str, Value) {
    if source_kind == "video" && !source_id.is_empty() {
        let mut body = serde_json::json!({
            "prompt": prompt,
            "video": format!("library:{source_id}"),
            "duration": duration.clamp(2, 10),
            "no_wait": true,
        });
        if model != "auto" {
            body["model"] = Value::String(model.to_string());
        }
        ("/v1/videos/extensions", body)
    } else {
        let mut body = serde_json::json!({
            "prompt": prompt,
            "duration": duration.clamp(1, 15),
            "no_wait": true,
        });
        if source_kind == "image" && !source_id.is_empty() {
            body["image"] = Value::String(format!("library:{source_id}"));
        }
        if model != "auto" {
            body["model"] = Value::String(model.to_string());
        }
        if !resolution.is_empty() && resolution != "default" {
            body["resolution"] = Value::String(resolution.to_string());
        }
        if !aspect.is_empty() && aspect != "default" {
            body["aspect_ratio"] = Value::String(aspect.to_string());
        }
        ("/v1/videos/generations", body)
    }
}

/// Jobs currently being driven by a watcher — clicking a pending row twice, or
/// submit + click, must not stack duplicate upstream-wait loops.
pub(crate) static IMAGINE_WATCHED: std::sync::Mutex<Vec<String>> =
    std::sync::Mutex::new(Vec::new());

/// Drive a submitted (no_wait) job to completion. THE LOAD-BEARING ROUTE
/// CHOICE: `GET /v1/jobs/{id}` is a pure local-DB read — nothing on the node
/// polls xAI for a no_wait job, so a watcher on it spins on "pending" forever
/// (the 2026-07-29 field bug). `POST /v1/jobs/{id}/wait` is the route that
/// actually polls upstream and downloads the finished asset into the library;
/// it returns a terminal job as-is and a still-running job on its internal
/// window, so we loop it with a generous client timeout. Each round refreshes
/// the rail; on landing, the clip is auto-opened ONLY if the user hasn't
/// selected something else meanwhile (staging etiquette). Gives up after 20 min.
pub(crate) fn imagine_watch_job(
    rt: &tokio::runtime::Handle,
    uw: slint::Weak<AppWindow>,
    id: String,
) {
    {
        let mut watched = IMAGINE_WATCHED.lock().unwrap_or_else(|e| e.into_inner());
        if watched.contains(&id) {
            return;
        }
        watched.push(id.clone());
    }
    rt.spawn(async move {
        let started = std::time::Instant::now();
        loop {
            let (base, token) = imagine_reach();
            let client = reqwest::Client::new();
            // The server's internal wait window is shorter than this client
            // timeout — a slow render comes back as still-running, not an error.
            let job = match imagine_auth(client.post(format!("{base}/v1/jobs/{id}/wait")), &token)
                .timeout(std::time::Duration::from_secs(180))
                .send()
                .await
            {
                Ok(resp) => resp.json::<Value>().await.unwrap_or(Value::Null),
                Err(_) => Value::Null,
            };
            let status = job
                .get("status")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let terminal = matches!(status.as_str(), "done" | "failed" | "expired" | "cancelled");
            let timed_out = started.elapsed().as_secs() > 1200;
            let uw2 = uw.clone();
            let id2 = id.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw2.upgrade() {
                    ui.invoke_refresh_imagine();
                    if terminal && ui.get_imagine_selected_job().as_str() == id2 {
                        // Re-pick the finished job: the A1 flow fetches + arms ▶.
                        ui.invoke_imagine_pick_job(id2.into());
                    }
                }
            })
            .ok();
            if terminal || timed_out {
                let mut watched = IMAGINE_WATCHED.lock().unwrap_or_else(|e| e.into_inner());
                watched.retain(|w| w != &id);
                return;
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    });
}

/// Land a jobs-fetch outcome on the Slint thread: status + the rail rows move
/// together, so a 401/offline never shows stale jobs under a red dot. Rows
/// pick up their U3 poster from the cache when it has landed.
pub(crate) fn apply_imagine_rows(ui: &AppWindow, outcome: &Result<Vec<ImagineRow>, String>) {
    match outcome {
        Ok(rows) => {
            ui.set_imagine_status("ok".into());
            IMAGINE_JOBS.with(|m| {
                if let Some(model) = m.borrow(UiThread::current()).as_ref() {
                    model.set_vec(
                        rows.iter()
                            .map(|(id, mode, status, model_s, when, err, prompt)| {
                                let thumb = imagine_thumb_for(id);
                                ImagineJobItem {
                                    id: id.into(),
                                    mode: mode.into(),
                                    status: status.into(),
                                    model: model_s.into(),
                                    when: when.into(),
                                    err: err.into(),
                                    prompt: prompt.into(),
                                    has_thumb: thumb.is_some(),
                                    thumb: thumb.unwrap_or_default(),
                                }
                            })
                            .collect::<Vec<_>>(),
                    );
                }
            });
        }
        Err(e) => ui.set_imagine_status(e.as_str().into()),
    }
}

// ── The Cutting Room (A5, docs/imagine-studio.md) ────────────────────────────
// CUT mode turns the Imagine rail into a timeline editor over the node's craft
// engine (timeline contract v1, Imaginarium U2a/U2b/U3): click done jobs to add
// segments (video→clip, image→still, audio→music bed), trim with steppers,
// caption through the prompt box, style with chips, render with ?no_wait=true —
// the existing watcher tracks the craft job like any other. Rust owns the edit
// list; Slint sees only its projection.

/// Poster fetch state — `Failed` is terminal (audio jobs 404 by design; the
/// 3s watcher cadence must not become a refetch storm).
pub(crate) enum ThumbState {
    Loading,
    Ready(slint::Image),
    Failed,
}

/// Bounded FIFO/LRU poster cache (`UB-05` / `H-22`).
pub(crate) struct ThumbCache {
    map: HashMap<String, ThumbState>,
    order: std::collections::VecDeque<String>,
    cap: usize,
}

impl ThumbCache {
    pub(crate) fn new() -> Self {
        Self::with_capacity(MAX_IMAGINE_THUMBS)
    }

    pub(crate) fn with_capacity(cap: usize) -> Self {
        Self {
            map: HashMap::new(),
            order: std::collections::VecDeque::new(),
            cap: cap.max(1),
        }
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn len(&self) -> usize {
        self.map.len()
    }

    pub(crate) fn contains_key(&self, id: &str) -> bool {
        self.map.contains_key(id)
    }

    pub(crate) fn get(&self, id: &str) -> Option<&ThumbState> {
        self.map.get(id)
    }

    pub(crate) fn insert(&mut self, id: String, state: ThumbState) {
        if self.map.contains_key(&id) {
            self.order.retain(|k| k != &id);
        } else {
            while self.map.len() >= self.cap {
                let evict_pos = self
                    .order
                    .iter()
                    .position(|k| !matches!(self.map.get(k), Some(ThumbState::Loading)))
                    .unwrap_or(0);
                let Some(old) = self.order.remove(evict_pos) else {
                    break;
                };
                self.map.remove(&old);
            }
        }
        self.order.push_back(id.clone());
        self.map.insert(id, state);
    }
}

pub(crate) fn imagine_thumb_for(id: &str) -> Option<slint::Image> {
    let ut = UiThread::current();
    IMAGINE_THUMBS.with(|t| match t.borrow(ut).get(id) {
        Some(ThumbState::Ready(img)) => Some(img.clone()),
        _ => None,
    })
}

pub(crate) fn imagine_thumb_backfill(rt: &tokio::runtime::Handle, uw: slint::Weak<AppWindow>) {
    let ut = UiThread::current();
    let missing: Vec<String> = IMAGINE_JOBS.with(|j| {
        let borrow = j.borrow(ut);
        let Some(m) = borrow.as_ref() else {
            return Vec::new();
        };
        IMAGINE_THUMBS.with(|t| {
            let cache = t.borrow(ut);
            (0..m.row_count())
                .filter_map(|i| m.row_data(i))
                .filter(|r| r.status.as_str() == "done" && !cache.contains_key(r.id.as_str()))
                .take(MAX_IMAGINE_THUMBS)
                .map(|r| r.id.to_string())
                .collect()
        })
    });
    if missing.is_empty() {
        return;
    }
    IMAGINE_THUMBS.with(|t| {
        let mut cache = t.borrow_mut(ut);
        for id in &missing {
            cache.insert(id.clone(), ThumbState::Loading);
        }
    });
    rt.spawn(async move {
        let (base, token) = imagine_reach();
        let client = reqwest::Client::new();
        for id in missing {
            let fetched: Option<(u32, u32, Vec<u8>)> = async {
                let resp =
                    imagine_auth(client.get(format!("{base}/v1/library/{id}/thumb")), &token)
                        .timeout(std::time::Duration::from_secs(10))
                        .send()
                        .await
                        .ok()?;
                if !resp.status().is_success() {
                    return None;
                }
                let bytes = resp.bytes().await.ok()?;
                let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
                let (w, h) = (img.width(), img.height());
                Some((w, h, img.into_raw()))
            }
            .await;
            let uw2 = uw.clone();
            let id2 = id.clone();
            on_ui_thread(move |ut| {
                let state = match fetched {
                    Some((w, h, rgba)) => {
                        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                            &rgba, w, h,
                        );
                        ThumbState::Ready(slint::Image::from_rgba8(buf))
                    }
                    None => ThumbState::Failed,
                };
                IMAGINE_THUMBS.with(|t| {
                    t.borrow_mut(ut).insert(id2.clone(), state);
                });
                if let Some(ui) = uw2.upgrade() {
                    IMAGINE_JOBS.with(|j| {
                        if let Some(m) = j.borrow(ut).as_ref() {
                            for ix in 0..m.row_count() {
                                if let Some(mut row) = m.row_data(ix) {
                                    if row.id.as_str() == id2 {
                                        if let Some(img) = imagine_thumb_for(&id2) {
                                            row.thumb = img;
                                            row.has_thumb = true;
                                            m.set_row_data(ix, row);
                                        }
                                        break;
                                    }
                                }
                            }
                        }
                    });
                    cut_project(&ui);
                }
            });
        }
    });
}

/// One timeline segment, Rust-side truth. kind: 0 clip · 1 still · 2 card.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CutSeg {
    pub(crate) kind: u8,
    pub(crate) job_id: String,
    pub(crate) label: String,
    pub(crate) in_s: f32,
    pub(crate) out_s: f32,
    pub(crate) gain_ix: i32,  // 0 → -12dB · 1 → -6 · 2 → 0
    pub(crate) speed_ix: i32, // 0 → 0.5× · 1 → 1× · 2 → 1.5× · 3 → 2×
    pub(crate) dur_ix: i32,   // 0 → 2s · 1 → 3s · 2 → 4s · 3 → 6s
    pub(crate) zoom_ix: i32,  // 0 static · 1 → 1.12 · 2 → 1.25
    pub(crate) color_ix: i32,
    pub(crate) caption: String,
}

pub(crate) const CUT_GAINS_DB: [f64; 3] = [-12.0, -6.0, 0.0];
pub(crate) const CUT_SPEEDS: [f64; 4] = [0.5, 1.0, 1.5, 2.0];
pub(crate) const CUT_DURS_S: [f64; 4] = [2.0, 3.0, 4.0, 6.0];
pub(crate) const CUT_ZOOM_TO: [f64; 3] = [1.0, 1.12, 1.25];
pub(crate) const CUT_CARD_COLORS: [&str; 4] = ["#000000", "#101418", "#B7410E", "#0E2A1C"];

impl CutSeg {
    pub(crate) fn clip(job_id: &str, label: &str) -> Self {
        Self {
            kind: 0,
            job_id: job_id.into(),
            label: label.into(),
            in_s: 0.0,
            out_s: 0.0,
            gain_ix: 2,
            speed_ix: 1,
            dur_ix: 1,
            zoom_ix: 1,
            color_ix: 1,
            caption: String::new(),
        }
    }
    pub(crate) fn still(job_id: &str, label: &str) -> Self {
        Self {
            kind: 1,
            ..Self::clip(job_id, label)
        }
    }
    pub(crate) fn card() -> Self {
        Self {
            kind: 2,
            ..Self::clip("", "card")
        }
    }
}

/// The row's summary line — trim window, speed, gain / duration + zoom / color.
pub(crate) fn cut_detail(seg: &CutSeg) -> String {
    match seg.kind {
        0 => {
            let win = if seg.out_s > seg.in_s {
                format!("{:.1}–{:.1}s", seg.in_s, seg.out_s)
            } else if seg.in_s > 0.0 {
                format!("{:.1}s→end", seg.in_s)
            } else {
                "full".into()
            };
            let speed = if seg.speed_ix != 1 {
                format!(" · {}×", CUT_SPEEDS[seg.speed_ix.clamp(0, 3) as usize])
            } else {
                String::new()
            };
            let gain = if seg.gain_ix != 2 {
                format!(" · {}dB", CUT_GAINS_DB[seg.gain_ix.clamp(0, 2) as usize])
            } else {
                String::new()
            };
            format!("{win}{speed}{gain}")
        }
        1 => format!(
            "{}s · {}",
            CUT_DURS_S[seg.dur_ix.clamp(0, 3) as usize],
            ["static", "push", "push+"][seg.zoom_ix.clamp(0, 2) as usize]
        ),
        _ => format!("{}s card", CUT_DURS_S[seg.dur_ix.clamp(0, 3) as usize]),
    }
}

/// Rough master-clock length — clips with an open out-point are unknown until
/// the node probes them, shown as "+?".
pub(crate) fn cut_total_label(segs: &[CutSeg], music: bool) -> String {
    if segs.is_empty() {
        return String::new();
    }
    let mut known = 0.0f64;
    let mut open = false;
    for s in segs {
        match s.kind {
            0 => {
                if s.out_s > s.in_s {
                    known +=
                        ((s.out_s - s.in_s) as f64) / CUT_SPEEDS[s.speed_ix.clamp(0, 3) as usize];
                } else {
                    open = true;
                }
            }
            _ => known += CUT_DURS_S[s.dur_ix.clamp(0, 3) as usize],
        }
    }
    format!(
        "{} segment{} · ~{:.0}s{}{}",
        segs.len(),
        if segs.len() == 1 { "" } else { "s" },
        known,
        if open { "+?" } else { "" },
        if music { " · 🎵" } else { "" }
    )
}

/// Build the craft request (timeline contract v1) from the edit list — pure.
/// Captions ride segment-local with an over-long window (clamped by the
/// segment's real duration at render; drawtext past-dur enables never fire).
pub(crate) fn cut_build_timeline(
    segs: &[CutSeg],
    music: Option<&str>,
    letterbox_ix: i32,
    loudnorm: bool,
    fades_ix: i32,
) -> Value {
    let clips: Vec<Value> = segs
        .iter()
        .map(|s| {
            let caption = (!s.caption.is_empty()).then(|| {
                serde_json::json!([{
                    "text": s.caption,
                    "start_s": 0.0,
                    "end_s": 600.0,
                    "fontsize": if s.kind == 2 { 44 } else { 0 },
                }])
            });
            let mut v = match s.kind {
                0 => {
                    let mut c = serde_json::json!({
                        "job_id": s.job_id,
                        "in_s": s.in_s,
                        "out_s": s.out_s,
                        "gain_db": CUT_GAINS_DB[s.gain_ix.clamp(0, 2) as usize],
                    });
                    let speed = CUT_SPEEDS[s.speed_ix.clamp(0, 3) as usize];
                    if (speed - 1.0).abs() > 1e-6 {
                        c["speed"] = serde_json::json!(speed);
                    }
                    c
                }
                1 => {
                    let mut c = serde_json::json!({
                        "kind": "still",
                        "job_id": s.job_id,
                        "dur_s": CUT_DURS_S[s.dur_ix.clamp(0, 3) as usize],
                    });
                    let zoom = CUT_ZOOM_TO[s.zoom_ix.clamp(0, 2) as usize];
                    if zoom > 1.0 {
                        c["zoom_to"] = serde_json::json!(zoom);
                    }
                    c
                }
                _ => serde_json::json!({
                    "kind": "card",
                    "dur_s": CUT_DURS_S[s.dur_ix.clamp(0, 3) as usize],
                    "card_color": CUT_CARD_COLORS[s.color_ix.clamp(0, 3) as usize],
                }),
            };
            if let Some(c) = caption {
                v["captions"] = c;
            }
            v
        })
        .collect();

    let mut style = serde_json::Map::new();
    match letterbox_ix {
        1 => {
            style.insert("letterbox_frac".into(), serde_json::json!(0.12));
        }
        2 => {
            style.insert("letterbox_frac".into(), serde_json::json!(0.12));
            style.insert("letterbox_reveal_s".into(), serde_json::json!(1.5));
        }
        _ => {}
    }
    if loudnorm {
        style.insert("loudnorm".into(), serde_json::json!(true));
    }

    let mut body = serde_json::json!({
        "version": 1,
        "clips": clips,
        "note": format!("cutting room · {} segments", segs.len()),
    });
    if !style.is_empty() {
        body["style"] = Value::Object(style);
    }
    match fades_ix {
        1 => {
            body["video_fade_in_s"] = serde_json::json!(0.3);
            body["video_fade_out_s"] = serde_json::json!(0.3);
            body["audio_fade_in_s"] = serde_json::json!(0.3);
            body["audio_fade_out_s"] = serde_json::json!(0.5);
        }
        2 => {
            body["video_fade_in_s"] = serde_json::json!(0.75);
            body["video_fade_out_s"] = serde_json::json!(0.75);
            body["audio_fade_in_s"] = serde_json::json!(0.5);
            body["audio_fade_out_s"] = serde_json::json!(1.0);
        }
        _ => {}
    }
    if let Some(id) = music {
        body["music"] = serde_json::json!({
            "job_id": id,
            "gain_db": -8.0,
            "fade_in_s": 0.3,
            "fade_out_s": 0.8,
        });
    }
    body
}

/// Re-project the edit list into the Slint model + the summary label.
pub(crate) fn cut_project(ui: &AppWindow) {
    let (rows, total) = CUT_SEGS.with(|s| {
        let segs = s.borrow(UiThread::current());
        let music = CUT_MUSIC.with(|m| m.borrow(UiThread::current()).is_some());
        let rows: Vec<CutSegItem> = segs
            .iter()
            .map(|seg| {
                let thumb = (!seg.job_id.is_empty())
                    .then(|| imagine_thumb_for(&seg.job_id))
                    .flatten();
                CutSegItem {
                    kind: seg.kind as i32,
                    id: seg.job_id.as_str().into(),
                    label: seg.label.as_str().into(),
                    detail: cut_detail(seg).into(),
                    caption: seg.caption.as_str().into(),
                    has_thumb: thumb.is_some(),
                    thumb: thumb.unwrap_or_default(),
                    in_s: seg.in_s,
                    out_s: seg.out_s,
                    gain_ix: seg.gain_ix,
                    speed_ix: seg.speed_ix,
                    dur_ix: seg.dur_ix,
                    zoom_ix: seg.zoom_ix,
                    color_ix: seg.color_ix,
                }
            })
            .collect();
        (rows, cut_total_label(&segs, music))
    });
    CUT_MODEL.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            model.set_vec(rows);
        }
    });
    ui.set_imagine_cut_total(total.into());
    ui.set_imagine_cut_music_label(
        CUT_MUSIC
            .with(|m| {
                m.borrow(UiThread::current())
                    .as_ref()
                    .map(|(_, l)| l.clone())
            })
            .unwrap_or_default()
            .into(),
    );
}

/// Apply one editor verb to the selected segment. Stepper deltas clamp sanely;
/// unknown fields are ignored (a UI/Rust drift shows as a no-op, not a panic).
pub(crate) fn cut_apply(seg: &mut CutSeg, field: &str, value: &str) {
    let num = value.parse::<f32>().unwrap_or(0.0);
    match field {
        "in" => seg.in_s = (seg.in_s + num).max(0.0),
        "out" => {
            // out steps from its current point; stepping down through in_s
            // reopens the clip (0 = full remaining).
            let base = if seg.out_s > 0.0 { seg.out_s } else { seg.in_s };
            let next = base + num;
            seg.out_s = if next > seg.in_s { next } else { 0.0 };
        }
        "gain" => seg.gain_ix = num as i32,
        "speed" => seg.speed_ix = num as i32,
        "dur" => seg.dur_ix = num as i32,
        "zoom" => seg.zoom_ix = num as i32,
        "color" => seg.color_ix = num as i32,
        "caption" => seg.caption = value.trim().chars().take(120).collect(),
        "caption-clear" => seg.caption.clear(),
        _ => {}
    }
}

/// Data-URL mime for a sonus track by extension — the import route derives the
/// stored extension from the filename hint, so this only needs to be sane.
pub(crate) fn sonus_mime_for_name(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "opus" => "audio/opus",
        _ => "audio/wav",
    }
}

/// Build the image-edit request (A4): up to 3 `library:` refs, model left to
/// the server's edit default (the gen chips' aliases don't apply). Pure.
pub(crate) fn imagine_edit_body(prompt: &str, n: u32, sources: &[(String, String)]) -> Value {
    let images: Vec<Value> = sources
        .iter()
        .take(3)
        .map(|(id, _)| Value::String(format!("library:{id}")))
        .collect();
    serde_json::json!({ "prompt": prompt, "images": images, "n": n })
}

/// Re-project the edit-source list into its chip row model.
pub(crate) fn edit_sources_project(ui: &AppWindow) {
    let rows: Vec<ImageItem> = EDIT_SOURCES.with(|s| {
        s.borrow(UiThread::current())
            .iter()
            .map(|(id, stem)| ImageItem {
                name: stem.as_str().into(),
                path: id.as_str().into(),
            })
            .collect()
    });
    let n = rows.len() as i32;
    EDIT_SOURCES_MODEL.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            model.set_vec(rows);
        }
    });
    ui.set_imagine_edit_count(n);
}

/// The brief handed to APEX when the human hits "ask APEX to compose" —
/// a plain queued user_prompt (the occipital-steer idiom: rides the WS through
/// the TurnGate, so it can never race an in-flight turn).
pub(crate) fn cut_compose_prompt(total: &str) -> String {
    format!(
        "(cutting room) I'm editing a video in the Imagine window ({}). \
         Compose a music bed for it with your sonus tools — something short and \
         cinematic that fits the cut. When the track has rendered into the sonus \
         library, tell me its filename; I'll score the cut with it from the \
         🎵 SCORE picker.",
        if total.is_empty() {
            "empty timeline so far"
        } else {
            total
        }
    )
}

// ── Imagine video player (A1, docs/imagine-studio.md) ─────────────────────────
// Slint has no video element; the player is a hand-rolled ffmpeg pipeline on
// three field-proven idioms: fetch-then-decode (clips are 2–20 MB; upstream has
// no Range and doesn't need it), `ffmpeg -f rawvideo` frames → a bounded
// channel → a Slint Timer painting SharedPixelBuffers (the thermal-heatmap
// idiom), and audio demuxed by a second ffmpeg piped into `aplay` (the
// client-side voice idiom). Clips are 4–15 s, so starting both pipelines
// together bounds AV drift to tens of ms — no sync engine, on purpose.
// Decode happens AT WINDOW SIZE (never native res) — that's the old-hardware
// story. ffmpeg CLI only; gstreamer/libav bindings are a locked-decision no.

/// One decoded frame (or end-of-stream) crossing decoder → Slint thread.
pub(crate) enum PlayerMsg {
    Frame(u32, u32, Vec<u8>),
    End,
}

/// Playback generation counter — bumping it orphans every in-flight decoder
/// loop (they check before sending), so stop/replay/new-selection can't race.
pub(crate) static IMAGINE_PLAY_GEN: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
/// Live pipeline children (video ffmpeg, audio ffmpeg, aplay) — killed on stop.
pub(crate) static PLAYER_PROCS: std::sync::Mutex<Vec<tokio::process::Child>> =
    std::sync::Mutex::new(Vec::new());

thread_local! {
    pub(crate) static IMAGINE_JOBS: UiCell<Option<Rc<slint::VecModel<ImagineJobItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static IMAGINE_PROMPT_FILES: UiCell<Option<Rc<slint::VecModel<ImageItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static CUT_SEGS: UiCell<Vec<CutSeg>> = const { UiCell::new(Vec::new()) };
    pub(crate) static CUT_MODEL: UiCell<Option<Rc<slint::VecModel<CutSegItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static CUT_MUSIC: UiCell<Option<(String, String)>> =
        const { UiCell::new(None) };
    pub(crate) static CUT_SONUS_IMPORTED: UiCell<HashMap<String, String>> =
        UiCell::new(HashMap::new());
    pub(crate) static EDIT_SOURCES: UiCell<Vec<(String, String)>> =
        const { UiCell::new(Vec::new()) };
    pub(crate) static EDIT_SOURCES_MODEL: UiCell<Option<Rc<slint::VecModel<ImageItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static IMAGINE_THUMBS: UiCell<ThumbCache> = UiCell::new(ThumbCache::new());
    pub(crate) static PLAYER_TIMER: UiCell<Option<slint::Timer>> = const { UiCell::new(None) };
    pub(crate) static PLAYER_RX: UiCell<Option<tokio::sync::mpsc::Receiver<PlayerMsg>>> =
        const { UiCell::new(None) };
    pub(crate) static PLAYER_CLOCK: UiCell<Option<(std::time::Instant, f32, f32, u64)>> =
        const { UiCell::new(None) };
    pub(crate) static IMAGINE_CLIP: UiCell<Option<(std::path::PathBuf, f32, u32, u32)>> =
        const { UiCell::new(None) };
}

/// Playback decode rate — constant regardless of source (`fps=` filter), so
/// pacing math is trivial and slow nodes drop frames instead of drifting.
pub(crate) const IMAGINE_PLAY_FPS: f32 = 24.0;

pub(crate) fn imagine_cache_dir() -> std::path::PathBuf {
    let base = std::env::var("XDG_CACHE_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
            std::path::Path::new(&home).join(".cache")
        });
    base.join("apexos-rs").join("imagine")
}

/// Fit (src_w, src_h) into (max_w, max_h) preserving aspect, both dims rounded
/// DOWN to even (yuv/rawvideo requirement — the cutting-room pitfall). Pure.
pub(crate) fn fit_dims(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 || max_w < 2 || max_h < 2 {
        return (2, 2);
    }
    let scale = (max_w as f64 / src_w as f64)
        .min(max_h as f64 / src_h as f64)
        .min(1.0);
    let w = ((src_w as f64 * scale) as u32).max(2) & !1;
    let h = ((src_h as f64 * scale) as u32).max(2) & !1;
    (w, h)
}

/// Parse `ffprobe -show_entries stream=width,height:format=duration` CSV output
/// (one value per line, in that order once streams precede format). Pure.
pub(crate) fn parse_ffprobe_video(out: &str) -> Option<(u32, u32, f32)> {
    let mut w = None;
    let mut h = None;
    let mut dur = None;
    for tok in out.split(['\n', ',']).map(str::trim) {
        if tok.is_empty() || tok == "N/A" {
            continue;
        }
        if let Ok(i) = tok.parse::<u32>() {
            if w.is_none() {
                w = Some(i);
            } else if h.is_none() {
                h = Some(i);
            }
        } else if let Ok(f) = tok.parse::<f32>() {
            if dur.is_none() && f > 0.0 {
                dur = Some(f);
            }
        }
    }
    Some((w?, h?, dur.unwrap_or(0.0)))
}

/// ffprobe the clip: (width, height, duration_s). None = ffprobe missing/failed.
pub(crate) async fn imagine_probe_video(path: &std::path::Path) -> Option<(u32, u32, f32)> {
    let out = tokio::process::Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-show_entries",
            "format=duration",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .await
        .ok()?;
    parse_ffprobe_video(&String::from_utf8_lossy(&out.stdout))
}

/// Download a job's content into the imagine cache (skip when already there).
pub(crate) async fn imagine_download_clip(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    job_id: &str,
) -> Result<std::path::PathBuf, String> {
    if job_id.is_empty()
        || job_id.len() > 80
        || !job_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("invalid imagine job_id".into());
    }
    let dir = imagine_cache_dir();
    let path = dir.join(format!("{job_id}.mp4"));
    if tokio::fs::metadata(&path)
        .await
        .map(|m| m.len() > 0)
        .unwrap_or(false)
    {
        return Ok(path);
    }
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("cache dir: {e}"))?;
    let resp = imagine_auth(
        client.get(format!("{base}/v1/library/{job_id}/content")),
        token,
    )
    .timeout(std::time::Duration::from_secs(60))
    .send()
    .await
    .map_err(|e| format!("fetch failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("content HTTP {}", resp.status().as_u16()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read failed: {e}"))?;
    let tmp = dir.join(format!(".{job_id}.tmp"));
    tokio::fs::write(&tmp, &bytes)
        .await
        .map_err(|e| format!("cache write: {e}"))?;
    tokio::fs::rename(&tmp, &path)
        .await
        .map_err(|e| format!("cache rename: {e}"))?;
    Ok(path)
}

/// One decoded RGBA frame at (w, h) — the poster. Uses the same rawvideo path
/// as playback so a poster failing = playback would have failed too (honest).
pub(crate) async fn imagine_poster(
    path: &std::path::Path,
    w: u32,
    h: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let out = tokio::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-vf",
            &format!("scale={w}:{h}"),
            "-",
        ])
        .output()
        .await
        .ok()?;
    let need = usize::try_from((w as u64).checked_mul(h as u64)?.checked_mul(4)?).ok()?;
    if out.stdout.len() < need {
        return None;
    }
    Some((w, h, out.stdout[..need].to_vec()))
}

/// Kill every live pipeline child and orphan in-flight decoder loops.
pub(crate) fn imagine_player_kill() {
    IMAGINE_PLAY_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut procs) = PLAYER_PROCS.lock() {
        for child in procs.iter_mut() {
            let _ = child.start_kill();
        }
        procs.clear();
    }
}

/// Spawn the two pipelines for `path` at (w, h): rawvideo frames → the channel,
/// and demuxed audio → `aplay` (best-effort — a node without audio still plays
/// video). Runs on the tokio runtime; `gen` orphans it when playback stops.
pub(crate) fn imagine_spawn_pipelines(
    rt: &tokio::runtime::Handle,
    path: std::path::PathBuf,
    w: u32,
    h: u32,
    r#gen: u64,
    tx: tokio::sync::mpsc::Sender<PlayerMsg>,
) {
    rt.spawn(async move {
        use tokio::io::AsyncReadExt;

        // Video: constant-fps rawvideo stream at display size.
        let mut video = match tokio::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "quiet", "-i"])
            .arg(&path)
            .args([
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgba",
                "-vf",
                &format!("scale={w}:{h},fps={IMAGINE_PLAY_FPS}"),
                "-an",
                "-",
            ])
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                eprintln!("[imagine] ffmpeg spawn failed: {e}");
                let _ = tx.send(PlayerMsg::End).await;
                return;
            }
        };
        let mut stdout = match video.stdout.take() {
            Some(s) => s,
            None => {
                let _ = tx.send(PlayerMsg::End).await;
                return;
            }
        };

        // Audio: second ffmpeg demuxes to WAV, piped straight into aplay.
        // Best-effort — desktop PipeWire and kiosk ALSA both reach aplay (the
        // voice-arc idiom); failure just means a silent clip.
        let audio = tokio::process::Command::new("ffmpeg")
            .args(["-nostdin", "-v", "quiet", "-i"])
            .arg(&path)
            .args(["-vn", "-f", "wav", "-"])
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        if let Ok(mut ff_audio) = audio {
            if let Some(a_stdio) = ff_audio
                .stdout
                .take()
                .and_then(|out| out.into_owned_fd().ok())
                .map(std::process::Stdio::from)
            {
                match tokio::process::Command::new("aplay")
                    .arg("-q")
                    .stdin(a_stdio)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .kill_on_drop(true)
                    .spawn()
                {
                    Ok(aplay) => {
                        if let Ok(mut procs) = PLAYER_PROCS.lock() {
                            procs.push(ff_audio);
                            procs.push(aplay);
                        }
                    }
                    Err(_) => {
                        let _ = ff_audio.start_kill();
                    }
                }
            }
        }

        // The video child handle joins the kill list too (stdout stays here).
        if let Ok(mut procs) = PLAYER_PROCS.lock() {
            procs.push(video);
        }

        let frame_len = (w * h * 4) as usize;
        let mut buf = vec![0u8; frame_len];
        loop {
            if IMAGINE_PLAY_GEN.load(std::sync::atomic::Ordering::SeqCst) != r#gen {
                return; // orphaned — a newer playback owns the stage
            }
            match stdout.read_exact(&mut buf).await {
                Ok(_) => {
                    if tx.send(PlayerMsg::Frame(w, h, buf.clone())).await.is_err() {
                        return;
                    }
                }
                Err(_) => {
                    let _ = tx.send(PlayerMsg::End).await;
                    return;
                }
            }
        }
    });
}

/// mm:ss for the progress line.
pub(crate) fn imagine_clock(t: f32) -> String {
    let s = t.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// Stop playback (Slint thread): kill pipelines, stop the paint timer, drop the
/// channel + clock. `state` is what the stage shows after ("idle" | "ended" —
/// ended keeps the last frame up and offers replay).
pub(crate) fn imagine_player_reset(ui: &AppWindow, state: &str) {
    imagine_player_kill();
    PLAYER_TIMER.with(|t| {
        if let Some(timer) = t.borrow_mut(UiThread::current()).take() {
            timer.stop();
        }
    });
    PLAYER_RX.with(|r| r.borrow_mut(UiThread::current()).take());
    PLAYER_CLOCK.with(|c| c.borrow_mut(UiThread::current()).take());
    ui.set_imagine_video_state(state.into());
}

/// One paint tick (Slint thread, ~40 ms): drain frames due by the wall clock —
/// slow decode drops frames and catches up instead of drifting against audio —
/// paint the newest, update progress, and close the stage on end-of-stream.
pub(crate) fn imagine_player_tick(ui: &AppWindow) {
    let Some((start, fps, dur, mut shown)) = PLAYER_CLOCK.with(|c| *c.borrow(UiThread::current()))
    else {
        return;
    };
    let due = (start.elapsed().as_secs_f32() * fps) as u64;
    let mut latest: Option<(u32, u32, Vec<u8>)> = None;
    let mut ended = false;
    PLAYER_RX.with(|r| {
        if let Some(rx) = r.borrow_mut(UiThread::current()).as_mut() {
            while shown <= due {
                match rx.try_recv() {
                    Ok(PlayerMsg::Frame(w, h, px)) => {
                        latest = Some((w, h, px));
                        shown += 1;
                    }
                    Ok(PlayerMsg::End) => {
                        ended = true;
                        break;
                    }
                    Err(_) => break,
                }
            }
        }
    });
    if let Some((w, h, px)) = latest {
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&px, w, h);
        ui.set_imagine_preview(slint::Image::from_rgba8(buf));
    }
    let t = start.elapsed().as_secs_f32().min(dur.max(0.01));
    if dur > 0.0 {
        ui.set_imagine_video_progress((t / dur).min(1.0));
    }
    ui.set_imagine_video_time(format!("{} / {}", imagine_clock(t), imagine_clock(dur)).into());
    PLAYER_CLOCK.with(|c| {
        if let Some(s) = c.borrow_mut(UiThread::current()).as_mut() {
            s.3 = shown;
        }
    });
    if ended {
        imagine_player_reset(ui, "ended");
        ui.set_imagine_video_progress(1.0);
    }
}

/// Ask agentd for the node's Imaginarium reach (`GET /api/imaginarium`, gated —
/// works with the admin token AND a minted login session) and store it. This is
/// the no-env-token path: desktop never sees 0600 /etc/agentd/env, and the
/// kiosk unit only loads ui.env (SA-13). agentd serves the systemd-parsed
/// values, immune to shell-quoting/dup-line footguns. Called only when the
/// env token is absent; per-var env still wins.
/// Returns true when a non-empty token landed.
pub(crate) async fn imagine_fetch_reach(client: &reqwest::Client, http_base: &str) -> bool {
    let v = json_get(client, format!("{http_base}/api/imaginarium")).await;
    let url = v
        .get("url")
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .unwrap_or_default();
    let token = v
        .get("token")
        .and_then(Value::as_str)
        .map(imagine_token_clean)
        .unwrap_or_default();
    if token.is_empty() {
        return false;
    }
    let env_url_set = std::env::var("IMAGINARIUM_URL")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false);
    if let Ok(mut g) = imagine_reach_cell().lock() {
        if !url.is_empty() && !env_url_set {
            g.0 = url;
        }
        g.1 = token;
    }
    true
}

pub(crate) fn wire_imagine(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let tx = &shared.ws_tx;
    {
        let (b, t) = imagine_reach();
        ui.set_imagine_node_url(b.into());
        if t.is_empty() {
            // Desktop path: ask agentd once at boot (post-login re-exec has the
            // agentd token, so this succeeds exactly when it can). A refresh
            // click retries it, so a race here only costs one ⟳.
            let client = Arc::clone(&http_client);
            let hb = http_base.clone();
            let uw = ui.as_weak();
            rt.spawn(async move {
                if imagine_fetch_reach(&client, &hb).await {
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw.upgrade() {
                            ui.set_imagine_node_url(imagine_reach().0.into());
                            ui.invoke_refresh_imagine();
                        }
                    })
                    .ok();
                }
            });
        }
    }

    {
        let rt_h = rt.clone();
        let agentd_client = Arc::clone(&http_client);
        let agentd_base = http_base.clone();
        let uw = ui.as_weak();
        ui.on_refresh_imagine(move || {
            let agentd_client = Arc::clone(&agentd_client);
            let agentd_base = agentd_base.clone();
            let uw = uw.clone();
            let rt_h2 = rt_h.clone();
            rt_h.spawn(async move {
                // Token still missing (pre-login boot raced, or agentd had none
                // yet) → retry the agentd reach before giving an honest state.
                if imagine_reach().1.is_empty() {
                    imagine_fetch_reach(&agentd_client, &agentd_base).await;
                }
                let (base, token) = imagine_reach();
                let outcome = if token.is_empty() {
                    Err("unconfigured".to_string())
                } else {
                    imagine_fetch_jobs(&reqwest::Client::new(), &base, &token).await
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_imagine_node_url(base.into());
                        apply_imagine_rows(&ui, &outcome);
                        // Backfill U3 posters for rows that don't have one yet.
                        imagine_thumb_backfill(&rt_h2, ui.as_weak());
                    }
                })
                .ok();
            });
        });
    }

    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_generate(move |prompt, model, aspect, n| {
            // Armed edit sources reroute this submit to /v1/images/edits (A4).
            // Thread-local read happens HERE — never inside the tokio task.
            let edit_sources = EDIT_SOURCES.with(|s| s.borrow(UiThread::current()).clone());
            let editing = !edit_sources.is_empty();
            // Busy state lands immediately — this callback runs on the Slint thread.
            if let Some(ui) = uw.upgrade() {
                ui.set_imagine_busy(true);
                ui.set_imagine_note(
                    if editing {
                        "✎ editing…"
                    } else {
                        "generating…"
                    }
                    .into(),
                );
            }
            let (prompt, model, aspect) =
                (prompt.to_string(), model.to_string(), aspect.to_string());
            let n = n.max(1) as u32;
            let uw = uw.clone();
            rt_h.spawn(async move {
                let (base, token) = imagine_reach();
                let client = reqwest::Client::new();
                let result = if token.is_empty() {
                    Err("no token — see docs/imaginarium.md".to_string())
                } else if editing {
                    let body = imagine_edit_body(&prompt, n, &edit_sources);
                    imagine_post_job(&client, &base, &token, "/v1/images/edits", &body).await
                } else {
                    imagine_generate_call(&client, &base, &token, &prompt, &model, &aspect, n).await
                };
                let (note, preview, job_id, failed) = match &result {
                    Ok(job) => {
                        let status = job.get("status").and_then(Value::as_str).unwrap_or("");
                        let id = job
                            .get("job_id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if status == "done" && !id.is_empty() {
                            match imagine_fetch_preview(&client, &base, &token, &id).await {
                                Ok(px) => (imagine_done_note(job, n), Some(px), id, false),
                                Err(e) => {
                                    (format!("generated, preview failed: {e}"), None, id, false)
                                }
                            }
                        } else {
                            let msg = job
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("job did not complete");
                            (format!("{status}: {msg}"), None, id, true)
                        }
                    }
                    Err(e) => (e.clone(), None, String::new(), true),
                };
                // The daemon's jobs list is the shared truth — refresh it either way.
                let rows = if token.is_empty() {
                    Err("unconfigured".to_string())
                } else {
                    imagine_fetch_jobs(&client, &base, &token).await
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_imagine_busy(false);
                        ui.set_imagine_note(note.into());
                        if let Some((w, h, rgba)) = preview {
                            // Fresh output owns the stage — stop any playback.
                            imagine_player_reset(&ui, "idle");
                            IMAGINE_CLIP.with(|c| c.borrow_mut(UiThread::current()).take());
                            let buf =
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &rgba, w, h,
                                );
                            ui.set_imagine_preview(slint::Image::from_rgba8(buf));
                            ui.set_imagine_preview_kind("image".into());
                            ui.set_imagine_prompt_input("".into());
                            if editing {
                                // The edit consumed its sources — disarm.
                                EDIT_SOURCES.with(|s| s.borrow_mut(UiThread::current()).clear());
                                edit_sources_project(&ui);
                            }
                        } else if failed {
                            ui.set_imagine_preview_kind("error".into());
                        }
                        if !job_id.is_empty() {
                            ui.set_imagine_selected_job(job_id.into());
                        }
                        apply_imagine_rows(&ui, &rows);
                    }
                })
                .ok();
            });
        });
    }

    // Video submit (A2): fire-and-poll. The POST returns in seconds (`no_wait`),
    // the watcher keeps the rail honest while xAI renders, and the finished clip
    // auto-arms the A1 player — unless the user moved on (etiquette).
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_generate_video(
            move |prompt, model, duration, res, aspect, src_id, src_kind| {
                let cinematic = src_kind.as_str() == "cinematic";
                if let Some(ui) = uw.upgrade() {
                    ui.set_imagine_busy(true);
                    ui.set_imagine_note(
                        if cinematic {
                            "✨ 1/2 — crafting the quality still…"
                        } else {
                            "submitting…"
                        }
                        .into(),
                    );
                }
                let (prompt, model, res, aspect) = (
                    prompt.to_string(),
                    model.to_string(),
                    res.to_string(),
                    aspect.to_string(),
                );
                let (src_id, src_kind) = (src_id.to_string(), src_kind.to_string());
                let rt_h2 = rt_h.clone();
                let uw = uw.clone();
                rt_h.spawn(async move {
                    let (base, token) = imagine_reach();
                    let client = reqwest::Client::new();
                    let result = if token.is_empty() {
                        Err("no token — see docs/imaginarium.md".to_string())
                    } else if src_kind == "cinematic" {
                        // T2I2V (André's pipeline, 2026-07-29): video-1.5 is
                        // I2V-only upstream — so craft a quality still from the
                        // prompt first (synchronous), then hand its library ref to
                        // v1.5 at 1080p. Two visible spends, one button.
                        let mut still =
                            serde_json::json!({ "prompt": prompt, "n": 1, "model": "quality" });
                        if !aspect.is_empty() && aspect != "default" {
                            still["aspect_ratio"] = Value::String(aspect.clone());
                        }
                        match imagine_post_job(
                            &client,
                            &base,
                            &token,
                            "/v1/images/generations",
                            &still,
                        )
                        .await
                        {
                            Ok(img) => {
                                let img_id = img
                                    .get("job_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                if img.get("status").and_then(Value::as_str) == Some("done")
                                    && !img_id.is_empty()
                                {
                                    let uw3 = uw.clone();
                                    slint::invoke_from_event_loop(move || {
                                        if let Some(ui) = uw3.upgrade() {
                                            ui.set_imagine_note(
                                                "✨ 2/2 — still crafted, v1.5 animating at 1080p…"
                                                    .into(),
                                            );
                                            ui.invoke_refresh_imagine();
                                        }
                                    })
                                    .ok();
                                    let (path, body) = imagine_video_body(
                                        &prompt, "1.5", duration, "1080p", &aspect, &img_id,
                                        "image",
                                    );
                                    imagine_post_job(&client, &base, &token, path, &body).await
                                } else {
                                    let msg = img
                                        .get("error")
                                        .and_then(Value::as_str)
                                        .unwrap_or("still generation did not complete");
                                    Err(format!("cinematic step 1 failed: {msg}"))
                                }
                            }
                            Err(e) => Err(format!("cinematic step 1 failed: {e}")),
                        }
                    } else {
                        let (path, body) = imagine_video_body(
                            &prompt, &model, duration, &res, &aspect, &src_id, &src_kind,
                        );
                        imagine_post_job(&client, &base, &token, path, &body).await
                    };
                    let rows = if token.is_empty() {
                        Err("unconfigured".to_string())
                    } else {
                        imagine_fetch_jobs(&client, &base, &token).await
                    };
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw.upgrade() {
                            ui.set_imagine_busy(false);
                            match &result {
                                Ok(job) => {
                                    let id = job
                                        .get("job_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    let status =
                                        job.get("status").and_then(Value::as_str).unwrap_or("");
                                    if status == "failed" {
                                        let msg = job
                                            .get("error")
                                            .and_then(Value::as_str)
                                            .unwrap_or("submit failed");
                                        ui.set_imagine_note(format!("failed: {msg}").into());
                                    } else {
                                        ui.set_imagine_note(
                                            "🎞 rendering upstream (~30–90s) — the rail tracks it"
                                                .into(),
                                        );
                                        // The chain is consumed by a successful hand-off.
                                        ui.set_imagine_chain_source("".into());
                                        ui.set_imagine_chain_kind("".into());
                                        ui.set_imagine_prompt_input("".into());
                                        if !id.is_empty() {
                                            ui.set_imagine_selected_job(id.clone().into());
                                            imagine_watch_job(&rt_h2, ui.as_weak(), id);
                                        }
                                    }
                                }
                                Err(e) => ui.set_imagine_note(e.as_str().into()),
                            }
                            apply_imagine_rows(&ui, &rows);
                        }
                    })
                    .ok();
                });
            },
        );
    }

    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_pick_job(move |id| {
            let id = id.to_string();
            let uw = uw.clone();
            // A new selection owns the stage — stop any running playback now
            // (we're on the Slint thread) so its frames can't paint over us.
            if let Some(ui) = uw.upgrade() {
                imagine_player_reset(&ui, "idle");
                ui.set_imagine_video_progress(0.0);
                ui.set_imagine_video_time("".into());
                if !id.is_empty() {
                    ui.set_imagine_note("fetching…".into());
                }
            }
            IMAGINE_CLIP.with(|c| c.borrow_mut(UiThread::current()).take());
            rt_h.spawn(async move {
                let (base, token) = imagine_reach();
                let client = reqwest::Client::new();
                let job = imagine_fetch_job(&client, &base, &token, &id).await;
                let mode = job
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let status = job
                    .get("status")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let err = job
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let prompt = job
                    .get("prompt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let is_image = mode.starts_with("image");
                let preview = if is_image && status == "done" {
                    imagine_fetch_preview(&client, &base, &token, &id)
                        .await
                        .ok()
                } else {
                    None
                };
                // Video-ish (video_* AND craft_export renders): fetch the clip
                // into the cache, probe it, decode a poster frame — playback is
                // then instant and offline. A probe/poster failure degrades to
                // the old "open the browser studio" note, honestly worded.
                // (path, duration, src_w, src_h, poster (w, h, rgba))
                type ClipPrep = (std::path::PathBuf, f32, u32, u32, (u32, u32, Vec<u8>));
                let mut clip: Option<ClipPrep> = None;
                let mut clip_err = String::new();
                if !is_image && !mode.is_empty() && status == "done" {
                    match imagine_download_clip(&client, &base, &token, &id).await {
                        Ok(path) => match imagine_probe_video(&path).await {
                            Some((sw, sh, dur)) if sw > 0 => {
                                let (pw, ph) = fit_dims(sw, sh, 960, 720);
                                match imagine_poster(&path, pw, ph).await {
                                    Some(poster) => clip = Some((path, dur, sw, sh, poster)),
                                    None => clip_err = "decode failed (ffmpeg?)".into(),
                                }
                            }
                            _ => clip_err = "probe failed (ffprobe missing?)".into(),
                        },
                        Err(e) => clip_err = e,
                    }
                }
                // A pending/running video job needs a driver: nothing on the
                // node advances a no_wait job by itself (GET /jobs/{id} is a DB
                // read) — so SELECTING a stuck job adopts it into the upstream
                // wait loop. Clicking a stale row heals it.
                let rendering = !is_image
                    && !mode.is_empty()
                    && matches!(status.as_str(), "pending" | "running");
                if rendering {
                    imagine_watch_job(&tokio::runtime::Handle::current(), uw.clone(), id.clone());
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_imagine_selected_job(id.into());
                        if let Some((w, h, rgba)) = preview {
                            let buf =
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &rgba, w, h,
                                );
                            ui.set_imagine_preview(slint::Image::from_rgba8(buf));
                            ui.set_imagine_preview_kind("image".into());
                            let note = if prompt.is_empty() {
                                status
                            } else {
                                format!("{status} · {prompt}")
                            };
                            ui.set_imagine_note(note.into());
                        } else if let Some((path, dur, sw, sh, (pw, ph, px))) = clip {
                            // The stage becomes a player: poster up, ▶ armed.
                            IMAGINE_CLIP.with(|c| {
                                *c.borrow_mut(UiThread::current()) = Some((path, dur, sw, sh))
                            });
                            let buf =
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &px, pw, ph,
                                );
                            ui.set_imagine_preview(slint::Image::from_rgba8(buf));
                            ui.set_imagine_preview_kind("video".into());
                            ui.set_imagine_video_state("ready".into());
                            ui.set_imagine_video_time(
                                format!("0:00 / {}", imagine_clock(dur)).into(),
                            );
                            let note = if prompt.is_empty() {
                                format!("{mode} · {status}")
                            } else {
                                format!("{mode} · {prompt}")
                            };
                            ui.set_imagine_note(note.into());
                        } else if !is_image && !mode.is_empty() {
                            ui.set_imagine_preview_kind("video".into());
                            ui.set_imagine_video_state(
                                if rendering { "rendering" } else { "idle" }.into(),
                            );
                            let tail = if !clip_err.is_empty() {
                                format!(" · {clip_err}")
                            } else if !err.is_empty() {
                                format!(" · {err}")
                            } else {
                                String::new()
                            };
                            ui.set_imagine_note(format!("{mode} · {status}{tail}").into());
                        } else {
                            ui.set_imagine_preview_kind("error".into());
                            let note = if err.is_empty() {
                                format!("{status} — no preview available")
                            } else {
                                err
                            };
                            ui.set_imagine_note(note.into());
                        }
                    }
                })
                .ok();
            });
        });
    }

    // Player transport: ▶ decodes at the CURRENT stage size (the old-hardware
    // rule — never native res), ⏹/replay reuse the cached clip instantly.
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_video_play(move |max_w, max_h| {
            let Some(ui) = uw.upgrade() else { return };
            let Some((path, dur, sw, sh)) =
                IMAGINE_CLIP.with(|c| c.borrow(UiThread::current()).clone())
            else {
                return;
            };
            imagine_player_reset(&ui, "idle");
            let r#gen = IMAGINE_PLAY_GEN.load(std::sync::atomic::Ordering::SeqCst);
            let (w, h) = fit_dims(sw, sh, max_w.max(64) as u32, max_h.max(64) as u32);
            let (tx, rx) = tokio::sync::mpsc::channel::<PlayerMsg>(8);
            imagine_spawn_pipelines(&rt_h, path, w, h, r#gen, tx);
            PLAYER_RX.with(|r| *r.borrow_mut(UiThread::current()) = Some(rx));
            PLAYER_CLOCK.with(|c| {
                *c.borrow_mut(UiThread::current()) =
                    Some((std::time::Instant::now(), IMAGINE_PLAY_FPS, dur, 0))
            });
            ui.set_imagine_video_state("playing".into());
            let uw_tick = ui.as_weak();
            let timer = slint::Timer::default();
            timer.start(
                slint::TimerMode::Repeated,
                std::time::Duration::from_millis(40),
                move || {
                    if let Some(ui) = uw_tick.upgrade() {
                        imagine_player_tick(&ui);
                    }
                },
            );
            PLAYER_TIMER.with(|t| *t.borrow_mut(UiThread::current()) = Some(timer));
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_imagine_video_stop(move || {
            if let Some(ui) = uw.upgrade() {
                imagine_player_reset(&ui, "ended");
            }
        });
    }

    // Prompt from file: list the workspace's text files via agentd (the twin of
    // the image-attach picker), and load a picked one into the prompt box — so
    // anything written INTO the system (agent notes, USB imports, uploads)
    // becomes generation fuel without retyping.
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.on_imagine_prompt_files_refresh(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = uw.clone();
            rt_h.spawn(async move {
                let body = json_get(&client, format!("{base}/api/workspace/texts")).await;
                let rows: Vec<(String, String)> = body
                    .get("texts")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(|t| {
                                Some((
                                    t.get("path")?.as_str()?.to_string(),
                                    t.get("name")?.as_str()?.to_string(),
                                ))
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                slint::invoke_from_event_loop(move || {
                    if uw.upgrade().is_some() {
                        IMAGINE_PROMPT_FILES.with(|m| {
                            if let Some(model) = m.borrow(UiThread::current()).as_ref() {
                                model.set_vec(
                                    rows.into_iter()
                                        .map(|(path, name)| ImageItem {
                                            path: path.into(),
                                            name: name.into(),
                                        })
                                        .collect::<Vec<_>>(),
                                );
                            }
                        });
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
        ui.on_imagine_prompt_load(move |path| {
            let path = path.to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = uw.clone();
            rt_h.spawn(async move {
                // The confined workspace download route; reqwest encodes the
                // query. Prompts are text — cap at 4 KB so a stray novel can't
                // flood the box (xAI prompts top out far below that).
                let text = match client
                    .get(format!("{base}/api/workspace/download"))
                    .query(&[("path", path.as_str())])
                    .timeout(std::time::Duration::from_secs(8))
                    .send()
                    .await
                {
                    Ok(resp) if resp.status().is_success() => resp.text().await.unwrap_or_default(),
                    _ => String::new(),
                };
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if text.trim().is_empty() {
                            ui.set_imagine_note(format!("couldn't read {name}").into());
                        } else {
                            let mut t = text.trim().to_string();
                            let truncated = t.chars().count() > 4000;
                            if truncated {
                                t = t.chars().take(4000).collect();
                            }
                            ui.set_imagine_prompt_input(t.into());
                            ui.set_imagine_note(
                                format!(
                                    "📄 prompt loaded from {name}{}",
                                    if truncated {
                                        " (truncated to 4k chars)"
                                    } else {
                                        ""
                                    }
                                )
                                .into(),
                            );
                        }
                    }
                })
                .ok();
            });
        });
    }

    // ── Image-edit sources (A4) ──────────────────────────────────────────────
    // ✎ EDIT on a previewed image arms it as a source (≤3, deduped); the next
    // image-mode GENERATE routes to /v1/images/edits with library: refs.
    {
        let uw = ui.as_weak();
        ui.on_imagine_edit_add(move |id| {
            let Some(ui) = uw.upgrade() else { return };
            let id = id.to_string();
            // Label from the rail row (prompt stem, else model) — no refetch.
            let stem: String = IMAGINE_JOBS
                .with(|m| {
                    use slint::Model as _;
                    m.borrow(UiThread::current()).as_ref().and_then(|model| {
                        model.iter().find(|r| r.id.as_str() == id).map(|r| {
                            if r.prompt.is_empty() {
                                r.model
                            } else {
                                r.prompt
                            }
                        })
                    })
                })
                .map(|s| s.to_string().chars().take(18).collect())
                .unwrap_or_else(|| id.chars().take(8).collect());
            let outcome = EDIT_SOURCES.with(|s| {
                let mut list = s.borrow_mut(UiThread::current());
                if list.iter().any(|(i, _)| *i == id) {
                    "already a source"
                } else if list.len() >= 3 {
                    "edit takes at most 3 sources"
                } else {
                    list.push((id.clone(), stem.clone()));
                    "armed"
                }
            });
            if outcome == "armed" {
                ui.set_imagine_gen_mode("image".into());
                ui.set_imagine_note(format!("✎ source armed: {stem}").into());
            } else {
                ui.set_imagine_note(outcome.into());
            }
            edit_sources_project(&ui);
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_imagine_edit_remove(move |id| {
            if let Some(ui) = uw.upgrade() {
                EDIT_SOURCES.with(|s| {
                    s.borrow_mut(UiThread::current())
                        .retain(|(i, _)| i.as_str() != id.as_str())
                });
                edit_sources_project(&ui);
            }
        });
    }

    // ── The Cutting Room callbacks (A5) ──────────────────────────────────────
    // Add: the rail row's mode can't tell an audio import from a video craft
    // (both craft_export) — fetch the job once and route by the REAL asset
    // kind: video→clip, image→still, audio→music bed.
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_cut_add(move |id| {
            let id = id.to_string();
            let uw = uw.clone();
            rt_h.spawn(async move {
                let (base, token) = imagine_reach();
                let client = reqwest::Client::new();
                let job = imagine_fetch_job(&client, &base, &token, &id).await;
                slint::invoke_from_event_loop(move || {
                    let Some(ui) = uw.upgrade() else { return };
                    let status = job.get("status").and_then(Value::as_str).unwrap_or("");
                    if status != "done" {
                        ui.set_imagine_note("only finished jobs can join the cut".into());
                        return;
                    }
                    let kind = job
                        .get("assets")
                        .and_then(|a| a.get(0))
                        .and_then(|a| a.get("kind"))
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let label: String = job
                        .get("prompt")
                        .and_then(Value::as_str)
                        .filter(|p| !p.is_empty())
                        .unwrap_or("untitled")
                        .chars()
                        .take(26)
                        .collect();
                    match kind {
                        "video" => {
                            CUT_SEGS.with(|s| {
                                s.borrow_mut(UiThread::current())
                                    .push(CutSeg::clip(&id, &label))
                            });
                            ui.set_imagine_cut_selected(
                                CUT_SEGS.with(|s| s.borrow(UiThread::current()).len() as i32 - 1),
                            );
                            ui.set_imagine_note(format!("🎞 added: {label}").into());
                        }
                        "image" => {
                            CUT_SEGS.with(|s| {
                                s.borrow_mut(UiThread::current())
                                    .push(CutSeg::still(&id, &label))
                            });
                            ui.set_imagine_cut_selected(
                                CUT_SEGS.with(|s| s.borrow(UiThread::current()).len() as i32 - 1),
                            );
                            ui.set_imagine_note(format!("🖼 added as still: {label}").into());
                        }
                        "audio" => {
                            CUT_MUSIC.with(|m| {
                                *m.borrow_mut(UiThread::current()) =
                                    Some((id.clone(), label.clone()))
                            });
                            ui.set_imagine_note(format!("🎵 music bed set: {label}").into());
                        }
                        other => {
                            ui.set_imagine_note(
                                format!("can't cut this job (asset kind {other:?})").into(),
                            );
                            return;
                        }
                    }
                    cut_project(&ui);
                })
                .ok();
            });
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_imagine_cut_remove(move |ix| {
            if let Some(ui) = uw.upgrade() {
                CUT_SEGS.with(|s| {
                    let mut segs = s.borrow_mut(UiThread::current());
                    let ix = ix as usize;
                    if ix < segs.len() {
                        segs.remove(ix);
                    }
                });
                let len = CUT_SEGS.with(|s| s.borrow(UiThread::current()).len() as i32);
                if ui.get_imagine_cut_selected() >= len {
                    ui.set_imagine_cut_selected(len - 1);
                }
                cut_project(&ui);
            }
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_imagine_cut_move(move |ix, delta| {
            if let Some(ui) = uw.upgrade() {
                let moved = CUT_SEGS.with(|s| {
                    let mut segs = s.borrow_mut(UiThread::current());
                    let from = ix as usize;
                    let to = ix + delta;
                    if from < segs.len() && to >= 0 && (to as usize) < segs.len() {
                        segs.swap(from, to as usize);
                        true
                    } else {
                        false
                    }
                });
                if moved {
                    if ui.get_imagine_cut_selected() == ix {
                        ui.set_imagine_cut_selected(ix + delta);
                    }
                    cut_project(&ui);
                }
            }
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_imagine_cut_add_card(move || {
            if let Some(ui) = uw.upgrade() {
                CUT_SEGS.with(|s| s.borrow_mut(UiThread::current()).push(CutSeg::card()));
                ui.set_imagine_cut_selected(
                    CUT_SEGS.with(|s| s.borrow(UiThread::current()).len() as i32 - 1),
                );
                cut_project(&ui);
            }
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_imagine_cut_set(move |field, value| {
            if let Some(ui) = uw.upgrade() {
                let sel = ui.get_imagine_cut_selected();
                CUT_SEGS.with(|s| {
                    let mut segs = s.borrow_mut(UiThread::current());
                    if sel >= 0 {
                        if let Some(seg) = segs.get_mut(sel as usize) {
                            cut_apply(seg, field.as_str(), value.as_str());
                        }
                    }
                });
                cut_project(&ui);
            }
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_imagine_cut_music_clear(move || {
            if let Some(ui) = uw.upgrade() {
                CUT_MUSIC.with(|m| m.borrow_mut(UiThread::current()).take());
                cut_project(&ui);
            }
        });
    }
    // Score with Sonus (A6): stream the track from agentd, import it into the
    // imaginarium library as audio (the U2a coverage), and set it as the bed.
    // A session cache keeps re-scoring from duplicating imports.
    {
        let rt_h = rt.clone();
        let agentd_client = Arc::clone(&http_client);
        let agentd_base = http_base.clone();
        let uw = ui.as_weak();
        ui.on_imagine_cut_score(move |name| {
            let name = name.to_string();
            let stem: String = name
                .rsplit('/')
                .next()
                .unwrap_or(&name)
                .trim_end_matches(".wav")
                .trim_end_matches(".mp3")
                .chars()
                .take(26)
                .collect();
            // Already imported this session → just point the bed at it
            // (thread-locals are main-thread; the check happens HERE, not in
            // the task).
            let cached =
                CUT_SONUS_IMPORTED.with(|c| c.borrow(UiThread::current()).get(&name).cloned());
            if let Some(id) = cached {
                if let Some(ui) = uw.upgrade() {
                    CUT_MUSIC
                        .with(|m| *m.borrow_mut(UiThread::current()) = Some((id, stem.clone())));
                    ui.set_imagine_note(format!("🎵 scored with {stem}").into());
                    cut_project(&ui);
                }
                return;
            }
            if let Some(ui) = uw.upgrade() {
                ui.set_imagine_note(format!("🎵 bringing in {name}…").into());
            }
            let agentd_client = Arc::clone(&agentd_client);
            let agentd_base = agentd_base.clone();
            let uw = uw.clone();
            rt_h.spawn(async move {
                let outcome: Result<(String, String), String> = async {
                    let stem = stem.clone();
                    // Stream the bytes off agentd (traversal-guarded route).
                    let resp = agentd_client
                        .get(format!("{agentd_base}/api/sonus/stream"))
                        .query(&[("name", name.as_str())])
                        .timeout(std::time::Duration::from_secs(60))
                        .send()
                        .await
                        .map_err(|e| format!("sonus stream failed: {e}"))?;
                    if !resp.status().is_success() {
                        return Err(format!("sonus stream HTTP {}", resp.status().as_u16()));
                    }
                    let bytes = resp
                        .bytes()
                        .await
                        .map_err(|e| format!("sonus read failed: {e}"))?;
                    if bytes.len() > 38 * 1024 * 1024 {
                        return Err(
                            "track is over the 38 MB import ceiling — trim it in Audio first"
                                .into(),
                        );
                    }
                    use base64::Engine as _;
                    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                    let body = serde_json::json!({
                        "data": format!("data:{};base64,{b64}", sonus_mime_for_name(&name)),
                        "filename": name,
                        "note": format!("sonus · {name}"),
                    });
                    let (base, token) = imagine_reach();
                    if token.is_empty() {
                        return Err("no imaginarium token — see docs/imaginarium.md".into());
                    }
                    let job = imagine_post_job(
                        &reqwest::Client::new(),
                        &base,
                        &token,
                        "/v1/library/import",
                        &body,
                    )
                    .await?;
                    let id = job
                        .get("job_id")
                        .and_then(Value::as_str)
                        .ok_or("import gave no job id")?
                        .to_string();
                    Ok((id, stem))
                }
                .await;
                let name2 = name.clone();
                slint::invoke_from_event_loop(move || {
                    let Some(ui) = uw.upgrade() else { return };
                    match outcome {
                        Ok((id, stem)) => {
                            CUT_SONUS_IMPORTED.with(|c| {
                                c.borrow_mut(UiThread::current())
                                    .insert(name2.clone(), id.clone());
                            });
                            CUT_MUSIC.with(|m| {
                                *m.borrow_mut(UiThread::current()) = Some((id, stem.clone()))
                            });
                            ui.set_imagine_note(format!("🎵 scored with {stem}").into());
                            cut_project(&ui);
                            ui.invoke_refresh_imagine();
                        }
                        Err(e) => ui.set_imagine_note(format!("score failed: {e}").into()),
                    }
                })
                .ok();
            });
        });
    }
    // "🎵 ask APEX to compose" — the steer idiom: a queued user_prompt through
    // the WS TurnGate. The brief lands in chat; new tracks appear in the picker.
    {
        let tx_score = tx.clone();
        let uw = ui.as_weak();
        ui.on_imagine_cut_score_compose(move || {
            let Some(ui) = uw.upgrade() else { return };
            let total = ui.get_imagine_cut_total().to_string();
            clear_face_hold();
            maybe_push_time_divider();
            push_message(MessageItem {
                role: "user".into(),
                text: "🎵 compose a bed for my cut…".into(),
                streaming: false,
                call_id: "".into(),
                tool_name: "".into(),
                tool_args: "".into(),
                tool_output: "".into(),
                tool_status: "".into(),
                awaiting_approval: false,
            });
            let frame = serde_json::json!({
                "type": "user_prompt",
                "text": cut_compose_prompt(&total),
            })
            .to_string();
            tx_score.send(frame).ok();
            ui.set_imagine_note(
                "🎵 asked APEX — watch the chat; the track appears in SCORE when it lands".into(),
            );
            bump_scroll(&ui);
        });
    }

    // Render: POST the v1 timeline with ?no_wait=true (U3 — the node renders in
    // the background), select the pending craft job, and let the standard
    // watcher drive it home (for craft jobs /wait returns the DB row each pass).
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_cut_render(move || {
            let Some(ui) = uw.upgrade() else { return };
            if CUT_SEGS.with(|s| s.borrow(UiThread::current()).is_empty()) {
                ui.set_imagine_note("the timeline is empty — add segments first".into());
                return;
            }
            let body = cut_build_timeline(
                &CUT_SEGS.with(|s| s.borrow(UiThread::current()).clone()),
                CUT_MUSIC
                    .with(|m| {
                        m.borrow(UiThread::current())
                            .as_ref()
                            .map(|(id, _)| id.clone())
                    })
                    .as_deref(),
                ui.get_imagine_cut_letterbox_ix(),
                ui.get_imagine_cut_loudnorm(),
                ui.get_imagine_cut_fades_ix(),
            );
            ui.set_imagine_busy(true);
            ui.set_imagine_note("✂ submitting the cut…".into());
            let rt_h2 = rt_h.clone();
            let uw = uw.clone();
            rt_h.spawn(async move {
                let (base, token) = imagine_reach();
                let client = reqwest::Client::new();
                let result = if token.is_empty() {
                    Err("no token — see docs/imaginarium.md".to_string())
                } else {
                    imagine_post_job(
                        &client,
                        &base,
                        &token,
                        "/v1/craft/video/render?no_wait=true",
                        &body,
                    )
                    .await
                };
                slint::invoke_from_event_loop(move || {
                    let Some(ui) = uw.upgrade() else { return };
                    ui.set_imagine_busy(false);
                    match result {
                        Ok(job) => {
                            let id = job
                                .get("job_id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            if id.is_empty() {
                                ui.set_imagine_note("render submit gave no job id".into());
                                return;
                            }
                            ui.set_imagine_note(
                                "✂ rendering on the node — the rail tracks it".into(),
                            );
                            ui.set_imagine_selected_job(id.clone().into());
                            ui.set_imagine_preview_kind("video".into());
                            ui.set_imagine_video_state("rendering".into());
                            ui.invoke_refresh_imagine();
                            imagine_watch_job(&rt_h2, ui.as_weak(), id);
                        }
                        Err(e) => ui.set_imagine_note(format!("render failed: {e}").into()),
                    }
                })
                .ok();
            });
        });
    }
}
