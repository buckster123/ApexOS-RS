//! Session list, FTS5 search (`GET /api/sessions/search`), archive/unarchive,
//! custom rename (`POST /api/sessions/{id}/title`), and honest bulk actions (`U2`, `UB-21`).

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

/// Pure formatter for session row metadata badges (`agent · owner · worker · mesh · gzip`, `U2`).
pub(crate) fn format_session_badges(item: &Value) -> String {
    let mut parts = Vec::new();
    if item["is_worker"].as_bool().unwrap_or(false) {
        parts.push("⚙ worker".to_string());
    }
    if let Some(peer) = item["mesh_peer"].as_str().filter(|s| !s.is_empty()) {
        parts.push(format!("🛰 {peer}"));
    }
    if let Some(ag) = item["agent_id"].as_str().filter(|s| !s.is_empty()) {
        parts.push(ag.to_string());
    }
    if let Some(ow) = item["owner"].as_str().filter(|s| !s.is_empty()) {
        parts.push(ow.to_string());
    }
    if item["gzipped"].as_bool().unwrap_or(false) {
        parts.push("🗜 gz".to_string());
    }
    parts.join(" · ")
}

fn parse_session_row(item: &Value) -> SessionItem {
    let sid_str = item["session_id_str"]
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| item["session_id"].as_u64().unwrap_or(0).to_string());
    SessionItem {
        session_id: sid_str.into(),
        time_ago: format_time_ago(item["last_active"].as_u64().unwrap_or(0)).into(),
        message_count: item["message_count"].as_u64().unwrap_or(0) as i32,
        preview: item["preview"].as_str().unwrap_or("").into(),
        selected: false,
        title: item["title"].as_str().unwrap_or("").into(),
        badge_line: format_session_badges(item).into(),
        archived: item["archived"].as_bool().unwrap_or(false),
    }
}

pub(crate) async fn fetch_sessions_view(
    client: &reqwest::Client,
    base_url: &str,
    query: &str,
    archived: bool,
) -> Vec<SessionItem> {
    let arch_flag = if archived { 1 } else { 0 };
    let q = query.trim();
    if !q.is_empty() {
        let url = format!(
            "{base_url}/api/sessions/search?q={}&archived={arch_flag}",
            percent_encode_component(q)
        );
        let body = json_get(client, url).await;
        return body["hits"]
            .as_array()
            .map(|arr| arr.iter().map(parse_session_row).collect())
            .unwrap_or_default();
    }
    let url = if archived {
        format!("{base_url}/api/sessions?archived=1")
    } else {
        format!("{base_url}/api/sessions")
    };
    let body = json_get(client, url).await;
    body.as_array()
        .map(|arr| arr.iter().map(parse_session_row).collect())
        .unwrap_or_default()
}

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

pub(crate) async fn archive_one(client: &reqwest::Client, base_url: &str, id: u64) -> bool {
    match client
        .post(format!("{base_url}/api/sessions/{id}/archive"))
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

pub(crate) fn wire_sessions(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let tx = &shared.ws_tx;

    let spawn_reload = {
        let rt_h = rt.clone();
        let client_c = Arc::clone(&http_client);
        let base_c = http_base.clone();
        let uw = ui.as_weak();
        move |query: String, archived: bool| {
            let client = Arc::clone(&client_c);
            let base = base_c.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let items = fetch_sessions_view(&client, &base, &query, archived).await;
                slint::invoke_from_event_loop(move || {
                    replace_sessions(items);
                    clear_session_selection();
                    if let Some(ui) = uw2.upgrade() {
                        ui.set_sessions_selected_count(0);
                    }
                })
                .ok();
            });
        }
    };

    // ── refresh-sessions callback ─────────────────────────────────────────────
    {
        let reload = spawn_reload.clone();
        let uw = ui.as_weak();
        ui.on_refresh_sessions(move || {
            let (q, arch) = uw
                .upgrade()
                .map(|ui| {
                    let b = ui.global::<SessionsBridge>();
                    (b.get_search_query().to_string(), b.get_show_archived())
                })
                .unwrap_or_default();
            reload(q, arch);
        });
    }

    // ── SessionsBridge: FTS5 search, archive toggle, rename & unarchive (`U2`) ──
    {
        let reload = spawn_reload.clone();
        let uw = ui.as_weak();
        ui.global::<SessionsBridge>().on_search(move |q| {
            let arch = uw
                .upgrade()
                .map(|ui| ui.global::<SessionsBridge>().get_show_archived())
                .unwrap_or(false);
            reload(q.to_string(), arch);
        });
    }
    {
        let reload = spawn_reload.clone();
        let uw = ui.as_weak();
        ui.global::<SessionsBridge>()
            .on_toggle_archived(move |arch| {
                let q = uw
                    .upgrade()
                    .map(|ui| {
                        let b = ui.global::<SessionsBridge>();
                        b.set_show_archived(arch);
                        b.get_search_query().to_string()
                    })
                    .unwrap_or_default();
                reload(q, arch);
            });
    }
    {
        let base = http_base.clone();
        let client = Arc::clone(&http_client);
        let h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<SessionsBridge>()
            .on_rename_session(move |sid, title| {
                let Ok(id) = sid.as_str().parse::<u64>() else {
                    return;
                };
                let t = title.to_string();
                let (base, client, uw) = (base.clone(), Arc::clone(&client), uw.clone());
                h.spawn(async move {
                    let ok = match client
                        .post(format!("{base}/api/sessions/{id}/title"))
                        .json(&serde_json::json!({ "title": t }))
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
                        notify(ToastKind::Success, format!("Renamed session #{id}"));
                        slint::invoke_from_event_loop(move || {
                            if let Some(ui) = uw.upgrade() {
                                ui.invoke_refresh_sessions();
                            }
                        })
                        .ok();
                    } else {
                        notify(ToastKind::Error, "Could not rename session");
                    }
                });
            });
    }
    {
        let base = http_base.clone();
        let client = Arc::clone(&http_client);
        let h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<SessionsBridge>()
            .on_unarchive_session(move |sid| {
                let Ok(id) = sid.as_str().parse::<u64>() else {
                    return;
                };
                let (base, client, uw) = (base.clone(), Arc::clone(&client), uw.clone());
                h.spawn(async move {
                    let (ok, err_msg) = match client
                        .post(format!("{base}/api/sessions/{id}/unarchive"))
                        .timeout(std::time::Duration::from_secs(8))
                        .send()
                        .await
                    {
                        Ok(r) => {
                            let v = r.json::<Value>().await.unwrap_or_default();
                            (
                                v["ok"].as_bool().unwrap_or(false),
                                v["error"]
                                    .as_str()
                                    .unwrap_or("unarchive failed")
                                    .to_string(),
                            )
                        }
                        Err(e) => (false, e.to_string()),
                    };
                    if ok {
                        notify(
                            ToastKind::Success,
                            format!("Restored session #{id} to live list"),
                        );
                        slint::invoke_from_event_loop(move || {
                            if let Some(ui) = uw.upgrade() {
                                ui.invoke_refresh_sessions();
                            }
                        })
                        .ok();
                    } else {
                        notify(ToastKind::Warn, format!("Restore refused: {err_msg}"));
                    }
                });
            });
    }

    // ── restore-session callback ──────────────────────────────────────────────
    let tx_restore = tx.clone();
    let ui_weak_restore = ui.as_weak();
    ui.on_restore_session(move |session_id| {
        let sid_str = session_id.to_string();
        let Ok(sid_u64) = sid_str.parse::<u64>() else {
            return;
        };
        clear_messages();
        if let Some(ui) = ui_weak_restore.upgrade() {
            ui.global::<AgentBridge>().set_queued_prompt("".into());
            ui.set_current_view(0);
            ui.set_current_session_id(session_id);
            ui.set_status("Restoring…".into());
            ui.invoke_launch_app(0);
        }
        let payload = serde_json::json!({
            "type": "hello",
            "resume_session": sid_u64,
            "persona": current_persona_slug(),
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
                let (mut ok_n, mut refused) = (0usize, 0usize);
                for id in &ids {
                    if archive_one(&client, &base, *id).await {
                        ok_n += 1;
                    } else {
                        refused += 1;
                    }
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.invoke_refresh_sessions();
                    }
                })
                .ok();
                if refused > 0 {
                    notify(
                        ToastKind::Warn,
                        format!("Archived {ok_n}; skipped {refused} (root Session 0 stays live)"),
                    );
                } else {
                    notify(ToastKind::Info, format!("Archived {ok_n} session(s)"));
                }
            });
        });
    }
    {
        // UB-21: check JSON `{"ok": true}` via `delete_one` instead of HTTP 200 status!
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
                let (mut ok_n, mut refused) = (0usize, 0usize);
                for id in &ids {
                    if delete_one(&client, &base, *id).await {
                        ok_n += 1;
                    } else {
                        refused += 1;
                    }
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.invoke_refresh_sessions();
                    }
                })
                .ok();
                if refused > 0 {
                    notify(
                        ToastKind::Warn,
                        format!(
                            "Deleted {ok_n}; refused {refused} (root Session 0 cannot be deleted)"
                        ),
                    );
                } else {
                    notify(ToastKind::Warn, format!("Deleted {ok_n} session(s)"));
                }
            });
        });
    }
    {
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
                        kept += 1;
                    }
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.invoke_refresh_sessions();
                    }
                })
                .ok();
                if kept > 0 {
                    notify(
                        ToastKind::Warn,
                        format!("Saved + deleted {deleted}; kept {kept} (not consolidated/root)"),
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
