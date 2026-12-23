//! Chat message stream, tool cards, approval dispatch, and history replay.

use std::rc::Rc;

use serde_json::Value;
use slint::Model;

use crate::*;
pub(crate) fn bump_scroll(ui: &AppWindow) {
    let t = ui.global::<AgentBridge>().get_chat_scroll_tick();
    ui.global::<AgentBridge>()
        .set_chat_scroll_tick(t.wrapping_add(1));
}

pub(crate) fn push_message(mut item: MessageItem) {
    if !item.tool_args.is_empty() && item.tool_args.len() > TOOL_ARGS_DISPLAY_CAP {
        item.tool_args = trunc_chars(&item.tool_args, TOOL_ARGS_DISPLAY_CAP).into();
    }
    if !item.tool_output.is_empty() && item.tool_output.len() > TOOL_OUT_DISPLAY_CAP {
        item.tool_output = trunc_chars(&item.tool_output, TOOL_OUT_DISPLAY_CAP).into();
    }
    MESSAGES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() >= MESSAGES_MODEL_CAP {
                model.remove(0);
            }
            model.push(item);
        }
    });
}

pub(crate) fn update_last_agent_message(delta: &str) {
    MESSAGES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            let len = model.row_count();
            if len > 0 {
                let mut last = model.row_data(len - 1).unwrap();
                if last.role.as_str() == "agent" {
                    let new_text = last.text.as_str().to_string() + delta;
                    last.text = new_text.into();
                    model.set_row_data(len - 1, last);
                }
            }
        }
    });
}

pub(crate) fn finish_last_agent_message() {
    MESSAGES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            let len = model.row_count();
            if len > 0 {
                let mut last = model.row_data(len - 1).unwrap();
                if last.role.as_str() == "agent" {
                    // A tool-only turn (Python-agentd path) can end on an agent
                    // bubble that never received a delta — drop it instead of
                    // leaving an empty row in the transcript.
                    if last.streaming && last.text.is_empty() {
                        model.remove(len - 1);
                    } else {
                        last.streaming = false;
                        model.set_row_data(len - 1, last);
                    }
                }
            }
        }
    });
}

pub(crate) fn clear_messages() {
    MESSAGES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
        }
    });
    // A fresh transcript should re-stamp on the next exchange.
    LAST_STAMP.with(|c| c.set(UiThread::current(), 0));
}

thread_local! {
    pub(crate) static MESSAGES: UiCell<Option<Rc<slint::VecModel<MessageItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static LAST_STAMP: UiScalar<i64> = const { UiScalar::new(0) };
    pub(crate) static FACE_HELD: UiCell<Option<(String, String, f32)>> =
        const { UiCell::new(None) };
}

/// Apply an agent emote to the face and remember it as the held expression.
/// Runs on the Slint thread.
pub(crate) fn set_face_emote(ui: &AppWindow, state: &str, gaze: &str, intensity: f32) {
    ui.set_face_state(state.into());
    ui.set_face_gaze(gaze.into());
    ui.set_face_intensity(intensity);
    FACE_HELD.with(|h| {
        *h.borrow_mut(UiThread::current()) = Some((state.to_string(), gaze.to_string(), intensity))
    });
}

/// Revert the face after a turn: restore a held agent emote if there is one,
/// else fall back to a calm idle (gaze re-centred, intensity reset).
pub(crate) fn face_rest(ui: &AppWindow) {
    match FACE_HELD.with(|h| h.borrow(UiThread::current()).clone()) {
        Some((state, gaze, intensity)) => {
            ui.set_face_state(state.into());
            ui.set_face_gaze(gaze.into());
            ui.set_face_intensity(intensity);
        }
        None => {
            ui.set_face_state("idle".into());
            ui.set_face_gaze("center".into());
            ui.set_face_intensity(0.7);
        }
    }
}

/// Drop any held emote — called when the user starts a fresh exchange.
pub(crate) fn clear_face_hold() {
    FACE_HELD.with(|h| *h.borrow_mut(UiThread::current()) = None);
}

// Drop a centered date/time marker into the chat at the start of an exchange,
// but only once per ~3-minute window so rapid back-and-forth doesn't spam them.
// role="time"; the formatted label rides in `text` (no per-message field, so
// every MessageItem construction site stays untouched). Grounds the thread in
// wall-clock time for both the reader and (later, via agentd) the model.
pub(crate) fn maybe_push_time_divider() {
    let now = chrono::Local::now();
    let epoch = now.timestamp();
    let due = LAST_STAMP.with(|c| {
        let last = c.get(UiThread::current());
        last == 0 || epoch - last >= 180
    });
    if !due {
        return;
    }
    LAST_STAMP.with(|c| c.set(UiThread::current(), epoch));
    push_message(MessageItem {
        role: "time".into(),
        text: now.format("%-d %b %Y, %H:%M").to_string().into(),
        streaming: false,
        call_id: "".into(),
        tool_name: "".into(),
        tool_args: "".into(),
        tool_output: "".into(),
        tool_status: "".into(),
        awaiting_approval: false,
    });
}

// Refresh the Clock global from local wall-clock time (driven by a 1s timer).
pub(crate) fn update_clock(ui: &AppWindow) {
    let now = chrono::Local::now();
    let clock = ui.global::<Clock>();
    clock.set_time(now.format("%H:%M").to_string().into());
    clock.set_date(now.format("%a %-d %b").to_string().into());
}

pub(crate) fn find_tool_row(call_id: &str) -> Option<usize> {
    MESSAGES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            // Scan newest-first: agentd's ActionIds are globally unique now,
            // but a transcript from an older daemon (or a restored replay) can
            // hold duplicate call ids from the per-turn-counter era — the live
            // event always belongs to the NEWEST matching card, never a twin
            // far up the chat.
            for i in (0..model.row_count()).rev() {
                if let Some(item) = model.row_data(i) {
                    if item.role.as_str() == "tool" && item.call_id.as_str() == call_id {
                        return Some(i);
                    }
                }
            }
        }
        None
    })
}

pub(crate) fn update_tool_row(row: usize, f: impl FnOnce(&mut MessageItem)) {
    MESSAGES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            if let Some(mut item) = model.row_data(row) {
                f(&mut item);
                model.set_row_data(row, item);
            }
        }
    });
}

/// On cancel, retire any tool cards still awaiting approval (or running) so they
/// don't hang in the chat — agentd aborts the turn but emits no TurnComplete.
pub(crate) fn clear_pending_tools() {
    MESSAGES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            for i in 0..model.row_count() {
                if let Some(mut item) = model.row_data(i) {
                    if item.role.as_str() == "tool"
                        && (item.awaiting_approval || item.tool_status.as_str() == "running")
                    {
                        item.awaiting_approval = false;
                        item.tool_status = "error".into();
                        if item.tool_output.as_str().is_empty() {
                            item.tool_output = "cancelled".into();
                        }
                        model.set_row_data(i, item);
                    }
                }
            }
        }
    });
}

pub(crate) fn replay_history(history: &[Value]) -> Vec<MessageItem> {
    // Pass 1: collect tool_result outputs keyed by tool_use_id
    let mut tool_outputs: std::collections::HashMap<String, String> = Default::default();
    for msg in history {
        if msg["role"].as_str() != Some("user") {
            continue;
        }
        if let Some(content) = msg["content"].as_array() {
            for block in content {
                if block["type"].as_str() != Some("tool_result") {
                    continue;
                }
                let id = block["tool_use_id"].as_str().unwrap_or("").to_string();
                let output = match &block["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(arr) => arr
                        .iter()
                        .filter(|b| b["type"].as_str() == Some("text"))
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    v => v.to_string(),
                };
                tool_outputs.insert(id, output);
            }
        }
    }

    // Pass 2: build MessageItems in conversation order
    let mut items = Vec::new();
    for msg in history {
        match msg["role"].as_str() {
            Some("user") => {
                if let Some(content) = msg["content"].as_array() {
                    for block in content {
                        if block["type"].as_str() == Some("text") {
                            let text = block["text"].as_str().unwrap_or("").to_string();
                            if !text.is_empty() {
                                items.push(MessageItem {
                                    role: "user".into(),
                                    text: text.into(),
                                    streaming: false,
                                    call_id: "".into(),
                                    tool_name: "".into(),
                                    tool_args: "".into(),
                                    tool_output: "".into(),
                                    tool_status: "".into(),
                                    awaiting_approval: false,
                                });
                            }
                        }
                        // tool_result blocks handled via tool_outputs map — skip here
                    }
                }
            }
            Some("assistant") => {
                if let Some(content) = msg["content"].as_array() {
                    // Collect text across all text blocks in this message
                    let text: String = content
                        .iter()
                        .filter(|b| b["type"].as_str() == Some("text"))
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("");
                    if !text.is_empty() {
                        items.push(MessageItem {
                            role: "agent".into(),
                            text: text.into(),
                            streaming: false,
                            call_id: "".into(),
                            tool_name: "".into(),
                            tool_args: "".into(),
                            tool_output: "".into(),
                            tool_status: "".into(),
                            awaiting_approval: false,
                        });
                    }
                    // Tool-use blocks become tool cards (with output filled in)
                    for block in content {
                        if block["type"].as_str() != Some("tool_use") {
                            continue;
                        }
                        let id = block["id"].as_str().unwrap_or("").to_string();
                        let name = block["name"].as_str().unwrap_or("").to_string();
                        let args = block["input"]
                            .as_object()
                            .map(|o| serde_json::to_string_pretty(o).unwrap_or_default())
                            .unwrap_or_default();
                        let output = tool_outputs.get(&id).cloned().unwrap_or_default();
                        items.push(MessageItem {
                            role: "tool".into(),
                            text: "".into(),
                            streaming: false,
                            call_id: id.into(),
                            tool_name: name.into(),
                            tool_args: args.into(),
                            tool_output: output.into(),
                            tool_status: "done".into(),
                            awaiting_approval: false,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    items
}

// GET /api/sessions → Vec<SessionItem> sorted newest-first.

pub(crate) fn wire_chat(
    ui: &AppWindow,
    messages: &Rc<slint::VecModel<MessageItem>>,
    shared: &SharedCtx,
) {
    let tx = &shared.ws_tx;

    // ── approve / reject callbacks (via AgentBridge global) ───────────────────
    let tx_approve = tx.clone();
    ui.global::<AgentBridge>().on_approve_tool(move |call_id| {
        if let Some(row) = find_tool_row(call_id.as_str()) {
            update_tool_row(row, |item| item.awaiting_approval = false);
        }
        // Event::UserApproval — gateway injects session. call_id is the
        // stringified action-id; nonce was stored from ApprovalPending.
        let action: u64 = call_id.as_str().parse().unwrap_or(0);
        let nonce = approval_nonces()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(call_id.as_str())
            .unwrap_or(0);
        let payload = serde_json::json!({
            "type": "user_approval",
            "action": action,
            "granted": true,
            "nonce": nonce
        })
        .to_string();
        tx_approve.send(payload).ok();
    });

    let tx_reject = tx.clone();
    ui.global::<AgentBridge>().on_reject_tool(move |call_id| {
        if let Some(row) = find_tool_row(call_id.as_str()) {
            update_tool_row(row, |item| {
                item.awaiting_approval = false;
                item.tool_status = "error".into();
            });
        }
        let action: u64 = call_id.as_str().parse().unwrap_or(0);
        let nonce = approval_nonces()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(call_id.as_str())
            .unwrap_or(0);
        let payload = serde_json::json!({
            "type": "user_approval",
            "action": action,
            "granted": false,
            "nonce": nonce
        })
        .to_string();
        tx_reject.send(payload).ok();
    });

    // ── "+ New chat" callback (via AgentBridge global) ────────────────────────
    // Mint a fresh session without restarting agentd: hello{new:true} → the gateway
    // allocates a new session id + empty history, and its session_init reply clears
    // the view + sets current_session_id (the same path session restore uses).
    let tx_new = tx.clone();
    ui.global::<AgentBridge>().on_new_chat(move || {
        // Carry the active persona so the fresh session starts in the right voice
        // (G5 tier-2) — the new session id has no persona until we set one.
        let payload = serde_json::json!({
            "type": "hello", "new": true, "persona": current_persona_slug(),
        })
        .to_string();
        tx_new.send(payload).ok();
    });

    // ── send-message callback ─────────────────────────────────────────────────
    let tx_send = tx.clone();
    let messages_send = messages.clone();
    let send_weak = ui.as_weak();
    ui.on_send_message(move |text| {
        // Pull (and clear) any staged workspace image — image-only prompts are ok.
        let (img_path, img_name) = send_weak
            .upgrade()
            .map(|ui| {
                let p = ui.get_staged_image_path().to_string();
                let n = ui.get_staged_image_name().to_string();
                if !p.is_empty() {
                    ui.set_staged_image_path("".into());
                    ui.set_staged_image_name("".into());
                }
                (p, n)
            })
            .unwrap_or_default();

        if text.is_empty() && img_path.is_empty() {
            return;
        }

        // Fresh exchange — drop any emote APEX was holding so this turn's
        // activity/idle face shows, and APEX can re-emote in its reply.
        clear_face_hold();

        maybe_push_time_divider();
        // The chat bubble shows the text, prefixed with a 🖼 chip line when an
        // image rode along (image-only prompts show just the chip).
        let bubble = if img_path.is_empty() {
            text.to_string()
        } else if text.is_empty() {
            format!("🖼 {img_name}")
        } else {
            format!("🖼 {img_name}\n{text}")
        };
        messages_send.push(MessageItem {
            role: "user".into(),
            text: bubble.into(),
            streaming: false,
            call_id: "".into(),
            tool_name: "".into(),
            tool_args: "".into(),
            tool_output: "".into(),
            tool_status: "".into(),
            awaiting_approval: false,
        });

        let mut frame = serde_json::json!({ "type": "user_prompt", "text": text.as_str() });
        if !img_path.is_empty() {
            frame["images"] = serde_json::json!([{ "path": img_path }]);
        }
        tx_send.send(frame.to_string()).ok();
    });

    // ── stop / cancel callback ────────────────────────────────────────────────
    // Abort the in-flight turn. agentd's cascade_cancel aborts the task but emits
    // no TurnComplete, so we also clear busy + retire pending tool cards locally.
    let tx_stop = tx.clone();
    let stop_weak = ui.as_weak();
    ui.on_stop_turn(move || {
        let payload = serde_json::json!({"type": "user_cancel"}).to_string();
        tx_stop.send(payload).ok();
        clear_pending_tools();
        // Cancel ends the turn without a TurnComplete — reset the adaptive-UI
        // rate rail here too, or the next turn starts pre-throttled.
        UI_TURN_MUTATIONS.with(|m| m.set(UiThread::current(), 0));
        if let Some(ui) = stop_weak.upgrade() {
            ui.set_agent_busy(false);
            ui.set_face_state("idle".into());
        }
    });

    // ── Occipital steer (9c): a clicked link / URL-bar "go here" nudge ─────────
}
