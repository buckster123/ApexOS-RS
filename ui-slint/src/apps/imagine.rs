//! Imaginarium Studio Mk2 (`🖼`, `U4`), Cutting Room v1.1 timeline, `$0` Local Craft Deck
//! (Blender 5.2 3D & Animated SVG), Visual/Audio Forge Mk2 + Screening Room Review Inbox,
//! bounded poster cache (`UB-05`), multi-asset `?i=N` layer selector, and video/audio player.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use slint::Model;

use crate::*;

// ── Imaginarium Studio (`🖼`) — node-local Imaginarium daemon client (`docs/imaginarium.md`) ──

pub(crate) fn imagine_base_url() -> String {
    std::env::var("IMAGINARIUM_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8791".to_string())
}

pub(crate) static IMAGINE_REACH: OnceLock<std::sync::Mutex<(String, String)>> = OnceLock::new();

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

/// Sequential client-side lock for `$0` local Blender 5.2 renders so rapid UI clicks
/// queue cleanly one-at-a-time instead of spawning overlapping heavy EEVEE/Cycles renders.
fn blender_render_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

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

// ── Dynamic Catalog (`GET /v1/models`) & Free Preflight Estimate (`POST /v1/estimate`) ──

pub(crate) type ChoiceTuple = (String, String, String);

pub(crate) fn default_image_model_choices() -> Vec<ChoiceTuple> {
    vec![
        ("auto".into(), "AUTO".into(), "daemon default".into()),
        (
            "gemini-3.1-flash-image-preview".into(),
            "NB3 (GEMINI)".into(),
            "1K-8K · RGBA · SVG".into(),
        ),
        (
            "grok-imagine-image-2.0".into(),
            "GROK 2.0".into(),
            "xAI v2".into(),
        ),
        (
            "grok-imagine-image-quality".into(),
            "QUALITY".into(),
            "xAI quality".into(),
        ),
        (
            "grok-imagine-image".into(),
            "FAST".into(),
            "xAI fast".into(),
        ),
    ]
}

pub(crate) fn default_video_model_choices() -> Vec<ChoiceTuple> {
    vec![
        ("auto".into(), "AUTO".into(), "daemon default".into()),
        (
            "grok-imagine-video-1.5".into(),
            "V1.5".into(),
            "xAI 1080p".into(),
        ),
        (
            "grok-imagine-video-1.5-lite".into(),
            "V1.5 LITE".into(),
            "xAI fast".into(),
        ),
        (
            "gemini-omni-1.2-flash".into(),
            "OMNI 1.2".into(),
            "Google".into(),
        ),
        (
            "minimax-hailuo-3-max".into(),
            "H3 MAX".into(),
            "MiniMax".into(),
        ),
        (
            "ltx-2.5".into(),
            "LTX-2.5 ($0)".into(),
            "open weights".into(),
        ),
        (
            "wan-2.2-animate".into(),
            "WAN 2.2 ($0)".into(),
            "open weights".into(),
        ),
    ]
}

pub(crate) fn default_blender_preset_choices() -> Vec<ChoiceTuple> {
    vec![
        (
            "motion_guide".into(),
            "MOTION GUIDE".into(),
            "3D camera choreography".into(),
        ),
        (
            "parallax_3d".into(),
            "2.5D PARALLAX".into(),
            "uses selected RGBA layers".into(),
        ),
        (
            "audio_reactive".into(),
            "AUDIO REACTIVE".into(),
            "uses selected audio job".into(),
        ),
        (
            "emblem_3d".into(),
            "3D EMBLEM".into(),
            "extrudes RGBA/SVG logo".into(),
        ),
    ]
}

pub(crate) fn default_svg_preset_choices() -> Vec<ChoiceTuple> {
    vec![
        (
            "lower_third".into(),
            "LOWER THIRD".into(),
            "broadcast title bar".into(),
        ),
        (
            "rubber_stamp".into(),
            "STAMP".into(),
            "impact stamp overlay".into(),
        ),
        (
            "terminal_type".into(),
            "TERMINAL".into(),
            "CRT telemetry typing".into(),
        ),
        (
            "kinetic_lyrics".into(),
            "KINETIC".into(),
            "timed phrase bursts".into(),
        ),
        (
            "custom".into(),
            "CUSTOM SVG".into(),
            "raw <svg> or NB3 job".into(),
        ),
    ]
}

pub(crate) fn default_visual_preset_choices() -> Vec<ChoiceTuple> {
    vec![
        (
            "obsidian_meridian".into(),
            "OBSIDIAN MERIDIAN".into(),
            "WGSL 60fps".into(),
        ),
        (
            "aurora_cathedral".into(),
            "AURORA CATHEDRAL".into(),
            "WGSL 60fps".into(),
        ),
        (
            "cyber_synchrotron".into(),
            "SYNCHROTRON".into(),
            "WGSL 60fps".into(),
        ),
        (
            "solar_caustics".into(),
            "SOLAR CAUSTICS".into(),
            "WGSL 60fps".into(),
        ),
    ]
}

pub(crate) fn compact_model_chip_label(id: &str, display: &str, approx_usd: f64) -> String {
    let label = match id {
        "gemini-3.1-flash-image-preview" | "nano-banana-3" | "nb3" => "NB3 (GEMINI)".to_string(),
        "grok-imagine-image-2.0" => "GROK 2.0".to_string(),
        "grok-imagine-image-quality" => "QUALITY".to_string(),
        "grok-imagine-image" => "FAST".to_string(),
        "grok-imagine-video-1.5" => "V1.5".to_string(),
        "grok-imagine-video-1.5-lite" => "V1.5 LITE".to_string(),
        "grok-imagine-video" => "GROK VID".to_string(),
        "gemini-omni-1.2-flash" => "OMNI 1.2".to_string(),
        "minimax-hailuo-3-max" => "H3 MAX".to_string(),
        "minimax-hailuo-3-turbo" => "H3 TURBO".to_string(),
        "minimax-hailuo-3-lipsync" => "H3 LIPSYNC".to_string(),
        _ if !display.trim().is_empty() => display.trim().chars().take(16).collect(),
        _ => id.chars().take(16).collect(),
    };
    if approx_usd == 0.0 && !label.contains("$0") {
        format!("{label} ($0)")
    } else {
        label
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ParsedCatalog {
    pub(crate) image_models: Vec<ChoiceTuple>,
    pub(crate) video_models: Vec<ChoiceTuple>,
    pub(crate) blender_ready: bool,
    pub(crate) blender_version: String,
    pub(crate) blender_presets: Vec<ChoiceTuple>,
    pub(crate) svg_renderer: String,
}

/// Pure parser for `GET /v1/models` response payload (`U4`).
pub(crate) fn parse_models_catalog(v: &Value) -> ParsedCatalog {
    let mut img = vec![("auto".into(), "AUTO".into(), "daemon default".into())];
    let mut vid = vec![("auto".into(), "AUTO".into(), "daemon default".into())];

    if let Some(arr) = v.get("models").and_then(Value::as_array) {
        for m in arr {
            let Some(id) = m.get("id").and_then(Value::as_str) else {
                continue;
            };
            let kind = m.get("kind").and_then(Value::as_str).unwrap_or("");
            let display = m.get("display").and_then(Value::as_str).unwrap_or(id);
            let provider = m.get("provider").and_then(Value::as_str).unwrap_or("");
            let approx = m
                .get("approx_usd_unit")
                .and_then(Value::as_f64)
                .unwrap_or(0.01);
            let chip = compact_model_chip_label(id, display, approx);
            match kind {
                "image" => img.push((id.to_string(), chip, provider.to_string())),
                "video" => vid.push((id.to_string(), chip, provider.to_string())),
                _ => {}
            }
        }
    }
    if img.len() <= 1 {
        img = default_image_model_choices();
    }
    if vid.len() <= 1 {
        vid = default_video_model_choices();
    }

    let blender = v.get("blender").unwrap_or(&Value::Null);
    let blender_ready = blender
        .get("ready")
        .or_else(|| blender.get("available"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let blender_version = blender
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut blender_presets = Vec::new();
    if let Some(arr) = blender.get("presets").and_then(Value::as_array) {
        for p in arr {
            let id = p
                .get("id")
                .or_else(|| p.get("preset"))
                .or_else(|| p.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("");
            if !id.is_empty() {
                let label = id.replace('_', " ").to_ascii_uppercase();
                let desc = p
                    .get("description")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                blender_presets.push((id.to_string(), label, desc));
            }
        }
    }
    if blender_presets.is_empty() {
        blender_presets = default_blender_preset_choices();
    }

    let svg = v.get("svg").unwrap_or(&Value::Null);
    let svg_renderer = svg
        .get("renderer")
        .or_else(|| svg.get("backend"))
        .or_else(|| svg.as_str().map(|_| svg))
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    ParsedCatalog {
        image_models: img,
        video_models: vid,
        blender_ready,
        blender_version,
        blender_presets,
        svg_renderer,
    }
}

/// Pure formatter for `POST /v1/estimate` response (`CostEstimate`, `D15`).
pub(crate) fn format_estimate_pill(est: &Value) -> (String, String) {
    let usd = est
        .get("estimated_usd")
        .and_then(Value::as_f64)
        .unwrap_or(0.0);
    let model = est.get("model").and_then(Value::as_str).unwrap_or("");
    let note = est
        .get("note")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let pill = if usd <= 0.0001 {
        "$0.00 local".to_string()
    } else if usd < 0.10 {
        format!("~${usd:.3}")
    } else {
        format!("~${usd:.2}")
    };
    let summary = if !model.is_empty() && !note.is_empty() {
        format!("estimate ({model}): {pill} — {note}")
    } else if !note.is_empty() {
        format!("estimate: {pill} — {note}")
    } else {
        String::new()
    };
    (pill, summary)
}

/// Pure builder for `POST /v1/craft/blender/render?no_wait=true`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_blender_render_body(
    preset: &str,
    camera_move: &str,
    palette: &str,
    dur_s: i32,
    aspect_ratio: &str,
    selected_job: &str,
    selected_job_kind: &str,
    note: &str,
) -> Value {
    let mut body = serde_json::json!({
        "preset": preset,
        "camera_move": camera_move,
        "palette": palette,
        "dur_s": (dur_s.clamp(1, 30)) as f64,
        "aspect_ratio": aspect_ratio,
        "fps": 24,
    });
    if !selected_job.is_empty() {
        if preset == "audio_reactive" && selected_job_kind == "audio" {
            body["audio_job_id"] = Value::String(format!("library:{selected_job}"));
        } else if matches!(preset, "parallax_3d" | "emblem_3d") {
            body["source_job_id"] = Value::String(format!("library:{selected_job}"));
        }
    }
    if !note.trim().is_empty() {
        body["note"] = Value::String(note.trim().chars().take(160).collect());
    }
    body
}

/// Pure builder for `POST /v1/craft/svg/render`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_svg_render_body(
    preset: &str,
    prompt_or_xml: &str,
    subtitle: &str,
    theme: &str,
    dur_s: i32,
    aspect_ratio: &str,
    transparent: bool,
    selected_job: &str,
) -> Value {
    let dur = (dur_s.clamp(1, 30)) as f64;
    let trimmed = prompt_or_xml.trim();
    let mut body = serde_json::json!({
        "preset": preset,
        "theme": theme,
        "dur_s": dur,
        "fps": 24,
        "aspect_ratio": aspect_ratio,
        "transparent": transparent,
    });
    match preset {
        "custom" => {
            if trimmed.starts_with("<svg") || trimmed.contains("<svg") {
                body["svg_xml"] = Value::String(trimmed.to_string());
            } else if !selected_job.is_empty() {
                body["source_job_id"] = Value::String(format!("library:{selected_job}"));
            } else {
                let title = if trimmed.is_empty() {
                    "APEXOS"
                } else {
                    trimmed
                };
                body["preset"] = Value::String("lower_third".into());
                body["title"] = Value::String(title.to_string());
            }
        }
        "terminal_type" => {
            let lines: Vec<Value> = if trimmed.is_empty() {
                vec![
                    Value::String("APEXOS COLONY NODE :: ONLINE".into()),
                    Value::String("IMAGINARIUM CRAFT ENGINE :: $0 LOCAL".into()),
                ]
            } else {
                trimmed
                    .lines()
                    .map(str::trim)
                    .filter(|l| !l.is_empty())
                    .map(|l| Value::String(l.to_string()))
                    .collect()
            };
            body["title"] = Value::String(if subtitle.trim().is_empty() {
                "APEXOS TELEMETRY".to_string()
            } else {
                subtitle.trim().to_string()
            });
            body["lines"] = Value::Array(lines);
        }
        "kinetic_lyrics" => {
            let phrases: Vec<&str> = if trimmed.is_empty() {
                vec!["COGNITIVE COLONY", "PURE RUST", "IMAGINARIUM MK2"]
            } else {
                trimmed
                    .split(['\n', '|'])
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            let n = phrases.len().max(1);
            let slot = dur / (n as f64);
            let cues: Vec<Value> = phrases
                .into_iter()
                .enumerate()
                .map(|(i, text)| {
                    serde_json::json!({
                        "text": text,
                        "start_s": (i as f64) * slot,
                        "end_s": ((i + 1) as f64) * slot,
                    })
                })
                .collect();
            body["cues"] = Value::Array(cues);
        }
        _ => {
            body["title"] = Value::String(if trimmed.is_empty() {
                "APEXOS STUDIO".to_string()
            } else {
                trimmed.to_string()
            });
            if !subtitle.trim().is_empty() {
                body["subtitle"] = Value::String(subtitle.trim().to_string());
            }
        }
    }
    body
}

/// Extract multi-asset / decomposed RGBA layer entries (`?i=N`) from a `JobResult`.
pub(crate) fn extract_job_assets(job: &Value) -> Vec<(i32, String, String)> {
    let Some(arr) = job.get("assets").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .enumerate()
        .map(|(ix, a)| {
            let kind = a
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("image")
                .to_string();
            let raw_label = a
                .get("label")
                .or_else(|| a.get("role"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let label = if raw_label.is_empty() {
                format!("#{}", ix + 1)
            } else {
                format!("#{} {}", ix + 1, raw_label)
            };
            (ix as i32, label, kind)
        })
        .collect()
}

/// Classify a `JobResult` into `"image"` | `"audio"` | `"video"` | `""` so audio jobs
/// never hit video `ffprobe -select_streams v:0` and falsely report `"ffprobe missing"`.
pub(crate) fn classify_job_media_kind(job: &Value, asset_index: usize) -> &'static str {
    if let Some(kind) = job
        .get("assets")
        .and_then(Value::as_array)
        .and_then(|arr| arr.get(asset_index).or_else(|| arr.first()))
        .and_then(|a| a.get("kind"))
        .and_then(Value::as_str)
    {
        match kind {
            "image" => return "image",
            "audio" => return "audio",
            "video" => return "video",
            _ => {}
        }
    }
    let mode = job.get("mode").and_then(Value::as_str).unwrap_or("");
    if mode.starts_with("image") {
        "image"
    } else if mode.starts_with("audio")
        || mode.contains("music")
        || mode.contains("sfx")
        || mode.contains("speech")
    {
        "audio"
    } else if !mode.is_empty() {
        "video"
    } else {
        ""
    }
}

/// Sniff WS `Event::ToolResult` for `imaginarium_*` job/render/review completions (`U4`).
/// Returns `Some((optional_job_id, is_review))` when the studio should refresh & latch-aware reveal.
pub(crate) fn imaginarium_follow_along_payload(
    tool_name: &str,
    content: &Value,
) -> Option<(Option<String>, bool)> {
    // Pure read-only catalog/list queries never auto-pop the window.
    if matches!(
        tool_name,
        "imaginarium_models"
            | "imaginarium_estimate"
            | "imaginarium_jobs_list"
            | "imaginarium_job_status"
    ) {
        return None;
    }

    fn parse_inner(v: &Value) -> Option<Value> {
        if v.is_object() {
            return Some(v.clone());
        }
        if let Some(s) = v.as_str() {
            if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                if parsed.is_object() {
                    return Some(parsed);
                }
            }
        }
        if let Some(arr) = v.as_array() {
            for item in arr {
                if item.get("type").and_then(Value::as_str) == Some("text") {
                    if let Some(s) = item.get("text").and_then(Value::as_str) {
                        if let Ok(parsed) = serde_json::from_str::<Value>(s) {
                            if parsed.is_object() {
                                return Some(parsed);
                            }
                        }
                    }
                }
            }
        }
        None
    }

    let obj = parse_inner(content);
    let is_imag_tool = tool_name.starts_with("imaginarium_");

    if let Some(ref o) = obj {
        if o.get("review")
            .and_then(|r| r.get("review_id"))
            .and_then(Value::as_str)
            .is_some()
            || tool_name == "imaginarium_review_create"
        {
            return Some((None, true));
        }
        let jid = o
            .get("job_id")
            .or_else(|| o.get("capture").and_then(|c| c.get("job_id")))
            .or_else(|| o.get("render").and_then(|r| r.get("job_id")))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let looks_like_imag_job = is_imag_tool
            || (jid.is_some()
                && (o.get("library_ref").is_some()
                    || o.get("assets").is_some()
                    || o.get("mode").and_then(Value::as_str).is_some_and(|m| {
                        m.starts_with("image_")
                            || m.starts_with("video_")
                            || m.starts_with("audio_")
                            || m == "craft_export"
                    })));
        if looks_like_imag_job {
            return Some((jid, false));
        }
    } else if is_imag_tool {
        return Some((None, tool_name == "imaginarium_review_create"));
    }
    None
}

/// Apply WS follow-along reveal + rail refresh on the Slint UI thread (`U4`).
pub(crate) fn apply_imaginarium_follow_along(
    ui: &AppWindow,
    job_id: Option<String>,
    is_review: bool,
) {
    WINDOWS.with(|w| {
        if let Some(model) = w.borrow(UiThread::current()).as_ref() {
            if wm_index_by_kind(model, AppKind::Imagine).is_none() {
                agent_open_window(ui, model, AppKind::Imagine, false);
            }
        }
    });
    ui.invoke_refresh_imagine();
    if is_review {
        ui.set_imagine_gen_mode("forge".into());
        let ib = ui.global::<ImaginariumBridge>();
        ib.set_forge_subtab("reviews".into());
        ib.invoke_refresh_reviews();
    } else if let Some(jid) = job_id {
        if !ui.get_imagine_busy() {
            ui.invoke_imagine_pick_job(jid.into());
        }
    }
}

pub(crate) fn imagine_auth(req: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    if token.is_empty() {
        req
    } else {
        req.bearer_auth(token)
    }
}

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

pub(crate) async fn imagine_fetch_preview_indexed(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    job_id: &str,
    asset_index: u32,
) -> Result<(u32, u32, Vec<u8>), String> {
    let resp = imagine_auth(
        client
            .get(format!("{base}/v1/library/{job_id}/content"))
            .query(&[("i", asset_index)]),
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
    let img = image::load_from_memory(&bytes)
        .map_err(|e| format!("decode failed (SVG/vector assets save via 💾 SAVE): {e}"))?;
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    Ok((w, h, rgba.into_raw()))
}

pub(crate) async fn imagine_post_job(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    path: &str,
    body: &Value,
) -> Result<Value, String> {
    let resp = imagine_auth(client.post(format!("{base}{path}")), token)
        .json(body)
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
            .unwrap_or("request failed");
        return Err(format!("HTTP {code}: {msg}"));
    }
    Ok(body)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn imagine_generate_call_v2(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    prompt: &str,
    model: &str,
    aspect: &str,
    n: u32,
    resolution: &str,
    transparent: bool,
    svg_format: bool,
) -> Result<Value, String> {
    let mut body = serde_json::json!({ "prompt": prompt, "n": n, "aspect_ratio": aspect });
    if model != "auto" && !model.is_empty() {
        body["model"] = Value::String(model.to_string());
    }
    let is_nb3 = matches!(
        model,
        "gemini-3.1-flash-image-preview" | "nano-banana-3" | "nb3"
    );
    if is_nb3 {
        if !resolution.is_empty() {
            body["resolution"] = Value::String(resolution.to_string());
        }
        if transparent {
            body["background"] = Value::String("transparent".into());
        }
        if svg_format {
            body["output_format"] = Value::String("svg".into());
        }
    }
    imagine_post_job(client, base, token, "/v1/images/generations", &body).await
}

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
        if model != "auto" && !model.is_empty() {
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
        if model != "auto" && !model.is_empty() {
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

pub(crate) static IMAGINE_WATCHED: std::sync::Mutex<Vec<String>> =
    std::sync::Mutex::new(Vec::new());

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

// ── Poster cache (`UB-05`) & Cutting Room v1.1 ───────────────────────────────

pub(crate) enum ThumbState {
    Loading,
    Ready(slint::Image),
    Failed,
}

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

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CutSeg {
    pub(crate) kind: u8,
    pub(crate) job_id: String,
    pub(crate) label: String,
    pub(crate) in_s: f32,
    pub(crate) out_s: f32,
    pub(crate) gain_ix: i32, // -1 → -96dB (MUTE) · 0 → -12dB · 1 → -6 · 2 → 0
    pub(crate) speed_ix: i32, // 0 → 0.5× · 1 → 1× · 2 → 1.5× · 3 → 2×
    pub(crate) dur_ix: i32,  // 0 → 2s · 1 → 3s · 2 → 4s · 3 → 6s
    pub(crate) zoom_ix: i32, // 0 static · 1 → 1.12 · 2 → 1.25
    pub(crate) color_ix: i32,
    pub(crate) caption: String,
}

pub(crate) const CUT_GAINS_DB: [f64; 3] = [-12.0, -6.0, 0.0];
pub(crate) const CUT_SPEEDS: [f64; 4] = [0.5, 1.0, 1.5, 2.0];
pub(crate) const CUT_DURS_S: [f64; 4] = [2.0, 3.0, 4.0, 6.0];
pub(crate) const CUT_ZOOM_TO: [f64; 3] = [1.0, 1.12, 1.25];
pub(crate) const CUT_CARD_COLORS: [&str; 4] = ["#000000", "#101418", "#B7410E", "#0E2A1C"];

pub(crate) fn cut_gain_db_for_ix(gain_ix: i32) -> f64 {
    if gain_ix < 0 {
        -96.0
    } else {
        CUT_GAINS_DB[gain_ix.clamp(0, 2) as usize]
    }
}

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
            let gain = if seg.gain_ix < 0 {
                " · mute".to_string()
            } else if seg.gain_ix != 2 {
                format!(" · {}dB", cut_gain_db_for_ix(seg.gain_ix))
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
                        "gain_db": cut_gain_db_for_ix(s.gain_ix),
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

/// Cutting Room v1.1 timeline builder adding `style.default_transition`,
/// `auto_pad_xfade`, and master-clock transparent `image_overlays` (`U4`).
pub(crate) fn cut_build_timeline_v11(
    segs: &[CutSeg],
    music: Option<&str>,
    letterbox_ix: i32,
    loudnorm: bool,
    fades_ix: i32,
    transition_ix: i32,
    overlays: &[(String, String)], // (job_ref_with_optional_hash, label)
) -> Value {
    let mut body = cut_build_timeline(segs, music, letterbox_ix, loudnorm, fades_ix);
    let transition = match transition_ix {
        1 => Some(("dip_black", 0.24, false)),
        2 => Some(("flash_white", 0.20, false)),
        3 => Some(("dissolve", 0.35, true)),
        _ => None,
    };
    if let Some((kind, dur_s, pad_xfade)) = transition {
        let mut style_obj = body
            .get("style")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        style_obj.insert(
            "default_transition".into(),
            serde_json::json!({ "kind": kind, "dur_s": dur_s }),
        );
        body["style"] = Value::Object(style_obj);
        if pad_xfade {
            body["auto_pad_xfade"] = Value::Bool(true);
        }
    }
    if !overlays.is_empty() {
        let ov_list: Vec<Value> = overlays
            .iter()
            .take(16)
            .map(|(job_ref, _)| {
                if let Some((jid, idx_s)) = job_ref.split_once('#') {
                    if let Ok(idx) = idx_s.parse::<u32>() {
                        return serde_json::json!({
                            "job_id": jid,
                            "asset_index": idx,
                            "fade_in_s": 0.2,
                            "fade_out_s": 0.2,
                        });
                    }
                }
                serde_json::json!({
                    "job_id": job_ref,
                    "fade_in_s": 0.2,
                    "fade_out_s": 0.2,
                })
            })
            .collect();
        body["image_overlays"] = Value::Array(ov_list);
    }
    body
}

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

pub(crate) fn cut_overlays_project(ui: &AppWindow) {
    let items: Vec<ImageItem> = CUT_OVERLAYS.with(|ov| {
        ov.borrow(UiThread::current())
            .iter()
            .map(|(job_ref, label)| ImageItem {
                path: job_ref.as_str().into(),
                name: label.as_str().into(),
            })
            .collect()
    });
    ui.global::<ImaginariumBridge>()
        .set_cut_overlays(slint::ModelRc::from(Rc::new(slint::VecModel::from(items))));
}

pub(crate) fn cut_apply(seg: &mut CutSeg, field: &str, value: &str) {
    let num = value.parse::<f32>().unwrap_or(0.0);
    match field {
        "in" => seg.in_s = (seg.in_s + num).max(0.0),
        "out" => {
            let base = if seg.out_s > 0.0 { seg.out_s } else { seg.in_s };
            let next = base + num;
            seg.out_s = if next > seg.in_s { next } else { 0.0 };
        }
        "gain" => seg.gain_ix = (num as i32).clamp(-1, 2),
        "speed" => seg.speed_ix = num as i32,
        "dur" => seg.dur_ix = num as i32,
        "zoom" => seg.zoom_ix = num as i32,
        "color" => seg.color_ix = num as i32,
        "caption" => seg.caption = value.trim().chars().take(120).collect(),
        "caption-clear" => seg.caption.clear(),
        _ => {}
    }
}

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

pub(crate) fn media_mime_for_name(name: &str) -> &'static str {
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        _ => sonus_mime_for_name(name),
    }
}

pub(crate) fn imagine_edit_body(prompt: &str, n: u32, sources: &[(String, String)]) -> Value {
    let images: Vec<Value> = sources
        .iter()
        .take(3)
        .map(|(id, _)| Value::String(format!("library:{id}")))
        .collect();
    serde_json::json!({ "prompt": prompt, "images": images, "n": n })
}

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

pub(crate) fn cut_compose_prompt(total: &str) -> String {
    format!(
        "(cutting room) I'm editing a video in the Imaginarium window ({}). \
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

// ── Video Player & UI-Thread Cells ───────────────────────────────────────────

pub(crate) enum PlayerMsg {
    Frame(u32, u32, Vec<u8>),
    End,
}

pub(crate) static IMAGINE_PLAY_GEN: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(0);
pub(crate) static PLAYER_PROCS: std::sync::Mutex<Vec<tokio::process::Child>> =
    std::sync::Mutex::new(Vec::new());

#[derive(Clone, Debug)]
struct CachedReviewCandidate {
    id: String,
    index: i32,
    label: String,
    kind: String,
    selected: bool,
}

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
    pub(crate) static CUT_OVERLAYS: UiCell<Vec<(String, String)>> =
        const { UiCell::new(Vec::new()) };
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
    pub(crate) static SELECTED_JOB_MEDIA_KIND: UiCell<String> =
        const { UiCell::new(String::new()) };
    static REVIEW_CANDS: UiCell<Vec<CachedReviewCandidate>> =
        const { UiCell::new(Vec::new()) };
    static REVIEW_MULTI: UiScalar<bool> = const { UiScalar::new(false) };
}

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

pub(crate) async fn imagine_probe_video(path: &std::path::Path) -> Option<(u32, u32, f32)> {
    let mut cmd = tokio::process::Command::new("ffprobe");
    scrub_media_cmd(&mut cmd);
    let out = cmd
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

pub(crate) async fn imagine_download_asset_to_cache(
    client: &reqwest::Client,
    base: &str,
    token: &str,
    job_id: &str,
    asset_index: u32,
    default_ext: &str,
) -> Result<std::path::PathBuf, String> {
    if job_id.is_empty()
        || job_id.len() > 80
        || !job_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("invalid imaginarium job_id".into());
    }
    let dir = imagine_cache_dir();
    let suffix = if asset_index == 0 {
        format!("{job_id}.{default_ext}")
    } else {
        format!("{job_id}_{asset_index}.{default_ext}")
    };
    let path = dir.join(&suffix);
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
        client
            .get(format!("{base}/v1/library/{job_id}/content"))
            .query(&[("i", asset_index)]),
        token,
    )
    .timeout(std::time::Duration::from_secs(60))
    .send()
    .await
    .map_err(|e| format!("fetch failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("content HTTP {}", resp.status().as_u16()));
    }
    let ct = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let real_ext = if ct.contains("webm") {
        "webm"
    } else if ct.contains("mpeg") || ct.contains("mp3") {
        "mp3"
    } else if ct.contains("flac") {
        "flac"
    } else if ct.contains("ogg") {
        "ogg"
    } else if ct.contains("wav") {
        "wav"
    } else {
        default_ext
    };
    let final_path = if asset_index == 0 {
        dir.join(format!("{job_id}.{real_ext}"))
    } else {
        dir.join(format!("{job_id}_{asset_index}.{real_ext}"))
    };
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read failed: {e}"))?;
    let tmp = dir.join(format!(".{job_id}_{asset_index}.tmp"));
    tokio::fs::write(&tmp, &bytes)
        .await
        .map_err(|e| format!("cache write: {e}"))?;
    tokio::fs::rename(&tmp, &final_path)
        .await
        .map_err(|e| format!("cache rename: {e}"))?;
    Ok(final_path)
}

pub(crate) async fn imagine_poster(
    path: &std::path::Path,
    w: u32,
    h: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let mut cmd = tokio::process::Command::new("ffmpeg");
    scrub_media_cmd(&mut cmd);
    let out = cmd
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

pub(crate) fn imagine_player_kill() {
    IMAGINE_PLAY_GEN.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    if let Ok(mut procs) = PLAYER_PROCS.lock() {
        for child in procs.iter_mut() {
            let _ = child.start_kill();
        }
        procs.clear();
    }
}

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

        let mut v_cmd = tokio::process::Command::new("ffmpeg");
        scrub_media_cmd(&mut v_cmd);
        let mut video = match v_cmd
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
                eprintln!("[imaginarium] ffmpeg spawn failed: {e}");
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

        let mut a_cmd = tokio::process::Command::new("ffmpeg");
        scrub_media_cmd(&mut a_cmd);
        let audio = a_cmd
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
                let mut ap_cmd = tokio::process::Command::new("aplay");
                scrub_media_cmd(&mut ap_cmd);
                match ap_cmd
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

        if let Ok(mut procs) = PLAYER_PROCS.lock() {
            procs.push(video);
        }

        let frame_len = (w * h * 4) as usize;
        let mut buf = vec![0u8; frame_len];
        loop {
            if IMAGINE_PLAY_GEN.load(std::sync::atomic::Ordering::SeqCst) != r#gen {
                return;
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

pub(crate) fn imagine_clock(t: f32) -> String {
    let s = t.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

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

fn to_choice_model(list: Vec<ChoiceTuple>) -> slint::ModelRc<ImaginariumChoiceItem> {
    let items: Vec<ImaginariumChoiceItem> = list
        .into_iter()
        .map(|(id, label, sublabel)| ImaginariumChoiceItem {
            id: id.into(),
            label: label.into(),
            sublabel: sublabel.into(),
        })
        .collect();
    slint::ModelRc::from(Rc::new(slint::VecModel::from(items)))
}

fn sync_review_candidates_ui(ui: &AppWindow) {
    let items: Vec<ImaginariumReviewCandidate> = REVIEW_CANDS.with(|c| {
        c.borrow(UiThread::current())
            .iter()
            .map(|r| ImaginariumReviewCandidate {
                id: r.id.as_str().into(),
                index: r.index,
                label: r.label.as_str().into(),
                kind: r.kind.as_str().into(),
                selected: r.selected,
            })
            .collect()
    });
    ui.global::<ImaginariumBridge>()
        .set_review_candidates(slint::ModelRc::from(Rc::new(slint::VecModel::from(items))));
}

pub(crate) fn wire_imagine(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let tx = &shared.ws_tx;

    // Seed default model/preset catalogs immediately so chips render before first HTTP round-trip.
    {
        let ib = ui.global::<ImaginariumBridge>();
        ib.set_image_models(to_choice_model(default_image_model_choices()));
        ib.set_video_models(to_choice_model(default_video_model_choices()));
        ib.set_blender_presets(to_choice_model(default_blender_preset_choices()));
        ib.set_svg_presets(to_choice_model(default_svg_preset_choices()));
        ib.set_visual_presets(to_choice_model(default_visual_preset_choices()));
    }

    // Wire `MediaSurface::Imaginarium` audio playback callbacks on `MediaBridge`.
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>()
            .on_toggle_imaginarium_audio(move || {
                if let Some(ui) = uw.upgrade() {
                    media_player_toggle_pause(&ui, &rt_h, MediaSurface::Imaginarium);
                }
            });
    }
    {
        let uw = ui.as_weak();
        ui.global::<MediaBridge>()
            .on_stop_imaginarium_audio(move || {
                if let Some(ui) = uw.upgrade() {
                    media_player_stop_surface(&ui, MediaSurface::Imaginarium);
                }
            });
    }
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>()
            .on_seek_imaginarium_audio(move |frac| {
                if let Some(ui) = uw.upgrade() {
                    media_player_seek(&ui, &rt_h, MediaSurface::Imaginarium, frac);
                }
            });
    }

    // Boot reach check
    {
        let (b, t) = imagine_reach();
        ui.set_imagine_node_url(b.into());
        if t.is_empty() {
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

    // ── Refresh: jobs + dynamic `/v1/models` + Visual/Audio Forge + Reviews ──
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
                if imagine_reach().1.is_empty() {
                    imagine_fetch_reach(&agentd_client, &agentd_base).await;
                }
                let (base, token) = imagine_reach();
                let client = reqwest::Client::new();
                let outcome = if token.is_empty() {
                    Err("unconfigured".to_string())
                } else {
                    imagine_fetch_jobs(&client, &base, &token).await
                };

                let mut catalog: Option<ParsedCatalog> = None;
                let mut vpresets: Vec<ChoiceTuple> = Vec::new();
                let mut synth_count: i32 = 0;
                let mut pending_reviews: i32 = 0;

                if outcome.is_ok() {
                    if let Ok(resp) = imagine_auth(client.get(format!("{base}/v1/models")), &token)
                        .timeout(std::time::Duration::from_secs(5))
                        .send()
                        .await
                    {
                        if let Ok(doc) = resp.json::<Value>().await {
                            catalog = Some(parse_models_catalog(&doc));
                        }
                    }
                    if let Ok(resp) = imagine_auth(
                        client.get(format!("{base}/v1/visual-forge/presets")),
                        &token,
                    )
                    .timeout(std::time::Duration::from_secs(4))
                    .send()
                    .await
                    {
                        if let Ok(doc) = resp.json::<Value>().await {
                            if let Some(arr) = doc.get("presets").and_then(Value::as_array) {
                                for p in arr {
                                    let id = p
                                        .get("id")
                                        .or_else(|| p.get("preset_id"))
                                        .or_else(|| p.as_str().map(|_| p))
                                        .and_then(Value::as_str)
                                        .unwrap_or("");
                                    if !id.is_empty() {
                                        let lbl = p
                                            .get("name")
                                            .or_else(|| p.get("title"))
                                            .and_then(Value::as_str)
                                            .map(str::to_string)
                                            .unwrap_or_else(|| {
                                                id.replace('_', " ").to_ascii_uppercase()
                                            });
                                        vpresets.push((id.to_string(), lbl, "WGSL".into()));
                                    }
                                }
                            }
                        }
                    }
                    if let Ok(resp) =
                        imagine_auth(client.get(format!("{base}/v1/audio-forge/synths")), &token)
                            .timeout(std::time::Duration::from_secs(4))
                            .send()
                            .await
                    {
                        if let Ok(doc) = resp.json::<Value>().await {
                            synth_count = doc
                                .get("synths")
                                .and_then(Value::as_array)
                                .map(|a| a.len() as i32)
                                .unwrap_or(20);
                        }
                    }
                    if let Ok(resp) =
                        imagine_auth(client.get(format!("{base}/v1/reviews?limit=20")), &token)
                            .timeout(std::time::Duration::from_secs(4))
                            .send()
                            .await
                    {
                        if let Ok(doc) = resp.json::<Value>().await {
                            if let Some(arr) = doc.get("reviews").and_then(Value::as_array) {
                                pending_reviews = arr
                                    .iter()
                                    .filter(|r| {
                                        r.get("status").and_then(Value::as_str) == Some("pending")
                                    })
                                    .count()
                                    as i32;
                            }
                        }
                    }
                }

                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_imagine_node_url(base.into());
                        apply_imagine_rows(&ui, &outcome);
                        let ib = ui.global::<ImaginariumBridge>();
                        if let Some(cat) = catalog {
                            ib.set_image_models(to_choice_model(cat.image_models));
                            ib.set_video_models(to_choice_model(cat.video_models));
                            ib.set_blender_ready(cat.blender_ready);
                            ib.set_blender_version(cat.blender_version.into());
                            ib.set_blender_presets(to_choice_model(cat.blender_presets));
                            ib.set_svg_renderer(cat.svg_renderer.into());
                        }
                        if !vpresets.is_empty() {
                            if let Some(first_id) = vpresets.first().map(|p| p.0.clone()) {
                                if ib.get_selected_visual_preset().is_empty() {
                                    ib.set_selected_visual_preset(first_id.into());
                                }
                            }
                            ib.set_visual_presets(to_choice_model(vpresets));
                        }
                        if synth_count > 0 {
                            ib.set_audio_synth_count(synth_count);
                        }
                        ib.set_pending_reviews_count(pending_reviews);
                        imagine_thumb_backfill(&rt_h2, ui.as_weak());
                    }
                })
                .ok();
            });
        });
    }

    // ── Live Free Preflight Cost Estimate (`POST /v1/estimate`, `D15`) ───────
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>().on_refresh_estimate(
            move |kind, model, n, dur_s, resolution| {
                let kind = kind.to_string();
                let model = model.to_string();
                let resolution = resolution.to_string();
                let uw = uw.clone();
                rt_h.spawn(async move {
                    let (base, token) = imagine_reach();
                    if token.is_empty() {
                        return;
                    }
                    let mut body = serde_json::json!({ "kind": kind });
                    if !model.is_empty() && model != "auto" {
                        body["model"] = Value::String(model);
                    }
                    if n > 0 {
                        body["n"] = serde_json::json!(n as u32);
                    }
                    if dur_s > 0 {
                        body["duration"] = serde_json::json!(dur_s as u32);
                    }
                    if !resolution.is_empty() && resolution != "default" {
                        body["resolution"] = Value::String(resolution);
                    }
                    let client = reqwest::Client::new();
                    if let Ok(resp) =
                        imagine_auth(client.post(format!("{base}/v1/estimate")), &token)
                            .json(&body)
                            .timeout(std::time::Duration::from_secs(4))
                            .send()
                            .await
                    {
                        if resp.status().is_success() {
                            if let Ok(est) = resp.json::<Value>().await {
                                let (pill, note) = format_estimate_pill(&est);
                                slint::invoke_from_event_loop(move || {
                                    if let Some(ui) = uw.upgrade() {
                                        let ib = ui.global::<ImaginariumBridge>();
                                        ib.set_estimate_pill(pill.into());
                                        ib.set_estimate_note(note.into());
                                    }
                                })
                                .ok();
                            }
                        }
                    }
                });
            },
        );
    }

    // ── Image Generate / Edit (`POST /v1/images/generations` or `edits`) ─────
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_generate(move |prompt, model, aspect, n| {
            let edit_sources = EDIT_SOURCES.with(|s| s.borrow(UiThread::current()).clone());
            let editing = !edit_sources.is_empty();
            let (img_res, img_trans, img_svg) = if let Some(ui) = uw.upgrade() {
                ui.set_imagine_busy(true);
                ui.set_imagine_note(
                    if editing {
                        "✎ editing…"
                    } else {
                        "✦ generating…"
                    }
                    .into(),
                );
                let ib = ui.global::<ImaginariumBridge>();
                (
                    ib.get_image_resolution().to_string(),
                    ib.get_image_transparent(),
                    ib.get_image_svg(),
                )
            } else {
                ("1k".into(), false, false)
            };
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
                    let mut body = imagine_edit_body(&prompt, n, &edit_sources);
                    if model != "auto" && !model.is_empty() {
                        body["model"] = Value::String(model.clone());
                    }
                    imagine_post_job(&client, &base, &token, "/v1/images/edits", &body).await
                } else {
                    imagine_generate_call_v2(
                        &client, &base, &token, &prompt, &model, &aspect, n, &img_res, img_trans,
                        img_svg,
                    )
                    .await
                };
                let (note, preview, assets, job_id, failed) = match &result {
                    Ok(job) => {
                        let status = job.get("status").and_then(Value::as_str).unwrap_or("");
                        let id = job
                            .get("job_id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        let assets = extract_job_assets(job);
                        if status == "done" && !id.is_empty() {
                            match imagine_fetch_preview_indexed(&client, &base, &token, &id, 0)
                                .await
                            {
                                Ok(px) => (imagine_done_note(job, n), Some(px), assets, id, false),
                                Err(e) => (format!("generated ({e})"), None, assets, id, false),
                            }
                        } else {
                            let msg = job
                                .get("error")
                                .and_then(Value::as_str)
                                .unwrap_or("job did not complete");
                            (format!("{status}: {msg}"), None, assets, id, true)
                        }
                    }
                    Err(e) => (e.clone(), None, Vec::new(), String::new(), true),
                };
                let rows = if token.is_empty() {
                    Err("unconfigured".to_string())
                } else {
                    imagine_fetch_jobs(&client, &base, &token).await
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_imagine_busy(false);
                        ui.set_imagine_note(note.into());
                        let ib = ui.global::<ImaginariumBridge>();
                        ib.set_selected_asset_index(0);
                        ib.set_job_assets(slint::ModelRc::from(Rc::new(slint::VecModel::from(
                            assets
                                .into_iter()
                                .map(|(index, label, kind)| ImaginariumLayerItem {
                                    index,
                                    label: label.into(),
                                    kind: kind.into(),
                                })
                                .collect::<Vec<_>>(),
                        ))));
                        if let Some((w, h, rgba)) = preview {
                            imagine_player_reset(&ui, "idle");
                            media_player_stop_surface(&ui, MediaSurface::Imaginarium);
                            IMAGINE_CLIP.with(|c| c.borrow_mut(UiThread::current()).take());
                            SELECTED_JOB_MEDIA_KIND
                                .with(|k| *k.borrow_mut(UiThread::current()) = "image".into());
                            let buf =
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &rgba, w, h,
                                );
                            ui.set_imagine_preview(slint::Image::from_rgba8(buf));
                            ui.set_imagine_preview_kind("image".into());
                            ui.set_imagine_prompt_input("".into());
                            if editing {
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

    // ── Video Generate / Extend / Cinema T2I2V ───────────────────────────────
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
                            "✨ 1/2 — crafting quality still…"
                        } else {
                            "🎞 submitting video…"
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
                                            "🎞 rendering (~30–90s) — the rail tracks it".into(),
                                        );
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

    // ── Pick Job: Image / Audio (`MediaSurface::Imaginarium`) / Video + `?i=N` Layers ──
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_pick_job(move |id| {
            let id = id.to_string();
            let uw = uw.clone();
            if let Some(ui) = uw.upgrade() {
                imagine_player_reset(&ui, "idle");
                media_player_stop_surface(&ui, MediaSurface::Imaginarium);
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
                let assets = extract_job_assets(&job);
                let media_kind = classify_job_media_kind(&job, 0);

                let preview = if media_kind == "image" && status == "done" {
                    imagine_fetch_preview_indexed(&client, &base, &token, &id, 0)
                        .await
                        .ok()
                } else {
                    None
                };

                type AudioPrep = (std::path::PathBuf, MediaProbe, String);
                let mut audio_prep: Option<AudioPrep> = None;
                let mut audio_err = String::new();
                if media_kind == "audio" && status == "done" {
                    match imagine_download_asset_to_cache(&client, &base, &token, &id, 0, "wav")
                        .await
                    {
                        Ok(path) => {
                            let probe = probe_media_file(&path).await;
                            let label = if !prompt.is_empty() {
                                prompt.chars().take(48).collect()
                            } else {
                                format!("{mode} · {id}")
                            };
                            audio_prep = Some((path, probe, label));
                        }
                        Err(e) => audio_err = e,
                    }
                }

                type ClipPrep = (std::path::PathBuf, f32, u32, u32, (u32, u32, Vec<u8>));
                let mut clip: Option<ClipPrep> = None;
                let mut clip_err = String::new();
                if media_kind == "video" && status == "done" {
                    match imagine_download_asset_to_cache(&client, &base, &token, &id, 0, "mp4")
                        .await
                    {
                        Ok(path) => match imagine_probe_video(&path).await {
                            Some((sw, sh, dur)) if sw > 0 => {
                                let (pw, ph) = fit_dims(sw, sh, 960, 720);
                                match imagine_poster(&path, pw, ph).await {
                                    Some(poster) => clip = Some((path, dur, sw, sh, poster)),
                                    None => clip_err = "decode failed (ffmpeg?)".into(),
                                }
                            }
                            _ => clip_err = "probe failed (ffprobe?)".into(),
                        },
                        Err(e) => clip_err = e,
                    }
                }

                let rendering = media_kind != "image"
                    && !mode.is_empty()
                    && matches!(status.as_str(), "pending" | "running");
                if rendering {
                    imagine_watch_job(&tokio::runtime::Handle::current(), uw.clone(), id.clone());
                }

                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_imagine_selected_job(id.into());
                        SELECTED_JOB_MEDIA_KIND
                            .with(|k| *k.borrow_mut(UiThread::current()) = media_kind.into());
                        let ib = ui.global::<ImaginariumBridge>();
                        ib.set_selected_asset_index(0);
                        ib.set_job_assets(slint::ModelRc::from(Rc::new(slint::VecModel::from(
                            assets
                                .into_iter()
                                .map(|(index, label, kind)| ImaginariumLayerItem {
                                    index,
                                    label: label.into(),
                                    kind: kind.into(),
                                })
                                .collect::<Vec<_>>(),
                        ))));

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
                        } else if let Some((path, probe, label)) = audio_prep {
                            ib.set_active_audio_label(label.clone().into());
                            media_player_stage_paused(
                                &ui,
                                MediaSurface::Imaginarium,
                                path,
                                probe,
                                None,
                            );
                            ui.set_imagine_preview_kind("audio".into());
                            ui.set_imagine_note(format!("🎵 {mode} · {label}").into());
                        } else if media_kind == "audio" {
                            ui.set_imagine_preview_kind("audio".into());
                            let tail = if !audio_err.is_empty() {
                                format!(" · {audio_err}")
                            } else if !err.is_empty() {
                                format!(" · {err}")
                            } else {
                                String::new()
                            };
                            ui.set_imagine_note(format!("🎵 {mode} · {status}{tail}").into());
                        } else if let Some((path, dur, sw, sh, (pw, ph, px))) = clip {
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
                        } else if media_kind == "video" {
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

    // ── Multi-Asset / Decomposed RGBA Layer Switcher (`?i=N`) ────────────────
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>().on_select_asset(move |idx| {
            let Some(ui) = uw.upgrade() else { return };
            let job_id = ui.get_imagine_selected_job().to_string();
            if job_id.is_empty() || idx < 0 {
                return;
            }
            ui.global::<ImaginariumBridge>()
                .set_selected_asset_index(idx);
            ui.set_imagine_note(format!("loading asset #{}…", idx + 1).into());
            let uw2 = uw.clone();
            let idx_u32 = idx as u32;
            rt_h.spawn(async move {
                let (base, token) = imagine_reach();
                let client = reqwest::Client::new();
                let res =
                    imagine_fetch_preview_indexed(&client, &base, &token, &job_id, idx_u32).await;
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        match res {
                            Ok((w, h, rgba)) => {
                                let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &rgba, w, h,
                                );
                                ui.set_imagine_preview(slint::Image::from_rgba8(buf));
                                ui.set_imagine_preview_kind("image".into());
                                ui.set_imagine_note(
                                    format!("viewing layer/asset #{}", idx + 1).into(),
                                );
                            }
                            Err(e) => {
                                ui.set_imagine_note(format!("layer #{}: {e}", idx + 1).into())
                            }
                        }
                    }
                })
                .ok();
            });
        });
    }

    // ── `◇ LAYERS` (`POST /v1/images/decompose` -> 4 RGBA Parallax Layers) ──
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_decompose_selected(move || {
                let Some(ui) = uw.upgrade() else { return };
                let job_id = ui.get_imagine_selected_job().to_string();
                if job_id.is_empty() {
                    return;
                }
                ui.set_imagine_busy(true);
                ui.set_imagine_note("◇ decomposing image into RGBA parallax layers…".into());
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let (base, token) = imagine_reach();
                    let client = reqwest::Client::new();
                    let body = serde_json::json!({ "image": format!("library:{job_id}") });
                    let res =
                        imagine_post_job(&client, &base, &token, "/v1/images/decompose", &body)
                            .await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            ui.set_imagine_busy(false);
                            match res {
                                Ok(job) => {
                                    let new_id = job
                                        .get("job_id")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_string();
                                    ui.invoke_refresh_imagine();
                                    if !new_id.is_empty() {
                                        ui.invoke_imagine_pick_job(new_id.into());
                                    }
                                }
                                Err(e) => {
                                    ui.set_imagine_note(format!("decompose failed: {e}").into())
                                }
                            }
                        }
                    })
                    .ok();
                });
            });
    }

    // ── `💾 SAVE` (`POST /api/imaginarium/save` -> `<workspace>/imaginarium/`) ──
    {
        let rt_h = rt.clone();
        let agentd_client = Arc::clone(&http_client);
        let agentd_base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_save_to_workspace(move || {
                let Some(ui) = uw.upgrade() else { return };
                let job_id = ui.get_imagine_selected_job().to_string();
                if job_id.is_empty() {
                    return;
                }
                let asset_index = ui
                    .global::<ImaginariumBridge>()
                    .get_selected_asset_index()
                    .max(0) as u32;
                let active_agent = ui.global::<ExplorerBridge>().get_active_agent().to_string();
                ui.set_imagine_note("💾 saving asset into workspace…".into());
                let client = Arc::clone(&agentd_client);
                let hb = agentd_base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let mut req = client.post(format!("{hb}/api/imaginarium/save")).json(
                        &serde_json::json!({
                            "job_id": job_id,
                            "asset_index": asset_index,
                        }),
                    );
                    if !active_agent.is_empty() {
                        req = req.header("X-Apex-Agent", active_agent);
                    }
                    let outcome: Result<String, String> =
                        match req.timeout(std::time::Duration::from_secs(60)).send().await {
                            Ok(resp) => {
                                let body = resp.json::<Value>().await.unwrap_or(Value::Null);
                                if body.get("ok").and_then(Value::as_bool) == Some(true) {
                                    Ok(body
                                        .get("path")
                                        .and_then(Value::as_str)
                                        .unwrap_or("imaginarium/")
                                        .to_string())
                                } else {
                                    Err(body
                                        .get("error")
                                        .and_then(Value::as_str)
                                        .unwrap_or("save failed")
                                        .to_string())
                                }
                            }
                            Err(e) => Err(format!("agentd unreachable: {e}")),
                        };
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            match outcome {
                                Ok(rel_path) => {
                                    let msg = format!("✓ saved to workspace: {rel_path}");
                                    ui.set_imagine_note(msg.clone().into());
                                    notify(ToastKind::Success, msg);
                                }
                                Err(e) => {
                                    let msg = format!("save failed: {e}");
                                    ui.set_imagine_note(msg.clone().into());
                                    notify(ToastKind::Error, msg);
                                }
                            }
                        }
                    })
                    .ok();
                });
            });
    }

    // ── Workspace Media Import (`📥 IMPORT` -> `/v1/library/import`) ─────────
    {
        let rt_h = rt.clone();
        let agentd_client = Arc::clone(&http_client);
        let agentd_base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_refresh_workspace_media(move || {
                let active_agent = uw
                    .upgrade()
                    .map(|ui| ui.global::<ExplorerBridge>().get_active_agent().to_string())
                    .unwrap_or_default();
                let client = Arc::clone(&agentd_client);
                let hb = agentd_base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let mut items: Vec<(String, String)> = Vec::new();
                    let mut seen = std::collections::HashSet::new();

                    // 1. Workspace images
                    let imgs = json_get(
                        &client,
                        format!("{hb}/api/workspace/images?agent={active_agent}"),
                    )
                    .await;
                    if let Some(arr) = imgs.get("images").and_then(Value::as_array) {
                        for it in arr {
                            if let (Some(p), Some(n)) = (
                                it.get("path").and_then(Value::as_str),
                                it.get("name").and_then(Value::as_str),
                            ) {
                                if seen.insert(p.to_string()) {
                                    items.push((p.to_string(), format!("🖼 {n}")));
                                }
                            }
                        }
                    }
                    // 2. Workspace audio files
                    let auds = json_get(
                        &client,
                        format!("{hb}/api/audio/files?agent={active_agent}"),
                    )
                    .await;
                    if let Some(arr) = auds.get("files").and_then(Value::as_array) {
                        for it in arr {
                            let p = it
                                .get("path")
                                .or_else(|| it.get("name"))
                                .and_then(Value::as_str)
                                .unwrap_or("");
                            let n = it.get("name").and_then(Value::as_str).unwrap_or(p);
                            if !p.is_empty() && seen.insert(p.to_string()) {
                                items.push((p.to_string(), format!("🎵 {n}")));
                            }
                        }
                    }
                    // 3. Root / uploads / imaginarium video & SVG files
                    for sub in ["", "uploads", "imaginarium"] {
                        let list = json_get(
                            &client,
                            format!("{hb}/api/workspace/list?path={sub}&agent={active_agent}"),
                        )
                        .await;
                        if let Some(arr) = list.get("entries").and_then(Value::as_array) {
                            for it in arr {
                                if it.get("kind").and_then(Value::as_str) != Some("file") {
                                    continue;
                                }
                                let ext = it.get("ext").and_then(Value::as_str).unwrap_or("");
                                if matches!(ext, "mp4" | "webm" | "mov" | "svg") {
                                    if let (Some(p), Some(n)) = (
                                        it.get("path").and_then(Value::as_str),
                                        it.get("name").and_then(Value::as_str),
                                    ) {
                                        if seen.insert(p.to_string()) {
                                            let glyph = if ext == "svg" { "✒" } else { "🎞" };
                                            items.push((p.to_string(), format!("{glyph} {n}")));
                                        }
                                    }
                                }
                            }
                        }
                    }

                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            let model: Vec<ImageItem> = items
                                .into_iter()
                                .map(|(path, name)| ImageItem {
                                    path: path.into(),
                                    name: name.into(),
                                })
                                .collect();
                            ui.global::<ImaginariumBridge>().set_workspace_media_files(
                                slint::ModelRc::from(Rc::new(slint::VecModel::from(model))),
                            );
                        }
                    })
                    .ok();
                });
            });
    }
    {
        let rt_h = rt.clone();
        let agentd_client = Arc::clone(&http_client);
        let agentd_base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_import_workspace_media(move |rel_path| {
                let rel_path = rel_path.to_string();
                if rel_path.is_empty() {
                    return;
                }
                let active_agent = if let Some(ui) = uw.upgrade() {
                    ui.set_imagine_busy(true);
                    ui.set_imagine_note(format!("📥 importing {rel_path}…").into());
                    ui.global::<ExplorerBridge>().get_active_agent().to_string()
                } else {
                    String::new()
                };
                let client = Arc::clone(&agentd_client);
                let hb = agentd_base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    if imagine_reach().1.is_empty() {
                        imagine_fetch_reach(&client, &hb).await;
                    }
                    let outcome: Result<String, String> = async {
                        let mut req = client
                            .get(format!("{hb}/api/workspace/download"))
                            .query(&[("path", rel_path.as_str())]);
                        if !active_agent.is_empty() {
                            req = req.header("X-Apex-Agent", active_agent);
                        }
                        let resp = req
                            .timeout(std::time::Duration::from_secs(30))
                            .send()
                            .await
                            .map_err(|e| format!("workspace read failed: {e}"))?;
                        if !resp.status().is_success() {
                            return Err(format!("workspace HTTP {}", resp.status().as_u16()));
                        }
                        let bytes = resp
                            .bytes()
                            .await
                            .map_err(|e| format!("workspace bytes: {e}"))?;
                        if bytes.len() > 38 * 1024 * 1024 {
                            return Err("file exceeds 38 MiB import cap".into());
                        }
                        let fname = rel_path.rsplit('/').next().unwrap_or(&rel_path).to_string();
                        use base64::Engine as _;
                        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
                        let body = serde_json::json!({
                            "data": format!("data:{};base64,{b64}", media_mime_for_name(&fname)),
                            "filename": fname,
                            "note": format!("workspace · {rel_path}"),
                        });
                        let (base, token) = imagine_reach();
                        if token.is_empty() {
                            return Err("no imaginarium token configured".into());
                        }
                        let job = imagine_post_job(
                            &reqwest::Client::new(),
                            &base,
                            &token,
                            "/v1/library/import",
                            &body,
                        )
                        .await?;
                        job.get("job_id")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                            .ok_or_else(|| "import returned no job_id".into())
                    }
                    .await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            ui.set_imagine_busy(false);
                            match outcome {
                                Ok(job_id) => {
                                    ui.invoke_refresh_imagine();
                                    ui.invoke_imagine_pick_job(job_id.into());
                                    notify(
                                        ToastKind::Success,
                                        format!("📥 Imported into Imaginarium: {rel_path}"),
                                    );
                                }
                                Err(e) => {
                                    ui.set_imagine_note(format!("import failed: {e}").into());
                                    notify(ToastKind::Error, format!("Import failed: {e}"));
                                }
                            }
                        }
                    })
                    .ok();
                });
            });
    }

    // ── `$0` Local Craft Deck (`3D Blender 5.2` & `Animated SVG`) ────────────
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>().on_render_blender(move || {
            let Some(ui) = uw.upgrade() else { return };
            let ib = ui.global::<ImaginariumBridge>();
            let preset = ib.get_selected_blender_preset().to_string();
            let cam = ib.get_blender_camera().to_string();
            let pal = ib.get_blender_palette().to_string();
            let dur = ib.get_craft_dur_s();
            let ar = ib.get_craft_aspect().to_string();
            let sel_job = ui.get_imagine_selected_job().to_string();
            let sel_kind = SELECTED_JOB_MEDIA_KIND.with(|k| k.borrow(UiThread::current()).clone());
            let note = ui.get_imagine_prompt_input().to_string();
            let body = build_blender_render_body(
                &preset, &cam, &pal, dur, &ar, &sel_job, &sel_kind, &note,
            );
            ui.set_imagine_busy(true);
            ui.set_imagine_note(format!("🧊 queuing local Blender 5.2 ({preset})…").into());
            let rt_h2 = rt_h.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                // Enforce sequential Blender submissions so heavy renders never stampede RAM/VRAM.
                let _guard = blender_render_lock().lock().await;
                let (base, token) = imagine_reach();
                let res = if token.is_empty() {
                    Err("no imaginarium token".to_string())
                } else {
                    imagine_post_job(
                        &reqwest::Client::new(),
                        &base,
                        &token,
                        "/v1/craft/blender/render?no_wait=true",
                        &body,
                    )
                    .await
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        ui.set_imagine_busy(false);
                        match res {
                            Ok(job) => {
                                let id = job
                                    .get("job_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                ui.set_imagine_note(
                                    "🧊 Blender rendering locally ($0) — rail tracks completion"
                                        .into(),
                                );
                                ui.invoke_refresh_imagine();
                                if !id.is_empty() {
                                    ui.set_imagine_selected_job(id.clone().into());
                                    ui.set_imagine_preview_kind("video".into());
                                    ui.set_imagine_video_state("rendering".into());
                                    imagine_watch_job(&rt_h2, ui.as_weak(), id);
                                }
                            }
                            Err(e) => ui.set_imagine_note(format!("blender failed: {e}").into()),
                        }
                    }
                })
                .ok();
            });
        });
    }
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>().on_render_svg(move || {
            let Some(ui) = uw.upgrade() else { return };
            let ib = ui.global::<ImaginariumBridge>();
            let preset = ib.get_selected_svg_preset().to_string();
            let prompt = ui.get_imagine_prompt_input().to_string();
            let subtitle = ib.get_svg_subtitle().to_string();
            let theme = ib.get_svg_theme().to_string();
            let dur = ib.get_craft_dur_s();
            let ar = ib.get_craft_aspect().to_string();
            let transparent = ib.get_svg_transparent();
            let sel_job = ui.get_imagine_selected_job().to_string();
            let body = build_svg_render_body(
                &preset,
                &prompt,
                &subtitle,
                &theme,
                dur,
                &ar,
                transparent,
                &sel_job,
            );
            ui.set_imagine_busy(true);
            ui.set_imagine_note(format!("✒ rendering local animated SVG ({preset})…").into());
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let (base, token) = imagine_reach();
                let res = if token.is_empty() {
                    Err("no imaginarium token".to_string())
                } else {
                    imagine_post_job(
                        &reqwest::Client::new(),
                        &base,
                        &token,
                        "/v1/craft/svg/render",
                        &body,
                    )
                    .await
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        ui.set_imagine_busy(false);
                        match res {
                            Ok(job) => {
                                let id = job
                                    .get("job_id")
                                    .and_then(Value::as_str)
                                    .unwrap_or("")
                                    .to_string();
                                ui.invoke_refresh_imagine();
                                if !id.is_empty() {
                                    ui.invoke_imagine_pick_job(id.into());
                                }
                            }
                            Err(e) => ui.set_imagine_note(format!("svg render failed: {e}").into()),
                        }
                    }
                })
                .ok();
            });
        });
    }

    // ── Visual Forge Mk2 Launcher & 1-Click Browser VJ / Screening Stage ─────
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_render_visual_preset(move |capture_only| {
                let Some(ui) = uw.upgrade() else { return };
                let ib = ui.global::<ImaginariumBridge>();
                let preset = ib.get_selected_visual_preset().to_string();
                let existing_pid = ib.get_active_visual_project().to_string();
                let sel_job = ui.get_imagine_selected_job().to_string();
                let sel_kind =
                    SELECTED_JOB_MEDIA_KIND.with(|k| k.borrow(UiThread::current()).clone());
                ui.set_imagine_busy(true);
                ui.set_imagine_note(
                    if capture_only {
                        format!("📸 capturing headless WGSL frame ({preset})…")
                    } else {
                        format!("🎞 rendering 60fps WGSL shader clip ({preset})…")
                    }
                    .into(),
                );
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let (base, token) = imagine_reach();
                    let client = reqwest::Client::new();
                    let outcome: Result<(String, String), String> = async {
                        if token.is_empty() {
                            return Err("no imaginarium token".into());
                        }
                        let mut req_create = serde_json::json!({
                            "name": format!("ApexOS {preset}"),
                            "preset_id": preset,
                            "width": 1280,
                            "height": 720,
                            "fps": 60,
                        });
                        if sel_kind == "audio" && !sel_job.is_empty() {
                            req_create["audio_source"] =
                                Value::String(format!("library:{sel_job}"));
                        }
                        let pid = if !existing_pid.is_empty() {
                            // Mount selected preset onto existing project or create fresh one
                            let created = imagine_post_job(
                                &client,
                                &base,
                                &token,
                                "/v1/visual-forge/projects",
                                &req_create,
                            )
                            .await?;
                            created
                                .get("project")
                                .and_then(|p| p.get("project_id").or_else(|| p.get("id")))
                                .and_then(Value::as_str)
                                .unwrap_or(&existing_pid)
                                .to_string()
                        } else {
                            let created = imagine_post_job(
                                &client,
                                &base,
                                &token,
                                "/v1/visual-forge/projects",
                                &req_create,
                            )
                            .await?;
                            created
                                .get("project")
                                .and_then(|p| p.get("project_id").or_else(|| p.get("id")))
                                .and_then(Value::as_str)
                                .ok_or("visual project create returned no id")?
                                .to_string()
                        };

                        let job_id = if capture_only {
                            let cap = imagine_post_job(
                                &client,
                                &base,
                                &token,
                                &format!("/v1/visual-forge/projects/{pid}/capture"),
                                &serde_json::json!({ "time_sec": 2.4, "width": 1280, "height": 720 }),
                            )
                            .await?;
                            cap.get("capture")
                                .and_then(|c| c.get("job_id"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string()
                        } else {
                            let mut rbody = serde_json::json!({
                                "duration_s": 6.0,
                                "width": 1280,
                                "height": 720,
                                "fps": 30,
                            });
                            if sel_kind == "audio" && !sel_job.is_empty() {
                                rbody["audio_source"] =
                                    Value::String(format!("library:{sel_job}"));
                            }
                            let ren = imagine_post_job(
                                &client,
                                &base,
                                &token,
                                &format!("/v1/visual-forge/projects/{pid}/render"),
                                &rbody,
                            )
                            .await?;
                            ren.get("render")
                                .and_then(|r| r.get("job_id"))
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string()
                        };
                        Ok((pid, job_id))
                    }
                    .await;

                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            ui.set_imagine_busy(false);
                            match outcome {
                                Ok((pid, jid)) => {
                                    ui.global::<ImaginariumBridge>()
                                        .set_active_visual_project(pid.into());
                                    ui.invoke_refresh_imagine();
                                    if !jid.is_empty() {
                                        ui.invoke_imagine_pick_job(jid.into());
                                    }
                                }
                                Err(e) => {
                                    ui.set_imagine_note(format!("visual forge failed: {e}").into())
                                }
                            }
                        }
                    })
                    .ok();
                });
            });
    }
    {
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_open_browser_stage(move |target| {
                let Some(ui) = uw.upgrade() else { return };
                let (base, _) = imagine_reach();
                let pid = ui
                    .global::<ImaginariumBridge>()
                    .get_active_visual_project()
                    .to_string();
                let url = match target.as_str() {
                    "vj" if !pid.is_empty() => format!("{base}/#/vj/{pid}"),
                    "vj" => format!("{base}/#/visual"),
                    "reviews" => format!("{base}/#/reviews"),
                    _ => format!("{base}/"),
                };
                let is_desktop = std::env::var_os("DISPLAY").is_some()
                    || std::env::var_os("WAYLAND_DISPLAY").is_some();
                if is_desktop {
                    let mut cmd = std::process::Command::new("xdg-open");
                    cmd.env_remove("AGENTD_TOKEN")
                        .env_remove("IMAGINARIUM_TOKEN")
                        .env_remove("CEREBRO_API_TOKEN")
                        .arg(&url)
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null());
                    let _ = cmd.spawn();
                }
                notify(ToastKind::Info, format!("🌐 Studio stage: {url}"));
            });
    }

    // ── Native Screening Room Review Inbox (`/v1/reviews`) ───────────────────
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_refresh_reviews(move || {
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let (base, token) = imagine_reach();
                    if token.is_empty() {
                        return;
                    }
                    let client = reqwest::Client::new();
                    let Ok(resp) =
                        imagine_auth(client.get(format!("{base}/v1/reviews?limit=25")), &token)
                            .timeout(std::time::Duration::from_secs(6))
                            .send()
                            .await
                    else {
                        return;
                    };
                    let Ok(doc) = resp.json::<Value>().await else {
                        return;
                    };
                    let mut rows = Vec::new();
                    let mut pending = 0i32;
                    let mut first_id = String::new();
                    if let Some(arr) = doc.get("reviews").and_then(Value::as_array) {
                        for r in arr {
                            let Some(id) = r.get("review_id").and_then(Value::as_str) else {
                                continue;
                            };
                            let status = r
                                .get("status")
                                .and_then(Value::as_str)
                                .unwrap_or("pending")
                                .to_string();
                            if status == "pending" {
                                pending += 1;
                                if first_id.is_empty() {
                                    first_id = id.to_string();
                                }
                            }
                            let title = r
                                .get("title")
                                .and_then(Value::as_str)
                                .unwrap_or(id)
                                .to_string();
                            let question = r
                                .get("question")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let count = r
                                .get("items")
                                .and_then(Value::as_array)
                                .map(|a| a.len() as i32)
                                .unwrap_or(0);
                            rows.push((id.to_string(), title, status, count, question));
                        }
                    }
                    if first_id.is_empty() {
                        if let Some(first) = rows.first() {
                            first_id = first.0.clone();
                        }
                    }
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            let ib = ui.global::<ImaginariumBridge>();
                            ib.set_pending_reviews_count(pending);
                            let model: Vec<ImaginariumReviewRow> = rows
                                .into_iter()
                                .map(
                                    |(id, title, status, count, question)| ImaginariumReviewRow {
                                        id: id.into(),
                                        title: title.into(),
                                        status: status.into(),
                                        count,
                                        question: question.into(),
                                    },
                                )
                                .collect();
                            ib.set_reviews(slint::ModelRc::from(Rc::new(slint::VecModel::from(
                                model,
                            ))));
                            if ib.get_selected_review_id().is_empty() && !first_id.is_empty() {
                                ib.invoke_pick_review(first_id.into());
                            }
                        }
                    })
                    .ok();
                });
            });
    }
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_pick_review(move |rev_id| {
                let rev_id = rev_id.to_string();
                if rev_id.is_empty() {
                    return;
                }
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let (base, token) = imagine_reach();
                    let client = reqwest::Client::new();
                    let Ok(resp) =
                        imagine_auth(client.get(format!("{base}/v1/reviews/{rev_id}")), &token)
                            .timeout(std::time::Duration::from_secs(6))
                            .send()
                            .await
                    else {
                        return;
                    };
                    let Ok(doc) = resp.json::<Value>().await else {
                        return;
                    };
                    let Some(rev) = doc.get("review") else {
                        return;
                    };
                    let title = rev
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or(&rev_id)
                        .to_string();
                    let question = rev
                        .get("question")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string();
                    let status = rev
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("pending")
                        .to_string();
                    let multi = rev
                        .get("allow_multi_select")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let decided_ids: Vec<String> = rev
                        .get("decision")
                        .and_then(|d| d.get("selected_ids"))
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(Value::as_str)
                                .map(str::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut cands = Vec::new();
                    if let Some(items) = rev.get("items").and_then(Value::as_array) {
                        for (ix, it) in items.iter().enumerate() {
                            let cid = it
                                .get("id")
                                .and_then(Value::as_str)
                                .map(str::to_string)
                                .unwrap_or_else(|| format!("item-{}", ix + 1));
                            let label = it
                                .get("label")
                                .and_then(Value::as_str)
                                .unwrap_or(&cid)
                                .to_string();
                            let kind = it
                                .get("kind")
                                .and_then(Value::as_str)
                                .unwrap_or("image")
                                .to_string();
                            let selected = if !decided_ids.is_empty() {
                                decided_ids.contains(&cid)
                            } else {
                                ix == 0
                            };
                            cands.push(CachedReviewCandidate {
                                id: cid,
                                index: ix as i32,
                                label,
                                kind,
                                selected,
                            });
                        }
                    }
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            let ut = UiThread::current();
                            REVIEW_MULTI.with(|m| m.set(ut, multi));
                            let has_cands = !cands.is_empty();
                            REVIEW_CANDS.with(|c| *c.borrow_mut(ut) = cands);
                            let ib = ui.global::<ImaginariumBridge>();
                            ib.set_selected_review_id(rev_id.into());
                            ib.set_selected_review_title(title.into());
                            ib.set_selected_review_question(question.into());
                            ib.set_selected_review_status(status.into());
                            sync_review_candidates_ui(&ui);
                            if has_cands {
                                ib.invoke_preview_review_candidate(0);
                            }
                        }
                    })
                    .ok();
                });
            });
    }
    {
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_toggle_review_candidate(move |cid| {
                let Some(ui) = uw.upgrade() else { return };
                let ut = UiThread::current();
                let multi = REVIEW_MULTI.with(|m| m.get(ut));
                REVIEW_CANDS.with(|c| {
                    let mut list = c.borrow_mut(ut);
                    if multi {
                        if let Some(item) = list.iter_mut().find(|r| r.id == cid.as_str()) {
                            item.selected = !item.selected;
                        }
                    } else {
                        for item in list.iter_mut() {
                            item.selected = item.id == cid.as_str();
                        }
                    }
                });
                sync_review_candidates_ui(&ui);
            });
    }
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_preview_review_candidate(move |idx| {
                let Some(ui) = uw.upgrade() else { return };
                let rev_id = ui
                    .global::<ImaginariumBridge>()
                    .get_selected_review_id()
                    .to_string();
                if rev_id.is_empty() || idx < 0 {
                    return;
                }
                let cand_label = REVIEW_CANDS
                    .with(|c| {
                        c.borrow(UiThread::current())
                            .iter()
                            .find(|r| r.index == idx)
                            .map(|r| r.label.clone())
                    })
                    .unwrap_or_else(|| format!("candidate #{}", idx + 1));
                imagine_player_reset(&ui, "idle");
                media_player_stop_surface(&ui, MediaSurface::Imaginarium);
                ui.set_imagine_note(format!("👁 previewing {cand_label}…").into());
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let (base, token) = imagine_reach();
                    let client = reqwest::Client::new();
                    let Ok(resp) = imagine_auth(
                        client.get(format!("{base}/v1/reviews/{rev_id}/items/{idx}/content")),
                        &token,
                    )
                    .timeout(std::time::Duration::from_secs(30))
                    .send()
                    .await
                    else {
                        return;
                    };
                    if !resp.status().is_success() {
                        return;
                    }
                    let ct = resp
                        .headers()
                        .get(reqwest::header::CONTENT_TYPE)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let Ok(bytes) = resp.bytes().await else {
                        return;
                    };

                    if ct.starts_with("image/") {
                        if let Ok(img) = image::load_from_memory(&bytes) {
                            let rgba = img.to_rgba8();
                            let (w, h) = (rgba.width(), rgba.height());
                            let raw = rgba.into_raw();
                            slint::invoke_from_event_loop(move || {
                                if let Some(ui) = uw2.upgrade() {
                                    let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                        &raw, w, h,
                                    );
                                    ui.set_imagine_preview(slint::Image::from_rgba8(buf));
                                    ui.set_imagine_preview_kind("image".into());
                                    ui.set_imagine_note(format!("👁 candidate: {cand_label}").into());
                                }
                            })
                            .ok();
                        }
                    } else {
                        let dir = imagine_cache_dir();
                        let _ = tokio::fs::create_dir_all(&dir).await;
                        let is_aud = ct.starts_with("audio/");
                        let ext = if is_aud { "wav" } else { "mp4" };
                        let path = dir.join(format!("rev_{rev_id}_{idx}.{ext}"));
                        if tokio::fs::write(&path, &bytes).await.is_ok() {
                            if is_aud {
                                let probe = probe_media_file(&path).await;
                                slint::invoke_from_event_loop(move || {
                                    if let Some(ui) = uw2.upgrade() {
                                        ui.global::<ImaginariumBridge>()
                                            .set_active_audio_label(cand_label.clone().into());
                                        media_player_stage_paused(
                                            &ui,
                                            MediaSurface::Imaginarium,
                                            path,
                                            probe,
                                            None,
                                        );
                                        ui.set_imagine_preview_kind("audio".into());
                                        ui.set_imagine_note(
                                            format!("👁 audio candidate: {cand_label}").into(),
                                        );
                                    }
                                })
                                .ok();
                            } else if let Some((sw, sh, dur)) = imagine_probe_video(&path).await {
                                let (pw, ph) = fit_dims(sw, sh, 960, 720);
                                if let Some((pw, ph, px)) = imagine_poster(&path, pw, ph).await {
                                    slint::invoke_from_event_loop(move || {
                                        if let Some(ui) = uw2.upgrade() {
                                            IMAGINE_CLIP.with(|c| {
                                                *c.borrow_mut(UiThread::current()) =
                                                    Some((path, dur, sw, sh))
                                            });
                                            let buf = slint::SharedPixelBuffer::<
                                                slint::Rgba8Pixel,
                                            >::clone_from_slice(
                                                &px, pw, ph
                                            );
                                            ui.set_imagine_preview(slint::Image::from_rgba8(buf));
                                            ui.set_imagine_preview_kind("video".into());
                                            ui.set_imagine_video_state("ready".into());
                                            ui.set_imagine_video_time(
                                                format!("0:00 / {}", imagine_clock(dur)).into(),
                                            );
                                            ui.set_imagine_note(
                                                format!("👁 video candidate: {cand_label}").into(),
                                            );
                                        }
                                    })
                                    .ok();
                                }
                            }
                        }
                    }
                });
            });
    }
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_decide_review(move |verdict, note| {
                let Some(ui) = uw.upgrade() else { return };
                let rev_id = ui
                    .global::<ImaginariumBridge>()
                    .get_selected_review_id()
                    .to_string();
                if rev_id.is_empty() {
                    return;
                }
                let selected_ids: Vec<String> = REVIEW_CANDS.with(|c| {
                    c.borrow(UiThread::current())
                        .iter()
                        .filter(|r| r.selected)
                        .map(|r| r.id.clone())
                        .collect()
                });
                let verdict = verdict.to_string();
                let note = note.trim().to_string();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let (base, token) = imagine_reach();
                    let mut body = serde_json::json!({
                        "verdict": verdict,
                        "selected_ids": selected_ids,
                    });
                    if !note.is_empty() {
                        body["note"] = Value::String(note);
                    }
                    let res = imagine_post_job(
                        &reqwest::Client::new(),
                        &base,
                        &token,
                        &format!("/v1/reviews/{rev_id}/decide"),
                        &body,
                    )
                    .await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            match res {
                                Ok(_) => {
                                    ui.set_imagine_prompt_input("".into());
                                    let ib = ui.global::<ImaginariumBridge>();
                                    ib.invoke_refresh_reviews();
                                    ib.invoke_pick_review(rev_id.into());
                                    notify(
                                        ToastKind::Success,
                                        format!("🎬 Review verdict recorded: {verdict}"),
                                    );
                                }
                                Err(e) => notify(ToastKind::Error, format!("Review error: {e}")),
                            }
                        }
                    })
                    .ok();
                });
            });
    }

    // ── Video Player Transport ───────────────────────────────────────────────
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

    // ── Prompt from File ─────────────────────────────────────────────────────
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

    // ── Image-Edit Sources ───────────────────────────────────────────────────
    {
        let uw = ui.as_weak();
        ui.on_imagine_edit_add(move |id| {
            let Some(ui) = uw.upgrade() else { return };
            let id = id.to_string();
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

    // ── Cutting Room v1.1 Callbacks + Alpha Overlays ─────────────────────────
    {
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_cut_add_overlay(move || {
                let Some(ui) = uw.upgrade() else { return };
                let job_id = ui.get_imagine_selected_job().to_string();
                if job_id.is_empty() {
                    return;
                }
                let idx = ui
                    .global::<ImaginariumBridge>()
                    .get_selected_asset_index()
                    .max(0);
                let job_ref = if idx > 0 {
                    format!("{job_id}#{idx}")
                } else {
                    job_id.clone()
                };
                let label = if idx > 0 {
                    format!("{}#{}", &job_id[..job_id.len().min(6)], idx + 1)
                } else {
                    job_id.chars().take(8).collect()
                };
                CUT_OVERLAYS.with(|ov| {
                    let mut list = ov.borrow_mut(UiThread::current());
                    if !list.iter().any(|(r, _)| r == &job_ref) && list.len() < 16 {
                        list.push((job_ref, label.clone()));
                    }
                });
                cut_overlays_project(&ui);
                ui.set_imagine_note(format!("◈ pinned alpha overlay: {label}").into());
            });
    }
    {
        let uw = ui.as_weak();
        ui.global::<ImaginariumBridge>()
            .on_cut_remove_overlay(move |job_ref| {
                if let Some(ui) = uw.upgrade() {
                    CUT_OVERLAYS.with(|ov| {
                        ov.borrow_mut(UiThread::current())
                            .retain(|(r, _)| r.as_str() != job_ref.as_str());
                    });
                    cut_overlays_project(&ui);
                }
            });
    }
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
                    let kind = classify_job_media_kind(&job, 0);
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
                ..Default::default()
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
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.on_imagine_cut_render(move || {
            let Some(ui) = uw.upgrade() else { return };
            if CUT_SEGS.with(|s| s.borrow(UiThread::current()).is_empty()) {
                ui.set_imagine_note("the timeline is empty — add segments first".into());
                return;
            }
            let ut = UiThread::current();
            let body = cut_build_timeline_v11(
                &CUT_SEGS.with(|s| s.borrow(ut).clone()),
                CUT_MUSIC
                    .with(|m| m.borrow(ut).as_ref().map(|(id, _)| id.clone()))
                    .as_deref(),
                ui.get_imagine_cut_letterbox_ix(),
                ui.get_imagine_cut_loudnorm(),
                ui.get_imagine_cut_fades_ix(),
                ui.global::<ImaginariumBridge>().get_cut_transition_ix(),
                &CUT_OVERLAYS.with(|ov| ov.borrow(ut).clone()),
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
