//! Loopback `127.0.0.1:8789` (`D17`) `/snapshot` + `/state` UI mirror server.

use std::sync::Arc;

use slint::Model;

use crate::*;
// ── Screen mirror (#36): serve a PNG of APEX's own screen ────────────────────
// APEX's `screenshot_mirror` tool GETs http://127.0.0.1:8789/snapshot (`D17` / `H-21`,
// avoiding Callosum on :8788). Loopback-only + strict method/path/Host guard.

pub(crate) fn snapshot_addr() -> String {
    std::env::var("APEXOS_UI_SNAPSHOT_ADDR")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "127.0.0.1:8789".to_string())
}

pub(crate) async fn run_snapshot_server(addr: String, ui_weak: slint::Weak<AppWindow>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = match tokio::net::TcpListener::bind(&addr).await {
        Ok(l) => l,
        Err(e) => {
            eprintln!("[mirror] snapshot server bind {addr} failed: {e}");
            return;
        }
    };
    eprintln!("[mirror] screen-snapshot server on http://{addr}/snapshot (+ /state)");
    let sem = Arc::new(tokio::sync::Semaphore::new(2));
    loop {
        let (mut stream, peer) = match listener.accept().await {
            Ok(p) => p,
            Err(_) => continue,
        };
        if !peer.ip().is_loopback() {
            continue;
        }
        let Ok(permit) = Arc::clone(&sem).try_acquire_owned() else {
            continue;
        };
        let uw = ui_weak.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let mut scratch = [0u8; 1024];
            let n =
                tokio::time::timeout(std::time::Duration::from_secs(2), stream.read(&mut scratch))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(0);
            let head_str = std::str::from_utf8(&scratch[..n]).unwrap_or("");
            let mut lines = head_str.lines();
            let req_line = lines.next().unwrap_or("");
            let mut parts = req_line.split_whitespace();
            let method = parts.next().unwrap_or("");
            let target = parts.next().unwrap_or("");
            // Reject DNS-rebinding cross-host browser requests (`H-21`).
            let host_ok = lines
                .find_map(|l| {
                    let (k, v) = l.split_once(':')?;
                    k.trim().eq_ignore_ascii_case("host").then_some(v.trim())
                })
                .is_none_or(|h| {
                    let host = h.split(':').next().unwrap_or(h);
                    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
                });
            let (status, ctype, body) = if method != "GET" || !host_ok {
                ("403 Forbidden", "text/plain", b"forbidden".to_vec())
            } else if target == "/state" || target.starts_with("/state?") {
                match capture_state(uw).await {
                    Ok(json) => ("200 OK", "application/json", json.into_bytes()),
                    Err(e) => ("500 Internal Server Error", "text/plain", e.into_bytes()),
                }
            } else if target == "/snapshot" || target.starts_with("/snapshot?") {
                match capture_png(uw).await {
                    Ok(png) => ("200 OK", "image/png", png),
                    Err(e) => ("500 Internal Server Error", "text/plain", e.into_bytes()),
                }
            } else {
                ("404 Not Found", "text/plain", b"not found".to_vec())
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\n\
                 Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&body).await;
            let _ = stream.shutdown().await;
        });
    }
}

/// The shell's structure as JSON — the adaptive-UI eyes (`ui_query`, Loop 6).
/// Built on the Slint thread (window model + latch masks are thread-local),
/// handed back over a oneshot like `capture_png`. Deliberately structural, not
/// geometric: window rects stay the WM's business (topology, never geometry).
pub(crate) async fn capture_state(ui_weak: slint::Weak<AppWindow>) -> Result<String, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || {
        let res = match ui_weak.upgrade() {
            Some(ui) => Ok(shell_state_json(&ui).to_string()),
            None => Err("UI window gone".to_string()),
        };
        let _ = tx.send(res);
    })
    .map_err(|e| format!("event loop: {e}"))?;
    rx.await.map_err(|_| "state capture canceled".to_string())?
}

/// Assemble the /state payload. Slint thread only.
pub(crate) fn shell_state_json(ui: &AppWindow) -> serde_json::Value {
    let focused_id = ui.get_focused_id();
    let mode = match ui.get_shell_mode() {
        ShellMode::Focus => "focus",
        _ => "desktop",
    };
    let windows: Vec<serde_json::Value> = WINDOWS.with(|w| {
        w.borrow(UiThread::current())
            .as_ref()
            .map(|m| {
                (0..m.row_count())
                    .filter_map(|i| m.row_data(i))
                    .map(|d| {
                        serde_json::json!({
                            "app": kind_slug(d.kind),
                            "title": d.title.as_str(),
                            "minimized": d.minimized,
                            "maximized": d.maximized,
                            "focused": d.id == focused_id,
                        })
                    })
                    .collect()
            })
            .unwrap_or_default()
    });
    let mask_slugs = |mask: u32| -> Vec<&'static str> {
        APP_TABLE
            .iter()
            .enumerate()
            .filter(|(i, _)| mask & (1u32 << i) != 0)
            .map(|(_, (_, s))| *s)
            .collect::<Vec<_>>()
    };
    let latched = UI_LATCHED.with(|m| mask_slugs(m.get(UiThread::current())));
    let agent_opened = AGENT_OPENED.with(|m| mask_slugs(m.get(UiThread::current())));
    serde_json::json!({
        "shell_mode": mode,
        "persona": current_persona_slug(),
        "windows": windows,
        "agent_opened": agent_opened,
        "latched": latched,
        // A3 rate rail: mutations applied this turn vs the cap — visible so
        // the agent can SEE it throttled instead of wondering why a verb
        // didn't land.
        "turn_mutations": UI_TURN_MUTATIONS.with(|m| m.get(UiThread::current())),
        "mutation_cap": UI_TURN_MUTATION_CAP,
        // Phase C: the installed reflex table + per-rule fire ledger — the
        // agent sees what's installed and what's actually earning its fires.
        "reflexes": REFLEXES.with(|r| {
            r.borrow(UiThread::current())
                .iter()
                .map(|x| serde_json::json!({
                    "on": x.on, "do": x.action, "app": x.app, "fires": x.fires,
                }))
                .collect::<Vec<_>>()
        }),
        "apps": APP_TABLE.iter().map(|(_, s)| *s).collect::<Vec<_>>(),
    })
}

/// Snapshot the live window on the Slint thread, then PNG-encode off-thread.
pub(crate) async fn capture_png(ui_weak: slint::Weak<AppWindow>) -> Result<Vec<u8>, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    slint::invoke_from_event_loop(move || {
        let res = match ui_weak.upgrade() {
            Some(ui) => ui
                .window()
                .take_snapshot()
                .map_err(|e| format!("take_snapshot: {e}")),
            None => Err("UI window gone".to_string()),
        };
        let _ = tx.send(res);
    })
    .map_err(|e| format!("event loop: {e}"))?;
    let buf = rx.await.map_err(|_| "snapshot canceled".to_string())??;
    // SharedPixelBuffer<Rgba8Pixel> → PNG, off the Slint thread.
    let (w, h) = (buf.width(), buf.height());
    let img = image::RgbaImage::from_raw(w, h, buf.as_bytes().to_vec())
        .ok_or_else(|| "pixel buffer size mismatch".to_string())?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| format!("png encode: {e}"))?;
    Ok(out.into_inner())
}
