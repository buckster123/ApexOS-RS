//! Terminal (`⌨`, `U5`, `UB-13`) — Full embedded pure-Rust VT100 / ANSI cell-grid
//! `/terminal-ws` PTY client with `TIOCSWINSZ` resize, raw `FocusScope` keystrokes,
//! alternate screen buffer (`htop`, `hadron top`), and clean window-close teardown.

use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::*;

pub(crate) enum TermCmd {
    Bytes(Vec<u8>),
    Resize(usize, usize),
    Shutdown,
}

static TERM_ABORT: OnceLock<Mutex<Option<tokio::task::AbortHandle>>> = OnceLock::new();

fn term_abort_slot() -> &'static Mutex<Option<tokio::task::AbortHandle>> {
    TERM_ABORT.get_or_init(|| Mutex::new(None))
}

thread_local! {
    pub(crate) static TERM_TX: UiCell<Option<mpsc::UnboundedSender<TermCmd>>> =
        const { UiCell::new(None) };
    pub(crate) static TERM_GRID: UiCell<VtGrid> = UiCell::new(VtGrid::new(24, 80));
    pub(crate) static TERM_URL: UiCell<String> = const { UiCell::new(String::new()) };
    pub(crate) static TERM_STARTED: UiScalar<bool> = const { UiScalar::new(false) };
}

fn project_vt_grid(ui: &AppWindow) {
    let ut = UiThread::current();
    let (span_rows, alt, (rows, cols), title) = TERM_GRID.with(|g| {
        let grid = g.borrow(ut);
        let rendered = grid.render_rows((226, 232, 240), (9, 11, 16), (245, 158, 11), 240);
        let title = if grid.title.is_empty() {
            "bash".to_string()
        } else {
            grid.title.clone()
        };
        (rendered, grid.is_alt_screen(), grid.dims(), title)
    });

    let slint_rows: Vec<VtRowItem> = span_rows
        .into_iter()
        .map(|spans| {
            let s_items: Vec<VtSpanItem> = spans
                .into_iter()
                .map(|sp| VtSpanItem {
                    text: sp.text.into(),
                    fg: slint::Color::from_rgb_u8(sp.fg.0, sp.fg.1, sp.fg.2),
                    bg: slint::Color::from_rgb_u8(sp.bg.0, sp.bg.1, sp.bg.2),
                    has_bg: sp.has_bg,
                    bold: sp.bold,
                })
                .collect();
            VtRowItem {
                spans: slint::ModelRc::from(Rc::new(slint::VecModel::from(s_items))),
            }
        })
        .collect();

    let tb = ui.global::<TerminalBridge>();
    tb.set_rows(slint::ModelRc::from(Rc::new(slint::VecModel::from(
        slint_rows,
    ))));
    tb.set_alt_screen(alt);
    tb.set_grid_rows(rows as i32);
    tb.set_cols(cols as i32);
    tb.set_title(title.into());
    ui.set_terminal_scroll_tick(ui.get_terminal_scroll_tick().wrapping_add(1));
}

pub(crate) async fn run_terminal_ws(
    url: String,
    ui_weak: slint::Weak<AppWindow>,
    mut rx: mpsc::UnboundedReceiver<TermCmd>,
    initial_dims: (usize, usize),
) {
    let mut backoff_secs: u64 = 2;
    let mut cur_dims = initial_dims;

    loop {
        eprintln!("[ui-slint] terminal connecting to {}", redact_ws_url(&url));
        let (ws, _) = match connect_async(&url).await {
            Ok(pair) => pair,
            Err(e) => {
                eprintln!("[ui-slint] terminal WS connect failed: {e}");
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        ui.global::<TerminalBridge>().set_connected(false);
                    }
                })
                .ok();
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_secs(backoff_secs)) => {}
                    cmd = rx.recv() => {
                        if matches!(cmd, None | Some(TermCmd::Shutdown)) {
                            return;
                        }
                    }
                }
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }
        };
        backoff_secs = 2;
        let (mut write, mut read) = ws.split();

        // Sync initial `TIOCSWINSZ` geometry immediately on connect.
        let resize_msg = serde_json::json!({
            "type": "resize",
            "cols": cur_dims.1,
            "rows": cur_dims.0,
        })
        .to_string();
        let _ = write.send(Message::Text(resize_msg)).await;

        {
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.global::<TerminalBridge>().set_connected(true);
                    project_vt_grid(&ui);
                }
            })
            .ok();
        }

        loop {
            tokio::select! {
                msg = read.next() => match msg {
                    Some(Ok(Message::Binary(data))) => {
                        let w = ui_weak.clone();
                        on_ui_thread(move |ut| {
                            TERM_GRID.with(|g| g.borrow_mut(ut).feed(&data));
                            if let Some(ui) = w.upgrade() {
                                project_vt_grid(&ui);
                            }
                        });
                    }
                    Some(Ok(Message::Text(t))) => {
                        let bytes = t.into_bytes();
                        let w = ui_weak.clone();
                        on_ui_thread(move |ut| {
                            TERM_GRID.with(|g| g.borrow_mut(ut).feed(&bytes));
                            if let Some(ui) = w.upgrade() {
                                project_vt_grid(&ui);
                            }
                        });
                    }
                    _ => {
                        let w = ui_weak.clone();
                        slint::invoke_from_event_loop(move || {
                            if let Some(ui) = w.upgrade() {
                                ui.global::<TerminalBridge>().set_connected(false);
                            }
                        })
                        .ok();
                        tokio::select! {
                            _ = tokio::time::sleep(std::time::Duration::from_secs(backoff_secs)) => {}
                            cmd = rx.recv() => {
                                if matches!(cmd, None | Some(TermCmd::Shutdown)) {
                                    return;
                                }
                            }
                        }
                        backoff_secs = (backoff_secs * 2).min(30);
                        break;
                    }
                },
                cmd = rx.recv() => match cmd {
                    Some(TermCmd::Bytes(bytes)) => {
                        if !bytes.is_empty() {
                            let _ = write.send(Message::Binary(bytes)).await;
                        }
                    }
                    Some(TermCmd::Resize(rows, cols)) => {
                        cur_dims = (rows, cols);
                        let msg = serde_json::json!({
                            "type": "resize",
                            "cols": cols,
                            "rows": rows,
                        })
                        .to_string();
                        let _ = write.send(Message::Text(msg)).await;
                    }
                    Some(TermCmd::Shutdown) | None => {
                        let _ = write.send(Message::Close(None)).await;
                        return;
                    }
                }
            }
        }
    }
}

/// Spawn `/terminal-ws` when the Terminal window opens (`UB-13`).
pub(crate) fn start_terminal(
    rt: &tokio::runtime::Handle,
    url: &str,
    ui_weak: slint::Weak<AppWindow>,
) {
    let ut = UiThread::current();
    if TERM_STARTED.with(|c| c.get(ut)) {
        return;
    }
    let dims = TERM_GRID.with(|g| g.borrow(ut).dims());
    let (tx, rx) = mpsc::unbounded_channel::<TermCmd>();
    TERM_TX.with(|t| *t.borrow_mut(ut) = Some(tx));
    TERM_STARTED.with(|c| c.set(ut, true));
    let join = rt.spawn(run_terminal_ws(url.to_string(), ui_weak, rx, dims));
    if let Ok(mut slot) = term_abort_slot().lock() {
        if let Some(prev) = slot.replace(join.abort_handle()) {
            prev.abort();
        }
    }
}

/// Close `/terminal-ws` and reap the remote PTY when the Terminal window closes (`UB-13`).
pub(crate) fn stop_terminal(ui: &AppWindow) {
    let ut = UiThread::current();
    if let Some(tx) = TERM_TX.with(|t| t.borrow_mut(ut).take()) {
        let _ = tx.send(TermCmd::Shutdown);
    }
    TERM_STARTED.with(|c| c.set(ut, false));
    if let Ok(mut slot) = term_abort_slot().lock() {
        if let Some(h) = slot.take() {
            // Give `Message::Close` a brief beat or abort on teardown
            let _ = h;
        }
    }
    ui.global::<TerminalBridge>().set_connected(false);
}

/// Hard-abort any live terminal WS task on process exit (`UB-13`).
pub(crate) fn kill_terminal_ws() {
    if let Ok(mut slot) = term_abort_slot().lock() {
        if let Some(h) = slot.take() {
            h.abort();
        }
    }
}

fn send_term_bytes(bytes: Vec<u8>) {
    if bytes.is_empty() {
        return;
    }
    TERM_TX.with(|t| {
        if let Some(tx) = t.borrow(UiThread::current()).as_ref() {
            let _ = tx.send(TermCmd::Bytes(bytes));
        }
    });
}

pub(crate) fn wire_terminal(ui: &AppWindow, rt: &tokio::runtime::Handle) -> String {
    let term_url = {
        let raw =
            std::env::var("AGENTD_WS").unwrap_or_else(|_| "ws://localhost:8787/ws".to_string());
        let (path_part, query_part) = match raw.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (raw.as_str(), None),
        };
        let term_path = path_part
            .strip_suffix("/ws")
            .map(|b| format!("{b}/terminal-ws"))
            .unwrap_or_else(|| path_part.to_string());
        match (query_part, std::env::var("AGENTD_TOKEN")) {
            (Some(q), Ok(t)) if !t.is_empty() && !q.contains("token=") => {
                format!("{term_path}?{q}&token={}", percent_encode_component(&t))
            }
            (Some(q), _) => format!("{term_path}?{q}"),
            (None, Ok(t)) if !t.is_empty() => {
                format!("{term_path}?token={}", percent_encode_component(&t))
            }
            (None, _) => term_path,
        }
    };
    TERM_URL.with(|u| *u.borrow_mut(UiThread::current()) = term_url.clone());

    ui.on_terminal_send(move |line| {
        let mut bytes = line.as_str().as_bytes().to_vec();
        bytes.push(b'\r');
        send_term_bytes(bytes);
    });

    ui.global::<TerminalBridge>()
        .on_key_input(move |text, ctrl, alt| {
            let app_cursor = TERM_GRID.with(|g| g.borrow(UiThread::current()).app_cursor);
            let bytes = encode_slint_key(text.as_str(), ctrl, alt, app_cursor);
            send_term_bytes(bytes);
        });

    {
        let uw = ui.as_weak();
        ui.global::<TerminalBridge>()
            .on_resize_grid(move |cols, rows| {
                let c = (cols.max(20)) as usize;
                let r = (rows.max(4)) as usize;
                let ut = UiThread::current();
                TERM_GRID.with(|g| g.borrow_mut(ut).resize(r, c));
                TERM_TX.with(|t| {
                    if let Some(tx) = t.borrow(ut).as_ref() {
                        let _ = tx.send(TermCmd::Resize(r, c));
                    }
                });
                if let Some(ui) = uw.upgrade() {
                    project_vt_grid(&ui);
                }
            });
    }

    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        let url_reconnect = term_url.clone();
        ui.global::<TerminalBridge>().on_quick_action(move |act| {
            let ut = UiThread::current();
            let app_cursor = TERM_GRID.with(|g| g.borrow(ut).app_cursor);
            match act.as_str() {
                "esc" => send_term_bytes(vec![0x1b]),
                "tab" => send_term_bytes(vec![b'\t']),
                "up" => send_term_bytes(if app_cursor {
                    b"\x1bOA".to_vec()
                } else {
                    b"\x1b[A".to_vec()
                }),
                "down" => send_term_bytes(if app_cursor {
                    b"\x1bOB".to_vec()
                } else {
                    b"\x1b[B".to_vec()
                }),
                "ctrl-c" => send_term_bytes(vec![0x03]),
                "ctrl-d" => send_term_bytes(vec![0x04]),
                "clear" => {
                    TERM_GRID.with(|g| g.borrow_mut(ut).clear_all());
                    send_term_bytes(vec![0x0c]);
                    if let Some(ui) = uw.upgrade() {
                        project_vt_grid(&ui);
                    }
                }
                "copy" => {
                    let dump = TERM_GRID.with(|g| g.borrow(ut).plain_text());
                    if dump.is_empty() {
                        return;
                    }
                    rt_h.spawn_blocking(move || {
                        if copy_to_system_clipboard(dump) {
                            notify(ToastKind::Success, "Copied terminal buffer to clipboard");
                        } else {
                            notify(
                                ToastKind::Warn,
                                "No clipboard helper (wl-copy / xclip) installed",
                            );
                        }
                    });
                }
                "reconnect" => {
                    if let Some(ui) = uw.upgrade() {
                        stop_terminal(&ui);
                        TERM_GRID.with(|g| g.borrow_mut(ut).clear_all());
                        start_terminal(&rt_h, &url_reconnect, ui.as_weak());
                    }
                }
                _ => {}
            }
        });
    }

    term_url
}
