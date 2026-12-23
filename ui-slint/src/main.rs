// ApexOS-RS: Slint native UI (`U0` modular layout)
//
// Thread model (`CHARTER.md` `D9`):
//   main thread — Slint event loop (never use `#[tokio::main]`, enforced by `!Send` `UiThread`)
//   tokio pool  — WebSocket I/O + HTTP polling (`SharedCtx`)

slint::include_modules!();

mod apps;
mod auth;
mod chat;
mod ctx;
mod face_gl;
mod feedback;
mod limits;
mod media_player;
mod sessions;
mod settings;
mod shell;
#[cfg(test)]
mod tests;
mod ui_thread;
mod voice;
mod vt_grid;
mod ws;

pub(crate) use crate::apps::*;
pub(crate) use crate::auth::*;
pub(crate) use crate::chat::*;
pub(crate) use crate::ctx::*;
pub(crate) use crate::feedback::*;
pub(crate) use crate::limits::*;
pub(crate) use crate::media_player::*;
pub(crate) use crate::sessions::*;
pub(crate) use crate::settings::*;
pub(crate) use crate::shell::*;
pub(crate) use crate::ui_thread::*;
pub(crate) use crate::voice::*;
pub(crate) use crate::vt_grid::*;
pub(crate) use crate::ws::*;

use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use tokio::sync::mpsc;

/// Point THIS process's fontconfig at a config that loads the system one and
/// then rejects the color-bitmap emoji font, so font fallback lands on the
/// monochrome `Noto Emoji` instead.
///
/// Why: femtovg is the only renderer we compile (Nano-first — Skia is too heavy
/// for the tier ladder), and femtovg can't rasterize colour-bitmap/COLR glyphs.
/// A char from "Noto Color Emoji" therefore renders as tofu. The bundled mono
/// `Noto Emoji` (installed by install.sh / shipped in `deploy/fonts/`) is plain
/// outlines femtovg *can* draw — but fontconfig prefers the colour font by
/// default, so we drop it for our process only. Scoped via `FONTCONFIG_FILE`:
/// the rest of the machine keeps colour emoji. Must run before the first font
/// query (i.e. before `AppWindow::new()`). Best-effort — any failure leaves the
/// default config in place (emoji stay tofu, nothing breaks). Respects an
/// existing `FONTCONFIG_FILE` so a user override always wins.
fn ensure_mono_emoji_fontconfig() {
    if std::env::var_os("FONTCONFIG_FILE").is_some() {
        return; // user/operator override — leave it alone
    }
    const CONF: &str = r#"<?xml version="1.0"?>
<!DOCTYPE fontconfig SYSTEM "fonts.dtd">
<fontconfig>
  <!-- Load the system config (all font dirs + rules)… -->
  <include ignore_missing="yes">/etc/fonts/fonts.conf</include>
  <!-- …then drop the colour-bitmap emoji font: femtovg can't rasterize it, so
       fallback lands on the monochrome Noto Emoji (outline) instead of tofu. -->
  <selectfont>
    <rejectfont>
      <pattern>
        <patelt name="family"><string>Noto Color Emoji</string></patelt>
      </pattern>
    </rejectfont>
  </selectfont>
</fontconfig>
"#;
    let dir = std::env::var_os("XDG_CACHE_HOME")
        .map(std::path::PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".cache")))
        .map(|p| p.join("apexos-rs"));
    let Some(dir) = dir else { return };
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join("fonts.conf");
    if std::fs::write(&path, CONF).is_ok() {
        std::env::set_var("FONTCONFIG_FILE", &path);
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn")).init();
    ensure_mono_emoji_fontconfig();

    let ut = UiThread::init_main_thread();

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;

    let ui = AppWindow::new()?;
    wire_personas(&ui);

    // ── Bind Slint VecModels into UI-thread UiCells (`D9`) ───────────────────
    let messages: Rc<slint::VecModel<MessageItem>> = Rc::new(slint::VecModel::default());
    ui.set_messages(slint::ModelRc::from(messages.clone()));
    MESSAGES.with(|m| *m.borrow_mut(ut) = Some(messages.clone()));

    let sessions: Rc<slint::VecModel<SessionItem>> = Rc::new(slint::VecModel::default());
    ui.set_sessions(slint::ModelRc::from(sessions.clone()));
    SESSIONS.with(|s| *s.borrow_mut(ut) = Some(sessions));

    let council: Rc<slint::VecModel<CouncilAgent>> = Rc::new(slint::VecModel::default());
    ui.set_council_agents(slint::ModelRc::from(council.clone()));
    COUNCIL.with(|c| *c.borrow_mut(ut) = Some(council));

    let models_vec: Rc<slint::VecModel<ModelItem>> = Rc::new(slint::VecModel::default());
    ui.set_available_models(slint::ModelRc::from(models_vec.clone()));
    MODELS.with(|m| *m.borrow_mut(ut) = Some(models_vec));

    let board = BoardModels {
        goals: Rc::new(slint::VecModel::default()),
        workers: Rc::new(slint::VecModel::default()),
        active: Rc::new(slint::VecModel::default()),
        blocked: Rc::new(slint::VecModel::default()),
        subagents: Rc::new(slint::VecModel::default()),
        recent: Rc::new(slint::VecModel::default()),
    };
    ui.set_board_goals(slint::ModelRc::from(board.goals.clone()));
    ui.set_board_workers(slint::ModelRc::from(board.workers.clone()));
    ui.set_board_active(slint::ModelRc::from(board.active.clone()));
    ui.set_board_blocked(slint::ModelRc::from(board.blocked.clone()));
    ui.set_board_subagents(slint::ModelRc::from(board.subagents.clone()));
    ui.set_board_recent(slint::ModelRc::from(board.recent.clone()));
    BOARD.with(|b| *b.borrow_mut(ut) = Some(board));

    let events_vec: Rc<slint::VecModel<EventLogItem>> = Rc::new(slint::VecModel::default());
    ui.set_event_log(slint::ModelRc::from(events_vec.clone()));
    EVENTS.with(|e| *e.borrow_mut(ut) = Some(events_vec));

    let mesh_vec: Rc<slint::VecModel<MeshNode>> = Rc::new(slint::VecModel::default());
    ui.set_mesh_nodes(slint::ModelRc::from(mesh_vec.clone()));
    MESH.with(|m| *m.borrow_mut(ut) = Some(mesh_vec));

    let inbox_vec: Rc<slint::VecModel<InboxThread>> = Rc::new(slint::VecModel::default());
    ui.set_mesh_threads(slint::ModelRc::from(inbox_vec.clone()));
    INBOX.with(|m| *m.borrow_mut(ut) = Some(inbox_vec));

    let infer_models_vec: Rc<slint::VecModel<ModelItem>> = Rc::new(slint::VecModel::default());
    ui.set_inference_models(slint::ModelRc::from(infer_models_vec.clone()));
    INFER_MODELS.with(|m| *m.borrow_mut(ut) = Some(infer_models_vec));

    let audio_files_vec: Rc<slint::VecModel<AudioFileItem>> = Rc::new(slint::VecModel::default());
    ui.set_audio_files(slint::ModelRc::from(audio_files_vec.clone()));
    AUDIO_FILES.with(|m| *m.borrow_mut(ut) = Some(audio_files_vec));

    let waveform_vec: Rc<slint::VecModel<f32>> = Rc::new(slint::VecModel::default());
    ui.set_audio_waveform(slint::ModelRc::from(waveform_vec.clone()));
    WAVEFORM.with(|m| *m.borrow_mut(ut) = Some(waveform_vec));

    let sonus_files_vec: Rc<slint::VecModel<SonusFileItem>> = Rc::new(slint::VecModel::default());
    ui.set_sonus_files(slint::ModelRc::from(sonus_files_vec.clone()));
    SONUS_FILES.with(|m| *m.borrow_mut(ut) = Some(sonus_files_vec));

    let notes_files_vec: Rc<slint::VecModel<NoteItem>> = Rc::new(slint::VecModel::default());
    ui.set_notes(slint::ModelRc::from(notes_files_vec.clone()));
    NOTES_FILES.with(|m| *m.borrow_mut(ut) = Some(notes_files_vec));

    let workspace_images_vec: Rc<slint::VecModel<ImageItem>> = Rc::new(slint::VecModel::default());
    ui.set_workspace_images(slint::ModelRc::from(workspace_images_vec.clone()));
    WORKSPACE_IMAGES.with(|m| *m.borrow_mut(ut) = Some(workspace_images_vec));

    let explorer_entries_vec: Rc<slint::VecModel<ExplorerEntry>> =
        Rc::new(slint::VecModel::default());
    ui.set_explorer_entries(slint::ModelRc::from(explorer_entries_vec.clone()));
    EXPLORER_ENTRIES.with(|m| *m.borrow_mut(ut) = Some(explorer_entries_vec));

    let drive_candidates_vec: Rc<slint::VecModel<UsbCandidate>> =
        Rc::new(slint::VecModel::default());
    ui.set_explorer_drive_candidates(slint::ModelRc::from(drive_candidates_vec.clone()));
    DRIVE_CANDIDATES.with(|m| *m.borrow_mut(ut) = Some(drive_candidates_vec));

    let sketch_strokes_vec: Rc<slint::VecModel<SketchStroke>> = Rc::new(slint::VecModel::default());
    ui.set_sketch_strokes(slint::ModelRc::from(sketch_strokes_vec.clone()));
    SKETCH_STROKES.with(|m| *m.borrow_mut(ut) = Some(sketch_strokes_vec));

    let occipital_trail_vec: Rc<slint::VecModel<ReaderLink>> = Rc::new(slint::VecModel::default());
    ui.set_occipital_trail(slint::ModelRc::from(occipital_trail_vec.clone()));
    OCCIPITAL_TRAIL.with(|t| *t.borrow_mut(ut) = Some(occipital_trail_vec));

    let imagine_jobs_vec: Rc<slint::VecModel<ImagineJobItem>> = Rc::new(slint::VecModel::default());
    ui.set_imagine_jobs(slint::ModelRc::from(imagine_jobs_vec.clone()));
    IMAGINE_JOBS.with(|m| *m.borrow_mut(ut) = Some(imagine_jobs_vec));

    let imagine_prompt_files_vec: Rc<slint::VecModel<ImageItem>> =
        Rc::new(slint::VecModel::default());
    ui.set_imagine_prompt_files(slint::ModelRc::from(imagine_prompt_files_vec.clone()));
    IMAGINE_PROMPT_FILES.with(|m| *m.borrow_mut(ut) = Some(imagine_prompt_files_vec));

    let cut_segs_vec: Rc<slint::VecModel<CutSegItem>> = Rc::new(slint::VecModel::default());
    ui.set_imagine_cut_segments(slint::ModelRc::from(cut_segs_vec.clone()));
    CUT_MODEL.with(|m| *m.borrow_mut(ut) = Some(cut_segs_vec));

    let edit_sources_vec: Rc<slint::VecModel<ImageItem>> = Rc::new(slint::VecModel::default());
    ui.set_imagine_edit_sources(slint::ModelRc::from(edit_sources_vec.clone()));
    EDIT_SOURCES_MODEL.with(|m| *m.borrow_mut(ut) = Some(edit_sources_vec));

    wire_notifications(&ui, ut);
    ui.set_sys_stats(empty_sys_stats());

    geom_load();
    reflex_load();
    let windows: Rc<slint::VecModel<WindowDesc>> = Rc::new(slint::VecModel::default());
    ui.set_windows(slint::ModelRc::from(windows.clone()));
    WINDOWS.with(|w| *w.borrow_mut(ut) = Some(windows.clone()));
    seed_windows_when_area_live(ui.as_weak(), windows.clone(), 0);

    let term_url = wire_terminal(&ui, rt.handle());
    wire_window_manager(&ui, &windows, rt.handle(), term_url);

    let state = Arc::new(Mutex::new(AppState::default()));
    let tts_enabled = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::unbounded_channel::<String>();
    let _ = WS_TX.set(tx.clone());

    let ws_url = {
        let base =
            std::env::var("AGENTD_WS").unwrap_or_else(|_| "ws://localhost:8787/ws".to_string());
        match std::env::var("AGENTD_TOKEN") {
            Ok(t) if !t.is_empty() && !base.contains("token=") => {
                let sep = if base.contains('?') { '&' } else { '?' };
                format!("{base}{sep}token={}", percent_encode_component(&t))
            }
            _ => base,
        }
    };
    let http_base = ws_to_http(&ws_url);

    // Web launcher (Tier D): seed default Lucida (:8765) and SensorHead (:8080) URLs.
    // The real `CEREBRO_API_TOKEN` is resolved asynchronously via `GET /api/cerebro`
    // below (`H-23`) so a desktop human session token in `AGENTD_TOKEN` never poisons
    // Lucida's `sessionStorage` with a token `cerebro-api` rejects with `401`.
    {
        let host = web_host(&http_base);
        let mut cerebro = std::env::var("CEREBRO_WEB_URL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("http://{host}:8765"));
        if let Ok(t) = std::env::var("CEREBRO_API_TOKEN") {
            if !t.is_empty() && !cerebro.contains("token=") {
                let enc = percent_encode_component(&t);
                let sep = if cerebro.contains('?') { '&' } else { '?' };
                cerebro = format!("{cerebro}{sep}token={enc}");
            }
        }
        let sensorhead = std::env::var("SENSORHEAD_URL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("http://{host}:8080"));
        ui.set_web_cerebro_url(cerebro.into());
        ui.set_web_sensorhead_url(sensorhead.into());
    }

    // Shared HTTP client — carries the bearer token (if set) on every REST call,
    // mirroring the ?token= already on the WS URL. Without this, every /api/* call
    // 401s whenever AGENTD_TOKEN is set (which install.sh now always does).
    let http_client = Arc::new({
        let mut builder = reqwest::Client::builder();
        if let Ok(t) = std::env::var("AGENTD_TOKEN") {
            if !t.is_empty() {
                let mut headers = reqwest::header::HeaderMap::new();
                if let Ok(val) = reqwest::header::HeaderValue::from_str(&format!("Bearer {t}")) {
                    headers.insert(reqwest::header::AUTHORIZATION, val);
                }
                builder = builder.default_headers(headers);
            }
        }
        builder.build().unwrap_or_default()
    });

    // Resolve Lucida `:8765` token from `GET /api/cerebro` (`H-23`).
    {
        let client_cb = Arc::clone(&http_client);
        let base_cb = http_base.clone();
        let uw_cb = ui.as_weak();
        let host = web_host(&http_base);
        rt.spawn(async move {
            let Ok(resp) = client_cb
                .get(format!("{base_cb}/api/cerebro"))
                .timeout(std::time::Duration::from_secs(5))
                .send()
                .await
            else {
                return;
            };
            if !resp.status().is_success() {
                return;
            }
            let Ok(v) = resp.json::<Value>().await else {
                return;
            };
            let raw_url = v["url"].as_str().unwrap_or("");
            let tok = v["token"].as_str().unwrap_or("");
            let mut url = if std::env::var("CEREBRO_WEB_URL")
                .ok()
                .filter(|s| !s.is_empty())
                .is_some()
            {
                std::env::var("CEREBRO_WEB_URL").unwrap_or_default()
            } else if !raw_url.is_empty() && !raw_url.contains("127.0.0.1") {
                raw_url.to_string()
            } else {
                format!("http://{host}:8765")
            };
            if !tok.is_empty() && !url.contains("token=") {
                let enc = percent_encode_component(tok);
                let sep = if url.contains('?') { '&' } else { '?' };
                url = format!("{url}{sep}token={enc}");
            }
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw_cb.upgrade() {
                    ui.set_web_cerebro_url(url.into());
                    ui.global::<ColonyBridge>().invoke_refresh_surfaces();
                }
            })
            .ok();
        });
    }

    let shared = SharedCtx {
        rt: rt.handle().clone(),
        http: Arc::clone(&http_client),
        http_base: http_base.clone(),
        ws_tx: tx,
        tts_enabled,
        state,
    };

    spawn_ws_loop(&ui, ws_url, rx, &shared);
    spawn_telemetry_pollers(&ui, &shared);

    wire_chat(&ui, &messages, &shared);
    wire_occipital(&ui, &shared);
    wire_fabrica(&ui, &shared);
    wire_council(&ui, &shared);
    wire_imagine(&ui, &shared);
    wire_sessions(&ui, &shared);
    wire_identity(&ui, ut, &shared);
    wire_voice(&ui, &shared);
    wire_settings(&ui, &shared);
    wire_telemetry_and_mesh(&ui, &shared);
    wire_audio_and_sonus(&ui, &shared);
    wire_explorer_and_notes(&ui, &shared);
    wire_calc_and_sketch(&ui, &shared);
    wire_hadron(&ui, &shared);
    wire_astro(&ui, &shared);

    update_clock(&ui);
    let clock_timer = slint::Timer::default();
    {
        let ui_weak = ui.as_weak();
        clock_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_secs(1),
            move || {
                if let Some(ui) = ui_weak.upgrade() {
                    update_clock(&ui);
                    inbox_restamp();
                }
            },
        );
    }

    // UB-06b: only advance `face_tick` when `Face` is actually visible on screen.
    let face_timer = slint::Timer::default();
    {
        let ui_weak = ui.as_weak();
        face_timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(450),
            move || {
                if let Some(ui) = ui_weak.upgrade() {
                    if face_is_visible(&ui) {
                        ui.set_face_tick((ui.get_face_tick() + 1) % 100_000);
                    }
                }
            },
        );
    }

    rt.spawn(run_snapshot_server(snapshot_addr(), ui.as_weak()));

    // ── Phase-2 face — GL render (default on GL tiers) ────────────────────────
    // A custom GLSL face rendered inside our window via the rendering notifier
    // (femtovg NativeOpenGL), sharing femtovg's GL context. Scissored to the
    // FaceView's live on-window rect (published via the FaceGl global) so it
    // renders inside the face window and tracks it. This is now the DEFAULT: it
    // turns on automatically wherever a real GL context is available (desktop
    // winit, Pi 4/5 V3D) and **silently falls back to the 2D FaceView** when one
    // isn't (the notifier errors or never delivers NativeOpenGL → face_gl stays
    // None → nothing is drawn, the 2D face shows). `APEX_FACE_GL=0` forces the
    // 2D face everywhere (escape hatch). A repeated timer drives redraws so the
    // animation runs (Slint renders on-demand), gated on a visible face window
    // so a closed face costs nothing on the kiosk.
    let face_gl_enabled = std::env::var("APEX_FACE_GL").ok().as_deref() != Some("0");
    if face_gl_enabled {
        let start = std::time::Instant::now();
        let geom_weak = ui.as_weak();
        let mut face_gl: Option<face_gl::FaceGl> = None;
        let res = ui
            .window()
            .set_rendering_notifier(move |state, api| match state {
                slint::RenderingState::RenderingSetup => {
                    if let slint::GraphicsAPI::NativeOpenGL { get_proc_address } = api {
                        match face_gl::FaceGl::new(get_proc_address) {
                            Ok(f) => {
                                eprintln!("[face-gl] GL face initialised");
                                face_gl = Some(f);
                            }
                            Err(e) => eprintln!("[face-gl] setup failed: {e}"),
                        }
                    }
                }
                slint::RenderingState::AfterRendering => {
                    if let (Some(f), Some(ui)) = (&face_gl, geom_weak.upgrade()) {
                        if !face_gl_should_draw(&ui) {
                            return;
                        }
                        let sf = ui.window().scale_factor();
                        let win = ui.window().size();
                        let g = ui.global::<FaceGl>();
                        let bg_col = ui.global::<Palette>().get_bg();
                        let bg_rgb = [
                            bg_col.red() as f32 / 255.0,
                            bg_col.green() as f32 / 255.0,
                            bg_col.blue() as f32 / 255.0,
                        ];
                        let a = g.get_accent();
                        let expr = face_gl::FaceExpr {
                            accent: [
                                a.red() as f32 / 255.0,
                                a.green() as f32 / 255.0,
                                a.blue() as f32 / 255.0,
                            ],
                            eye_l: g.get_eye_l(),
                            eye_r: g.get_eye_r(),
                            brow: g.get_brow(),
                            brow_skew: g.get_brow_skew(),
                            brow_angle: g.get_brow_angle(),
                            mouth: g.get_mouth(),
                            open: g.get_mouth_open(),
                            gaze: [g.get_gaze_x(), g.get_gaze_y()],
                            intensity: g.get_intensity(),
                            blush: g.get_blush(),
                            talk: g.get_talk(),
                            head_roll: g.get_head_roll(),
                            head_pitch: g.get_head_pitch(),
                            tear: g.get_tear(),
                            cheek: g.get_cheek(),
                        };
                        f.draw(
                            start.elapsed().as_secs_f32(),
                            win.width as f32,
                            win.height as f32,
                            g.get_x() * sf,
                            g.get_y() * sf,
                            g.get_w() * sf,
                            g.get_h() * sf,
                            bg_rgb,
                            &expr,
                        );
                    }
                }
                slint::RenderingState::RenderingTeardown => {
                    media_player_kill_all();
                    imagine_player_kill();
                    kill_terminal_ws();
                    if let Some(mut f) = face_gl.take() {
                        f.destroy();
                    }
                }
                _ => {}
            });
        match res {
            Ok(()) => {
                ui.global::<FaceGl>().set_active(true);
                let redraw_weak = ui.as_weak();
                let timer = slint::Timer::default();
                timer.start(
                    slint::TimerMode::Repeated,
                    std::time::Duration::from_millis(33),
                    move || {
                        if let Some(ui) = redraw_weak.upgrade() {
                            if face_gl_should_draw(&ui) {
                                ui.window().request_redraw();
                            }
                        }
                    },
                );
                std::mem::forget(timer); // keep the redraw loop alive for the process
                eprintln!("[face-gl] GL face active (auto; APEX_FACE_GL=0 to disable)");
            }
            Err(e) => eprintln!(
                "[face-gl] rendering notifier unavailable → 2D face (software renderer / Nano?): {e:?}"
            ),
        }
    }

    // Dev: APEX_FACE_STATE=<emote> previews a specific expression without agentd
    // (deterministic for snapshot verification), on either the GL or 2D face.
    if let Ok(s) = std::env::var("APEX_FACE_STATE") {
        if !s.is_empty() {
            ui.set_face_state(s.into());
            ui.set_face_intensity(1.0);
        }
    }

    // Phase B: debounce the geometry file — move/resize note per pointer-move,
    // this timer turns that into at most one write per 2s. Lives on the stack
    // so it runs for the life of the event loop.
    let geom_flush_timer = slint::Timer::default();
    geom_flush_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_secs(2),
        geom_flush_if_dirty,
    );

    // Don't swallow the event-loop error. On linuxkms a GL/DRM fault can make
    // `run()` return Err — previously `?` propagated it as a bare exit-1 with no
    // message (the "render gremlin"), dropping the kiosk with zero diagnostics.
    // Log the full error so the cause is captured; systemd still restarts us.
    let run_res = ui.run();
    media_player_kill_all();
    imagine_player_kill();
    kill_terminal_ws();
    if let Err(e) = run_res {
        eprintln!("[ui-slint] FATAL: Slint event loop exited with error: {e:?}");
        return Err(e.into());
    }
    // Final flush — a shape changed in the last debounce window still lands.
    geom_flush_if_dirty();
    Ok(())
}
