//! Client-side `arecord` STT capture and `/api/tts` → `aplay` voice synthesis.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde_json::Value;

use crate::*;
pub(crate) fn mic_wav_path() -> std::path::PathBuf {
    if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
        if !dir.trim().is_empty() {
            return std::path::PathBuf::from(dir).join("apex_mic_capture.wav");
        }
    }
    let uid = unsafe { libc::geteuid() };
    std::env::temp_dir().join(format!("apex_mic_capture_{uid}.wav"))
}

pub(crate) fn mic_recorder() -> &'static std::sync::Mutex<Option<tokio::process::Child>> {
    static R: std::sync::OnceLock<std::sync::Mutex<Option<tokio::process::Child>>> =
        std::sync::OnceLock::new();
    R.get_or_init(|| std::sync::Mutex::new(None))
}

/// Start a local arecord capturing 16 kHz mono WAV. Returns true on spawn success.
/// Capture device defaults to ALSA "default" (the user session's mic); override with
/// ALSA_CAPTURE_DEVICE. A 120 s cap guards against a forgotten recording.
pub(crate) fn mic_record_start() -> bool {
    if let Ok(mut g) = mic_recorder().lock() {
        if let Some(mut c) = g.take() {
            let _ = c.start_kill();
        }
    }
    let wav = mic_wav_path();
    let _ = std::fs::remove_file(&wav);
    let mut cmd = tokio::process::Command::new("arecord");
    cmd.env_remove("AGENTD_TOKEN");
    if let Ok(dev) = std::env::var("ALSA_CAPTURE_DEVICE") {
        if !dev.trim().is_empty() {
            cmd.args(["-D", &dev]);
        }
    }
    cmd.args(["-q", "-f", "S16_LE", "-r", "16000", "-c", "1", "-d", "120"])
        .arg(&wav);
    cmd.kill_on_drop(true);
    match cmd.spawn() {
        Ok(child) => {
            if let Ok(mut g) = mic_recorder().lock() {
                *g = Some(child);
            }
            true
        }
        Err(_) => false,
    }
}

/// Stop arecord (SIGINT → clean WAV header) and transcribe via /api/transcribe.
pub(crate) async fn mic_stop_and_transcribe(client: &reqwest::Client, base_url: &str) -> String {
    let child = mic_recorder().lock().ok().and_then(|mut g| g.take());
    let Some(mut child) = child else {
        return String::new();
    };
    // SIGINT (not kill/SIGKILL) so arecord finalizes the WAV header before exit.
    if let Some(pid) = child.id() {
        unsafe {
            libc::kill(pid as i32, libc::SIGINT);
        }
    }
    let _ = child.wait().await;
    let wav = mic_wav_path();
    let Ok(bytes) = tokio::fs::read(&wav).await else {
        return String::new();
    };
    let _ = tokio::fs::remove_file(&wav).await;
    if bytes.is_empty() {
        return String::new();
    }
    match client
        .post(format!("{base_url}/api/transcribe"))
        .body(bytes)
        .timeout(std::time::Duration::from_secs(35))
        .send()
        .await
    {
        Ok(resp) => resp
            .json::<Value>()
            .await
            .ok()
            .and_then(|v| v["text"].as_str().map(|s| s.trim().to_string()))
            .unwrap_or_default(),
        Err(_) => String::new(),
    }
}

// Client-side TTS: fetch the synthesized WAV from /api/tts and play it on THIS
// machine's audio. ui-slint runs in the user's session (desktop) or as root with
// ALSA (kiosk), so its `aplay` reaches the local speakers — unlike agentd, which
// runs as the sandboxed `agentd` user and can't reach a desktop's PipeWire session.
// Falls back to server-side /api/speak if the fetch or local playback fails.
pub(crate) async fn speak_text(client: &reqwest::Client, base: &str, text: String) {
    let wav = async {
        let r = client
            .post(format!("{base}/api/tts"))
            .json(&serde_json::json!({ "text": &text }))
            .timeout(std::time::Duration::from_secs(30))
            .send()
            .await
            .ok()?;
        if !r.status().is_success() {
            return None;
        }
        let b = r.bytes().await.ok()?;
        (!b.is_empty()).then(|| b.to_vec())
    }
    .await;

    if let Some(bytes) = wav {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros();
        let path = format!("/tmp/apex_tts_{stamp}.wav");
        if tokio::fs::write(&path, &bytes).await.is_ok() {
            let played = tokio::process::Command::new("aplay")
                .args(["-q", &path])
                .output()
                .await
                .map(|o| o.status.success())
                .unwrap_or(false);
            let _ = tokio::fs::remove_file(&path).await;
            if played {
                return;
            }
        }
    }
    // Fallback: server-side playback (kiosk/headless where agentd owns the audio).
    let _ = client
        .post(format!("{base}/api/speak"))
        .json(&serde_json::json!({ "text": text }))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await;
}

// Context shared between the WS task and dispatch_event.

pub(crate) fn wire_voice(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let tx = &shared.ws_tx;
    let tts_enabled = Arc::clone(&shared.tts_enabled);
    // ── toggle-recording callback ─────────────────────────────────────────────
    // First tap  → POST /api/record/start → set recording=true
    // Second tap → POST /api/record/stop  → whisper transcription → auto-send
    let rt_h_rec = rt.clone();
    let client_rec = Arc::clone(&http_client);
    let base_rec = http_base.clone();
    let ui_weak_rec = ui.as_weak();
    let tx_rec = tx.clone();
    ui.on_toggle_recording(move || {
        let currently_recording = ui_weak_rec
            .upgrade()
            .map(|u| u.get_recording())
            .unwrap_or(false);
        let client = Arc::clone(&client_rec);
        let base = base_rec.clone();
        let ui_w = ui_weak_rec.clone();
        let tx = tx_rec.clone();
        let rt_h = rt_h_rec.clone();
        if !currently_recording {
            rt_h.spawn(async move {
                let ok = mic_record_start();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_w.upgrade() {
                        if ok {
                            ui.set_recording(true);
                            ui.set_face_state("listening".into());
                        } else {
                            toast(ToastKind::Error, "Microphone unavailable");
                        }
                    }
                })
                .ok();
            });
        } else {
            rt_h.spawn(async move {
                let text = mic_stop_and_transcribe(&client, &base).await;
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_w.upgrade() {
                        ui.set_recording(false);
                        if !ui.get_agent_busy() {
                            ui.set_face_state("idle".into());
                        }
                        if !text.is_empty() {
                            maybe_push_time_divider();
                            push_message(MessageItem {
                                role: "user".into(),
                                text: text.clone().into(),
                                streaming: false,
                                call_id: "".into(),
                                tool_name: "".into(),
                                tool_args: "".into(),
                                tool_output: "".into(),
                                tool_status: "".into(),
                                awaiting_approval: false,
                            });
                            let payload =
                                serde_json::json!({"type":"user_prompt","text":&text}).to_string();
                            tx.send(payload).ok();
                            bump_scroll(&ui);
                        }
                    }
                })
                .ok();
            });
        }
    });

    // ── toggle-tts callback ───────────────────────────────────────────────────
    let tts_flag = Arc::clone(&tts_enabled);
    let ui_weak_tts = ui.as_weak();
    ui.on_toggle_tts(move || {
        let new_val = !tts_flag.load(Ordering::SeqCst);
        tts_flag.store(new_val, Ordering::SeqCst);
        if let Some(ui) = ui_weak_tts.upgrade() {
            ui.set_tts_enabled(new_val);
        }
    });
}
