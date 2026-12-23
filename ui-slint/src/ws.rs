//! WebSocket reconnect loop and typed `agentd` `Event` dispatcher.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use apexos_protocol::{Event, GoalState, SensorReading, WorkerState};
use futures_util::{SinkExt, StreamExt};
use serde_json::Value;
use slint::Model;
use tokio::sync::mpsc;
use tokio_tungstenite::{connect_async, tungstenite::Message};

use crate::*;

pub(crate) fn spawn_ws_loop(
    ui: &AppWindow,
    ws_url: String,
    mut rx: mpsc::UnboundedReceiver<String>,
    shared: &SharedCtx,
) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let state = Arc::clone(&shared.state);
    let tts_enabled = Arc::clone(&shared.tts_enabled);
    // ── WS task ──────────────────────────────────────────────────────────────
    let ui_weak = ui.as_weak();
    let state_ws = state.clone();
    let tts_ws = Arc::clone(&tts_enabled);
    let client_ws = Arc::clone(&http_client);
    let base_ws = http_base.clone();
    rt.spawn(async move {
        let mut backoff_secs: u64 = 2;

        'reconnect: loop {
            eprintln!("[ui-slint] connecting to {}", redact_ws_url(&ws_url));

            let (ws, _) = match connect_async(&ws_url).await {
                Ok(pair) => pair,
                Err(e) => {
                    // A token-less 401 is not a failure — it is the documented
                    // desktop login flow: agentd requires a session token, the
                    // profile screen is up, and this loop idles behind it until
                    // login re-execs the UI with a minted token. Say that,
                    // instead of spamming a scary error per retry.
                    let msg = e.to_string();
                    if msg.contains("401") && !ws_url.contains("token=") {
                        eprintln!("[ui-slint] agentd requires login — waiting for a profile (the login screen is up)");
                    } else {
                        eprintln!("[ui-slint] WS connect failed: {e}");
                    }
                    let w = ui_weak.clone();
                    let b = backoff_secs;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = w.upgrade() {
                            ui.global::<ShellBridge>().set_ws_online(false);
                            ui.set_status(
                                format!("Connection failed — retrying in {b}s").into()
                            );
                        }
                    })
                    .ok();
                    tokio::time::sleep(std::time::Duration::from_secs(backoff_secs)).await;
                    backoff_secs = (backoff_secs * 2).min(30);
                    continue 'reconnect;
                }
            };

            backoff_secs = 2; // reset on successful connect
            let (mut write, mut read) = ws.split();

            // UB-02: Resume the active session across reconnects via `hello { resume_session }`
            // instead of the invalid `{"type":"session_init"}` frame (which gateway dropped,
            // wiping the active conversation!). Skip the gateway's pre-`hello` provisional frame.
            let resume_sid = state_ws.lock().unwrap_or_else(|e| e.into_inner()).session_id;
            let mut skip_provisional_init = if let Some(sid) = resume_sid {
                let hello = serde_json::json!({
                    "type": "hello",
                    "resume_session": sid,
                    "persona": current_persona_slug(),
                });
                write.send(Message::Text(hello.to_string())).await.ok();
                true
            } else {
                let persona_frame = serde_json::json!({
                    "type": "set_persona",
                    "persona": current_persona_slug(),
                });
                write.send(Message::Text(persona_frame.to_string())).await.ok();
                false
            };

            {
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        ui.global::<ShellBridge>().set_ws_online(true);
                        ui.set_status("Connected".into());
                    }
                })
                .ok();
            }

            let rt_current = tokio::runtime::Handle::current();

            loop {
                tokio::select! {
                    msg = read.next() => {
                        match msg {
                            Some(Ok(Message::Text(text))) => {
                                if let Ok(ev) = serde_json::from_str::<Value>(&text) {
                                    if skip_provisional_init
                                        && ev["type"].as_str() == Some("session_init")
                                    {
                                        skip_provisional_init = false;
                                        continue;
                                    }
                                    let ctx = DispatchCtx {
                                        rt_handle:   rt_current.clone(),
                                        http_client: Arc::clone(&client_ws),
                                        http_base:   base_ws.clone(),
                                        tts_enabled: Arc::clone(&tts_ws),
                                    };
                                    dispatch_event(ui_weak.clone(), ev, state_ws.clone(), ctx);
                                }
                            }
                            Some(Ok(_)) => {}
                            _ => {
                                eprintln!("[ui-slint] WS disconnected — reconnecting in {backoff_secs}s");
                                let w = ui_weak.clone();
                                let b = backoff_secs;
                                slint::invoke_from_event_loop(move || {
                                    if let Some(ui) = w.upgrade() {
                                        ui.global::<ShellBridge>().set_ws_online(false);
                                        ui.set_status(
                                            format!("Disconnected — reconnecting in {b}s").into()
                                        );
                                    }
                                })
                                .ok();
                                tokio::time::sleep(
                                    std::time::Duration::from_secs(backoff_secs)
                                ).await;
                                backoff_secs = (backoff_secs * 2).min(30);
                                break; // inner loop → outer 'reconnect loop
                            }
                        }
                    }
                    out = rx.recv() => {
                        if let Some(text) = out {
                            write.send(Message::Text(text)).await.ok();
                        }
                    }
                }
            }
        }
    });
}

pub(crate) fn dispatch_event(
    ui_weak: slint::Weak<AppWindow>,
    ev: Value,
    state: Arc<Mutex<AppState>>,
    ctx: DispatchCtx,
) {
    let ev_type = ev["type"].as_str().unwrap_or("").to_string();

    // Adaptive UI Phase C: reflexes — below-inference event→action rules. ONE
    // chokepoint for every trigger type (string-handled and typed arms alike),
    // before the arms so a `return` above can't skip it. Cooldown + latch are
    // enforced inside reflex_fire, on the Slint thread.
    if REFLEX_TRIGGERS.contains(&ev_type.as_str()) {
        let w = ui_weak.clone();
        let t = ev_type.clone();
        slint::invoke_from_event_loop(move || {
            if let Some(ui) = w.upgrade() {
                reflex_fire(&ui, &t);
            }
        })
        .ok();
    }

    match ev_type.as_str() {
        // Server greeting: sent on connect (empty history) and on session resume
        // (with full history). Rust agentd: type="session_init".
        // Python agentd: type="hello". Handle both for compatibility.
        "session_init" | "hello" => {
            let id = ev["session_id"].as_u64();
            let bound_agent = ev["agent_id"].as_str().unwrap_or("").to_string();
            let history = ev["history"].as_array().cloned().unwrap_or_default();
            let entries = replay_history_send(&history);
            let has_history = !entries.is_empty();
            let w = ui_weak.clone();
            let w_appr = ui_weak.clone();
            let w_ws = ui_weak.clone();
            let rt_appr = ctx.rt_handle.clone();
            let rt_ws = ctx.rt_handle.clone();
            let client_appr = Arc::clone(&ctx.http_client);
            let client_ws_ag = Arc::clone(&ctx.http_client);
            let base_appr = ctx.http_base.clone();
            let base_ws_ag = ctx.http_base.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    if let Some(id) = id {
                        state.lock().unwrap_or_else(|e| e.into_inner()).session_id = Some(id);
                        ui.set_status(format!("Session {id}").into());
                        ui.set_current_session_id(id.to_string().into());
                    }
                    if !bound_agent.is_empty() {
                        let prev = active_workspace_agent();
                        let active = sync_session_workspace_agent(&bound_agent);
                        ui.global::<ExplorerBridge>()
                            .set_active_agent(active.clone().into());
                        if active != prev {
                            ui.invoke_refresh_explorer();
                            ui.invoke_refresh_notes();
                            ui.invoke_refresh_audio();
                            ui.invoke_refresh_workspace_images();
                        }
                    }
                    refresh_workspace_scope(&rt_ws, client_ws_ag, base_ws_ag, w_ws);
                    UI_TURN_MUTATIONS.with(|m| m.set(UiThread::current(), 0));
                    ui.set_agent_busy(false);
                    clear_messages();
                    for entry in entries {
                        push_message(entry.into_message_item());
                    }
                    if has_history {
                        bump_force_scroll(&ui);
                    }
                    // UB-03: Hydrate any in-flight tool approvals after reconnect / session restore.
                    if let Some(sid) = id {
                        rt_appr.spawn(async move {
                            hydrate_pending_approvals(&client_appr, &base_appr, sid, w_appr).await;
                        });
                    }
                }
            })
            .ok();
            return;
        }

        "turn_started" => {
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.set_agent_busy(true);
                    ui.set_face_state("thinking".into());
                    push_message(MessageItem {
                        role: "agent".into(),
                        text: "".into(),
                        streaming: true,
                        ..Default::default()
                    });
                    bump_scroll(&ui);
                }
            })
            .ok();
            return;
        }

        _ => {}
    }

    // ── Typed `Event` dispatch ─────────────────────────────────────────────────
    // Deserialize into the SAME enum agentd serialized from (the gateway sends the
    // raw Event with no reshaping, so this can't fail on a real event). A frame
    // that doesn't match the shared contract is LOGGED, not silently dropped — the
    // old footgun was that a renamed field/variant just vanished with no error.
    let event: Event = match serde_json::from_value(ev) {
        Ok(e) => e,
        Err(err) => {
            eprintln!("[ws] dropping undecodable '{ev_type}' frame: {err}");
            return;
        }
    };

    match event {
        // UB-01: Stream Gemini `v1beta` `thought` / Claude thinking / OAI reasoning traces
        // into a collapsible `ThoughtCard` and flip `agent_busy = true` immediately so the
        // `■` Stop button is reachable throughout 10–45s reasoning phases.
        Event::AgentThinking { delta, .. } => {
            if delta.is_empty() {
                return;
            }
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.set_agent_busy(true);
                    ui.set_face_state("thinking".into());
                    board_active("thinking…");
                    append_thought_delta(&delta);
                    bump_scroll(&ui);
                }
            })
            .ok();
        }

        Event::AgentText { delta, .. } => {
            if delta.is_empty() {
                return;
            }
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    finish_last_thought_message();
                    let needs_bubble = MESSAGES.with(|m| {
                        m.borrow(UiThread::current())
                            .as_ref()
                            .map(|model| {
                                let len = model.row_count();
                                len == 0
                                    || model
                                        .row_data(len - 1)
                                        .map(|last| {
                                            last.role.as_str() != "agent" || !last.streaming
                                        })
                                        .unwrap_or(true)
                            })
                            .unwrap_or(true)
                    });
                    if needs_bubble {
                        push_message(MessageItem {
                            role: "agent".into(),
                            text: "".into(),
                            streaming: true,
                            ..Default::default()
                        });
                        ui.set_agent_busy(true);
                        board_active("responding…");
                    }
                    ui.set_face_state("speaking".into());
                    update_last_agent_message(&delta);
                    bump_scroll(&ui);
                }
            })
            .ok();
        }

        Event::Error { message, .. } => {
            let msg = if message.is_empty() {
                "turn failed (no detail)".to_string()
            } else {
                message
            };
            let toast_msg = trunc_chars(&msg, 160);
            notify(ToastKind::Error, toast_msg);
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    finish_last_thought_message();
                    finish_last_agent_message();
                    push_message(MessageItem {
                        role: "agent".into(),
                        text: format!("⚠ {msg}").into(),
                        is_error: true,
                        ..Default::default()
                    });
                    ui.set_agent_busy(false);
                    ui.set_face_state("idle".into());
                    bump_scroll(&ui);
                }
            })
            .ok();
        }

        Event::TurnComplete { session } => {
            let tts = ctx.tts_enabled.load(Ordering::SeqCst);
            let rt_h = ctx.rt_handle.clone();
            let client = Arc::clone(&ctx.http_client);
            let base = ctx.http_base.clone();
            let sess = Some(session.0);
            let st = state.clone();
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    // A sub-agent's turn finishing drops it from the running set + badge.
                    if let Some(s) = sess {
                        let remaining = {
                            let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                            if g.subagents.remove(&s) {
                                Some(g.subagents.len() as i32)
                            } else {
                                None
                            }
                        };
                        if let Some(n) = remaining {
                            ui.set_subagent_count(n);
                        }
                        // Work Board: a sub-agent finishing clears its card; a main-session
                        // turn finishing closes the Active card into RECENT.
                        match remaining {
                            Some(_) => board_remove_subagent(s),
                            None => board_turn_done(),
                        }
                    }
                    finish_last_thought_message();
                    finish_last_agent_message();
                    ui.set_agent_busy(false);
                    UI_TURN_MUTATIONS.with(|m| m.set(UiThread::current(), 0));
                    if !ui.get_recording() {
                        face_rest(&ui);
                    }
                    // Drain any type-ahead queued user prompt (`U2`).
                    let is_main_turn = sess.is_none_or(|s| {
                        !st.lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .subagents
                            .contains(&s)
                    });
                    if is_main_turn {
                        let queued = ui.global::<AgentBridge>().get_queued_prompt().to_string();
                        if !queued.is_empty() {
                            ui.global::<AgentBridge>().set_queued_prompt("".into());
                            ui.invoke_send_message(queued.into());
                        }
                    }
                    if tts {
                        // Grab last agent bubble text for TTS
                        let text = MESSAGES.with(|m| {
                            m.borrow(UiThread::current())
                                .as_ref()
                                .and_then(|model| {
                                    let len = model.row_count();
                                    (0..len).rev().find_map(|i| {
                                        model
                                            .row_data(i)
                                            .filter(|item| item.role.as_str() == "agent")
                                            .map(|item| item.text.to_string())
                                    })
                                })
                                .unwrap_or_default()
                        });
                        if !text.is_empty() {
                            rt_h.spawn(async move {
                                speak_text(&client, &base, text).await;
                            });
                        }
                    }
                }
            })
            .ok();
        }

        Event::SensorAlert {
            node_id,
            kind,
            value,
            threshold,
            ..
        } => {
            // The persistence-filtered "this is real" signal — surface it as a
            // warn toast (lands in the notif center too). Any staging is the
            // reflex layer's job (the chokepoint above fired before this arm);
            // the agent's own response arrives via the paired root prompt.
            let body = if kind == "motion" {
                format!("⚠ {node_id}: motion detected")
            } else {
                format!("⚠ {node_id}: {kind} alert — {value:.0} (threshold {threshold:.0})")
            };
            slint::invoke_from_event_loop(move || {
                notify(ToastKind::Warn, body);
            })
            .ok();
        }

        Event::WakeTriggered => {
            // Wake word detected — switch to chat and auto-start recording
            let rt_h = ctx.rt_handle.clone();
            let ui_w1 = ui_weak.clone();
            let ui_w2 = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = ui_w1.upgrade() {
                    ui.set_face_state("listening".into());
                    if !ui.get_recording() {
                        ui.set_current_view(0);
                        rt_h.spawn(async move {
                            let ok = mic_record_start();
                            slint::invoke_from_event_loop(move || {
                                if let Some(ui) = ui_w2.upgrade() {
                                    if ok {
                                        ui.set_recording(true);
                                        ui.set_face_state("listening".into());
                                    }
                                }
                            })
                            .ok();
                        });
                    }
                }
            })
            .ok();
        }

        Event::ToolRequested { call, .. } => {
            // ToolCall.id is ActionId(u64) → a bare number; stringify for the row key.
            let tool_name = call.tool.clone();

            // Work Board: reflect the running tool on the Active card. display_face
            // (emoting), sketch_draw (drawing) and the ui_* staging verbs (the
            // agent moving its own windows) aren't work steps — skip them.
            let is_ui_effect = matches!(
                tool_name.as_str(),
                "display_face"
                    | "sketch_draw"
                    | "ui_open"
                    | "ui_close"
                    | "ui_focus"
                    | "ui_arrange"
                    | "ui_theme"
                    | "ui_reflex"
            );
            if !is_ui_effect {
                let t = tool_name.clone();
                slint::invoke_from_event_loop(move || board_active(&format!("running {t}"))).ok();
            }

            // `display_face` is APEX emoting, not a "tool action" — drive the face
            // directly from the call args and show NO tool card (it'd be noise).
            if tool_name == "display_face" {
                let a = &call.args;
                let fstate = a["state"].as_str().unwrap_or("neutral").to_string();
                let fgaze = a["gaze"].as_str().unwrap_or("center").to_string();
                let fint = a["intensity"].as_f64().unwrap_or(0.7).clamp(0.0, 1.0) as f32;
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        set_face_emote(&ui, &fstate, &fgaze, fint);
                    }
                })
                .ok();
            } else if tool_name == "sketch_draw" {
                // APEX drawing on the canvas — apply to the live stroke models and
                // persist a composite PNG (so sketch_snapshot reflects it). No tool
                // card; the canvas IS the feedback.
                let clear = call.args["clear"].as_bool().unwrap_or(false);
                let parsed = parse_agent_strokes(&call.args);
                let w = ui_weak.clone();
                let rt_h = ctx.rt_handle.clone();
                let client = Arc::clone(&ctx.http_client);
                let base = ctx.http_base.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        if let Some(payload) = apply_agent_sketch(&ui, clear, &parsed) {
                            let empty = payload["strokes"]
                                .as_array()
                                .map(|a| a.is_empty())
                                .unwrap_or(true);
                            if !empty {
                                rt_h.spawn(async move {
                                    let _ = client
                                        .post(format!("{base}/api/sketch"))
                                        .json(&payload)
                                        .timeout(std::time::Duration::from_secs(10))
                                        .send()
                                        .await;
                                });
                            }
                            notify(ToastKind::Success, "🎨 APEX drew on the Sketchpad");
                        }
                    }
                })
                .ok();
            } else if matches!(
                tool_name.as_str(),
                "ui_open" | "ui_close" | "ui_focus" | "ui_arrange" | "ui_theme" | "ui_reflex"
            ) {
                // Adaptive UI (Loop 6): the agent staging its own shell. Same
                // idiom as display_face — no tool card; the shell changing IS
                // the feedback (plus an attribution toast).
                let verb = tool_name.clone();
                let args = call.args.clone();
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        // A3 rate rail: at most UI_TURN_MUTATION_CAP staging
                        // mutations apply per turn — a deliberate act, not a
                        // strobe. Beyond it verbs drop silently; the counter
                        // rides /state so the agent can see it throttled.
                        let spent = UI_TURN_MUTATIONS.with(|m| m.get(UiThread::current()));
                        if spent >= UI_TURN_MUTATION_CAP {
                            return;
                        }
                        UI_TURN_MUTATIONS.with(|m| m.set(UiThread::current(), spent + 1));
                        match verb.as_str() {
                            "ui_arrange" => {
                                let layout = args["layout"].as_str().unwrap_or("").to_string();
                                let apps: Vec<String> = args["apps"]
                                    .as_array()
                                    .map(|a| {
                                        a.iter()
                                            .filter_map(|v| v.as_str())
                                            .map(str::to_string)
                                            .collect()
                                    })
                                    .unwrap_or_default();
                                apply_ui_arrange(&ui, &layout, &apps);
                            }
                            "ui_theme" => {
                                apply_ui_theme(&ui, args["persona"].as_str().unwrap_or(""));
                            }
                            "ui_reflex" => {
                                apply_ui_reflex(&ui, &args);
                            }
                            _ => {
                                apply_ui_verb(&ui, &verb, args["app"].as_str().unwrap_or(""));
                            }
                        }
                    }
                })
                .ok();
            } else {
                let call_id = call.id.0.to_string();
                let tool_args = if call.args.is_null() {
                    String::new()
                } else {
                    serde_json::to_string_pretty(&call.args).unwrap_or_default()
                };
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        finish_last_thought_message();
                        push_message(MessageItem {
                            role: "tool".into(),
                            call_id: call_id.into(),
                            tool_name: tool_name.into(),
                            tool_args: tool_args.into(),
                            tool_status: "running".into(),
                            ..Default::default()
                        });
                        // Running a tool — APEX is working.
                        ui.set_face_state("thinking".into());
                        // Rust agentd emits no TurnStarted; a tool-first turn never
                        // hits the agent_text lazy-bubble path, so set busy here too —
                        // otherwise the Stop button never appears and input stays
                        // enabled (double-send). Idempotent if agent_text already set it.
                        ui.set_agent_busy(true);
                        bump_scroll(&ui);
                    }
                })
                .ok();
            }
        }

        Event::ToolResult {
            call, output: out, ..
        } => {
            // Work Board: a tool finished — clear its approval card (if any), keep Active alive.
            {
                let cid = call.0.to_string();
                slint::invoke_from_event_loop(move || {
                    board_clear_blocked(&cid);
                    board_active("working…");
                })
                .ok();
            }
            // `call` is the bare action-id (ActionId.0); output nests { ok, content }.
            let call_id = call.0.to_string();
            let ok = out.ok;
            let output = match &out.content {
                serde_json::Value::String(s) => s.clone(),
                serde_json::Value::Null => String::new(),
                other => serde_json::to_string_pretty(other).unwrap_or_default(),
            };
            let status = if ok { "done" } else { "error" };
            // Occipital follow-along: a successful web read mirrors into the
            // reader window (detected by the flat `kind` payload, not the tool
            // name — ToolResult carries none). Built off-thread (Send tuples).
            let occ = if ok {
                occipital_payload(&out.content).map(|p| build_occipital_render(&p))
            } else {
                None
            };
            // Mandala tree window: a successful mandala_status mirrors into it
            // (same shape-sniffed idiom — a `mandalas` array is the signature).
            let mnd = if ok {
                mandala_payload(&out.content).map(|p| build_mandala_rows(&p))
            } else {
                None
            };
            let w = ui_weak.clone();
            let rt_notes = ctx.rt_handle.clone();
            let client_notes = Arc::clone(&ctx.http_client);
            let base_notes = ctx.http_base.clone();
            let output_capped = trunc_chars(&output, TOOL_OUT_DISPLAY_CAP);
            slint::invoke_from_event_loop(move || {
                let mut completed_tool = String::new();
                if let Some(row) = find_tool_row(&call_id) {
                    update_tool_row(row, |item| {
                        completed_tool = item.tool_name.to_string();
                        item.tool_output = output_capped.into();
                        item.tool_status = status.into();
                        item.awaiting_approval = false;
                    });
                }
                if let Some(ui) = w.upgrade() {
                    if ok && completed_tool == "notes_append" {
                        notes_auto_refresh_after_tool(&ui, &rt_notes, client_notes, base_notes);
                    }
                    if ok {
                        if let Some((job_id, is_review)) =
                            imaginarium_follow_along_payload(&completed_tool, &out.content)
                        {
                            apply_imaginarium_follow_along(&ui, job_id, is_review);
                        }
                        if let Some(hadron_rid) =
                            hadron_follow_along_run_id(&completed_tool, &out.content)
                        {
                            apply_hadron_follow_along(&ui, hadron_rid);
                        }
                        if astro_follow_along_detected(&completed_tool) {
                            apply_astro_follow_along(&ui);
                        }
                    }
                    if let Some(r) = occ {
                        apply_occipital_render(&ui, r);
                    }
                    if let Some((meta, rows)) = mnd {
                        apply_mandala_render(&ui, meta, rows);
                    }
                    bump_scroll(&ui);
                }
            })
            .ok();
        }

        Event::ApprovalPending { call, nonce, .. } => {
            approval_nonces()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(call.id.0.to_string(), nonce);
            // Work Board: the turn is blocked awaiting approval → a card in NEEDS APPROVAL.
            {
                let cid = call.id.0.to_string();
                let tool = call.tool.clone();
                let preview: String = call.args.to_string().chars().take(60).collect();
                slint::invoke_from_event_loop(move || {
                    board_add_blocked(&cid, &tool, &preview);
                    board_active("waiting for approval");
                })
                .ok();
            }
            // Same nesting as tool_requested. Normally a tool_requested arrives
            // first (card exists); the else-branch is a fallback.
            let call_id = call.id.0.to_string();
            let tool_name = call.tool.clone();
            let tool_args = if call.args.is_null() {
                String::new()
            } else {
                serde_json::to_string_pretty(&call.args).unwrap_or_default()
            };
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(row) = find_tool_row(&call_id) {
                    update_tool_row(row, |item| item.awaiting_approval = true);
                } else {
                    push_message(MessageItem {
                        role: "tool".into(),
                        call_id: call_id.into(),
                        tool_name: tool_name.into(),
                        tool_args: tool_args.into(),
                        tool_status: "running".into(),
                        awaiting_approval: true,
                        ..Default::default()
                    });
                }
                // Pin the latest into view whether the card was just created or
                // an existing one flipped to awaiting-approval (e.g. 3 at once).
                if let Some(ui) = w.upgrade() {
                    ui.set_face_state("alert".into());
                    ui.set_agent_busy(true); // a tool awaiting approval = a turn in flight
                    bump_scroll(&ui);
                }
            })
            .ok();
        }

        // Sensor bridge events: BME688 (air_quality), CPU/ambient temp, pressure, MLX90640 (`UB-20`)
        Event::SensorReading { reading, .. } => match reading {
            SensorReading::AirQuality {
                iaq,
                co2_eq_ppm,
                voc_ppm,
                temperature_c,
                humidity_pct,
                pressure_hpa,
                ..
            } => {
                let label = iaq_label(iaq).to_string();
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        let mut s = ui.get_sys_stats();
                        s.iaq_score = iaq;
                        s.iaq_label = label.into();
                        s.temp_c = temperature_c;
                        s.humidity_pct = humidity_pct;
                        ui.set_sys_stats(s);
                        let tb = ui.global::<TelemetryBridge>();
                        tb.set_co2_ppm(co2_eq_ppm);
                        tb.set_voc_ppm(voc_ppm);
                        tb.set_pressure_hpa(pressure_hpa);
                    }
                })
                .ok();
            }
            SensorReading::Temperature {
                celsius,
                ref sensor_id,
            } => {
                let is_cpu = sensor_id.contains("cpu") || sensor_id.contains("soc");
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        if is_cpu {
                            ui.global::<TelemetryBridge>().set_cpu_temp_c(celsius);
                        } else {
                            let mut s = ui.get_sys_stats();
                            s.temp_c = celsius;
                            ui.set_sys_stats(s);
                        }
                    }
                })
                .ok();
            }
            SensorReading::Humidity { percent, .. } => {
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        let mut s = ui.get_sys_stats();
                        s.humidity_pct = percent;
                        ui.set_sys_stats(s);
                    }
                })
                .ok();
            }
            SensorReading::Pressure { hpa, .. } => {
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        ui.global::<TelemetryBridge>().set_pressure_hpa(hpa);
                    }
                })
                .ok();
            }
            SensorReading::ThermalFrame {
                min_c,
                max_c,
                mean_c,
                ..
            } => {
                let w = ui_weak.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = w.upgrade() {
                        let mut s = ui.get_sys_stats();
                        s.thermal_min_c = min_c;
                        s.thermal_max_c = max_c;
                        s.thermal_mean_c = mean_c;
                        s.thermal_active = true;
                        ui.set_sys_stats(s);
                    }
                })
                .ok();
            }
            _ => {}
        },

        // Vast.ai Cloud GPU Rental spend & tunnel-loss alerts (`UB-19`)
        Event::VastInstanceLaunched {
            ref recipe,
            cost_per_hr,
            ..
        } => {
            let banner = format!("⚡ Vast.ai GPU Booting ({recipe}) · ${cost_per_hr:.2}/hr");
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    let tb = ui.global::<TelemetryBridge>();
                    tb.set_vast_state("launching".into());
                    tb.set_vast_banner(banner.clone().into());
                    notify(ToastKind::Info, banner);
                }
            })
            .ok();
        }
        Event::VastInstanceReady {
            local_port,
            ref model,
            ..
        } => {
            let msg = format!("⚡ Vast.ai GPU Ready (:{local_port} · {model})");
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    let tb = ui.global::<TelemetryBridge>();
                    tb.set_vast_state("ready".into());
                    tb.set_vast_banner(msg.clone().into());
                    ui.invoke_refresh_inference();
                    notify(ToastKind::Success, msg);
                }
            })
            .ok();
        }
        Event::VastInstanceDestroyed { .. } => {
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    let tb = ui.global::<TelemetryBridge>();
                    tb.set_vast_state("idle".into());
                    tb.set_vast_banner("".into());
                    ui.invoke_refresh_inference();
                    notify(ToastKind::Success, "✓ Vast.ai GPU destroyed ($0.00/hr)");
                }
            })
            .ok();
        }
        Event::VastTunnelLost { ref instance_id } => {
            let banner =
                format!("⚠ VAST TUNNEL LOST ({instance_id}) — GPU instance still billing!");
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    let tb = ui.global::<TelemetryBridge>();
                    tb.set_vast_state("tunnel-lost".into());
                    tb.set_vast_banner(banner.clone().into());
                    notify(ToastKind::Error, banner);
                }
            })
            .ok();
        }

        // ── Council (G3d + U6 multi-round history, agreements & butt-in) ──
        Event::CouncilStarted {
            council_id,
            topic,
            agents,
        } => {
            let agents: Vec<CouncilAgent> = agents
                .iter()
                .enumerate()
                .map(|(i, a)| {
                    let id = a.id.as_str();
                    let persona = a.persona.as_str();
                    let meta = format_council_agent_meta(a.backend.as_deref(), a.model.as_deref());
                    CouncilAgent {
                        id: id.into(),
                        persona: if persona.is_empty() {
                            id.into()
                        } else {
                            persona.into()
                        },
                        accent: council_accent(a.color.as_deref(), i),
                        text: "".into(),
                        done: false,
                        meta: meta.into(),
                    }
                })
                .collect();
            let topic2 = topic.clone();
            let cid = council_id.clone();
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                let ut = UiThread::current();
                COUNCIL_ROUNDS.with(|r| r.borrow_mut(ut).clear());
                if let Some(ui) = w.upgrade() {
                    COUNCIL.with(|c| {
                        if let Some(model) = c.borrow(ut).as_ref() {
                            model.set_vec(agents);
                        }
                    });
                    let cb = ui.global::<CouncilBridge>();
                    cb.set_active_id(cid.into());
                    cb.set_current_agreements("".into());
                    cb.set_rounds(slint::ModelRc::from(Rc::new(slint::VecModel::<
                        CouncilRoundItem,
                    >::default(
                    ))));
                    ui.set_council_topic(topic2.into());
                    ui.set_council_round(0);
                    ui.set_council_convergence(0.0);
                    ui.set_council_active(true);
                    ui.set_council_status("deliberating".into());
                    ui.set_council_synthesis("".into());
                    let t = ui.get_council_scroll_tick();
                    ui.set_council_scroll_tick(t.wrapping_add(1));
                }
            })
            .ok();
            notify(ToastKind::Info, format!("Council convened: {topic}"));
        }

        Event::CouncilRoundStart { round, .. } => {
            let round = round as i32;
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    let prev_round = ui.get_council_round();
                    if prev_round >= 1 && round > prev_round {
                        snapshot_completed_council_round(&ui, prev_round);
                    }
                    ui.set_council_round(round);
                    ui.global::<CouncilBridge>()
                        .set_current_agreements("".into());
                    COUNCIL.with(|c| {
                        if let Some(model) = c.borrow(UiThread::current()).as_ref() {
                            for i in 0..model.row_count() {
                                if let Some(mut a) = model.row_data(i) {
                                    a.text = "".into();
                                    a.done = false;
                                    model.set_row_data(i, a);
                                }
                            }
                        }
                    });
                }
            })
            .ok();
        }

        Event::CouncilAgentDelta {
            agent_id, delta, ..
        } => {
            if delta.is_empty() {
                return;
            }
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    council_update(&agent_id, |a| {
                        let mut s = a.text.to_string();
                        s.push_str(&delta);
                        a.text = s.into();
                    });
                    let t = ui.get_council_scroll_tick();
                    ui.set_council_scroll_tick(t.wrapping_add(1));
                }
            })
            .ok();
        }

        Event::CouncilAgentDone {
            agent_id,
            full_text,
            ..
        } => {
            slint::invoke_from_event_loop(move || {
                council_update(&agent_id, |a| {
                    if !full_text.is_empty() {
                        a.text = full_text.into();
                    }
                    a.done = true;
                });
            })
            .ok();
        }

        Event::CouncilRoundDone {
            convergence: conv,
            agreements,
            ..
        } => {
            let agr = agreements.join(" · ");
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.set_council_convergence(conv);
                    ui.global::<CouncilBridge>()
                        .set_current_agreements(agr.into());
                }
            })
            .ok();
        }

        Event::CouncilComplete {
            reason,
            synthesis,
            rounds,
            ..
        } => {
            let rounds = rounds as i32;
            let status = match reason.as_str() {
                "consensus" => "consensus",
                "max_rounds" => "max rounds",
                "stopped" => "stopped",
                _ => "complete",
            };
            let syn2 = synthesis.clone();
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.set_council_active(false);
                    ui.set_council_status(status.into());
                    ui.set_council_round(rounds);
                    ui.set_council_synthesis(syn2.into());
                    ui.global::<CouncilBridge>().invoke_refresh();
                    let t = ui.get_council_scroll_tick();
                    ui.set_council_scroll_tick(t.wrapping_add(1));
                }
            })
            .ok();
            notify(ToastKind::Success, format!("Council {status}"));
        }

        Event::CouncilButtIn { message: msg, .. } => {
            if !msg.is_empty() {
                notify(ToastKind::Info, format!("Council: {msg}"));
            }
        }

        Event::SubAgentStarted { child, prompt, .. } => {
            let cid = child.0;
            let st = state.clone();
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    let n = {
                        let mut g = st.lock().unwrap_or_else(|e| e.into_inner());
                        g.subagents.insert(cid);
                        g.subagents.len() as i32
                    };
                    ui.set_subagent_count(n);
                    board_add_subagent(cid, &prompt);
                }
            })
            .ok();
            notify(ToastKind::Info, "Sub-agent started");
        }

        // Work Board: global colony activity → RECENT cards (these events are
        // session-less, so every client sees them).
        Event::EvolutionApplied { patch_summary, .. } => {
            let s = patch_summary.clone();
            slint::invoke_from_event_loop(move || {
                board_push_recent("Evolved".into(), s, "EVO", board_color(52, 211, 153));
            })
            .ok();
        }

        Event::MeshMessage {
            from_node,
            session,
            preview,
        } => {
            let sess_str = session.0.to_string();
            let body = if preview.is_empty() {
                format!("✉ {from_node}")
            } else {
                format!("✉ {from_node}: {preview}")
            };
            notify_action(ToastKind::Info, body, sess_str.clone());
            inbox_upsert(from_node.clone(), sess_str, preview.clone());
            let (from, prev) = (from_node, preview);
            slint::invoke_from_event_loop(move || {
                board_push_recent(
                    format!("Mesh ← {from}"),
                    prev,
                    "MESH",
                    board_color(45, 212, 191),
                );
            })
            .ok();
        }

        Event::MeshMemoryShared {
            from_node, preview, ..
        } => {
            let prev_short = trunc_chars(&preview, 90);
            notify(
                ToastKind::Info,
                format!("🧠 Shared memory from {from_node}: {prev_short}"),
            );
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                board_push_recent(
                    format!("Memory ← {from_node}"),
                    prev_short,
                    "FED",
                    board_color(167, 139, 250),
                );
                if let Some(ui) = w.upgrade() {
                    ui.invoke_refresh_mesh();
                }
            })
            .ok();
        }

        // Downtime beacon (`UB-18`): a peer crossed the up↔down boundary → board notification + live roster refresh!
        Event::MeshNodeStatus {
            node_id,
            status,
            last_seen_secs,
        } => {
            let dark = status == "dark";
            let title = format!(
                "Node {} {}",
                node_id,
                if dark { "DARK" } else { "back online" }
            );
            let detail = if dark {
                format!("no heartbeat for ~{last_seen_secs}s")
            } else {
                "heartbeat restored".into()
            };
            let (badge, c) = if dark {
                ("DARK", board_color(239, 68, 68))
            } else {
                ("UP", board_color(52, 211, 153))
            };
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                board_push_recent(title, detail, badge, c);
                if let Some(ui) = w.upgrade() {
                    ui.invoke_refresh_mesh();
                    ui.global::<MeshBridge>().invoke_refresh_apexnet();
                }
            })
            .ok();
        }

        Event::PeerSeen { .. } | Event::PeerRegistered { .. } | Event::PeerLost { .. } => {
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = w.upgrade() {
                    ui.invoke_refresh_mesh();
                    ui.global::<MeshBridge>().invoke_refresh_apexnet();
                }
            })
            .ok();
        }

        // Work Board: an autonomous goal advanced → upsert its card in the GOALS lane.
        Event::GoalStateChanged {
            goal,
            objective,
            state,
            step,
            max_steps,
            detail,
            yolo,
            ..
        } => {
            let (badge, c) = match state {
                GoalState::Acting => ("RUN", board_color(96, 165, 250)),
                GoalState::Done => ("DONE", board_color(52, 211, 153)),
                GoalState::Failed => ("FAIL", board_color(239, 68, 68)),
                GoalState::Blocked => ("BLOCK", board_color(251, 191, 36)),
                GoalState::Cancelled => ("STOP", board_color(148, 163, 184)),
                _ => ("…", board_color(148, 163, 184)),
            };
            let gid = goal.0;
            let title: String = objective.chars().take(60).collect();
            let base = if detail.is_empty() {
                format!("step {step}/{max_steps}")
            } else {
                format!("step {step}/{max_steps} · {detail}")
            };
            // Goal-scoped yolo: mark the card AUTO (text + ⚡ — the glyph renders mono on
            // the kiosk, so the word carries it if the emoji tofus). (#3)
            let subtitle = if yolo {
                format!("⚡ AUTO · {base}")
            } else {
                base
            };
            slint::invoke_from_event_loop(move || board_goal(gid, title, subtitle, badge, c)).ok();
        }

        // Work Board: a fanned-out worker changed state → upsert its card in the
        // WORKERS lane (Fabrica W1a). Typed arm ONLY — never add a string-keyed
        // "worker_state_changed" shortcut in the early dispatch, or whichever arm
        // lands second goes silently dead (the mesh_message lesson).
        Event::WorkerStateChanged {
            worker,
            batch,
            state,
            task,
            detail,
            yolo,
            node,
            ..
        } => {
            let (badge, c) = match state {
                WorkerState::Queued => ("QUEUE", board_color(148, 163, 184)),
                WorkerState::Running => ("RUN", board_color(34, 211, 238)),
                WorkerState::Blocked => ("BLOCK", board_color(251, 191, 36)),
                WorkerState::Parked => ("PARK", board_color(125, 145, 175)),
                WorkerState::Idle => ("IDLE", board_color(148, 163, 184)),
                WorkerState::Done => ("DONE", board_color(52, 211, 153)),
                WorkerState::Failed => ("FAIL", board_color(239, 68, 68)),
                WorkerState::Cancelled => ("STOP", board_color(148, 163, 184)),
            };
            let wid = worker.0;
            let title: String = task.chars().take(60).collect();
            let mut base = if detail.is_empty() {
                format!("batch {batch}")
            } else {
                format!("batch {batch} · {detail}")
            };
            // W2: a remote row names its hosting node on the card.
            if let Some(n) = node {
                base = format!("@{n} · {base}");
            }
            // Batch-inherited yolo renders AUTO like goals (word carries if ⚡ tofus).
            let subtitle = if yolo {
                format!("⚡ AUTO · {base}")
            } else {
                base
            };
            // Approval digest bookkeeping: one card per batch with a count.
            let awaiting = state == WorkerState::Blocked && detail.starts_with("awaiting approval");
            slint::invoke_from_event_loop(move || {
                board_worker(wid, title, subtitle, badge, c);
                board_worker_approval(batch, wid, awaiting);
            })
            .ok();
        }

        // Work Board: a batch reported (all-terminal or deadline) → drop a card
        // into RECENT with the outcome mix. Typed arm only (the mesh_message
        // dead-handler lesson).
        Event::TaskBatchDone { batch, rows, .. } => {
            let (done, failed, timed_out) = rows.iter().fold((0, 0, 0), |(d, f, t), r| {
                if r.timed_out {
                    (d, f, t + 1)
                } else if r.state == WorkerState::Done {
                    (d + 1, f, t)
                } else {
                    (d, f + 1, t)
                }
            });
            let title = format!("Batch {batch} reported");
            let subtitle = format!("{done} done · {failed} failed · {timed_out} timed out");
            let w = ui_weak.clone();
            slint::invoke_from_event_loop(move || {
                board_push_recent(title, subtitle, "BATCH", board_color(34, 211, 238));
                if let Some(ui) = w.upgrade() {
                    ui.global::<FabricaBridge>().invoke_refresh();
                }
            })
            .ok();
        }

        _ => {}
    }
}
