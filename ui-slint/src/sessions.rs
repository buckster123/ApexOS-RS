//! Session list, restore, export, archive, consolidate, and bulk actions.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use slint::Model;

use crate::*;

thread_local! {
    pub(crate) static SESSIONS: UiCell<Option<Rc<slint::VecModel<SessionItem>>>> =
        const { UiCell::new(None) };
}
pub(crate) fn replace_sessions(items: Vec<SessionItem>) {
    SESSIONS.with(|s| {
        if let Some(model) = s.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for item in items {
                model.push(item);
            }
        }
    });
}

/// Session ids currently checked in the SESSIONS model. Slint-thread only
/// (reads the SESSIONS thread-local) — call from a callback handler.
pub(crate) fn selected_session_ids() -> Vec<u64> {
    SESSIONS.with(|s| {
        s.borrow(UiThread::current())
            .as_ref()
            .map(|m| {
                (0..m.row_count())
                    .filter_map(|i| m.row_data(i))
                    .filter(|it| it.selected)
                    .filter_map(|it| it.session_id.as_str().parse::<u64>().ok())
                    .collect()
            })
            .unwrap_or_default()
    })
}

/// Uncheck every session row. Slint-thread only.
pub(crate) fn clear_session_selection() {
    SESSIONS.with(|s| {
        if let Some(m) = s.borrow(UiThread::current()).as_ref() {
            for i in 0..m.row_count() {
                if let Some(mut it) = m.row_data(i) {
                    if it.selected {
                        it.selected = false;
                        m.set_row_data(i, it);
                    }
                }
            }
        }
    });
}

pub(crate) async fn fetch_sessions(client: &reqwest::Client, base_url: &str) -> Vec<SessionItem> {
    let resp = match client
        .get(format!("{base_url}/api/sessions"))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    {
        Ok(r) => r,
        Err(_) => return vec![],
    };
    let body: Value = match resp.json().await {
        Ok(v) => v,
        Err(_) => return vec![],
    };
    let arr = match body.as_array() {
        Some(a) => a,
        None => return vec![],
    };
    arr.iter()
        .map(|item| SessionItem {
            session_id: item["session_id"].as_u64().unwrap_or(0).to_string().into(),
            time_ago: format_time_ago(item["last_active"].as_u64().unwrap_or(0)).into(),
            message_count: item["message_count"].as_u64().unwrap_or(0) as i32,
            preview: item["preview"].as_str().unwrap_or("").into(),
            selected: false,
        })
        .collect()
}

// POST /api/sessions/export — export sessions to workspace/exports/, then toast.
// `body` is `{ids:[…]}` (selected) or `{all:true}`; format defaults to markdown.
pub(crate) async fn export_sessions(client: &reqwest::Client, base_url: &str, body: Value) {
    match client
        .post(format!("{base_url}/api/sessions/export"))
        .json(&body)
        .timeout(std::time::Duration::from_secs(20))
        .send()
        .await
    {
        Ok(r) => {
            let v: Value = r.json().await.unwrap_or_default();
            if v["ok"].as_bool().unwrap_or(false) {
                let n = v["count"].as_u64().unwrap_or(0);
                notify(
                    ToastKind::Success,
                    format!("Exported {n} session(s) → workspace/exports/"),
                );
            } else {
                notify(
                    ToastKind::Warn,
                    format!(
                        "Export failed: {}",
                        v["error"].as_str().unwrap_or("nothing exported")
                    ),
                );
            }
        }
        Err(e) => notify(ToastKind::Error, format!("Export error: {e}")),
    }
}

// POST /api/sessions/{id}/consolidate — distil a session into cerebro. Returns
// whether it succeeded (the endpoint replies 200 with {ok:bool}; the LLM summary
// can take a while, hence the generous timeout).
pub(crate) async fn consolidate_one(client: &reqwest::Client, base_url: &str, id: u64) -> bool {
    match client
        .post(format!("{base_url}/api/sessions/{id}/consolidate"))
        .timeout(std::time::Duration::from_secs(130))
        .send()
        .await
    {
        Ok(r) => r
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v["ok"].as_bool())
            .unwrap_or(false),
        Err(_) => false,
    }
}

// DELETE /api/sessions/{id} — returns whether the transcript was actually removed
// (checks body `ok`, not just status — root 0 is refused with 200 + ok:false).
pub(crate) async fn delete_one(client: &reqwest::Client, base_url: &str, id: u64) -> bool {
    match client
        .delete(format!("{base_url}/api/sessions/{id}"))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    {
        Ok(r) => r
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v["ok"].as_bool())
            .unwrap_or(false),
        Err(_) => false,
    }
}

// Client-side mic capture. Like client-side TTS, the UI records in the user's
// session (a local `arecord`), so it reaches the mic — unlike agentd's server-side
// /api/record/* (the sandboxed agentd user can't reach a desktop's PipeWire). The
// captured WAV is POSTed to /api/transcribe (which runs the STT backend plan).

pub(crate) fn wire_sessions(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let tx = &shared.ws_tx;
    // ── refresh-sessions callback ─────────────────────────────────────────────
    let rt_handle = rt.clone();
    let client_sess = Arc::clone(&http_client);
    let http_base_sess = http_base.clone();
    ui.on_refresh_sessions(move || {
        let base = http_base_sess.clone();
        let client = Arc::clone(&client_sess);
        rt_handle.spawn(async move {
            let items = fetch_sessions(&client, &base).await;
            slint::invoke_from_event_loop(move || {
                replace_sessions(items);
            })
            .ok();
        });
    });

    // ── restore-session callback ──────────────────────────────────────────────
    let tx_restore = tx.clone();
    let ui_weak_restore = ui.as_weak();
    ui.on_restore_session(move |session_id| {
        let sid_str = session_id.to_string();
        let Ok(sid_u64) = sid_str.parse::<u64>() else {
            return;
        };
        // Clear current message list and switch to chat view
        clear_messages();
        if let Some(ui) = ui_weak_restore.upgrade() {
            ui.set_current_view(0);
            ui.set_current_session_id(session_id);
            ui.set_status("Restoring…".into());
            ui.invoke_launch_app(0); // AppKind::Chat ordinal
        }
        // Ask agentd to replay the session (Rust agentd: hello + resume_session field)
        let payload = serde_json::json!({
            "type": "hello",
            "resume_session": sid_u64
        })
        .to_string();
        tx_restore.send(payload).ok();
    });

    // ── Session management: select / export / archive / delete ────────────────
    {
        let uw = ui.as_weak();
        ui.on_sessions_toggle_select(move |id| {
            SESSIONS.with(|s| {
                if let Some(m) = s.borrow(UiThread::current()).as_ref() {
                    for i in 0..m.row_count() {
                        if let Some(mut it) = m.row_data(i) {
                            if it.session_id == id {
                                it.selected = !it.selected;
                                m.set_row_data(i, it);
                                break;
                            }
                        }
                    }
                }
            });
            if let Some(ui) = uw.upgrade() {
                ui.set_sessions_selected_count(selected_session_ids().len() as i32);
            }
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_sessions_clear_selection(move || {
            clear_session_selection();
            if let Some(ui) = uw.upgrade() {
                ui.set_sessions_selected_count(0);
            }
        });
    }
    {
        let base = http_base.clone();
        let client = Arc::clone(&http_client);
        let h = rt.clone();
        ui.on_sessions_export_selected(move || {
            let ids = selected_session_ids();
            if ids.is_empty() {
                return;
            }
            let (base, client) = (base.clone(), Arc::clone(&client));
            h.spawn(async move {
                export_sessions(
                    &client,
                    &base,
                    serde_json::json!({ "ids": ids, "format": "md" }),
                )
                .await;
            });
        });
    }
    {
        let base = http_base.clone();
        let client = Arc::clone(&http_client);
        let h = rt.clone();
        ui.on_sessions_export_all(move || {
            let (base, client) = (base.clone(), Arc::clone(&client));
            h.spawn(async move {
                export_sessions(
                    &client,
                    &base,
                    serde_json::json!({ "all": true, "format": "md" }),
                )
                .await;
            });
        });
    }
    {
        let base = http_base.clone();
        let client = Arc::clone(&http_client);
        let h = rt.clone();
        let uw = ui.as_weak();
        ui.on_sessions_archive_selected(move || {
            let ids = selected_session_ids();
            if ids.is_empty() {
                return;
            }
            let (base, client, uw) = (base.clone(), Arc::clone(&client), uw.clone());
            h.spawn(async move {
                let mut n = 0;
                for id in &ids {
                    if client
                        .post(format!("{base}/api/sessions/{id}/archive"))
                        .timeout(std::time::Duration::from_secs(8))
                        .send()
                        .await
                        .map(|r| r.status().is_success())
                        .unwrap_or(false)
                    {
                        n += 1;
                    }
                }
                let items = fetch_sessions(&client, &base).await;
                slint::invoke_from_event_loop(move || {
                    replace_sessions(items);
                    clear_session_selection();
                    if let Some(ui) = uw.upgrade() {
                        ui.set_sessions_selected_count(0);
                    }
                })
                .ok();
                notify(ToastKind::Info, format!("Archived {n} session(s)"));
            });
        });
    }
    {
        let base = http_base.clone();
        let client = Arc::clone(&http_client);
        let h = rt.clone();
        let uw = ui.as_weak();
        ui.on_sessions_delete_selected(move || {
            let ids = selected_session_ids();
            if ids.is_empty() {
                return;
            }
            let (base, client, uw) = (base.clone(), Arc::clone(&client), uw.clone());
            h.spawn(async move {
                let mut n = 0;
                for id in &ids {
                    if client
                        .delete(format!("{base}/api/sessions/{id}"))
                        .timeout(std::time::Duration::from_secs(8))
                        .send()
                        .await
                        .ok()
                        .map(|r| r.status().is_success())
                        .unwrap_or(false)
                    {
                        n += 1;
                    }
                }
                let items = fetch_sessions(&client, &base).await;
                slint::invoke_from_event_loop(move || {
                    replace_sessions(items);
                    clear_session_selection();
                    if let Some(ui) = uw.upgrade() {
                        ui.set_sessions_selected_count(0);
                    }
                })
                .ok();
                notify(ToastKind::Warn, format!("Deleted {n} session(s)"));
            });
        });
    }
    {
        // Consolidate selected → cerebro (no delete). Sequential LLM calls; toasts
        // bracket the run since it can take a few seconds per session.
        let base = http_base.clone();
        let client = Arc::clone(&http_client);
        let h = rt.clone();
        let uw = ui.as_weak();
        ui.on_sessions_consolidate_selected(move || {
            let ids = selected_session_ids();
            if ids.is_empty() {
                return;
            }
            let (base, client, uw) = (base.clone(), Arc::clone(&client), uw.clone());
            h.spawn(async move {
                notify(
                    ToastKind::Info,
                    format!("Consolidating {} session(s) into cerebro…", ids.len()),
                );
                let mut ok = 0;
                for id in &ids {
                    if consolidate_one(&client, &base, *id).await {
                        ok += 1;
                    }
                }
                slint::invoke_from_event_loop(move || {
                    clear_session_selection();
                    if let Some(ui) = uw.upgrade() {
                        ui.set_sessions_selected_count(0);
                    }
                })
                .ok();
                notify(
                    ToastKind::Success,
                    format!("Consolidated {ok}/{} into cerebro", ids.len()),
                );
            });
        });
    }
    {
        // Consolidate selected → cerebro, THEN delete. A session whose consolidation
        // FAILS is kept (never lose data to a failed extraction).
        let base = http_base.clone();
        let client = Arc::clone(&http_client);
        let h = rt.clone();
        let uw = ui.as_weak();
        ui.on_sessions_consolidate_delete_selected(move || {
            let ids = selected_session_ids();
            if ids.is_empty() {
                return;
            }
            let (base, client, uw) = (base.clone(), Arc::clone(&client), uw.clone());
            h.spawn(async move {
                notify(
                    ToastKind::Info,
                    format!("Consolidating {} session(s) before delete…", ids.len()),
                );
                let (mut deleted, mut kept) = (0, 0);
                for id in &ids {
                    if consolidate_one(&client, &base, *id).await
                        && delete_one(&client, &base, *id).await
                    {
                        deleted += 1;
                    } else {
                        kept += 1; // consolidation (or delete) failed → keep the session
                    }
                }
                let items = fetch_sessions(&client, &base).await;
                slint::invoke_from_event_loop(move || {
                    replace_sessions(items);
                    clear_session_selection();
                    if let Some(ui) = uw.upgrade() {
                        ui.set_sessions_selected_count(0);
                    }
                })
                .ok();
                if kept > 0 {
                    notify(
                        ToastKind::Warn,
                        format!("Saved + deleted {deleted}; kept {kept} (not consolidated)"),
                    );
                } else {
                    notify(
                        ToastKind::Success,
                        format!("Consolidated → cerebro + deleted {deleted}"),
                    );
                }
            });
        });
    }
}
