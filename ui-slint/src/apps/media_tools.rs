//! Audio Editor (`🎛`) waveform/audition/processor and Sonus (`🎵`) client-side track player (`U3`, `UB-04`).

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use slint::Model;

use crate::*;

thread_local! {
    pub(crate) static AUDIO_FILES: UiCell<Option<Rc<slint::VecModel<AudioFileItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static WAVEFORM: UiCell<Option<Rc<slint::VecModel<f32>>>> =
        const { UiCell::new(None) };
    pub(crate) static SONUS_FILES: UiCell<Option<Rc<slint::VecModel<SonusFileItem>>>> =
        const { UiCell::new(None) };
    pub(crate) static SONUS_SERVER_FALLBACK_ACTIVE: UiScalar<bool> = const { UiScalar::new(false) };
}

pub(crate) fn replace_audio_files(items: Vec<AudioFileItem>) {
    AUDIO_FILES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for item in items {
                model.push(item);
            }
        }
    });
}

pub(crate) fn replace_waveform(samples: Vec<f32>) {
    WAVEFORM.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for s in samples {
                model.push(s);
            }
        }
    });
}

pub(crate) fn replace_sonus_files(items: Vec<SonusFileItem>) {
    SONUS_FILES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
            for item in items {
                model.push(item);
            }
        }
    });
}

fn sonus_playlist_names() -> Vec<String> {
    SONUS_FILES.with(|m| {
        let borrow = m.borrow(UiThread::current());
        let Some(model) = borrow.as_ref() else {
            return Vec::new();
        };
        (0..model.row_count())
            .filter_map(|i| model.row_data(i).map(|r| r.name.to_string()))
            .collect()
    })
}

/// Pure playlist neighbor computation (`delta = -1` prev, `+1` next).
pub(crate) fn next_sonus_track(
    playlist: &[String],
    current: &str,
    delta: i32,
    wrap: bool,
) -> Option<String> {
    if playlist.is_empty() {
        return None;
    }
    let Some(cur_ix) = playlist.iter().position(|n| n == current) else {
        return playlist.first().cloned();
    };
    let next_ix = cur_ix as isize + delta as isize;
    if next_ix >= 0 && (next_ix as usize) < playlist.len() {
        Some(playlist[next_ix as usize].clone())
    } else if wrap {
        let wrapped = next_ix.rem_euclid(playlist.len() as isize) as usize;
        Some(playlist[wrapped].clone())
    } else {
        None
    }
}

pub(crate) async fn fetch_audio_files(
    client: &reqwest::Client,
    base_url: &str,
) -> Vec<AudioFileItem> {
    let body = match with_ws_agent(client.get(format!("{base_url}/api/audio/files")))
        .timeout(std::time::Duration::from_secs(10))
        .send()
        .await
    {
        Ok(r) if r.status().is_success() => r.json::<Value>().await.unwrap_or(Value::Null),
        _ => Value::Null,
    };
    body["files"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|f| AudioFileItem {
            path: f["path"].as_str().unwrap_or("").into(),
            name: f["name"].as_str().unwrap_or("").into(),
            size_label: human_size(f["size"].as_u64().unwrap_or(0)).into(),
        })
        .collect()
}

pub(crate) async fn fetch_waveform(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
) -> (Vec<f32>, String) {
    let resp = with_ws_agent(client.post(format!("{base_url}/api/audio/waveform")))
        .json(&serde_json::json!({"path": path, "samples": 240}))
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await;
    let body: Value = match resp {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    let raw: Vec<f32> = body["samples"]
        .as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|v| v.as_f64().unwrap_or(0.0) as f32)
        .collect();
    let peak = raw.iter().copied().fold(0.0f32, f32::max).max(1e-6);
    let norm: Vec<f32> = raw.iter().map(|s| (s / peak).clamp(0.0, 1.0)).collect();
    let dur = body["duration_s"].as_f64().unwrap_or(0.0);
    let dur_label = if dur > 0.0 {
        format!("{}:{:02}", (dur as u64) / 60, (dur as u64) % 60)
    } else {
        String::new()
    };
    (norm, dur_label)
}

pub(crate) async fn fetch_audio_stats(
    client: &reqwest::Client,
    base_url: &str,
    path: &str,
) -> String {
    let resp = with_ws_agent(client.post(format!("{base_url}/api/audio/analyze")))
        .json(&serde_json::json!({"path": path}))
        .timeout(std::time::Duration::from_secs(30))
        .send()
        .await;
    let body: Value = match resp {
        Ok(r) => r.json().await.unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    if !body["error"].is_null() {
        return format!("analyze failed: {}", body["error"].as_str().unwrap_or("?"));
    }
    let fmt = body["format"].as_str().unwrap_or("?");
    let sr = body["sample_rate"].as_u64().unwrap_or(0);
    let ch = body["channels"].as_u64().unwrap_or(0);
    let lufs = body["lufs_integrated"].as_f64().unwrap_or(-99.0);
    let peak = body["peak_db"].as_f64().unwrap_or(-99.0);
    let rms = body["rms_db"].as_f64().unwrap_or(-99.0);
    let clip = body["has_clipping"].as_bool().unwrap_or(false);
    format!(
        "{fmt} · {} kHz · {}ch    LUFS {lufs:.1} · peak {peak:.1} dB · RMS {rms:.1} dB{}",
        sr / 1000,
        ch,
        if clip { " · ⚠ clipping" } else { "" },
    )
}

pub(crate) fn audio_op_chain(op: &str) -> Vec<Value> {
    match op {
        "normalize" => vec![serde_json::json!({"type": "normalize"})],
        "trim_silence" => vec![serde_json::json!({"type": "trim_silence"})],
        "peak_limit" => vec![serde_json::json!({"type": "peak_limit"})],
        "clean" => vec![
            serde_json::json!({"type": "trim_silence"}),
            serde_json::json!({"type": "normalize"}),
            serde_json::json!({"type": "peak_limit"}),
        ],
        _ => Vec::new(),
    }
}

pub(crate) async fn fetch_sonus_files(
    client: &reqwest::Client,
    base_url: &str,
) -> Vec<SonusFileItem> {
    let body = json_get(client, format!("{base_url}/api/sonus/files")).await;
    body.as_array()
        .unwrap_or(&vec![])
        .iter()
        .map(|f| SonusFileItem {
            name: f["name"].as_str().unwrap_or("").into(),
            size_label: human_size(f["size"].as_u64().unwrap_or(0)).into(),
        })
        .collect()
}

pub(crate) fn wire_audio_and_sonus(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;

    // Register shared MediaBridge EOF completion hook (`UB-04`: clear Sonus `now-playing`
    // or auto-advance to the next track when `sonus-auto-advance` is enabled).
    set_media_eof_hook(|ui, surface| {
        if surface == MediaSurface::Sonus {
            let cur = ui.get_sonus_now_playing().to_string();
            let auto_adv = ui.global::<MediaBridge>().get_sonus_auto_advance();
            if auto_adv && !cur.is_empty() {
                let list = sonus_playlist_names();
                if let Some(next_name) = next_sonus_track(&list, &cur, 1, false) {
                    ui.invoke_play_sonus(next_name.into());
                    return;
                }
            }
            ui.set_sonus_now_playing("".into());
        }
    });

    // ── Audio Editor (🎛️) — list / select / audition / process ─────────────
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        ui.on_refresh_audio(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            rt_h.spawn(async move {
                let items = fetch_audio_files(&client, &base).await;
                slint::invoke_from_event_loop(move || replace_audio_files(items)).ok();
            });
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_select_audio(move |path, name| {
            let client = Arc::clone(&client);
            let base = base.clone();
            let ui_w = ui_weak.clone();
            let p = path.to_string();
            if let Some(ui) = ui_w.upgrade() {
                media_player_stop_surface(&ui, MediaSurface::AudioEditor);
                ui.set_audio_selected_path(path.clone());
                ui.set_audio_selected_name(name.clone());
                ui.set_audio_stats("".into());
                ui.set_audio_duration("".into());
                ui.set_audio_busy(true);
            }
            replace_waveform(Vec::new());
            rt_h.spawn(async move {
                let (samples, dur) = fetch_waveform(&client, &base, &p).await;
                let stats = fetch_audio_stats(&client, &base, &p).await;
                slint::invoke_from_event_loop(move || {
                    replace_waveform(samples);
                    if let Some(ui) = ui_w.upgrade() {
                        ui.set_audio_duration(dur.into());
                        ui.set_audio_stats(stats.into());
                        ui.set_audio_busy(false);
                    }
                })
                .ok();
            });
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.global::<MediaBridge>().on_play_editor(move |rel_path| {
            let rel = rel_path.to_string();
            if rel.is_empty() {
                return;
            }
            if !has_local_audio_pipeline() {
                notify(
                    ToastKind::Error,
                    "Local ffmpeg/aplay not found on PATH for audio audition",
                );
                return;
            }
            if let Some(ui) = ui_weak.upgrade() {
                let mb = ui.global::<MediaBridge>();
                mb.set_active_surface("audio-editor".into());
                mb.set_state("loading".into());
                mb.set_progress(0.0);
            }
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw = ui_weak.clone();
            let rt_play = rt_h.clone();
            let ws_ag = active_workspace_agent();
            rt_h.spawn(async move {
                let ext = rel.rsplit('.').next().unwrap_or("wav");
                let url = format!(
                    "{base}/api/workspace/download?path={}",
                    percent_encode_component(&rel)
                );
                let cached =
                    download_media_to_cache(&client, &url, Some(&ws_ag), &format!("ed_{rel}"), ext)
                        .await;
                match cached {
                    Ok(local_path) => {
                        let probe = probe_media_file(&local_path).await;
                        slint::invoke_from_event_loop(move || {
                            if let Some(ui) = uw.upgrade() {
                                if ui.get_audio_selected_path().as_str() == rel {
                                    media_player_start_file(
                                        &ui,
                                        &rt_play,
                                        MediaSurface::AudioEditor,
                                        local_path,
                                        probe,
                                        0.0,
                                    );
                                }
                            }
                        })
                        .ok();
                    }
                    Err(e) => {
                        notify(ToastKind::Error, format!("Audio audition failed: {e}"));
                        slint::invoke_from_event_loop(move || {
                            if let Some(ui) = uw.upgrade() {
                                media_player_stop_surface(&ui, MediaSurface::AudioEditor);
                            }
                        })
                        .ok();
                    }
                }
            });
        });
    }

    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>().on_toggle_editor_pause(move || {
            if let Some(ui) = uw.upgrade() {
                if !media_player_toggle_pause(&ui, &rt_h, MediaSurface::AudioEditor) {
                    let sel = ui.get_audio_selected_path();
                    if !sel.is_empty() {
                        ui.global::<MediaBridge>().invoke_play_editor(sel);
                    }
                }
            }
        });
    }

    {
        let uw = ui.as_weak();
        ui.global::<MediaBridge>().on_stop_editor(move || {
            if let Some(ui) = uw.upgrade() {
                media_player_stop_surface(&ui, MediaSurface::AudioEditor);
            }
        });
    }

    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>().on_seek_editor(move |frac| {
            if let Some(ui) = uw.upgrade() {
                media_player_seek(&ui, &rt_h, MediaSurface::AudioEditor, frac);
            }
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_process_audio(move |path, op| {
            let ops = audio_op_chain(&op);
            if ops.is_empty() {
                return;
            }
            let client = Arc::clone(&client);
            let base = base.clone();
            let ui_w = ui_weak.clone();
            let p = path.to_string();
            if let Some(ui) = ui_w.upgrade() {
                ui.set_audio_busy(true);
            }
            rt_h.spawn(async move {
                let resp = with_ws_agent(client.post(format!("{base}/api/audio/process")))
                    .json(&serde_json::json!({"path": p, "ops": ops}))
                    .timeout(std::time::Duration::from_secs(120))
                    .send()
                    .await;
                let body: Value = match resp {
                    Ok(r) => r.json().await.unwrap_or(Value::Null),
                    Err(_) => Value::Null,
                };
                if let Some(out_rel) = body["output_path"].as_str() {
                    notify(ToastKind::Success, format!("Processed → {out_rel}"));
                } else {
                    let err = body["error"].as_str().unwrap_or("ffmpeg processing failed");
                    notify(ToastKind::Error, format!("Audio processing failed: {err}"));
                }
                let items = fetch_audio_files(&client, &base).await;
                slint::invoke_from_event_loop(move || {
                    replace_audio_files(items);
                    if let Some(ui) = ui_w.upgrade() {
                        ui.set_audio_busy(false);
                    }
                })
                .ok();
            });
        });
    }

    // ── Sonus player (🎵) — client-side PipeWire/ALSA stream (`UB-04`) ──────
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        ui.on_refresh_sonus(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            rt_h.spawn(async move {
                let items = fetch_sonus_files(&client, &base).await;
                slint::invoke_from_event_loop(move || replace_sonus_files(items)).ok();
            });
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_play_sonus(move |name| {
            let n = name.to_string();
            if n.is_empty() {
                return;
            }
            let client = Arc::clone(&client);
            let base = base.clone();
            let ui_w = ui_weak.clone();

            if let Some(ui) = ui_w.upgrade() {
                ui.set_sonus_now_playing(name.clone());
                let mb = ui.global::<MediaBridge>();
                mb.set_active_surface("sonus".into());
                mb.set_state("loading".into());
                mb.set_progress(0.0);
                mb.set_time_label("loading…".into());
            }

            if has_local_audio_pipeline() {
                SONUS_SERVER_FALLBACK_ACTIVE.with(|f| f.set(UiThread::current(), false));
                let rt_play = rt_h.clone();
                rt_h.spawn(async move {
                    let ext = n.rsplit('.').next().unwrap_or("mp3");
                    let url = format!(
                        "{base}/api/sonus/stream?name={}",
                        percent_encode_component(&n)
                    );
                    let cached =
                        download_media_to_cache(&client, &url, None, &format!("sonus_{n}"), ext)
                            .await;
                    match cached {
                        Ok(local_path) => {
                            let probe = probe_media_file(&local_path).await;
                            slint::invoke_from_event_loop(move || {
                                if let Some(ui) = ui_w.upgrade() {
                                    if ui.get_sonus_now_playing().as_str() == n {
                                        media_player_start_file(
                                            &ui,
                                            &rt_play,
                                            MediaSurface::Sonus,
                                            local_path,
                                            probe,
                                            0.0,
                                        );
                                    }
                                }
                            })
                            .ok();
                        }
                        Err(e) => {
                            notify(ToastKind::Error, format!("Sonus stream failed: {e}"));
                            slint::invoke_from_event_loop(move || {
                                if let Some(ui) = ui_w.upgrade() {
                                    ui.set_sonus_now_playing("".into());
                                    media_player_stop_surface(&ui, MediaSurface::Sonus);
                                }
                            })
                            .ok();
                        }
                    }
                });
            } else {
                // Kiosk fallback only when local `ffmpeg`/`aplay` is absent from `ui-slint`'s PATH.
                SONUS_SERVER_FALLBACK_ACTIVE.with(|f| f.set(UiThread::current(), true));
                rt_h.spawn(async move {
                    let resp = client
                        .post(format!("{base}/api/sonus/play"))
                        .json(&serde_json::json!({"name": n}))
                        .timeout(std::time::Duration::from_secs(8))
                        .send()
                        .await;
                    let ok = match resp {
                        Ok(r) if r.status().is_success() => r
                            .json::<Value>()
                            .await
                            .ok()
                            .and_then(|v| v["ok"].as_bool())
                            .unwrap_or(false),
                        _ => false,
                    };
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_w.upgrade() {
                            if ok {
                                ui.global::<MediaBridge>().set_state("playing".into());
                                ui.global::<MediaBridge>()
                                    .set_time_label("kiosk speaker".into());
                            } else {
                                notify(
                                    ToastKind::Error,
                                    "Playback failed (missing local aplay & server ALSA)",
                                );
                                ui.set_sonus_now_playing("".into());
                                ui.global::<MediaBridge>().set_state("idle".into());
                            }
                        }
                    })
                    .ok();
                });
            }
        });
    }

    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let ui_weak = ui.as_weak();
        ui.on_stop_sonus(move || {
            let fallback =
                SONUS_SERVER_FALLBACK_ACTIVE.with(|f| f.replace(UiThread::current(), false));
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_sonus_now_playing("".into());
                media_player_stop_surface(&ui, MediaSurface::Sonus);
            }
            if fallback {
                let client = Arc::clone(&client);
                let base = base.clone();
                rt_h.spawn(async move {
                    let _ = client
                        .post(format!("{base}/api/sonus/stop"))
                        .timeout(std::time::Duration::from_secs(8))
                        .send()
                        .await;
                });
            }
        });
    }

    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>().on_toggle_sonus_pause(move || {
            if let Some(ui) = uw.upgrade() {
                if !media_player_toggle_pause(&ui, &rt_h, MediaSurface::Sonus) {
                    let cur = ui.get_sonus_now_playing().to_string();
                    if !cur.is_empty() {
                        ui.invoke_play_sonus(cur.into());
                    } else if let Some(first) = sonus_playlist_names().into_iter().next() {
                        ui.invoke_play_sonus(first.into());
                    }
                }
            }
        });
    }

    {
        let rt_h = rt.clone();
        let uw = ui.as_weak();
        ui.global::<MediaBridge>().on_seek_sonus(move |frac| {
            if let Some(ui) = uw.upgrade() {
                media_player_seek(&ui, &rt_h, MediaSurface::Sonus, frac);
            }
        });
    }

    {
        let uw = ui.as_weak();
        ui.global::<MediaBridge>().on_step_sonus(move |delta| {
            if let Some(ui) = uw.upgrade() {
                let cur = ui.get_sonus_now_playing().to_string();
                let list = sonus_playlist_names();
                if let Some(next_name) = next_sonus_track(&list, &cur, delta, true) {
                    ui.invoke_play_sonus(next_name.into());
                }
            }
        });
    }

    {
        let uw = ui.as_weak();
        ui.global::<MediaBridge>().on_toggle_sonus_auto(move || {
            if let Some(ui) = uw.upgrade() {
                let mb = ui.global::<MediaBridge>();
                mb.set_sonus_auto_advance(!mb.get_sonus_auto_advance());
            }
        });
    }
}
