//! Workspace Files / Explorer (`📁`: inline media preview, host import/export,
//! multi-agent workspace switcher `UB-16`, USB pills/gating) and Notes (`📝`:
//! `.txt`/`.markdown` parity `UB-12`, dirty guard, Delete/Rename, Markdown preview).

use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use slint::Model;

use crate::*;

thread_local! {
    pub(crate) static NOTES_FILES: UiCell<Option<Rc<slint::VecModel<NoteItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static WORKSPACE_IMAGES: UiCell<Option<Rc<slint::VecModel<ImageItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static EXPLORER_ENTRIES: UiCell<Option<Rc<slint::VecModel<ExplorerEntry>>>> =
        const { UiCell::new(None) };
    pub(crate) static DRIVE_CANDIDATES: UiCell<Option<Rc<slint::VecModel<UsbCandidate>>>> =
        const { UiCell::new(None) };
}

pub(crate) fn replace_notes_files(items: Vec<NoteItem>) {
    NOTES_FILES.with(|m| {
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

pub(crate) fn replace_workspace_images(items: Vec<ImageItem>) {
    WORKSPACE_IMAGES.with(|m| {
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

pub(crate) fn replace_explorer_entries(items: Vec<ExplorerEntry>) {
    EXPLORER_ENTRIES.with(|m| {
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

pub(crate) fn replace_drive_candidates(items: Vec<UsbCandidate>) {
    DRIVE_CANDIDATES.with(|m| {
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

/// Icon for an Explorer entry — directory or file-by-extension.
pub(crate) fn explorer_glyph(is_dir: bool, ext: &str) -> &'static str {
    if is_dir {
        return "📁";
    }
    match ext {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" => "🖼",
        "mp4" | "webm" | "mov" | "mkv" => "🎬",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus" => "🎵",
        "md" | "markdown" | "txt" | "log" => "📄",
        "json" | "toml" | "yaml" | "yml" | "rs" | "py" | "js" | "sh" | "css" | "html" => "⚙",
        "pdf" => "📕",
        "zip" | "gz" | "tar" | "xz" => "🗜",
        _ => "📄",
    }
}

pub(crate) fn is_image_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
}

pub(crate) fn is_video_ext(ext: &str) -> bool {
    matches!(ext, "mp4" | "webm" | "mov" | "mkv")
}

pub(crate) fn is_audio_ext(ext: &str) -> bool {
    matches!(ext, "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" | "opus")
}

/// Format a mounted USB exo-workspace stick badge (`"42.1 GB free · 📦 Courier"`). Pure & unit-tested.
pub(crate) fn format_usb_pill(free_bytes: u64, total_bytes: u64, has_courier: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    if free_bytes > 0 || total_bytes > 0 {
        parts.push(format!("{} free", human_size(free_bytes)));
    }
    if has_courier {
        parts.push("📦 Courier".to_string());
    }
    parts.join(" · ")
}

/// Expand leading `~/` against `HOME` for desktop host file imports (`U3`). Pure & unit-tested.
pub(crate) fn expand_tilde_path(raw: &str, home: Option<&Path>) -> PathBuf {
    let trimmed = raw.trim();
    if let Some(rest) = trimmed.strip_prefix("~/") {
        if let Some(h) = home {
            return h.join(rest);
        }
    } else if trimmed == "~" {
        if let Some(h) = home {
            return h.to_path_buf();
        }
    }
    PathBuf::from(trimmed)
}

/// Pick a collision-free filename inside `downloads_dir` (`foo.png` -> `foo (1).png`). Pure & unit-tested.
pub(crate) fn unique_download_dest(downloads_dir: &Path, raw_name: &str) -> PathBuf {
    let safe_name = Path::new(raw_name.trim())
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty() && *s != "." && *s != "..")
        .unwrap_or("download.bin");
    let first = downloads_dir.join(safe_name);
    if !first.exists() {
        return first;
    }
    let stem = Path::new(safe_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("download");
    let ext = Path::new(safe_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    for n in 1..1000u32 {
        let cand = if ext.is_empty() {
            downloads_dir.join(format!("{stem} ({n})"))
        } else {
            downloads_dir.join(format!("{stem} ({n}).{ext}"))
        };
        if !cand.exists() {
            return cand;
        }
    }
    downloads_dir.join(format!("{safe_name}.new"))
}

pub(crate) async fn fetch_notes(client: &reqwest::Client, base_url: &str) -> Vec<NoteItem> {
    let body = match with_ws_agent(client.get(format!("{base_url}/api/notes")))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or(Value::Null),
        _ => Value::Null,
    };
    body["files"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|f| NoteItem {
            name: f["name"].as_str().unwrap_or("").into(),
            size_label: human_size(f["size"].as_u64().unwrap_or(0)).into(),
        })
        .collect()
}

pub(crate) async fn fetch_workspace_images(
    client: &reqwest::Client,
    base_url: &str,
) -> Vec<ImageItem> {
    let body = match with_ws_agent(client.get(format!("{base_url}/api/workspace/images")))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or(Value::Null),
        _ => Value::Null,
    };
    body["images"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|f| ImageItem {
            path: f["path"].as_str().unwrap_or("").into(),
            name: f["name"].as_str().unwrap_or("").into(),
        })
        .collect()
}

pub(crate) async fn fetch_workspace_agents(
    client: &reqwest::Client,
    base_url: &str,
) -> (Vec<String>, bool) {
    let body = json_get(client, format!("{base_url}/api/workspace/agents")).await;
    let privileged = body["privileged"].as_bool().unwrap_or(true);
    let agents: Vec<String> = body["agents"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    (agents, privileged)
}

pub(crate) async fn fetch_explorer_list(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
) -> (Vec<ExplorerEntry>, bool, Option<String>) {
    let body: Value = match with_ws_agent(client.get(format!("{base_url}/api/workspace/list")))
        .query(&[("path", path)])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(e) => {
            return (Vec::new(), true, Some(format!("list failed: {e}")));
        }
    };
    let usb_allowed = body["usb_allowed"].as_bool().unwrap_or(true);
    let err = body["error"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let entries = body["entries"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|e| {
            let is_dir = e["kind"].as_str() == Some("dir");
            let ext = e["ext"].as_str().unwrap_or("");
            let free_b = e["free_bytes"].as_u64().unwrap_or(0);
            let total_b = e["total_bytes"].as_u64().unwrap_or(0);
            let courier = e["has_courier"].as_bool().unwrap_or(false);
            ExplorerEntry {
                name: e["name"].as_str().unwrap_or("").into(),
                kind: e["kind"].as_str().unwrap_or("file").into(),
                size_label: if is_dir {
                    "".into()
                } else {
                    human_size(e["size"].as_u64().unwrap_or(0)).into()
                },
                ext: ext.into(),
                path: e["path"].as_str().unwrap_or("").into(),
                abs: "".into(),
                glyph: explorer_glyph(is_dir, ext).into(),
                pill: format_usb_pill(free_b, total_b, courier).into(),
            }
        })
        .collect();
    (entries, usb_allowed, err)
}

pub(crate) async fn workspace_op(
    client: &reqwest::Client,
    base_url: &str,
    endpoint: &str,
    body: Value,
) -> (bool, String) {
    match with_ws_agent(client.post(format!("{base_url}/api/workspace/{endpoint}")))
        .json(&body)
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await
    {
        Ok(r) => {
            let v: Value = r.json().await.unwrap_or(Value::Null);
            let ok = v["ok"].as_bool().unwrap_or(false);
            (ok, v["error"].as_str().unwrap_or("").to_string())
        }
        Err(e) => (false, format!("request failed: {e}")),
    }
}

pub(crate) async fn fetch_drive_candidates(
    client: &reqwest::Client,
    base_url: &str,
    mode: &str,
) -> Vec<UsbCandidate> {
    let body: Value = match client
        .get(format!("{base_url}/api/media/candidates"))
        .query(&[("mode", mode)])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    body["candidates"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|c| {
            let model = c["model"].as_str().unwrap_or("").trim();
            let size = c["size"].as_str().unwrap_or("");
            let label = c["label"].as_str().unwrap_or("");
            let fs = c["fstype"].as_str().unwrap_or("");
            let blank = c["blank"].as_bool().unwrap_or(false);
            let mut parts: Vec<String> = Vec::new();
            if !model.is_empty() {
                parts.push(model.to_string());
            }
            if !size.is_empty() {
                parts.push(size.to_string());
            }
            parts.push(if blank {
                "blank".to_string()
            } else if label.is_empty() {
                format!("unlabeled · {fs}")
            } else {
                format!("{label} · {fs}")
            });
            UsbCandidate {
                dev: c["dev"].as_str().unwrap_or("").into(),
                display: parts.join("  ·  ").into(),
                label: label.into(),
            }
        })
        .collect()
}

pub(crate) async fn fetch_explorer_read(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
) -> (String, bool) {
    let body: Value = match with_ws_agent(client.get(format!("{base_url}/api/workspace/read")))
        .query(&[("path", path)])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    let binary = body["binary"].as_bool().unwrap_or(false);
    let mut content = body["content"].as_str().unwrap_or("").to_string();
    if body["truncated"].as_bool().unwrap_or(false) {
        content.push_str("\n\n… (truncated)");
    }
    (content, binary)
}

pub(crate) async fn fetch_note_content(
    client: &reqwest::Client,
    base_url: &str,
    name: &str,
) -> Result<(String, String), String> {
    let resp = with_ws_agent(client.post(format!("{base_url}/api/notes/read")))
        .json(&serde_json::json!({ "name": name }))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
        .map_err(|e| format!("read failed: {e}"))?;
    let status = resp.status();
    let v: Value = resp.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let msg = v["error"]
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| format!("HTTP {}", status.as_u16()));
        return Err(msg);
    }
    let resolved_name = v["name"].as_str().unwrap_or(name).to_string();
    let content = v["content"].as_str().unwrap_or("").to_string();
    Ok((resolved_name, content))
}

fn sync_notes_preview(ui: &AppWindow) {
    let nb = ui.global::<NotesBridge>();
    if !nb.get_preview_mode() {
        return;
    }
    let text = ui.get_notes_current_text().to_string();
    let blocks: Vec<ReaderBlock> = parse_reader_markdown(&text)
        .into_iter()
        .map(|(kind, txt, depth)| ReaderBlock {
            kind: kind.into(),
            text: txt.into(),
            depth,
        })
        .collect();
    nb.set_preview_blocks(slint::ModelRc::from(Rc::new(slint::VecModel::from(blocks))));
}

fn perform_open_note_now(
    rt: &tokio::runtime::Handle,
    client: Arc<reqwest::Client>,
    base: String,
    ui_weak: slint::Weak<AppWindow>,
    name: String,
) {
    rt.spawn(async move {
        match fetch_note_content(&client, &base, &name).await {
            Ok((resolved, content)) => {
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_notes_current_name(resolved.into());
                        ui.set_notes_current_text(content.into());
                        let nb = ui.global::<NotesBridge>();
                        nb.set_dirty(false);
                        nb.set_pending_switch("".into());
                        nb.set_pending_label("".into());
                        sync_notes_preview(&ui);
                    }
                })
                .ok();
            }
            Err(e) => notify(ToastKind::Error, format!("Open note failed: {e}")),
        }
    });
}

fn perform_create_note_now(
    rt: &tokio::runtime::Handle,
    client: Arc<reqwest::Client>,
    base: String,
    ui_weak: slint::Weak<AppWindow>,
    name: String,
) {
    rt.spawn(async move {
        let created = with_ws_agent(client.post(format!("{base}/api/notes/write")))
            .json(&serde_json::json!({ "name": name, "content": "" }))
            .timeout(std::time::Duration::from_secs(8))
            .send()
            .await
            .ok()
            .filter(|r| r.status().is_success());
        let saved_name = match created {
            Some(r) => r
                .json::<Value>()
                .await
                .ok()
                .filter(|v| v["ok"].as_bool().unwrap_or(false))
                .and_then(|v| v["name"].as_str().map(|s| s.to_string())),
            None => None,
        };
        match saved_name {
            Some(sn) => {
                let items = fetch_notes(&client, &base).await;
                slint::invoke_from_event_loop(move || {
                    replace_notes_files(items);
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_notes_current_name(sn.into());
                        ui.set_notes_current_text("".into());
                        let nb = ui.global::<NotesBridge>();
                        nb.set_dirty(false);
                        nb.set_pending_switch("".into());
                        nb.set_pending_label("".into());
                        sync_notes_preview(&ui);
                    }
                })
                .ok();
            }
            None => notify(ToastKind::Error, "Failed to create note"),
        }
    });
}

/// Called from `ws.rs` when `Event::ToolResult` completes a `"notes_append"` tool call (`U3`).
pub(crate) fn notes_auto_refresh_after_tool(
    ui: &AppWindow,
    rt: &tokio::runtime::Handle,
    client: Arc<reqwest::Client>,
    base: String,
) {
    ui.invoke_refresh_notes();
    let open_name = ui.get_notes_current_name().to_string();
    let dirty = ui.global::<NotesBridge>().get_dirty();
    if !open_name.is_empty() && !dirty {
        perform_open_note_now(rt, client, base, ui.as_weak(), open_name);
    }
}

/// Refresh `ExplorerBridge.available_agents` & `usb_allowed` from `/api/workspace/agents` (`UB-16`).
pub(crate) fn refresh_workspace_scope(
    rt: &tokio::runtime::Handle,
    client: Arc<reqwest::Client>,
    base: String,
    ui_weak: slint::Weak<AppWindow>,
) {
    rt.spawn(async move {
        let (agents, privileged) = fetch_workspace_agents(&client, &base).await;
        let active = active_workspace_agent();
        slint::invoke_from_event_loop(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let eb = ui.global::<ExplorerBridge>();
                eb.set_usb_allowed(privileged);
                eb.set_active_agent(active.into());
                let model: Rc<slint::VecModel<slint::SharedString>> =
                    Rc::new(slint::VecModel::from(
                        agents
                            .into_iter()
                            .map(slint::SharedString::from)
                            .collect::<Vec<_>>(),
                    ));
                eb.set_available_agents(slint::ModelRc::from(model));
            }
        })
        .ok();
    });
}

fn is_desktop_host_env() -> bool {
    let backend = std::env::var("SLINT_BACKEND").unwrap_or_default();
    if backend.to_ascii_lowercase().contains("linuxkms") {
        return false;
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .is_some_and(|p| p.is_dir())
}

pub(crate) fn wire_explorer_and_notes(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;

    ui.global::<ExplorerBridge>()
        .set_is_desktop_host(is_desktop_host_env());
    refresh_workspace_scope(
        rt,
        Arc::clone(&http_client),
        http_base.clone(),
        ui.as_weak(),
    );

    // ── Workspace Agent Switcher (`UB-16`) ────────────────────────────────────
    {
        let uw = ui.as_weak();
        ui.global::<ExplorerBridge>()
            .on_select_workspace_agent(move |ag| {
                let chosen = select_workspace_agent_override(&ag);
                if let Some(ui) = uw.upgrade() {
                    ui.global::<ExplorerBridge>()
                        .set_active_agent(chosen.clone().into());
                    ui.invoke_explorer_navigate("".into());
                    ui.invoke_refresh_notes();
                    ui.invoke_refresh_audio();
                    ui.invoke_refresh_workspace_images();
                    notify(ToastKind::Info, format!("Workspace switched to {chosen}"));
                }
            });
    }

    // ── Notes (`📝`) + `NotesBridge` (`UB-12`) ────────────────────────────────
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        ui.on_refresh_notes(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            rt_h.spawn(async move {
                let items = fetch_notes(&client, &base).await;
                slint::invoke_from_event_loop(move || replace_notes_files(items)).ok();
            });
        });
    }

    {
        let uw = ui.as_weak();
        ui.global::<NotesBridge>().on_mark_dirty(move || {
            if let Some(ui) = uw.upgrade() {
                ui.global::<NotesBridge>().set_dirty(true);
            }
        });
    }

    {
        let uw = ui.as_weak();
        ui.global::<NotesBridge>().on_toggle_preview(move || {
            if let Some(ui) = uw.upgrade() {
                let nb = ui.global::<NotesBridge>();
                let next = !nb.get_preview_mode();
                nb.set_preview_mode(next);
                if next {
                    sync_notes_preview(&ui);
                }
            }
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_open_note(move |name| {
            let n = name.to_string();
            let Some(ui) = ui_weak.upgrade() else { return };
            if ui.get_notes_current_name().as_str() == n && !ui.global::<NotesBridge>().get_dirty()
            {
                return;
            }
            if ui.global::<NotesBridge>().get_dirty() && !ui.get_notes_current_name().is_empty() {
                let nb = ui.global::<NotesBridge>();
                nb.set_pending_switch(n.clone().into());
                nb.set_pending_label(n.into());
                return;
            }
            perform_open_note_now(&rt_h, Arc::clone(&client), base.clone(), ui_weak.clone(), n);
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_create_note(move |name| {
            let n = name.trim().to_string();
            if n.is_empty() {
                return;
            }
            let Some(ui) = ui_weak.upgrade() else { return };
            if ui.global::<NotesBridge>().get_dirty() && !ui.get_notes_current_name().is_empty() {
                let nb = ui.global::<NotesBridge>();
                nb.set_pending_switch(format!("__create__:{n}").into());
                nb.set_pending_label(n.into());
                return;
            }
            perform_create_note_now(&rt_h, Arc::clone(&client), base.clone(), ui_weak.clone(), n);
        });
    }

    {
        let uw = ui.as_weak();
        ui.global::<NotesBridge>().on_cancel_switch(move || {
            if let Some(ui) = uw.upgrade() {
                let nb = ui.global::<NotesBridge>();
                nb.set_pending_switch("".into());
                nb.set_pending_label("".into());
            }
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<NotesBridge>().on_confirm_discard(move || {
            let Some(ui) = uw.upgrade() else { return };
            let target = ui.global::<NotesBridge>().get_pending_switch().to_string();
            ui.global::<NotesBridge>().set_dirty(false);
            ui.global::<NotesBridge>().set_pending_switch("".into());
            ui.global::<NotesBridge>().set_pending_label("".into());
            if let Some(create_name) = target.strip_prefix("__create__:") {
                perform_create_note_now(
                    &rt_h,
                    Arc::clone(&client),
                    base.clone(),
                    uw.clone(),
                    create_name.to_string(),
                );
            } else if !target.is_empty() {
                perform_open_note_now(&rt_h, Arc::clone(&client), base.clone(), uw.clone(), target);
            }
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<NotesBridge>()
            .on_confirm_save_and_switch(move || {
                let Some(ui) = uw.upgrade() else { return };
                let cur_name = ui.get_notes_current_name().to_string();
                let cur_text = ui.get_notes_current_text().to_string();
                let target = ui.global::<NotesBridge>().get_pending_switch().to_string();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                let rt2 = rt_h.clone();
                rt_h.spawn(async move {
                    let ok = match with_ws_agent(client.post(format!("{base}/api/notes/write")))
                        .json(&serde_json::json!({ "name": cur_name, "content": cur_text }))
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
                    if !ok {
                        notify(ToastKind::Error, "Failed to save current note");
                        return;
                    }
                    let items = fetch_notes(&client, &base).await;
                    slint::invoke_from_event_loop(move || {
                        replace_notes_files(items);
                        if let Some(ui) = uw2.upgrade() {
                            let nb = ui.global::<NotesBridge>();
                            nb.set_dirty(false);
                            nb.set_pending_switch("".into());
                            nb.set_pending_label("".into());
                            if let Some(create_name) = target.strip_prefix("__create__:") {
                                perform_create_note_now(
                                    &rt2,
                                    Arc::clone(&client),
                                    base,
                                    uw2,
                                    create_name.to_string(),
                                );
                            } else if !target.is_empty() {
                                perform_open_note_now(&rt2, Arc::clone(&client), base, uw2, target);
                            }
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
        ui.on_save_note(move |name, text| {
            let client = Arc::clone(&client);
            let base = base.clone();
            let n = name.to_string();
            let content = text.to_string();
            let uw = uw.clone();
            rt_h.spawn(async move {
                let saved_name = match with_ws_agent(client.post(format!("{base}/api/notes/write")))
                    .json(&serde_json::json!({ "name": n, "content": content }))
                    .timeout(std::time::Duration::from_secs(8))
                    .send()
                    .await
                {
                    Ok(r) if r.status().is_success() => r
                        .json::<Value>()
                        .await
                        .ok()
                        .filter(|v| v["ok"].as_bool().unwrap_or(false))
                        .and_then(|v| v["name"].as_str().map(str::to_string)),
                    _ => None,
                };
                match saved_name {
                    Some(sn) => {
                        notify(ToastKind::Success, format!("Saved {sn}"));
                        let items = fetch_notes(&client, &base).await;
                        slint::invoke_from_event_loop(move || {
                            replace_notes_files(items);
                            if let Some(ui) = uw.upgrade() {
                                ui.set_notes_current_name(sn.into());
                                ui.global::<NotesBridge>().set_dirty(false);
                                sync_notes_preview(&ui);
                            }
                        })
                        .ok();
                    }
                    None => notify(ToastKind::Error, "Failed to save note"),
                }
            });
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<NotesBridge>().on_delete_note(move |name| {
            let n = name.to_string();
            if n.is_empty() {
                return;
            }
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = uw.clone();
            rt_h.spawn(async move {
                let ok = match with_ws_agent(client.post(format!("{base}/api/notes/delete")))
                    .json(&serde_json::json!({ "name": n }))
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
                };
                if ok {
                    notify(ToastKind::Success, format!("Deleted {n}"));
                    let items = fetch_notes(&client, &base).await;
                    slint::invoke_from_event_loop(move || {
                        replace_notes_files(items);
                        if let Some(ui) = uw.upgrade() {
                            if ui.get_notes_current_name().as_str() == n {
                                ui.set_notes_current_name("".into());
                                ui.set_notes_current_text("".into());
                                ui.global::<NotesBridge>().set_dirty(false);
                                ui.global::<NotesBridge>().set_preview_mode(false);
                            }
                        }
                    })
                    .ok();
                } else {
                    notify(ToastKind::Error, format!("Delete failed for {n}"));
                }
            });
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<NotesBridge>()
            .on_rename_note(move |old_name, new_name| {
                let old_n = old_name.to_string();
                let new_n = new_name.trim().to_string();
                if old_n.is_empty() || new_n.is_empty() {
                    return;
                }
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw = uw.clone();
                rt_h.spawn(async move {
                    let resp = with_ws_agent(client.post(format!("{base}/api/notes/rename")))
                        .json(&serde_json::json!({ "name": old_n, "new_name": new_n }))
                        .timeout(std::time::Duration::from_secs(8))
                        .send()
                        .await;
                    let v: Value = match resp {
                        Ok(r) => r.json().await.unwrap_or(Value::Null),
                        Err(_) => Value::Null,
                    };
                    if v["ok"].as_bool().unwrap_or(false) {
                        let resolved = v["name"].as_str().unwrap_or(&new_n).to_string();
                        notify(ToastKind::Success, format!("Renamed → {resolved}"));
                        let items = fetch_notes(&client, &base).await;
                        slint::invoke_from_event_loop(move || {
                            replace_notes_files(items);
                            if let Some(ui) = uw.upgrade() {
                                if ui.get_notes_current_name().as_str() == old_n {
                                    ui.set_notes_current_name(resolved.into());
                                }
                            }
                        })
                        .ok();
                    } else {
                        let err = v["error"].as_str().unwrap_or("rename failed");
                        notify(ToastKind::Error, format!("Rename failed: {err}"));
                    }
                });
            });
    }

    // ── Workspace Images Picker (`🖼`) ─────────────────────────────────────────
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        ui.on_refresh_workspace_images(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            rt_h.spawn(async move {
                let items = fetch_workspace_images(&client, &base).await;
                slint::invoke_from_event_loop(move || replace_workspace_images(items)).ok();
            });
        });
    }

    // ── Explorer (`📁 Files`) ────────────────────────────────────────────────
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_refresh_explorer(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = ui_weak.clone();
            let path = uw
                .upgrade()
                .map(|ui| ui.get_explorer_current_path().to_string())
                .unwrap_or_default();
            rt_h.spawn(async move {
                let (items, usb_ok, err) = fetch_explorer_list(&client, &base, &path).await;
                if let Some(e) = err {
                    notify(ToastKind::Error, format!("Files: {e}"));
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.global::<ExplorerBridge>().set_usb_allowed(usb_ok);
                    }
                    replace_explorer_entries(items);
                })
                .ok();
            });
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_explorer_navigate(move |path| {
            let client = Arc::clone(&client);
            let base = base.clone();
            let p = path.to_string();
            let uw = ui_weak.clone();
            if let Some(ui) = uw.upgrade() {
                media_player_stop_surface(&ui, MediaSurface::Explorer);
                ui.set_explorer_current_path(path.clone());
                ui.set_explorer_selected_path("".into());
                ui.set_explorer_selected_name("".into());
                ui.set_explorer_selected_info("".into());
                ui.set_explorer_preview_kind("none".into());
                ui.set_explorer_preview_text("".into());
                ui.set_explorer_can_attach(false);
            }
            rt_h.spawn(async move {
                let (items, usb_ok, err) = fetch_explorer_list(&client, &base, &p).await;
                if let Some(e) = err {
                    notify(ToastKind::Error, format!("Files: {e}"));
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.global::<ExplorerBridge>().set_usb_allowed(usb_ok);
                    }
                    replace_explorer_entries(items);
                })
                .ok();
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_explorer_up(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let cur = ui.get_explorer_current_path().to_string();
                if cur.is_empty() {
                    return;
                }
                let parent = cur
                    .rsplit_once('/')
                    .map(|(p, _)| p.to_string())
                    .unwrap_or_default();
                ui.invoke_explorer_navigate(parent.into());
            }
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_explorer_eject(move |label| {
            let label = label.to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = ui_weak.clone();
            rt_h.spawn(async move {
                let (ok, err_msg) = match client
                    .post(format!("{base}/api/media/eject"))
                    .json(&serde_json::json!({ "label": label }))
                    .timeout(std::time::Duration::from_secs(15))
                    .send()
                    .await
                {
                    Ok(r) => {
                        let v: Value = r.json().await.unwrap_or(Value::Null);
                        (
                            v["ok"].as_bool().unwrap_or(false),
                            v["error"].as_str().unwrap_or("eject failed").to_string(),
                        )
                    }
                    Err(e) => (false, e.to_string()),
                };
                if ok {
                    notify(
                        ToastKind::Success,
                        format!("Ejected {label} — safe to unplug"),
                    );
                } else {
                    notify(ToastKind::Error, format!("Eject {label} failed: {err_msg}"));
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ok {
                            ui.invoke_refresh_explorer();
                        }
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
        let ui_weak = ui.as_weak();
        ui.on_explorer_mkdir(move |name| {
            let name = name.to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = ui_weak.clone();
            let cur = uw
                .upgrade()
                .map(|ui| ui.get_explorer_current_path().to_string())
                .unwrap_or_default();
            let path = if cur.is_empty() {
                name.clone()
            } else {
                format!("{cur}/{name}")
            };
            rt_h.spawn(async move {
                let (ok, err) =
                    workspace_op(&client, &base, "mkdir", serde_json::json!({ "path": path }))
                        .await;
                if ok {
                    notify(ToastKind::Success, format!("Created folder {name}"));
                } else {
                    notify(ToastKind::Error, format!("New folder failed: {err}"));
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ok {
                            ui.invoke_refresh_explorer();
                        }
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
        let ui_weak = ui.as_weak();
        ui.on_explorer_rename(move |path, name| {
            let path = path.to_string();
            let name = name.to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = ui_weak.clone();
            rt_h.spawn(async move {
                let (ok, err) = workspace_op(
                    &client,
                    &base,
                    "rename",
                    serde_json::json!({ "path": path, "name": name }),
                )
                .await;
                if ok {
                    notify(ToastKind::Success, format!("Renamed to {name}"));
                } else {
                    notify(ToastKind::Error, format!("Rename failed: {err}"));
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ok {
                            ui.invoke_refresh_explorer();
                        }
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
        let ui_weak = ui.as_weak();
        ui.on_explorer_delete(move |path| {
            let path = path.to_string();
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = ui_weak.clone();
            rt_h.spawn(async move {
                let (ok, err) = workspace_op(
                    &client,
                    &base,
                    "delete",
                    serde_json::json!({ "path": path }),
                )
                .await;
                if ok {
                    notify(ToastKind::Success, format!("Deleted {name}"));
                } else {
                    notify(ToastKind::Error, format!("Delete failed: {err}"));
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ok {
                            ui.invoke_refresh_explorer();
                            if path == ui.get_explorer_selected_path().as_str() {
                                media_player_stop_surface(&ui, MediaSurface::Explorer);
                                ui.set_explorer_selected_path("".into());
                                ui.set_explorer_selected_name("".into());
                                ui.set_explorer_selected_info("".into());
                                ui.set_explorer_preview_kind("none".into());
                                ui.set_explorer_preview_text("".into());
                                ui.set_explorer_can_attach(false);
                            }
                        }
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
        let ui_weak = ui.as_weak();
        ui.on_explorer_paste(move |src, mode| {
            let src = src.to_string();
            let mode = mode.to_string();
            let name = src.rsplit('/').next().unwrap_or(&src).to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = ui_weak.clone();
            let dest = uw
                .upgrade()
                .map(|ui| ui.get_explorer_current_path().to_string())
                .unwrap_or_default();
            let endpoint = if mode == "cut" { "move" } else { "copy" };
            let verb = if mode == "cut" { "Moved" } else { "Copied" };
            rt_h.spawn(async move {
                let (ok, err) = workspace_op(
                    &client,
                    &base,
                    endpoint,
                    serde_json::json!({ "src": src, "dest": dest }),
                )
                .await;
                if ok {
                    notify(ToastKind::Success, format!("{verb} {name}"));
                } else {
                    notify(ToastKind::Error, format!("Paste failed: {err}"));
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        if ok {
                            ui.invoke_refresh_explorer();
                        }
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
        ui.on_explorer_drive_scan(move |mode| {
            let client = Arc::clone(&client);
            let base = base.clone();
            let mode = mode.to_string();
            rt_h.spawn(async move {
                let items = fetch_drive_candidates(&client, &base, &mode).await;
                slint::invoke_from_event_loop(move || replace_drive_candidates(items)).ok();
            });
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_explorer_drive_prep(move |dev, name, mode| {
            let dev = dev.to_string();
            let name = name.to_string();
            let mode = mode.to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = ui_weak.clone();
            if let Some(ui) = uw.upgrade() {
                ui.set_explorer_drive_busy(true);
                ui.set_explorer_drive_result("".into());
            }
            rt_h.spawn(async move {
                let resp: Value = match client
                    .post(format!("{base}/api/media/prep"))
                    .json(&serde_json::json!({ "dev": dev, "name": name, "mode": mode }))
                    .timeout(std::time::Duration::from_secs(35))
                    .send()
                    .await
                {
                    Ok(r) => r.json().await.unwrap_or(Value::Null),
                    Err(e) => {
                        serde_json::json!({ "ok": false, "error": format!("request failed: {e}") })
                    }
                };
                let ok = resp["ok"].as_bool().unwrap_or(false);
                let label = resp["label"].as_str().unwrap_or("").to_string();
                let err = resp["error"].as_str().unwrap_or("prep failed").to_string();
                if ok {
                    notify(ToastKind::Success, format!("USB drive ready: {label}"));
                } else {
                    notify(ToastKind::Error, format!("USB drive prep failed: {err}"));
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
                        ui.set_explorer_drive_busy(false);
                        if ok {
                            ui.set_explorer_drive_result("ok".into());
                            ui.invoke_explorer_navigate("media".into());
                        } else {
                            ui.set_explorer_drive_result(
                                format!("Couldn't set up the drive: {err}").into(),
                            );
                        }
                    }
                })
                .ok();
            });
        });
    }

    // ── Desktop Host Import (`⤒ Import`) & Export (`⤓ Save to ~/Downloads`) ───
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<ExplorerBridge>()
            .on_import_host_file(move |raw_host_path| {
                let raw = raw_host_path.to_string();
                let cur_dir = uw
                    .upgrade()
                    .map(|ui| ui.get_explorer_current_path().to_string())
                    .unwrap_or_default();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw = uw.clone();
                rt_h.spawn(async move {
                    let home = std::env::var_os("HOME").map(PathBuf::from);
                    let src_path = expand_tilde_path(&raw, home.as_deref());
                    let Some(fname) = src_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .map(str::to_string)
                    else {
                        notify(ToastKind::Error, "Import failed: invalid file path");
                        return;
                    };
                    let meta = match tokio::fs::metadata(&src_path).await {
                        Ok(m) if m.is_file() => m,
                        Ok(_) => {
                            notify(ToastKind::Error, "Import failed: path is a directory");
                            return;
                        }
                        Err(e) => {
                            notify(ToastKind::Error, format!("Import failed: {e}"));
                            return;
                        }
                    };
                    if meta.len() == 0 {
                        notify(ToastKind::Error, "Import failed: file is empty");
                        return;
                    }
                    if meta.len() > 256 * 1024 * 1024 {
                        notify(ToastKind::Error, "Import failed: file exceeds 256 MB cap");
                        return;
                    }
                    let bytes = match tokio::fs::read(&src_path).await {
                        Ok(b) => b,
                        Err(e) => {
                            notify(ToastKind::Error, format!("Read failed: {e}"));
                            return;
                        }
                    };
                    let target_rel = if cur_dir.is_empty() {
                        fname.clone()
                    } else {
                        format!("{cur_dir}/{fname}")
                    };
                    let resp = with_ws_agent(client.post(format!("{base}/api/workspace/upload")))
                        .query(&[("path", target_rel.as_str())])
                        .body(bytes)
                        .timeout(std::time::Duration::from_secs(60))
                        .send()
                        .await;
                    let v: Value = match resp {
                        Ok(r) => r.json().await.unwrap_or(Value::Null),
                        Err(e) => {
                            notify(ToastKind::Error, format!("Upload failed: {e}"));
                            return;
                        }
                    };
                    if v["ok"].as_bool().unwrap_or(false) {
                        notify(ToastKind::Success, format!("Imported {fname}"));
                        slint::invoke_from_event_loop(move || {
                            if let Some(ui) = uw.upgrade() {
                                ui.invoke_refresh_explorer();
                            }
                        })
                        .ok();
                    } else {
                        let err = v["error"].as_str().unwrap_or("upload failed");
                        notify(ToastKind::Error, format!("Import failed: {err}"));
                    }
                });
            });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        ui.global::<ExplorerBridge>()
            .on_export_to_downloads(move |rel_path| {
                let rel = rel_path.to_string();
                if rel.is_empty() {
                    return;
                }
                let client = Arc::clone(&client);
                let base = base.clone();
                rt_h.spawn(async move {
                    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
                        notify(ToastKind::Error, "HOME is not set on this host");
                        return;
                    };
                    let downloads = home.join("Downloads");
                    if let Err(e) = tokio::fs::create_dir_all(&downloads).await {
                        notify(ToastKind::Error, format!("~/Downloads error: {e}"));
                        return;
                    }
                    let resp =
                        match with_ws_agent(client.get(format!("{base}/api/workspace/download")))
                            .query(&[("path", rel.as_str())])
                            .timeout(std::time::Duration::from_secs(60))
                            .send()
                            .await
                        {
                            Ok(r) if r.status().is_success() => r,
                            Ok(r) => {
                                notify(
                                    ToastKind::Error,
                                    format!("Export failed: HTTP {}", r.status().as_u16()),
                                );
                                return;
                            }
                            Err(e) => {
                                notify(ToastKind::Error, format!("Export failed: {e}"));
                                return;
                            }
                        };
                    let bytes = match resp.bytes().await {
                        Ok(b) => b,
                        Err(e) => {
                            notify(ToastKind::Error, format!("Export read failed: {e}"));
                            return;
                        }
                    };
                    let base_name = rel.rsplit('/').next().unwrap_or("download.bin");
                    let dest = unique_download_dest(&downloads, base_name);
                    let final_name = dest
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(base_name)
                        .to_string();
                    let tmp = downloads.join(format!(".{final_name}.tmp"));
                    if let Err(e) = tokio::fs::write(&tmp, &bytes).await {
                        notify(ToastKind::Error, format!("Write failed: {e}"));
                        return;
                    }
                    if let Err(e) = tokio::fs::rename(&tmp, &dest).await {
                        let _ = tokio::fs::remove_file(&tmp).await;
                        notify(ToastKind::Error, format!("Save failed: {e}"));
                        return;
                    }
                    notify(
                        ToastKind::Success,
                        format!("Saved to ~/Downloads/{final_name}"),
                    );
                });
            });
    }

    // ── Cross-App Handoff (`Open in Audio Editor / Notes / Imaginarium`) ──────
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<ExplorerBridge>()
            .on_open_in_app(move |target_app, rel_path| {
                let Some(ui) = uw.upgrade() else { return };
                let rel = rel_path.to_string();
                let fname = rel.rsplit('/').next().unwrap_or(&rel).to_string();
                match target_app.as_str() {
                    "audio-editor" => {
                        media_player_stop_surface(&ui, MediaSurface::Explorer);
                        ui.invoke_launch_app(kind_ordinal(AppKind::AudioEditor));
                        ui.invoke_select_audio(rel.clone().into(), rel.into());
                    }
                    "notes" => {
                        ui.invoke_launch_app(kind_ordinal(AppKind::Notes));
                        if let Some(note_base) = rel.strip_prefix("notes/") {
                            if !note_base.contains('/') {
                                ui.invoke_open_note(note_base.into());
                                return;
                            }
                        }
                        // Copy workspace text file into `notes/<fname>` and open it.
                        let client = Arc::clone(&client);
                        let base = base.clone();
                        let uw2 = uw.clone();
                        rt_h.spawn(async move {
                            let (content, binary) = fetch_explorer_read(&client, &base, &rel).await;
                            if binary {
                                notify(ToastKind::Warn, "Binary file cannot open in Notes");
                                return;
                            }
                            let resp =
                                with_ws_agent(client.post(format!("{base}/api/notes/write")))
                                    .json(&serde_json::json!({ "name": fname, "content": content }))
                                    .timeout(std::time::Duration::from_secs(8))
                                    .send()
                                    .await;
                            let saved = match resp {
                                Ok(r) => r
                                    .json::<Value>()
                                    .await
                                    .ok()
                                    .and_then(|v| v["name"].as_str().map(str::to_string)),
                                Err(_) => None,
                            };
                            if let Some(sn) = saved {
                                let items = fetch_notes(&client, &base).await;
                                slint::invoke_from_event_loop(move || {
                                    replace_notes_files(items);
                                    if let Some(ui) = uw2.upgrade() {
                                        ui.invoke_open_note(sn.into());
                                    }
                                })
                                .ok();
                            }
                        });
                    }
                    "imaginarium" | "imagine" => {
                        media_player_stop_surface(&ui, MediaSurface::Explorer);
                        ui.invoke_launch_app(kind_ordinal(AppKind::Imagine));
                        if !rel.is_empty() {
                            ui.global::<ImaginariumBridge>()
                                .invoke_import_workspace_media(rel.into());
                        } else {
                            notify(
                                ToastKind::Info,
                                format!("Opened Imaginarium (workspace file: {fname})"),
                            );
                        }
                    }
                    _ => {}
                }
            });
    }

    // ── Explorer Select + Inline Image / Video / Audio / Text Preview ─────────
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_explorer_select(move |path, _abs, ext| {
            let p = path.to_string();
            let e = ext.to_ascii_lowercase();
            let name = p.rsplit('/').next().unwrap_or(&p).to_string();
            let Some(ui) = ui_weak.upgrade() else { return };
            media_player_stop_surface(&ui, MediaSurface::Explorer);
            ui.set_explorer_selected_path(path.clone());
            ui.set_explorer_selected_name(name.into());

            if is_image_ext(&e) {
                ui.set_explorer_preview_text("".into());
                ui.set_explorer_can_attach(true);
                ui.set_explorer_selected_info(
                    format!("{} image (loading…)", e.to_uppercase()).into(),
                );
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw = ui_weak.clone();
                let ext_up = e.to_uppercase();
                let sel_path = p.clone();
                rt_h.spawn(async move {
                    let decoded: Option<(u32, u32, Vec<u8>)> = async {
                        let resp =
                            with_ws_agent(client.get(format!("{base}/api/workspace/download")))
                                .query(&[("path", sel_path.as_str())])
                                .timeout(std::time::Duration::from_secs(12))
                                .send()
                                .await
                                .ok()?;
                        if !resp.status().is_success() {
                            return None;
                        }
                        let bytes = resp.bytes().await.ok()?;
                        tokio::task::spawn_blocking(move || {
                            let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
                            let (w, h) = (img.width(), img.height());
                            Some((w, h, img.into_raw()))
                        })
                        .await
                        .ok()?
                    }
                    .await;
                    slint::invoke_from_event_loop(move || {
                        let Some(ui) = uw.upgrade() else { return };
                        if ui.get_explorer_selected_path().as_str() != sel_path {
                            return;
                        }
                        match decoded {
                            Some((w, h, rgba)) => {
                                let buf =
                                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                        &rgba, w, h,
                                    );
                                ui.set_explorer_preview_image(slint::Image::from_rgba8(buf));
                                ui.set_explorer_preview_kind("image".into());
                                ui.set_explorer_selected_info(format!("{ext_up} · {w}×{h}").into());
                            }
                            None => {
                                ui.set_explorer_preview_kind("binary".into());
                                ui.set_explorer_selected_info(
                                    format!("{ext_up} image (no preview)").into(),
                                );
                            }
                        }
                    })
                    .ok();
                });
            } else if is_video_ext(&e) || is_audio_ext(&e) {
                let is_vid = is_video_ext(&e);
                let kind_str = if is_vid { "video" } else { "audio" };
                ui.set_explorer_can_attach(false);
                ui.set_explorer_preview_text("".into());
                ui.set_explorer_preview_kind(kind_str.into());
                ui.set_explorer_selected_info(
                    format!("{} media (loading…)", e.to_uppercase()).into(),
                );
                let mb = ui.global::<MediaBridge>();
                mb.set_active_surface("explorer".into());
                mb.set_state("loading".into());
                mb.set_has_video(false);
                mb.set_progress(0.0);
                mb.set_time_label("loading…".into());

                let client = Arc::clone(&client);
                let base = base.clone();
                let uw = ui_weak.clone();
                let ext_up = e.to_uppercase();
                let ext_cp = e.clone();
                let sel_path = p.clone();
                let ws_ag = active_workspace_agent();
                rt_h.spawn(async move {
                    let url = format!(
                        "{base}/api/workspace/download?path={}",
                        percent_encode_component(&sel_path)
                    );
                    let cached = download_media_to_cache(
                        &client,
                        &url,
                        Some(&ws_ag),
                        &format!("exp_{sel_path}"),
                        &ext_cp,
                    )
                    .await;
                    match cached {
                        Ok(local_path) => {
                            let probe = probe_media_file(&local_path).await;
                            let poster = if let Some((vw, vh)) = probe.video_dims {
                                let (sw, sh) = fit_dims(vw, vh, 640, 360);
                                decode_video_poster(&local_path, 0.0, sw, sh).await
                            } else {
                                None
                            };
                            slint::invoke_from_event_loop(move || {
                                let Some(ui) = uw.upgrade() else { return };
                                if ui.get_explorer_selected_path().as_str() != sel_path {
                                    return;
                                }
                                let mut info = ext_up;
                                if let Some((vw, vh)) = probe.video_dims {
                                    info.push_str(&format!(" · {vw}×{vh}"));
                                }
                                if probe.duration_s > 0.0 {
                                    info.push_str(&format!(
                                        " · {}",
                                        format_media_clock(probe.duration_s)
                                    ));
                                }
                                ui.set_explorer_selected_info(info.into());
                                media_player_stage_paused(
                                    &ui,
                                    MediaSurface::Explorer,
                                    local_path,
                                    probe,
                                    poster,
                                );
                            })
                            .ok();
                        }
                        Err(err) => {
                            notify(ToastKind::Error, format!("Media preview failed: {err}"));
                            slint::invoke_from_event_loop(move || {
                                if let Some(ui) = uw.upgrade() {
                                    if ui.get_explorer_selected_path().as_str() == sel_path {
                                        ui.set_explorer_preview_kind("binary".into());
                                        media_player_stop_surface(&ui, MediaSurface::Explorer);
                                    }
                                }
                            })
                            .ok();
                        }
                    }
                });
            } else {
                ui.set_explorer_can_attach(false);
                ui.set_explorer_selected_info(if e.is_empty() {
                    "file".into()
                } else {
                    format!("{} file", e.to_uppercase()).into()
                });
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw = ui_weak.clone();
                let sel_path = p.clone();
                rt_h.spawn(async move {
                    let (content, binary) = fetch_explorer_read(&client, &base, &sel_path).await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw.upgrade() {
                            if ui.get_explorer_selected_path().as_str() != sel_path {
                                return;
                            }
                            if binary {
                                ui.set_explorer_preview_kind("binary".into());
                                ui.set_explorer_preview_text("".into());
                            } else {
                                ui.set_explorer_preview_text(content.into());
                                ui.set_explorer_preview_kind("text".into());
                            }
                        }
                    })
                    .ok();
                });
            }
        });
    }

    // Explorer inline media transport (`MediaBridge.*_explorer_media`)
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>()
            .on_toggle_explorer_media(move || {
                if let Some(ui) = uw.upgrade() {
                    if !has_local_audio_pipeline() {
                        notify(
                            ToastKind::Error,
                            "Local ffmpeg/aplay not found on PATH for media playback",
                        );
                        return;
                    }
                    media_player_toggle_pause(&ui, &rt_h, MediaSurface::Explorer);
                }
            });
    }
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>().on_stop_explorer_media(move || {
            if let Some(ui) = uw.upgrade() {
                if ui.global::<MediaBridge>().get_state().as_str() == "playing" {
                    media_player_toggle_pause(&ui, &rt_h, MediaSurface::Explorer);
                }
                media_player_seek(&ui, &rt_h, MediaSurface::Explorer, 0.0);
            }
        });
    }
    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>()
            .on_seek_explorer_media(move |frac| {
                if let Some(ui) = uw.upgrade() {
                    media_player_seek(&ui, &rt_h, MediaSurface::Explorer, frac);
                }
            });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_explorer_attach(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let path = ui.get_explorer_selected_path().to_string();
                let name = ui.get_explorer_selected_name().to_string();
                if path.is_empty() {
                    return;
                }
                ui.set_staged_image_path(path.into());
                ui.set_staged_image_name(name.into());
                ui.set_current_view(0);
                notify(ToastKind::Success, "Image attached — open Chat and send");
            }
        });
    }
}
