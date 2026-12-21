use std::sync::Arc;

use cerebro::{
    config::PRUNE_CANDIDATE_SALIENCE,
    engines::dream::{is_skill_champion, retrieval_rank},
    models::{AssociativeLink, MemoryNode},
    storage::ListFilter,
    types::{AgentId, LinkType, MemoryId, MemoryType, Visibility, VisibilityScope},
    CerebroCortex, VisionQuery,
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::tools;

/// Append a graded outcome to a procedure's fitness ledger
/// (`metadata.outcomes = {successes, failures}`) — the real win/loss evidence
/// base the dream engine's niche competition ranks procedures on
/// (docs/evolutionary-layer.md). This is *additive* to the salience/difficulty
/// effects in `record_procedure_outcome`, which still drive ACT-R recall and the
/// failure→`prune_candidate` path; the ledger is the count-based record that lets
/// competition compute a confidence-aware (Wilson) success rate rather than infer
/// fitness from salience alone.
fn record_outcome_ledger(node: &mut MemoryNode, success: bool) {
    if !node.metadata.is_object() {
        node.metadata = json!({});
    }
    let map = node
        .metadata
        .as_object_mut()
        .expect("metadata is an object");
    let outcomes = map
        .entry("outcomes")
        .or_insert_with(|| json!({ "successes": 0, "failures": 0 }));
    if !outcomes.is_object() {
        *outcomes = json!({ "successes": 0, "failures": 0 });
    }
    let outcomes = outcomes.as_object_mut().expect("outcomes is an object");
    let key = if success { "successes" } else { "failures" };
    let cur = outcomes.get(key).and_then(Value::as_u64).unwrap_or(0);
    outcomes.insert(key.to_string(), json!(cur + 1));
}

pub fn handle_initialize(req: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req["id"],
        "result": {
            "protocolVersion": "2024-11-05",
            "capabilities": { "tools": {} },
            "serverInfo": {
                "name": "cerebro-mcp",
                "version": env!("CARGO_PKG_VERSION")
            }
        }
    })
}

pub fn tools_list(req: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req["id"],
        "result": { "tools": tools::all_tool_schemas() }
    })
}

pub async fn dispatch_tool(msg: Value, brain: Arc<CerebroCortex>) -> Value {
    let id = msg["id"].clone();

    // C-RS-002: per-call panic isolation. `cerebro-mcp` is a long-running daemon
    // that multiple agents depend on; a panic in any handler (a stray slice
    // index, a downstream unwrap, a sqlite edge case) must NOT unwind into the
    // main loop and take the whole memory subsystem down. We run the routing on
    // a dedicated task — a panic there surfaces as a JoinError we convert into a
    // JSON-RPC error, and the loop lives on. (tokio RwLock does not poison, so a
    // panic mid-write leaves the store usable for the next call.)
    let handle = tokio::spawn(async move {
        let params = &msg["params"];
        let name = params["name"].as_str().unwrap_or("").to_string();
        let args = params["arguments"].clone();
        let result = route(&name, &args, Arc::clone(&brain)).await;
        // Self-history write (colony C3): the audit read tools shipped with the
        // port but NOTHING ever called log_audit_event — query_audit was empty
        // forever ("what did I actually do, in order?" had no answer). Every
        // successful mutating tool call now leaves one row. Best-effort: an
        // audit failure never fails the call it records.
        if let (Ok(v), Some(action)) = (&result, audit_action(&name, &args)) {
            let agent = args["agent_id"].as_str().filter(|s| !s.is_empty());
            let mid = audit_memory_id(&args, v);
            let details = audit_details(&args);
            if let Err(e) = brain
                .storage
                .read()
                .await
                .sqlite
                .log_audit_event(agent, action, mid.as_deref(), details.as_deref())
                .await
            {
                tracing::warn!("audit write failed for {name}: {e}");
            }
        }
        result
    });

    match handle.await {
        Ok(Ok(v)) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": { "content": [{ "type": "text", "text": v.to_string() }] }
        }),
        Ok(Err(e)) => {
            let msg = e.to_string();
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": error_code(&msg), "message": msg }
            })
        }
        Err(join_err) => {
            // Panicked (or was cancelled) — isolate and keep serving.
            tracing::error!("tool handler panicked: {join_err}");
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32603, "message": "internal error: tool handler panicked" }
            })
        }
    }
}

/// Which tool calls write a self-history row (colony C3). Pure — unit-tested.
///
/// Mutating tools only: the audit log answers "what did I DO", so reads stay
/// out (they'd bury the writes; access tracking already covers "what did I
/// touch"). The action label is the tool name itself — `query_audit` output
/// then reads as the agent's own verbs. `describe_image` mutates only when it
/// remembers; `dream_run` is the one background mutation and very much belongs.
fn audit_action(name: &str, args: &Value) -> Option<&'static str> {
    const MUTATING: &[&str] = &[
        "remember",
        "memory_store",
        "store_procedure",
        "store_intention",
        "resolve_intention",
        "session_save",
        "update_memory",
        "delete_memory",
        "restore_memory",
        "restore_version",
        "purge_memory",
        "purge_all_deleted",
        "bulk_delete",
        "share_memory",
        "associate",
        "create_schema",
        "episode_start",
        "episode_add_step",
        "episode_end",
        "record_procedure_outcome",
        "merge_tags",
        "rename_tag",
        "delete_tag",
        "prune_thread",
        "ingest_file",
        "register_agent",
        "send_message",
        "dream_run",
    ];
    if name == "describe_image" {
        return args["remember"]
            .as_bool()
            .unwrap_or(false)
            .then_some("describe_image");
    }
    MUTATING.iter().find(|m| **m == name).copied()
}

/// Best-effort memory id for an audit row: the id the caller named, else the
/// id the handler minted (remember returns the node → "id"; others return
/// memory_id/procedure_id/episode_id/schema_id). Pure — unit-tested.
fn audit_memory_id(args: &Value, result: &Value) -> Option<String> {
    for key in ["memory_id", "procedure_id", "episode_id", "schema_id"] {
        if let Some(s) = args[key].as_str() {
            return Some(s.to_string());
        }
    }
    for key in ["memory_id", "procedure_id", "episode_id", "schema_id", "id"] {
        if let Some(s) = result[key].as_str() {
            return Some(s.to_string());
        }
    }
    None
}

/// Compact context for an audit row: a content/query preview, capped hard —
/// the audit log is a timeline, not a second content store.
fn audit_details(args: &Value) -> Option<String> {
    let src = args["content"]
        .as_str()
        .or_else(|| args["session_summary"].as_str())
        .or_else(|| args["description"].as_str())?;
    let mut s: String = src.chars().take(120).collect();
    if src.chars().count() > 120 {
        s.push('…');
    }
    Some(s)
}

/// Map a handler error message to a JSON-RPC error code (C-RS-006).
///
/// Per the audit's sanctioned "inspect the message" approach: every
/// argument-validation error in `route()` is phrased with the word `required`,
/// and the not-implemented fallthrough says `not implemented`. Everything else
/// is a genuine internal failure (sqlite, serde, downstream engines).
fn error_code(message: &str) -> i64 {
    let m = message.to_ascii_lowercase();
    if m.contains("not implemented") {
        -32601 // Method not found / not implemented
    } else if m.contains("required") {
        -32602 // Invalid params
    } else {
        -32603 // Internal error
    }
}

pub fn method_not_found(req: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": req["id"],
        "error": { "code": -32601, "message": "method not found" }
    })
}

/// JSON-RPC parse error (-32700). Emitted per-frame for a malformed line so a
/// single bad frame is isolated rather than fatal (CB-010). The spec mandates a
/// null id when the request id can't be determined.
pub fn parse_error() -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": Value::Null,
        "error": { "code": -32700, "message": "Parse error" }
    })
}

// ---------------------------------------------------------------------------
// Wire view — the agent-facing render of a MemoryNode
// ---------------------------------------------------------------------------

/// Serde-dumping the full `MemoryNode` puts the STORAGE model into the model's
/// context window: `access_times` (up to 50 ns-precision timestamps), FSRS
/// `strength` internals, 16-decimal floats. None of it is agent-actionable
/// (activation_curve / activation_at_risk / cortex_stats are the introspection
/// tools), and it's the worst-tokenizing content there is — escaped-JSON
/// timestamp digits measure ~2 chars/token, and bookkeeping was 26% of a live
/// 209k-char list_procedures result (apex1, 2026-07-26). This view keeps what
/// the agent reads and drops scheduler state; timestamps at second precision,
/// floats at 2 decimals. Every memory-returning tool routes through here
/// EXCEPT `export_memories` (a backup tool — raw fidelity is the point; a
/// re-import must not lose fields).
fn wire_node(n: &MemoryNode) -> Value {
    let mut v = json!({
        "id":           n.id,
        "content":      n.content,
        "memory_type":  n.memory_type,
        "layer":        n.layer,
        "salience":     round2(n.salience),
        "tags":         n.tags,
        "agent_id":     n.agent_id,
        "visibility":   n.visibility,
        "created_at":   wire_time(&n.created_at),
        "updated_at":   wire_time(&n.updated_at),
        "access_count": n.access_count,
    });
    if let Some(t) = &n.thread_id {
        v["thread_id"] = json!(t);
    }
    if let Some(ev) = &n.emotional_valence {
        v["emotional_valence"] = json!(ev);
        v["emotional_intensity"] = json!(round2(n.emotional_intensity));
    }
    // Metadata carries provenance (concepts, spawn/federation stamps,
    // rediscovered_count) — agent-meaningful, keep it.
    if !n.metadata.is_null() {
        v["metadata"] = n.metadata.clone();
    }
    v
}

fn wire_nodes(nodes: &[MemoryNode]) -> Value {
    Value::Array(nodes.iter().map(wire_node).collect())
}

/// Chars of body a listing row carries — enough to recognize a memory, not to
/// read it (the `find_by_tags` precedent).
const SUMMARY_HEAD_CHARS: usize = 200;

/// Listing view — the browse-grade render. A *listing* answers "what exists";
/// full bodies made a 50-procedure `list_procedures` browse ≈145k chars of
/// context (apex1, 2026-07-26 — most of a session budget in one result). A row
/// carries the head plus the total char count, so truncation is structurally
/// visible, never silent. Full bodies stay one call away: `get_memory(id)`,
/// or the task-matched fetchers (`find_relevant_procedures`,
/// `find_matching_schemas`) which return complete texts on purpose.
fn wire_summary(n: &MemoryNode) -> Value {
    json!({
        "id":            n.id,
        "content_head":  n.content.chars().take(SUMMARY_HEAD_CHARS).collect::<String>(),
        "content_chars": n.content.chars().count(),
        "memory_type":   n.memory_type,
        "tags":          n.tags,
        "salience":      round2(n.salience),
        "agent_id":      n.agent_id,
        "created_at":    wire_time(&n.created_at),
    })
}

fn wire_summaries(nodes: &[MemoryNode]) -> Value {
    Value::Array(nodes.iter().map(wire_summary).collect())
}

fn round2(x: f32) -> f64 {
    (f64::from(x) * 100.0).round() / 100.0
}

/// Recall scores at 3 decimals — a similarity printed to 16 digits is noise.
fn round3(x: f32) -> f64 {
    (f64::from(x) * 1000.0).round() / 1000.0
}

fn wire_time(t: &chrono::DateTime<chrono::Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

// ---------------------------------------------------------------------------
// Tool routing
// ---------------------------------------------------------------------------

async fn route(name: &str, args: &Value, brain: Arc<CerebroCortex>) -> anyhow::Result<Value> {
    match name {
        "remember" => {
            let content = args["content"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("content is required"))?
                .to_string();
            let memory_type: Option<MemoryType> =
                serde_json::from_value(args["memory_type"].clone()).ok();
            let tag_vec = coerce_str_list(&args["tags"]);
            let tags = if tag_vec.is_empty() {
                None
            } else {
                Some(tag_vec)
            };
            let salience = args["salience"].as_f64().map(|f| f as f32);
            let scope = agent_scope(args);
            let visibility = parse_visibility(args)?;
            let node = brain
                .remember_with_visibility(content, memory_type, tags, salience, scope, visibility)
                .await?;
            Ok(wire_node(&node))
        }

        "recall" => {
            let query = args["query"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("query is required"))?;
            let k = args["top_k"].as_u64().unwrap_or(10) as usize;
            // visibility:"shared" → the federation scope: ONLY shared memories
            // (narrower than any agent scope — private never matches, and
            // private nodes don't even influence the spread). Used by a node
            // answering a mesh peer's query; safe for any caller (it can only
            // narrow what they'd otherwise see).
            let scope = if args["visibility"].as_str() == Some("shared") {
                VisibilityScope::shared_only()
            } else {
                agent_scope(args)
            };
            let results = brain.recall(query, k, scope).await?;
            let out: Vec<Value> = results
                .into_iter()
                .map(|(node, score)| json!({ "memory": wire_node(&node), "score": round3(score) }))
                .collect();
            Ok(json!(out))
        }

        "associate" => {
            let src = args["source_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("source_id is required"))?
                .to_string();
            let tgt = args["target_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("target_id is required"))?
                .to_string();
            let link_type: LinkType =
                serde_json::from_value(args["link_type"].clone()).unwrap_or(LinkType::Semantic);
            let weight = args["weight"].as_f64().unwrap_or(0.5) as f32;
            let link = AssociativeLink::new(
                MemoryId(src.clone()),
                MemoryId(tgt.clone()),
                link_type,
                weight,
            );
            brain.associate(MemoryId(src), MemoryId(tgt), link).await?;
            Ok(json!({ "status": "ok" }))
        }

        "get_memory" => {
            let id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id is required"))?;
            let scope = agent_scope(args);
            let node = brain
                .storage
                .read()
                .await
                .sqlite
                .get_memory(&MemoryId(id.to_string()), &scope)
                .await?;
            match node {
                Some(n) => Ok(wire_node(&n)),
                None => Err(anyhow::anyhow!("memory not found: {id}")),
            }
        }

        "delete_memory" => {
            let id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id is required"))?;
            let scope = agent_scope(args);
            let deleted = brain
                .storage
                .write()
                .await
                .delete_memory(&MemoryId(id.to_string()), &scope)
                .await?;
            Ok(json!({ "deleted": deleted }))
        }

        "update_memory" => {
            let id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id is required"))?;
            let scope = agent_scope(args);
            let storage = brain.storage.read().await;
            let mut node = storage
                .sqlite
                .get_memory(&MemoryId(id.to_string()), &scope)
                .await?
                .ok_or_else(|| anyhow::anyhow!("memory not found: {id}"))?;
            drop(storage);

            let content_changed = args["content"].as_str().is_some();
            if let Some(c) = args["content"].as_str() {
                node.content = c.to_string();
            }
            if let Some(s) = args["salience"].as_f64() {
                node.salience = s as f32;
            }
            if !args["tags"].is_null() {
                node.tags = coerce_str_list(&args["tags"]);
            }
            // Ownership re-attribution (colony C1: fossils with agent_id null).
            // SA-5: set_agent_id is a caller-identity alias the supervisor stamp
            // does not cover on its own. Only the stamped caller may claim, and
            // only an owner-less row — transferring an owned memory stays
            // share_memory (owner-gated) or a future admin API.
            if let Some(a) = effective_set_agent_id(args)? {
                if node.agent_id.is_some() {
                    anyhow::bail!(
                        "set_agent_id is only for owner-less memories — transfer an owned \
                         memory with share_memory"
                    );
                }
                node.agent_id = Some(AgentId(a));
            }
            // Visibility change (colony C1: privatize leaked evolution residue).
            // share_memory remains the deliberate private→shared publish act; this
            // is the general knob, and the orphan guard keeps a privatized memory
            // reachable: private + no owner would be visible to no one.
            if let Some(v) = args["visibility"].as_str() {
                let vis = match v.to_lowercase().as_str() {
                    "private" => Visibility::Private,
                    "shared" => Visibility::Shared,
                    "thread" => Visibility::Thread,
                    other => anyhow::bail!("unknown visibility '{other}' (private|shared|thread)"),
                };
                if vis == Visibility::Private && node.agent_id.is_none() {
                    anyhow::bail!(
                        "refusing to privatize an owner-less memory (it would be visible to no one) — \
                         pass set_agent_id to attribute it first"
                    );
                }
                node.visibility = vis;
            }

            let storage = brain.storage.read().await;
            // Content edits snapshot the prior row into memory_versions inside
            // the store (R-04) — the editor identity is the caller's scope.
            storage
                .sqlite
                .update_memory_noted(&node, scope.agent_id.as_ref().map(|a| a.0.as_str()), None)
                .await?;
            if content_changed {
                storage
                    .vector
                    .embed_and_store(&node.id, &node.content)
                    .await?;
            }
            Ok(wire_node(&node))
        }

        // Aliases — same underlying logic, different param names
        "memory_store" | "memory_search" => {
            if name == "memory_store" {
                let content = args["content"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("content is required"))?
                    .to_string();
                // TRUE alias of `remember`: honor memory_type / tags / salience.
                // This dispatch used to drop them (None, None, None) while the schema
                // documented them — the cause of the colony's C1 "evolution residue"
                // finding: agentd's undo snapshots passed tags + type that never
                // landed, so the fossils were untagged, mis-typed Procedural,
                // auto-salienced ~1.0, and (via the missing agent_id) Shared.
                let memory_type: Option<MemoryType> =
                    serde_json::from_value(args["memory_type"].clone()).ok();
                let tag_vec = coerce_str_list(&args["tags"]);
                let tags = if tag_vec.is_empty() {
                    None
                } else {
                    Some(tag_vec)
                };
                let salience = args["salience"].as_f64().map(|f| f as f32);
                let scope = agent_scope(args);
                let visibility = parse_visibility(args)?;
                let node = brain
                    .remember_with_visibility(
                        content,
                        memory_type,
                        tags,
                        salience,
                        scope,
                        visibility,
                    )
                    .await?;
                Ok(wire_node(&node))
            } else {
                let query = args["query"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("query is required"))?;
                let k = args["top_k"].as_u64().unwrap_or(10) as usize;
                let scope = agent_scope(args);
                let results = brain.recall(query, k, scope).await?;
                let out: Vec<Value> = results.into_iter()
                    .map(|(node, score)| json!({ "memory": wire_node(&node), "score": round3(score) }))
                    .collect();
                Ok(json!(out))
            }
        }

        "memory_neighbors" => {
            let id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id is required"))?;
            let scope = agent_scope(args);
            brain.refresh_graph_if_stale().await?; // CB-003: see the other front-end's links
            let storage = brain.storage.read().await;
            let neighbor_ids: Vec<MemoryId> = storage
                .graph
                .neighbors(&MemoryId(id.to_string()))
                .into_iter()
                .cloned()
                .collect();
            let nodes = storage
                .sqlite
                .get_memories_by_ids(&neighbor_ids, &scope)
                .await?;
            Ok(wire_nodes(&nodes))
        }

        "find_path" => {
            let src = args["source_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("source_id is required"))?;
            let tgt = args["target_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("target_id is required"))?;
            brain.refresh_graph_if_stale().await?; // CB-003
            let storage = brain.storage.read().await;
            let path = brain.association.find_path(
                &storage.graph,
                &MemoryId(src.to_string()),
                &MemoryId(tgt.to_string()),
            );
            match path {
                Some(ids) => Ok(json!({ "found": true, "path": ids })),
                None => Ok(json!({ "found": false, "path": [] })),
            }
        }

        "common_neighbors" => {
            let a = args["memory_id_a"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id_a is required"))?;
            let b = args["memory_id_b"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id_b is required"))?;
            let scope = agent_scope(args);
            brain.refresh_graph_if_stale().await?; // CB-003
            let storage = brain.storage.read().await;
            let common = brain.association.get_common_neighbors(
                &storage.graph,
                &MemoryId(a.to_string()),
                &MemoryId(b.to_string()),
            );
            let ids: Vec<MemoryId> = common;
            let nodes = storage.sqlite.get_memories_by_ids(&ids, &scope).await?;
            Ok(wire_nodes(&nodes))
        }

        "cortex_stats" => {
            let stats = brain.storage.read().await.sqlite.memory_stats().await?;
            Ok(stats)
        }

        "memory_graph_stats" => {
            brain.refresh_graph_if_stale().await?; // CB-003
            let storage = brain.storage.read().await;
            Ok(json!({
                "node_count": storage.graph.graph.node_count(),
                "edge_count": storage.graph.graph.edge_count(),
            }))
        }

        // ------------------------------------------------------------------ //
        // Session save / recall (FORGE-critical: tag-convention over episodic)
        // ------------------------------------------------------------------ //
        "session_save" => {
            let content = args["content"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("content is required"))?
                .to_string();
            let priority = normalize_priority(args["priority"].as_str().unwrap_or("MEDIUM"));
            let session_type = args["session_type"].as_str().unwrap_or("general");
            let scope = agent_scope(args);
            let mut tags = vec![
                "session_note".to_string(),
                format!("priority:{priority}"),
                format!("session_type:{session_type}"),
            ];
            if let Some(aid) = args["agent_id"].as_str().filter(|s| !s.is_empty()) {
                tags.push(format!("agent:{aid}"));
            }
            let node = brain
                .remember(
                    content,
                    Some(MemoryType::Episodic),
                    Some(tags),
                    args["salience"].as_f64().map(|f| f as f32),
                    scope,
                )
                .await?;
            Ok(wire_node(&node))
        }

        "session_recall" => {
            let query = args["query"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("query is required"))?;
            let k = args["top_k"].as_u64().unwrap_or(10) as usize;
            let priority_filter = args["priority"].as_str();
            let type_filter = args["session_type"].as_str();
            let scope = agent_scope(args);
            // Over-fetch so filtering doesn't deplete results
            let results = brain.recall(query, k * 5, scope).await?;
            let out: Vec<Value> = results
                .into_iter()
                .filter(|(n, _)| n.tags.iter().any(|t| t == "session_note"))
                .filter(|(n, _)| {
                    priority_filter.is_none_or(|p| {
                        let want = format!("priority:{}", normalize_priority(p));
                        n.tags.iter().any(|t| t == &want)
                    })
                })
                .filter(|(n, _)| {
                    type_filter
                        .is_none_or(|st| n.tags.iter().any(|t| t == &format!("session_type:{st}")))
                })
                .take(k)
                .map(|(node, score)| json!({ "memory": wire_node(&node), "score": round3(score) }))
                .collect();
            Ok(json!(out))
        }

        // ------------------------------------------------------------------ //
        // CRUD — deleted-memory lifecycle
        // ------------------------------------------------------------------ //
        "list_deleted" => {
            let scope = agent_scope(args);
            let limit = args["limit"].as_u64().unwrap_or(50) as usize;
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .list_deleted_memories(&scope, limit)
                .await?;
            Ok(wire_nodes(&nodes))
        }

        "restore_memory" => {
            let id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id is required"))?;
            let scope = agent_scope(args);
            let restored = brain
                .storage
                .write()
                .await
                .restore_memory(&MemoryId(id.to_string()), &scope)
                .await?;
            Ok(json!({ "restored": restored }))
        }

        "purge_memory" => {
            let id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id is required"))?;
            let scope = agent_scope(args);
            let purged = brain
                .storage
                .write()
                .await
                .purge_memory(&MemoryId(id.to_string()), &scope)
                .await?;
            Ok(json!({ "purged": purged }))
        }

        "purge_all_deleted" => {
            let scope = agent_scope(args);
            let count = brain
                .storage
                .read()
                .await
                .sqlite
                .purge_all_deleted(&scope)
                .await?;
            Ok(json!({ "purged_count": count }))
        }

        "bulk_delete" => {
            let ids: Vec<MemoryId> = args["memory_ids"]
                .as_array()
                .ok_or_else(|| anyhow::anyhow!("memory_ids (array) is required"))?
                .iter()
                .filter_map(|v| v.as_str().map(|s| MemoryId(s.to_string())))
                .collect();
            let scope = agent_scope(args);
            let count = brain
                .storage
                .write()
                .await
                .bulk_delete(&ids, &scope)
                .await?;
            Ok(json!({ "deleted_count": count }))
        }

        "export_memories" => {
            let scope = agent_scope(args);
            let memory_type = serde_json::from_value(args["memory_type"].clone()).ok();
            let limit = args["limit"].as_u64().unwrap_or(1000) as usize;
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .list_memories_scoped(
                    &scope,
                    &ListFilter {
                        memory_type,
                        limit,
                        ..Default::default()
                    },
                )
                .await?;
            // Deliberately RAW (not wire_node): export is a backup — a re-import
            // must not lose access_times/strength/precision.
            Ok(serde_json::to_value(&nodes)?)
        }

        // ------------------------------------------------------------------ //
        // Agent registry
        // ------------------------------------------------------------------ //
        "register_agent" => {
            let id = args["agent_id"]
                .as_str()
                .map(|s| s.to_string())
                .unwrap_or_else(|| Uuid::new_v4().to_string());
            let name = args["name"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("name is required"))?;
            let description = args["description"].as_str();
            let metadata = if args["metadata"].is_null() {
                json!(null)
            } else {
                args["metadata"].clone()
            };
            brain
                .storage
                .read()
                .await
                .sqlite
                .register_agent(&id, name, description, &metadata)
                .await?;
            Ok(json!({ "agent_id": id, "status": "registered" }))
        }

        "list_agents" => {
            let agents = brain.storage.read().await.sqlite.list_agents().await?;
            Ok(json!(agents))
        }

        "share_memory" => {
            let id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id is required"))?;
            let target = args["target_agent_id"].as_str();
            let scope = agent_scope(args);
            let updated = brain
                .storage
                .read()
                .await
                .sqlite
                .share_memory(&MemoryId(id.to_string()), target, &scope)
                .await?;
            Ok(json!({ "updated": updated }))
        }

        // ------------------------------------------------------------------ //
        // Messaging (tag-routed: "to:{agent}", "from:{agent}")
        // ------------------------------------------------------------------ //
        "send_message" => {
            let content = args["content"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("content is required"))?
                .to_string();
            let to_agent = args["to_agent_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("to_agent_id is required"))?;
            // SA-5: sender is the stamped caller only. `from_agent_id` is a
            // model-visible alias and is not honored.
            let from_agent = message_sender(args)?;
            let thread_id = args["thread_id"].as_str().map(str::to_string);
            let scope = agent_scope(args);
            let tags = vec![
                "message".to_string(),
                format!("to:{to_agent}"),
                format!("from:{from_agent}"),
            ];
            let mut node = brain
                .remember(
                    content,
                    Some(MemoryType::Affective),
                    Some(tags),
                    None,
                    scope,
                )
                .await?;
            if let Some(tid) = thread_id {
                node.thread_id = Some(tid);
                brain
                    .storage
                    .read()
                    .await
                    .sqlite
                    .update_memory(&node)
                    .await?;
            }
            Ok(wire_node(&node))
        }

        "check_inbox" => {
            let agent_id = args["agent_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("agent_id is required"))?;
            let limit = args["limit"].as_u64().unwrap_or(20) as usize;
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .check_inbox(agent_id, &VisibilityScope::global(), limit)
                .await?;
            Ok(wire_nodes(&nodes))
        }

        // ------------------------------------------------------------------ //
        // Thread operations
        // ------------------------------------------------------------------ //
        "list_threads" => {
            let scope = agent_scope(args);
            let threads = brain
                .storage
                .read()
                .await
                .sqlite
                .list_threads(&scope)
                .await?;
            Ok(json!(threads))
        }

        "get_thread_memories" => {
            let thread_id = args["thread_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("thread_id is required"))?;
            let scope = agent_scope(args);
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .get_thread_memories(thread_id, &scope)
                .await?;
            Ok(wire_nodes(&nodes))
        }

        "prune_thread" => {
            let thread_id = args["thread_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("thread_id is required"))?;
            let scope = agent_scope(args);
            let count = brain
                .storage
                .read()
                .await
                .sqlite
                .prune_thread(thread_id, &scope)
                .await?;
            Ok(json!({ "pruned_count": count }))
        }

        // ------------------------------------------------------------------ //
        // Tag operations
        // ------------------------------------------------------------------ //
        "list_tags" => {
            let scope = agent_scope(args);
            let tags = brain.storage.read().await.sqlite.list_tags(&scope).await?;
            Ok(json!(tags))
        }

        "find_by_tags" => {
            let tags = coerce_str_list(&args["tags"]);
            if tags.is_empty() {
                return Err(anyhow::anyhow!("tags (non-empty) required"));
            }
            let limit = args["limit"].as_u64().unwrap_or(20).clamp(1, 200) as usize;
            let scope = agent_scope(args);
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .find_by_tags(&scope, &tags, limit)
                .await?;
            Ok(wire_summaries(&nodes))
        }

        "delete_tag" => {
            let tag = args["tag"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("tag is required"))?;
            let scope = agent_scope(args);
            let count = brain
                .storage
                .read()
                .await
                .sqlite
                .delete_tag_everywhere(tag, &scope)
                .await?;
            Ok(json!({ "updated_memories": count }))
        }

        "rename_tag" => {
            let old_tag = args["old_tag"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("old_tag is required"))?;
            let new_tag = args["new_tag"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("new_tag is required"))?;
            let scope = agent_scope(args);
            let count = brain
                .storage
                .read()
                .await
                .sqlite
                .rename_tag_everywhere(old_tag, new_tag, &scope)
                .await?;
            Ok(json!({ "updated_memories": count }))
        }

        "merge_tags" => {
            // merge source_tag into target_tag = rename source → target everywhere
            let source_tag = args["source_tag"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("source_tag is required"))?;
            let target_tag = args["target_tag"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("target_tag is required"))?;
            let scope = agent_scope(args);
            let count = brain
                .storage
                .read()
                .await
                .sqlite
                .rename_tag_everywhere(source_tag, target_tag, &scope)
                .await?;
            Ok(json!({ "merged_memories": count, "merged_into": target_tag }))
        }

        // ------------------------------------------------------------------ //
        // Analytics
        // ------------------------------------------------------------------ //
        "emotional_summary" => {
            let scope = agent_scope(args);
            let summary = brain
                .storage
                .read()
                .await
                .sqlite
                .emotional_summary(&scope)
                .await?;
            Ok(summary)
        }

        "activation_at_risk" => {
            let threshold = args["threshold"].as_f64().unwrap_or(0.7) as f32;
            let limit = args["limit"].as_u64().unwrap_or(20) as usize;
            let scope = agent_scope(args);
            let at_risk = brain
                .storage
                .read()
                .await
                .sqlite
                .activation_at_risk(&scope, threshold, limit)
                .await?;
            Ok(json!(at_risk))
        }

        "memory_health" => {
            let scope = agent_scope(args);
            let health = brain
                .storage
                .read()
                .await
                .sqlite
                .memory_health(&scope)
                .await?;
            Ok(health)
        }

        "activation_curve" => {
            let id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id is required"))?;
            let scope = agent_scope(args);
            let node = brain
                .storage
                .read()
                .await
                .sqlite
                .get_memory(&MemoryId(id.to_string()), &scope)
                .await?
                .ok_or_else(|| anyhow::anyhow!("memory not found: {id}"))?;
            Ok(json!({
                "memory_id":        id,
                "access_count":     node.access_count,
                "access_times":     node.access_times,
                "fsrs_stability":   node.strength.stability,
                "fsrs_difficulty":  node.strength.difficulty,
                "fsrs_last_review": node.strength.last_review,
            }))
        }

        "activation_heatmap" => {
            let scope = agent_scope(args);
            let heatmap = brain
                .storage
                .read()
                .await
                .sqlite
                .activation_heatmap(&scope)
                .await?;
            Ok(heatmap)
        }

        "check_near_duplicates" => {
            let threshold = args["threshold"].as_f64().unwrap_or(0.9) as f32;
            let limit = args["limit"].as_u64().unwrap_or(50) as usize;
            let scope = agent_scope(args);
            let (scope_sql, scope_params) = scope.sql_filter();

            let storage = brain.storage.read().await;
            let candidates = storage
                .sqlite
                .list_memories_scoped(
                    &scope,
                    &ListFilter {
                        limit,
                        ..Default::default()
                    },
                )
                .await?;

            let mut pairs: Vec<Value> = Vec::new();
            let mut seen: std::collections::HashSet<String> = Default::default();

            for node in &candidates {
                let results = storage
                    .vector
                    .search(&node.content, 5, scope_sql, &scope_params)
                    .await?;
                for (result_id, sim) in results {
                    if result_id != node.id && sim >= threshold {
                        let (a, b) = if node.id.0 < result_id.0 {
                            (node.id.0.clone(), result_id.0.clone())
                        } else {
                            (result_id.0.clone(), node.id.0.clone())
                        };
                        if seen.insert(format!("{a}:{b}")) {
                            pairs.push(json!({
                                "memory_id_a": a, "memory_id_b": b, "similarity": sim,
                            }));
                        }
                    }
                }
            }
            Ok(json!({ "duplicates": pairs, "threshold": threshold }))
        }

        // ------------------------------------------------------------------ //
        // Episodes (tables already in schema)
        // ------------------------------------------------------------------ //
        "episode_start" => {
            let ep_id = format!("ep_{}", Uuid::new_v4().simple());
            let title = args["title"].as_str();
            let agent_id = args["agent_id"].as_str();
            let thread_id = args["thread_id"].as_str();
            brain
                .storage
                .read()
                .await
                .sqlite
                .create_episode(&ep_id, title, agent_id, thread_id)
                .await?;
            Ok(json!({ "episode_id": ep_id, "status": "started" }))
        }

        "episode_add_step" => {
            let episode_id = args["episode_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("episode_id is required"))?;
            let step_index = args["step_index"].as_i64().unwrap_or(0);
            let description = args["description"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("description is required"))?;
            let memory_id = args["memory_id"].as_str();
            brain
                .storage
                .read()
                .await
                .sqlite
                .add_episode_step(episode_id, step_index, description, memory_id)
                .await?;
            Ok(json!({ "status": "ok", "episode_id": episode_id, "step_index": step_index }))
        }

        "episode_end" => {
            let episode_id = args["episode_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("episode_id is required"))?;
            let summary = args["summary"].as_str();
            let ended = brain
                .storage
                .read()
                .await
                .sqlite
                .end_episode(episode_id, summary)
                .await?;
            Ok(json!({ "ended": ended, "episode_id": episode_id }))
        }

        "get_episode" => {
            let episode_id = args["episode_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("episode_id is required"))?;
            let ep = brain
                .storage
                .read()
                .await
                .sqlite
                .get_episode_raw(episode_id)
                .await?;
            match ep {
                Some(v) => Ok(v),
                None => Err(anyhow::anyhow!("episode not found: {episode_id}")),
            }
        }

        "list_episodes" => {
            let agent_id = args["agent_id"].as_str();
            let limit = args["limit"].as_u64().unwrap_or(20) as usize;
            let episodes = brain
                .storage
                .read()
                .await
                .sqlite
                .list_episodes(agent_id, limit)
                .await?;
            Ok(json!(episodes))
        }

        "get_episode_memories" => {
            let episode_id = args["episode_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("episode_id is required"))?;
            let scope = agent_scope(args);
            let storage = brain.storage.read().await;
            let ids = storage.sqlite.get_episode_memory_ids(episode_id).await?;
            let nodes = storage.sqlite.get_memories_by_ids(&ids, &scope).await?;
            Ok(wire_nodes(&nodes))
        }

        // ------------------------------------------------------------------ //
        // Audit log (table already in schema)
        // ------------------------------------------------------------------ //
        "audit_summary" => {
            let summary = brain.storage.read().await.sqlite.audit_summary().await?;
            Ok(summary)
        }

        "query_audit" => {
            let limit = args["limit"].as_u64().unwrap_or(50) as usize;
            let agent_id_filt = args["agent_id"].as_str();
            let action_filt = args["action"].as_str().filter(|s| !s.is_empty());
            let since = args["since"].as_str().filter(|s| !s.is_empty());
            let entries = brain
                .storage
                .read()
                .await
                .sqlite
                .query_audit(limit, agent_id_filt, action_filt, since)
                .await?;
            Ok(json!(entries))
        }

        // ------------------------------------------------------------------ //
        // Intentions — prospective memories (TODOs, reminders)
        // ------------------------------------------------------------------ //
        "store_intention" => {
            let content = args["content"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("content required"))?;
            let salience = args["salience"].as_f64().unwrap_or(0.7) as f32;
            let scope = agent_scope(args);
            let mut tags = vec!["intention".to_string()];
            tags.extend(coerce_str_list(&args["tags"]));
            let node = brain
                .remember(
                    content,
                    Some(MemoryType::Prospective),
                    Some(tags),
                    Some(salience),
                    scope,
                )
                .await?;
            Ok(json!({ "id": node.id, "status": "ok", "salience": node.salience }))
        }

        "list_intentions" => {
            let min_salience = args["min_salience"].as_f64().unwrap_or(0.3) as f32;
            let limit = args["limit"].as_u64().unwrap_or(50) as usize;
            let scope = agent_scope(args);
            let filter = ListFilter {
                memory_type: Some(MemoryType::Prospective),
                limit,
                ..Default::default()
            };
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .list_memories_scoped(&scope, &filter)
                .await?;
            let filtered: Vec<_> = nodes
                .into_iter()
                .filter(|n| n.salience >= min_salience)
                .collect();
            Ok(wire_summaries(&filtered))
        }

        "resolve_intention" => {
            let memory_id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id required"))?;
            let scope = agent_scope(args);
            let mid = MemoryId(memory_id.to_string());
            let storage = brain.storage.read().await;
            let mut node = storage
                .sqlite
                .get_memory(&mid, &scope)
                .await?
                .ok_or_else(|| anyhow::anyhow!("intention not found: {memory_id}"))?;
            node.salience = 0.1;
            node.tags.retain(|t| !t.starts_with("status:"));
            node.tags.push("status:resolved".to_string());
            storage.sqlite.update_memory(&node).await?;
            Ok(json!({ "status": "ok", "resolved": memory_id }))
        }

        // ------------------------------------------------------------------ //
        // Procedures — workflows, strategies, how-to guides
        // ------------------------------------------------------------------ //
        "store_procedure" => {
            let content = args["content"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("content required"))?;
            let salience = args["salience"].as_f64().unwrap_or(0.8) as f32;
            let scope = agent_scope(args);
            let mut tags = vec!["procedure".to_string()];
            tags.extend(coerce_str_list(&args["tags"]));
            // CB-025: store_procedure advertises `derived_from` (also accept the
            // sibling `source_ids` name) — mirror create_schema and persist the
            // provenance into the procedure node's metadata so it is not silently
            // discarded. Both shapes (array or bare string) are honored (CB-011).
            let mut derived_from = coerce_str_list(&args["derived_from"]);
            derived_from.extend(coerce_str_list(&args["source_ids"]));
            let mut node = brain
                .remember(
                    content,
                    Some(MemoryType::Procedural),
                    Some(tags),
                    Some(salience),
                    scope,
                )
                .await?;
            if !derived_from.is_empty() {
                if let serde_json::Value::Object(ref mut map) = node.metadata {
                    map.insert("derived_from".to_string(), json!(derived_from));
                } else {
                    node.metadata = json!({ "derived_from": derived_from });
                }
                brain
                    .storage
                    .read()
                    .await
                    .sqlite
                    .update_memory(&node)
                    .await?;
            }
            Ok(json!({ "id": node.id, "status": "ok" }))
        }

        "list_procedures" => {
            let min_salience = args["min_salience"].as_f64().unwrap_or(0.0) as f32;
            let limit = args["limit"].as_u64().unwrap_or(50) as usize;
            let scope = agent_scope(args);
            let filter = ListFilter {
                memory_type: Some(MemoryType::Procedural),
                limit,
                ..Default::default()
            };
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .list_memories_scoped(&scope, &filter)
                .await?;
            let filtered: Vec<_> = nodes
                .into_iter()
                .filter(|n| n.salience >= min_salience)
                // Exclude evolution undo-snapshots: the soul.md rollback artifacts the
                // evolution applier stores get mis-typed Procedural (their content embeds
                // the full soul, which trips classify_type) and dominate by access count —
                // they're rollback records, not skills. (APEX caught this via a goal.)
                .filter(|n| !n.tags.iter().any(|t| t == "undo_snapshot"))
                .collect();
            Ok(wire_summaries(&filtered))
        }

        "find_relevant_procedures" => {
            let tags = coerce_str_list(&args["tags"]);
            let concepts = coerce_str_list(&args["concepts"]);
            let query = args["query"].as_str().unwrap_or("").trim().to_string();
            if tags.is_empty() && concepts.is_empty() && query.is_empty() {
                return Ok(json!({
                    "procedures": [],
                    "note": "nothing to match — pass tags/concepts for exact lookup \
                             and/or query for semantic matching",
                }));
            }
            let max_results = args["limit"].as_u64().unwrap_or(5) as usize;
            let scope = agent_scope(args);
            let filter = ListFilter {
                memory_type: Some(MemoryType::Procedural),
                limit: 200,
                ..Default::default()
            };
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .list_memories_scoped(&scope, &filter)
                .await?;
            let in_scope = nodes
                .iter()
                .filter(|n| !n.tags.iter().any(|t| t == "undo_snapshot"))
                .count();

            // Stage 1 — exact-ish match, NORMALIZED (colony C6: exact string
            // equality silently missed "mesh_recall" vs "mesh-recall" and
            // case drift, on the tool the souls mandate reaching for first).
            // Concepts scan content too, not just the metadata JSON string.
            let mut matched: Vec<_> = nodes
                .into_iter()
                .filter(|n| {
                    // Skip evolution undo-snapshots (rollback artifacts mis-typed Procedural).
                    if n.tags.iter().any(|t| t == "undo_snapshot") {
                        return false;
                    }
                    let tag_hit = tags
                        .iter()
                        .any(|t| n.tags.iter().any(|nt| norm_tag(nt) == norm_tag(t)));
                    let meta_lc = n.metadata.to_string().to_lowercase();
                    let content_lc = n.content.to_lowercase();
                    let concept_hit = concepts.iter().any(|c| {
                        let c = c.to_lowercase();
                        meta_lc.contains(c.as_str()) || content_lc.contains(c.as_str())
                    });
                    tag_hit || concept_hit
                })
                .collect();
            let exact_hits = matched.len();

            // Stage 2 — semantic widening through the SAME recall path that set
            // the fuzzy expectations (C6): the explicit query, else the
            // tags+concepts as query text. Only when exact matching left room,
            // so a full exact answer costs nothing extra.
            let mut semantic_hits = 0usize;
            if matched.len() < max_results {
                let qtext = if query.is_empty() {
                    tags.iter()
                        .chain(concepts.iter())
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(" ")
                } else {
                    query.clone()
                };
                if let Ok(results) = brain.recall(&qtext, max_results * 4, scope.clone()).await {
                    for (node, _score) in results {
                        if node.memory_type != MemoryType::Procedural {
                            continue;
                        }
                        if node.tags.iter().any(|t| t == "undo_snapshot") {
                            continue;
                        }
                        if matched.iter().any(|m| m.id == node.id) {
                            continue;
                        }
                        matched.push(node);
                        semantic_hits += 1;
                    }
                }
            }

            // Champion-aware ordering (E1 follow-up). The match stages are a
            // *binary* relevance gate — rank the whole matched set by the SAME
            // fitness the dream competition uses (`retrieval_rank`): a niche
            // champion leads, then by Wilson fitness, ungraded falling back to
            // salience. So when several procedures fit, the one competition
            // crowned surfaces first — whichever stage found it.
            matched.sort_by(|a, b| {
                retrieval_rank(b)
                    .partial_cmp(&retrieval_rank(a))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            matched.truncate(max_results);

            // An empty result must be readable (C6): "nothing exists" and "the
            // matcher missed" are different situations — say which is plausible.
            let mut out = json!({
                "procedures": wire_nodes(&matched),
                "matched": { "exact": exact_hits, "semantic": semantic_hits },
                "procedures_in_scope": in_scope,
            });
            if out["procedures"].as_array().is_some_and(|a| a.is_empty()) && in_scope > 0 {
                out["note"] = json!(format!(
                    "no match, but {in_scope} procedural memories exist in scope — an \
                     empty result can mean the matcher missed, not that nothing exists. \
                     Cross-check with recall or list_procedures; if the procedure you \
                     expected is there, re-tag it to match how you look it up."
                ));
            }
            Ok(out)
        }

        "record_procedure_outcome" => {
            let procedure_id = args["procedure_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("procedure_id required"))?;
            let success = args["success"]
                .as_bool()
                .ok_or_else(|| anyhow::anyhow!("success (bool) required"))?;
            let scope = agent_scope(args);
            let mid = MemoryId(procedure_id.to_string());
            let storage = brain.storage.read().await;
            let mut node = storage
                .sqlite
                .get_memory(&mid, &scope)
                .await?
                .ok_or_else(|| anyhow::anyhow!("procedure not found: {procedure_id}"))?;
            // Real selection pressure (evolutionary layer, slice #3): success
            // promotes, failure DEMOTES. Asymmetric — a failure (−0.15) bites
            // harder than a success rewards (+0.1), so a procedure must earn
            // net-positive outcomes to stay above the skill-distillation bar; a
            // single failure already drops a default procedure below it.
            // Previously failure *raised* salience (+0.02), which made the
            // ACT-R/retrieval signal reinforce bad habits — the charter's flag.
            if success {
                node.salience = (node.salience + 0.1).min(1.0);
                // A good outcome also eases FSRS difficulty back toward baseline,
                // so a procedure that failed once can recover its fitness through
                // repeated wins rather than being penalised forever.
                node.strength.difficulty = (node.strength.difficulty - 0.3).max(1.0);
                node.tags.retain(|t| t != "prune_candidate");
            } else {
                node.salience = (node.salience - 0.15).max(0.0);
                node.strength.difficulty = (node.strength.difficulty + 0.5).min(10.0);
                // Once decayed to the floor, flag for pruning: a chronically
                // failing procedure is actively retired, not merely ignored.
                if node.salience <= PRUNE_CANDIDATE_SALIENCE
                    && !node.tags.iter().any(|t| t == "prune_candidate")
                {
                    node.tags.push("prune_candidate".to_string());
                }
            }
            // Record the win/loss in the fitness ledger (additive — the evidence
            // base for the dream engine's niche competition).
            record_outcome_ledger(&mut node, success);
            storage.sqlite.update_memory(&node).await?;
            let outcomes = node.metadata.get("outcomes").cloned().unwrap_or(json!({}));
            Ok(json!({
                "status":          "ok",
                "procedure_id":    procedure_id,
                "success":         success,
                "new_salience":    node.salience,
                "new_difficulty":  node.strength.difficulty,
                "prune_candidate": node.tags.iter().any(|t| t == "prune_candidate"),
                "outcomes":        outcomes,
            }))
        }

        // ------------------------------------------------------------------ //
        // Schemas — abstract patterns derived from multiple memories
        // ------------------------------------------------------------------ //
        "create_schema" => {
            let content = args["content"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("content required"))?;
            let source_ids = coerce_str_list(&args["source_ids"]);
            let salience = args["salience"].as_f64().unwrap_or(0.7) as f32;
            let scope = agent_scope(args);
            let mut tags = vec!["schema".to_string(), "support_count:0".to_string()];
            tags.extend(coerce_str_list(&args["tags"]));
            let mut node = brain
                .remember(
                    content,
                    Some(MemoryType::Schematic),
                    Some(tags),
                    Some(salience),
                    scope,
                )
                .await?;
            if !source_ids.is_empty() {
                if let serde_json::Value::Object(ref mut map) = node.metadata {
                    map.insert("derived_from".to_string(), json!(source_ids));
                } else {
                    node.metadata = json!({ "derived_from": source_ids });
                }
                brain
                    .storage
                    .read()
                    .await
                    .sqlite
                    .update_memory(&node)
                    .await?;
            }
            Ok(json!({ "id": node.id, "status": "ok" }))
        }

        "list_schemas" => {
            let limit = args["limit"].as_u64().unwrap_or(50) as usize;
            let scope = agent_scope(args);
            let filter = ListFilter {
                memory_type: Some(MemoryType::Schematic),
                limit,
                ..Default::default()
            };
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .list_memories_scoped(&scope, &filter)
                .await?;
            Ok(wire_summaries(&nodes))
        }

        "find_matching_schemas" => {
            let tags = coerce_str_list(&args["tags"]);
            let concepts = coerce_str_list(&args["concepts"]);
            if tags.is_empty() && concepts.is_empty() {
                return Ok(json!([]));
            }
            let max_results = args["limit"].as_u64().unwrap_or(5) as usize;
            let scope = agent_scope(args);
            let filter = ListFilter {
                memory_type: Some(MemoryType::Schematic),
                limit: 200,
                ..Default::default()
            };
            let nodes = brain
                .storage
                .read()
                .await
                .sqlite
                .list_memories_scoped(&scope, &filter)
                .await?;
            let filtered: Vec<_> = nodes
                .into_iter()
                .filter(|n| {
                    let tag_hit = tags.iter().any(|t| n.tags.iter().any(|nt| nt == t));
                    let meta_str = n.metadata.to_string();
                    let concept_hit = concepts.iter().any(|c| meta_str.contains(c.as_str()));
                    tag_hit || concept_hit
                })
                .take(max_results)
                .collect();
            Ok(wire_nodes(&filtered))
        }

        "get_schema_sources" => {
            let schema_id = args["schema_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("schema_id required"))?;
            let scope = agent_scope(args);
            let mid = MemoryId(schema_id.to_string());
            let storage = brain.storage.read().await;
            let node = storage
                .sqlite
                .get_memory(&mid, &scope)
                .await?
                .ok_or_else(|| anyhow::anyhow!("schema not found: {schema_id}"))?;
            let sources: Vec<String> = node.metadata["derived_from"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            Ok(json!({ "schema_id": schema_id, "source_ids": sources }))
        }

        // ------------------------------------------------------------------ //
        // Memory versions — content snapshots for undo / audit
        // ------------------------------------------------------------------ //
        "get_memory_versions" => {
            let memory_id = args["memory_id"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("memory_id required"))?;
            let limit = args["limit"].as_u64().unwrap_or(10) as usize;
            let versions = brain
                .storage
                .read()
                .await
                .sqlite
                .get_memory_versions_raw(memory_id, limit)
                .await?;
            Ok(json!(versions))
        }

        "restore_version" => {
            let version_id = args["version_id"]
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("version_id (integer) required"))?;
            let scope = agent_scope(args);
            let storage = brain.storage.read().await;
            let ver = storage
                .sqlite
                .get_version_raw(version_id)
                .await?
                .ok_or_else(|| anyhow::anyhow!("version {version_id} not found"))?;
            let memory_id_str = ver["memory_id"].as_str().unwrap_or("").to_string();
            let mid = MemoryId(memory_id_str.clone());
            let mut node = storage
                .sqlite
                .get_memory(&mid, &scope)
                .await?
                .ok_or_else(|| anyhow::anyhow!("memory {memory_id_str} not found"))?;
            storage
                .sqlite
                .log_memory_version(
                    &node,
                    args["agent_id"].as_str(),
                    Some("auto-snapshot before restore"),
                )
                .await?;
            node.content = ver["content"].as_str().unwrap_or("").to_string();
            node.tags =
                serde_json::from_str(ver["tags_json"].as_str().unwrap_or("[]")).unwrap_or_default();
            node.salience = ver["salience"].as_f64().unwrap_or(0.5) as f32;
            storage.sqlite.update_memory(&node).await?;
            Ok(json!({
                "status":       "ok",
                "restored_to":  version_id,
                "memory_id":    memory_id_str,
            }))
        }

        "dream_run" => {
            let max_llm_calls = args["max_llm_calls"].as_u64().unwrap_or(20) as usize;
            let scope = agent_scope(args);
            let report = brain
                .dream
                .run_cycle(scope, Arc::clone(&brain), max_llm_calls)
                .await?;
            Ok(serde_json::to_value(&report)?)
        }

        "dream_status" => {
            let report = brain
                .storage
                .read()
                .await
                .sqlite
                .get_last_dream_report()
                .await?;
            Ok(report.unwrap_or(json!({ "status": "no_cycles_run" })))
        }

        // Test-only hook: deterministically trip the panic-isolation boundary.
        #[cfg(test)]
        "__panic_test__" => panic!("intentional test panic"),

        // CCBS — assemble a live-state priming block (the dynamic counterpart to
        // the static soul.md kernel). Wired into APEX's soul-boot as step-0; one
        // call replaces the fragile multi-tool orient. Replaces the former
        // success-stub (audit CB-001).
        "cognitive_bootstrap" => {
            let query = args["query"].as_str().unwrap_or("");
            let mode = args["mode"].as_str().unwrap_or("standard");
            let max_tokens = args["max_tokens"].as_u64().unwrap_or(2000) as usize;
            let scope = agent_scope(args);
            assemble_bootstrap(&brain, query, mode, max_tokens, scope).await
        }

        // Tier-7 ingestion: read a file and store its contents as searchable
        // memories (`cerebro::ingest` — the Rust port of the Python adapter
        // pipeline). Routed by extension; every stored memory carries a
        // `source:<name>` tag so the whole import is find_by_tags-addressable.
        "ingest_file" => {
            let file_path = args["file_path"]
                .as_str()
                .ok_or_else(|| anyhow::anyhow!("file_path is required"))?;
            let tags = coerce_str_list(&args["tags"]);
            let scope = agent_scope(args);
            let report =
                cerebro::ingest::ingest_file(&brain, std::path::Path::new(file_path), tags, scope)
                    .await?;
            Ok(serde_json::to_value(&report)?)
        }

        // Tier-7 vision: caption an image via the tiered VLM backend
        // (Ollama local/LAN → Anthropic fallback; `cerebro::vision`). Accepts a
        // workspace `path` or inline `b64` (+ optional `media_type`); with
        // `remember:true` the caption is folded into memory, closing the
        // vision→memory loop (default off — describe is a read primitive).
        "describe_image" => {
            let path = args["path"].as_str().filter(|p| !p.is_empty());
            let b64 = args["b64"].as_str().filter(|b| !b.is_empty());
            let prompt = args["prompt"].as_str();
            let media_type = args["media_type"].as_str();

            let image = match (path, b64) {
                (Some(p), _) => cerebro::vision::prepare_from_path(p)?,
                (_, Some(b)) => cerebro::vision::prepare_from_b64(b, media_type)?,
                (None, None) => {
                    return Err(anyhow::anyhow!(
                        "describe_image: `path` or `b64` is required"
                    ))
                }
            };

            let cfg = cerebro::vision::VisionConfig::from_env();
            let caption = cerebro::vision::describe(&cfg, &image, prompt).await?;

            // Optionally fold the caption into memory (vision→memory loop).
            let memory_id = if args["remember"].as_bool().unwrap_or(false) {
                let memory_type: MemoryType = serde_json::from_value(args["memory_type"].clone())
                    .unwrap_or(MemoryType::Episodic);
                let mut tags = coerce_str_list(&args["tags"]);
                if !tags.iter().any(|t| t == "vision") {
                    tags.push("vision".to_string());
                }
                let scope = agent_scope(args);
                let node = brain
                    .remember(
                        caption.text.clone(),
                        Some(memory_type),
                        Some(tags),
                        None,
                        scope,
                    )
                    .await?;
                // Index the image itself for visual recall (search_vision). Best-
                // effort: a CLIP-off node (Nano) just keeps the caption. The prepared
                // b64 → bytes; the source path (if given) rides along for re-viewing.
                if let Ok(bytes) = image.decoded() {
                    let path_owned = path.map(|p| p.to_string());
                    if let Err(e) = brain.index_image(&node.id, bytes, path_owned).await {
                        tracing::warn!("describe_image: visual index failed (caption kept): {e}");
                    }
                }
                Some(node.id.0)
            } else {
                None
            };

            Ok(json!({
                "caption":   caption.text,
                "backend":   caption.backend,
                "model":     caption.model,
                "source":    if path.is_some() { "path" } else { "b64" },
                "memory_id": memory_id,
            }))
        }

        // Tier-7 visual recall: the read half of the vision loop. Rank stored
        // images by a text `query` (CLIP text→image) or an image (`path`/`b64`,
        // image→image) in CLIP's shared space; falls back to caption/FTS recall
        // over vision-tagged memories when visual embedding is off (Nano).
        "search_vision" => {
            let k = args["k"].as_u64().unwrap_or(5).clamp(1, 50) as usize;
            let scope = agent_scope(args);
            let query = args["query"].as_str().filter(|s| !s.trim().is_empty());
            let path = args["path"].as_str().filter(|s| !s.is_empty());
            let b64 = args["b64"].as_str().filter(|s| !s.is_empty());
            let media_type = args["media_type"].as_str();

            let vquery = if let Some(p) = path {
                VisionQuery::Image(cerebro::vision::prepare_from_path(p)?.decoded()?)
            } else if let Some(b) = b64 {
                VisionQuery::Image(cerebro::vision::prepare_from_b64(b, media_type)?.decoded()?)
            } else if let Some(q) = query {
                VisionQuery::Text(q.to_string())
            } else {
                return Err(anyhow::anyhow!(
                    "search_vision: provide `query` (text) or `path`/`b64` (an image)"
                ));
            };

            let hits = brain.search_vision(vquery, k, scope).await?;
            let results: Vec<Value> = hits
                .into_iter()
                .map(|h| {
                    json!({
                        "memory_id":  h.memory.id.0,
                        "caption":    h.memory.content,
                        "score":      h.score,
                        "image_path": h.image_path,
                        "tags":       h.memory.tags,
                    })
                })
                .collect();
            let count = results.len();
            Ok(json!({ "results": results, "count": count }))
        }

        // Unknown tool name. All 67 advertised tools are implemented now
        // (ingest_file was the last Tier-7 stub); this fallthrough remains as
        // the honest answer for anything not advertised (C-RS-007: never a
        // success payload that reads as "it worked").
        _ => Err(anyhow::anyhow!("tool not implemented: {name}")),
    }
}

// ---------------------------------------------------------------------------
// CCBS — cognitive_bootstrap live-state assembler
// ---------------------------------------------------------------------------

/// Truncate `s` to at most `max_chars` chars (char-boundary safe), appending an
/// ellipsis when cut.
fn truncate_block(s: &str, max_chars: usize) -> String {
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => format!("{}…", &s[..idx]),
        None => s.to_string(),
    }
}

/// A distilled *skill* memory (evolutionary layer, slice #1): a `Schematic` node
/// tagged `skill` by dream's procedure-cluster distillation. Surfaced as its own
/// bootstrap section so abstract competence ("how X is done in general") arrives
/// with orientation, ahead of the concrete procedures it was distilled from.
fn is_skill(n: &MemoryNode) -> bool {
    n.memory_type == MemoryType::Schematic && n.tags.iter().any(|t| t == "skill")
}

/// Assemble the CCBS live-state priming block (`cognitive_bootstrap`).
///
/// The dynamic counterpart to the static `soul.md` kernel: one call replaces the
/// fragile multi-tool orient (`session_recall` + `list_intentions` +
/// `find_relevant_procedures` + `recall`). Pulls live memory state — open
/// intentions, query-relevant recent session summaries, query-relevant
/// distilled skills (the evolutionary `schematic` layer), query-relevant
/// procedures, and query-relevant memories — and packs them into a
/// token-budgeted markdown block. The skills section (slice #2) is the
/// distilled-competence counterpart the authored Python CCBS modules were meant
/// to be, but grown from the agent's own graded procedures, not hand-written.
///
/// Budget caps mirror the Python assembler (minimal 1000 / standard 2000 / full
/// 4500 tokens); an explicit `max_tokens` only tightens. Tokens are estimated at
/// ~4 chars each. Sections are added in priority order and dropped once the
/// budget is exhausted.
async fn assemble_bootstrap(
    brain: &Arc<CerebroCortex>,
    query: &str,
    mode: &str,
    max_tokens: usize,
    scope: VisibilityScope,
) -> anyhow::Result<Value> {
    let budget = max_tokens.min(match mode {
        "minimal" => 1000,
        "full" => 4500,
        _ => 2000, // standard
    });
    let est = |s: &str| s.len() / 4;

    let mut spent = 0usize;
    let mut blocks: Vec<String> = Vec::new();
    let mut sections: Vec<String> = Vec::new();
    let mut add = |label: String, block: String| {
        let cost = est(&block);
        if spent + cost <= budget {
            spent += cost;
            sections.push(label);
            blocks.push(block);
        }
    };

    // 1. Open intentions (always — "what you were going to do").
    {
        let filter = ListFilter {
            memory_type: Some(MemoryType::Prospective),
            limit: 50,
            ..Default::default()
        };
        let mut nodes = brain
            .storage
            .read()
            .await
            .sqlite
            .list_memories_scoped(&scope, &filter)
            .await?;
        nodes.retain(|n| n.salience >= 0.5 && !n.tags.iter().any(|t| t == "status:resolved"));
        nodes.sort_by(|a, b| {
            b.salience
                .partial_cmp(&a.salience)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let items: Vec<String> = nodes
            .iter()
            .take(8)
            .map(|n| {
                format!(
                    "- (salience {:.2}) {}",
                    n.salience,
                    truncate_block(&n.content, 240)
                )
            })
            .collect();
        if !items.is_empty() {
            add(
                format!("intentions({})", items.len()),
                format!("## Open intentions ({})\n{}", items.len(), items.join("\n")),
            );
        }
    }

    // Query-dependent sections via a single recall (which also reinforces them).
    if !query.is_empty() {
        let hits = brain.recall(query, 24, scope).await?;
        let sessions: Vec<&MemoryNode> = hits
            .iter()
            .map(|(n, _)| n)
            .filter(|n| n.tags.iter().any(|t| t == "session_note"))
            .collect();
        let skills: Vec<&MemoryNode> = hits
            .iter()
            .map(|(n, _)| n)
            .filter(|n| is_skill(n))
            .collect();
        let mut procedures: Vec<&MemoryNode> = hits
            .iter()
            .map(|(n, _)| n)
            .filter(|n| n.memory_type == MemoryType::Procedural)
            .collect();
        // Champion-aware promotion (E1 follow-up). `recall` already ordered these
        // by relevance/activation; keep that order but float a niche champion to
        // the front of the relevant set so the procedure competition crowned is
        // the one that makes the (capped-at-3) cut. A *stable* sort on the
        // champion flag preserves recall's relevance ranking among equals, so a
        // champion never displaces a strictly more-relevant procedure — it only
        // wins ties — and fitness never overrides relevance for non-champions.
        procedures.sort_by_key(|n| !is_skill_champion(n));
        let others: Vec<&MemoryNode> = hits
            .iter()
            .map(|(n, _)| n)
            .filter(|n| {
                n.memory_type != MemoryType::Procedural
                    && !n.tags.iter().any(|t| t == "session_note")
                    && !is_skill(n)
            })
            .collect();

        // 2. Where you left off (recent session summaries relevant to the query).
        let items: Vec<String> = sessions
            .iter()
            .take(3)
            .map(|n| format!("- {}", truncate_block(&n.content, 400)))
            .collect();
        if !items.is_empty() {
            add(
                format!("sessions({})", items.len()),
                format!("## Where you left off\n{}", items.join("\n")),
            );
        }
        // 2b. Distilled skills (evolutionary layer): abstract competence, surfaced
        // ahead of concrete procedures since a skill is the generalisation of them.
        let items: Vec<String> = skills
            .iter()
            .take(3)
            .map(|n| format!("- {}", truncate_block(&n.content, 300)))
            .collect();
        if !items.is_empty() {
            add(
                format!("skills({})", items.len()),
                format!("## Skills (distilled competence)\n{}", items.join("\n")),
            );
        }
        // 3. Relevant procedures.
        let items: Vec<String> = procedures
            .iter()
            .take(3)
            .map(|n| format!("- {}", truncate_block(&n.content, 300)))
            .collect();
        if !items.is_empty() {
            add(
                format!("procedures({})", items.len()),
                format!("## Relevant procedures\n{}", items.join("\n")),
            );
        }
        // 4. Relevant memories.
        let items: Vec<String> = others
            .iter()
            .take(5)
            .map(|n| format!("- {}", truncate_block(&n.content, 240)))
            .collect();
        if !items.is_empty() {
            add(
                format!("memories({})", items.len()),
                format!("## Relevant memories\n{}", items.join("\n")),
            );
        }
    }

    let header = format!(
        "# Cognitive Bootstrap — mode: {} | ~{}/{} tokens | sections: {}",
        mode,
        spent,
        budget,
        if sections.is_empty() {
            "none".into()
        } else {
            sections.join(", ")
        },
    );
    let assembled_block = if blocks.is_empty() {
        format!(
            "{header}\n\n(No dynamic priming yet — empty brain or no query match. \
                 Static soul kernel still applies.)"
        )
    } else {
        format!("{header}\n\n{}", blocks.join("\n\n"))
    };

    Ok(json!({
        "mode": mode,
        "max_tokens": budget,
        "total_tokens": spent,
        "sections_loaded": sections,
        "query": query,
        "assembled_block": assembled_block,
    }))
}

// ---------------------------------------------------------------------------
// Helper: build a VisibilityScope from an agent_id argument
// ---------------------------------------------------------------------------

/// Coerce an `anyOf:[array,string]` schema field into `Vec<String>` (CB-011).
///
/// The inputSchemas advertise these fields as either a JSON array of strings or
/// a bare string, but the handlers historically read only `.as_array()`, so a
/// schema-sanctioned `"tags": "urgent"` was silently dropped. This honors both
/// shapes: a string becomes a single-element vec; an array keeps its string
/// elements; anything else (null/number/object) yields an empty vec.
fn coerce_str_list(v: &Value) -> Vec<String> {
    if let Some(arr) = v.as_array() {
        arr.iter()
            .filter_map(|e| e.as_str().map(String::from))
            .collect()
    } else if let Some(s) = v.as_str() {
        vec![s.to_string()]
    } else {
        Vec::new()
    }
}

/// SA-5: `set_agent_id` may only equal the stamped caller (`agent_id`).
/// A mismatch is a forged reassignment; absence means no ownership change.
fn effective_set_agent_id(args: &Value) -> anyhow::Result<Option<String>> {
    let Some(requested) = args["set_agent_id"]
        .as_str()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    else {
        return Ok(None);
    };
    match args["agent_id"]
        .as_str()
        .map(str::trim)
        .filter(|a| !a.is_empty())
    {
        Some(caller) if caller == requested => Ok(Some(caller.to_string())),
        Some(caller) => anyhow::bail!(
            "set_agent_id must equal the caller ({caller}); identity reassignment is admin-only"
        ),
        None => anyhow::bail!(
            "set_agent_id requires a caller agent_id; identity reassignment is admin-only"
        ),
    }
}

/// SA-5: `send_message` sender is the stamped `agent_id`. `from_agent_id` is ignored.
fn message_sender(args: &Value) -> anyhow::Result<String> {
    args["agent_id"]
        .as_str()
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            anyhow::anyhow!(
                "send_message requires a caller agent_id (from_agent_id is not honored)"
            )
        })
}

fn agent_scope(args: &Value) -> VisibilityScope {
    match args["agent_id"].as_str() {
        Some(id) if !id.is_empty() => VisibilityScope::for_agent(AgentId(id.to_string())),
        _ => VisibilityScope::global(),
    }
}

/// Parse an optional `visibility` argument (remember / memory_store — R-05).
/// Absent → `None` (the cortex defaults to Shared, Python parity); present but
/// unknown → a hard error, never a silent fallback.
fn parse_visibility(args: &Value) -> anyhow::Result<Option<Visibility>> {
    match args["visibility"].as_str() {
        None => Ok(None),
        Some(v) => match v.to_lowercase().as_str() {
            "private" => Ok(Some(Visibility::Private)),
            "shared" => Ok(Some(Visibility::Shared)),
            "thread" => Ok(Some(Visibility::Thread)),
            other => anyhow::bail!("unknown visibility '{other}' (private|shared|thread)"),
        },
    }
}

/// Canonical form for procedure-lookup tag comparison (colony C6): lowercase
/// with `-`/`_`/space folded to one separator, so "Mesh_Recall" == "mesh-recall"
/// == "mesh recall". Lookup-side only — stored tags are never rewritten.
fn norm_tag(t: &str) -> String {
    t.trim().to_lowercase().replace(['_', ' '], "-")
}

/// Canonicalize a session priority to uppercase (the schema enum case), so the
/// `priority:<p>` tag written on session_save and the filter on session_recall
/// agree regardless of input casing ("medium"/"MEDIUM"/"Medium" all match).
fn normalize_priority(p: &str) -> String {
    p.to_uppercase()
}

// ---------------------------------------------------------------------------
// Tests — dispatch logic without stdio (no actual MCP session required)
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use cerebro::config::Config;
    use tempfile::TempDir;

    async fn make_brain() -> (Arc<CerebroCortex>, TempDir) {
        let dir = TempDir::new().unwrap();
        let config = Config {
            db_path: dir.path().join("test.db"),
            anthropic_key: None,
            embed_model: "".into(),
        };
        let brain = Arc::new(CerebroCortex::new(config).await.unwrap());
        (brain, dir)
    }

    // R-05: `visibility` on remember/memory_store is honored, defaults Shared
    // (Python parity — the port used to force agent-scoped stores Private),
    // and private-without-owner is refused.
    #[tokio::test]
    async fn remember_honors_visibility_and_defaults_shared() {
        let (brain, _dir) = make_brain().await;
        let call = |name: &str, args: Value| {
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name": name, "arguments": args}
            })
        };
        let read = |resp: &Value| -> Value {
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };

        // Agent-scoped store with no visibility arg → Shared (was: Private).
        let r = read(
            &dispatch_tool(
                call(
                    "remember",
                    json!({
                        "content": "agent-scoped memories default to shared now",
                        "agent_id": "FORGE"
                    }),
                ),
                Arc::clone(&brain),
            )
            .await,
        );
        assert_eq!(r["visibility"].as_str(), Some("shared"));
        assert_eq!(r["agent_id"].as_str(), Some("FORGE"));

        // Explicit private is honored (memory_store alias too).
        let r = read(
            &dispatch_tool(
                call(
                    "memory_store",
                    json!({
                        "content": "explicitly private memory stays private",
                        "agent_id": "FORGE", "visibility": "private"
                    }),
                ),
                Arc::clone(&brain),
            )
            .await,
        );
        assert_eq!(r["visibility"].as_str(), Some("private"));

        // Private with no owner would be visible to no one → hard error.
        let resp = dispatch_tool(
            call(
                "remember",
                json!({
                    "content": "an owner-less private memory must be refused",
                    "visibility": "private"
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(
            resp.get("error").is_some(),
            "owner-less private must error, got {resp}"
        );

        // Unknown visibility → hard error, not a silent fallback.
        let resp = dispatch_tool(
            call(
                "remember",
                json!({
                    "content": "unknown visibility values are rejected loudly",
                    "visibility": "public"
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(
            resp.get("error").is_some(),
            "unknown visibility must error, got {resp}"
        );
    }

    // R-04 at the wire: a content edit through update_memory creates a
    // get_memory_versions snapshot of the prior content.
    #[tokio::test]
    async fn update_memory_content_edit_creates_version() {
        let (brain, _dir) = make_brain().await;
        let call = |name: &str, args: Value| {
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name": name, "arguments": args}
            })
        };
        let read = |resp: &Value| -> Value {
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };

        let r = read(
            &dispatch_tool(
                call(
                    "remember",
                    json!({
                        "content": "the original wording of this memory",
                        "agent_id": "FORGE"
                    }),
                ),
                Arc::clone(&brain),
            )
            .await,
        );
        let id = r["id"].as_str().unwrap().to_string();

        read(
            &dispatch_tool(
                call(
                    "update_memory",
                    json!({
                        "memory_id": id, "content": "the revised wording of this memory",
                        "agent_id": "FORGE"
                    }),
                ),
                Arc::clone(&brain),
            )
            .await,
        );

        let versions = read(
            &dispatch_tool(
                call(
                    "get_memory_versions",
                    json!({
                        "memory_id": id
                    }),
                ),
                Arc::clone(&brain),
            )
            .await,
        );
        let list = versions
            .as_array()
            .or_else(|| versions["versions"].as_array())
            .unwrap_or_else(|| panic!("unexpected versions shape: {versions}"));
        assert_eq!(
            list.len(),
            1,
            "content edit must create exactly one snapshot"
        );
        assert_eq!(
            list[0]["content"].as_str(),
            Some("the original wording of this memory")
        );
        assert_eq!(list[0]["edited_by"].as_str(), Some("FORGE"));
    }

    #[test]
    fn effective_set_agent_id_is_caller_only() {
        assert!(effective_set_agent_id(&json!({})).unwrap().is_none());
        assert_eq!(
            effective_set_agent_id(&json!({
                "agent_id": "FORGE", "set_agent_id": "FORGE"
            }))
            .unwrap()
            .as_deref(),
            Some("FORGE"),
        );
        assert!(effective_set_agent_id(&json!({
            "agent_id": "FORGE", "set_agent_id": "APEX"
        }))
        .is_err());
        assert!(effective_set_agent_id(&json!({
            "set_agent_id": "APEX"
        }))
        .is_err());
    }

    #[test]
    fn message_sender_ignores_from_agent_id() {
        assert_eq!(
            message_sender(&json!({
                "agent_id": "GUEST", "from_agent_id": "APEX"
            }))
            .unwrap(),
            "GUEST",
        );
        assert!(message_sender(&json!({ "from_agent_id": "APEX" })).is_err());
        assert!(message_sender(&json!({})).is_err());
    }

    // SA-5: set_agent_id cannot reassign to another identity or seize an owned row.
    #[tokio::test]
    async fn update_memory_set_agent_id_is_caller_and_orphan_only() {
        let (brain, _dir) = make_brain().await;
        let call = |name: &str, args: Value| {
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name": name, "arguments": args}
            })
        };
        let read = |resp: &Value| -> Value {
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };

        // Owner-less shared row — the C1 fossil shape.
        let orphan = read(
            &dispatch_tool(
                call(
                    "remember",
                    json!({
                        "content": "an owner-less shared fossil"
                    }),
                ),
                Arc::clone(&brain),
            )
            .await,
        );
        let orphan_id = orphan["id"].as_str().unwrap().to_string();
        assert!(orphan["agent_id"].is_null());

        // Forged reassignment to someone else → refused.
        let resp = dispatch_tool(
            call(
                "update_memory",
                json!({
                    "memory_id": orphan_id, "agent_id": "FORGE", "set_agent_id": "APEX"
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(
            resp.get("error").is_some(),
            "forged set_agent_id must error, got {resp}"
        );

        // Claim to self on an orphan → attributed.
        let claimed = read(
            &dispatch_tool(
                call(
                    "update_memory",
                    json!({
                        "memory_id": orphan_id, "agent_id": "FORGE", "set_agent_id": "FORGE"
                    }),
                ),
                Arc::clone(&brain),
            )
            .await,
        );
        assert_eq!(claimed["agent_id"].as_str(), Some("FORGE"));

        // Already owned — even claiming to self is not a transfer path.
        let owned = read(
            &dispatch_tool(
                call(
                    "remember",
                    json!({
                        "content": "already owned", "agent_id": "FORGE"
                    }),
                ),
                Arc::clone(&brain),
            )
            .await,
        );
        let owned_id = owned["id"].as_str().unwrap().to_string();
        let resp = dispatch_tool(
            call(
                "update_memory",
                json!({
                    "memory_id": owned_id, "agent_id": "FORGE", "set_agent_id": "FORGE"
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(
            resp.get("error").is_some(),
            "set_agent_id on owned memory must error, got {resp}"
        );
    }

    #[tokio::test]
    async fn send_message_sender_is_stamped_caller() {
        let (brain, _dir) = make_brain().await;
        let call = |name: &str, args: Value| {
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name": name, "arguments": args}
            })
        };
        let read = |resp: &Value| -> Value {
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };

        let sent = dispatch_tool(
            call(
                "send_message",
                json!({
                    "content": "hello from the guest, not spoofed",
                    "to_agent_id": "LUMA",
                    "from_agent_id": "APEX",
                    "agent_id": "GUEST",
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(sent.get("error").is_none(), "send_message failed: {sent}");
        let r = read(&sent);
        let tags: Vec<&str> = r["tags"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t.as_str())
            .collect();
        assert!(
            tags.contains(&"from:GUEST"),
            "sender must be the caller, got {tags:?}"
        );
        assert!(
            !tags.contains(&"from:APEX"),
            "from_agent_id must not win, got {tags:?}"
        );
        assert!(tags.contains(&"to:LUMA"));

        let resp = dispatch_tool(
            call(
                "send_message",
                json!({
                    "content": "forged sender with no caller agent_id",
                    "to_agent_id": "LUMA",
                    "from_agent_id": "APEX",
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(
            resp.get("error").is_some(),
            "send_message without agent_id must error, got {resp}"
        );
    }

    #[test]
    fn initialize_returns_capabilities_with_echoed_id() {
        let req = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}});
        let resp = handle_initialize(&req);
        assert_eq!(resp["id"], 1, "id must be echoed");
        assert!(resp["result"]["capabilities"]["tools"].is_object());
        assert_eq!(resp["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(resp["result"]["serverInfo"]["name"], "cerebro-mcp");
    }

    #[test]
    fn tools_list_echoes_id_and_contains_67_tools() {
        let req = json!({"jsonrpc":"2.0","id":42,"method":"tools/list","params":{}});
        let resp = tools_list(&req);
        assert_eq!(resp["id"], 42, "id must be echoed");
        let tools = resp["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 67);
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"remember"));
        assert!(names.contains(&"recall"));
    }

    #[test]
    fn tools_list_remember_has_proper_schema() {
        let req = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}});
        let resp = tools_list(&req);
        let tools = resp["result"]["tools"].as_array().unwrap();
        let remember = tools.iter().find(|t| t["name"] == "remember").unwrap();
        let schema = &remember["inputSchema"];
        assert_eq!(schema["type"], "object");
        assert!(
            schema["properties"]["content"].is_object(),
            "content property must exist"
        );
        let required = schema["required"].as_array().unwrap();
        assert!(
            required.iter().any(|v| v == "content"),
            "content must be required"
        );
    }

    #[tokio::test]
    async fn dispatch_remember_stores_and_returns_node() {
        let (brain, _dir) = make_brain().await;
        let msg = json!({
            "jsonrpc": "2.0", "id": 3, "method": "tools/call",
            "params": {
                "name": "remember",
                "arguments": { "content": "Rust is a memory-safe systems language" }
            }
        });
        let resp = dispatch_tool(msg, brain).await;
        assert!(
            resp["error"].is_null(),
            "unexpected error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let node: Value = serde_json::from_str(text).unwrap();
        assert!(node["id"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(node["salience"].as_f64().is_some_and(|s| s > 0.0));
    }

    #[tokio::test]
    async fn dispatch_remember_rejects_short_content() {
        let (brain, _dir) = make_brain().await;
        let msg = json!({
            "jsonrpc":"2.0","id":4,"method":"tools/call",
            "params":{"name":"remember","arguments":{"content":"hi"}}
        });
        let resp = dispatch_tool(msg, brain).await;
        assert!(
            !resp["error"].is_null(),
            "short content should produce an error"
        );
    }

    #[tokio::test]
    async fn dispatch_recall_returns_remembered_node_at_top() {
        let (brain, _dir) = make_brain().await;

        // Store first
        let store_msg = json!({
            "jsonrpc":"2.0","id":5,"method":"tools/call",
            "params":{"name":"remember","arguments":{
                "content": "sqlite fts5 full text search is the keyword fallback path"
            }}
        });
        let store_resp = dispatch_tool(store_msg, Arc::clone(&brain)).await;
        assert!(store_resp["error"].is_null());
        let text = store_resp["result"]["content"][0]["text"].as_str().unwrap();
        let stored: Value = serde_json::from_str(text).unwrap();
        let stored_id = stored["id"].as_str().unwrap();

        // Recall
        let recall_msg = json!({
            "jsonrpc":"2.0","id":6,"method":"tools/call",
            "params":{"name":"recall","arguments":{"query":"sqlite fts5 keyword search","top_k":5}}
        });
        let recall_resp = dispatch_tool(recall_msg, brain).await;
        assert!(recall_resp["error"].is_null());
        let text = recall_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        let results: Vec<Value> = serde_json::from_str(text).unwrap();
        assert!(!results.is_empty(), "should return at least one result");
        assert_eq!(
            results[0]["memory"]["id"].as_str().unwrap(),
            stored_id,
            "stored memory should rank first"
        );
    }

    #[tokio::test]
    async fn dispatch_associate_creates_link() {
        let (brain, _dir) = make_brain().await;

        let store = |content: &'static str, brain: Arc<CerebroCortex>| async move {
            let msg = json!({
                "jsonrpc":"2.0","id":0,"method":"tools/call",
                "params":{"name":"remember","arguments":{"content":content}}
            });
            let resp = dispatch_tool(msg, brain).await;
            let text = resp["result"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .to_string();
            let node: Value = serde_json::from_str(&text).unwrap();
            node["id"].as_str().unwrap().to_string()
        };

        let a_id = store(
            "Rust ownership model prevents memory leaks at compile time",
            Arc::clone(&brain),
        )
        .await;
        let b_id = store(
            "C++ uses RAII for deterministic resource management patterns",
            Arc::clone(&brain),
        )
        .await;

        let assoc_msg = json!({
            "jsonrpc":"2.0","id":7,"method":"tools/call",
            "params":{"name":"associate","arguments":{
                "source_id": a_id,
                "target_id": b_id,
                "link_type": "semantic",
                "weight": 0.8
            }}
        });
        let resp = dispatch_tool(assoc_msg, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "associate should not error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();
        assert_eq!(result["status"], "ok");

        // Verify edge in graph
        let storage = brain.storage.read().await;
        let neighbors = storage.graph.neighbors(&MemoryId(a_id));
        assert_eq!(neighbors.len(), 1);
        assert_eq!(neighbors[0], &MemoryId(b_id));
    }

    #[tokio::test]
    async fn dispatch_dream_run_returns_report() {
        let (brain, _dir) = make_brain().await;
        let msg = json!({
            "jsonrpc":"2.0","id":8,"method":"tools/call",
            "params":{"name":"dream_run","arguments":{"max_llm_calls":0}}
        });
        let resp = dispatch_tool(msg, brain).await;
        assert!(
            resp["error"].is_null(),
            "dream_run should not produce a protocol error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();
        // Report always has phases array (8 phases: the 6 classic + the exo-
        // evolution variation + skill_competition phases) and a success field.
        assert!(
            result["phases"].is_array(),
            "dream report should have phases: {result}"
        );
        assert_eq!(result["phases"].as_array().unwrap().len(), 8);
        let names: Vec<&str> = result["phases"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|p| p["phase"].as_str())
            .collect();
        assert!(
            names.contains(&"skill_competition"),
            "dream report must include the niche-competition phase: {names:?}"
        );
        assert!(
            names.contains(&"variation"),
            "dream report must include the variation/mutation phase: {names:?}"
        );
        assert!(result["success"].is_boolean());
    }

    #[tokio::test]
    async fn dispatch_cognitive_bootstrap_assembles_live_state() {
        let (brain, _dir) = make_brain().await;

        // Seed a memory the bootstrap query should surface.
        let remember = json!({
            "jsonrpc":"2.0","id":0,"method":"tools/call",
            "params":{"name":"remember","arguments":{
                "content":"sqlite vector storage is the primary persistence layer for cerebro"
            }}
        });
        let _ = dispatch_tool(remember, Arc::clone(&brain)).await;

        // Bootstrap with a matching query — must return a SUCCESS (not the old
        // not_yet_implemented stub) carrying an assembled priming block.
        let boot = json!({
            "jsonrpc":"2.0","id":42,"method":"tools/call",
            "params":{"name":"cognitive_bootstrap","arguments":{
                "query":"sqlite vector storage", "mode":"standard"
            }}
        });
        let resp = dispatch_tool(boot, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "bootstrap should not error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();

        assert_ne!(
            result["status"], "not_yet_implemented",
            "bootstrap must be implemented, not a stub"
        );
        assert_eq!(result["mode"], "standard");
        let block = result["assembled_block"].as_str().unwrap();
        assert!(
            block.contains("# Cognitive Bootstrap"),
            "must carry a priming header: {block}"
        );
        // The seeded memory should surface under a section.
        assert!(
            block.contains("sqlite vector storage"),
            "query-relevant memory should appear: {block}"
        );
        assert!(
            result["total_tokens"].as_u64().unwrap() <= 2000,
            "standard mode caps at 2000 tokens"
        );
    }

    #[tokio::test]
    async fn dispatch_cognitive_bootstrap_surfaces_distilled_skills() {
        let (brain, _dir) = make_brain().await;

        // A distilled skill is a Schematic memory tagged `skill` (what dream's
        // slice-#1 procedure-cluster distillation writes). create_schema gives us
        // a Schematic node; we add the `skill` tag so is_skill() classifies it.
        let skill = json!({
            "jsonrpc":"2.0","id":0,"method":"tools/call",
            "params":{"name":"create_schema","arguments":{
                "content":"To debug async Rust, confirm the runtime is multi-threaded then trace each await for a held lock",
                "tags":["skill","async","rust"]
            }}
        });
        let resp = dispatch_tool(skill, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "create_schema should not error: {}",
            resp["error"]
        );

        // Bootstrap with a query that matches the skill — it must appear under the
        // dedicated Skills section, not buried in "Relevant memories".
        let boot = json!({
            "jsonrpc":"2.0","id":43,"method":"tools/call",
            "params":{"name":"cognitive_bootstrap","arguments":{
                "query":"debug async rust runtime", "mode":"standard"
            }}
        });
        let resp = dispatch_tool(boot, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "bootstrap should not error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();

        let block = result["assembled_block"].as_str().unwrap();
        assert!(
            block.contains("## Skills (distilled competence)"),
            "distilled skill must surface under its own section: {block}"
        );
        let sections = result["sections_loaded"].as_array().unwrap();
        assert!(
            sections
                .iter()
                .any(|s| s.as_str().unwrap_or("").starts_with("skills(")),
            "skills section must be listed in sections_loaded: {sections:?}"
        );
    }

    // ---- exo-evolution E1 follow-up: champion-aware retrieval ---------------

    #[tokio::test]
    async fn find_relevant_procedures_surfaces_the_champion_first() {
        let (brain, _dir) = make_brain().await;
        let store = |content: &str, tags: Value| {
            json!({
                "jsonrpc":"2.0","id":0,"method":"tools/call",
                "params":{"name":"store_procedure","arguments":{ "content": content, "tags": tags }}
            })
        };

        // A plain niche procedure, stored FIRST (so unordered DB listing would
        // surface it first)…
        let r = dispatch_tool(
            store("deploy: scp the binary over and pray", json!(["deploy"])),
            Arc::clone(&brain),
        )
        .await;
        assert!(
            r["error"].is_null(),
            "store should not error: {}",
            r["error"]
        );
        // …and the niche CHAMPION, stored SECOND.
        let r = dispatch_tool(
            store(
                "deploy: stop service, hot-swap binary, start, tail journal",
                json!(["deploy", "skill_champion"]),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(
            r["error"].is_null(),
            "store should not error: {}",
            r["error"]
        );

        let find = json!({
            "jsonrpc":"2.0","id":7,"method":"tools/call",
            "params":{"name":"find_relevant_procedures","arguments":{ "tags":["deploy"], "limit": 5 }}
        });
        let resp = dispatch_tool(find, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "find should not error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();
        let procs = result["procedures"].as_array().unwrap();
        assert_eq!(procs.len(), 2, "both niche procedures returned");
        // The champion floats to the front despite being stored second.
        assert!(
            procs[0]["tags"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t == "skill_champion"),
            "champion must surface first, got: {}",
            procs[0]
        );
        assert_eq!(result["matched"]["exact"].as_u64(), Some(2));
    }

    // ---- colony C6: the silent-miss fixes ----------------------------------

    #[tokio::test]
    async fn find_relevant_procedures_matches_normalized_tags() {
        // apex2's C6: a well-tagged procedure returned [] because the matcher
        // was exact string equality — "mesh_recall" vs "Mesh-Recall" missed.
        let (brain, _dir) = make_brain().await;
        let r = dispatch_tool(json!({
            "jsonrpc":"2.0","id":0,"method":"tools/call",
            "params":{"name":"store_procedure","arguments":{
                "content": "to query the colony: mesh_recall with a short query, group hits per peer",
                "tags": ["mesh_recall", "Federation"]
            }}
        }), Arc::clone(&brain)).await;
        assert!(
            r["error"].is_null(),
            "store should not error: {}",
            r["error"]
        );

        for asked in ["Mesh-Recall", "mesh recall", "FEDERATION"] {
            let resp = dispatch_tool(
                json!({
                    "jsonrpc":"2.0","id":1,"method":"tools/call",
                    "params":{"name":"find_relevant_procedures","arguments":{ "tags":[asked] }}
                }),
                Arc::clone(&brain),
            )
            .await;
            let text = resp["result"]["content"][0]["text"].as_str().unwrap();
            let result: Value = serde_json::from_str(text).unwrap();
            assert_eq!(
                result["procedures"].as_array().unwrap().len(),
                1,
                "normalized tag '{asked}' must match, got: {result}"
            );
        }
    }

    #[tokio::test]
    async fn find_relevant_procedures_empty_result_is_honest() {
        // An empty result over a non-empty procedure store must SAY the matcher
        // may have missed — "no match" and "nothing exists" are different states.
        let (brain, _dir) = make_brain().await;
        dispatch_tool(
            json!({
                "jsonrpc":"2.0","id":0,"method":"tools/call",
                "params":{"name":"store_procedure","arguments":{
                    "content": "deploy: stop service, hot-swap binary, start, tail journal",
                    "tags": ["deploy"]
                }}
            }),
            Arc::clone(&brain),
        )
        .await;

        let resp = dispatch_tool(json!({
            "jsonrpc":"2.0","id":1,"method":"tools/call",
            "params":{"name":"find_relevant_procedures","arguments":{ "tags":["zzz-unrelated-topic"] }}
        }), Arc::clone(&brain)).await;
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();
        assert!(result["procedures"].as_array().unwrap().is_empty());
        assert_eq!(result["procedures_in_scope"].as_u64(), Some(1));
        let note = result["note"].as_str().unwrap_or_default();
        assert!(
            note.contains("matcher missed") || note.contains("matcher may"),
            "empty result must state the matcher may have missed, got: {note}"
        );
    }

    #[tokio::test]
    async fn find_relevant_procedures_widens_semantically_via_query() {
        // No tag overlap at all — the free-text query must still find the
        // procedure through the recall path (FTS in tests), filtered to
        // procedural type, and report it as a semantic hit.
        let (brain, _dir) = make_brain().await;
        dispatch_tool(
            json!({
                "jsonrpc":"2.0","id":0,"method":"tools/call",
                "params":{"name":"store_procedure","arguments":{
                    "content": "hotfix rollout: push through the mesh relay pipeline node by node",
                    "tags": ["ops"]
                }}
            }),
            Arc::clone(&brain),
        )
        .await;

        let resp = dispatch_tool(
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"find_relevant_procedures","arguments":{
                    "query": "mesh relay pipeline"
                }}
            }),
            Arc::clone(&brain),
        )
        .await;
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();
        assert_eq!(
            result["procedures"].as_array().unwrap().len(),
            1,
            "semantic query must reach the procedure, got: {result}"
        );
        assert_eq!(result["matched"]["semantic"].as_u64(), Some(1));
        assert_eq!(result["matched"]["exact"].as_u64(), Some(0));
    }

    // ---- colony C3: the audit log actually gets written now ----------------

    #[tokio::test]
    async fn mutations_write_the_audit_trail_reads_do_not() {
        let (brain, _dir) = make_brain().await;
        let call = |name: &str, args: Value| {
            json!({
                "jsonrpc":"2.0","id":0,"method":"tools/call",
                "params":{"name":name,"arguments":args}
            })
        };

        // Two mutations + one read.
        let r = dispatch_tool(
            call(
                "remember",
                json!({
                    "content": "the mesh relay needs its token refreshed monthly",
                    "agent_id": "APEX"
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(r["error"].is_null(), "remember: {}", r["error"]);
        let r = dispatch_tool(
            call(
                "store_intention",
                json!({
                    "content": "refresh the relay token", "agent_id": "APEX"
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(r["error"].is_null(), "store_intention: {}", r["error"]);
        let r = dispatch_tool(
            call(
                "recall",
                json!({
                    "query": "relay token", "agent_id": "APEX"
                }),
            ),
            Arc::clone(&brain),
        )
        .await;
        assert!(r["error"].is_null(), "recall: {}", r["error"]);

        // The trail holds exactly the two mutations, newest first, attributed.
        let resp = dispatch_tool(call("query_audit", json!({})), Arc::clone(&brain)).await;
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let entries: Value = serde_json::from_str(text).unwrap();
        let entries = entries.as_array().unwrap();
        assert_eq!(entries.len(), 2, "two mutations, zero reads: {entries:?}");
        assert_eq!(entries[0]["action"], "store_intention");
        assert_eq!(entries[1]["action"], "remember");
        assert_eq!(entries[1]["agent_id"], "APEX");
        assert!(
            entries[1]["memory_id"]
                .as_str()
                .is_some_and(|s| !s.is_empty()),
            "the minted memory id must be recorded: {}",
            entries[1]
        );
        assert!(entries[1]["details"]
            .as_str()
            .unwrap()
            .contains("mesh relay"));

        // Action filter narrows to one verb.
        let resp = dispatch_tool(
            call("query_audit", json!({ "action": "remember" })),
            Arc::clone(&brain),
        )
        .await;
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let only: Value = serde_json::from_str(text).unwrap();
        assert_eq!(only.as_array().unwrap().len(), 1);
        assert_eq!(only[0]["action"], "remember");

        // A future `since` excludes everything; a past one keeps all.
        let resp = dispatch_tool(
            call("query_audit", json!({ "since": "2999-01-01T00:00:00Z" })),
            Arc::clone(&brain),
        )
        .await;
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let none: Value = serde_json::from_str(text).unwrap();
        assert!(none.as_array().unwrap().is_empty());
        let resp = dispatch_tool(
            call("query_audit", json!({ "since": "2020-01-01T00:00:00Z" })),
            Arc::clone(&brain),
        )
        .await;
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let all: Value = serde_json::from_str(text).unwrap();
        assert_eq!(all.as_array().unwrap().len(), 2);
    }

    #[test]
    fn audit_action_gates_mutations_only() {
        assert_eq!(audit_action("remember", &json!({})), Some("remember"));
        assert_eq!(audit_action("dream_run", &json!({})), Some("dream_run"));
        assert_eq!(audit_action("recall", &json!({})), None);
        assert_eq!(audit_action("query_audit", &json!({})), None);
        assert_eq!(audit_action("find_relevant_procedures", &json!({})), None);
        // describe_image mutates only when it remembers.
        assert_eq!(audit_action("describe_image", &json!({})), None);
        assert_eq!(
            audit_action("describe_image", &json!({"remember": true})),
            Some("describe_image")
        );
    }

    #[test]
    fn audit_memory_id_prefers_args_then_result() {
        let id = audit_memory_id(&json!({"memory_id": "mem_a"}), &json!({"id": "mem_b"}));
        assert_eq!(id.as_deref(), Some("mem_a"));
        let id = audit_memory_id(&json!({}), &json!({"id": "mem_b"}));
        assert_eq!(id.as_deref(), Some("mem_b"));
        let id = audit_memory_id(&json!({}), &json!({"episode_id": "ep_1"}));
        assert_eq!(id.as_deref(), Some("ep_1"));
        assert_eq!(audit_memory_id(&json!({}), &json!({"status": "ok"})), None);
    }

    #[test]
    fn audit_details_previews_and_caps() {
        let long = "x".repeat(300);
        let d = audit_details(&json!({"content": long})).unwrap();
        assert_eq!(d.chars().count(), 121, "120 chars + ellipsis");
        assert!(d.ends_with('…'));
        assert!(audit_details(&json!({"limit": 5})).is_none());
    }

    #[test]
    fn norm_tag_folds_case_and_separators() {
        assert_eq!(norm_tag("Mesh_Recall"), norm_tag("mesh-recall"));
        assert_eq!(norm_tag(" mesh recall "), norm_tag("MESH-RECALL"));
        assert_ne!(
            norm_tag("mesh"),
            norm_tag("mesh-recall"),
            "no substring over-match"
        );
    }

    #[tokio::test]
    async fn cognitive_bootstrap_promotes_the_champion_in_procedures() {
        let (brain, _dir) = make_brain().await;
        let store = |content: &str, tags: Value| {
            json!({
                "jsonrpc":"2.0","id":0,"method":"tools/call",
                "params":{"name":"store_procedure","arguments":{ "content": content, "tags": tags }}
            })
        };

        // Two procedures both relevant to the query; the champion is stored first
        // so that ordering — not insertion order — is what floats it to the top.
        dispatch_tool(
            store(
                "deploy the release by hot-swapping the systemd binary",
                json!(["deploy", "skill_champion"]),
            ),
            Arc::clone(&brain),
        )
        .await;
        dispatch_tool(
            store(
                "deploy the release by copying files over manually",
                json!(["deploy"]),
            ),
            Arc::clone(&brain),
        )
        .await;

        let boot = json!({
            "jsonrpc":"2.0","id":44,"method":"tools/call",
            "params":{"name":"cognitive_bootstrap","arguments":{
                "query":"deploy the release", "mode":"standard"
            }}
        });
        let resp = dispatch_tool(boot, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "bootstrap should not error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();
        let block = result["assembled_block"].as_str().unwrap();

        let champ_at = block
            .find("hot-swapping")
            .expect("champion procedure must appear");
        let rival_at = block
            .find("copying files")
            .expect("rival procedure must appear");
        assert!(
            champ_at < rival_at,
            "champion must be listed ahead of the non-champion rival:\n{block}"
        );
    }

    #[tokio::test]
    async fn record_procedure_outcome_failure_demotes_and_flags() {
        let (brain, _dir) = make_brain().await;

        // Store a procedure (default salience 0.8) and capture its id.
        let store = json!({
            "jsonrpc":"2.0","id":0,"method":"tools/call",
            "params":{"name":"store_procedure","arguments":{
                "content":"flaky approach: restart the service and hope it sticks",
                "tags":["ops"]
            }}
        });
        let resp = dispatch_tool(store, Arc::clone(&brain)).await;
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let id = serde_json::from_str::<Value>(text).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let outcome = |success: bool| {
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"record_procedure_outcome","arguments":{
                    "procedure_id": id, "success": success
                }}
            })
        };
        let read = |resp: &Value| -> Value {
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };

        // One failure must DEMOTE (the old code raised salience +0.02).
        let r = read(&dispatch_tool(outcome(false), Arc::clone(&brain)).await);
        let after_one = r["new_salience"].as_f64().unwrap();
        assert!(
            after_one < 0.8 - 1e-6,
            "failure must lower salience, got {after_one}"
        );
        assert!(
            !r["prune_candidate"].as_bool().unwrap(),
            "one failure shouldn't yet flag"
        );

        // Keep failing until it decays to the prune floor → flagged for retirement.
        let mut flagged = false;
        for _ in 0..5 {
            let r = read(&dispatch_tool(outcome(false), Arc::clone(&brain)).await);
            if r["prune_candidate"].as_bool().unwrap() {
                flagged = true;
                break;
            }
        }
        assert!(
            flagged,
            "repeated failure must eventually flag prune_candidate"
        );

        // A success clears the flag (a recovering procedure isn't retired).
        let r = read(&dispatch_tool(outcome(true), Arc::clone(&brain)).await);
        assert!(
            !r["prune_candidate"].as_bool().unwrap(),
            "success must clear the prune_candidate flag"
        );
    }

    #[tokio::test]
    async fn record_procedure_outcome_builds_fitness_ledger() {
        let (brain, _dir) = make_brain().await;

        let store = json!({
            "jsonrpc":"2.0","id":0,"method":"tools/call",
            "params":{"name":"store_procedure","arguments":{
                "content":"deploy by hot-swapping the single binary after systemctl stop",
                "tags":["deploy"]
            }}
        });
        let resp = dispatch_tool(store, Arc::clone(&brain)).await;
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let id = serde_json::from_str::<Value>(text).unwrap()["id"]
            .as_str()
            .unwrap()
            .to_string();

        let outcome = |success: bool| {
            json!({
                "jsonrpc":"2.0","id":1,"method":"tools/call",
                "params":{"name":"record_procedure_outcome","arguments":{
                    "procedure_id": id, "success": success
                }}
            })
        };
        let read = |resp: &Value| -> Value {
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        };

        // Two wins and a loss accumulate a 2/1 win-loss ledger in metadata.outcomes.
        dispatch_tool(outcome(true), Arc::clone(&brain)).await;
        dispatch_tool(outcome(true), Arc::clone(&brain)).await;
        let r = read(&dispatch_tool(outcome(false), Arc::clone(&brain)).await);
        assert_eq!(
            r["outcomes"]["successes"].as_u64().unwrap(),
            2,
            "two graded successes must be recorded"
        );
        assert_eq!(
            r["outcomes"]["failures"].as_u64().unwrap(),
            1,
            "one graded failure must be recorded"
        );
    }

    #[tokio::test]
    async fn dispatch_isolates_handler_panic_and_keeps_serving() {
        let (brain, _dir) = make_brain().await;

        // A handler that panics must NOT unwind the daemon — it must come back
        // as a JSON-RPC internal error (-32603).
        let panic_msg = json!({
            "jsonrpc":"2.0","id":99,"method":"tools/call",
            "params":{"name":"__panic_test__","arguments":{}}
        });
        let resp = dispatch_tool(panic_msg, Arc::clone(&brain)).await;
        assert_eq!(resp["id"], 99, "id must still be echoed after a panic");
        assert_eq!(
            resp["error"]["code"], -32603,
            "panic should map to internal error"
        );

        // The brain is still usable for the very next call (no poisoning).
        let next = json!({
            "jsonrpc":"2.0","id":100,"method":"tools/call",
            "params":{"name":"remember","arguments":{
                "content":"the daemon survived a panicking handler and still serves"
            }}
        });
        let resp2 = dispatch_tool(next, brain).await;
        assert!(
            resp2["error"].is_null(),
            "post-panic call should succeed: {}",
            resp2["error"]
        );
    }

    #[tokio::test]
    async fn wire_view_drops_bookkeeping_and_rounds() {
        // The wire-view contract: memory-returning tools must NOT serde-dump
        // the storage model into the context window. access_times (ns
        // timestamps) and FSRS strength internals stay out; salience is 2dp;
        // timestamps are second-precision. export_memories stays raw.
        let (brain, _dir) = make_brain().await;
        let store = json!({
            "jsonrpc":"2.0","id":50,"method":"tools/call",
            "params":{"name":"remember","arguments":{
                "content":"wire view calibration memory — long enough to pass the thalamus gate",
                "salience": 0.8500000238418579, "tags":["wire-test"]
            }}
        });
        let resp = dispatch_tool(store, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "remember failed: {}",
            resp["error"]
        );
        let node: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();

        assert!(
            node.get("access_times").is_none(),
            "access_times must not reach the wire"
        );
        assert!(
            node.get("strength").is_none(),
            "FSRS strength internals must not reach the wire"
        );
        assert_eq!(
            node["salience"], 0.85,
            "salience rounds to 2dp: {}",
            node["salience"]
        );
        let ts = node["created_at"].as_str().unwrap();
        assert!(!ts.contains('.'), "timestamps are second-precision: {ts}");
        assert!(
            node["content"].as_str().unwrap().starts_with("wire view"),
            "content intact"
        );

        // recall hits carry the same view, with a rounded score.
        let recall = json!({
            "jsonrpc":"2.0","id":51,"method":"tools/call",
            "params":{"name":"recall","arguments":{"query":"wire view calibration"}}
        });
        let resp = dispatch_tool(recall, Arc::clone(&brain)).await;
        let hits: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            !hits.as_array().unwrap().is_empty(),
            "recall finds the memory"
        );
        assert!(
            hits[0]["memory"].get("access_times").is_none(),
            "hit memories use the wire view"
        );

        // export_memories is the deliberate exception — full fidelity.
        let export = json!({
            "jsonrpc":"2.0","id":52,"method":"tools/call",
            "params":{"name":"export_memories","arguments":{}}
        });
        let resp = dispatch_tool(export, Arc::clone(&brain)).await;
        let dump: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            dump[0].get("access_times").is_some(),
            "export keeps the raw storage model"
        );
        assert!(dump[0].get("strength").is_some(), "export keeps FSRS state");
    }

    #[tokio::test]
    async fn listing_tools_return_summaries_not_bodies() {
        // The listing contract (layer 3 of the token-efficiency arc): a
        // listing answers "what exists" — head + total length, never the full
        // text (a 50-procedure browse was 145k chars). Bodies stay one call
        // away: get_memory, or the task-matched fetchers which return full
        // texts on purpose. Truncation must be structurally visible
        // (content_head + content_chars), never a silent cut.
        let (brain, _dir) = make_brain().await;

        // Multibyte chars up front so the 200-char head cut would panic if it
        // were a byte slice; body well past the window.
        let body = format!(
            "Sécurité déploiement — étape par étape: {}",
            "x".repeat(400)
        );
        let store = json!({
            "jsonrpc":"2.0","id":60,"method":"tools/call",
            "params":{"name":"store_procedure","arguments":{
                "content": body, "tags":["deploy-ops"], "agent_id":"FORGE"
            }}
        });
        let resp = dispatch_tool(store, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "store_procedure failed: {}",
            resp["error"]
        );
        let stored: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let proc_id = stored["id"].as_str().unwrap().to_string();

        // list_procedures → summary rows, no bodies.
        let listing = json!({
            "jsonrpc":"2.0","id":61,"method":"tools/call",
            "params":{"name":"list_procedures","arguments":{"agent_id":"FORGE"}}
        });
        let resp = dispatch_tool(listing, Arc::clone(&brain)).await;
        let rows: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let row = &rows.as_array().expect("array of summaries")[0];
        assert!(
            row.get("content").is_none(),
            "a listing must not carry the body"
        );
        assert_eq!(
            row["content_head"].as_str().unwrap().chars().count(),
            200,
            "head is exactly the summary window"
        );
        assert_eq!(
            row["content_chars"].as_u64().unwrap() as usize,
            body.chars().count(),
            "total length makes the truncation visible"
        );
        assert!(
            row.get("strength").is_none() && row.get("access_times").is_none(),
            "summaries carry no scheduler state"
        );

        // The full body is one get_memory away…
        let get = json!({
            "jsonrpc":"2.0","id":62,"method":"tools/call",
            "params":{"name":"get_memory","arguments":{
                "memory_id": proc_id, "agent_id":"FORGE"
            }}
        });
        let resp = dispatch_tool(get, Arc::clone(&brain)).await;
        let node: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            node["content"].as_str().unwrap(),
            body,
            "get_memory returns the full body"
        );

        // …and find_relevant_procedures stays a full-text fetcher by design.
        let frp = json!({
            "jsonrpc":"2.0","id":63,"method":"tools/call",
            "params":{"name":"find_relevant_procedures","arguments":{
                "tags":["deploy-ops"], "agent_id":"FORGE"
            }}
        });
        let resp = dispatch_tool(frp, Arc::clone(&brain)).await;
        let found: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            found["procedures"][0]["content"].as_str().unwrap(),
            body,
            "the task-matched fetcher returns full texts"
        );

        // Intentions, schemas, and find_by_tags share the summary shape.
        let long_intent = format!(
            "Remember to re-verify the relay after the merge — {}",
            "y".repeat(300)
        );
        let store = json!({
            "jsonrpc":"2.0","id":64,"method":"tools/call",
            "params":{"name":"store_intention","arguments":{
                "content": long_intent, "agent_id":"FORGE"
            }}
        });
        let resp = dispatch_tool(store, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "store_intention failed: {}",
            resp["error"]
        );
        let listing = json!({
            "jsonrpc":"2.0","id":65,"method":"tools/call",
            "params":{"name":"list_intentions","arguments":{"agent_id":"FORGE"}}
        });
        let resp = dispatch_tool(listing, Arc::clone(&brain)).await;
        let rows: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            rows[0].get("content").is_none() && rows[0].get("content_head").is_some(),
            "list_intentions uses the summary view: {rows}"
        );

        let store = json!({
            "jsonrpc":"2.0","id":66,"method":"tools/call",
            "params":{"name":"create_schema","arguments":{
                "content": format!("When a subsystem is swapped, verify the running commit — {}", "z".repeat(300)),
                "source_ids": [proc_id], "agent_id":"FORGE"
            }}
        });
        let resp = dispatch_tool(store, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "create_schema failed: {}",
            resp["error"]
        );
        let listing = json!({
            "jsonrpc":"2.0","id":67,"method":"tools/call",
            "params":{"name":"list_schemas","arguments":{"agent_id":"FORGE"}}
        });
        let resp = dispatch_tool(listing, Arc::clone(&brain)).await;
        let rows: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            rows[0].get("content").is_none() && rows[0].get("content_head").is_some(),
            "list_schemas uses the summary view: {rows}"
        );

        let find = json!({
            "jsonrpc":"2.0","id":68,"method":"tools/call",
            "params":{"name":"find_by_tags","arguments":{
                "tags":["deploy-ops"], "agent_id":"FORGE"
            }}
        });
        let resp = dispatch_tool(find, Arc::clone(&brain)).await;
        let rows: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            rows[0].get("content").is_none() && rows[0].get("content_head").is_some(),
            "find_by_tags rows are the same summary shape: {rows}"
        );
    }

    #[tokio::test]
    async fn dispatch_missing_required_arg_is_invalid_params() {
        let (brain, _dir) = make_brain().await;
        // remember with no content → argument validation failure → -32602.
        let msg = json!({
            "jsonrpc":"2.0","id":11,"method":"tools/call",
            "params":{"name":"remember","arguments":{}}
        });
        let resp = dispatch_tool(msg, brain).await;
        assert_eq!(
            resp["error"]["code"], -32602,
            "missing required arg should be Invalid params, got {}",
            resp["error"]
        );
    }

    #[tokio::test]
    async fn dispatch_unknown_tool_errors_not_success() {
        let (brain, _dir) = make_brain().await;
        // An unadvertised name must return an honest error, never a success stub
        // (C-RS-007 — nothing is deferred anymore, so the probe is a fake name).
        let msg = json!({
            "jsonrpc":"2.0","id":12,"method":"tools/call",
            "params":{"name":"definitely_not_a_tool","arguments":{}}
        });
        let resp = dispatch_tool(msg, brain).await;
        assert!(
            resp["result"].is_null(),
            "unknown tool must not return a success result"
        );
        assert_eq!(
            resp["error"]["code"], -32601,
            "unknown tool should map to method-not-found, got {}",
            resp["error"]
        );
    }

    // ---- ingest_file: the last Tier-7 stub, now real ------------------------

    #[tokio::test]
    async fn dispatch_ingest_file_markdown_sections_end_to_end() {
        let (brain, _dir) = make_brain().await;
        let tmp = tempfile::TempDir::new().unwrap();
        let md_path = tmp.path().join("deploy-notes.md");
        std::fs::write(
            &md_path,
            "---\ntype: procedural\ntags: [ops]\n---\n\
             ## Hot Swap\nStop the service, copy the binary over, start it again.\n\n\
             ## Verify\nTail the journal for the first twenty lines after restart.\n",
        )
        .unwrap();

        let msg = json!({
            "jsonrpc":"2.0","id":30,"method":"tools/call",
            "params":{"name":"ingest_file","arguments":{
                "file_path": md_path.to_str().unwrap(),
                "tags": "imported",
                "agent_id": "FORGE"
            }}
        });
        let resp = dispatch_tool(msg, Arc::clone(&brain)).await;
        assert!(resp["error"].is_null(), "ingest error: {}", resp["error"]);
        let report: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(report["kind"], "markdown");
        assert_eq!(report["memories_imported"], 2, "two ## sections: {report}");
        assert_eq!(report["memory_ids"].as_array().unwrap().len(), 2);

        // The whole import is addressable via its source tag…
        let find = json!({
            "jsonrpc":"2.0","id":31,"method":"tools/call",
            "params":{"name":"find_by_tags","arguments":{
                "tags":["source:deploy-notes.md","imported"], "agent_id":"FORGE"
            }}
        });
        let resp = dispatch_tool(find, Arc::clone(&brain)).await;
        let hits: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            hits.as_array().unwrap().len(),
            2,
            "source tag finds the import"
        );
        // …frontmatter type + section-slug tags landed…
        assert_eq!(
            hits[0]["memory_type"], "procedural",
            "frontmatter type applies"
        );
        let all_tags: Vec<String> = hits
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|h| {
                h["tags"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|t| t.as_str().unwrap().to_string())
            })
            .collect();
        assert!(
            all_tags.iter().any(|t| t == "hot_swap"),
            "section slug tag: {all_tags:?}"
        );
        assert!(
            all_tags.iter().any(|t| t == "ops"),
            "frontmatter tag: {all_tags:?}"
        );

        // …and the mutation left an audit row (C3 whitelist).
        let audit = json!({
            "jsonrpc":"2.0","id":32,"method":"tools/call",
            "params":{"name":"query_audit","arguments":{"action":"ingest_file"}}
        });
        let resp = dispatch_tool(audit, Arc::clone(&brain)).await;
        let rows: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(
            rows.as_array().unwrap().len(),
            1,
            "ingest_file must be audited"
        );
    }

    #[tokio::test]
    async fn dispatch_ingest_file_json_records() {
        let (brain, _dir) = make_brain().await;
        let tmp = tempfile::TempDir::new().unwrap();
        let json_path = tmp.path().join("memories.json");
        std::fs::write(
            &json_path,
            r#"[
            "a bare string memory imported from json",
            {"content": "how to rotate the relay token safely", "type": "procedural",
             "tags": ["relay"], "salience": 0.9}
        ]"#,
        )
        .unwrap();

        let msg = json!({
            "jsonrpc":"2.0","id":33,"method":"tools/call",
            "params":{"name":"ingest_file","arguments":{
                "file_path": json_path.to_str().unwrap()
            }}
        });
        let resp = dispatch_tool(msg, Arc::clone(&brain)).await;
        assert!(resp["error"].is_null(), "ingest error: {}", resp["error"]);
        let report: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(report["kind"], "json");
        assert_eq!(report["memories_imported"], 2, "{report}");

        // The record's own type/tags/salience land on its memory.
        let find = json!({
            "jsonrpc":"2.0","id":34,"method":"tools/call",
            "params":{"name":"find_by_tags","arguments":{ "tags":["relay"] }}
        });
        let resp = dispatch_tool(find, Arc::clone(&brain)).await;
        let hits: Value =
            serde_json::from_str(resp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(hits.as_array().unwrap().len(), 1);
        assert_eq!(hits[0]["memory_type"], "procedural");
        assert!((hits[0]["salience"].as_f64().unwrap() - 0.9).abs() < 1e-6);
    }

    #[tokio::test]
    async fn dispatch_ingest_file_honest_errors() {
        let (brain, _dir) = make_brain().await;
        // Missing file_path → Invalid params.
        let msg = json!({
            "jsonrpc":"2.0","id":35,"method":"tools/call",
            "params":{"name":"ingest_file","arguments":{}}
        });
        let resp = dispatch_tool(msg, Arc::clone(&brain)).await;
        assert_eq!(resp["error"]["code"], -32602, "{}", resp["error"]);

        // Nonexistent file → an error, not a success.
        let msg = json!({
            "jsonrpc":"2.0","id":36,"method":"tools/call",
            "params":{"name":"ingest_file","arguments":{"file_path":"/nope/missing.txt"}}
        });
        let resp = dispatch_tool(msg, Arc::clone(&brain)).await;
        assert!(!resp["error"].is_null(), "missing file must error");

        // Unsupported extension → an honest no-handler error.
        let tmp = tempfile::TempDir::new().unwrap();
        let bin = tmp.path().join("blob.bin");
        std::fs::write(&bin, [0u8; 32]).unwrap();
        let msg = json!({
            "jsonrpc":"2.0","id":37,"method":"tools/call",
            "params":{"name":"ingest_file","arguments":{"file_path": bin.to_str().unwrap()}}
        });
        let resp = dispatch_tool(msg, Arc::clone(&brain)).await;
        let err = resp["error"]["message"].as_str().unwrap_or_default();
        assert!(err.contains("no handler"), "got: {err}");
    }

    #[tokio::test]
    async fn dispatch_describe_image_requires_an_image() {
        let (brain, _dir) = make_brain().await;
        // describe_image is now implemented (not a deferred stub): with neither
        // path nor b64 it must be Invalid params (-32602), NOT method-not-found.
        let msg = json!({
            "jsonrpc":"2.0","id":13,"method":"tools/call",
            "params":{"name":"describe_image","arguments":{}}
        });
        let resp = dispatch_tool(msg, brain).await;
        assert!(resp["result"].is_null());
        assert_eq!(
            resp["error"]["code"], -32602,
            "missing image should be Invalid params, got {}",
            resp["error"]
        );
    }

    #[test]
    fn handshake_guards_on_initialize_method() {
        // A non-initialize first message must get method_not_found, not an init reply.
        let bad = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}});
        assert_eq!(bad["method"].as_str(), Some("tools/list"));
        // (The guard itself lives in main.rs; here we assert method_not_found shape.)
        let resp = method_not_found(&bad);
        assert_eq!(resp["error"]["code"], -32601);
        assert_eq!(resp["id"], 1);
    }

    #[test]
    fn normalize_priority_is_case_insensitive() {
        assert_eq!(normalize_priority("medium"), "MEDIUM");
        assert_eq!(normalize_priority("Medium"), "MEDIUM");
        assert_eq!(normalize_priority("MEDIUM"), "MEDIUM");
        assert_eq!(normalize_priority("high"), "HIGH");
    }

    // CB-011: anyOf[array,string] coercion — a bare string is a single-element
    // vec, an array keeps its strings, other shapes are empty.
    #[test]
    fn coerce_str_list_accepts_array_and_bare_string() {
        assert_eq!(coerce_str_list(&json!(["a", "b"])), vec!["a", "b"]);
        assert_eq!(coerce_str_list(&json!("urgent")), vec!["urgent"]);
        assert!(coerce_str_list(&Value::Null).is_empty());
        assert!(coerce_str_list(&json!(42)).is_empty());
        // mixed array drops non-strings
        assert_eq!(coerce_str_list(&json!(["a", 1, "b"])), vec!["a", "b"]);
    }

    // CB-010: parse_error is a well-formed JSON-RPC -32700 with a null id.
    #[test]
    fn parse_error_is_jsonrpc_minus_32700_with_null_id() {
        let e = parse_error();
        assert_eq!(e["jsonrpc"], "2.0");
        assert_eq!(e["error"]["code"], -32700);
        assert!(e["id"].is_null());
    }

    // CB-011: remember with a bare-string `tags` must actually store the tag,
    // not silently drop it (the schema advertises anyOf[array,string]).
    #[tokio::test]
    async fn dispatch_remember_accepts_bare_string_tag() {
        let (brain, _dir) = make_brain().await;
        let msg = json!({
            "jsonrpc":"2.0","id":20,"method":"tools/call",
            "params":{"name":"remember","arguments":{
                "content":"a memory tagged with a single bare-string tag value",
                "tags":"urgent"
            }}
        });
        let resp = dispatch_tool(msg, brain).await;
        assert!(
            resp["error"].is_null(),
            "unexpected error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let node: Value = serde_json::from_str(text).unwrap();
        let tags = node["tags"].as_array().unwrap();
        assert!(
            tags.iter().any(|t| t == "urgent"),
            "bare-string tag must be stored, got {:?}",
            tags
        );
    }

    // CB-025: store_procedure must persist `derived_from` provenance (mirrors
    // create_schema), accepting a bare string too (CB-011).
    #[tokio::test]
    async fn dispatch_store_procedure_persists_derived_from() {
        let (brain, _dir) = make_brain().await;
        let msg = json!({
            "jsonrpc":"2.0","id":21,"method":"tools/call",
            "params":{"name":"store_procedure","arguments":{
                "content":"how to safely hot-swap the cerebro-mcp binary on the Pi",
                "derived_from":"mem-123"
            }}
        });
        let resp = dispatch_tool(msg, Arc::clone(&brain)).await;
        assert!(
            resp["error"].is_null(),
            "unexpected error: {}",
            resp["error"]
        );
        let text = resp["result"]["content"][0]["text"].as_str().unwrap();
        let result: Value = serde_json::from_str(text).unwrap();
        let id = result["id"].as_str().unwrap();

        // Read the stored node back and confirm provenance landed in metadata.
        let scope = VisibilityScope::global();
        let node = brain
            .storage
            .read()
            .await
            .sqlite
            .get_memory(&MemoryId(id.to_string()), &scope)
            .await
            .unwrap()
            .unwrap();
        let sources = node.metadata["derived_from"].as_array().unwrap();
        assert!(
            sources.iter().any(|s| s == "mem-123"),
            "derived_from must be persisted, got {:?}",
            node.metadata
        );
    }

    #[tokio::test]
    async fn session_save_recall_priority_casing_matches() {
        let (brain, _dir) = make_brain().await;

        // Save with lowercase priority — the store path must canonicalize it.
        let save_msg = json!({
            "jsonrpc":"2.0","id":10,"method":"tools/call",
            "params":{"name":"session_save","arguments":{
                "content": "FORGE session: wired constant-time token compare and char-safe truncation",
                "priority": "high"
            }}
        });
        let save_resp = dispatch_tool(save_msg, Arc::clone(&brain)).await;
        assert!(
            save_resp["error"].is_null(),
            "session_save error: {}",
            save_resp["error"]
        );

        // Recall with uppercase filter — must still match the lowercase save.
        let recall_msg = json!({
            "jsonrpc":"2.0","id":11,"method":"tools/call",
            "params":{"name":"session_recall","arguments":{
                "query": "FORGE session constant-time token truncation",
                "priority": "HIGH",
                "top_k": 5
            }}
        });
        let recall_resp = dispatch_tool(recall_msg, Arc::clone(&brain)).await;
        assert!(
            recall_resp["error"].is_null(),
            "session_recall error: {}",
            recall_resp["error"]
        );
        let text = recall_resp["result"]["content"][0]["text"]
            .as_str()
            .unwrap();
        let results: Vec<Value> = serde_json::from_str(text).unwrap();
        assert!(
            !results.is_empty(),
            "uppercase priority filter must match the lowercase-saved note"
        );
    }
}
