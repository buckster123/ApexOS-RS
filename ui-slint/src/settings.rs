//! Node settings, model filtering, provider/cache/voice/sensor controls, and URL launcher.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use slint::Model;

use crate::*;
pub(crate) fn replace_models(items: Vec<ModelItem>) {
    MODELS.with(|m| {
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

// The un-filtered model catalog for the Settings picker. An OAI backend's /models can
// be huge (OpenRouter: hundreds), so the visible list is a capped/filtered view over
// this cache — `set_models_full` stores + shows the head, `apply_model_filter` narrows.
thread_local! {
    pub(crate) static MODELS: UiCell<Option<Rc<slint::VecModel<ModelItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static MODELS_FULL: UiCell<Vec<ModelItem>> = const { UiCell::new(Vec::new()) };
}

pub(crate) fn set_models_full(items: Vec<ModelItem>) {
    replace_models(items.iter().take(MODELS_VIEW_CAP).cloned().collect());
    MODELS_FULL.with(|f| *f.borrow_mut(UiThread::current()) = items);
}

pub(crate) fn apply_model_filter(filter: &str) {
    let f = filter.trim().to_lowercase();
    let view: Vec<ModelItem> = MODELS_FULL.with(|full| {
        full.borrow(UiThread::current())
            .iter()
            .filter(|m| {
                f.is_empty()
                    || m.model_id.to_lowercase().contains(&f)
                    || m.model_name.to_lowercase().contains(&f)
            })
            .take(MODELS_VIEW_CAP)
            .cloned()
            .collect()
    });
    replace_models(view);
}

pub(crate) struct SettingsData {
    pub(crate) soul_text: String,
    pub(crate) policy_mode: String,
    pub(crate) current_model: String,
    pub(crate) api_key_set: bool,
    pub(crate) models: Vec<ModelItem>,
    pub(crate) cache_enabled: bool,
    pub(crate) cache_conversation: bool,
    pub(crate) cache_ttl: String,
    pub(crate) history_budget_label: String,
    pub(crate) history_usage: String,
    pub(crate) sensor_profile: String,
    pub(crate) voice_backend: String,
    pub(crate) voice_api_available: bool,
    pub(crate) backend: String,
    pub(crate) oai_base_url: String,
    pub(crate) oai_key_set: bool,
}

/// Stepped Settings label for a budget (0 → "off"); non-preset values render as
/// "<n>k" so an env-seeded custom budget still displays (no button highlights —
/// that's honest).
pub(crate) fn history_budget_label(budget: u64) -> String {
    if budget == 0 {
        "off".into()
    } else {
        format!("{}k", budget / 1000)
    }
}

/// The tapped Settings label → tokens for POST /api/history. Unknown → None.
pub(crate) fn history_label_tokens(label: &str) -> Option<u64> {
    match label {
        "off" => Some(0),
        "60k" => Some(60_000),
        "120k" => Some(120_000),
        "200k" => Some(200_000),
        "400k" => Some(400_000),
        _ => None,
    }
}

/// The "window in use" readout from GET /api/history: the largest loaded session
/// (sessions[] arrives sorted desc) against the budget. Empty when nothing loaded.
pub(crate) fn history_usage_line(h: &serde_json::Value) -> String {
    let (sid, est) = match h["sessions"].as_array().and_then(|a| a.first()) {
        Some(s) => (
            s["session_id"].as_u64().unwrap_or(0),
            s["est_tokens"].as_u64().unwrap_or(0),
        ),
        None => return String::new(),
    };
    let budget = h["budget"].as_u64().unwrap_or(0);
    if budget == 0 {
        format!(
            "Largest window: session {sid} ≈ {}k tokens (trimming off)",
            est / 1000
        )
    } else {
        let trigger = h["trim_trigger"].as_u64().unwrap_or(budget + budget / 5);
        format!(
            "Largest window: session {sid} ≈ {}k of {}k (trims at {}k)",
            est / 1000,
            budget / 1000,
            trigger / 1000
        )
    }
}

// Fetch /api/status, /api/soul, /api/models, /api/cache, /api/history,
// /api/sensors/config, /api/voice, /api/backend in parallel.
pub(crate) async fn fetch_settings(client: &reqwest::Client, base_url: &str) -> SettingsData {
    let (status, soul, models_resp, cache, history, sensors, voice, backend) = tokio::join!(
        json_get(client, format!("{base_url}/api/status")),
        json_get(client, format!("{base_url}/api/soul")),
        json_get(client, format!("{base_url}/api/models")),
        json_get(client, format!("{base_url}/api/cache")),
        json_get(client, format!("{base_url}/api/history")),
        json_get(client, format!("{base_url}/api/sensors/config")),
        json_get(client, format!("{base_url}/api/voice")),
        json_get(client, format!("{base_url}/api/backend")),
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
    SettingsData {
        soul_text: soul["content"].as_str().unwrap_or("").to_string(),
        policy_mode: status["policy_mode"]
            .as_str()
            .unwrap_or("suggest")
            .to_string(),
        current_model: status["model"].as_str().unwrap_or("").to_string(),
        api_key_set: status["api_key_set"].as_bool().unwrap_or(false),
        models,
        // Defaults (caching on, 5m) if agentd predates /api/cache.
        cache_enabled: cache["enabled"].as_bool().unwrap_or(true),
        cache_conversation: cache["cache_conversation"].as_bool().unwrap_or(true),
        cache_ttl: cache["ttl"].as_str().unwrap_or("5m").to_string(),
        // Defaults ("120k", no readout) if agentd predates /api/history.
        history_budget_label: history["budget"]
            .as_u64()
            .map(history_budget_label)
            .unwrap_or_else(|| "120k".into()),
        history_usage: history_usage_line(&history),
        sensor_profile: sensors["profile"]
            .as_str()
            .unwrap_or("standard")
            .to_string(),
        voice_backend: voice["voice_backend"]
            .as_str()
            .unwrap_or("auto")
            .to_string(),
        voice_api_available: voice["has_elevenlabs"].as_bool().unwrap_or(false)
            || voice["has_openai"].as_bool().unwrap_or(false),
        backend: backend["backend"]
            .as_str()
            .unwrap_or("anthropic")
            .to_string(),
        oai_base_url: backend["oai_base_url"].as_str().unwrap_or("").to_string(),
        oai_key_set: backend["oai_key_set"].as_bool().unwrap_or(false),
    }
}

// POST /api/run to fetch CPU / RAM / disk percentages from the server.
// Returns (cpu_pct, ram_pct, disk_pct) on success.

pub(crate) fn wire_settings(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    // ── refresh-settings callback ─────────────────────────────────────────────
    let rt_h_stg = rt.clone();
    let client_stg = Arc::clone(&http_client);
    let base_stg = http_base.clone();
    let ui_weak_stg = ui.as_weak();
    ui.on_refresh_settings(move || {
        let client = Arc::clone(&client_stg);
        let base = base_stg.clone();
        let ui_w = ui_weak_stg.clone();
        rt_h_stg.spawn(async move {
            let data = fetch_settings(&client, &base).await;
            // Slice 3e: who am I (session-token login) + is my profile this device's
            // auto-login default? `me.user_id` is null for the admin/device token.
            let me = json_get(&client, format!("{base}/api/auth/me")).await;
            let me_id = me["user_id"].as_str().unwrap_or("").to_string();
            let me_name = me["name"].as_str().unwrap_or("").to_string();
            let default_user = json_get(&client, format!("{base}/api/auth/profiles")).await
                ["default_user"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let is_default = !me_id.is_empty() && me_id == default_user;
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_soul_text(data.soul_text.into());
                    ui.set_settings_policy(data.policy_mode.into());
                    ui.set_settings_model(data.current_model.into());
                    ui.set_settings_api_key_set(data.api_key_set);
                    ui.set_settings_cache_enabled(data.cache_enabled);
                    ui.set_settings_cache_conversation(data.cache_conversation);
                    ui.set_settings_cache_ttl(data.cache_ttl.into());
                    ui.set_settings_history_budget(data.history_budget_label.into());
                    ui.set_settings_history_usage(data.history_usage.into());
                    ui.set_settings_sensor_profile(data.sensor_profile.into());
                    ui.set_settings_voice_backend(data.voice_backend.into());
                    ui.set_settings_voice_api_available(data.voice_api_available);
                    ui.set_settings_backend(data.backend.into());
                    ui.set_settings_oai_url(data.oai_base_url.into());
                    ui.set_settings_oai_key_set(data.oai_key_set);
                    LOGIN_ME.with(|m| *m.borrow_mut(UiThread::current()) = me_id);
                    ui.set_settings_login_user_name(me_name.into());
                    ui.set_settings_login_is_default(is_default);
                    set_models_full(data.models);
                }
            })
            .ok();
        });
    });

    // Slice 3e: set/clear this device's auto-login default = the logged-in profile.
    let rt_h_dl = rt.clone();
    let client_dl = Arc::clone(&http_client);
    let base_dl = http_base.clone();
    let ui_weak_dl = ui.as_weak();
    ui.on_set_default_login(move |enabled| {
        let me = LOGIN_ME.with(|m| m.borrow(UiThread::current()).clone());
        if me.is_empty() {
            return;
        } // admin/device token — no profile to default
        let user_id = if enabled { me } else { String::new() };
        let client = Arc::clone(&client_dl);
        let base = base_dl.clone();
        let ui_w = ui_weak_dl.clone();
        rt_h_dl.spawn(async move {
            let ok = client
                .post(format!("{base}/api/auth/default"))
                .json(&serde_json::json!({ "user_id": user_id }))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(
                    ToastKind::Success,
                    if enabled {
                        "Auto-login set for this device"
                    } else {
                        "Auto-login cleared"
                    },
                );
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_w.upgrade() {
                        ui.set_settings_login_is_default(enabled);
                    }
                })
                .ok();
            } else {
                notify(ToastKind::Error, "Couldn't update auto-login");
            }
        });
    });

    // ── Tier-A parity apps: refresh + mesh peer actions ───────────────────────

    let rt_h_url = rt.clone();
    ui.on_open_url(move |url| {
        let u = url.to_string();
        if u.is_empty() {
            return;
        }
        // Never toast the raw token (Lucida URLs carry ?token=).
        let shown = redact_ws_url(&u);
        notify(ToastKind::Info, format!("Opening {shown}…"));
        let prog = std::env::var("BROWSER")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "xdg-open".into());
        // Run + reap on the blocking pool without leaking AGENTD_TOKEN in env (`H-21`).
        rt_h_url.spawn_blocking(move || {
            match std::process::Command::new(&prog)
                .env_remove("AGENTD_TOKEN")
                .arg(&u)
                .spawn()
            {
                Ok(mut child) => {
                    let _ = child.wait();
                }
                Err(_) => notify(
                    ToastKind::Warn,
                    format!("No browser here — open {shown} on another device"),
                ),
            }
        });
    });

    // ── save-soul callback ────────────────────────────────────────────────────
    let rt_h_soul = rt.clone();
    let client_soul = Arc::clone(&http_client);
    let base_soul = http_base.clone();
    ui.on_save_soul(move |text| {
        let client = Arc::clone(&client_soul);
        let base = base_soul.clone();
        let content = text.to_string();
        rt_h_soul.spawn(async move {
            let ok = client
                .post(format!("{base}/api/soul"))
                .json(&serde_json::json!({"content": content}))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Success, "Soul saved");
            } else {
                notify(ToastKind::Error, "Failed to save soul");
            }
        });
    });

    // ── set-policy callback ───────────────────────────────────────────────────
    let rt_h_pol = rt.clone();
    let client_pol = Arc::clone(&http_client);
    let base_pol = http_base.clone();
    let ui_weak_pol = ui.as_weak();
    ui.on_set_policy(move |mode| {
        let mode_str = mode.to_string();
        // Optimistic UI update
        if let Some(ui) = ui_weak_pol.upgrade() {
            ui.set_settings_policy(mode_str.clone().into());
        }
        let client = Arc::clone(&client_pol);
        let base = base_pol.clone();
        rt_h_pol.spawn(async move {
            let ok = client
                .post(format!("{base}/api/policy"))
                .json(&serde_json::json!({"mode": mode_str}))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Info, "Policy updated");
            } else {
                notify(ToastKind::Error, "Failed to update policy");
            }
        });
    });

    // ── set-model callback ────────────────────────────────────────────────────
    let rt_h_mod = rt.clone();
    let client_mod = Arc::clone(&http_client);
    let base_mod = http_base.clone();
    let ui_weak_mod = ui.as_weak();
    ui.on_set_model(move |model_id| {
        let id = model_id.to_string();
        // Optimistic: update current-model display and highlight
        if let Some(ui) = ui_weak_mod.upgrade() {
            ui.set_settings_model(id.clone().into());
        }
        let client = Arc::clone(&client_mod);
        let base = base_mod.clone();
        rt_h_mod.spawn(async move {
            let ok = client
                .post(format!("{base}/api/model"))
                .json(&serde_json::json!({"model": id}))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Info, "Model switched");
            } else {
                notify(ToastKind::Error, "Failed to switch model");
            }
        });
    });

    // ── set-backend callback ──────────────────────────────────────────────────
    // Chip tap → POST /api/backend (live next turn, persisted server-side). The
    // server pins openrouter/xai canonical URLs itself; a full settings refetch then
    // pulls the new backend's model catalog into the picker.
    let rt_h_be = rt.clone();
    let client_be = Arc::clone(&http_client);
    let base_be = http_base.clone();
    let ui_weak_be = ui.as_weak();
    ui.on_set_backend(move |backend| {
        let b = backend.to_string();
        if let Some(ui) = ui_weak_be.upgrade() {
            ui.set_settings_backend(b.clone().into());
        }
        let client = Arc::clone(&client_be);
        let base = base_be.clone();
        let ui_w = ui_weak_be.clone();
        rt_h_be.spawn(async move {
            let ok = client
                .post(format!("{base}/api/backend"))
                .json(&serde_json::json!({"backend": b}))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Info, "Backend switched");
            } else {
                notify(ToastKind::Error, "Failed to switch backend");
            }
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.invoke_refresh_settings();
                }
            })
            .ok();
        });
    });

    // ── apply-endpoint callback ───────────────────────────────────────────────
    // A typed URL (APPLY) or a discovered endpoint row → adopt backend + URL.
    let rt_h_ep = rt.clone();
    let client_ep = Arc::clone(&http_client);
    let base_ep = http_base.clone();
    let ui_weak_ep = ui.as_weak();
    ui.on_apply_endpoint(move |url, kind| {
        let (u, k) = (url.to_string(), kind.to_string());
        let client = Arc::clone(&client_ep);
        let base = base_ep.clone();
        let ui_w = ui_weak_ep.clone();
        rt_h_ep.spawn(async move {
            let ok = client
                .post(format!("{base}/api/backend"))
                .json(&serde_json::json!({"backend": k, "oai_base_url": u}))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Info, "Endpoint adopted");
            } else {
                notify(ToastKind::Error, "Failed to set endpoint");
            }
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.invoke_refresh_settings();
                }
            })
            .ok();
        });
    });

    // ── save-oai-key callback ─────────────────────────────────────────────────
    // Writes the active backend's key-ring slot (oai | openrouter | xai) so cloud
    // keys coexist — no more overwriting OpenRouter when pasting an xAI key.
    let rt_h_key = rt.clone();
    let client_key = Arc::clone(&http_client);
    let base_key = http_base.clone();
    let ui_weak_key = ui.as_weak();
    ui.on_save_oai_key(move |key| {
        let k = key.to_string();
        let client = Arc::clone(&client_key);
        let base = base_key.clone();
        let ui_w = ui_weak_key.clone();
        // Read the live Settings backend so we hit the right ring slot.
        let backend = ui_w
            .upgrade()
            .map(|ui| ui.get_settings_backend().to_string())
            .unwrap_or_else(|| "oai".into());
        let slot = match backend.as_str() {
            "gemini" => "gemini",
            "apexrouter" => "apexrouter",
            "openrouter" => "openrouter",
            "xai" => "xai",
            _ => "oai", // ollama/vllm/custom
        };
        rt_h_key.spawn(async move {
            let body = serde_json::json!({ slot: k });
            let ok = match client
                .post(format!("{base}/api/keys"))
                .json(&body)
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => r
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| v["ok"].as_bool())
                    .unwrap_or(false),
                _ => false,
            };
            if ok {
                notify(ToastKind::Success, format!("{slot} API key saved"));
            } else {
                notify(ToastKind::Error, "Failed to save key");
            }
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    if ok {
                        ui.set_settings_oai_key_set(true);
                    }
                }
            })
            .ok();
        });
    });

    // ── scan-compute callback ─────────────────────────────────────────────────
    // Operator-triggered LAN sweep (GET /api/compute/discover, a few seconds).
    let rt_h_scan = rt.clone();
    let client_scan = Arc::clone(&http_client);
    let base_scan = http_base.clone();
    let ui_weak_scan = ui.as_weak();
    ui.on_scan_compute(move || {
        if let Some(ui) = ui_weak_scan.upgrade() {
            ui.set_settings_scan_busy(true);
        }
        let client = Arc::clone(&client_scan);
        let base = base_scan.clone();
        let ui_w = ui_weak_scan.clone();
        rt_h_scan.spawn(async move {
            let resp = client
                .get(format!("{base}/api/compute/discover"))
                .timeout(std::time::Duration::from_secs(30))
                .send()
                .await;
            let body = match resp {
                Ok(r) if r.status().is_success() => r
                    .json::<serde_json::Value>()
                    .await
                    .unwrap_or(serde_json::Value::Null),
                _ => serde_json::Value::Null,
            };
            let found: Vec<EndpointItem> = body["endpoints"]
                .as_array()
                .unwrap_or(&vec![])
                .iter()
                .map(|e| EndpointItem {
                    url: e["url"].as_str().unwrap_or("").into(),
                    kind: e["kind"].as_str().unwrap_or("").into(),
                    host: e["host"].as_str().unwrap_or("").into(),
                    model_count: e["models"].as_array().map(|m| m.len() as i32).unwrap_or(0),
                })
                .collect();
            let n = found.len();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_settings_endpoints(slint::ModelRc::from(Rc::new(
                        slint::VecModel::from(found),
                    )));
                    ui.set_settings_scan_busy(false);
                }
            })
            .ok();
            if n == 0 {
                notify(ToastKind::Info, "No LAN compute found");
            } else {
                notify(
                    ToastKind::Success,
                    format!("{n} endpoint{} found", if n == 1 { "" } else { "s" }),
                );
            }
        });
    });

    // ── filter-models callback ────────────────────────────────────────────────
    // Pure view narrowing over the cached full catalog — no network.
    ui.on_filter_models(move |f| {
        apply_model_filter(&f);
    });

    // ── set-cache callback ────────────────────────────────────────────────────
    // (enabled, cache_conversation, ttl) → POST /api/cache. Takes effect next turn.
    let rt_h_cache = rt.clone();
    let client_cache = Arc::clone(&http_client);
    let base_cache = http_base.clone();
    let ui_weak_cache = ui.as_weak();
    ui.on_set_cache(move |enabled, conversation, ttl| {
        let ttl_s = ttl.to_string();
        // Optimistic: reflect the new state immediately.
        if let Some(ui) = ui_weak_cache.upgrade() {
            ui.set_settings_cache_enabled(enabled);
            ui.set_settings_cache_conversation(conversation);
            ui.set_settings_cache_ttl(ttl_s.clone().into());
        }
        let client = Arc::clone(&client_cache);
        let base = base_cache.clone();
        rt_h_cache.spawn(async move {
            let ok = client
                .post(format!("{base}/api/cache"))
                .json(&serde_json::json!({
                    "enabled": enabled,
                    "cache_conversation": conversation,
                    "ttl": ttl_s,
                }))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Info, "Cache settings updated");
            } else {
                notify(ToastKind::Error, "Failed to update cache settings");
            }
        });
    });

    // ── set-history-budget callback ───────────────────────────────────────────
    // Settings label → POST /api/history {budget}. Effective on the next turn
    // (the router reads the atomic per prompt); persisted to history_config.json.
    let rt_h_hist = rt.clone();
    let client_hist = Arc::clone(&http_client);
    let base_hist = http_base.clone();
    let ui_weak_hist = ui.as_weak();
    ui.on_set_history_budget(move |label| {
        let Some(budget) = history_label_tokens(label.as_str()) else {
            return;
        };
        // Optimistic: reflect the new choice immediately.
        if let Some(ui) = ui_weak_hist.upgrade() {
            ui.set_settings_history_budget(label.clone());
        }
        let client = Arc::clone(&client_hist);
        let base = base_hist.clone();
        rt_h_hist.spawn(async move {
            let ok = client
                .post(format!("{base}/api/history"))
                .json(&serde_json::json!({ "budget": budget }))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Info, "History window budget updated");
            } else {
                notify(ToastKind::Error, "Failed to update history budget");
            }
        });
    });

    let rt_h_sensor = rt.clone();
    let client_sensor = Arc::clone(&http_client);
    let base_sensor = http_base.clone();
    let ui_weak_sensor = ui.as_weak();
    ui.on_set_sensor_profile(move |profile| {
        let p = profile.to_string();
        // Optimistic: reflect the selection immediately.
        if let Some(ui) = ui_weak_sensor.upgrade() {
            ui.set_settings_sensor_profile(p.clone().into());
        }
        let client = Arc::clone(&client_sensor);
        let base = base_sensor.clone();
        rt_h_sensor.spawn(async move {
            let ok = client
                .post(format!("{base}/api/sensors/config"))
                .json(&serde_json::json!({ "profile": p }))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Info, "Sensor profile updated");
            } else {
                notify(ToastKind::Error, "Failed to update sensor profile");
            }
        });
    });

    // ── voice-backend callback ────────────────────────────────────────────────
    let rt_h_voice = rt.clone();
    let client_voice = Arc::clone(&http_client);
    let base_voice = http_base.clone();
    let ui_weak_voice = ui.as_weak();
    ui.on_set_voice_backend(move |backend| {
        let b = backend.to_string();
        // Optimistic: reflect the selection immediately.
        if let Some(ui) = ui_weak_voice.upgrade() {
            ui.set_settings_voice_backend(b.clone().into());
        }
        let client = Arc::clone(&client_voice);
        let base = base_voice.clone();
        rt_h_voice.spawn(async move {
            // One chip drives both TTS + STT backends (the common case); power users
            // can split them via /api/voice's tts_api/stt_api fields directly.
            let ok = client
                .post(format!("{base}/api/voice"))
                .json(&serde_json::json!({ "voice_backend": b, "stt_backend": b }))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if ok {
                notify(ToastKind::Info, "Voice backend updated");
            } else {
                notify(ToastKind::Error, "Failed to update voice backend");
            }
        });
    });

    // ── power-action callback ─────────────────────────────────────────────────
    let rt_h_pwr = rt.clone();
    let client_pwr = Arc::clone(&http_client);
    let base_pwr = http_base.clone();
    ui.on_power_action(move |action| {
        let action_str = action.to_string();
        // Callback runs on the Slint thread → toast directly. The box may go
        // down before the POST returns, so confirm optimistically on click.
        toast(
            ToastKind::Warn,
            if action_str == "reboot" {
                "Rebooting…"
            } else {
                "Shutting down…"
            },
        );
        let client = Arc::clone(&client_pwr);
        let base = base_pwr.clone();
        rt_h_pwr.spawn(async move {
            client
                .post(format!("{base}/api/power"))
                .json(&serde_json::json!({"action": action_str}))
                .timeout(std::time::Duration::from_secs(10))
                .send()
                .await
                .ok();
        });
    });
}
