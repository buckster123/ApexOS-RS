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

/// Active workspace agent scope (`UB-16`, `U3`): follows `session_init.agent_id`
/// unless pinned via `ExplorerBridge.select_workspace_agent`, stamping `x-apex-agent`
/// across Explorer, Notes, Sketchpad, Audio Editor, and workspace image pickers.
static WORKSPACE_AGENT: OnceLock<Mutex<(String, bool)>> = OnceLock::new();

fn workspace_agent_cell() -> &'static Mutex<(String, bool)> {
    WORKSPACE_AGENT.get_or_init(|| Mutex::new(("APEX".to_string(), false)))
}

pub(crate) fn active_workspace_agent() -> String {
    workspace_agent_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .0
        .clone()
}

/// Update the active workspace agent from `session_init` unless manually pinned in Explorer.
pub(crate) fn sync_session_workspace_agent(agent_id: &str) -> String {
    let clean = agent_id.trim();
    let mut guard = workspace_agent_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if !clean.is_empty() && !guard.1 {
        guard.0 = clean.to_string();
    }
    guard.0.clone()
}

/// Explicitly select a workspace agent scope from `ExplorerView` (`"APEX"` unpins to session/root).
pub(crate) fn select_workspace_agent_override(agent_id: &str) -> String {
    let clean = agent_id.trim();
    let mut guard = workspace_agent_cell()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if clean.is_empty() {
        guard.1 = false;
    } else {
        guard.0 = clean.to_string();
        guard.1 = !clean.eq_ignore_ascii_case("APEX");
    }
    guard.0.clone()
}

/// Attach `x-apex-agent` header to a workspace/notes/audio/sketch `RequestBuilder` (`UB-16`).
pub(crate) fn with_ws_agent(req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
    let ag = active_workspace_agent();
    if ag.is_empty() {
        req
    } else {
        req.header("x-apex-agent", ag)
    }
}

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
