//! Compile-time `CHARTER.md` `D9` UI-thread capability token (`UiThread`) and
//! pure cross-module string/URL utilities (`U0`, `C-15`, `C-16`).
//!
//! Why `UiThread` exists:
//! Raw `std::thread::LocalKey::with` compiles inside `tokio::spawn`, silently
//! reading a fresh default value on a background worker thread instead of the
//! Slint main-thread state (`C-16`). `UiThread` is `!Send + !Sync` and can only
//! be minted on the main thread (`init_main_thread`) or inside
//! `on_ui_thread` (`slint::invoke_from_event_loop`). Wrapping UI `thread_local!`
//! state in `UiCell<T>` makes off-thread access a **compile-time error** with
//! zero mutex overhead on the 60 fps render loop.

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::sync::OnceLock;
use std::thread::ThreadId;

use serde_json::Value;

static MAIN_THREAD_ID: OnceLock<ThreadId> = OnceLock::new();

/// Zero-sized `!Send + !Sync` proof that execution is currently on the Slint UI thread (`D9`).
#[derive(Clone, Copy)]
pub(crate) struct UiThread(PhantomData<*const ()>);

impl UiThread {
    /// Register the calling thread as the Slint main thread and mint the root token.
    pub(crate) fn init_main_thread() -> Self {
        let current = std::thread::current().id();
        let recorded = *MAIN_THREAD_ID.get_or_init(|| current);
        debug_assert_eq!(
            current, recorded,
            "UiThread::init_main_thread called from a non-main thread"
        );
        Self(PhantomData)
    }

    /// Obtain a `UiThread` inside a Slint callback or event-loop closure that is
    /// guaranteed by Slint to execute on the UI thread.
    ///
    /// Panics in debug builds if `init_main_thread()` was called and the current
    /// thread does not match `MAIN_THREAD_ID`.
    #[inline]
    pub(crate) fn current() -> Self {
        if let Some(&recorded) = MAIN_THREAD_ID.get() {
            debug_assert_eq!(
                std::thread::current().id(),
                recorded,
                "UiThread::current() called off the Slint main thread (D9 violation!)"
            );
        }
        Self(PhantomData)
    }
}

/// Thread-local mutable slot gated behind a `UiThread` token (`D9`).
pub(crate) struct UiCell<T>(RefCell<T>);

impl<T> UiCell<T> {
    pub(crate) const fn new(val: T) -> Self {
        Self(RefCell::new(val))
    }

    #[inline]
    pub(crate) fn borrow(&self, _ui: UiThread) -> std::cell::Ref<'_, T> {
        self.0.borrow()
    }

    #[inline]
    pub(crate) fn borrow_mut(&self, _ui: UiThread) -> std::cell::RefMut<'_, T> {
        self.0.borrow_mut()
    }
}

/// Copy-type thread-local slot gated behind a `UiThread` token (`D9`).
pub(crate) struct UiScalar<T: Copy>(Cell<T>);

impl<T: Copy> UiScalar<T> {
    pub(crate) const fn new(val: T) -> Self {
        Self(Cell::new(val))
    }

    #[inline]
    pub(crate) fn get(&self, _ui: UiThread) -> T {
        self.0.get()
    }

    #[inline]
    pub(crate) fn set(&self, _ui: UiThread, val: T) {
        self.0.set(val);
    }

    #[inline]
    pub(crate) fn replace(&self, _ui: UiThread, val: T) -> T {
        self.0.replace(val)
    }
}

/// Schedule `f` onto the Slint main event loop with a valid `UiThread` token.
#[inline]
pub(crate) fn on_ui_thread(f: impl FnOnce(UiThread) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || {
        f(UiThread::current());
    });
}

// ── Shared pure string, size, time & URL helpers ─────────────────────────────

/// Truncate `s` to at most `max_chars` Unicode scalar values, appending `'…'`
/// when truncated. Never slices mid-codepoint (`C-15`).
pub(crate) fn trunc_chars(s: &str, max_chars: usize) -> String {
    let mut it = s.chars();
    let head: String = it.by_ref().take(max_chars).collect();
    if it.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

/// Extract the host portion of an `http(s)://host[:port]...` base URL (IPv6-aware).
pub(crate) fn web_host(base: &str) -> String {
    let after = base.split_once("://").map(|(_, rest)| rest).unwrap_or(base);
    let authority = after.split('/').next().unwrap_or(after);
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, hp)| hp)
        .unwrap_or(authority);
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some((ipv6, _)) = rest.split_once(']') {
            return format!("[{ipv6}]");
        }
    }
    let host = host_port.split(':').next().unwrap_or("");
    if host.is_empty() {
        "localhost".into()
    } else {
        host.to_string()
    }
}

/// RFC 3986 unreserved percent-encoder for query parameter values (`?token=…`).
pub(crate) fn percent_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Derive the HTTP REST base URL from `AGENTD_WS` (`ws://host:8787/ws?token=…` → `http://host:8787`).
pub(crate) fn ws_to_http(ws_url: &str) -> String {
    let no_query = ws_url.split('?').next().unwrap_or(ws_url);
    let http = if let Some(rest) = no_query.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = no_query.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        no_query.to_string()
    };
    http.trim_end_matches("/ws")
        .trim_end_matches('/')
        .to_string()
}

/// Redact `?token=…` / `&token=…` in logged or displayed URLs (`D6` / Secrets Hygiene).
pub(crate) fn redact_ws_url(url: &str) -> String {
    let Some((base, query)) = url.split_once('?') else {
        return url.to_string();
    };
    let parts: Vec<String> = query
        .split('&')
        .map(|kv| {
            if kv.starts_with("token=") {
                "token=<redacted>".to_string()
            } else {
                kv.to_string()
            }
        })
        .collect();
    format!("{base}?{}", parts.join("&"))
}

pub(crate) fn format_time_ago(unix_secs: u64) -> String {
    if unix_secs == 0 {
        return String::new();
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let diff = now.saturating_sub(unix_secs);
    if diff < 60 {
        "just now".into()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    }
}

pub(crate) fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub(crate) async fn json_get(client: &reqwest::Client, url: String) -> Value {
    match client
        .get(url)
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or(Value::Null),
        _ => Value::Null,
    }
}
