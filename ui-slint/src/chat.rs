//! Chat message stream, Gemini `thought` cards (`UB-01`), approval dispatch + reconnect
//! hydration (`UB-03`), rich replay (`UB-21`), clipboard copy, retry, and type-ahead queue (`U2`).

use std::io::Write;
use std::process::{Command, Stdio};
use std::rc::Rc;

use base64::Engine as _;
use serde_json::Value;
use slint::Model;

use crate::*;

/// Request a smart auto-scroll (only scrolls if `ChatView.at-bottom` is true).
pub(crate) fn bump_scroll(ui: &AppWindow) {
    let t = ui.global::<AgentBridge>().get_chat_scroll_tick();
    ui.global::<AgentBridge>()
        .set_chat_scroll_tick(t.wrapping_add(1));
}

/// Request an unconditional scroll-to-bottom (user prompt sent or session restored).
pub(crate) fn bump_force_scroll(ui: &AppWindow) {
    let t = ui.global::<AgentBridge>().get_chat_force_scroll_tick();
    ui.global::<AgentBridge>()
        .set_chat_force_scroll_tick(t.wrapping_add(1));
}

/// True when `text` contains at least one fenced Markdown ```` ``` ```` block.
pub(crate) fn contains_fenced_code(text: &str) -> bool {
    text.matches("```").count() >= 2
}

/// Extract all fenced ```` ```[lang]\n...\n``` ```` blocks joined by blank lines
/// (falling back to the full text when no closed fence exists). Pure; unit-tested.
pub(crate) fn extract_fenced_code(text: &str) -> String {
    let mut blocks = Vec::new();
    let mut rest = text;
    while let Some(open) = rest.find("```") {
        let after_open = &rest[open + 3..];
        let body_start = after_open.find('\n').map(|i| i + 1).unwrap_or(0);
        let candidate = &after_open[body_start..];
        let Some(close) = candidate.find("```") else {
            break;
        };
        let code = candidate[..close].trim_end_matches(['\r', '\n']);
        if !code.is_empty() {
            blocks.push(code.to_string());
        }
        rest = &candidate[close + 3..];
    }
    if blocks.is_empty() {
        text.to_string()
    } else {
        blocks.join("\n\n")
    }
}

/// Best-effort system clipboard copy (`wl-copy` Wayland, `xclip`, `xsel`) without leaking `AGENTD_TOKEN`.
pub(crate) fn copy_to_system_clipboard(text: String) -> bool {
    let candidates: &[(&str, &[&str])] = &[
        ("wl-copy", &[]),
        ("xclip", &["-selection", "clipboard"]),
        ("xsel", &["--clipboard", "--input"]),
    ];
    for &(bin, args) in candidates {
        let Ok(mut child) = Command::new(bin)
            .args(args)
            .env_remove("AGENTD_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let wrote = child
            .stdin
            .take()
            .is_some_and(|mut sin| sin.write_all(text.as_bytes()).is_ok());
        if wrote && child.wait().is_ok_and(|st| st.success()) {
            return true;
        }
    }
    false
}

pub(crate) fn push_message(mut item: MessageItem) {
    if !item.tool_args.is_empty() && item.tool_args.len() > TOOL_ARGS_DISPLAY_CAP {
        item.tool_args = trunc_chars(&item.tool_args, TOOL_ARGS_DISPLAY_CAP).into();
    }
    if !item.tool_output.is_empty() && item.tool_output.len() > TOOL_OUT_DISPLAY_CAP {
        item.tool_output = trunc_chars(&item.tool_output, TOOL_OUT_DISPLAY_CAP).into();
    }
    if matches!(item.role.as_str(), "user" | "agent") && !item.has_code {
        item.has_code = contains_fenced_code(item.text.as_str());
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

/// Append a `thought` delta (`Event::AgentThinking`, `UB-01`), opening a new
/// `role == "thought"` drawer when the latest row isn't a streaming thought.
pub(crate) fn append_thought_delta(delta: &str) {
    let ut = UiThread::current();
    let appended = MESSAGES.with(|m| {
        let borrow = m.borrow(ut);
        let Some(model) = borrow.as_ref() else {
            return false;
        };
        let len = model.row_count();
        if len > 0 {
            if let Some(mut last) = model.row_data(len - 1) {
                if last.role.as_str() == "thought" && last.streaming {
                    let next = format!("{}{delta}", last.text);
                    last.text = trunc_chars(&next, TOOL_OUT_DISPLAY_CAP).into();
                    model.set_row_data(len - 1, last);
                    return true;
                }
            }
        }
        false
    });
    if !appended {
        finish_last_agent_message();
        push_message(MessageItem {
            role: "thought".into(),
            text: trunc_chars(delta, TOOL_OUT_DISPLAY_CAP).into(),
            streaming: true,
            ..Default::default()
        });
    }
}

/// Close any open streaming `thought` card when text/tool output begins or turn completes.
pub(crate) fn finish_last_thought_message() {
    let ut = UiThread::current();
    MESSAGES.with(|m| {
        let borrow = m.borrow(ut);
        let Some(model) = borrow.as_ref() else {
            return;
        };
        for i in (0..model.row_count()).rev() {
            if let Some(mut item) = model.row_data(i) {
                if item.role.as_str() == "thought" && item.streaming {
                    item.streaming = false;
                    model.set_row_data(i, item);
                    break;
                }
            }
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
                    last.has_code = contains_fenced_code(&new_text);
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
                    if last.streaming && last.text.is_empty() {
                        model.remove(len - 1);
                    } else {
                        last.streaming = false;
                        last.has_code = contains_fenced_code(last.text.as_str());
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
    LAST_STAMP.with(|c| c.set(UiThread::current(), 0));
}

thread_local! {
    pub(crate) static MESSAGES: UiCell<Option<Rc<slint::VecModel<MessageItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static LAST_STAMP: UiScalar<i64> = const { UiScalar::new(0) };
    pub(crate) static FACE_HELD: UiCell<Option<(String, String, f32)>> =
        const { UiCell::new(None) };
    pub(crate) static LAST_USER_PROMPT: UiCell<String> = const { UiCell::new(String::new()) };
}

pub(crate) fn set_face_emote(ui: &AppWindow, state: &str, gaze: &str, intensity: f32) {
    ui.set_face_state(state.into());
    ui.set_face_gaze(gaze.into());
    ui.set_face_intensity(intensity);
    FACE_HELD.with(|h| {
        *h.borrow_mut(UiThread::current()) = Some((state.to_string(), gaze.to_string(), intensity))
    });
}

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

pub(crate) fn clear_face_hold() {
    FACE_HELD.with(|h| *h.borrow_mut(UiThread::current()) = None);
}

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
        ..Default::default()
    });
}

pub(crate) fn update_clock(ui: &AppWindow) {
    let now = chrono::Local::now();
    let clock = ui.global::<Clock>();
    clock.set_time(now.format("%H:%M").to_string().into());
    clock.set_date(now.format("%a %-d %b").to_string().into());
}

pub(crate) fn find_tool_row(call_id: &str) -> Option<usize> {
    MESSAGES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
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

pub(crate) fn clear_pending_tools() {
    finish_last_thought_message();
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

/// Thread-safe (`Send`) intermediate representation of a replayed transcript row (`D9`, `H-22`).
/// Base64 images decode off the UI thread into `SharedPixelBuffer<Rgba8Pixel>` and
/// wrap into `!Send` `slint::Image` only on the Slint main thread.
pub(crate) struct ReplayedEntry {
    pub(crate) role: &'static str,
    pub(crate) text: String,
    pub(crate) call_id: String,
    pub(crate) tool_name: String,
    pub(crate) tool_args: String,
    pub(crate) tool_output: String,
    pub(crate) tool_status: &'static str,
    pub(crate) image_buf: Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>>,
}

impl ReplayedEntry {
    pub(crate) fn into_message_item(self) -> MessageItem {
        let has_code = matches!(self.role, "user" | "agent") && contains_fenced_code(&self.text);
        let (has_image, inline_image) = match self.image_buf {
            Some(buf) => (true, slint::Image::from_rgba8(buf)),
            None => (false, slint::Image::default()),
        };
        MessageItem {
            role: self.role.into(),
            text: self.text.into(),
            streaming: false,
            call_id: self.call_id.into(),
            tool_name: self.tool_name.into(),
            tool_args: self.tool_args.into(),
            tool_output: self.tool_output.into(),
            tool_status: self.tool_status.into(),
            awaiting_approval: false,
            has_code,
            is_error: false,
            has_image,
            inline_image,
        }
    }
}

fn decode_inline_b64_image(block: &Value) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    let source = if block.get("source").is_some() {
        &block["source"]
    } else {
        block
    };
    let mime = source["media_type"].as_str().unwrap_or("");
    if !matches!(
        mime.to_ascii_lowercase().as_str(),
        "image/png" | "image/jpeg" | "image/jpg" | "image/webp" | "image/gif" | "image/bmp"
    ) {
        return None;
    }
    let b64 = source["data"].as_str()?.trim();
    if b64.is_empty() || b64.len() > 8 * 1024 * 1024 {
        return None;
    }
    let cleaned: String = b64.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .ok()?;
    let img = image::load_from_memory(&bytes).ok()?;
    let thumb = if img.width() > 360 || img.height() > 360 {
        img.thumbnail(360, 360)
    } else {
        img
    };
    let rgba = thumb.to_rgba8();
    Some(
        slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            rgba.as_raw(),
            rgba.width(),
            rgba.height(),
        ),
    )
}

/// Off-thread transcript parser preserving `thinking` blocks (`UB-01`),
/// `tool_result.is_error` red failure status (`UB-21`), and `ContentBlock::Image` thumbnails (`UB-21`).
pub(crate) fn replay_history_send(history: &[Value]) -> Vec<ReplayedEntry> {
    // Pass 1: collect `(output, is_error)` keyed by `tool_use_id`.
    let mut tool_results: std::collections::HashMap<String, (String, bool)> = Default::default();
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
                let is_err = block["is_error"].as_bool().unwrap_or(false);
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
                tool_results.insert(id, (output, is_err));
            }
        }
    }

    // Pass 2: build ReplayedEntry rows in conversation order.
    let mut items = Vec::new();
    for msg in history {
        match msg["role"].as_str() {
            Some("user") => {
                if let Some(content) = msg["content"].as_array() {
                    let mut user_texts = Vec::new();
                    let mut first_img = None;
                    for block in content {
                        match block["type"].as_str() {
                            Some("text") => {
                                let t = block["text"].as_str().unwrap_or("").trim();
                                if !t.is_empty() {
                                    user_texts.push(t.to_string());
                                }
                            }
                            Some("image") if first_img.is_none() => {
                                first_img = decode_inline_b64_image(block);
                            }
                            _ => {}
                        }
                    }
                    let joined = user_texts.join("\n");
                    if !joined.is_empty() || first_img.is_some() {
                        items.push(ReplayedEntry {
                            role: "user",
                            text: joined,
                            call_id: String::new(),
                            tool_name: String::new(),
                            tool_args: String::new(),
                            tool_output: String::new(),
                            tool_status: "",
                            image_buf: first_img,
                        });
                    }
                }
            }
            Some("assistant") => {
                if let Some(content) = msg["content"].as_array() {
                    let thought: String = content
                        .iter()
                        .filter(|b| b["type"].as_str() == Some("thinking"))
                        .filter_map(|b| b["thinking"].as_str())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n\n");
                    if !thought.is_empty() {
                        items.push(ReplayedEntry {
                            role: "thought",
                            text: trunc_chars(&thought, TOOL_OUT_DISPLAY_CAP),
                            call_id: String::new(),
                            tool_name: String::new(),
                            tool_args: String::new(),
                            tool_output: String::new(),
                            tool_status: "",
                            image_buf: None,
                        });
                    }

                    let text: String = content
                        .iter()
                        .filter(|b| b["type"].as_str() == Some("text"))
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("");
                    if !text.is_empty() {
                        items.push(ReplayedEntry {
                            role: "agent",
                            text,
                            call_id: String::new(),
                            tool_name: String::new(),
                            tool_args: String::new(),
                            tool_output: String::new(),
                            tool_status: "",
                            image_buf: None,
                        });
                    }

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
                        let (output, status) = match tool_results.get(&id) {
                            Some((out, true)) => (out.clone(), "error"),
                            Some((out, false)) => (out.clone(), "done"),
                            None => (String::new(), "running"),
                        };
                        items.push(ReplayedEntry {
                            role: "tool",
                            text: String::new(),
                            call_id: id,
                            tool_name: name,
                            tool_args: args,
                            tool_output: output,
                            tool_status: status,
                            image_buf: None,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    items
}

/// Fetch `GET /api/approvals/pending?session=<sid>` and re-arm pending tool approval
/// cards + 53-bit nonces after a WS reconnect or session switch (`UB-03`).
pub(crate) async fn hydrate_pending_approvals(
    client: &reqwest::Client,
    base: &str,
    session_id: u64,
    ui_weak: slint::Weak<AppWindow>,
) {
    let v = json_get(
        client,
        format!("{base}/api/approvals/pending?session={session_id}"),
    )
    .await;
    let Some(arr) = v["approvals"].as_array() else {
        return;
    };
    if arr.is_empty() {
        return;
    }
    let mut pending: Vec<(String, String, String, u64)> = Vec::new();
    for entry in arr {
        let call = &entry["call"];
        let Some(cid) = call["id"].as_u64().map(|n| n.to_string()) else {
            continue;
        };
        let tool = call["tool"].as_str().unwrap_or("tool").to_string();
        let args = if call["args"].is_null() {
            String::new()
        } else {
            serde_json::to_string_pretty(&call["args"]).unwrap_or_default()
        };
        let nonce = entry["nonce_str"]
            .as_str()
            .and_then(|s| s.parse::<u64>().ok())
            .or_else(|| entry["nonce"].as_u64())
            .unwrap_or(0);
        if nonce == 0 {
            continue;
        }
        approval_nonces()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(cid.clone(), nonce);
        pending.push((cid, tool, args, nonce));
    }
    if pending.is_empty() {
        return;
    }
    slint::invoke_from_event_loop(move || {
        let Some(ui) = ui_weak.upgrade() else { return };
        if ui.get_current_session_id().as_str() != session_id.to_string() {
            return;
        }
        for (call_id, tool_name, tool_args, _) in pending {
            let preview: String = tool_args.chars().take(60).collect();
            board_add_blocked(&call_id, &tool_name, &preview);
            if let Some(row) = find_tool_row(&call_id) {
                update_tool_row(row, |item| {
                    item.awaiting_approval = true;
                    item.tool_status = "running".into();
                });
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
        }
        board_active("waiting for approval");
        ui.set_face_state("alert".into());
        ui.set_agent_busy(true);
        bump_scroll(&ui);
    })
    .ok();
}

pub(crate) fn wire_chat(
    ui: &AppWindow,
    messages: &Rc<slint::VecModel<MessageItem>>,
    shared: &SharedCtx,
) {
    let tx = &shared.ws_tx;
    let rt = &shared.rt;

    // ── approve / reject callbacks (via AgentBridge global) ───────────────────
    let tx_approve = tx.clone();
    ui.global::<AgentBridge>().on_approve_tool(move |call_id| {
        if let Some(row) = find_tool_row(call_id.as_str()) {
            update_tool_row(row, |item| item.awaiting_approval = false);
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

    // ── Copy / Code Copy / Retry / Type-Ahead Queue (`U2`) ───────────────────
    {
        let rt_cp = rt.clone();
        ui.global::<AgentBridge>().on_copy_text(move |txt| {
            let s = txt.to_string();
            if s.is_empty() {
                return;
            }
            rt_cp.spawn_blocking(move || {
                if copy_to_system_clipboard(s) {
                    notify(ToastKind::Info, "Copied to clipboard");
                } else {
                    notify(
                        ToastKind::Warn,
                        "No clipboard helper (wl-copy / xclip) installed",
                    );
                }
            });
        });
    }
    {
        let rt_cc = rt.clone();
        ui.global::<AgentBridge>().on_copy_code(move |txt| {
            let code = extract_fenced_code(txt.as_str());
            if code.is_empty() {
                return;
            }
            rt_cc.spawn_blocking(move || {
                if copy_to_system_clipboard(code) {
                    notify(ToastKind::Success, "Copied code block");
                } else {
                    notify(
                        ToastKind::Warn,
                        "No clipboard helper (wl-copy / xclip) installed",
                    );
                }
            });
        });
    }
    {
        let uw_q = ui.as_weak();
        ui.global::<AgentBridge>().on_queue_prompt(move |txt| {
            let s = txt.trim().to_string();
            if s.is_empty() {
                return;
            }
            if let Some(ui) = uw_q.upgrade() {
                let prev = ui.global::<AgentBridge>().get_queued_prompt().to_string();
                let merged = if prev.is_empty() {
                    s
                } else {
                    format!("{prev}\n{s}")
                };
                ui.global::<AgentBridge>().set_queued_prompt(merged.into());
            }
        });
    }
    {
        let uw_qc = ui.as_weak();
        ui.global::<AgentBridge>().on_clear_queued_prompt(move || {
            if let Some(ui) = uw_qc.upgrade() {
                ui.global::<AgentBridge>().set_queued_prompt("".into());
            }
        });
    }
    {
        let uw_ret = ui.as_weak();
        ui.global::<AgentBridge>().on_retry_last(move || {
            let Some(ui) = uw_ret.upgrade() else { return };
            if ui.get_agent_busy() {
                return;
            }
            let last = LAST_USER_PROMPT.with(|p| p.borrow(UiThread::current()).clone());
            if !last.is_empty() {
                ui.invoke_send_message(last.into());
            }
        });
    }

    // ── "+ New chat" callback ─────────────────────────────────────────────────
    let tx_new = tx.clone();
    let uw_new = ui.as_weak();
    ui.global::<AgentBridge>().on_new_chat(move || {
        if let Some(ui) = uw_new.upgrade() {
            ui.global::<AgentBridge>().set_queued_prompt("".into());
        }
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

        if !text.is_empty() {
            LAST_USER_PROMPT.with(|p| *p.borrow_mut(UiThread::current()) = text.to_string());
        }

        clear_face_hold();
        maybe_push_time_divider();
        let bubble = if img_path.is_empty() {
            text.to_string()
        } else if text.is_empty() {
            format!("🖼 {img_name}")
        } else {
            format!("🖼 {img_name}\n{text}")
        };
        let has_code = contains_fenced_code(&bubble);
        messages_send.push(MessageItem {
            role: "user".into(),
            text: bubble.into(),
            has_code,
            ..Default::default()
        });
        if let Some(ui) = send_weak.upgrade() {
            ui.set_agent_busy(true);
            ui.set_face_state("thinking".into());
            bump_force_scroll(&ui);
        }

        let mut frame = serde_json::json!({ "type": "user_prompt", "text": text.as_str() });
        if !img_path.is_empty() {
            frame["images"] = serde_json::json!([{ "path": img_path }]);
        }
        tx_send.send(frame.to_string()).ok();
    });

    // ── stop / cancel callback ────────────────────────────────────────────────
    let tx_stop = tx.clone();
    let stop_weak = ui.as_weak();
    ui.on_stop_turn(move || {
        let payload = serde_json::json!({"type": "user_cancel"}).to_string();
        tx_stop.send(payload).ok();
        clear_pending_tools();
        UI_TURN_MUTATIONS.with(|m| m.set(UiThread::current(), 0));
        if let Some(ui) = stop_weak.upgrade() {
            ui.global::<AgentBridge>().set_queued_prompt("".into());
            ui.set_agent_busy(false);
            ui.set_face_state("idle".into());
        }
    });
}
