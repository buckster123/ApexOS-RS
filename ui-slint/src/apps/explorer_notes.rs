//! Workspace Files / Explorer (`📁`), USB exo-workspace prep/eject, and Notes (`📝`).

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
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "aac" => "🎵",
        "md" | "txt" | "log" => "📄",
        "json" | "toml" | "yaml" | "yml" | "rs" | "py" | "js" | "sh" | "css" | "html" => "⚙",
        "pdf" => "📕",
        "zip" | "gz" | "tar" | "xz" => "🗜",
        _ => "📄",
    }
}

/// True when an extension is a previewable raster image (loaded directly from the
/// absolute path — UI + agentd are co-located on the kiosk / desktop).
pub(crate) fn is_image_ext(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp")
}

pub(crate) async fn fetch_notes(client: &reqwest::Client, base_url: &str) -> Vec<NoteItem> {
    // GET /api/notes → { files: [{ name, size }] }
    let body = json_get(client, format!("{base_url}/api/notes")).await;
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
    // GET /api/workspace/images → { images: [{ path, name, size, modified }] } (newest first)
    let body = json_get(client, format!("{base_url}/api/workspace/images")).await;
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

pub(crate) async fn fetch_explorer_list(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
) -> Vec<ExplorerEntry> {
    // GET /api/workspace/list?path= → { entries: [{ name, kind, size, ext, path, abs }] }
    let body: Value = match client
        .get(format!("{base_url}/api/workspace/list"))
        .query(&[("path", path)])
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    body["entries"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|e| {
            let is_dir = e["kind"].as_str() == Some("dir");
            let ext = e["ext"].as_str().unwrap_or("");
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
                abs: e["abs"].as_str().unwrap_or("").into(),
                glyph: explorer_glyph(is_dir, ext).into(),
            }
        })
        .collect()
}

/// POST a confined workspace write op (mkdir/delete/rename/move/copy). Returns
/// (ok, error) — `error` is the server's message on failure, "" on success.
pub(crate) async fn workspace_op(
    client: &reqwest::Client,
    base_url: &str,
    endpoint: &str,
    body: Value,
) -> (bool, String) {
    match client
        .post(format!("{base_url}/api/workspace/{endpoint}"))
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

/// GET /api/media/candidates?mode= → the USB sticks the "Use this drive" picker can adopt
/// (`relabel` = keep-files set; `format` = the broader wipeable set). Rust pre-formats each
/// into one display line ("SanDisk Ultra · 57.3 GB · MYSTICK (exfat)" / "… · blank").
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

/// GET /api/workspace/read?path= → (content, binary). Empty + binary=true on a
/// non-text file; empty + false on error.
pub(crate) async fn fetch_explorer_read(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
) -> (String, bool) {
    let body: Value = match client
        .get(format!("{base_url}/api/workspace/read"))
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

/// POST /api/notes/read → the note's content (empty string on any error).
pub(crate) async fn fetch_note_content(
    client: &reqwest::Client,
    base_url: &str,
    name: &str,
) -> String {
    match client
        .post(format!("{base_url}/api/notes/read"))
        .json(&serde_json::json!({ "name": name }))
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v["content"].as_str().map(|s| s.to_string()))
            .unwrap_or_default(),
        _ => String::new(),
    }
}

pub(crate) fn wire_explorer_and_notes(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    // ── Notes callbacks ───────────────────────────────────────────────────────
    let rt_h_nref = rt.clone();
    let client_nref = Arc::clone(&http_client);
    let base_nref = http_base.clone();
    ui.on_refresh_notes(move || {
        let client = Arc::clone(&client_nref);
        let base = base_nref.clone();
        rt_h_nref.spawn(async move {
            let items = fetch_notes(&client, &base).await;
            slint::invoke_from_event_loop(move || replace_notes_files(items)).ok();
        });
    });

    // Image attach (🖼): refresh the workspace-image picker on demand.
    let rt_h_wsimg = rt.clone();
    let client_wsimg = Arc::clone(&http_client);
    let base_wsimg = http_base.clone();
    ui.on_refresh_workspace_images(move || {
        let client = Arc::clone(&client_wsimg);
        let base = base_wsimg.clone();
        rt_h_wsimg.spawn(async move {
            let items = fetch_workspace_images(&client, &base).await;
            slint::invoke_from_event_loop(move || replace_workspace_images(items)).ok();
        });
    });

    // ── Explorer (📁 Files) ───────────────────────────────────────────────────
    // refresh: re-list the current directory.
    let rt_h_exr = rt.clone();
    let client_exr = Arc::clone(&http_client);
    let base_exr = http_base.clone();
    let ui_weak_exr = ui.as_weak();
    ui.on_refresh_explorer(move || {
        let client = Arc::clone(&client_exr);
        let base = base_exr.clone();
        let path = ui_weak_exr
            .upgrade()
            .map(|ui| ui.get_explorer_current_path().to_string())
            .unwrap_or_default();
        rt_h_exr.spawn(async move {
            let items = fetch_explorer_list(&client, &base, &path).await;
            slint::invoke_from_event_loop(move || replace_explorer_entries(items)).ok();
        });
    });

    // navigate: enter a directory (clears any selection).
    let rt_h_exn = rt.clone();
    let client_exn = Arc::clone(&http_client);
    let base_exn = http_base.clone();
    let ui_weak_exn = ui.as_weak();
    ui.on_explorer_navigate(move |path| {
        let client = Arc::clone(&client_exn);
        let base = base_exn.clone();
        let p = path.to_string();
        if let Some(ui) = ui_weak_exn.upgrade() {
            ui.set_explorer_current_path(path.clone());
            ui.set_explorer_selected_path("".into());
            ui.set_explorer_selected_name("".into());
            ui.set_explorer_selected_info("".into());
            ui.set_explorer_preview_kind("none".into());
            ui.set_explorer_preview_text("".into());
            ui.set_explorer_can_attach(false);
        }
        rt_h_exn.spawn(async move {
            let items = fetch_explorer_list(&client, &base, &p).await;
            slint::invoke_from_event_loop(move || replace_explorer_entries(items)).ok();
        });
    });

    // up: navigate to the parent of the current directory.
    let ui_weak_exu = ui.as_weak();
    ui.on_explorer_up(move || {
        if let Some(ui) = ui_weak_exu.upgrade() {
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

    // eject: safe-unmount an exo-workspace stick (POST /api/media/eject {label}); on
    // success refresh the Explorer so the now-gone stick disappears from media/.
    let rt_h_exe = rt.clone();
    let client_exe = Arc::clone(&http_client);
    let base_exe = http_base.clone();
    let ui_weak_exe = ui.as_weak();
    ui.on_explorer_eject(move |label| {
        let label = label.to_string();
        let client = Arc::clone(&client_exe);
        let base = base_exe.clone();
        let uw = ui_weak_exe.clone();
        rt_h_exe.spawn(async move {
            let ok = match client
                .post(format!("{base}/api/media/eject"))
                .json(&serde_json::json!({ "label": label }))
                .timeout(std::time::Duration::from_secs(15))
                .send()
                .await
            {
                Ok(r) => r
                    .json::<serde_json::Value>()
                    .await
                    .ok()
                    .and_then(|v| v["ok"].as_bool())
                    .unwrap_or(false),
                Err(_) => false,
            };
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw.upgrade() {
                    if ok {
                        ui.invoke_refresh_explorer();
                    }
                    ui.set_status(
                        if ok {
                            format!("Ejected {label} — safe to remove")
                        } else {
                            format!("Eject failed: {label}")
                        }
                        .into(),
                    );
                }
            })
            .ok();
        });
    });

    // mkdir: create a new folder in the current directory (POST /api/workspace/mkdir).
    let rt_h_exmk = rt.clone();
    let client_exmk = Arc::clone(&http_client);
    let base_exmk = http_base.clone();
    let ui_weak_exmk = ui.as_weak();
    ui.on_explorer_mkdir(move |name| {
        let name = name.to_string();
        let client = Arc::clone(&client_exmk);
        let base = base_exmk.clone();
        let uw = ui_weak_exmk.clone();
        let cur = uw
            .upgrade()
            .map(|ui| ui.get_explorer_current_path().to_string())
            .unwrap_or_default();
        let path = if cur.is_empty() {
            name.clone()
        } else {
            format!("{cur}/{name}")
        };
        rt_h_exmk.spawn(async move {
            let (ok, err) =
                workspace_op(&client, &base, "mkdir", serde_json::json!({ "path": path })).await;
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw.upgrade() {
                    if ok {
                        ui.invoke_refresh_explorer();
                    }
                    ui.set_status(
                        if ok {
                            format!("Created folder {name}")
                        } else {
                            format!("New folder failed: {err}")
                        }
                        .into(),
                    );
                }
            })
            .ok();
        });
    });

    // rename: rename an entry in place (POST /api/workspace/rename {path, name}).
    let rt_h_exrn = rt.clone();
    let client_exrn = Arc::clone(&http_client);
    let base_exrn = http_base.clone();
    let ui_weak_exrn = ui.as_weak();
    ui.on_explorer_rename(move |path, name| {
        let path = path.to_string();
        let name = name.to_string();
        let client = Arc::clone(&client_exrn);
        let base = base_exrn.clone();
        let uw = ui_weak_exrn.clone();
        rt_h_exrn.spawn(async move {
            let (ok, err) = workspace_op(
                &client,
                &base,
                "rename",
                serde_json::json!({ "path": path, "name": name }),
            )
            .await;
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw.upgrade() {
                    if ok {
                        ui.invoke_refresh_explorer();
                    }
                    ui.set_status(
                        if ok {
                            format!("Renamed to {name}")
                        } else {
                            format!("Rename failed: {err}")
                        }
                        .into(),
                    );
                }
            })
            .ok();
        });
    });

    // delete: remove a file/folder (POST /api/workspace/delete {path}); clears the
    // preview if the deleted entry was the one on show.
    let rt_h_exdl = rt.clone();
    let client_exdl = Arc::clone(&http_client);
    let base_exdl = http_base.clone();
    let ui_weak_exdl = ui.as_weak();
    ui.on_explorer_delete(move |path| {
        let path = path.to_string();
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let client = Arc::clone(&client_exdl);
        let base = base_exdl.clone();
        let uw = ui_weak_exdl.clone();
        rt_h_exdl.spawn(async move {
            let (ok, err) = workspace_op(
                &client,
                &base,
                "delete",
                serde_json::json!({ "path": path }),
            )
            .await;
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw.upgrade() {
                    if ok {
                        ui.invoke_refresh_explorer();
                        if path == ui.get_explorer_selected_path().as_str() {
                            ui.set_explorer_selected_path("".into());
                            ui.set_explorer_selected_name("".into());
                            ui.set_explorer_selected_info("".into());
                            ui.set_explorer_preview_kind("none".into());
                            ui.set_explorer_preview_text("".into());
                            ui.set_explorer_can_attach(false);
                        }
                    }
                    ui.set_status(
                        if ok {
                            format!("Deleted {name}")
                        } else {
                            format!("Delete failed: {err}")
                        }
                        .into(),
                    );
                }
            })
            .ok();
        });
    });

    // paste: move (cut) or copy the clipboard entry into the current directory
    // (POST /api/workspace/{move,copy} {src, dest}). dest = the folder in view.
    let rt_h_expt = rt.clone();
    let client_expt = Arc::clone(&http_client);
    let base_expt = http_base.clone();
    let ui_weak_expt = ui.as_weak();
    ui.on_explorer_paste(move |src, mode| {
        let src = src.to_string();
        let mode = mode.to_string();
        let name = src.rsplit('/').next().unwrap_or(&src).to_string();
        let client = Arc::clone(&client_expt);
        let base = base_expt.clone();
        let uw = ui_weak_expt.clone();
        let dest = uw
            .upgrade()
            .map(|ui| ui.get_explorer_current_path().to_string())
            .unwrap_or_default();
        let endpoint = if mode == "cut" { "move" } else { "copy" };
        let verb = if mode == "cut" { "Moved" } else { "Copied" };
        rt_h_expt.spawn(async move {
            let (ok, err) = workspace_op(
                &client,
                &base,
                endpoint,
                serde_json::json!({ "src": src, "dest": dest }),
            )
            .await;
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw.upgrade() {
                    if ok {
                        ui.invoke_refresh_explorer();
                    }
                    ui.set_status(
                        if ok {
                            format!("{verb} {name}")
                        } else {
                            format!("Paste failed: {err}")
                        }
                        .into(),
                    );
                }
            })
            .ok();
        });
    });

    // drive-scan: (re)list the USB sticks "Use this drive" can adopt → the picker model.
    let rt_h_exds = rt.clone();
    let client_exds = Arc::clone(&http_client);
    let base_exds = http_base.clone();
    ui.on_explorer_drive_scan(move |mode| {
        let client = Arc::clone(&client_exds);
        let base = base_exds.clone();
        let mode = mode.to_string();
        rt_h_exds.spawn(async move {
            let items = fetch_drive_candidates(&client, &base, &mode).await;
            slint::invoke_from_event_loop(move || replace_drive_candidates(items)).ok();
        });
    });

    // drive-prep: adopt the picked stick as an exo-workspace (POST /api/media/prep,
    // relabel mode). Shows a busy state for the ≤25s prep; on success the picker
    // auto-closes (the view's `changed drive-result` handler), and we hop to media/.
    let rt_h_exdp = rt.clone();
    let client_exdp = Arc::clone(&http_client);
    let base_exdp = http_base.clone();
    let ui_weak_exdp = ui.as_weak();
    ui.on_explorer_drive_prep(move |dev, name, mode| {
        let dev = dev.to_string();
        let name = name.to_string();
        let mode = mode.to_string();
        let client = Arc::clone(&client_exdp);
        let base = base_exdp.clone();
        let uw = ui_weak_exdp.clone();
        if let Some(ui) = uw.upgrade() {
            ui.set_explorer_drive_busy(true);
            ui.set_explorer_drive_result("".into());
        }
        rt_h_exdp.spawn(async move {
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
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw.upgrade() {
                    ui.set_explorer_drive_busy(false);
                    if ok {
                        ui.set_explorer_drive_result("ok".into()); // view auto-closes the picker + confirm
                        ui.set_status(format!("Drive ready: {label} (in media/)").into());
                        ui.invoke_explorer_navigate("media".into()); // show the freshly-adopted stick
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

    // select: a file was clicked — load its preview (image from abs path; text via
    // the read endpoint; otherwise binary/no-preview).
    let rt_h_exs = rt.clone();
    let client_exs = Arc::clone(&http_client);
    let base_exs = http_base.clone();
    let ui_weak_exs = ui.as_weak();
    ui.on_explorer_select(move |path, _abs, ext| {
        let p = path.to_string();
        let e = ext.to_string();
        let name = p.rsplit('/').next().unwrap_or(&p).to_string();
        let Some(ui) = ui_weak_exs.upgrade() else {
            return;
        };
        ui.set_explorer_selected_path(path.clone());
        ui.set_explorer_selected_name(name.into());

        if is_image_ext(&e) {
            // Decode image previews asynchronously via HTTP (`H-22`) so remote
            // nodes work and 60fps UI frames never block on synchronous disk IO.
            ui.set_explorer_preview_text("".into());
            ui.set_explorer_can_attach(true);
            ui.set_explorer_selected_info(format!("{} image (loading…)", e.to_uppercase()).into());
            let client = Arc::clone(&client_exs);
            let base = base_exs.clone();
            let uw = ui_weak_exs.clone();
            let ext_up = e.to_uppercase();
            let sel_path = p.clone();
            rt_h_exs.spawn(async move {
                let decoded: Option<(u32, u32, Vec<u8>)> = async {
                    let resp = client
                        .get(format!("{base}/api/workspace/download"))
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
        } else {
            ui.set_explorer_can_attach(false);
            ui.set_explorer_selected_info(if e.is_empty() {
                "file".into()
            } else {
                format!("{} file", e.to_uppercase()).into()
            });
            let client = Arc::clone(&client_exs);
            let base = base_exs.clone();
            let uw = ui_weak_exs.clone();
            rt_h_exs.spawn(async move {
                let (content, binary) = fetch_explorer_read(&client, &base, &p).await;
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw.upgrade() {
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

    // attach: stage the selected image into the chat composer (reuses the 🖼 flow).
    let ui_weak_exa = ui.as_weak();
    ui.on_explorer_attach(move || {
        if let Some(ui) = ui_weak_exa.upgrade() {
            let path = ui.get_explorer_selected_path().to_string();
            let name = ui.get_explorer_selected_name().to_string();
            if path.is_empty() {
                return;
            }
            ui.set_staged_image_path(path.into());
            ui.set_staged_image_name(name.into());
            ui.set_current_view(0); // focus mode → chat (desktop shows the chip in-place)
            notify(ToastKind::Success, "Image attached — open Chat and send");
        }
    });

    let rt_h_nopen = rt.clone();
    let client_nopen = Arc::clone(&http_client);
    let base_nopen = http_base.clone();
    let ui_weak_nopen = ui.as_weak();
    ui.on_open_note(move |name| {
        let client = Arc::clone(&client_nopen);
        let base = base_nopen.clone();
        let ui_w = ui_weak_nopen.clone();
        let n = name.to_string();
        rt_h_nopen.spawn(async move {
            let content = fetch_note_content(&client, &base, &n).await;
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w.upgrade() {
                    ui.set_notes_current_name(n.into());
                    ui.set_notes_current_text(content.into());
                }
            })
            .ok();
        });
    });

    let rt_h_nsave = rt.clone();
    let client_nsave = Arc::clone(&http_client);
    let base_nsave = http_base.clone();
    ui.on_save_note(move |name, text| {
        let client = Arc::clone(&client_nsave);
        let base = base_nsave.clone();
        let n = name.to_string();
        let content = text.to_string();
        rt_h_nsave.spawn(async move {
            let ok = match client
                .post(format!("{base}/api/notes/write"))
                .json(&serde_json::json!({ "name": n, "content": content }))
                .timeout(std::time::Duration::from_secs(8))
                .send()
                .await
            {
                Ok(r) if r.status().is_success() => r
                    .json::<Value>()
                    .await
                    .ok()
                    .and_then(|v| v["ok"].as_bool())
                    .unwrap_or(true),
                _ => false,
            };
            if ok {
                notify(ToastKind::Success, "Note saved");
                // Refresh the list so the size label reflects the save.
                let items = fetch_notes(&client, &base).await;
                slint::invoke_from_event_loop(move || replace_notes_files(items)).ok();
            } else {
                notify(ToastKind::Error, "Failed to save note");
            }
        });
    });

    let rt_h_ncreate = rt.clone();
    let client_ncreate = Arc::clone(&http_client);
    let base_ncreate = http_base.clone();
    let ui_weak_ncreate = ui.as_weak();
    ui.on_create_note(move |name| {
        let client = Arc::clone(&client_ncreate);
        let base = base_ncreate.clone();
        let ui_w = ui_weak_ncreate.clone();
        let n = name.to_string();
        rt_h_ncreate.spawn(async move {
            // Create an empty note, then open it (server returns the sanitized name).
            let created = client
                .post(format!("{base}/api/notes/write"))
                .json(&serde_json::json!({ "name": n, "content": "" }))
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
                    .and_then(|v| v["name"].as_str().map(|s| s.to_string())),
                None => None,
            };
            match saved_name {
                Some(sn) => {
                    let items = fetch_notes(&client, &base).await;
                    slint::invoke_from_event_loop(move || {
                        replace_notes_files(items);
                        if let Some(ui) = ui_w.upgrade() {
                            ui.set_notes_current_name(sn.into());
                            ui.set_notes_current_text("".into());
                        }
                    })
                    .ok();
                }
                None => notify(ToastKind::Error, "Failed to create note"),
            }
        });
    });

    // ── Sketchpad callbacks ─────────────────────────────────────────────────────
    // Drawing is pure Slint-thread state; only "send" touches the network.
}
