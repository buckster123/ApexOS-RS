//! Categorized 6-tab Settings wiring (`U2`, `UB-10`): safe model filtering,
//! Anthropic + OAI key rings, Gemini `thinkingConfig`, Session-RAG, Watchdog Health,
//! Reflex Inspector, and honest JSON `{ "ok": false }` response checks.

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

thread_local! {
    pub(crate) static MODELS: UiCell<Option<Rc<slint::VecModel<ModelItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static MODELS_FULL: UiCell<Vec<ModelItem>> = const { UiCell::new(Vec::new()) };
}

pub(crate) fn set_models_full(ui: &AppWindow, items: Vec<ModelItem>) {
    let total = items.len() as i32;
    ui.global::<SettingsBridge>().set_models_total_count(total);
    let current_filter = ui.global::<SettingsBridge>().get_model_filter().to_string();
    MODELS_FULL.with(|f| *f.borrow_mut(UiThread::current()) = items);
    apply_model_filter(&current_filter);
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

/// Honest POST helper (`UB-10` / Charter Honesty Rule #4): inspects BOTH HTTP status
/// AND JSON `{"ok": false, "error": "..."}` so HTTP 200 error payloads never toast fake success!
pub(crate) fn check_json_response_ok(status_ok: bool, body: &Value) -> Result<(), String> {
    if !status_ok {
        let msg = body["error"]
            .as_str()
            .unwrap_or("request failed")
            .to_string();
        return Err(msg);
    }
    if body.get("ok").and_then(Value::as_bool) == Some(false) {
        let msg = body["error"]
            .as_str()
            .unwrap_or("operation refused by daemon")
            .to_string();
        return Err(msg);
    }
    Ok(())
}

pub(crate) async fn post_json_checked(
    client: &reqwest::Client,
    url: String,
    payload: Value,
) -> Result<Value, String> {
    let resp = client
        .post(url)
        .json(&payload)
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    let status_ok = resp.status().is_success();
    let body = resp.json::<Value>().await.unwrap_or(Value::Null);
    check_json_response_ok(status_ok, &body)?;
    Ok(body)
}

/// Pure active-provider status line (`UB-10`: never shows false Anthropic warnings on Gemini/ApexRouter/Ollama!).
pub(crate) fn format_active_provider_status(
    backend: &str,
    oai_base_url: &str,
    anthropic_set: bool,
    oai_slot_set: bool,
) -> (bool, String) {
    match backend {
        "gemini" => (
            oai_slot_set,
            if oai_slot_set {
                "Native Google Gemini v1beta · GEMINI_API_KEY configured ✓".into()
            } else {
                "Native Google Gemini v1beta · GEMINI_API_KEY NOT SET — paste key below".into()
            },
        ),
        "apexrouter" => {
            let u = if oai_base_url.is_empty() {
                "http://127.0.0.1:8888/v1"
            } else {
                oai_base_url
            };
            (true, format!("Local ApexRouter ({u}) · ready ✓"))
        }
        "anthropic" => (
            anthropic_set,
            if anthropic_set {
                "Anthropic Messages API · ANTHROPIC_API_KEY configured ✓".into()
            } else {
                "Anthropic Messages API · ANTHROPIC_API_KEY NOT SET — paste key below".into()
            },
        ),
        "openrouter" => (
            oai_slot_set,
            if oai_slot_set {
                "OpenRouter (openrouter.ai/api/v1) · API key configured ✓".into()
            } else {
                "OpenRouter (openrouter.ai/api/v1) · API key NOT SET — paste key below".into()
            },
        ),
        "xai" => (
            oai_slot_set,
            if oai_slot_set {
                "xAI (api.x.ai/v1) · API key configured ✓".into()
            } else {
                "xAI (api.x.ai/v1) · API key NOT SET — paste key below".into()
            },
        ),
        "ollama" => {
            let u = if oai_base_url.is_empty() {
                "http://127.0.0.1:11434/v1"
            } else {
                oai_base_url
            };
            (true, format!("Local Ollama ({u}) · $0 local inference ✓"))
        }
        other => {
            let u = if oai_base_url.is_empty() {
                "custom endpoint"
            } else {
                oai_base_url
            };
            (
                true,
                format!(
                    "OpenAI-compatible ({other} · {u}) · key {}",
                    if oai_slot_set {
                        "set ✓"
                    } else {
                        "optional/unset"
                    }
                ),
            )
        }
    }
}

pub(crate) fn format_update_health(v: &Value) -> (String, String) {
    let ver = v["version"].as_str().unwrap_or("0.1.0");
    let health_status = v["health"]["status"].as_str().unwrap_or("healthy");
    let sha = v["health"]["sha"]
        .as_str()
        .or_else(|| v["confirmed"]["sha"].as_str())
        .map(|s| &s[..s.len().min(8)])
        .unwrap_or("local");
    let summary = format!("agentd v{ver} ({sha}) · watchdog status: {health_status}");

    let last = if let Some(ts) = v["confirmed"]["at"].as_str() {
        format!("✓ Last confirmed update: {sha} at {ts}")
    } else if let Some(reason) = v["rolled_back"]["reason"].as_str() {
        format!("↩ Watchdog rolled back prior update: {reason}")
    } else if let Some(reason) = v["rejected"]["reason"].as_str() {
        format!("✕ Watchdog rejected prior update: {reason}")
    } else {
        "No self-update swaps recorded on this node yet.".into()
    };
    (summary, last)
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
    pub(crate) thinking_level: String,
    pub(crate) rag_idle_gzip_days: i32,
    pub(crate) rag_never_delete: bool,
    pub(crate) update_summary: String,
    pub(crate) update_last: String,
}

pub(crate) fn history_budget_label(budget: u64) -> String {
    if budget == 0 {
        "off".into()
    } else {
        format!("{}k", budget / 1000)
    }
}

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

pub(crate) async fn fetch_settings(client: &reqwest::Client, base_url: &str) -> SettingsData {
    let (status, soul, models_resp, cache, history, sensors, voice, backend, rag, upd) = tokio::join!(
        json_get(client, format!("{base_url}/api/status")),
        json_get(client, format!("{base_url}/api/soul")),
        json_get(client, format!("{base_url}/api/models")),
        json_get(client, format!("{base_url}/api/cache")),
        json_get(client, format!("{base_url}/api/history")),
        json_get(client, format!("{base_url}/api/sensors/config")),
        json_get(client, format!("{base_url}/api/voice")),
        json_get(client, format!("{base_url}/api/backend")),
        json_get(client, format!("{base_url}/api/session-rag")),
        json_get(client, format!("{base_url}/api/update/status")),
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
    let (update_summary, update_last) = format_update_health(&upd);
    let anthropic_set = backend["anthropic_key_set"]
        .as_bool()
        .or_else(|| status["api_key_set"].as_bool())
        .unwrap_or(false);
    SettingsData {
        soul_text: soul["content"].as_str().unwrap_or("").to_string(),
        policy_mode: status["policy_mode"]
            .as_str()
            .unwrap_or("suggest")
            .to_string(),
        current_model: status["model"]
            .as_str()
            .or_else(|| backend["model"].as_str())
            .unwrap_or("")
            .to_string(),
        api_key_set: anthropic_set,
        models,
        cache_enabled: cache["enabled"].as_bool().unwrap_or(true),
        cache_conversation: cache["cache_conversation"].as_bool().unwrap_or(true),
        cache_ttl: cache["ttl"].as_str().unwrap_or("5m").to_string(),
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
        thinking_level: backend["thinking_level"]
            .as_str()
            .unwrap_or("auto")
            .to_string(),
        rag_idle_gzip_days: rag["idle_gzip_days"].as_u64().unwrap_or(7) as i32,
        rag_never_delete: rag["never_delete"].as_bool().unwrap_or(true),
        update_summary,
        update_last,
    }
}

pub(crate) fn wire_settings(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;

    sync_settings_reflexes(ui);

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
            let me = json_get(&client, format!("{base}/api/auth/me")).await;
            let me_id = me["user_id"].as_str().unwrap_or("").to_string();
            let me_name = me["name"].as_str().unwrap_or("").to_string();
            let default_user = json_get(&client, format!("{base}/api/auth/profiles")).await
                ["default_user"]
                .as_str()
                .unwrap_or("")
                .to_string();
            let is_default = !me_id.is_empty() && me_id == default_user;
            let (active_ready, active_status) = format_active_provider_status(
                &data.backend,
                &data.oai_base_url,
                data.api_key_set,
                data.oai_key_set,
            );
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

                    let sb = ui.global::<SettingsBridge>();
                    sb.set_thinking_level(data.thinking_level.into());
                    sb.set_active_key_set(active_ready);
                    sb.set_active_provider_status(active_status.into());
                    sb.set_rag_idle_gzip_days(data.rag_idle_gzip_days);
                    sb.set_rag_never_delete(data.rag_never_delete);
                    sb.set_update_health_summary(data.update_summary.into());
                    sb.set_update_last_event(data.update_last.into());

                    LOGIN_ME.with(|m| *m.borrow_mut(UiThread::current()) = me_id);
                    ui.set_settings_login_user_name(me_name.into());
                    ui.set_settings_login_is_default(is_default);
                    set_models_full(&ui, data.models);
                    sync_settings_reflexes(&ui);
                }
            })
            .ok();
        });
    });

    // ── SettingsBridge callbacks: Anthropic key, Thinking, Session-RAG, Reflex remove ──
    {
        let rt_h = rt.clone();
        let client_c = Arc::clone(&http_client);
        let base_c = http_base.clone();
        let ui_w = ui.as_weak();
        ui.global::<SettingsBridge>()
            .on_save_anthropic_key(move |key| {
                let k = key.trim().to_string();
                if k.is_empty() {
                    return;
                }
                let (client, base, uw) = (Arc::clone(&client_c), base_c.clone(), ui_w.clone());
                rt_h.spawn(async move {
                    match post_json_checked(
                        &client,
                        format!("{base}/api/keys"),
                        serde_json::json!({ "anthropic": k }),
                    )
                    .await
                    {
                        Ok(_) => {
                            notify(ToastKind::Success, "Anthropic API key saved");
                            slint::invoke_from_event_loop(move || {
                                if let Some(ui) = uw.upgrade() {
                                    ui.set_settings_api_key_set(true);
                                    ui.invoke_refresh_settings();
                                }
                            })
                            .ok();
                        }
                        Err(e) => notify(ToastKind::Error, format!("Failed to save key: {e}")),
                    }
                });
            });
    }
    {
        let rt_h = rt.clone();
        let client_c = Arc::clone(&http_client);
        let base_c = http_base.clone();
        let ui_w = ui.as_weak();
        ui.global::<SettingsBridge>()
            .on_set_thinking_level(move |lvl| {
                let l = lvl.to_string();
                if let Some(ui) = ui_w.upgrade() {
                    ui.global::<SettingsBridge>()
                        .set_thinking_level(l.clone().into());
                }
                let (client, base) = (Arc::clone(&client_c), base_c.clone());
                rt_h.spawn(async move {
                    match post_json_checked(
                        &client,
                        format!("{base}/api/backend"),
                        serde_json::json!({ "thinking_level": l }),
                    )
                    .await
                    {
                        Ok(_) => notify(ToastKind::Info, "Thinking effort updated"),
                        Err(e) => notify(ToastKind::Error, format!("Thinking update failed: {e}")),
                    }
                });
            });
    }
    {
        let rt_h = rt.clone();
        let client_c = Arc::clone(&http_client);
        let base_c = http_base.clone();
        let ui_w = ui.as_weak();
        ui.global::<SettingsBridge>()
            .on_set_session_rag(move |days, never_del| {
                if let Some(ui) = ui_w.upgrade() {
                    let sb = ui.global::<SettingsBridge>();
                    sb.set_rag_idle_gzip_days(days);
                    sb.set_rag_never_delete(never_del);
                }
                let (client, base) = (Arc::clone(&client_c), base_c.clone());
                rt_h.spawn(async move {
                    match post_json_checked(
                        &client,
                        format!("{base}/api/session-rag"),
                        serde_json::json!({
                            "idle_gzip_days": days.max(0) as u64,
                            "never_delete": never_del,
                        }),
                    )
                    .await
                    {
                        Ok(_) => notify(ToastKind::Info, "Session-RAG archival updated"),
                        Err(e) => {
                            notify(ToastKind::Error, format!("Session-RAG update failed: {e}"))
                        }
                    }
                });
            });
    }
    {
        let ui_w = ui.as_weak();
        ui.global::<SettingsBridge>()
            .on_remove_reflex(move |on_ev, app| {
                let removed = REFLEXES.with(|r| {
                    reflex_table_remove(
                        &mut r.borrow_mut(UiThread::current()),
                        on_ev.as_str(),
                        app.as_str(),
                    )
                });
                if removed {
                    reflex_save();
                    if let Some(ui) = ui_w.upgrade() {
                        sync_settings_reflexes(&ui);
                    }
                    notify(ToastKind::Info, format!("Removed reflex: {on_ev} → {app}"));
                }
            });
    }

    // ── Auto-login default ────────────────────────────────────────────────────
    let rt_h_dl = rt.clone();
    let client_dl = Arc::clone(&http_client);
    let base_dl = http_base.clone();
    let ui_weak_dl = ui.as_weak();
    ui.on_set_default_login(move |enabled| {
        let me = LOGIN_ME.with(|m| m.borrow(UiThread::current()).clone());
        if me.is_empty() {
            return;
        }
        let user_id = if enabled { me } else { String::new() };
        let client = Arc::clone(&client_dl);
        let base = base_dl.clone();
        let ui_w = ui_weak_dl.clone();
        rt_h_dl.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/auth/default"),
                serde_json::json!({ "user_id": user_id }),
            )
            .await
            {
                Ok(_) => {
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
                }
                Err(e) => notify(ToastKind::Error, format!("Couldn't update auto-login: {e}")),
            }
        });
    });

    // ── Browser URL launcher ──────────────────────────────────────────────────
    let rt_h_url = rt.clone();
    ui.on_open_url(move |url| {
        let u = url.to_string();
        if u.is_empty() {
            return;
        }
        let shown = redact_ws_url(&u);
        notify(ToastKind::Info, format!("Opening {shown}…"));
        let prog = std::env::var("BROWSER")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "xdg-open".into());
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

    // ── save-soul callback (`UB-10`: honest body check) ───────────────────────
    let rt_h_soul = rt.clone();
    let client_soul = Arc::clone(&http_client);
    let base_soul = http_base.clone();
    ui.on_save_soul(move |text| {
        let client = Arc::clone(&client_soul);
        let base = base_soul.clone();
        let content = text.to_string();
        rt_h_soul.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/soul"),
                serde_json::json!({ "content": content }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Success, "Soul saved"),
                Err(e) => notify(ToastKind::Error, format!("Failed to save soul: {e}")),
            }
        });
    });

    // ── set-policy callback (`UB-10`) ─────────────────────────────────────────
    let rt_h_pol = rt.clone();
    let client_pol = Arc::clone(&http_client);
    let base_pol = http_base.clone();
    let ui_weak_pol = ui.as_weak();
    ui.on_set_policy(move |mode| {
        let mode_str = mode.to_string();
        if let Some(ui) = ui_weak_pol.upgrade() {
            ui.set_settings_policy(mode_str.clone().into());
        }
        let client = Arc::clone(&client_pol);
        let base = base_pol.clone();
        rt_h_pol.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/policy"),
                serde_json::json!({ "mode": mode_str }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Info, "Policy updated"),
                Err(e) => notify(ToastKind::Error, format!("Failed to update policy: {e}")),
            }
        });
    });

    // ── set-model callback (`UB-10`) ──────────────────────────────────────────
    let rt_h_mod = rt.clone();
    let client_mod = Arc::clone(&http_client);
    let base_mod = http_base.clone();
    let ui_weak_mod = ui.as_weak();
    ui.on_set_model(move |model_id| {
        let id = model_id.to_string();
        if let Some(ui) = ui_weak_mod.upgrade() {
            ui.set_settings_model(id.clone().into());
        }
        let client = Arc::clone(&client_mod);
        let base = base_mod.clone();
        rt_h_mod.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/model"),
                serde_json::json!({ "model": id }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Info, "Model switched"),
                Err(e) => notify(ToastKind::Error, format!("Failed to switch model: {e}")),
            }
        });
    });

    // ── set-backend callback (`UB-10`: clears stale filter + checks JSON ok) ──
    let rt_h_be = rt.clone();
    let client_be = Arc::clone(&http_client);
    let base_be = http_base.clone();
    let ui_weak_be = ui.as_weak();
    ui.on_set_backend(move |backend| {
        let b = backend.to_string();
        if let Some(ui) = ui_weak_be.upgrade() {
            ui.set_settings_backend(b.clone().into());
            ui.global::<SettingsBridge>().set_model_filter("".into());
        }
        let client = Arc::clone(&client_be);
        let base = base_be.clone();
        let ui_w = ui_weak_be.clone();
        rt_h_be.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/backend"),
                serde_json::json!({ "backend": b }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Info, "Backend switched"),
                Err(e) => notify(ToastKind::Error, format!("Failed to switch backend: {e}")),
            }
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.invoke_refresh_settings();
                }
            })
            .ok();
        });
    });

    // ── apply-endpoint callback (`UB-10`) ─────────────────────────────────────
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
            match post_json_checked(
                &client,
                format!("{base}/api/backend"),
                serde_json::json!({ "backend": k, "oai_base_url": u }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Info, "Endpoint adopted"),
                Err(e) => notify(ToastKind::Error, format!("Failed to set endpoint: {e}")),
            }
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.invoke_refresh_settings();
                }
            })
            .ok();
        });
    });

    // ── save-oai-key callback (`UB-10`) ───────────────────────────────────────
    let rt_h_key = rt.clone();
    let client_key = Arc::clone(&http_client);
    let base_key = http_base.clone();
    let ui_weak_key = ui.as_weak();
    ui.on_save_oai_key(move |key| {
        let k = key.to_string();
        let client = Arc::clone(&client_key);
        let base = base_key.clone();
        let ui_w = ui_weak_key.clone();
        let backend = ui_w
            .upgrade()
            .map(|ui| ui.get_settings_backend().to_string())
            .unwrap_or_else(|| "oai".into());
        let slot = match backend.as_str() {
            "gemini" => "gemini",
            "apexrouter" => "apexrouter",
            "openrouter" => "openrouter",
            "xai" => "xai",
            _ => "oai",
        };
        rt_h_key.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/keys"),
                serde_json::json!({ slot: k }),
            )
            .await
            {
                Ok(_) => {
                    notify(ToastKind::Success, format!("{slot} API key saved"));
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            ui.set_settings_oai_key_set(true);
                            ui.invoke_refresh_settings();
                        }
                    })
                    .ok();
                }
                Err(e) => notify(ToastKind::Error, format!("Failed to save key: {e}")),
            }
        });
    });

    // ── scan-compute callback ─────────────────────────────────────────────────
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
    ui.on_filter_models(move |f| {
        apply_model_filter(&f);
    });

    // ── set-cache callback (`UB-10`) ──────────────────────────────────────────
    let rt_h_cache = rt.clone();
    let client_cache = Arc::clone(&http_client);
    let base_cache = http_base.clone();
    let ui_weak_cache = ui.as_weak();
    ui.on_set_cache(move |enabled, conversation, ttl| {
        let ttl_s = ttl.to_string();
        if let Some(ui) = ui_weak_cache.upgrade() {
            ui.set_settings_cache_enabled(enabled);
            ui.set_settings_cache_conversation(conversation);
            ui.set_settings_cache_ttl(ttl_s.clone().into());
        }
        let client = Arc::clone(&client_cache);
        let base = base_cache.clone();
        rt_h_cache.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/cache"),
                serde_json::json!({
                    "enabled": enabled,
                    "cache_conversation": conversation,
                    "ttl": ttl_s,
                }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Info, "Cache settings updated"),
                Err(e) => notify(
                    ToastKind::Error,
                    format!("Failed to update cache settings: {e}"),
                ),
            }
        });
    });

    // ── set-history-budget callback (`UB-10`) ─────────────────────────────────
    let rt_h_hist = rt.clone();
    let client_hist = Arc::clone(&http_client);
    let base_hist = http_base.clone();
    let ui_weak_hist = ui.as_weak();
    ui.on_set_history_budget(move |label| {
        let Some(budget) = history_label_tokens(label.as_str()) else {
            return;
        };
        if let Some(ui) = ui_weak_hist.upgrade() {
            ui.set_settings_history_budget(label.clone());
        }
        let client = Arc::clone(&client_hist);
        let base = base_hist.clone();
        rt_h_hist.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/history"),
                serde_json::json!({ "budget": budget }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Info, "History window budget updated"),
                Err(e) => notify(
                    ToastKind::Error,
                    format!("Failed to update history budget: {e}"),
                ),
            }
        });
    });

    // ── set-sensor-profile callback (`UB-10`) ─────────────────────────────────
    let rt_h_sensor = rt.clone();
    let client_sensor = Arc::clone(&http_client);
    let base_sensor = http_base.clone();
    let ui_weak_sensor = ui.as_weak();
    ui.on_set_sensor_profile(move |profile| {
        let p = profile.to_string();
        if let Some(ui) = ui_weak_sensor.upgrade() {
            ui.set_settings_sensor_profile(p.clone().into());
        }
        let client = Arc::clone(&client_sensor);
        let base = base_sensor.clone();
        rt_h_sensor.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/sensors/config"),
                serde_json::json!({ "profile": p }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Info, "Sensor profile updated"),
                Err(e) => notify(
                    ToastKind::Error,
                    format!("Failed to update sensor profile: {e}"),
                ),
            }
        });
    });

    // ── voice-backend callback (`UB-10`) ──────────────────────────────────────
    let rt_h_voice = rt.clone();
    let client_voice = Arc::clone(&http_client);
    let base_voice = http_base.clone();
    let ui_weak_voice = ui.as_weak();
    ui.on_set_voice_backend(move |backend| {
        let b = backend.to_string();
        if let Some(ui) = ui_weak_voice.upgrade() {
            ui.set_settings_voice_backend(b.clone().into());
        }
        let client = Arc::clone(&client_voice);
        let base = base_voice.clone();
        rt_h_voice.spawn(async move {
            match post_json_checked(
                &client,
                format!("{base}/api/voice"),
                serde_json::json!({ "voice_backend": b, "stt_backend": b }),
            )
            .await
            {
                Ok(_) => notify(ToastKind::Info, "Voice backend updated"),
                Err(e) => notify(
                    ToastKind::Error,
                    format!("Failed to update voice backend: {e}"),
                ),
            }
        });
    });

    // ── power-action callback ─────────────────────────────────────────────────
    let rt_h_pwr = rt.clone();
    let client_pwr = Arc::clone(&http_client);
    let base_pwr = http_base.clone();
    ui.on_power_action(move |action| {
        let action_str = action.to_string();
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
