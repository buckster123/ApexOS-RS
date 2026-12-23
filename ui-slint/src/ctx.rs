//! Shared thread-safe runtime handles (`SharedCtx`, `DispatchCtx`, `AppState`)
//! and global approval/WS registries (`U0`).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, OnceLock};
use tokio::sync::mpsc;

/// Approval nonces keyed by stringified `ActionId`. The server mints 53-bit
/// CSPRNG nonces on `ApprovalPending`; a `user_approval` without the matching
/// nonce is ignored (`D1`).
pub(crate) fn approval_nonces() -> &'static Mutex<HashMap<String, u64>> {
    static MAP: OnceLock<Mutex<HashMap<String, u64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Global outbound WS sender so `apply_persona` (on the Slint thread) can emit
/// live `set_persona` frames (`G5` tier-2).
pub(crate) static WS_TX: OnceLock<mpsc::UnboundedSender<String>> = OnceLock::new();

#[derive(Default)]
pub(crate) struct AppState {
    pub(crate) session_id: Option<u64>,
    pub(crate) subagents: HashSet<u64>,
}

#[derive(Clone)]
pub(crate) struct DispatchCtx {
    pub(crate) rt_handle: tokio::runtime::Handle,
    pub(crate) http_client: Arc<reqwest::Client>,
    pub(crate) http_base: String,
    pub(crate) tts_enabled: Arc<AtomicBool>,
}

/// Bundle of `Clone + Send` handles passed to each `wire_*` registrar in `main()`.
#[derive(Clone)]
pub(crate) struct SharedCtx {
    pub(crate) rt: tokio::runtime::Handle,
    pub(crate) http: Arc<reqwest::Client>,
    pub(crate) http_base: String,
    pub(crate) ws_tx: mpsc::UnboundedSender<String>,
    pub(crate) tts_enabled: Arc<AtomicBool>,
    pub(crate) state: Arc<Mutex<AppState>>,
}
