//! Terminal (`>_`) `/terminal-ws` PTY client and ANSI stripper.

use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::*;

thread_local! {
    pub(crate) static TERM_TX: UiCell<Option<mpsc::UnboundedSender<String>>> =
        const { UiCell::new(None) };
    pub(crate) static TERM_RX: UiCell<Option<mpsc::UnboundedReceiver<String>>> =
        const { UiCell::new(None) };
    pub(crate) static TERM_STARTED: UiScalar<bool> = const { UiScalar::new(false) };
}
pub(crate) fn strip_ansi(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut col = 0usize; // current column, for tab expansion (8-wide stops)
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                // CSI: consume params/intermediates until a final byte @–~
                Some('[') => {
                    while let Some(&n) = chars.peek() {
                        chars.next();
                        if ('@'..='~').contains(&n) {
                            break;
                        }
                    }
                }
                // OSC: consume until BEL or ST (ESC \)
                Some(']') => {
                    while let Some(&n) = chars.peek() {
                        chars.next();
                        if n == '\u{07}' {
                            break;
                        }
                        if n == '\u{1b}' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                // Charset designation (ESC( / ESC) ) — drop the one trailing byte.
                Some('(') | Some(')') => {
                    chars.next();
                }
                // Any other single-char escape: the following char is already consumed.
                _ => {}
            },
            '\r' | '\u{07}' => {} // carriage return / bell — meaningless without a grid
            '\n' => {
                out.push('\n');
                col = 0;
            }
            '\t' => {
                // expand to the next 8-col tab stop (raw \t renders as a box)
                let spaces = 8 - (col % 8);
                for _ in 0..spaces {
                    out.push(' ');
                }
                col += spaces;
            }
            c if (c as u32) < 0x20 => {} // other C0 control chars
            c => {
                out.push(c);
                col += 1;
            }
        }
    }
    out
}

/// The /terminal-ws PTY task: streams binary PTY output into `terminal-text`
/// (ANSI stripped, ring-buffered) and writes stdin lines from `rx`. Reconnects
/// with backoff; a fresh bash is spawned on each (re)connect.
pub(crate) async fn run_terminal_ws(
    url: String,
    ui_weak: slint::Weak<AppWindow>,
    mut rx: mpsc::UnboundedReceiver<String>,
) {
    const CAP: usize = TERM_BUF_CAP; // keep the last ~60 KB of scrollback
    let mut buf = String::new();
    let mut backoff_secs: u64 = 2;

    loop {
        eprintln!("[ui-slint] terminal connecting to {}", redact_ws_url(&url));
        let (ws, _) = match connect_async(&url).await {
            Ok(pair) => pair,
            Err(e) => {
                eprintln!("[ui-slint] terminal WS connect failed: {e}");
                tokio::time::sleep(std::time::Duration::from_secs(backoff_secs)).await;
                backoff_secs = (backoff_secs * 2).min(30);
                continue;
            }
        };
        backoff_secs = 2;
        let (mut write, mut read) = ws.split();

        loop {
            tokio::select! {
                msg = read.next() => match msg {
                    Some(Ok(Message::Binary(data))) => {
                        buf.push_str(&strip_ansi(&String::from_utf8_lossy(&data)));
                        if buf.len() > CAP {
                            let mut start = buf.len() - CAP / 2;
                            while !buf.is_char_boundary(start) { start += 1; }
                            buf.drain(..start);
                        }
                        let snap = buf.clone();
                        let w = ui_weak.clone();
                        slint::invoke_from_event_loop(move || {
                            if let Some(ui) = w.upgrade() {
                                ui.set_terminal_text(snap.into());
                                let t = ui.get_terminal_scroll_tick();
                                ui.set_terminal_scroll_tick(t.wrapping_add(1));
                            }
                        }).ok();
                    }
                    Some(Ok(Message::Text(t))) => {
                        buf.push_str(&strip_ansi(&t));
                    }
                    _ => {
                        eprintln!("[ui-slint] terminal WS disconnected — reconnecting in {backoff_secs}s");
                        tokio::time::sleep(std::time::Duration::from_secs(backoff_secs)).await;
                        backoff_secs = (backoff_secs * 2).min(30);
                        break;
                    }
                },
                line = rx.recv() => {
                    if let Some(l) = line {
                        write.send(Message::Binary(l.into_bytes())).await.ok();
                    }
                }
            }
        }
    }
}

/// Spawn the terminal WS task on first Terminal-window launch (once).
pub(crate) fn start_terminal(
    rt: &tokio::runtime::Handle,
    url: &str,
    ui_weak: slint::Weak<AppWindow>,
) {
    if TERM_STARTED.with(|c| c.get(UiThread::current())) {
        return;
    }
    // Latch STARTED only once we actually hold the receiver and spawn the task.
    // Setting it before this guard bricked the terminal: if TERM_RX was ever None
    // (already taken / not yet seeded) STARTED stayed true with no task and no retry.
    if let Some(rx) = TERM_RX.with(|r| r.borrow_mut(UiThread::current()).take()) {
        TERM_STARTED.with(|c| c.set(UiThread::current(), true));
        rt.spawn(run_terminal_ws(url.to_string(), ui_weak, rx));
    }
}

pub(crate) fn wire_terminal(ui: &AppWindow) -> String {
    // ── Terminal (G3d): stdin channel + WS URL (parked until first launch) ────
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
    {
        let (term_tx, term_rx) = mpsc::unbounded_channel::<String>();
        TERM_TX.with(|t| *t.borrow_mut(UiThread::current()) = Some(term_tx));
        TERM_RX.with(|r| *r.borrow_mut(UiThread::current()) = Some(term_rx));
    }
    ui.on_terminal_send(move |line| {
        TERM_TX.with(|t| {
            if let Some(tx) = t.borrow(UiThread::current()).as_ref() {
                let _ = tx.send(format!("{line}\n"));
            }
        });
    });

    term_url
}
