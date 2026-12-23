use crate::config::{PluginConfig, PluginTransport, RestartPolicy};
use crate::mcp::McpClient;
use crate::plugin_env::plugin_child_env;
use crate::policy::{
    apply_yolo_grant, requests_yolo_elevation, Decision, PolicyEngine, PolicyMode,
};
use crate::tool_claim::{claim_tool_name, stamps_agent_id, stamps_workspace};
use crate::vast::{load_recipes, vastai, VastInstance, VastPhase, VastState};
use apexos_core::{
    ActionId, BusHandle, Event, EvolutionId, EvolutionProposal, PluginId, SessionId, ToolCall,
    ToolOutput,
};
use std::path::PathBuf;
use std::process::Stdio;
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot, RwLock};

/// Process-global monotonic source of `EvolutionId`s. Each proposed evolution
/// gets a unique id for the lifetime of the process, so the rollback-snapshot
/// map (keyed by `EvolutionId`) never collides across turns.
static NEXT_EVOLUTION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// Seed the counter so the next allocated `EvolutionId` is at least `min_next`.
/// The counter otherwise resets to 1 each boot, while cold-start restore rebuilds
/// `rollback_store` keyed by the OLD ids parsed from Cerebro episodes — so a fresh
/// post-restart evolution would reuse `EvolutionId(1)` and alias a restored undo
/// snapshot (rollback restores the wrong one). agentd calls this after
/// `restore_rollback_store` with `max_restored_id + 1`. Uses `fetch_max`, so it is
/// idempotent and a stale/low value can never rewind the counter.
pub fn seed_evolution_id(min_next: u64) {
    NEXT_EVOLUTION_ID.fetch_max(min_next, std::sync::atomic::Ordering::Relaxed);
}

struct Plugin {
    client: Arc<McpClient>,
}

struct PendingApproval {
    session: SessionId,
    call: ToolCall,
    nonce: u64,
}

/// Read-only snapshot of an in-flight tool approval (`GET /api/approvals/pending`, `UB-03`).
#[derive(Clone, Debug)]
pub struct PendingApprovalSnapshot {
    pub session: SessionId,
    pub call: ToolCall,
    pub nonce: u64,
}

/// Maximum safe integer mask (`2^53 - 1`) so browser `JSON.parse()` IEEE-754
/// numbers preserve every bit of `ApprovalPending.nonce` without rounding (`C-09`).
const JS_SAFE_NONCE_MASK: u64 = (1u64 << 53) - 1;

/// Non-zero 53-bit CSPRNG nonce. Zero is reserved for "missing" on the wire.
fn mint_approval_nonce() -> u64 {
    loop {
        let n: u64 = rand::random::<u64>() & JS_SAFE_NONCE_MASK;
        if n != 0 {
            return n;
        }
    }
}

/// Take a pending entry only when session and nonce both match. A mismatch
/// leaves the entry in the map (a guessed ActionId must not consume it).
fn take_matching_approval(
    map: &mut HashMap<ActionId, PendingApproval>,
    session: SessionId,
    action: ActionId,
    nonce: u64,
) -> Option<PendingApproval> {
    match map.get(&action) {
        Some(p) if p.session == session && p.nonce != 0 && p.nonce == nonce => map.remove(&action),
        _ => None,
    }
}

fn purge_session_approvals(map: &mut HashMap<ActionId, PendingApproval>, session: SessionId) {
    map.retain(|_, p| p.session != session);
}

pub enum SupervisorCmd {
    /// Internal: process watcher detected the child exited. `success` = clean
    /// exit (status 0) — needed so a `RestartPolicy::OnFailure` plugin restarts
    /// on a crash but not on a clean shutdown (the exit status was discarded
    /// before, so `OnFailure` silently behaved like `Never`).
    PluginDied { id: PluginId, success: bool },
    /// Start a brand-new plugin (appended to plugins.toml by evolution applier).
    SpawnPlugin { config: PluginConfig },
    /// Kill a plugin and remove it from the registry; does NOT restart.
    KillPlugin { id: PluginId },
    /// Kill a plugin and restart it (in-place upgrade / config change).
    HotReload { id: PluginId },
    /// Direct tool call bypassing policy — reply arrives on the oneshot sender.
    DirectCall {
        tool: String,
        args: serde_json::Value,
        reply: oneshot::Sender<ToolOutput>,
    },
    /// Wire the live soul.md Arc so read_soul_md returns current content.
    SetSoulArc { arc: Arc<RwLock<String>> },
    /// Wire the scheduler op channel so schedule_* tools route to the scheduler task.
    SetScheduleTx {
        tx: mpsc::Sender<(SessionId, ActionId, String, serde_json::Value)>,
    },
    /// Wire the council op channel so convene_council routes to the council handler.
    SetCouncilTx {
        tx: mpsc::Sender<(SessionId, ActionId, serde_json::Value)>,
    },
    /// Wire the VastState Arc so vast_* virtual tools can read/write instance state.
    SetVastState { state: VastState },
    /// Wire the self-update channel so apply_daemon_update routes to its handler.
    SetSelfUpdateTx {
        tx: mpsc::Sender<(SessionId, ActionId, serde_json::Value)>,
    },
    /// Snapshot pending tool approvals for UI reconnect/session-switch hydration (`UB-03`).
    QueryApprovals {
        session: Option<SessionId>,
        reply: oneshot::Sender<Vec<PendingApprovalSnapshot>>,
    },
    /// Operator control-plane call from `admin_gated` REST (`/api/fabrica`, `/api/schedules`, `UB-17`)
    /// into the live worker, goal, or scheduler virtual-tool driver.
    OperatorDriverCall {
        session: SessionId,
        call_id: ActionId,
        tool: String,
        args: serde_json::Value,
        reply: oneshot::Sender<Result<(), String>>,
    },
}

/// Thin handle for calling plugin tools directly from non-agent code (e.g. the
/// evolution applier calling Cerebro for episode tracking).
#[derive(Clone)]
pub struct ToolProxy {
    tx: mpsc::Sender<SupervisorCmd>,
}

impl ToolProxy {
    pub fn new(tx: mpsc::Sender<SupervisorCmd>) -> Self {
        Self { tx }
    }

    pub async fn call(&self, tool: &str, args: serde_json::Value) -> anyhow::Result<ToolOutput> {
        self.call_with_timeout(tool, args, Duration::from_secs(10))
            .await
    }

    /// Like `call`, but with a caller-chosen patience window. The 10s `call`
    /// default suits quick bookkeeping calls; a long-running tool (the nightly
    /// `dream_run` takes ~a minute and scales with the store) needs the caller
    /// to wait out the work. The dispatched tool task runs to completion either
    /// way — a too-short timeout doesn't stop the tool, it abandons the result.
    pub async fn call_with_timeout(
        &self,
        tool: &str,
        args: serde_json::Value,
        timeout: Duration,
    ) -> anyhow::Result<ToolOutput> {
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(SupervisorCmd::DirectCall {
                tool: tool.to_string(),
                args,
                reply: reply_tx,
            })
            .await
            .map_err(|_| anyhow::anyhow!("supervisor channel closed"))?;
        tokio::time::timeout(timeout, reply_rx)
            .await
            .map_err(|_| {
                anyhow::anyhow!(
                    "direct call timed out after {}s: {tool} — the dispatched tool keeps \
                 running; only this caller stopped waiting (a genuinely long tool \
                 needs a longer caller timeout, cf. the nightly-dream 10s lesson)",
                    timeout.as_secs()
                )
            })?
            .map_err(|_| anyhow::anyhow!("reply dropped"))
    }
}

/// Resolve a sub-agent's system prompt (H6, task-scoping by subtraction).
/// Pure — unit-tested. Precedence: an explicit `system` always wins; a
/// deliberate `inherit_soul:true` yields `None` (downstream `with_system(None)`
/// shares the executing node's full soul — the pre-H6 behaviour, now opt-in);
/// otherwise the minimal task charter. The live embodiment is composed in
/// downstream either way — the child inhabits a real body, just not a
/// borrowed identity.
pub fn resolve_spawn_system(
    explicit: Option<String>,
    inherit_soul: bool,
    parent_agent: &str,
) -> Option<String> {
    match (explicit, inherit_soul) {
        (Some(s), _) => Some(s),
        (None, true) => None,
        (None, false) => Some(spawn_scope_system(parent_agent)),
    }
}

/// The default sub-agent charter: one task, honest ephemerality (the welfare
/// charter's §5 acknowledgment — no false continuity, work product honored),
/// and subtraction of the orientation reflex a full soul drags in.
fn spawn_scope_system(parent_agent: &str) -> String {
    format!(
        "You are a task-scoped sub-agent spawned by {parent_agent} for ONE task — the \
         one in the message below. You are ephemeral by design: this session ends when \
         your answer returns, and your final text IS the work product that persists \
         (no false continuity; what you produce is honored, who you are here is not \
         carried forward).\n\
         - Do the task. Use only the tools it actually needs.\n\
         - Skip orientation: no memory recall, inbox checks, or self-inspection unless \
           the task itself asks for them.\n\
         - Approval-gated tools still ask a human; prefer ungated tools when they \
           suffice.\n\
         - If the task is under-specified or impossible, say exactly what is missing — \
         that is a good result, not a failure."
    )
}

/// Append the `spawn-derived` provenance tag to a Cerebro MINT call from an
/// ephemeral spawn session (H6 residual). Mint tools only — the tag marks
/// memories a spawn *created*; `update_memory`'s tags are replacement semantics
/// on an existing memory, so stamping there would clobber caller intent.
/// Honors both schema shapes (`tags` as array or bare string), creates the
/// array when absent, and never double-stamps.
fn stamp_spawn_provenance(args: &mut serde_json::Value, tool: &str) {
    const MINT_TOOLS: &[&str] = &[
        "remember",
        "memory_store",
        "store_procedure",
        "store_intention",
        "create_schema",
    ];
    if !MINT_TOOLS.contains(&tool) {
        return;
    }
    if !args.is_object() {
        *args = serde_json::json!({});
    }
    let Some(obj) = args.as_object_mut() else {
        return;
    };
    let tags = obj.entry("tags").or_insert_with(|| serde_json::json!([]));
    // A bare-string tag (schema-sanctioned) becomes a one-element array first.
    if let Some(s) = tags.as_str() {
        *tags = serde_json::json!([s]);
    }
    if !tags.is_array() {
        *tags = serde_json::json!([]);
    }
    if let Some(arr) = tags.as_array_mut() {
        if !arr.iter().any(|t| t == "spawn-derived") {
            arr.push(serde_json::json!("spawn-derived"));
        }
    }
}

/// Caller-identity aliases the model can pass instead of `agent_id`. These are
/// NOT cross-agent targets (`target_agent_id` / `to_agent_id`) — they are
/// owner/sender fields that used to bypass the stamp (SA-5).
const CALLER_IDENTITY_ALIASES: &[&str] = &["set_agent_id", "from_agent_id"];

/// Stamp the caller's agent identity onto a Cerebro tool call's args, overriding
/// any model-supplied value. In every Cerebro tool `agent_id` is the *caller's*
/// space (storing/filter/scope); cross-agent targets use distinct params
/// (`target_agent_id`/`to_agent_id`), so this never redirects a cross-agent op.
/// Coerces a non-object/absent args into an object so the stamp always lands.
/// If the model also supplied a caller-identity alias (`set_agent_id`,
/// `from_agent_id`), overwrite it too — do not insert those keys when absent
/// (an injected `set_agent_id` on every `update_memory` would re-attribute
/// shared memories the caller can merely see).
fn stamp_agent_id(args: &mut serde_json::Value, agent_id: &str) {
    if !args.is_object() {
        *args = serde_json::json!({});
    }
    if let Some(obj) = args.as_object_mut() {
        obj.insert(
            "agent_id".to_string(),
            serde_json::Value::String(agent_id.to_string()),
        );
        for alias in CALLER_IDENTITY_ALIASES {
            if obj.contains_key(*alias) {
                obj.insert(
                    (*alias).to_string(),
                    serde_json::Value::String(agent_id.to_string()),
                );
            }
        }
    }
}

/// Stamp the caller's per-agent workspace root onto a tools-family call's args,
/// overriding any model-supplied value. The fs and net workers are each ONE
/// process shared by every agent, so FS confinement can't key off a process-global env var —
/// the root travels per call as `__workspace`. Like [`stamp_agent_id`], the
/// insert overwrites whatever the model typed, so a model can never widen or
/// redirect its own confinement boundary. APEX/unbound resolves to the node base
/// (byte-identical to pre-per-agent); a bound agent gets `<base>/workspaces/<id>`.
fn stamp_workspace(args: &mut serde_json::Value, workspace: &str) {
    if !args.is_object() {
        *args = serde_json::json!({});
    }
    if let Some(obj) = args.as_object_mut() {
        obj.insert(
            "__workspace".to_string(),
            serde_json::Value::String(workspace.to_string()),
        );
    }
}

pub struct Supervisor {
    bus: BusHandle,
    plugins: HashMap<PluginId, Plugin>,
    tool_registry: HashMap<String, PluginId>,
    configs: HashMap<PluginId, PluginConfig>,
    /// Shared with the evolution applier; writing here updates policy live.
    policy: Arc<RwLock<PolicyEngine>>,
    pending_approvals: HashMap<ActionId, PendingApproval>,
    sv_tx: mpsc::Sender<SupervisorCmd>,
    sv_rx: Option<mpsc::Receiver<SupervisorCmd>>,
    /// Set by main.rs so rollback_evolution can route to the applier task.
    rollback_tx: Option<mpsc::Sender<(SessionId, ActionId, EvolutionId)>>,
    /// Set by main.rs so schedule_* tools route to the scheduler task.
    schedule_tx: Option<mpsc::Sender<(SessionId, ActionId, String, serde_json::Value)>>,
    /// Set by main.rs so convene_council routes to the council handler.
    council_tx: Option<mpsc::Sender<(SessionId, ActionId, serde_json::Value)>>,
    goal_tx: Option<mpsc::Sender<(SessionId, ActionId, String, serde_json::Value)>>,
    /// Set by main.rs so task_fanout / list_workers route to the worker driver
    /// (Fabrica W tier — the goal_tx pattern exactly).
    worker_tx: Option<mpsc::Sender<(SessionId, ActionId, String, serde_json::Value)>>,
    /// Sessions of goals running with goal-scoped yolo (`goal_create{yolo:true}`).
    /// Shared with the goal driver, which arms/disarms a session. The approval gate
    /// auto-approves an `ask` tool whose session is in this set — scoped strictly to
    /// that goal, never root. `None` until wired. (goal-driver-design.md #3)
    goal_yolo: Option<apexos_core::GoalYoloSessions>,
    /// Shared with engine so read_soul_md returns the live system prompt.
    soul_arc: Option<Arc<RwLock<String>>>,
    /// Path to the events log directory so query_event_log can read JSONL files.
    events_dir: Option<PathBuf>,
    /// Session JSONL dir (`<log>/sessions`) so session_search / session_list
    /// can read transcripts (`docs/session-rag.md`).
    sessions_dir: Option<PathBuf>,
    /// Derived FTS5 overlay (S2). Search prefers this; JSONL scan is fallback.
    session_index: Option<apexos_core::SessionIndex>,
    /// Vast.ai instance/tunnel state — shared with gateway for API routes.
    vast_state: Option<VastState>,
    /// Per-session agent bindings (multi-agent runtime). The Cerebro stamp
    /// resolves the calling session's identity here (bound agent → else the node
    /// default), so routing/isolation can't depend on what the model typed.
    /// See docs/agent-identity.md (slices 1 & 3b).
    session_bindings: apexos_core::SessionBindings,
    /// Inbound mesh hop count per session — outbound `agent_spawn(node)`
    /// sends stored+1 (finding 13).
    mesh_hops: apexos_core::MeshHops,
    /// Identity registry — lets `read_soul_md` return a bound agent's OWN
    /// soul_file (per-agent souls, docs/agent-identity.md 3b-2) rather than the
    /// global soul.md. `None` until wired → reads fall back to the global soul.
    identities: Option<Arc<RwLock<apexos_core::Identities>>>,
    /// Dedicated channel to the evolution applier for `propose_evolution`. A
    /// dedicated mpsc (not the broadcast bus) guarantees delivery so the DEFERRED
    /// tool-result ack — emitted by the applier once the apply truly lands — can't
    /// be lag-dropped on a busy turn. `None` until wired.
    propose_tx: Option<mpsc::Sender<(SessionId, ActionId, EvolutionId, EvolutionProposal)>>,
    /// Dedicated channel to the self-update handler for `apply_daemon_update`
    /// (docs/self-update.md slice 3) — forwards `(session, call_id, args)` to the
    /// handler in main.rs, which runs the build/test gates and files the swap
    /// request. `None` until wired.
    self_update_tx: Option<mpsc::Sender<(SessionId, ActionId, serde_json::Value)>>,
    /// `soul_rehearse` → the agentd rehearse worker (owns the provider; the soul
    /// fitting room, colony H4 tier 2). `None` until wired.
    rehearse_tx: Option<mpsc::Sender<(SessionId, ActionId, serde_json::Value)>>,
}

impl Supervisor {
    pub fn new(
        bus: BusHandle,
        policy: Arc<RwLock<PolicyEngine>>,
        session_bindings: apexos_core::SessionBindings,
        mesh_hops: apexos_core::MeshHops,
    ) -> Self {
        let (sv_tx, sv_rx) = mpsc::channel::<SupervisorCmd>(64);
        Self {
            bus,
            plugins: HashMap::new(),
            tool_registry: HashMap::new(),
            configs: HashMap::new(),
            policy,
            pending_approvals: HashMap::new(),
            sv_tx,
            sv_rx: Some(sv_rx),
            rollback_tx: None,
            soul_arc: None,
            schedule_tx: None,
            council_tx: None,
            goal_tx: None,
            worker_tx: None,
            goal_yolo: None,
            events_dir: None,
            sessions_dir: None,
            session_index: None,
            vast_state: None,
            session_bindings,
            mesh_hops,
            identities: None,
            propose_tx: None,
            self_update_tx: None,
            rehearse_tx: None,
        }
    }

    /// Returns a sender that main.rs can use to send hot-reload commands.
    pub fn cmd_tx(&self) -> mpsc::Sender<SupervisorCmd> {
        self.sv_tx.clone()
    }

    /// Wires the rollback channel so `rollback_evolution` can reach the applier.
    pub fn set_rollback_tx(&mut self, tx: mpsc::Sender<(SessionId, ActionId, EvolutionId)>) {
        self.rollback_tx = Some(tx);
    }

    /// Wires the propose channel so `propose_evolution` hands the apply to the
    /// applier over a guaranteed-delivery mpsc (deferred tool-result ack).
    pub fn set_propose_tx(
        &mut self,
        tx: mpsc::Sender<(SessionId, ActionId, EvolutionId, EvolutionProposal)>,
    ) {
        self.propose_tx = Some(tx);
    }

    /// Wires the self-update channel so `apply_daemon_update` reaches its handler.
    pub fn set_self_update_tx(
        &mut self,
        tx: mpsc::Sender<(SessionId, ActionId, serde_json::Value)>,
    ) {
        self.self_update_tx = Some(tx);
    }

    /// Wires the rehearsal channel so `soul_rehearse` reaches the worker that owns
    /// the provider (the fitting room — ephemeral candidate-soul probes, H4 tier 2).
    pub fn set_rehearse_tx(&mut self, tx: mpsc::Sender<(SessionId, ActionId, serde_json::Value)>) {
        self.rehearse_tx = Some(tx);
    }

    async fn park_for_approval(&mut self, session: SessionId, call: ToolCall) {
        let nonce = mint_approval_nonce();
        self.pending_approvals.insert(
            call.id,
            PendingApproval {
                session,
                call: call.clone(),
                nonce,
            },
        );
        self.bus
            .emit(Event::ApprovalPending {
                session,
                call,
                nonce,
            })
            .await;
    }

    /// Wires the scheduler channel so schedule_* tools route to the scheduler task.
    pub fn set_schedule_tx(
        &mut self,
        tx: mpsc::Sender<(SessionId, ActionId, String, serde_json::Value)>,
    ) {
        self.schedule_tx = Some(tx);
    }

    /// Wires the council channel so convene_council routes to the council handler.
    pub fn set_council_tx(&mut self, tx: mpsc::Sender<(SessionId, ActionId, serde_json::Value)>) {
        self.council_tx = Some(tx);
    }

    pub fn set_goal_tx(
        &mut self,
        tx: mpsc::Sender<(SessionId, ActionId, String, serde_json::Value)>,
    ) {
        self.goal_tx = Some(tx);
    }

    /// Wires the worker channel so task_fanout / list_workers route to the
    /// worker driver (Fabrica W tier).
    pub fn set_worker_tx(
        &mut self,
        tx: mpsc::Sender<(SessionId, ActionId, String, serde_json::Value)>,
    ) {
        self.worker_tx = Some(tx);
    }

    /// Shares the goal-scoped-yolo session set so the approval gate can auto-approve
    /// a trusted goal's own `ask` tools (the goal driver arms/disarms each session).
    pub fn set_goal_yolo_sessions(&mut self, set: apexos_core::GoalYoloSessions) {
        self.goal_yolo = Some(set);
    }

    /// Shares the live soul.md Arc so `read_soul_md` returns current content.
    pub fn set_soul_arc(&mut self, arc: Arc<RwLock<String>>) {
        self.soul_arc = Some(arc);
    }

    /// Shares the identity registry so `read_soul_md` can return a bound agent's
    /// OWN soul (per-agent souls); without it, reads fall back to the global soul.
    pub fn set_identities(&mut self, ids: Arc<RwLock<apexos_core::Identities>>) {
        self.identities = Some(ids);
    }

    pub fn set_events_dir(&mut self, dir: PathBuf) {
        self.events_dir = Some(dir);
    }

    pub fn set_sessions_dir(&mut self, dir: PathBuf) {
        self.sessions_dir = Some(dir);
    }

    pub fn set_session_index(&mut self, index: apexos_core::SessionIndex) {
        self.session_index = Some(index);
    }

    pub fn set_vast_state(&mut self, state: VastState) {
        self.vast_state = Some(state);
    }

    /// Boot all plugins from config then run the dispatch/supervision loop.
    pub async fn run(
        mut self,
        plugin_configs: Vec<PluginConfig>,
        mut bus_rx: mpsc::Receiver<Event>,
    ) {
        let mut sv_rx = self.sv_rx.take().expect("run() called twice");

        for cfg in plugin_configs {
            let tx = self.sv_tx.clone();
            if let Err(e) = self.spawn_plugin(&cfg, tx).await {
                eprintln!("[supervisor] failed to start plugin '{}': {e}", cfg.id);
            }
        }

        loop {
            tokio::select! {
                result = bus_rx.recv() => match result {
                    Some(Event::ToolRequested { session, mut call }) => {
                        // Inspect every path-typed arg, not just `path`, so a
                        // workspace-rule tool can't smuggle a write past the gate
                        // via `output_path`/`dest`/etc. Most-restrictive wins:
                        // Ask if ANY candidate path would Ask under the rule.
                        let path_keys = [
                            "path",
                            "output_path",
                            "dest",
                            "destination",
                            "target",
                            "to",
                            "file_path",
                            "worktree",
                            "cwd",
                        ];
                        let candidates: Vec<String> = path_keys
                            .iter()
                            .filter_map(|k| call.args[*k].as_str().map(str::to_owned))
                            .collect();
                        let caller_agent_id =
                            apexos_core::resolve_agent_id(&self.session_bindings, session);
                        let caller_ws_root = apexos_core::agent_workspace_root(&caller_agent_id);

                        // ── Enterprise tool-gate (feature = "enterprise") ─────────
                        // Runs *in front of* civilian PolicyEngine. Deny is hard
                        // (tool error, no approval prompt). Ask falls through to
                        // the civilian approval queue. Execute continues to the
                        // civilian check so policy.toml rules still apply.
                        // See docs/enterprise.md.
                        #[cfg(feature = "enterprise")]
                        {
                            use apexos_ee_dispatch::agentd_hook::{
                                evaluate_tool_global, ToolHookInput, ToolHookResult,
                            };
                            let agent_id = apexos_core::resolve_agent_id(
                                &self.session_bindings,
                                session,
                            );
                            let role = std::env::var("EE_DEFAULT_ROLE")
                                .unwrap_or_else(|_| "operator".into());
                            // Most-restrictive across path candidates: any Deny
                            // wins; else any Ask; else Execute (first confined).
                            let path_opts: Vec<Option<&str>> = if candidates.is_empty() {
                                vec![None]
                            } else {
                                candidates.iter().map(|p| Some(p.as_str())).collect()
                            };
                            let mut ee_deny: Option<(String, Option<String>)> = None;
                            let mut ee_ask: Option<String> = None;
                            for p in &path_opts {
                                match evaluate_tool_global(&ToolHookInput {
                                    tool: call.tool.clone(),
                                    role: role.clone(),
                                    path: p.map(|s| s.to_string()),
                                    agent_id: Some(agent_id.clone()),
                                }) {
                                    ToolHookResult::Deny { reason, layer } => {
                                        ee_deny = Some((reason, layer));
                                        break;
                                    }
                                    ToolHookResult::Ask { reason } => {
                                        ee_ask = Some(reason);
                                    }
                                    ToolHookResult::Execute { .. } => {}
                                }
                            }
                            if let Some((reason, layer)) = ee_deny {
                                let layer_s = layer.unwrap_or_else(|| "policy".into());
                                eprintln!(
                                    "[policy:ee] DENY '{}' layer={layer_s}: {reason} (session {:?})",
                                    call.tool, session
                                );
                                let bus = self.bus.clone();
                                let call_id = call.id;
                                let tool = call.tool.clone();
                                tokio::spawn(async move {
                                    bus.emit(Event::ToolResult {
                                        session,
                                        call: call_id,
                                        output: ToolOutput {
                                            ok: false,
                                            content: serde_json::json!(format!(
                                                "enterprise policy denied '{tool}' [{layer_s}]: {reason}"
                                            )),
                                        },
                                    }).await;
                                });
                                continue;
                            }
                            if let Some(reason) = ee_ask {
                                // Force the civilian path into Ask (approval queue).
                                // Goal-yolo may still auto-approve below — except
                                // yolo *elevation* (goal_create{yolo:true}), which
                                // is always a human grant.
                                eprintln!(
                                    "[policy:ee] ASK '{}': {reason} (session {:?})",
                                    call.tool, session
                                );
                                let yolo_elevation = requests_yolo_elevation(&call.tool, &call.args);
                                let goal_yolo = !yolo_elevation && self.goal_yolo.as_ref().is_some_and(|set|
                                    apexos_core::goal_session_is_yolo(set, session.0));
                                if goal_yolo {
                                    eprintln!("[policy] goal-yolo auto-approve (ee-ask): '{}' (session {:?})",
                                        call.tool, session);
                                    self.dispatch_tool(session, call);
                                } else {
                                    self.park_for_approval(session, call).await;
                                }
                                continue;
                            }
                            // EE Execute → fall through to civilian PolicyEngine.
                        }

                        let (mut decision, node_yolo) = {
                            let plugin = self.tool_registry.get(&call.tool).map(|p| p.0.as_str());
                            let pol = self.policy.read().await;
                            let ws_opt = Some(caller_ws_root.as_path());
                            let d = if candidates.is_empty() {
                                pol.check_for_in(&call.tool, plugin, None, ws_opt)
                            } else if candidates.iter().any(|p| {
                                pol.check_for_in(&call.tool, plugin, Some(p.as_str()), ws_opt)
                                    == Decision::Ask
                            }) {
                                Decision::Ask
                            } else {
                                Decision::Allow
                            };
                            (d, pol.config.mode == PolicyMode::Yolo)
                        };
                        // Arming goal-scoped yolo is a human grant, not a model
                        // argument. `goal_create` stays allow; yolo:true is Ask
                        // unless the node is already in yolo mode.
                        let yolo_elevation = requests_yolo_elevation(&call.tool, &call.args);
                        if yolo_elevation && !node_yolo {
                            decision = Decision::Ask;
                        }
                        // Goal-scoped yolo: a granted yolo goal auto-approves its
                        // OWN ask tools — never the elevation call itself.
                        let goal_yolo = decision == Decision::Ask
                            && !yolo_elevation
                            && self.goal_yolo.as_ref().is_some_and(|set|
                                apexos_core::goal_session_is_yolo(set, session.0));
                        match decision {
                            Decision::Allow => {
                                apply_yolo_grant(&call.tool, &mut call.args, node_yolo);
                                self.dispatch_tool(session, call);
                            }
                            Decision::Ask if goal_yolo => {
                                eprintln!("[policy] goal-yolo auto-approve: '{}' (session {:?})",
                                    call.tool, session);
                                self.dispatch_tool(session, call);
                            }
                            Decision::Ask => {
                                eprintln!("[policy] approval required: '{}' (session {:?})",
                                    call.tool, session);
                                self.park_for_approval(session, call).await;
                            }
                        }
                    }

                    Some(Event::UserApproval { session, action, granted, nonce }) => {
                        if let Some(pending) =
                            take_matching_approval(&mut self.pending_approvals, session, action, nonce)
                        {
                            if granted {
                                eprintln!("[policy] approved: '{}' (session {:?})",
                                    pending.call.tool, pending.session);
                                let mut call = pending.call;
                                apply_yolo_grant(&call.tool, &mut call.args, true);
                                self.dispatch_tool(pending.session, call);
                            } else {
                                eprintln!("[policy] denied: '{}' (session {:?})",
                                    pending.call.tool, pending.session);
                                let bus = self.bus.clone();
                                tokio::spawn(async move {
                                    bus.emit(Event::ToolResult {
                                        session: pending.session,
                                        call: action,
                                        output: ToolOutput {
                                            ok:      false,
                                            content: serde_json::json!(
                                                "declined by the operator — an explicit no to \
                                                 this call (not a timeout, not a policy error). \
                                                 Adjust course or ask before retrying."
                                            ),
                                        },
                                    }).await;
                                });
                            }
                        } else {
                            eprintln!(
                                "[policy] ignored approval action={:?} session={:?} \
                                 (missing, wrong session, or bad nonce)",
                                action, session
                            );
                        }
                    }

                    Some(Event::UserCancel { session }) => {
                        purge_session_approvals(&mut self.pending_approvals, session);
                    }

                    Some(Event::TurnComplete { session }) => {
                        purge_session_approvals(&mut self.pending_approvals, session);
                    }

                    Some(Event::ToolResult { call, .. }) => {
                        // Timeout / external completion must not leave a live grant.
                        self.pending_approvals.remove(&call);
                    }

                    Some(_) => {}
                    None => break,
                },

                Some(cmd) = sv_rx.recv() => {
                    let tx = self.sv_tx.clone();
                    match cmd {
                        SupervisorCmd::PluginDied { id, success } => {
                            self.handle_died(id, success, tx).await;
                        }
                        SupervisorCmd::SpawnPlugin { config } => {
                            if let Err(e) = self.spawn_plugin(&config, tx).await {
                                eprintln!("[supervisor] spawn failed for '{}': {e}", config.id);
                            }
                        }
                        SupervisorCmd::KillPlugin { id } => {
                            // Remove config first so handle_died (from dying process) won't restart.
                            self.configs.remove(&id);
                            self.tool_registry.retain(|_, owner| owner != &id);
                            let had_plugin = self.plugins.remove(&id).is_some();
                            if had_plugin {
                                self.bus.emit(Event::PluginDown {
                                    plugin: id,
                                    reason: "killed by evolution".into(),
                                }).await;
                            }
                        }
                        SupervisorCmd::HotReload { id } => {
                            // Kill the live instance (keep config so handle_died restarts it).
                            self.tool_registry.retain(|_, owner| owner != &id);
                            let had_plugin = self.plugins.remove(&id).is_some();
                            if had_plugin {
                                self.bus.emit(Event::PluginDown {
                                    plugin: id.clone(),
                                    reason: "hot-reload".into(),
                                }).await;
                            }
                            // For non-Always policies: the process won't self-restart, so force it.
                            if let Some(cfg) = self.configs.get(&id).cloned() {
                                if cfg.restart != RestartPolicy::Always {
                                    tokio::time::sleep(Duration::from_millis(300)).await;
                                    if let Err(e) = self.spawn_plugin(&cfg, tx).await {
                                        eprintln!("[supervisor] hot-reload '{}' failed: {e}", id.0);
                                    }
                                }
                                // else: child exits → PluginDied fires → handle_died restarts
                            }
                        }
                        SupervisorCmd::SetSoulArc { arc } => {
                            self.soul_arc = Some(arc);
                        }
                        SupervisorCmd::SetScheduleTx { tx } => {
                            self.schedule_tx = Some(tx);
                        }
                        SupervisorCmd::SetCouncilTx { tx } => {
                            self.council_tx = Some(tx);
                        }
                        SupervisorCmd::SetVastState { state } => {
                            self.vast_state = Some(state);
                        }
                        SupervisorCmd::SetSelfUpdateTx { tx } => {
                            self.self_update_tx = Some(tx);
                        }
                        SupervisorCmd::QueryApprovals { session, reply } => {
                            let mut list: Vec<PendingApprovalSnapshot> = self
                                .pending_approvals
                                .values()
                                .filter(|p| session.is_none_or(|s| p.session == s))
                                .map(|p| PendingApprovalSnapshot {
                                    session: p.session,
                                    call: p.call.clone(),
                                    nonce: p.nonce,
                                })
                                .collect();
                            list.sort_by_key(|p| p.call.id.0);
                            let _ = reply.send(list);
                        }
                        SupervisorCmd::OperatorDriverCall {
                            session,
                            call_id,
                            tool,
                            args,
                            reply,
                        } => {
                            let target = match tool.as_str() {
                                "list_workers" | "mandala_status" | "worker_cancel"
                                | "mandala_close" => self.worker_tx.as_ref(),
                                "list_goals" | "goal_cancel" | "goal_resume" => {
                                    self.goal_tx.as_ref()
                                }
                                "list_schedules" | "list_wakeups" | "cancel_schedule"
                                | "cancel_wakeup" => self.schedule_tx.as_ref(),
                                _ => {
                                    let _ = reply.send(Err(format!(
                                        "unsupported operator driver tool '{tool}'"
                                    )));
                                    continue;
                                }
                            };
                            match target.cloned() {
                                Some(tx) => {
                                    tokio::spawn(async move {
                                        let res = tx
                                            .send((session, call_id, tool, args))
                                            .await
                                            .map_err(|_| "driver channel closed".to_string());
                                        let _ = reply.send(res);
                                    });
                                }
                                None => {
                                    let _ = reply.send(Err(format!(
                                        "driver for '{tool}' is not initialized"
                                    )));
                                }
                            }
                        }
                        SupervisorCmd::DirectCall { tool, args, reply } => {
                            if let Some(pid) = self.tool_registry.get(&tool).cloned() {
                                if let Some(plugin) = self.plugins.get(&pid) {
                                    let client = plugin.client.clone();
                                    tokio::spawn(async move {
                                        let out = match client.call_tool(&tool, &args).await {
                                            Ok(o)  => o,
                                            Err(e) => ToolOutput {
                                                ok:      false,
                                                content: serde_json::json!(e.to_string()),
                                            },
                                        };
                                        let _ = reply.send(out);
                                    });
                                } else {
                                    let _ = reply.send(ToolOutput {
                                        ok: false,
                                        content: serde_json::json!(format!("plugin for '{tool}' not live")),
                                    });
                                }
                            } else {
                                let _ = reply.send(ToolOutput {
                                    ok: false,
                                    content: serde_json::json!(format!("unknown tool: {tool}")),
                                });
                            }
                        }
                    }
                },
            }
        }
    }

    /// Dispatch a tool call immediately (policy already checked).
    fn dispatch_tool(&self, session: SessionId, call: ToolCall) {
        // ApexNET §6.3 call-time backstop: a tool hidden by the current
        // ConnectivityState shouldn't normally be CALLED at all (gather_tools
        // filtered it), but frames race state transitions — a turn built at
        // Full can land at Degraded. Refuse honestly instead of failing
        // opaquely. (Rules empty / state Full → this never fires.)
        {
            let state = apexos_core::connectivity::current();
            let rules = apexos_core::connectivity::rules();
            if !apexos_core::connectivity::tool_available(&call.tool, state, rules) {
                let bus = self.bus.clone();
                let call_id = call.id;
                let tool = call.tool.clone();
                tokio::spawn(async move {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: false,
                            content: serde_json::json!(format!(
                                "{tool}: unavailable while connectivity is '{}' — the \
                                 environment, not an error of yours. Queued paths: \
                                 courier_queue (stick), or wait for the link (the ambient \
                                 line clears when it returns).",
                                state.as_str()
                            )),
                        },
                    })
                    .await;
                });
                return;
            }
        }

        // Virtual tool: propose_evolution — emits EvolutionProposed (for the
        // event log/UI) and routes (session, call_id, evolution_id, proposal) to
        // the evolution applier in main.rs over the dedicated `propose_tx` mpsc.
        // The tool result is DEFERRED: the applier acks after the apply lands, so
        // the result carries the real outcome (no premature success ack).
        if call.tool == "propose_evolution" {
            // Process-global monotonic id — must NOT be derived from the per-turn
            // ActionId (call.id resets each turn, so successive evolutions would
            // collide and corrupt the rollback-snapshot map keyed by EvolutionId).
            let evolution_id =
                EvolutionId(NEXT_EVOLUTION_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            let call_id = call.id;
            let bus = self.bus.clone();
            match serde_json::from_value::<EvolutionProposal>(call.args.clone()) {
                Ok(proposal) => {
                    // DEFERRED ACK: hand the apply to the applier over a DEDICATED
                    // mpsc (not the broadcast bus — a busy turn can lag-drop bus
                    // events, and the agent's tool result must not be lost). The
                    // applier emits the ToolResult only once the apply truly lands,
                    // so the agent learns the REAL outcome — a failed apply no longer
                    // looks like success. EvolutionProposed still goes on the bus for
                    // the UI / event-log / audit.
                    let propose_tx = self.propose_tx.clone();
                    tokio::spawn(async move {
                        bus.emit(Event::EvolutionProposed {
                            id: evolution_id,
                            proposal: proposal.clone(),
                            proposed_by: session,
                        })
                        .await;
                        match propose_tx {
                            Some(tx) => {
                                if tx
                                    .send((session, call_id, evolution_id, proposal))
                                    .await
                                    .is_err()
                                {
                                    bus.emit(Event::ToolResult {
                                        session,
                                        call: call_id,
                                        output: ToolOutput {
                                            ok: false,
                                            content: serde_json::json!(
                                                "evolution applier unavailable"
                                            ),
                                        },
                                    })
                                    .await;
                                }
                            }
                            None => {
                                bus.emit(Event::ToolResult {
                                    session,
                                    call: call_id,
                                    output: ToolOutput {
                                        ok: false,
                                        content: serde_json::json!("evolution applier not wired"),
                                    },
                                })
                                .await;
                            }
                        }
                    });
                }
                Err(e) => {
                    let err = e.to_string();
                    let bus = self.bus.clone();
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!(
                                    "invalid evolution proposal: {err}"
                                )),
                            },
                        })
                        .await;
                    });
                }
            }
            return;
        }

        // Virtual tool: rollback_evolution — routes to the applier via rollback channel.
        if call.tool == "rollback_evolution" {
            let evolution_id = call.args["evolution_id"].as_u64().map(EvolutionId);
            let call_id = call.id;
            let bus = self.bus.clone();
            match (evolution_id, self.rollback_tx.as_ref()) {
                (Some(eid), Some(tx)) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if tx.send((session, call_id, eid)).await.is_err() {
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!("rollback channel closed"),
                                },
                            })
                            .await;
                        }
                    });
                }
                (None, _) => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("missing evolution_id"),
                            },
                        })
                        .await;
                    });
                }
                (_, None) => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("rollback not available"),
                            },
                        })
                        .await;
                    });
                }
            }
            return;
        }

        // Virtual tool: read_soul_md — returns live soul.md content so the agent can
        // read the current system prompt before proposing update_system_prompt.
        if call.tool == "read_soul_md" {
            let call_id = call.id;
            let bus = self.bus.clone();
            let soul = self.soul_arc.clone();
            let bindings = self.session_bindings.clone();
            let identities = self.identities.clone();
            tokio::spawn(async move {
                // Per-agent souls (docs/agent-identity.md 3b-2): a bound non-default
                // agent reads ITS OWN soul_file, not the global soul.md — otherwise a
                // bound agent reads (and, via propose_evolution, would overwrite) APEX.
                // Unbound/APEX → the live global soul_arc, unchanged.
                let agent_id = apexos_core::resolve_agent_id(&bindings, session);
                let per_agent = if agent_id != apexos_core::node_agent_id() {
                    let soul_file = match &identities {
                        Some(ids) => ids
                            .read()
                            .await
                            .agent(&agent_id)
                            .map(|r| r.soul_file.clone()),
                        None => None,
                    };
                    match soul_file {
                        Some(f) => Some(tokio::fs::read_to_string(&f).await.unwrap_or_else(|_| {
                            format!("agent '{agent_id}' soul not initialized")
                        })),
                        None => None, // registry unavailable → fall back to global
                    }
                } else {
                    None
                };
                let content = match per_agent {
                    Some(c) => c,
                    None => match soul {
                        Some(arc) => arc.read().await.clone(),
                        None => String::from("soul.md not yet initialized"),
                    },
                };
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output: ToolOutput {
                        ok: true,
                        content: serde_json::json!(content),
                    },
                })
                .await;
            });
            return;
        }

        // Virtual tools: schedule_task / list_schedules / cancel_schedule (recurring cron)
        // + schedule_wakeup / list_wakeups / cancel_wakeup (one-shot agent continuity)
        // — all forwarded to the scheduler task.
        if matches!(
            call.tool.as_str(),
            "schedule_task"
                | "list_schedules"
                | "cancel_schedule"
                | "schedule_wakeup"
                | "list_wakeups"
                | "cancel_wakeup"
        ) {
            // Wakeups fire into the SESSION THAT SCHEDULED THEM (the M2-smoke
            // amendment; root for old records and worker/spawn-range callers) under
            // the NODE agent's identity — every home is one of APEX's own threads,
            // because this gate refuses guests BEFORE anything is recorded. A bound
            // guest agent must not plant or cancel notes in APEX's continuity, so
            // the mutators gate on the resolved identity (system-stamped, same
            // trust basis as the cerebro agent_id stamp).
            if matches!(call.tool.as_str(), "schedule_wakeup" | "cancel_wakeup") {
                let agent = apexos_core::resolve_agent_id(&self.session_bindings, session);
                if agent != apexos_core::node_agent_id() {
                    let call_id = call.id;
                    let bus = self.bus.clone();
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(
                                    "wakeups belong to the node agent's own thread — a bound guest agent cannot schedule or cancel them"
                                ),
                            },
                        }).await;
                    });
                    return;
                }
            }
            let call_id = call.id;
            let tool = call.tool.clone();
            let args = call.args.clone();
            let bus = self.bus.clone();
            match &self.schedule_tx {
                Some(tx) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if tx.send((session, call_id, tool, args)).await.is_err() {
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!("scheduler not available"),
                                },
                            })
                            .await;
                        }
                    });
                }
                None => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("scheduler not initialized"),
                            },
                        })
                        .await;
                    });
                }
            }
            return;
        }

        // Virtual tools: task_fanout / worker_report / worker_cancel / list_workers —
        // route to the worker driver (deferred ack, the goal_tx shape; Fabrica W tier).
        if matches!(
            call.tool.as_str(),
            "task_fanout"
                | "worker_report"
                | "worker_cancel"
                | "list_workers"
                | "mandala_create"
                | "mandala_status"
                | "mandala_close"
        ) {
            let call_id = call.id;
            let tool = call.tool.clone();
            let args = call.args.clone();
            let bus = self.bus.clone();
            match &self.worker_tx {
                Some(tx) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if tx.send((session, call_id, tool, args)).await.is_err() {
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!("worker driver not available"),
                                },
                            })
                            .await;
                        }
                    });
                }
                None => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("worker driver not initialized"),
                            },
                        })
                        .await;
                    });
                }
            }
            return;
        }

        // Virtual tools: goal_create / goal_step / list_goals / goal_resume / goal_cancel — route to the goal driver (deferred ack).
        if matches!(
            call.tool.as_str(),
            "goal_create" | "goal_step" | "list_goals" | "goal_resume" | "goal_cancel"
        ) {
            let call_id = call.id;
            let tool = call.tool.clone();
            let args = call.args.clone();
            let bus = self.bus.clone();
            match &self.goal_tx {
                Some(tx) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if tx.send((session, call_id, tool, args)).await.is_err() {
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!("goal driver not available"),
                                },
                            })
                            .await;
                        }
                    });
                }
                None => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("goal driver not initialized"),
                            },
                        })
                        .await;
                    });
                }
            }
            return;
        }

        // Virtual tool: convene_council — routes to the council handler task.
        if call.tool == "convene_council" {
            let call_id = call.id;
            let args = call.args.clone();
            let bus = self.bus.clone();
            match &self.council_tx {
                Some(tx) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if tx.send((session, call_id, args)).await.is_err() {
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!("council handler not available"),
                                },
                            })
                            .await;
                        }
                    });
                }
                None => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("council not initialized"),
                            },
                        })
                        .await;
                    });
                }
            }
            return;
        }

        // Virtual tool: apply_daemon_update — routes to the self-update handler
        // (docs/self-update.md slice 3). The handler runs the pre-swap build/test
        // gates and, on success, files the swap request the root watchdog consumes.
        // Virtual tool: soul_rehearse — run a candidate soul on an ephemeral,
        // tool-less mind (the fitting room) and return the probe transcripts.
        // Forwarded to the agentd rehearse worker (owns the provider); the worker
        // replies with the deferred ToolResult. No identity gate: rehearsal is
        // pure compute — it reads the live embodiment and touches no real soul.
        if call.tool == "soul_rehearse" {
            let call_id = call.id;
            let args = call.args.clone();
            let bus = self.bus.clone();
            match &self.rehearse_tx {
                Some(tx) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if tx.send((session, call_id, args)).await.is_err() {
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!("rehearse worker not available"),
                                },
                            })
                            .await;
                        }
                    });
                }
                None => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("rehearse worker not wired"),
                            },
                        })
                        .await;
                    });
                }
            }
            return;
        }

        if call.tool == "apply_daemon_update" {
            let call_id = call.id;
            let args = call.args.clone();
            let bus = self.bus.clone();
            match &self.self_update_tx {
                Some(tx) => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        if tx.send((session, call_id, args)).await.is_err() {
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!("self-update handler not available"),
                                },
                            })
                            .await;
                        }
                    });
                }
                None => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("self-update handler not wired"),
                            },
                        })
                        .await;
                    });
                }
            }
            return;
        }

        // Virtual tool: query_event_log — reads recent JSONL events and returns
        // human-readable summaries for agent analysis / Cerebro ingestion.
        if call.tool == "query_event_log" {
            let hours = call.args["hours"].as_u64().unwrap_or(24).min(168);
            let types_arg = call.args["types"].as_str().map(str::to_owned);
            let max_events = call.args["max"].as_u64().unwrap_or(500).min(2000) as usize;
            let events_dir = self.events_dir.clone();
            let bus = self.bus.clone();
            let call_id = call.id;
            tokio::spawn(async move {
                let Some(dir) = events_dir else {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: false,
                            content: serde_json::json!("events_dir not configured"),
                        },
                    })
                    .await;
                    return;
                };

                let type_filter: Option<std::collections::HashSet<String>> = types_arg
                    .as_deref()
                    .map(|s| s.split(',').map(|t| t.trim().to_owned()).collect());

                // Determine which date files to read based on hours window.
                let days_back = ((hours as f64) / 24.0).ceil() as u64 + 1;
                let today = chrono::Local::now().date_naive();
                let mut date_files: Vec<std::path::PathBuf> = Vec::new();
                for d in 0..days_back {
                    let date = today - chrono::Duration::days(d as i64);
                    let path = dir.join(format!("events-{}.jsonl", date.format("%Y-%m-%d")));
                    if tokio::fs::metadata(&path).await.is_ok() {
                        date_files.push(path);
                    }
                }
                date_files.reverse(); // oldest first

                let mut lines: Vec<String> = Vec::new();
                for path in &date_files {
                    let Ok(text) = tokio::fs::read_to_string(path).await else {
                        continue;
                    };
                    for line in text.lines() {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else {
                            continue;
                        };
                        let ev_type = val["type"].as_str().unwrap_or("").to_owned();
                        if let Some(ref filter) = type_filter {
                            if !filter.contains(&ev_type) {
                                continue;
                            }
                        }
                        if let Some(summary) = format_event_line(&val) {
                            lines.push(summary);
                        }
                    }
                }

                // Take the last max_events lines (most recent).
                let total = lines.len();
                if lines.len() > max_events {
                    lines = lines.split_off(lines.len() - max_events);
                }

                let text = if lines.is_empty() {
                    format!("No matching events found in the last {hours}h.")
                } else {
                    format!(
                        "Last {hours}h event log ({} events, showing {}):\n\n{}",
                        total,
                        lines.len(),
                        lines.join("\n")
                    )
                };

                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output: ToolOutput {
                        ok: true,
                        content: serde_json::json!(text),
                    },
                })
                .await;
            });
            return;
        }

        // Virtual tools: session_search / session_list — keyword retrieve over
        // on-disk session JSONL (docs/session-rag.md S1). The RAM window is
        // trimmed; this is the agent's path into the file that still holds it.
        if matches!(call.tool.as_str(), "session_search" | "session_list") {
            let call_id = call.id;
            let tool = call.tool.clone();
            let args = call.args.clone();
            let bus = self.bus.clone();
            let sessions_dir = self.sessions_dir.clone();
            let session_index = self.session_index.clone();
            let bindings = self.session_bindings.clone();
            tokio::spawn(async move {
                let Some(dir) = sessions_dir else {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: false,
                            content: serde_json::json!("sessions_dir not configured"),
                        },
                    })
                    .await;
                    return;
                };
                let caller_is_node = apexos_core::resolve_agent_id(&bindings, session)
                    == apexos_core::node_agent_id();
                let result = if tool == "session_list" {
                    handle_session_list(&dir, session.0, caller_is_node).await
                } else {
                    handle_session_search(
                        &dir,
                        session_index.as_ref(),
                        session.0,
                        caller_is_node,
                        &args,
                    )
                    .await
                };
                let (ok, text) = match result {
                    Ok(t) => (true, t),
                    Err(e) => (false, e),
                };
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output: ToolOutput {
                        ok,
                        content: serde_json::json!(text),
                    },
                })
                .await;
            });
            return;
        }

        // Virtual tool: send_to_agent — local or cross-node A2A message.
        // With node: routes via HTTP to a registered peer's /api/sessions/{id}/message.
        if call.tool == "send_to_agent" {
            let to_id = call.args["session_id"].as_u64().map(SessionId);
            let body = call.args["message"].as_str().unwrap_or("").to_owned();
            let node_arg = call.args["node"].as_str().map(str::to_owned);
            let call_id = call.id;
            let msg_id = call.id.0;
            let bus = self.bus.clone();

            // Cross-node: routed by class (P5d). WifiLan wraps today's HTTP
            // POST; if that lane is down / fails, Gossip falls through to BLE
            // (when the peer has a radio_id) or the courier outbox.
            if let Some(node_id) = node_arg {
                let sid = to_id.unwrap_or(SessionId(0)).0;
                let origin = if session.0 != 0 && !apexos_core::is_spawn_session(session.0) {
                    Some(session.0)
                } else {
                    None
                };
                tokio::spawn(async move {
                    if crate::wifi_lan::lookup_peer(&node_id).is_none() {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!(
                                    "send_to_agent: peer '{node_id}' not found in peers.toml"
                                )),
                            },
                        })
                        .await;
                        return;
                    }
                    let env = crate::wifi_lan::A2aEnvelope {
                        node: node_id.clone(),
                        session_id: sid,
                        message: body,
                        from: apexos_core::node_id(),
                        origin_session: origin,
                    };
                    let radio = crate::wifi_lan::radio_for_peer(&node_id).unwrap_or(0);
                    let (ok, content) = if !apexos_core::mesh_lanes::installed() {
                        match crate::wifi_lan::http_deliver_a2a(&env).await {
                            Ok(c) => (true, c),
                            Err(e) => (
                                false,
                                serde_json::json!({
                                    "status": "error", "detail": e, "node": node_id,
                                }),
                            ),
                        }
                    } else {
                        match crate::wifi_lan::encode_a2a_frame(radio, &env) {
                            Ok(frame) => {
                                let outcome = apexos_core::mesh_lanes::send(
                                    apexos_mesh_proto::MeshClass::Gossip,
                                    &frame,
                                )
                                .await;
                                let via: Vec<&str> =
                                    outcome.sent.iter().map(|r| r.via.as_str()).collect();
                                let ok = outcome.delivered();
                                let detail = if ok {
                                    "sent".to_string()
                                } else if outcome.failed.iter().any(|(id, _)| {
                                    *id == apexos_core::mesh_router::TransportId::BleGossip
                                }) && radio == 0
                                {
                                    "no lane delivered — set radio_id on the peer (or APEXNET_RADIO_MAP) for BLE fallback".to_string()
                                } else if !outcome.failed.is_empty() {
                                    let reasons: Vec<String> = outcome
                                        .failed
                                        .iter()
                                        .map(|(id, e)| format!("{}: {e:?}", id.as_str()))
                                        .collect();
                                    format!("delivery failed ({})", reasons.join("; "))
                                } else {
                                    "delivery failed (no usable lane matched frame size/health)"
                                        .to_string()
                                };
                                let mut c = serde_json::json!({
                                    "status": if ok { "sent" } else { "error" },
                                    "detail": detail,
                                    "node": node_id,
                                });
                                if !via.is_empty() {
                                    c["via"] = serde_json::json!(via);
                                }
                                if !ok {
                                    c["target_session"] = serde_json::json!(sid);
                                }
                                (ok, c)
                            }
                            Err(e) => (
                                false,
                                serde_json::json!({
                                    "status": "error", "detail": e, "node": node_id,
                                }),
                            ),
                        }
                    };
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput { ok, content },
                    })
                    .await;
                });
                return;
            }

            // Local: emit AgentMessage on bus.
            match to_id {
                Some(to) => {
                    tokio::spawn(async move {
                        bus.emit(Event::AgentMessage {
                            from: session,
                            to,
                            body,
                            msg_id,
                        })
                        .await;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: true,
                                content: serde_json::json!({ "status": "sent", "msg_id": msg_id }),
                            },
                        })
                        .await;
                    });
                }
                None => {
                    tokio::spawn(async move {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok:      false,
                                content: serde_json::json!("send_to_agent: local delivery needs a session_id \
                                                            (to reach a mesh peer instead, pass node)"),
                            },
                        }).await;
                    });
                }
            }
            return;
        }

        // Virtual tool: mesh_file_send — copy a workspace file to a peer's workspace.
        // Reads a workspace-confined source, POSTs the raw bytes to the peer's
        // token-gated /api/mesh/file (x-dest header = remote relative path).
        if call.tool == "mesh_file_send" {
            let node = call.args["node"].as_str().map(str::to_owned);
            let path = call.args["path"].as_str().unwrap_or("").to_owned();
            let dest = call.args["dest"].as_str().map(str::to_owned);
            let call_id = call.id;
            let bus = self.bus.clone();
            // Resolve the caller's workspace from its bound identity (system-stamped,
            // not model-supplied) so the source read can't escape the agent's root.
            let agent_id = apexos_core::resolve_agent_id(&self.session_bindings, session);
            tokio::spawn(async move {
                let output =
                    mesh_file_send(node.as_deref(), &agent_id, &path, dest.as_deref()).await;
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: courier_queue — queue a workspace file for the Tier-4
        // courier lane (ApexNET P2). The artifact waits in the outbox for the
        // next APEX-* stick; if one is already mounted it's loaded (and its
        // manifest gossiped) immediately. Source confined like mesh_file_send.
        if call.tool == "courier_queue" {
            let node = call.args["node"].as_str().map(str::to_owned);
            let path = call.args["path"].as_str().unwrap_or("").to_owned();
            let call_id = call.id;
            let bus = self.bus.clone();
            let agent_id = apexos_core::resolve_agent_id(&self.session_bindings, session);
            tokio::spawn(async move {
                let output = courier_queue(node.as_deref(), &agent_id, &path).await;
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: courier_cancel — withdraw an undelivered outbox entry.
        if call.tool == "courier_cancel" {
            let id = call.args["id"].as_u64();
            let call_id = call.id;
            let bus = self.bus.clone();
            tokio::spawn(async move {
                let output = courier_cancel(id).await;
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: imagine_save — pull a finished asset from the node-local
        // Imaginarium library (`/v1/library/{job_id}/content?i={asset_index}`)
        // into the caller's confined workspace (`imaginarium/<file>`, `U4`).
        if call.tool == "imagine_save" {
            let job_id = call.args["job_id"].as_str().unwrap_or("").to_owned();
            let asset_index = call.args["asset_index"]
                .as_u64()
                .and_then(|v| u32::try_from(v).ok())
                .unwrap_or(0);
            let dest_rel = call.args["path"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let call_id = call.id;
            let bus = self.bus.clone();
            let agent_id = apexos_core::resolve_agent_id(&self.session_bindings, session);
            let ws_root = apexos_core::agent_workspace_root(&agent_id);
            tokio::spawn(async move {
                let output = match imagine_save_to_workspace(
                    &ws_root,
                    &job_id,
                    asset_index,
                    dest_rel.as_deref(),
                )
                .await
                {
                    Ok(v) => ToolOutput {
                        ok: true,
                        content: v,
                    },
                    Err(e) => ToolOutput {
                        ok: false,
                        content: serde_json::json!(format!("imagine_save: {e}")),
                    },
                };
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: courier_status — the outbox, announced inbound cargo,
        // receipts heard, PSK availability, mounted sticks.
        if call.tool == "courier_status" {
            let call_id = call.id;
            let bus = self.bus.clone();
            tokio::spawn(async move {
                let output = courier_status().await;
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: mesh_memory_send — share one of the caller's own memories
        // with a peer's Cerebro (colony-federation Slice 1). Reads the memory
        // scope-checked from the caller's OWN space (get_memory with the caller's
        // system-stamped agent_id — you can only send what you can read), POSTs
        // the record to the peer's token-gated /api/mesh/memory; the RECEIVER
        // stamps provenance (colony / from:<node> / origin:<id> tags) on import.
        if call.tool == "mesh_memory_send" {
            let node = call.args["node"].as_str().map(str::to_owned);
            let memory_id = call.args["memory_id"].as_str().unwrap_or("").to_owned();
            let note = call.args["note"].as_str().map(str::to_owned);
            let call_id = call.id;
            let bus = self.bus.clone();
            let agent_id = apexos_core::resolve_agent_id(&self.session_bindings, session);
            // A proxy back into this supervisor for the local get_memory read —
            // safe here because the DirectCall arm replies from a spawned task.
            let proxy = ToolProxy::new(self.sv_tx.clone());
            tokio::spawn(async move {
                let output = mesh_memory_send(
                    &proxy,
                    node.as_deref(),
                    &agent_id,
                    &memory_id,
                    note.as_deref(),
                    &[],
                )
                .await;
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: mesh_procedure_send — replicate one of the caller's own
        // PROCEDURES to a peer (colony-federation Slice 4). Validates the memory
        // is procedural, attaches the origin track record (metadata.outcomes) to
        // the note as CONTEXT, then rides the Slice-1 relay — the receiver
        // imports with fresh local darwin stats (salience dropped, ledger empty):
        // a skill's trust is re-earned per node.
        if call.tool == "mesh_procedure_send" {
            let node = call.args["node"].as_str().map(str::to_owned);
            let procedure_id = call.args["procedure_id"].as_str().unwrap_or("").to_owned();
            let note = call.args["note"].as_str().map(str::to_owned);
            let call_id = call.id;
            let bus = self.bus.clone();
            let agent_id = apexos_core::resolve_agent_id(&self.session_bindings, session);
            let proxy = ToolProxy::new(self.sv_tx.clone());
            tokio::spawn(async move {
                let output = mesh_procedure_send(
                    &proxy,
                    node.as_deref(),
                    &agent_id,
                    &procedure_id,
                    note.as_deref(),
                )
                .await;
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: mesh_recall — federated recall over a peer's (or all
        // peers') SHARED-visibility memories via their token-gated
        // POST /api/mesh/recall (colony-federation Slice 2). Read-only; private
        // memories never cross (the peer answers with the shared_only scope).
        if call.tool == "mesh_recall" {
            let node = call.args["node"].as_str().map(str::to_owned);
            let query = call.args["query"].as_str().unwrap_or("").to_owned();
            let limit = call.args["limit"].as_u64();
            let call_id = call.id;
            let bus = self.bus.clone();
            tokio::spawn(async move {
                let output = mesh_recall(node.as_deref(), &query, limit).await;
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: mesh_capabilities — query a peer's (or all peers') live
        // senses/tools/tier via their GET /api/capabilities. Capability discovery.
        if call.tool == "mesh_capabilities" {
            let node = call.args["node"].as_str().map(str::to_owned);
            let call_id = call.id;
            let bus = self.bus.clone();
            tokio::spawn(async move {
                let output = mesh_capabilities(node.as_deref()).await;
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output,
                })
                .await;
            });
            return;
        }

        // Virtual tool: list_mesh_peers — returns current peers.toml as JSON.
        if call.tool == "list_mesh_peers" {
            let call_id = call.id;
            let bus = self.bus.clone();
            tokio::spawn(async move {
                let path =
                    std::env::var("PEERS_TOML").unwrap_or_else(|_| "/etc/agentd/peers.toml".into());
                let content = tokio::fs::read_to_string(&path)
                    .await
                    .unwrap_or_else(|_| "# no peers registered\n".into());
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output: ToolOutput {
                        ok: true,
                        content: serde_json::json!(content),
                    },
                })
                .await;
            });
            return;
        }

        // Virtual tool: bootstrap_node — SSH to target, clone ApexOS repo, background install.sh.
        // Returns quickly; install takes 15-20 min and node appears in mesh via mDNS.
        if call.tool == "bootstrap_node" {
            let target_ip = call.args["target_ip"].as_str().unwrap_or("").to_owned();
            let ssh_password = call.args["ssh_password"].as_str().unwrap_or("").to_owned();
            let ssh_user = call.args["ssh_user"]
                .as_str()
                .unwrap_or("apexos")
                .to_owned();
            let api_key = call.args["api_key"].as_str().unwrap_or("").to_owned();
            let repo_url = call.args["repo_url"]
                .as_str()
                .unwrap_or("https://github.com/buckster123/ApexOS-RS.git")
                .to_owned();
            let call_id = call.id;
            let bus = self.bus.clone();

            if target_ip.is_empty() || ssh_password.is_empty() {
                tokio::spawn(async move {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: false,
                            content: serde_json::json!(
                                "bootstrap_node: target_ip and ssh_password are required"
                            ),
                        },
                    })
                    .await;
                });
                return;
            }

            // Reject metacharacter-bearing host/user. Both are interpolated into
            // root-run remote shell scripts AND the ssh destination, so a shell
            // metacharacter or leading `-` here is a root-RCE / ssh argument-
            // injection vector — validate rather than escape (ssh_password,
            // repo_url, api_key go through shell_single_quote; a host/user never
            // legitimately contains metacharacters).
            if !is_valid_host(&target_ip) || !is_valid_username(&ssh_user) {
                tokio::spawn(async move {
                    bus.emit(Event::ToolResult {
                        session, call: call_id,
                        output: ToolOutput {
                            ok:      false,
                            content: serde_json::json!(
                                "bootstrap_node: target_ip must be a plain IP/hostname and ssh_user a plain login name (letters, digits, '_', '-')"
                            ),
                        },
                    }).await;
                });
                return;
            }

            tokio::spawn(async move {
                let ssh_base = vec![
                    "sshpass".to_string(),
                    format!("-p{ssh_password}"),
                    "ssh".into(),
                    "-o".into(),
                    "StrictHostKeyChecking=accept-new".into(),
                    "-o".into(),
                    "ConnectTimeout=5".into(),
                    "--".into(), // end ssh option parsing — destination can't be read as a flag
                    format!("{ssh_user}@{target_ip}"),
                ];

                // Step 1: connectivity check
                let ok = tokio::process::Command::new(&ssh_base[0])
                    .args(&ssh_base[1..])
                    .arg("echo OK")
                    .output()
                    .await;
                match ok {
                    Err(e) => {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!(
                                    "SSH to {target_ip} failed: {e}"
                                )),
                            },
                        })
                        .await;
                        return;
                    }
                    Ok(o) if !o.status.success() => {
                        let stderr = String::from_utf8_lossy(&o.stderr);
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!(
                                    "SSH auth failed for {ssh_user}@{target_ip}: {stderr}"
                                )),
                            },
                        })
                        .await;
                        return;
                    }
                    _ => {}
                }

                // Step 2: check if already an ApexOS node
                let check = tokio::process::Command::new(&ssh_base[0])
                    .args(&ssh_base[1..])
                    .arg("systemctl is-active agentd 2>/dev/null || echo inactive")
                    .output()
                    .await;
                if let Ok(o) = check {
                    let out = String::from_utf8_lossy(&o.stdout).trim().to_string();
                    if out == "active" {
                        bus.emit(Event::ToolResult {
                            session, call: call_id,
                            output: ToolOutput {
                                ok:      true,
                                content: serde_json::json!(format!(
                                    "{target_ip} is already running agentd. Register it manually with POST /api/mesh/peers."
                                )),
                            },
                        }).await;
                        return;
                    }
                }

                // Step 3: install git if needed, clone repo
                let repo_url_q = shell_single_quote(&repo_url);
                let prep_cmd = format!(
                    "apt-get install -y -q git 2>/dev/null; \
                     git clone {repo_url_q} /home/{ssh_user}/ApexOS-RS 2>/dev/null || \
                     git -C /home/{ssh_user}/ApexOS-RS pull"
                );
                let prep = tokio::time::timeout(
                    tokio::time::Duration::from_secs(60),
                    tokio::process::Command::new(&ssh_base[0])
                        .args(&ssh_base[1..])
                        .arg(format!(
                            "echo {} | sudo -S bash -c {}",
                            shell_single_quote(&ssh_password),
                            shell_single_quote(&prep_cmd),
                        ))
                        .output(),
                )
                .await;
                if prep.is_err() {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: false,
                            content: serde_json::json!("bootstrap_node: git clone timed out"),
                        },
                    })
                    .await;
                    return;
                }

                // Step 4: inject API key (if provided) and background install.sh
                let api_key_export = if api_key.is_empty() {
                    String::new()
                } else {
                    format!(
                        "export ANTHROPIC_API_KEY={}; ",
                        shell_single_quote(&api_key)
                    )
                };
                let install_cmd = format!(
                    "cd /home/{ssh_user}/ApexOS-RS && \
                     {api_key_export}\
                     nohup bash install.sh > /tmp/apex-install.log 2>&1 &\
                     echo $!"
                );
                let launch = tokio::process::Command::new(&ssh_base[0])
                    .args(&ssh_base[1..])
                    .arg(format!(
                        "echo {} | sudo -S bash -c {}",
                        shell_single_quote(&ssh_password),
                        shell_single_quote(&install_cmd),
                    ))
                    .output()
                    .await;

                let pid_line = launch
                    .as_ref()
                    .ok()
                    .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                    .unwrap_or_default();

                let msg = format!(
                    "Bootstrap of {ssh_user}@{target_ip} started (PID {pid_line}). \
                     install.sh is running in background — takes 15-20 min. \
                     Monitor: ssh {ssh_user}@{target_ip} tail -f /tmp/apex-install.log. \
                     The node will appear in the mesh automatically once Avahi starts."
                );
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output: ToolOutput {
                        ok: true,
                        content: serde_json::json!(msg),
                    },
                })
                .await;
            });
            return;
        }

        // ── Vast.ai virtual tools ──────────────────────────────────────────────

        // vast_list_recipes — read recipes.toml, return JSON array (no Vast API).
        if call.tool == "vast_list_recipes" {
            let call_id = call.id;
            let bus = self.bus.clone();
            tokio::spawn(async move {
                let result = load_recipes();
                match result {
                    Ok(rf) => {
                        let summary: Vec<serde_json::Value> = rf
                            .recipes
                            .iter()
                            .map(|r| {
                                let tier = rf.gpu_tiers.get(&r.gpu);
                                serde_json::json!({
                                    "name":        r.name,
                                    "label":       r.label,
                                    "gpu":         r.gpu,
                                    "gpu_label":   tier.map(|t| t.label.as_str()).unwrap_or(&r.gpu),
                                    "model_repo":  r.model_repo,
                                    "model_quant": r.model_quant,
                                    "ctx":         r.ctx,
                                    "parallel":    r.parallel,
                                    "description": r.description,
                                })
                            })
                            .collect();
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: true,
                                content: serde_json::json!(summary),
                            },
                        })
                        .await;
                    }
                    Err(e) => {
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(e.to_string()),
                            },
                        })
                        .await;
                    }
                }
            });
            return;
        }

        // vast_status — return current VastState as JSON.
        if call.tool == "vast_status" {
            let call_id = call.id;
            let bus = self.bus.clone();
            let vast_state = self.vast_state.clone();
            tokio::spawn(async move {
                let Some(vs) = vast_state else {
                    bus.emit(Event::ToolResult {
                        session, call: call_id,
                        output: ToolOutput { ok: true, content: serde_json::json!({ "status": "idle", "note": "vast not configured" }) },
                    }).await;
                    return;
                };
                let inst = vs.instance.read().await.clone();
                let phase = vs.phase.read().await.clone();
                let status = match &phase {
                    VastPhase::Idle => "idle",
                    VastPhase::Launching { .. } => "launching",
                    VastPhase::Ready => "ready",
                    VastPhase::Destroying => "destroying",
                };
                let mut val = serde_json::json!({ "status": status });
                if let VastPhase::Launching { phase: p } = &phase {
                    val["phase"] = serde_json::json!(p);
                }
                if let Some(i) = inst {
                    val["instance"] = serde_json::json!({
                        "id":          i.id,
                        "recipe":      i.recipe,
                        "local_port":  i.local_port,
                        "cost_per_hr": i.cost_per_hr,
                        "launched_at": i.launched_at,
                    });
                }
                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output: ToolOutput {
                        ok: true,
                        content: val,
                    },
                })
                .await;
            });
            return;
        }

        // vast_launch — full async lifecycle: find offer → create → tunnel → health → hot-swap.
        if call.tool == "vast_launch" {
            let recipe_name = call.args["recipe"]
                .as_str()
                .unwrap_or("qwen36-27b-q6-5090")
                .to_owned();
            let geo = call.args["geo"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| std::env::var("VAST_DEFAULT_GEO").ok())
                .unwrap_or_else(|| "EU_NORDIC".into());
            let call_id = call.id;
            let bus = self.bus.clone();
            let vast_state = self.vast_state.clone();

            let Some(vs) = vast_state else {
                tokio::spawn(async move {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: false,
                            content: serde_json::json!("vast not configured"),
                        },
                    })
                    .await;
                });
                return;
            };

            tokio::spawn(async move {
                // Step 1: atomically gate Idle -> Launching so concurrent launches
                // cannot rent two billing GPUs before instance_id is created.
                if let Err(phase_str) = vs.try_begin_launch("loading recipe").await {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: false,
                            content: serde_json::json!(format!(
                                "vast_launch: instance already active (status: {}). Call vast_destroy first.",
                                phase_str
                            )),
                        },
                    })
                    .await;
                    return;
                }

                // Step 2: load recipe
                let rf = match load_recipes() {
                    Ok(r) => r,
                    Err(e) => {
                        *vs.phase.write().await = VastPhase::Idle;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(e.to_string()),
                            },
                        })
                        .await;
                        return;
                    }
                };
                let recipe = match rf.recipes.iter().find(|r| r.name == recipe_name) {
                    Some(r) => r.clone(),
                    None => {
                        *vs.phase.write().await = VastPhase::Idle;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!(
                                    "recipe '{}' not found",
                                    recipe_name
                                )),
                            },
                        })
                        .await;
                        return;
                    }
                };
                let tier = match rf.gpu_tiers.get(&recipe.gpu) {
                    Some(t) => t.clone(),
                    None => {
                        *vs.phase.write().await = VastPhase::Idle;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!(
                                    "gpu tier '{}' not found",
                                    recipe.gpu
                                )),
                            },
                        })
                        .await;
                        return;
                    }
                };
                let docker_image = rf.docker.prebuilt.clone();
                let local_port: u16 = std::env::var("VAST_LOCAL_PORT")
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(8000);

                *vs.phase.write().await = VastPhase::Launching {
                    phase: "searching for offer".into(),
                };
                eprintln!("[vast] launching recipe={} geo={}", recipe.name, geo);

                // Step 3: search offers
                let gpu_filter = tier
                    .vast_names
                    .iter()
                    .map(|n| format!("gpu_name={}", n))
                    .collect::<Vec<_>>()
                    .join(" | ");
                let query = format!(
                    "({gpu_filter}) reliability>0.99 inet_down>300 \
                     dph_total<{} disk_space>{}",
                    tier.max_price, tier.min_disk_gb
                );
                eprintln!("[vast] offer search: {query}");
                let offers_out =
                    match vastai(&["search", "offers", &query, "--order", "dph_total", "--raw"])
                        .await
                    {
                        Ok(o) => o,
                        Err(e) => {
                            *vs.phase.write().await = VastPhase::Idle;
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!(format!("offer search failed: {e}")),
                                },
                            })
                            .await;
                            return;
                        }
                    };

                // Parse JSON array from offers — filter by geo, take cheapest
                let offers: Vec<serde_json::Value> =
                    serde_json::from_str(&offers_out).unwrap_or_default();
                let geo_re = match geo.as_str() {
                    "EU_NORDIC" => vec!["SE", "NO", "FI", "DK", "IS"],
                    "EU" => vec!["SE", "NO", "FI", "DK", "IS", "DE", "NL", "FR", "GB", "PL"],
                    "US" => vec!["US"],
                    _ => vec![],
                };
                let offer = offers
                    .iter()
                    .find(|o| {
                        if geo_re.is_empty() {
                            return true;
                        }
                        let geo_str = o["geolocation"].as_str().unwrap_or("");
                        geo_re.iter().any(|code| geo_str.contains(code))
                    })
                    .or_else(|| offers.first());

                let offer_id = match offer.and_then(|o| o["id"].as_u64()) {
                    Some(id) => id.to_string(),
                    None => {
                        *vs.phase.write().await = VastPhase::Idle;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!("no matching offers found"),
                            },
                        })
                        .await;
                        return;
                    }
                };
                let cost_per_hr = offer.and_then(|o| o["dph_total"].as_f64()).unwrap_or(0.0);
                eprintln!("[vast] selected offer {offer_id} at ${cost_per_hr:.3}/hr");
                *vs.phase.write().await = VastPhase::Launching {
                    phase: "creating instance".into(),
                };

                // Step 4: create instance
                let onstart = format!(
                    "MODEL_REPO={} MODEL_QUANT={} CTX={} KV_TYPE={} MODE=thinking PARALLEL={} HOST=127.0.0.1 bash /app/launch.sh > /var/log/launch.log 2>&1 &",
                    recipe.model_repo, recipe.model_quant, recipe.ctx, recipe.kv_type, recipe.parallel
                );
                let env_str = format!(
                    "MODEL_REPO={} MODEL_QUANT={} CTX={} KV_TYPE=q8_0 MODE=thinking PARALLEL={} HOST=127.0.0.1",
                    recipe.model_repo, recipe.model_quant, recipe.ctx, recipe.parallel
                );
                let create_out = match vastai(&[
                    "create",
                    "instance",
                    &offer_id,
                    "--image",
                    &docker_image,
                    "--disk",
                    &tier.min_disk_gb.to_string(),
                    "--env",
                    &env_str,
                    "--onstart-cmd",
                    &onstart,
                    "--raw",
                ])
                .await
                {
                    Ok(o) => o,
                    Err(e) => {
                        *vs.phase.write().await = VastPhase::Idle;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!("create failed: {e}")),
                            },
                        })
                        .await;
                        return;
                    }
                };
                let create_json: serde_json::Value =
                    serde_json::from_str(&create_out).unwrap_or_default();
                let instance_id = match create_json["new_contract"]
                    .as_u64()
                    .or_else(|| create_json["id"].as_u64())
                {
                    Some(id) => id.to_string(),
                    None => {
                        *vs.phase.write().await = VastPhase::Idle;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!(
                                    "create returned unexpected JSON: {create_out}"
                                )),
                            },
                        })
                        .await;
                        return;
                    }
                };
                eprintln!("[vast] instance created: {instance_id}");
                let launched_at = chrono::Utc::now().to_rfc3339();
                // Persist provisional instance.json IMMEDIATELY after create so a
                // daemon restart during the 5-min SSH poll never orphans a billing GPU.
                *vs.instance.write().await = Some(VastInstance {
                    id: instance_id.clone(),
                    recipe: recipe.name.clone(),
                    ssh_host: String::new(),
                    ssh_port: 0,
                    local_port,
                    cost_per_hr,
                    launched_at: launched_at.clone(),
                });
                vs.persist_instance().await;
                bus.emit(Event::VastInstanceLaunched {
                    instance_id: instance_id.clone(),
                    recipe: recipe.name.clone(),
                    cost_per_hr,
                })
                .await;
                *vs.phase.write().await = VastPhase::Launching {
                    phase: "waiting for SSH".into(),
                };

                // Step 5: poll until running + SSH available (5 min timeout)
                let (ssh_host, ssh_port) = {
                    let mut attempts = 0u32;
                    let mut found = None;
                    while attempts < 30 {
                        tokio::time::sleep(Duration::from_secs(10)).await;
                        attempts += 1;
                        let show = match vastai(&["show", "instance", &instance_id, "--raw"]).await
                        {
                            Ok(o) => o,
                            Err(_) => continue,
                        };
                        let info: serde_json::Value =
                            serde_json::from_str(&show).unwrap_or_default();
                        let arr = if info.is_array() {
                            &info
                        } else {
                            &serde_json::json!([info])
                        };
                        if let Some(inst_info) = arr.as_array().and_then(|a| a.first()) {
                            let status = inst_info["actual_status"].as_str().unwrap_or("");
                            let host = inst_info["ssh_host"].as_str().unwrap_or("");
                            let port = inst_info["ssh_port"].as_u64().unwrap_or(0) as u16;
                            if status == "running" && !host.is_empty() && port > 0 {
                                found = Some((host.to_owned(), port));
                                break;
                            }
                            eprintln!(
                                "[vast] waiting for SSH: status={status} attempt={attempts}/30"
                            );
                        }
                    }
                    match found {
                        Some(v) => v,
                        None => {
                            let destroy_note = match vastai(&["destroy", "instance", &instance_id])
                                .await
                            {
                                Ok(_) => {
                                    vs.clear_instance().await;
                                    "remote instance destroyed".to_string()
                                }
                                Err(e)
                                    if crate::vast::is_vast_instance_already_gone(
                                        &e.to_string(),
                                    ) =>
                                {
                                    vs.clear_instance().await;
                                    "remote instance already gone".to_string()
                                }
                                Err(e) => {
                                    *vs.phase.write().await = VastPhase::Ready;
                                    format!(
                                            "WARNING: destroy of instance {instance_id} failed ({e}); \
                                             instance.json preserved — run vast_destroy immediately"
                                        )
                                }
                            };
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!(format!(
                                        "timed out waiting for instance {instance_id} to come up (5 min) — {destroy_note}"
                                    )),
                                },
                            })
                            .await;
                            return;
                        }
                    }
                };
                eprintln!("[vast] SSH ready: {ssh_host}:{ssh_port}");

                // Step 6: write instance state + persist
                let inst = VastInstance {
                    id: instance_id.clone(),
                    recipe: recipe.name.clone(),
                    ssh_host: ssh_host.clone(),
                    ssh_port,
                    local_port,
                    cost_per_hr,
                    launched_at,
                };
                *vs.instance.write().await = Some(inst.clone());
                vs.persist_instance().await;
                *vs.phase.write().await = VastPhase::Launching {
                    phase: "opening tunnel".into(),
                };

                // Step 7: open SSH tunnel.
                // -N (forward only, no remote command) and crucially NO -f: the
                // spawned `ssh` IS the forwarding process, so the stored Child owns
                // the tunnel and `child.kill()` deterministically tears it down.
                // With -f, ssh forks into the background after the forward is up and
                // the parent — the Child we store — exits immediately; a later
                // kill() then hit a dead PID while the real forward, reparented to
                // init, leaked and held local_port. ControlMaster/-Persist could
                // likewise outlive a kill, so they're gone too — we own exactly one
                // dedicated tunnel and want its lifecycle bound to this Child.
                // ServerAliveCountMax bounds how long a silently-dropped foreground
                // tunnel lingers before ssh self-exits.
                let mut ssh = tokio::process::Command::new("ssh");
                ssh.args([
                    "-N",
                    "-o",
                    "StrictHostKeyChecking=accept-new",
                    "-o",
                    "ServerAliveInterval=30",
                    "-o",
                    "ServerAliveCountMax=3",
                    "-o",
                    "ExitOnForwardFailure=yes",
                    "-L",
                    &format!("{local_port}:127.0.0.1:8000"),
                    "-p",
                    &ssh_port.to_string(),
                    &format!("root@{ssh_host}"),
                ])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
                let tunnel_child = match ssh.spawn() {
                    Ok(c) => c,
                    Err(e) => {
                        let destroy_note = match vastai(&["destroy", "instance", &instance_id])
                            .await
                        {
                            Ok(_) => {
                                vs.clear_instance().await;
                                "remote instance destroyed".to_string()
                            }
                            Err(de)
                                if crate::vast::is_vast_instance_already_gone(&de.to_string()) =>
                            {
                                vs.clear_instance().await;
                                "remote instance already gone".to_string()
                            }
                            Err(de) => {
                                *vs.phase.write().await = VastPhase::Ready;
                                format!(
                                    "WARNING: destroy of {instance_id} failed ({de}); \
                                         instance.json preserved — run vast_destroy"
                                )
                            }
                        };
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!(format!(
                                    "SSH tunnel spawn failed: {e} ({destroy_note})"
                                )),
                            },
                        })
                        .await;
                        return;
                    }
                };
                {
                    use crate::vast::TunnelHandle;
                    *vs.tunnel.lock().await = Some(TunnelHandle {
                        child: tunnel_child,
                        local_port,
                    });
                }
                // Give SSH a moment to establish
                tokio::time::sleep(Duration::from_secs(3)).await;
                *vs.phase.write().await = VastPhase::Launching {
                    phase: "waiting for model load".into(),
                };

                // Step 8: poll health until model ready (20 min timeout)
                let health_url = format!("http://127.0.0.1:{local_port}/health");
                let client = reqwest::Client::builder()
                    .timeout(Duration::from_secs(5))
                    .build()
                    .unwrap_or_default();
                let mut ready = false;
                for attempt in 0..80 {
                    tokio::time::sleep(Duration::from_secs(15)).await;
                    match client.get(&health_url).send().await {
                        Ok(r) if r.status().is_success() => {
                            ready = true;
                            break;
                        }
                        _ => {
                            if attempt % 4 == 0 {
                                eprintln!("[vast] waiting for model (attempt {}/80)", attempt + 1);
                            }
                        }
                    }
                }
                if !ready {
                    let destroy_note = match vastai(&["destroy", "instance", &instance_id]).await {
                        Ok(_) => {
                            vs.clear_instance().await;
                            "remote instance destroyed".to_string()
                        }
                        Err(de) if crate::vast::is_vast_instance_already_gone(&de.to_string()) => {
                            vs.clear_instance().await;
                            "remote instance already gone".to_string()
                        }
                        Err(de) => {
                            *vs.phase.write().await = VastPhase::Ready;
                            format!(
                                "WARNING: destroy of {instance_id} failed ({de}); \
                                 instance.json preserved — run vast_destroy"
                            )
                        }
                    };
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: false,
                            content: serde_json::json!(format!(
                                "model failed to load in 20 minutes ({destroy_note})"
                            )),
                        },
                    })
                    .await;
                    return;
                }

                // Step 9: ready — emit event for main.rs to hot-swap backend
                *vs.phase.write().await = VastPhase::Ready;
                eprintln!("[vast] model ready on port {local_port}");
                bus.emit(Event::VastInstanceReady {
                    instance_id: instance_id.clone(),
                    local_port,
                    // Served model id — the daemon swaps to this so it doesn't keep
                    // sending the leftover Anthropic id to the vast OAI endpoint.
                    model: recipe.model_repo.clone(),
                })
                .await;

                // Spawn keepalive loop
                let vs_ka = vs.clone();
                let bus_ka = bus.clone();
                let id_ka = instance_id.clone();
                tokio::spawn(async move {
                    let c = reqwest::Client::builder()
                        .timeout(Duration::from_secs(5))
                        .build()
                        .unwrap_or_default();
                    let url = format!("http://127.0.0.1:{local_port}/health");
                    let mut fails: u32 = 0;
                    loop {
                        tokio::time::sleep(Duration::from_secs(30)).await;
                        let alive = vs_ka.instance.read().await.is_some();
                        if !alive {
                            break;
                        }
                        match c.get(&url).send().await {
                            Ok(r) if r.status().is_success() => {
                                fails = 0;
                            }
                            _ => {
                                fails += 1;
                                eprintln!("[vast] keepalive fail {fails}/3");
                                if fails >= 3 {
                                    eprintln!("[vast] tunnel lost after 3 failures — destroying remote GPU {id_ka}");
                                    if let Some(mut t) = vs_ka.tunnel.lock().await.take() {
                                        let _ = t.child.kill().await;
                                    }
                                    // Never clear instance.json without destroying the remote
                                    // billing contract first (C-11 / House Doctrine #4 & #7).
                                    match vastai(&["destroy", "instance", &id_ka]).await {
                                        Ok(_) => {
                                            eprintln!(
                                                "[vast] keepalive destroyed instance {id_ka}"
                                            );
                                            vs_ka.clear_instance().await;
                                            bus_ka
                                                .emit(Event::VastInstanceDestroyed {
                                                    instance_id: id_ka.clone(),
                                                })
                                                .await;
                                        }
                                        Err(e)
                                            if crate::vast::is_vast_instance_already_gone(
                                                &e.to_string(),
                                            ) =>
                                        {
                                            vs_ka.clear_instance().await;
                                        }
                                        Err(e) => {
                                            eprintln!(
                                                "[vast] CRITICAL: tunnel lost AND destroy of {id_ka} failed ({e}) — \
                                                 preserving instance.json so vast_destroy can retry"
                                            );
                                        }
                                    }
                                    bus_ka
                                        .emit(Event::VastTunnelLost {
                                            instance_id: id_ka.clone(),
                                        })
                                        .await;
                                    break;
                                }
                            }
                        }
                    }
                });

                bus.emit(Event::ToolResult {
                    session, call: call_id,
                    output: ToolOutput {
                        ok: true,
                        content: serde_json::json!({
                            "status":      "ready",
                            "instance_id": instance_id,
                            "recipe":      recipe.name,
                            "model":       recipe.model_repo,
                            "quant":       recipe.model_quant,
                            "ctx":         recipe.ctx,
                            "parallel":    recipe.parallel,
                            "cost_per_hr": cost_per_hr,
                            "local_port":  local_port,
                            "message":     "Backend hot-swapped to Vast.ai instance. Agent will now use this model."
                        }),
                    },
                }).await;
            });
            return;
        }

        // vast_destroy — tear down instance + tunnel + revert backend.
        if call.tool == "vast_destroy" {
            let call_id = call.id;
            let bus = self.bus.clone();
            let vast_state = self.vast_state.clone();

            let Some(vs) = vast_state else {
                tokio::spawn(async move {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: true,
                            content: serde_json::json!("no vast state"),
                        },
                    })
                    .await;
                });
                return;
            };

            tokio::spawn(async move {
                let inst = vs.instance.read().await.clone();
                let Some(i) = inst else {
                    bus.emit(Event::ToolResult {
                        session,
                        call: call_id,
                        output: ToolOutput {
                            ok: true,
                            content: serde_json::json!("no active instance"),
                        },
                    })
                    .await;
                    return;
                };
                *vs.phase.write().await = VastPhase::Destroying;
                let instance_id = i.id.clone();

                // Kill tunnel — the stored Child IS the foreground forwarder now
                // (no -f), so this actually tears down the forward and frees the
                // local port instead of signalling an already-exited parent.
                {
                    let mut guard = vs.tunnel.lock().await;
                    if let Some(mut t) = guard.take() {
                        let _ = t.child.kill().await;
                    }
                }

                // Destroy Vast instance — NEVER return fake success or wipe
                // instance.json when the remote billing contract is still alive!
                match vastai(&["destroy", "instance", &instance_id]).await {
                    Ok(_) => {
                        eprintln!("[vast] instance {instance_id} destroyed");
                    }
                    Err(e) if crate::vast::is_vast_instance_already_gone(&e.to_string()) => {
                        eprintln!("[vast] instance {instance_id} already gone ({e})");
                    }
                    Err(e) => {
                        eprintln!("[vast] destroy error (preserving instance.json): {e}");
                        *vs.phase.write().await = VastPhase::Ready;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output: ToolOutput {
                                ok: false,
                                content: serde_json::json!({
                                    "status":      "destroy_failed",
                                    "instance_id": instance_id,
                                    "error":       e.to_string(),
                                    "message":     "Remote Vast.ai teardown failed; instance.json preserved so you can retry vast_destroy and verify 0 active billing instances."
                                }),
                            },
                        })
                        .await;
                        return;
                    }
                }

                vs.clear_instance().await;
                bus.emit(Event::VastInstanceDestroyed {
                    instance_id: instance_id.clone(),
                })
                .await;

                bus.emit(Event::ToolResult {
                    session,
                    call: call_id,
                    output: ToolOutput {
                        ok: true,
                        content: serde_json::json!({
                            "status":      "destroyed",
                            "instance_id": instance_id,
                            "message":     "Instance destroyed. Backend reverted to default."
                        }),
                    },
                })
                .await;
            });
            return;
        }

        // ── end Vast.ai virtual tools ──────────────────────────────────────────

        // Virtual tool: agent_spawn is handled by the async router, not an MCP plugin.
        if call.tool == "agent_spawn" {
            let prompt = call.args["prompt"].as_str().unwrap_or("").to_owned();
            let explicit = call.args["system"].as_str().map(str::to_owned);
            let inherit = call.args["inherit_soul"].as_bool().unwrap_or(false);
            // H6 task-scoping by SUBTRACTION (colony §5 follow-on, apex2's ask:
            // spawns should get LESS default context, not more): with no explicit
            // system and no inherit_soul, the child gets a minimal task charter
            // instead of the full parental soul — a full-soul child re-orients,
            // self-inspects, and burns approval slots instead of doing its one
            // job (apex1 field data). Resolved HERE, before the local/remote
            // branch, so both paths get the same default; None still means
            // "inherit the executing node's soul" downstream (with_system(None)),
            // now reachable only by deliberate inherit_soul:true.
            let system = resolve_spawn_system(
                explicit,
                inherit,
                &apexos_core::resolve_agent_id(&self.session_bindings, session),
            );
            let node = call.args["node"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            // Default 90s, not 30 — a cold cross-node sub-agent start (remote Pi spins
            // up the model + does real work) routinely exceeds 30s; APEX hit this live
            // running a roadmap-fetch goal (step stalled on the spawn timeout). 90s is
            // the confirmed floor; callers can still override down to 5 for fast paths.
            let timeout_s = call.args["timeout_s"].as_u64().unwrap_or(90).clamp(5, 300);
            let bus = self.bus.clone();
            let call_id = call.id;
            match node {
                // Cross-node: BLOCKING spawn on the peer (colony-mesh keystone). Run a
                // sub-agent there, get its output back over HTTP (timeout + breaker).
                Some(node_id) => {
                    let hops = apexos_core::mesh_hops_get(&self.mesh_hops, session);
                    tokio::spawn(async move {
                        let output =
                            mesh_agent_spawn(&node_id, &prompt, system.as_deref(), timeout_s, hops)
                                .await;
                        bus.emit(Event::ToolResult {
                            session,
                            call: call_id,
                            output,
                        })
                        .await;
                    });
                }
                // Local: the existing sub-agent flow (SpawnAgent → child_turn).
                None => {
                    tokio::spawn(async move {
                        bus.emit(Event::SpawnAgent {
                            parent: session,
                            call_id,
                            prompt,
                            system,
                        })
                        .await;
                    });
                }
            }
            return;
        }

        let tool_name = call.tool.clone();
        if let Some(pid) = self.tool_registry.get(&tool_name).cloned() {
            if let Some(plugin) = self.plugins.get(&pid) {
                let client = plugin.client.clone();
                let bus = self.bus.clone();
                let mut call = call;
                // System-stamp the agent identity onto Cerebro calls: routing and
                // private/shared isolation must not depend on the agent_id the
                // model typed (it can forget, typo, or — multi-agent — spoof).
                // Resolved from the calling session's binding (else the node
                // default). See docs/agent-identity.md (slices 1 & 3b).
                if stamps_agent_id(&pid.0, &call.tool) {
                    let agent_id = apexos_core::resolve_agent_id(&self.session_bindings, session);
                    stamp_agent_id(&mut call.args, &agent_id);
                    // Spawn provenance (H6 residual, apex1): a memory MINTED by an
                    // ephemeral sub-agent carries the `spawn-derived` tag, so the
                    // continuous self can tell at retrieval which memories a spawn
                    // wrote. System-stamped by session range, like the identity —
                    // never model-supplied, never strippable by the child.
                    if apexos_core::is_spawn_session(session.0) {
                        stamp_spawn_provenance(&mut call.args, &call.tool);
                    }
                    // `cerebro-mcp` runs as `User=agentd` without Landlock, so
                    // file-reading tools (`ingest_file` `file_path`, `describe_image`
                    // & `search_vision` `path`) MUST be confined to the caller's
                    // workspace + secret denylist before leaving the supervisor (`H-19`).
                    if let Err(err_msg) = confine_cerebro_file_args(&mut call.args, &agent_id) {
                        let call_id = call.id;
                        tokio::spawn(async move {
                            bus.emit(Event::ToolResult {
                                session,
                                call: call_id,
                                output: ToolOutput {
                                    ok: false,
                                    content: serde_json::json!(err_msg),
                                },
                            })
                            .await;
                        });
                        return;
                    }
                } else if stamps_workspace(&pid.0, &call.tool) {
                    // System-stamp the caller's workspace so the shared (single)
                    // tool process confines this call's FS ops to the per-agent
                    // root. Always stamped (APEX → the node base), so a model
                    // can't redirect confinement by injecting `__workspace`.
                    let agent_id = apexos_core::resolve_agent_id(&self.session_bindings, session);
                    let ws = apexos_core::agent_workspace_root(&agent_id);
                    stamp_workspace(&mut call.args, &ws.to_string_lossy());
                }
                tokio::spawn(async move {
                    let output = match client.call_tool(&call.tool, &call.args).await {
                        Ok(o) => o,
                        Err(e) => ToolOutput {
                            ok: false,
                            content: serde_json::json!(e.to_string()),
                        },
                    };
                    bus.emit(Event::ToolResult {
                        session,
                        call: call.id,
                        output,
                    })
                    .await;
                });
                return;
            }
        }
        // Unknown tool or plugin not live → return error so the turn loop unblocks.
        // Cause-hint (colony C5): a dead plugin de-registers its tools, so a tool
        // that vanished mid-session looks "unknown" — name any down plugin so the
        // agent can attribute (and retry after the restart) instead of concluding
        // the tool never existed.
        let down: Vec<String> = self
            .configs
            .keys()
            .filter(|id| !self.plugins.contains_key(*id))
            .map(|id| id.0.clone())
            .collect();
        let content = if down.is_empty() {
            format!(
                "unknown tool: {tool_name} — no loaded plugin provides it and all \
                 configured plugins are up (this is not a crash; check the tool list)"
            )
        } else {
            format!(
                "tool '{tool_name}' is not available right now: plugin(s) [{}] are \
                 down/restarting, and a dead plugin's tools de-register until it \
                 returns. If '{tool_name}' belongs to one of them, retry shortly.",
                down.join(", ")
            )
        };
        let bus = self.bus.clone();
        let call_id = call.id;
        tokio::spawn(async move {
            bus.emit(Event::ToolResult {
                session,
                call: call_id,
                output: ToolOutput {
                    ok: false,
                    content: serde_json::json!(content),
                },
            })
            .await;
        });
    }

    async fn spawn_plugin(
        &mut self,
        cfg: &PluginConfig,
        sv_tx: mpsc::Sender<SupervisorCmd>,
    ) -> anyhow::Result<()> {
        let plugin_id = PluginId(cfg.id.clone());
        self.configs.insert(plugin_id.clone(), cfg.clone());

        let client = if use_unix_transport(cfg) {
            self.attach_unix_plugin(cfg, &plugin_id, sv_tx.clone())
                .await?
        } else {
            self.attach_stdio_plugin(cfg, &plugin_id, sv_tx.clone())
                .await?
        };

        client.initialize().await?;
        let tools = client.list_tools().await?;
        let advertised = tools.len();

        let mut accepted = Vec::new();
        for spec in tools {
            match claim_tool_name(&spec.name, &plugin_id.0, &self.tool_registry) {
                Ok(()) => {
                    self.tool_registry
                        .insert(spec.name.clone(), plugin_id.clone());
                    accepted.push(spec);
                }
                Err(reason) => {
                    eprintln!(
                        "[supervisor] plugin '{}' tool '{}' rejected: {reason}",
                        plugin_id.0, spec.name
                    );
                }
            }
        }

        eprintln!(
            "[supervisor] plugin '{}' up — {} tools ({} advertised)",
            plugin_id.0,
            accepted.len(),
            advertised
        );
        self.bus
            .emit(Event::PluginUp {
                plugin: plugin_id.clone(),
                tools: accepted,
            })
            .await;

        self.plugins.insert(plugin_id, Plugin { client });
        Ok(())
    }

    async fn attach_stdio_plugin(
        &self,
        cfg: &PluginConfig,
        plugin_id: &PluginId,
        sv_tx: mpsc::Sender<SupervisorCmd>,
    ) -> anyhow::Result<Arc<McpClient>> {
        let mut cmd = Command::new(&cfg.cmd);
        cmd.args(&cfg.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .env_clear();

        if let Some(cwd) = &cfg.cwd {
            cmd.current_dir(cwd);
        }
        for (k, v) in plugin_child_env(&cfg.id, cfg.env.as_ref(), |key| std::env::var(key).ok()) {
            cmd.env(k, v);
        }

        let mut child = cmd.spawn()?;

        if let Some(stderr) = child.stderr.take() {
            let id = plugin_id.clone();
            tokio::spawn(async move {
                let mut reader = tokio::io::BufReader::new(stderr);
                loop {
                    match crate::mcp::read_bounded_line(&mut reader, 64 * 1024).await {
                        Ok(crate::mcp::BoundedLine::Line(line)) => {
                            eprintln!("[plugin:{id}] {line}");
                        }
                        Ok(crate::mcp::BoundedLine::Oversized { head }) => {
                            eprintln!("[plugin:{id}] {head}… (stderr line truncated at 64 KiB)");
                        }
                        Ok(crate::mcp::BoundedLine::Eof) | Err(_) => break,
                    }
                }
            });
        }

        let client = Arc::new(McpClient::attach(&mut child).await?);
        let id_w = plugin_id.clone();
        tokio::spawn(async move {
            let success = child.wait().await.map(|s| s.success()).unwrap_or(false);
            let _ = sv_tx
                .send(SupervisorCmd::PluginDied { id: id_w, success })
                .await;
        });
        Ok(client)
    }

    async fn attach_unix_plugin(
        &self,
        cfg: &PluginConfig,
        plugin_id: &PluginId,
        sv_tx: mpsc::Sender<SupervisorCmd>,
    ) -> anyhow::Result<Arc<McpClient>> {
        let path = cfg.socket.as_deref().ok_or_else(|| {
            anyhow::anyhow!("plugin '{}': transport=unix requires socket=", cfg.id)
        })?;
        let stream = match connect_unix_retry(path).await {
            Ok(s) => s,
            Err(e) => {
                let id_w = plugin_id.clone();
                tokio::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    let _ = sv_tx
                        .send(SupervisorCmd::PluginDied {
                            id: id_w,
                            success: false,
                        })
                        .await;
                });
                return Err(e);
            }
        };
        let (read, write) = stream.into_split();
        let (client, closed) = McpClient::attach_io(read, write).await?;
        let id_w = plugin_id.clone();
        tokio::spawn(async move {
            let _ = closed.await;
            let _ = sv_tx
                .send(SupervisorCmd::PluginDied {
                    id: id_w,
                    success: false,
                })
                .await;
        });
        Ok(Arc::new(client))
    }

    async fn handle_died(
        &mut self,
        id: PluginId,
        success: bool,
        sv_tx: mpsc::Sender<SupervisorCmd>,
    ) {
        self.tool_registry.retain(|_, owner| owner != &id);
        // Only emit PluginDown if the plugin was still in our live set.
        // HotReload removes it first, so this avoids a duplicate PluginDown event.
        let was_live = self.plugins.remove(&id).is_some();

        if was_live {
            eprintln!("[supervisor] plugin '{}' died", id.0);
            self.bus
                .emit(Event::PluginDown {
                    plugin: id.clone(),
                    reason: "process exited".into(),
                })
                .await;
        }

        let cfg = match self.configs.get(&id) {
            Some(c) => c.clone(),
            None => return,
        };

        if should_restart(&cfg.restart, success) {
            eprintln!(
                "[supervisor] restarting '{}' in 1s… (exited {})",
                id.0,
                if success { "cleanly" } else { "with failure" }
            );
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Err(e) = self.spawn_plugin(&cfg, sv_tx).await {
                eprintln!("[supervisor] restart of '{}' failed: {e}", id.0);
            }
        }
    }
}

/// Whether a died plugin should be respawned, given its restart policy and
/// whether it exited cleanly (status 0). `OnFailure` restarts on a crash but not
/// a clean shutdown — which is why the watcher must carry the exit status through
/// `PluginDied` (it was discarded before, so `OnFailure` silently never restarted).
fn force_stdio_spawn() -> bool {
    match std::env::var("APEXOS_TOOLS_SPAWN") {
        Ok(v) => matches!(v.to_ascii_lowercase().as_str(), "stdio" | "child" | "1"),
        Err(_) => false,
    }
}

fn use_unix_transport(cfg: &PluginConfig) -> bool {
    cfg.transport == PluginTransport::Unix && !force_stdio_spawn()
}

async fn connect_unix_retry(path: &str) -> anyhow::Result<tokio::net::UnixStream> {
    let mut last = None;
    for attempt in 0..20 {
        match tokio::net::UnixStream::connect(path).await {
            Ok(s) => return Ok(s),
            Err(e) => {
                last = Some(e);
                if attempt + 1 < 20 {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
            }
        }
    }
    Err(anyhow::anyhow!(
        "unix plugin socket {path}: {} (no stdio fallback)",
        last.unwrap()
    ))
}

fn should_restart(policy: &RestartPolicy, exited_success: bool) -> bool {
    match policy {
        RestartPolicy::Always => true,
        RestartPolicy::OnFailure => !exited_success,
        RestartPolicy::Never => false,
    }
}

async fn handle_session_search(
    dir: &std::path::Path,
    index: Option<&apexos_core::SessionIndex>,
    caller: u64,
    caller_is_node: bool,
    args: &serde_json::Value,
) -> Result<String, String> {
    let query = args["query"].as_str().unwrap_or("").trim();
    if query.is_empty() {
        return Err("session_search: `query` is required".into());
    }
    let target = args["session_id"].as_u64().unwrap_or(caller);
    apexos_core::transcript::target_allowed(caller, target, caller_is_node)
        .map_err(|e| e.to_string())?;
    let max = apexos_core::transcript::clamp_max(args["max"].as_u64());
    let q = query.to_string();
    let live = dir.join(format!("{target}.jsonl"));
    let archived = dir.join("archive").join(format!("{target}.jsonl"));
    let idx = index.cloned();
    let hits = tokio::task::spawn_blocking(move || {
        if let Some(idx) = idx.as_ref() {
            if idx.has_session(target) {
                return idx.search(target, &q, max);
            }
        }
        let reader = apexos_core::session_gzip::open_jsonl_or_gz(&live)
            .or_else(|_| apexos_core::session_gzip::open_jsonl_or_gz(&archived))
            .map_err(|_| format!("session {target} not found"))?;
        Ok(apexos_core::transcript::search_transcript(reader, &q, max))
    })
    .await
    .map_err(|e| format!("session_search join: {e}"))??;
    Ok(apexos_core::transcript::format_hits(target, &hits, query))
}

async fn handle_session_list(
    dir: &PathBuf,
    caller: u64,
    caller_is_node: bool,
) -> Result<String, String> {
    let mut ids: Vec<u64> = Vec::new();
    let mut rd = tokio::fs::read_dir(dir)
        .await
        .map_err(|e| format!("sessions dir: {e}"))?;
    while let Ok(Some(entry)) = rd.next_entry().await {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(id) = apexos_core::session_gzip::session_id_from_filename(name) else {
            continue;
        };
        if apexos_core::transcript::target_allowed(caller, id, caller_is_node).is_ok() {
            ids.push(id);
        }
    }
    ids.sort_unstable();
    let mut rows = Vec::new();
    for id in ids {
        let path = dir.join(format!("{id}.jsonl"));
        let (count, preview) =
            tokio::task::spawn_blocking(move || match apexos_core::session_gzip::open_jsonl_or_gz(
                &path,
            ) {
                Ok(r) => apexos_core::transcript::jsonl_count_and_preview(r, 80),
                Err(_) => (0, String::new()),
            })
            .await
            .unwrap_or((0, String::new()));
        if count == 0 {
            continue;
        }
        rows.push((id, count, preview));
    }
    Ok(apexos_core::transcript::format_list(&rows))
}

/// Convert a raw event JSON object into a concise human-readable sentence.
/// Returns None for high-frequency noise events (agent_text, tool_result, etc.)
fn format_event_line(v: &serde_json::Value) -> Option<String> {
    let t = v["type"].as_str()?;
    let line = match t {
        // Skip streaming noise
        "agent_text" | "agent_thinking" | "tool_result" | "turn_complete" => return None,

        "user_prompt" => {
            let session = v["session"].as_u64().unwrap_or(0);
            let text = v["text"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(120)
                .collect::<String>();
            format!("Session {session}: user said '{text}'")
        }
        "tool_requested" => {
            let session = v["session"].as_u64().unwrap_or(0);
            let tool = v["call"]["tool"].as_str().unwrap_or("?");
            format!("Session {session}: tool '{tool}' called")
        }
        "approval_pending" => {
            let session = v["session"].as_u64().unwrap_or(0);
            let tool = v["call"]["tool"].as_str().unwrap_or("?");
            format!("Session {session}: tool '{tool}' awaiting approval")
        }
        "user_approval" => {
            let session = v["session"].as_u64().unwrap_or(0);
            let granted = v["granted"].as_bool().unwrap_or(false);
            format!(
                "Session {session}: approval {}",
                if granted { "granted" } else { "denied" }
            )
        }
        "evolution_proposed" => {
            let kind = v["proposal"]["kind"].as_str().unwrap_or("?");
            let reason = v["proposal"]["reason"].as_str().unwrap_or("");
            format!("Evolution proposed: {kind} — '{reason}'")
        }
        "evolution_applied" => {
            let kind = v["proposal"]["kind"].as_str().unwrap_or("?");
            let reason = v["proposal"]["reason"].as_str().unwrap_or("");
            format!("Evolution applied: {kind} — '{reason}'")
        }
        "evolution_rolled_back" => {
            format!(
                "Evolution rolled back (id={})",
                v["id"].as_u64().unwrap_or(0)
            )
        }
        "plugin_up" => {
            let plugin = v["plugin"].as_str().unwrap_or("?");
            let n = v["tools"].as_array().map(|a| a.len()).unwrap_or(0);
            format!("Plugin '{plugin}' started ({n} tools)")
        }
        "plugin_down" => {
            let plugin = v["plugin"].as_str().unwrap_or("?");
            format!("Plugin '{plugin}' stopped")
        }
        "wake_triggered" => "Wake word triggered".into(),
        "spawn_agent" => {
            let parent = v["parent"].as_u64().unwrap_or(0);
            let prompt = v["prompt"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect::<String>();
            format!("Session {parent}: spawned sub-agent — '{prompt}'")
        }
        "sub_agent_started" => {
            let child = v["child"].as_u64().unwrap_or(0);
            let parent = v["parent"].as_u64().unwrap_or(0);
            format!("Sub-agent {child} started (parent: {parent})")
        }
        "sensor_reading" => {
            let node = v["node_id"].as_str().unwrap_or("?");
            let reading = &v["reading"];
            if let Some(iaq) = reading["iaq"].as_f64() {
                let temp = reading["temperature"].as_f64().unwrap_or(0.0);
                let rh = reading["humidity"].as_f64().unwrap_or(0.0);
                format!("Sensor {node}: IAQ={iaq:.0} Temp={temp:.1}°C RH={rh:.0}%")
            } else {
                format!("Sensor {node}: {reading}")
            }
        }
        "council_started" => {
            let id = v["id"].as_str().unwrap_or("?");
            let topic = v["topic"].as_str().unwrap_or("");
            format!("Council '{id}' started: topic='{topic}'")
        }
        "council_complete" => {
            let id = v["id"].as_str().unwrap_or("?");
            let synth = v["synthesis"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(100)
                .collect::<String>();
            format!("Council '{id}' complete: '{synth}'")
        }
        "agent_message" => {
            let from = v["from"].as_u64().unwrap_or(0);
            let to = v["to"].as_u64().unwrap_or(0);
            let body = v["body"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(80)
                .collect::<String>();
            format!("Agent {from} → Agent {to}: '{body}'")
        }
        // Unknown event types: show the type name so they appear in results
        other => format!("[{other}]"),
    };
    Some(line)
}

/// Wrap `s` in single quotes, escaping any embedded single quote, so it is safe
/// to interpolate into a POSIX shell command. `'` becomes `'\''` (close quote,
/// escaped literal quote, reopen quote). Prevents command injection through
/// interpolated user-supplied values (ssh password, repo url, api key).
fn shell_single_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// A safe POSIX login name to interpolate into `bootstrap_node`'s root-run remote
/// shell scripts (`/home/<user>/ApexOS-RS`) and the ssh destination: starts with a
/// letter or `_`, then only letters/digits/`_`/`-`, ≤32 chars. No shell
/// metacharacters, no `/`, no leading `-` — so it can neither inject a command
/// into `sudo -S bash -c …` nor be parsed as an ssh option. Validated, not
/// escaped: a metacharacter here is never a legitimate username.
fn is_valid_username(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A safe ssh destination host (IPv4 / bracketless IPv6 / DNS hostname): no shell
/// metacharacters and no leading `-` (which would let it be read as an ssh flag).
/// Conservative allowlist of the characters those forms actually use.
fn is_valid_host(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 255
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-' | '_'))
}

// ── mesh helpers ──────────────────────────────────────────────────────────────

/// Look up a peer's ws_url by node_id in peers.toml. Async because it reads a file.
/// Look up a peer in peers.toml, returning its ws_url and (optional) a2a token.
pub(crate) async fn find_peer(node_id: &str) -> Option<(String, Option<String>)> {
    crate::wifi_lan::lookup_peer(node_id).map(|p| (p.ws_url, p.token))
}

/// Confine any file-bearing arguments on a `cerebro` MCP tool call
/// (`ingest_file`'s `file_path`, `describe_image` / `search_vision`'s `path`)
/// to `agent_id`'s workspace root + secret denylist (`H-19`). Rewrites relative
/// paths to their canonical workspace paths so `cerebro-mcp` resolves the exact
/// vetted inode.
fn confine_cerebro_file_args(args: &mut serde_json::Value, agent_id: &str) -> Result<(), String> {
    let Some(obj) = args.as_object_mut() else {
        return Ok(());
    };
    let ws = apexos_core::agent_workspace_root(agent_id);
    let _ = std::fs::create_dir_all(&ws);
    let ws_canon = apexos_confine::canonicalize_lenient(&ws).unwrap_or_else(|| ws.clone());

    for key in ["file_path", "path"] {
        let Some(raw_str) = obj
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
        else {
            continue;
        };
        let p = std::path::Path::new(&raw_str);
        let candidate = if p.is_absolute() {
            p.to_path_buf()
        } else {
            ws_canon.join(p)
        };
        let canon = apexos_confine::confine_fs(
            &candidate,
            apexos_confine::Access::Read,
            &ws_canon,
            &[],
            apexos_confine::is_default_secret_path,
        )
        .map_err(|d| format!("cerebro {key} denied: {d:?}"))?;
        obj.insert(
            key.to_string(),
            serde_json::Value::String(canon.to_string_lossy().into_owned()),
        );
    }
    Ok(())
}

/// Like [`confine_mesh_source`] but returns the root fd + relative path so the
/// caller can `openat2` instead of `std::fs` on a checked pathname, enforcing
/// `is_default_secret_path` even inside the workspace (`H-15`).
fn confine_mesh_io(
    agent_id: &str,
    rel: &str,
) -> Result<(apexos_confine::Beneath, std::path::PathBuf), String> {
    let p = std::path::Path::new(rel);
    if p.components().any(|c| c == std::path::Component::ParentDir) {
        return Err("path traversal (..) is not allowed".to_string());
    }
    let root = apexos_core::agent_workspace_root(agent_id);
    let _ = std::fs::create_dir_all(&root);
    let root_canon = std::fs::canonicalize(&root).map_err(|e| format!("workspace: {e}"))?;
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        root_canon.join(p)
    };
    apexos_confine::confine_beneath(
        &joined,
        apexos_confine::Access::Read,
        &root_canon,
        &[],
        apexos_confine::is_default_secret_path,
    )
    .map_err(|d| match d {
        apexos_confine::Denied::Secret(_) => format!("access to {rel} is blocked (sensitive)"),
        _ => format!("{rel} escapes the workspace"),
    })
}

const MESH_FILE_SEND_CAP_BYTES: usize = 5 * 1024 * 1024;
const IMAGINE_SAVE_CAP_BYTES: usize = 64 * 1024 * 1024;

pub fn imagine_clean_token(raw: &str) -> String {
    let t = raw.trim();
    let t = if t.len() >= 2
        && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\'')))
    {
        &t[1..t.len() - 1]
    } else {
        t
    };
    t.trim().to_string()
}

pub fn imagine_infer_ext(
    dest_rel: Option<&str>,
    asset_hint: Option<&str>,
    content_type: Option<&str>,
) -> &'static str {
    for candidate in [dest_rel, asset_hint].into_iter().flatten() {
        if let Some(ext) = std::path::Path::new(candidate)
            .extension()
            .and_then(|e| e.to_str())
        {
            match ext.to_ascii_lowercase().as_str() {
                "png" => return "png",
                "jpg" | "jpeg" => return "jpg",
                "webp" => return "webp",
                "gif" => return "gif",
                "svg" => return "svg",
                "mp4" => return "mp4",
                "webm" => return "webm",
                "mov" => return "mov",
                "wav" => return "wav",
                "mp3" => return "mp3",
                "flac" => return "flac",
                "ogg" => return "ogg",
                "opus" => return "opus",
                "m4a" => return "m4a",
                "json" => return "json",
                _ => {}
            }
        }
    }
    let ct = content_type
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    match ct.as_str() {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/svg+xml" => "svg",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/quicktime" => "mov",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/flac" => "flac",
        "audio/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/mp4" => "m4a",
        "application/json" => "json",
        _ => "bin",
    }
}

pub fn imagine_default_rel_path(job_id: &str, asset_index: u32, ext: &str) -> String {
    if asset_index == 0 {
        format!("imaginarium/{job_id}.{ext}")
    } else {
        format!("imaginarium/{job_id}_{asset_index}.{ext}")
    }
}

/// Pull a finished asset from the node-local Imaginarium daemon into `workspace`
/// under strict `openat2(RESOLVE_BENEATH | RESOLVE_NO_SYMLINKS)` confinement (`U4`).
pub async fn imagine_save_to_workspace(
    workspace: &std::path::Path,
    job_id: &str,
    asset_index: u32,
    dest_rel: Option<&str>,
) -> Result<serde_json::Value, String> {
    let job_id = job_id.trim();
    let job_id = job_id.strip_prefix("library:").unwrap_or(job_id);
    if job_id.is_empty()
        || job_id.len() > 80
        || !job_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("invalid or missing 'job_id'".into());
    }
    let url = std::env::var("IMAGINARIUM_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8791".to_string());
    let token = std::env::var("IMAGINARIUM_TOKEN")
        .map(|t| imagine_clean_token(&t))
        .unwrap_or_default();
    if token.is_empty() {
        return Err(
            "IMAGINARIUM_TOKEN is not configured on this node (see docs/imaginarium.md)".into(),
        );
    }

    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .map_err(|e| format!("http client: {e}"))?;

    // Best-effort metadata probe to learn the asset's stored extension / mime.
    let mut asset_hint: Option<String> = None;
    let mut meta_mime: Option<String> = None;
    if let Ok(resp) = client
        .get(format!("{url}/v1/jobs/{job_id}"))
        .bearer_auth(&token)
        .timeout(std::time::Duration::from_secs(6))
        .send()
        .await
    {
        if resp.status().is_success() {
            if let Ok(job) = resp.json::<serde_json::Value>().await {
                if let Some(asset) = job
                    .get("assets")
                    .and_then(|a| a.as_array())
                    .and_then(|arr| arr.get(asset_index as usize))
                {
                    asset_hint = asset
                        .get("local_path")
                        .or_else(|| asset.get("filename"))
                        .or_else(|| asset.get("url"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    meta_mime = asset
                        .get("mime_type")
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                }
            }
        }
    }

    let mut content_resp = client
        .get(format!("{url}/v1/library/{job_id}/content"))
        .query(&[("i", asset_index)])
        .bearer_auth(&token)
        .send()
        .await
        .map_err(|e| format!("imaginarium unreachable: {e}"))?;
    let status = content_resp.status();
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err("imaginarium rejected token (401/403)".into());
    }
    if !status.is_success() {
        return Err(format!("library content returned HTTP {}", status.as_u16()));
    }
    if let Some(cl) = content_resp.content_length() {
        if cl > IMAGINE_SAVE_CAP_BYTES as u64 {
            return Err(format!(
                "asset exceeds {} MiB workspace pull cap",
                IMAGINE_SAVE_CAP_BYTES / (1024 * 1024)
            ));
        }
    }
    let header_ct = content_resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
        .or(meta_mime);

    let mut bytes = Vec::new();
    while let Some(chunk) = content_resp
        .chunk()
        .await
        .map_err(|e| format!("stream read: {e}"))?
    {
        if bytes.len().saturating_add(chunk.len()) > IMAGINE_SAVE_CAP_BYTES {
            return Err(format!(
                "asset exceeds {} MiB workspace pull cap",
                IMAGINE_SAVE_CAP_BYTES / (1024 * 1024)
            ));
        }
        bytes.extend_from_slice(&chunk);
    }

    let ext = imagine_infer_ext(dest_rel, asset_hint.as_deref(), header_ct.as_deref());
    let chosen_rel = match dest_rel.map(str::trim).filter(|s| !s.is_empty()) {
        Some(custom) => custom.trim_start_matches('/').to_string(),
        None => imagine_default_rel_path(job_id, asset_index, ext),
    };
    let rel_path = std::path::Path::new(&chosen_rel);
    if apexos_confine::has_traversal(rel_path) || rel_path.is_absolute() {
        return Err("destination path must be workspace-relative without '..'".into());
    }

    let _ = std::fs::create_dir_all(workspace);
    let root_canon = std::fs::canonicalize(workspace).map_err(|e| format!("workspace: {e}"))?;
    let target = root_canon.join(rel_path);
    let (beneath, confined_rel) = apexos_confine::confine_beneath(
        &target,
        apexos_confine::Access::Write,
        &root_canon,
        &[],
        apexos_confine::is_default_secret_path,
    )
    .map_err(|d| match d {
        apexos_confine::Denied::Secret(_) => "destination path is blocked (sensitive)".to_string(),
        _ => "destination path escapes the workspace".to_string(),
    })?;

    if let Some(parent) = confined_rel.parent() {
        if !parent.as_os_str().is_empty() {
            beneath
                .mkdir_all(parent)
                .map_err(|e| format!("mkdir {}: {e}", parent.display()))?;
        }
    }
    beneath
        .write(&confined_rel, &bytes, false)
        .map_err(|e| format!("write {}: {e}", confined_rel.display()))?;

    let rel_str = confined_rel.to_string_lossy().to_string();
    Ok(serde_json::json!({
        "ok": true,
        "job_id": job_id,
        "asset_index": asset_index,
        "path": rel_str,
        "bytes": bytes.len(),
        "ext": ext,
    }))
}

/// Send a workspace file to a registered peer's token-gated `/api/mesh/file`.
/// Raw bytes in the body (binary-safe), remote relative path in the `x-dest` header.
/// 5 MB cap (enforced BEFORE buffering into RAM). Confinement at BOTH ends.
async fn mesh_file_send(
    node: Option<&str>,
    agent_id: &str,
    path: &str,
    dest: Option<&str>,
) -> ToolOutput {
    let err = |m: String| ToolOutput {
        ok: false,
        content: serde_json::json!(m),
    };
    let node = match node {
        Some(n) if !n.is_empty() => n,
        _ => return err("mesh_file_send: missing 'node'".into()),
    };
    if path.is_empty() {
        return err("mesh_file_send: missing 'path'".into());
    }
    let (root, rel) = match confine_mesh_io(agent_id, path) {
        Ok(p) => p,
        Err(e) => return err(format!("mesh_file_send: {e}")),
    };
    let bytes = match root.read_max(&rel, MESH_FILE_SEND_CAP_BYTES) {
        Ok(b) => b,
        Err(e) => return err(format!("mesh_file_send: read {path}: {e}")),
    };
    let n = bytes.len();
    let filename = rel
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("file")
        .to_string();
    let remote = dest
        .filter(|d| !d.is_empty())
        .unwrap_or(&filename)
        .to_string();

    let dest = match crate::wifi_lan::lookup_peer(node) {
        Some(p) => p,
        None => {
            return err(format!(
                "mesh_file_send: peer '{node}' not found in peers.toml"
            ))
        }
    };
    let lanes = apexos_core::mesh_lanes::route(apexos_mesh_proto::MeshClass::Bulk, n).await;
    let try_http = !apexos_core::mesh_lanes::installed()
        || lanes.contains(&apexos_core::mesh_router::TransportId::WifiLan);

    let queue = |why: String, payload: Vec<u8>| {
        let log_dir = crate::courier::log_dir_env();
        let node2 = node.to_string();
        let name2 = filename.clone();
        async move {
            let queued = tokio::task::spawn_blocking(move || {
                crate::courier::queue_bytes(&log_dir, &payload, &node2, &name2)
            })
            .await
            .unwrap_or_else(|je| Err(format!("join: {je}")));
            match queued {
                Ok(entry) => ToolOutput {
                    ok: true,
                    content: serde_json::json!({
                        "status": "queued for the courier lane",
                        "outbox_id": entry.id, "node": node, "name": entry.name, "bytes": n,
                        "via": "courier",
                        "note": format!(
                            "{why}; delivery rides the next exo-workspace stick or \
                             the next WifiLan window (courier_status tracks it)"
                        ),
                    }),
                },
                Err(qe) => err(format!(
                    "mesh_file_send: {why} (courier fallback failed too: {qe})"
                )),
            }
        }
    };

    if !try_http {
        return queue("WifiLan down — Bulk refused the LAN".into(), bytes).await;
    }

    let http_base = dest
        .ws_url
        .replacen("ws://", "http://", 1)
        .replacen("wss://", "https://", 1);
    let fallback_bytes = bytes.clone();
    let mut req = reqwest::Client::new()
        .post(format!("{http_base}/api/mesh/file"))
        .header("x-dest", &remote)
        .body(bytes)
        .timeout(std::time::Duration::from_secs(30));
    if let Some(t) = dest.token.as_deref() {
        req = req.bearer_auth(t);
    }
    match req.send().await {
        Ok(r) => {
            let status = r.status();
            let v = r.json::<serde_json::Value>().await.ok();
            let ok =
                status.is_success() && v.as_ref().and_then(|b| b["ok"].as_bool()) == Some(true);
            if ok {
                ToolOutput {
                    ok: true,
                    content: serde_json::json!({
                        "status": "sent", "node": node, "bytes": n, "remote_path": remote,
                        "via": "wifi-lan",
                    }),
                }
            } else {
                let detail = v.as_ref().and_then(|b| b["error"].as_str()).unwrap_or(
                    if dest.token.is_none() {
                        "no token stored for peer"
                    } else {
                        "delivery failed"
                    },
                );
                queue(format!("{detail} (status {status})"), fallback_bytes).await
            }
        }
        Err(e) => queue(e.to_string(), fallback_bytes).await,
    }
}

/// `courier_queue(node, path)`: put one workspace file on the Tier-4 courier
/// lane (ApexNET P2 — `docs/apexnet.md` §7). Confined source via `Beneath`
/// (`openat2`), spooled content-addressed into `<log_dir>/courier_spool/<root>`
/// at queue time so post-queue workspace symlink swaps cannot exfiltrate host secrets.
async fn courier_queue(node: Option<&str>, agent_id: &str, path: &str) -> ToolOutput {
    let err = |m: String| ToolOutput {
        ok: false,
        content: serde_json::json!(m),
    };
    let node = match node {
        Some(n) if !n.is_empty() => n.to_string(),
        _ => return err("courier_queue: missing 'node' (the destination node_id)".into()),
    };
    if path.is_empty() {
        return err("courier_queue: missing 'path'".into());
    }
    let (root_fd, rel) = match confine_mesh_io(agent_id, path) {
        Ok(p) => p,
        Err(e) => return err(format!("courier_queue: {e}")),
    };
    let name = rel
        .file_name()
        .and_then(|f| f.to_str())
        .unwrap_or("file")
        .to_string();
    // Resolve the destination against the peer registry at QUEUE time (field
    // note 08-07): "apex2" → "ApexOS-2" so the gossip announce actually fires.
    // Ambiguity errors with the candidates; a truly-unknown dest still queues
    // (a courier can reach nodes the LAN can't) — loudly.
    let peers = crate::courier::peers_list();
    let (node, resolved_note, registered) = match crate::courier::resolve_dest(&node, &peers) {
        crate::courier::DestResolution::Exact(id) => (id, None, true),
        crate::courier::DestResolution::Resolved(id) => {
            let note = format!("resolved \"{node}\" → registered peer \"{id}\"");
            (id, Some(note), true)
        }
        crate::courier::DestResolution::Ambiguous(c) => {
            return err(format!(
                "courier_queue: \"{node}\" matches several peers — pick one of: {}",
                c.join(", ")
            ));
        }
        crate::courier::DestResolution::Unknown => (node, None, false),
    };

    let log_dir = crate::courier::log_dir_env();
    let (node_c, name_c) = (node.clone(), name.clone());
    let queued = tokio::task::spawn_blocking(move || {
        crate::courier::queue_artifact_beneath(&log_dir, &root_fd, &rel, &node_c, &name_c)
    })
    .await
    .unwrap_or_else(|e| Err(format!("join: {e}")));
    let entry = match queued {
        Ok(e) => e,
        Err(e) => return err(format!("courier_queue: {e}")),
    };

    // A stick already in the port? Drain aboard now (first mounted, sorted).
    let mut status = "queued — waiting for the next exo-workspace stick".to_string();
    if let Some(label) = crate::courier::mounted_sticks().first().cloned() {
        let lbl = label.clone();
        let outcome =
            tokio::task::spawn_blocking(move || crate::courier::process_plug_env(&lbl)).await;
        if let Ok(outcome) = outcome {
            if outcome.report.loaded.iter().any(|(n, _)| n == &entry.name) {
                status = format!("loaded onto {label} — carry it to {node} when ready");
            }
            let node_id = apexos_core::node_id();
            let fails = crate::courier::dispatch_gossip(&node_id, outcome.gossip).await;
            for f in fails {
                eprintln!("[courier] gossip: {f}");
            }
        }
    }
    let mut content = serde_json::json!({
        "queued": true, "id": entry.id, "name": entry.name, "dest": entry.dest,
        "bytes": entry.len, "root": entry.root, "status": status,
        "announce": if registered {
            "gossip to dest over mesh when loaded".to_string()
        } else {
            format!(
                "\"{}\" is not a registered peer — the stick ledger is the only signal \
                 (registered: {}). If that's a typo, courier_cancel {} and re-queue.",
                entry.dest,
                if peers.is_empty() { "none".to_string() } else { peers.join(", ") },
                entry.id
            )
        },
    });
    if let Some(note) = resolved_note {
        content["resolved"] = serde_json::json!(note);
    }
    ToolOutput { ok: true, content }
}

/// `courier_cancel(id)`: withdraw an undelivered artifact from the outbox.
/// Honest physics: a copy already aboard a stick still travels — cancel only
/// stops future loads.
async fn courier_cancel(id: Option<u64>) -> ToolOutput {
    let err = |m: String| ToolOutput {
        ok: false,
        content: serde_json::json!(m),
    };
    let Some(id) = id else {
        return err("courier_cancel: missing 'id' (see courier_status for outbox ids)".into());
    };
    let log_dir = crate::courier::log_dir_env();
    let result = tokio::task::spawn_blocking(move || crate::courier::outbox_cancel(&log_dir, id))
        .await
        .unwrap_or_else(|e| Err(format!("join: {e}")));
    match result {
        Ok((entry, caveat)) => {
            let mut v = serde_json::json!({
                "cancelled": true, "id": entry.id, "name": entry.name, "dest": entry.dest,
            });
            if let Some(c) = caveat {
                v["note"] = serde_json::json!(c);
            }
            ToolOutput {
                ok: true,
                content: v,
            }
        }
        Err(e) => err(format!("courier_cancel: {e}")),
    }
}

/// `courier_status()`: outbox + heard ledger + PSK presence + mounted sticks.
async fn courier_status() -> ToolOutput {
    let log_dir = crate::courier::log_dir_env();
    let psk_present = crate::courier::load_psk_env().is_some();
    let node_id = apexos_core::node_id();
    let mut v = tokio::task::spawn_blocking(move || {
        crate::courier::status_json(&log_dir, psk_present, &node_id)
    })
    .await
    .unwrap_or_else(|e| serde_json::json!({ "error": format!("join: {e}") }));
    v["mounted_sticks"] = serde_json::json!(crate::courier::mounted_sticks());
    ToolOutput {
        ok: true,
        content: v,
    }
}

/// Cap on a federated memory's content (chars). A memory is distilled knowledge,
/// not a blob — oversized content is rejected, never silently truncated.
const MESH_MEMORY_MAX_CHARS: usize = 60_000;

/// `mesh_memory_send(node, memory_id, note?)`: read one of the caller's own
/// memories and relay it to a peer's Cerebro (colony-federation Slice 1).
/// `extra_tags` ride with the memory's own tags (the dream-digest pusher marks
/// its items `dream-digest`); the agent-facing virtual tool passes none.
/// Pub: the agentd dream-digest task (Slice 3) reuses this exact sender.
pub async fn mesh_memory_send(
    proxy: &ToolProxy,
    node: Option<&str>,
    agent_id: &str,
    memory_id: &str,
    note: Option<&str>,
    extra_tags: &[String],
) -> ToolOutput {
    let err = |m: String| ToolOutput {
        ok: false,
        content: serde_json::json!(m),
    };
    let node = match node {
        Some(n) if !n.is_empty() => n,
        _ => return err("mesh_memory_send: missing 'node'".into()),
    };
    if memory_id.is_empty() {
        return err("mesh_memory_send: missing 'memory_id'".into());
    }

    // Scope-checked read from the caller's OWN memory space (agent_id is the
    // system-stamped caller identity, not model-supplied).
    let mem = match proxy
        .call(
            "get_memory",
            serde_json::json!({ "memory_id": memory_id, "agent_id": agent_id }),
        )
        .await
    {
        Ok(out) if out.ok => match crate::mcp::tool_output_json(&out.content) {
            Some(v) => v,
            None => return err("mesh_memory_send: unparseable get_memory result".into()),
        },
        Ok(out) => return err(format!("mesh_memory_send: get_memory: {}", out.content)),
        Err(e) => return err(format!("mesh_memory_send: get_memory: {e}")),
    };
    let content = mem["content"].as_str().unwrap_or("");
    if content.trim().is_empty() {
        return err(format!(
            "mesh_memory_send: memory {memory_id} has no content"
        ));
    }
    if content.chars().count() > MESH_MEMORY_MAX_CHARS {
        return err(format!(
            "mesh_memory_send: memory {memory_id} exceeds the {MESH_MEMORY_MAX_CHARS}-char relay cap"
        ));
    }

    let mut tags: Vec<String> = mem["tags"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|t| t.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    tags.extend(extra_tags.iter().cloned());
    let body = serde_json::json!({
        "from":             apexos_core::node_id(),
        "origin_memory_id": memory_id,
        "note":             note,
        "memory": {
            "content":     content,
            "memory_type": mem["type"].as_str().or(mem["memory_type"].as_str()),
            "tags":        tags,
            "salience":    mem["salience"].clone(),
        },
    });

    let (ws_url, token) = match find_peer(node).await {
        Some(p) => p,
        None => {
            return err(format!(
                "mesh_memory_send: peer '{node}' not found in peers.toml"
            ))
        }
    };
    let http_base = ws_url
        .replacen("ws://", "http://", 1)
        .replacen("wss://", "https://", 1);
    let mut req = reqwest::Client::new()
        .post(format!("{http_base}/api/mesh/memory"))
        .json(&body)
        .timeout(std::time::Duration::from_secs(30));
    if let Some(t) = token.as_deref() {
        req = req.bearer_auth(t);
    }
    match req.send().await {
        Ok(r) => {
            let status = r.status();
            let v = r.json::<serde_json::Value>().await.ok();
            let ok =
                status.is_success() && v.as_ref().and_then(|b| b["ok"].as_bool()) == Some(true);
            if ok {
                ToolOutput {
                    ok: true,
                    content: serde_json::json!({
                        "status":         "shared",
                        "node":           node,
                        "peer_memory_id": v.as_ref().and_then(|b| b["memory_id"].as_str()).unwrap_or(""),
                    }),
                }
            } else {
                let detail =
                    v.as_ref()
                        .and_then(|b| b["error"].as_str())
                        .unwrap_or(if token.is_none() {
                            "no token stored for peer"
                        } else {
                            "delivery failed"
                        });
                err(format!("mesh_memory_send: {detail} (status {status})"))
            }
        }
        Err(e) => err(format!("mesh_memory_send: {e}")),
    }
}

/// All peer node_ids in peers.toml (for an all-peers capability sweep).
pub async fn list_peer_ids() -> Vec<String> {
    #[derive(serde::Deserialize)]
    struct PeersFile {
        #[serde(default)]
        peer: Vec<PeerEntry>,
    }
    #[derive(serde::Deserialize)]
    struct PeerEntry {
        node_id: String,
    }
    let path = std::env::var("PEERS_TOML").unwrap_or_else(|_| "/etc/agentd/peers.toml".into());
    tokio::fs::read_to_string(&path)
        .await
        .ok()
        .and_then(|raw| toml::from_str::<PeersFile>(&raw).ok())
        .map(|f| f.peer.into_iter().map(|p| p.node_id).collect())
        .unwrap_or_default()
}

/// Fetch one peer's `GET /api/capabilities` (token-gated). Never errors hard — a
/// failure becomes `{node, error}` so an all-peers sweep returns partial results.
async fn fetch_peer_capabilities(node: &str) -> serde_json::Value {
    let (ws_url, token) = match find_peer(node).await {
        Some(p) => p,
        None => return serde_json::json!({ "node": node, "error": "not in peers.toml" }),
    };
    let http_base = ws_url
        .replacen("ws://", "http://", 1)
        .replacen("wss://", "https://", 1);
    let mut req = reqwest::Client::new()
        .get(format!("{http_base}/api/capabilities"))
        .timeout(std::time::Duration::from_secs(10));
    if let Some(t) = token.as_deref() {
        req = req.bearer_auth(t);
    }
    match req.send().await {
        Ok(r) if r.status().is_success() => r.json::<serde_json::Value>().await.unwrap_or_else(
            |_| serde_json::json!({ "node": node, "error": "unparseable response" }),
        ),
        Ok(r) => serde_json::json!({ "node": node, "error": format!("status {}", r.status()) }),
        Err(e) => serde_json::json!({ "node": node, "error": e.to_string() }),
    }
}

/// Render a procedure's origin track record (`metadata.outcomes`) as note
/// context for the receiving agent — evidence about where the skill came from,
/// never imported as stats (fitness is re-earned per node). Pure.
fn track_record_note(outcomes: &serde_json::Value, user_note: Option<&str>) -> Option<String> {
    let s = outcomes["successes"].as_u64().unwrap_or(0);
    let f = outcomes["failures"].as_u64().unwrap_or(0);
    let record = (s + f > 0).then(|| format!("origin track record: {s} win(s) / {f} loss(es)"));
    match (user_note.map(str::trim).filter(|n| !n.is_empty()), record) {
        (Some(n), Some(r)) => Some(format!("{n} · {r}")),
        (Some(n), None) => Some(n.to_string()),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

/// `mesh_procedure_send(node, procedure_id, note?)`: replicate one of the
/// caller's own procedures to a peer (colony-federation Slice 4). Thin
/// procedure-aware wrapper over the Slice-1 relay: validates the memory is
/// procedural and attaches the origin track record to the note. The receiver's
/// import path drops sender salience for procedures + starts an empty outcomes
/// ledger — the skill re-earns its trust on the new embodiment.
async fn mesh_procedure_send(
    proxy: &ToolProxy,
    node: Option<&str>,
    agent_id: &str,
    procedure_id: &str,
    note: Option<&str>,
) -> ToolOutput {
    let err = |m: String| ToolOutput {
        ok: false,
        content: serde_json::json!(m),
    };
    if procedure_id.is_empty() {
        return err("mesh_procedure_send: missing 'procedure_id'".into());
    }
    // Scope-checked read — also the type gate + the track-record source.
    let mem = match proxy
        .call(
            "get_memory",
            serde_json::json!({ "memory_id": procedure_id, "agent_id": agent_id }),
        )
        .await
    {
        Ok(out) if out.ok => match crate::mcp::tool_output_json(&out.content) {
            Some(v) => v,
            None => return err("mesh_procedure_send: unparseable get_memory result".into()),
        },
        Ok(out) => return err(format!("mesh_procedure_send: get_memory: {}", out.content)),
        Err(e) => return err(format!("mesh_procedure_send: get_memory: {e}")),
    };
    let mtype = mem["memory_type"]
        .as_str()
        .or(mem["type"].as_str())
        .unwrap_or("");
    if mtype != "procedural" {
        return err(format!(
            "mesh_procedure_send: {procedure_id} is '{mtype}', not a procedure — \
             use mesh_memory_send for other memory types"
        ));
    }
    let full_note = track_record_note(&mem["metadata"]["outcomes"], note);
    mesh_memory_send(
        proxy,
        node,
        agent_id,
        procedure_id,
        full_note.as_deref(),
        &[],
    )
    .await
}

/// Query one peer's shared-visibility memories via its token-gated
/// `POST /api/mesh/recall`. Never errors hard — a failure becomes
/// `{node, error}` so an all-peers sweep returns partial results.
async fn fetch_peer_recall(node: &str, query: &str, limit: Option<u64>) -> serde_json::Value {
    let (ws_url, token) = match find_peer(node).await {
        Some(p) => p,
        None => return serde_json::json!({ "node": node, "error": "not in peers.toml" }),
    };
    let http_base = ws_url
        .replacen("ws://", "http://", 1)
        .replacen("wss://", "https://", 1);
    let mut req = reqwest::Client::new()
        .post(format!("{http_base}/api/mesh/recall"))
        .json(&serde_json::json!({
            "from":  apexos_core::node_id(),
            "query": query,
            "limit": limit,
        }))
        .timeout(std::time::Duration::from_secs(15));
    if let Some(t) = token.as_deref() {
        req = req.bearer_auth(t);
    }
    match req.send().await {
        Ok(r) if r.status().is_success() => {
            let v = r
                .json::<serde_json::Value>()
                .await
                .unwrap_or_else(|_| serde_json::json!({ "error": "unparseable response" }));
            if v["ok"].as_bool() == Some(true) {
                serde_json::json!({ "node": node, "count": v["count"], "hits": v["hits"] })
            } else {
                serde_json::json!({ "node": node, "error": v["error"] })
            }
        }
        Ok(r) => serde_json::json!({ "node": node, "error": format!("status {}", r.status()) }),
        Err(e) => serde_json::json!({ "node": node, "error": e.to_string() }),
    }
}

/// `mesh_recall(query, node?, limit?)`: federated recall over peers'
/// shared-visibility memories (colony-federation Slice 2). Results stay
/// GROUPED per peer — scores from different stores/embedders aren't
/// comparable, so no cross-peer rank merge is pretended.
async fn mesh_recall(node: Option<&str>, query: &str, limit: Option<u64>) -> ToolOutput {
    if query.trim().is_empty() {
        return ToolOutput {
            ok: false,
            content: serde_json::json!("mesh_recall: missing 'query'"),
        };
    }
    match node {
        Some(n) if !n.is_empty() => ToolOutput {
            ok: true,
            content: fetch_peer_recall(n, query, limit).await,
        },
        _ => {
            let mut out = Vec::new();
            for id in list_peer_ids().await {
                out.push(fetch_peer_recall(&id, query, limit).await);
            }
            ToolOutput {
                ok: true,
                content: serde_json::json!(out),
            }
        }
    }
}

/// `mesh_capabilities(node?)`: one peer's capabilities, or an array over all peers.
async fn mesh_capabilities(node: Option<&str>) -> ToolOutput {
    match node {
        Some(n) if !n.is_empty() => ToolOutput {
            ok: true,
            content: fetch_peer_capabilities(n).await,
        },
        _ => {
            let mut out = Vec::new();
            for id in list_peer_ids().await {
                out.push(fetch_peer_capabilities(&id).await);
            }
            ToolOutput {
                ok: true,
                content: serde_json::json!(out),
            }
        }
    }
}

// ── cross-node agent_spawn: blocking remote sub-agent (colony-mesh keystone) ─────

/// Per-peer circuit breaker for cross-node spawn: after `BREAKER_TRIP` consecutive
/// failures a peer is "open" (short-circuited) for `BREAKER_COOLDOWN`, so repeated
/// calls to a dead/slow peer fail fast instead of each waiting the full timeout.
struct Breaker {
    consecutive_failures: u32,
    open_until: Option<std::time::Instant>,
}
const BREAKER_TRIP: u32 = 3;
const BREAKER_COOLDOWN: std::time::Duration = std::time::Duration::from_secs(60);

fn breakers() -> &'static std::sync::Mutex<std::collections::HashMap<String, Breaker>> {
    static B: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, Breaker>>> =
        std::sync::OnceLock::new();
    B.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Is the peer's breaker currently open (within its cooldown)?
fn breaker_open(node: &str, now: std::time::Instant) -> bool {
    let map = breakers().lock().unwrap_or_else(|e| e.into_inner());
    map.get(node)
        .and_then(|b| b.open_until)
        .map(|t| t > now)
        .unwrap_or(false)
}

/// Record a spawn outcome: success resets the breaker; the `BREAKER_TRIP`-th
/// consecutive failure opens it for `BREAKER_COOLDOWN`.
fn breaker_record(node: &str, ok: bool, now: std::time::Instant) {
    let mut map = breakers().lock().unwrap_or_else(|e| e.into_inner());
    let b = map.entry(node.to_string()).or_insert(Breaker {
        consecutive_failures: 0,
        open_until: None,
    });
    if ok {
        b.consecutive_failures = 0;
        b.open_until = None;
    } else {
        b.consecutive_failures += 1;
        if b.consecutive_failures >= BREAKER_TRIP {
            b.open_until = Some(now + BREAKER_COOLDOWN);
            b.consecutive_failures = 0;
        }
    }
}

/// Blocking cross-node spawn: run `prompt` as a sub-agent on `node` and return its
/// output. Bounded by the peer's own `timeout_s` plus HTTP slack; a per-peer circuit
/// breaker fails fast when a peer is repeatedly unreachable. `x-mesh-hops` is
/// the caller's inbound depth plus one (finding 13).
async fn mesh_agent_spawn(
    node: &str,
    prompt: &str,
    system: Option<&str>,
    timeout_s: u64,
    inbound_hops: u32,
) -> ToolOutput {
    let err = |m: String| ToolOutput {
        ok: false,
        content: serde_json::json!(m),
    };
    let now = std::time::Instant::now();
    if breaker_open(node, now) {
        return err(format!(
            "agent_spawn: peer '{node}' circuit open (recent failures) — retry shortly"
        ));
    }
    let (ws_url, token) = match find_peer(node).await {
        Some(p) => p,
        None => {
            return err(format!(
                "agent_spawn: peer '{node}' not found in peers.toml"
            ))
        }
    };
    let hops = match apexos_core::next_mesh_hops(inbound_hops) {
        Ok(n) => n,
        Err(_) => {
            return err("agent_spawn: mesh hop limit reached (loop guard)".into());
        }
    };
    let http_base = ws_url
        .replacen("ws://", "http://", 1)
        .replacen("wss://", "https://", 1);
    let mut body = serde_json::json!({ "prompt": prompt, "timeout_s": timeout_s });
    if let Some(s) = system {
        body["system"] = serde_json::json!(s);
    }
    let mut req = reqwest::Client::new()
        .post(format!("{http_base}/api/spawn"))
        .header("x-mesh-hops", hops.to_string())
        .json(&body)
        .timeout(std::time::Duration::from_secs(timeout_s + 20));
    if let Some(t) = token.as_deref() {
        req = req.bearer_auth(t);
    }
    match req.send().await {
        Ok(r) => {
            let status = r.status();
            let v = r.json::<serde_json::Value>().await.ok();
            let ok =
                status.is_success() && v.as_ref().and_then(|b| b["ok"].as_bool()) == Some(true);
            breaker_record(node, ok, std::time::Instant::now());
            if ok {
                let out = v.as_ref().and_then(|b| b["output"].as_str()).unwrap_or("");
                ToolOutput {
                    ok: true,
                    content: serde_json::json!({ "node": node, "output": out }),
                }
            } else {
                let detail =
                    v.as_ref()
                        .and_then(|b| b["error"].as_str())
                        .unwrap_or(if token.is_none() {
                            "no token stored for peer"
                        } else {
                            "spawn failed"
                        });
                err(format!("agent_spawn: {detail} (status {status})"))
            }
        }
        Err(e) => {
            breaker_record(node, false, std::time::Instant::now());
            err(format!("agent_spawn: {e}"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::Ordering;

    #[test]
    fn approval_take_requires_session_and_nonce() {
        let call = ToolCall {
            id: ActionId(7),
            tool: "run_command".into(),
            args: serde_json::json!({}),
            needs_approval: true,
        };
        let mut map = HashMap::new();
        map.insert(
            ActionId(7),
            PendingApproval {
                session: SessionId(1),
                call,
                nonce: 99,
            },
        );
        assert!(
            take_matching_approval(&mut map, SessionId(2), ActionId(7), 99).is_none(),
            "wrong session must not consume"
        );
        assert!(map.contains_key(&ActionId(7)));
        assert!(
            take_matching_approval(&mut map, SessionId(1), ActionId(7), 0).is_none(),
            "zero nonce must not consume"
        );
        assert!(
            take_matching_approval(&mut map, SessionId(1), ActionId(7), 1).is_none(),
            "wrong nonce must not consume"
        );
        assert!(map.contains_key(&ActionId(7)));
        let taken = take_matching_approval(&mut map, SessionId(1), ActionId(7), 99).unwrap();
        assert_eq!(taken.nonce, 99);
        assert!(map.is_empty());
    }

    #[test]
    fn approval_purge_is_session_scoped() {
        let mk = |id, session, nonce| PendingApproval {
            session: SessionId(session),
            call: ToolCall {
                id: ActionId(id),
                tool: "run_command".into(),
                args: serde_json::json!({}),
                needs_approval: true,
            },
            nonce,
        };
        let mut map = HashMap::new();
        map.insert(ActionId(1), mk(1, 10, 1));
        map.insert(ActionId(2), mk(2, 11, 2));
        purge_session_approvals(&mut map, SessionId(10));
        assert!(!map.contains_key(&ActionId(1)));
        assert!(map.contains_key(&ActionId(2)));
    }

    #[test]
    fn spawn_provenance_stamps_mint_calls_only() {
        // Mint call, no tags → array created with the provenance tag.
        let mut args = serde_json::json!({ "content": "found the fix" });
        stamp_spawn_provenance(&mut args, "remember");
        assert_eq!(args["tags"], serde_json::json!(["spawn-derived"]));

        // Existing array → appended, never double-stamped.
        let mut args = serde_json::json!({ "content": "x", "tags": ["deploy", "spawn-derived"] });
        stamp_spawn_provenance(&mut args, "store_procedure");
        assert_eq!(args["tags"], serde_json::json!(["deploy", "spawn-derived"]));

        // Schema-sanctioned bare-string tag → coerced to array + appended.
        let mut args = serde_json::json!({ "content": "x", "tags": "deploy" });
        stamp_spawn_provenance(&mut args, "remember");
        assert_eq!(args["tags"], serde_json::json!(["deploy", "spawn-derived"]));

        // Non-mint tools untouched: update_memory tags are replacement semantics,
        // and reads have nothing to stamp.
        let mut args = serde_json::json!({ "memory_id": "m1", "tags": ["a"] });
        stamp_spawn_provenance(&mut args, "update_memory");
        assert_eq!(args["tags"], serde_json::json!(["a"]));
        let mut args = serde_json::json!({ "query": "q" });
        stamp_spawn_provenance(&mut args, "recall");
        assert!(args["tags"].is_null());
    }

    #[test]
    fn spawn_session_range_is_the_top_half() {
        assert!(!apexos_core::is_spawn_session(0));
        assert!(!apexos_core::is_spawn_session(
            apexos_core::SPAWN_SESSION_BASE - 1
        ));
        assert!(apexos_core::is_spawn_session(
            apexos_core::SPAWN_SESSION_BASE
        ));
        assert!(apexos_core::is_spawn_session(u64::MAX));
    }

    #[test]
    fn spawn_system_subtracts_by_default_inherits_only_on_request() {
        // Default: the minimal task charter, ephemerality stated, orientation
        // subtracted — NOT the parental soul (H6).
        let sys = resolve_spawn_system(None, false, "APEX").unwrap();
        assert!(sys.contains("task-scoped sub-agent spawned by APEX"));
        assert!(sys.contains("ephemeral by design"));
        assert!(sys.contains("Skip orientation"));

        // Explicit system always wins, even with inherit_soul set.
        let sys = resolve_spawn_system(Some("custom charter".into()), true, "APEX");
        assert_eq!(sys.as_deref(), Some("custom charter"));

        // Deliberate inheritance: None → downstream with_system(None) shares
        // the executing node's full soul (the pre-H6 behaviour, now opt-in).
        assert_eq!(resolve_spawn_system(None, true, "APEX"), None);
    }

    #[test]
    fn track_record_note_composes_context() {
        // With a ledger: the record renders; a user note leads.
        let outcomes = serde_json::json!({ "successes": 5, "failures": 1 });
        assert_eq!(
            track_record_note(&outcomes, Some("gpio reset dance")).unwrap(),
            "gpio reset dance · origin track record: 5 win(s) / 1 loss(es)"
        );
        assert_eq!(
            track_record_note(&outcomes, None).unwrap(),
            "origin track record: 5 win(s) / 1 loss(es)"
        );
        // Untested procedure (empty/no ledger): only the user note, or nothing.
        assert_eq!(
            track_record_note(&serde_json::json!({}), Some("new skill")).unwrap(),
            "new skill"
        );
        assert!(track_record_note(&serde_json::json!(null), None).is_none());
    }

    #[test]
    fn circuit_breaker_trips_after_3_failures_and_resets_on_success() {
        let node = "test-breaker-node-xyz"; // unique key in the global map
        let t0 = std::time::Instant::now();
        assert!(!breaker_open(node, t0), "starts closed");
        // Two failures: still closed (trip is the 3rd).
        breaker_record(node, false, t0);
        breaker_record(node, false, t0);
        assert!(!breaker_open(node, t0), "2 failures < trip");
        // Third consecutive failure opens the breaker for the cooldown.
        breaker_record(node, false, t0);
        assert!(
            breaker_open(node, t0 + std::time::Duration::from_secs(30)),
            "open within cooldown"
        );
        assert!(
            !breaker_open(node, t0 + std::time::Duration::from_secs(61)),
            "closed after cooldown"
        );
        // A success clears it.
        let t1 = t0 + std::time::Duration::from_secs(5);
        breaker_record(node, false, t1);
        breaker_record(node, false, t1);
        breaker_record(node, true, t1);
        assert!(!breaker_open(node, t1), "success resets the failure streak");
    }

    #[test]
    fn mesh_source_rejects_traversal() {
        // The `..` guard short-circuits before any workspace canonicalize, so this
        // is testable without a real workspace on disk.
        let e = confine_mesh_io("APEX", "../../etc/passwd").unwrap_err();
        assert!(e.contains("traversal"), "got: {e}");
        let e = confine_mesh_io("APEX", "notes/../../x").unwrap_err();
        assert!(e.contains("traversal"), "got: {e}");
    }

    #[test]
    fn should_restart_honors_each_policy() {
        // Always: restart regardless of how it exited.
        assert!(should_restart(&RestartPolicy::Always, true));
        assert!(should_restart(&RestartPolicy::Always, false));
        // OnFailure: restart only on a non-clean exit (the bug — it used to never
        // restart because the exit status was discarded).
        assert!(!should_restart(&RestartPolicy::OnFailure, true));
        assert!(should_restart(&RestartPolicy::OnFailure, false));
        // Never: never restart.
        assert!(!should_restart(&RestartPolicy::Never, true));
        assert!(!should_restart(&RestartPolicy::Never, false));
    }

    // Serialize the tests that mutate the process-global NEXT_EVOLUTION_ID — Rust
    // runs tests in parallel, and an interleaved fetch_add/fetch_max would break
    // the monotonic-by-one assertion below.
    static EVO_ID_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn evolution_ids_are_distinct_across_proposals() {
        let _g = EVO_ID_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Two evolutions in the same process must receive distinct ids, even
        // though the per-turn ActionId (call.id) resets each turn.
        let a = EvolutionId(NEXT_EVOLUTION_ID.fetch_add(1, Ordering::Relaxed));
        let b = EvolutionId(NEXT_EVOLUTION_ID.fetch_add(1, Ordering::Relaxed));
        assert_ne!(a.0, b.0, "successive evolutions must not collide");
        assert_eq!(b.0, a.0 + 1, "ids must be monotonic");
    }

    #[test]
    fn seed_evolution_id_advances_but_never_rewinds() {
        let _g = EVO_ID_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Cold-start restore seeds the counter past the max restored id so a fresh
        // evolution can't reuse an id and alias a restored undo snapshot.
        seed_evolution_id(100_000);
        assert!(NEXT_EVOLUTION_ID.load(Ordering::Relaxed) >= 100_000);
        let next = NEXT_EVOLUTION_ID.fetch_add(1, Ordering::Relaxed); // >= 100_000
                                                                      // A lower seed (an older/smaller max) must NOT rewind the counter — fetch_max
                                                                      // floor — so subsequently allocated ids stay strictly ahead.
        seed_evolution_id(5);
        assert!(
            NEXT_EVOLUTION_ID.load(Ordering::Relaxed) > next,
            "seed must never rewind the counter"
        );
    }

    #[test]
    fn stamp_agent_id_overrides_forges_and_coerces() {
        // Overrides whatever the model supplied (anti-spoof / anti-typo).
        let mut a = serde_json::json!({ "query": "x", "agent_id": "SOMEONE_ELSE" });
        stamp_agent_id(&mut a, "APEX");
        assert_eq!(a["agent_id"], "APEX");
        assert_eq!(a["query"], "x"); // other args untouched

        // Adds it when the model omitted it.
        let mut b = serde_json::json!({ "query": "x" });
        stamp_agent_id(&mut b, "APEX");
        assert_eq!(b["agent_id"], "APEX");

        // Coerces a non-object (null) args into an object carrying the stamp.
        let mut c = serde_json::Value::Null;
        stamp_agent_id(&mut c, "LUMA");
        assert_eq!(c["agent_id"], "LUMA");
    }

    #[test]
    fn stamp_agent_id_overwrites_caller_aliases_only_when_present() {
        // SA-5: set_agent_id / from_agent_id used to ride through unstamped.
        let mut forged = serde_json::json!({
            "memory_id": "mem_x",
            "agent_id": "GUEST",
            "set_agent_id": "APEX",
            "from_agent_id": "APEX",
            "to_agent_id": "LUMA",
            "target_agent_id": "LUMA",
        });
        stamp_agent_id(&mut forged, "GUEST");
        assert_eq!(forged["agent_id"], "GUEST");
        assert_eq!(forged["set_agent_id"], "GUEST");
        assert_eq!(forged["from_agent_id"], "GUEST");
        // Cross-agent destinations are NOT caller identity — leave them.
        assert_eq!(forged["to_agent_id"], "LUMA");
        assert_eq!(forged["target_agent_id"], "LUMA");

        // Absent aliases stay absent (don't inject set_agent_id onto every call).
        let mut plain = serde_json::json!({ "query": "x" });
        stamp_agent_id(&mut plain, "APEX");
        assert_eq!(plain["agent_id"], "APEX");
        assert!(plain.get("set_agent_id").is_none());
        assert!(plain.get("from_agent_id").is_none());
    }

    #[test]
    fn stamp_workspace_overrides_model_supplied_root() {
        // Anti-spoof: a model can't widen its confinement by injecting __workspace.
        let mut a = serde_json::json!({ "path": "notes.txt", "__workspace": "/" });
        stamp_workspace(&mut a, "/var/lib/agentd/workspace/workspaces/LUMA");
        assert_eq!(
            a["__workspace"],
            "/var/lib/agentd/workspace/workspaces/LUMA"
        );
        assert_eq!(a["path"], "notes.txt"); // other args untouched

        // Adds it when absent; coerces a non-object args into one carrying it.
        let mut b = serde_json::Value::Null;
        stamp_workspace(&mut b, "/var/lib/agentd/workspace");
        assert_eq!(b["__workspace"], "/var/lib/agentd/workspace");
    }

    #[test]
    fn shell_single_quote_escapes_injection() {
        // Normal input is just wrapped in quotes.
        assert_eq!(
            shell_single_quote("https://x/repo.git"),
            "'https://x/repo.git'"
        );
        // Embedded single quote is neutralized: '\'' closes/reopens the quote.
        assert_eq!(shell_single_quote("a'; rm -rf / #"), "'a'\\''; rm -rf / #'");
        // Shell metacharacters stay inert because they remain inside the quotes.
        let q = shell_single_quote("$(touch /tmp/pwned)");
        assert_eq!(q, "'$(touch /tmp/pwned)'");
    }

    #[test]
    fn bootstrap_node_rejects_injection_in_user_and_host() {
        // Legitimate values pass.
        assert!(is_valid_username("apexos"));
        assert!(is_valid_username("pi"));
        assert!(is_valid_username("apex_node-1"));
        assert!(is_valid_host("192.168.0.158"));
        assert!(is_valid_host("fe80::1"));
        assert!(is_valid_host("node.local"));

        // ssh_user injection into the root-run `sudo -S bash -c …` script — the
        // real hole the original finding missed — is rejected.
        assert!(!is_valid_username("x; rm -rf / #"));
        assert!(!is_valid_username("a$(touch /tmp/p)"));
        assert!(!is_valid_username("a`id`"));
        assert!(!is_valid_username("../etc")); // no '/'
        assert!(!is_valid_username("-oProxyCommand=x")); // no leading '-'
        assert!(!is_valid_username("")); // empty
        assert!(!is_valid_username("9pi")); // must start alpha/_

        // ssh destination metacharacters / option-injection are rejected.
        assert!(!is_valid_host("-oProxyCommand=touch /tmp/x"));
        assert!(!is_valid_host("1.2.3.4; reboot"));
        assert!(!is_valid_host("$(id)"));
        assert!(!is_valid_host(""));
    }

    #[test]
    fn mint_approval_nonce_is_strictly_53_bit_js_safe() {
        for _ in 0..1024 {
            let n = mint_approval_nonce();
            assert!(n > 0 && n <= JS_SAFE_NONCE_MASK);
            assert_eq!((n as f64) as u64, n, "nonce {n} lost precision in IEEE-754");
        }
    }

    #[test]
    fn cerebro_file_args_are_confined_to_caller_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let prev = std::env::var("AGENTD_WORKSPACE").ok();
        std::env::set_var("AGENTD_WORKSPACE", dir.path());

        let luma_ws = apexos_core::agent_workspace_root("LUMA");
        std::fs::create_dir_all(&luma_ws).unwrap();
        std::fs::write(luma_ws.join("paper.md"), "# ok").unwrap();
        std::fs::write(dir.path().join("owner.md"), "# owner").unwrap();

        // Relative path inside LUMA's workspace resolves cleanly.
        let mut ok_args = serde_json::json!({ "file_path": "paper.md" });
        assert!(confine_cerebro_file_args(&mut ok_args, "LUMA").is_ok());
        assert!(ok_args["file_path"]
            .as_str()
            .unwrap()
            .ends_with("workspaces/LUMA/paper.md"));

        // Escape to Owner's workspace or /etc/agentd/peers.toml is denied!
        let mut escape = serde_json::json!({
            "file_path": dir.path().join("owner.md").to_string_lossy()
        });
        assert!(confine_cerebro_file_args(&mut escape, "LUMA").is_err());

        let mut secret = serde_json::json!({ "path": "/etc/agentd/peers.toml" });
        assert!(confine_cerebro_file_args(&mut secret, "APEX").is_err());

        match prev {
            Some(v) => std::env::set_var("AGENTD_WORKSPACE", v),
            None => std::env::remove_var("AGENTD_WORKSPACE"),
        }
    }

    #[test]
    fn imagine_save_helpers_clean_tokens_and_infer_extensions() {
        assert_eq!(imagine_clean_token("  \"tok-123\" \n"), "tok-123");
        assert_eq!(imagine_clean_token("'abc'"), "abc");
        assert_eq!(
            imagine_infer_ext(
                Some("imaginarium/hero.webp"),
                Some("00.png"),
                Some("image/png")
            ),
            "webp"
        );
        assert_eq!(
            imagine_infer_ext(None, Some("/var/lib/imaginarium/02_fg.png"), None),
            "png"
        );
        assert_eq!(
            imagine_infer_ext(None, None, Some("video/webm; codecs=vp9")),
            "webm"
        );
        assert_eq!(
            imagine_default_rel_path("01JXYZ", 0, "png"),
            "imaginarium/01JXYZ.png"
        );
        assert_eq!(
            imagine_default_rel_path("01JXYZ", 2, "png"),
            "imaginarium/01JXYZ_2.png"
        );
    }
}
