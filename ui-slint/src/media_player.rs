//! Shared client-side media transport (`UB-04`, `U3`).
//!
//! Runs `ffmpeg`, `ffprobe`, and `aplay -q` inside `ui-slint`'s own desktop/kiosk
//! user session (reaching Desktop PipeWire-ALSA, PulseAudio, or kiosk ALSA directly
//! without the `User=agentd` systemd audio silence bug).
//!
//! Hard invariants:
//! - Every child subprocess scrubs `AGENTD_TOKEN`, `IMAGINARIUM_TOKEN`, and
//!   `CEREBRO_API_TOKEN` from its environment and sets `kill_on_drop(true)`.
//! - `media_player_kill_all()` terminates all active decoders/players on window
//!   close, surface switch, `RenderingTeardown`, and `main()` exit (`UB-04`).
//! - The 40 ms Slint frame/clock timer runs **strictly while playing** (stopped
//!   at idle/paused/ended so Raspberry Pi KMS kiosks pay zero idle CPU).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use serde_json::Value;

use crate::*;

const MEDIA_VIDEO_FPS: f32 = 20.0;
const MEDIA_STAGE_MAX_W: u32 = 640;
const MEDIA_STAGE_MAX_H: u32 = 360;
const MEDIA_CACHE_CAP_FILES: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaSurface {
    Sonus,
    AudioEditor,
    Explorer,
    Imaginarium,
}

impl MediaSurface {
    pub(crate) fn slug(self) -> &'static str {
        match self {
            Self::Sonus => "sonus",
            Self::AudioEditor => "audio-editor",
            Self::Explorer => "explorer",
            Self::Imaginarium => "imaginarium",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct MediaProbe {
    pub(crate) duration_s: f32,
    pub(crate) video_dims: Option<(u32, u32)>,
    pub(crate) has_audio: bool,
}

pub(crate) enum MediaFrameMsg {
    Video(u32, u32, Vec<u8>),
    AudioEnded,
    VideoEnded,
}

struct ActiveSession {
    surface: MediaSurface,
    path: PathBuf,
    probe: MediaProbe,
    stage_dims: Option<(u32, u32)>,
    offset_s: f32,
    started_at: Option<Instant>,
    shown_frames: u64,
    audio_done: bool,
    video_done: bool,
    rx: Option<tokio::sync::mpsc::Receiver<MediaFrameMsg>>,
}

static MEDIA_GEN: AtomicU64 = AtomicU64::new(1);
static MEDIA_PROCS: OnceLock<Mutex<Vec<tokio::process::Child>>> = OnceLock::new();

fn media_procs() -> &'static Mutex<Vec<tokio::process::Child>> {
    MEDIA_PROCS.get_or_init(|| Mutex::new(Vec::new()))
}

type MediaEofHook = Box<dyn Fn(&AppWindow, MediaSurface)>;

thread_local! {
    static ACTIVE_MEDIA: UiCell<Option<ActiveSession>> = const { UiCell::new(None) };
    static MEDIA_TIMER: UiCell<Option<slint::Timer>> = const { UiCell::new(None) };
    static EOF_HOOK: UiCell<Option<MediaEofHook>> = const { UiCell::new(None) };
}

/// Register a UI-thread EOF listener (e.g. `Sonus` auto-advance / clear `now-playing`).
pub(crate) fn set_media_eof_hook(f: impl Fn(&AppWindow, MediaSurface) + 'static) {
    EOF_HOOK.with(|h| {
        *h.borrow_mut(UiThread::current()) = Some(Box::new(f));
    });
}

/// Scrub secret tokens before spawning any local `ffmpeg` / `ffprobe` / `aplay` child (`D3`/`D6`).
pub(crate) fn scrub_media_cmd(cmd: &mut tokio::process::Command) -> &mut tokio::process::Command {
    cmd.env_remove("AGENTD_TOKEN")
        .env_remove("IMAGINARIUM_TOKEN")
        .env_remove("CEREBRO_API_TOKEN")
        .kill_on_drop(true)
}

/// Check once whether both `ffmpeg` and `aplay` exist on `PATH` in the UI user's session.
pub(crate) fn has_local_audio_pipeline() -> bool {
    static CACHED: OnceLock<bool> = OnceLock::new();
    *CACHED.get_or_init(|| command_on_path("ffmpeg") && command_on_path("aplay"))
}

fn command_on_path(bin: &str) -> bool {
    std::env::var_os("PATH")
        .map(|paths| {
            std::env::split_paths(&paths).any(|dir| {
                let p = dir.join(bin);
                p.is_file()
            })
        })
        .unwrap_or(false)
}

/// Format seconds as `m:ss` (`0:00` floor). Pure & unit-tested.
pub(crate) fn format_media_clock(secs: f32) -> String {
    let s = if secs.is_finite() {
        secs.max(0.0).floor() as u64
    } else {
        0
    };
    format!("{}:{:02}", s / 60, s % 60)
}

/// Clamp a `0.0..=1.0` seek fraction against `duration_s`. Pure & unit-tested.
pub(crate) fn clamp_seek_offset(frac: f32, duration_s: f32) -> f32 {
    if !frac.is_finite() || !duration_s.is_finite() || duration_s <= 0.0 {
        return 0.0;
    }
    (frac.clamp(0.0, 1.0) * duration_s).clamp(0.0, (duration_s - 0.05).max(0.0))
}

/// Parse `ffprobe -print_format json -show_format -show_streams` output (`UB-04`).
/// Handles audio-only, video-only, and muxed audio+video containers cleanly. Pure & unit-tested.
pub(crate) fn parse_ffprobe_media(v: &Value) -> MediaProbe {
    let mut duration_s = v["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse::<f32>().ok())
        .filter(|d| d.is_finite() && *d > 0.0)
        .unwrap_or(0.0);
    let mut video_dims = None;
    let mut has_audio = false;

    if let Some(streams) = v["streams"].as_array() {
        for st in streams {
            match st["codec_type"].as_str().unwrap_or("") {
                "video" => {
                    // Ignore attached cover-art MJPEG/PNG stills (`disposition.attached_pic == 1`)
                    // so MP3/FLAC album art doesn't masquerade as a video stream.
                    let attached = st["disposition"]["attached_pic"].as_i64() == Some(1);
                    if !attached && video_dims.is_none() {
                        let w = st["width"].as_u64().unwrap_or(0) as u32;
                        let h = st["height"].as_u64().unwrap_or(0) as u32;
                        if w > 0 && h > 0 {
                            video_dims = Some((w, h));
                        }
                    }
                }
                "audio" => {
                    has_audio = true;
                }
                _ => {}
            }
            if duration_s <= 0.0 {
                if let Some(sd) = st["duration"]
                    .as_str()
                    .and_then(|s| s.parse::<f32>().ok())
                    .filter(|d| d.is_finite() && *d > 0.0)
                {
                    duration_s = sd;
                }
            }
        }
    }

    MediaProbe {
        duration_s,
        video_dims,
        has_audio,
    }
}

pub(crate) async fn probe_media_file(path: &Path) -> MediaProbe {
    let mut cmd = tokio::process::Command::new("ffprobe");
    scrub_media_cmd(&mut cmd);
    let out = cmd
        .args([
            "-v",
            "quiet",
            "-protocol_whitelist",
            "file,pipe",
            "-print_format",
            "json",
            "-show_format",
            "-show_streams",
        ])
        .arg(path)
        .output()
        .await;
    match out {
        Ok(o) if o.status.success() => {
            let v: Value = serde_json::from_slice(&o.stdout).unwrap_or(Value::Null);
            parse_ffprobe_media(&v)
        }
        _ => MediaProbe::default(),
    }
}

pub(crate) fn media_cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty())
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_else(std::env::temp_dir)
        .join("apexos-rs")
        .join("media-cache")
}

/// Download an authenticated HTTP media stream to the bounded local media cache.
pub(crate) async fn download_media_to_cache(
    client: &reqwest::Client,
    url: &str,
    workspace_agent: Option<&str>,
    cache_stem: &str,
    ext_hint: &str,
) -> Result<PathBuf, String> {
    let dir = media_cache_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| format!("media cache dir: {e}"))?;

    let safe_key: String = cache_stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .take(72)
        .collect();
    let safe_ext: String = ext_hint
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(8)
        .collect();
    let fname = if safe_ext.is_empty() {
        format!("{safe_key}.bin")
    } else {
        format!("{safe_key}.{safe_ext}")
    };
    let dest = dir.join(&fname);

    let mut req = client.get(url).timeout(std::time::Duration::from_secs(90));
    if let Some(ag) = workspace_agent.filter(|s| !s.is_empty()) {
        req = req.header("x-apex-agent", ag);
    }
    let resp = req
        .send()
        .await
        .map_err(|e| format!("download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status().as_u16()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read stream: {e}"))?;
    if bytes.is_empty() {
        return Err("empty media file".into());
    }
    let tmp = dir.join(format!(".{fname}.tmp"));
    tokio::fs::write(&tmp, &bytes)
        .await
        .map_err(|e| format!("cache write: {e}"))?;
    tokio::fs::rename(&tmp, &dest)
        .await
        .map_err(|e| format!("cache commit: {e}"))?;

    // Best-effort FIFO prune so the cache never grows unbounded.
    prune_media_cache(&dir, MEDIA_CACHE_CAP_FILES).await;
    Ok(dest)
}

async fn prune_media_cache(dir: &Path, cap: usize) {
    let Ok(mut rd) = tokio::fs::read_dir(dir).await else {
        return;
    };
    let mut entries: Vec<(u64, PathBuf)> = Vec::new();
    while let Ok(Some(e)) = rd.next_entry().await {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let mtime = e
            .metadata()
            .await
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        entries.push((mtime, e.path()));
    }
    if entries.len() <= cap {
        return;
    }
    entries.sort_by_key(|(t, _)| *t);
    let remove_n = entries.len().saturating_sub(cap);
    for (_, p) in entries.into_iter().take(remove_n) {
        let _ = tokio::fs::remove_file(p).await;
    }
}

pub(crate) async fn decode_video_poster(
    path: &Path,
    offset_s: f32,
    w: u32,
    h: u32,
) -> Option<(u32, u32, Vec<u8>)> {
    let mut cmd = tokio::process::Command::new("ffmpeg");
    scrub_media_cmd(&mut cmd);
    if offset_s > 0.01 {
        cmd.args(["-ss", &format!("{offset_s:.3}")]);
    }
    let out = cmd
        .args([
            "-nostdin",
            "-v",
            "error",
            "-protocol_whitelist",
            "file,pipe",
            "-i",
        ])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-vf",
            &format!("scale={w}:{h}"),
            "-",
        ])
        .output()
        .await
        .ok()?;
    let need = (w as usize).checked_mul(h as usize)?.checked_mul(4)?;
    if out.stdout.len() < need {
        return None;
    }
    Some((w, h, out.stdout[..need].to_vec()))
}

/// Immediately kill all active `ffmpeg` / `aplay` child processes and advance generation (`UB-04`).
pub(crate) fn media_player_kill_all() {
    MEDIA_GEN.fetch_add(1, Ordering::SeqCst);
    if let Ok(mut procs) = media_procs().lock() {
        for child in procs.iter_mut() {
            let _ = child.start_kill();
        }
        procs.clear();
    }
}

fn stop_ui_timer() {
    MEDIA_TIMER.with(|t| {
        if let Some(timer) = t.borrow_mut(UiThread::current()).take() {
            timer.stop();
        }
    });
}

/// Stop playback only if `surface` currently owns the shared transport (used on window close).
pub(crate) fn media_player_stop_surface(ui: &AppWindow, surface: MediaSurface) {
    let matches_surface = ACTIVE_MEDIA.with(|m| {
        m.borrow(UiThread::current())
            .as_ref()
            .is_some_and(|s| s.surface == surface)
    });
    if matches_surface {
        media_player_stop(ui);
    }
}

/// Stop whatever is currently playing and reset `MediaBridge` to `"idle"`.
pub(crate) fn media_player_stop(ui: &AppWindow) {
    media_player_kill_all();
    stop_ui_timer();
    ACTIVE_MEDIA.with(|m| {
        *m.borrow_mut(UiThread::current()) = None;
    });
    let mb = ui.global::<MediaBridge>();
    mb.set_state("idle".into());
    mb.set_progress(0.0);
    mb.set_time_label("0:00 / 0:00".into());
    mb.set_active_surface("".into());
}

fn spawn_media_pipelines(
    rt: &tokio::runtime::Handle,
    path: PathBuf,
    offset_s: f32,
    probe: MediaProbe,
    stage_dims: Option<(u32, u32)>,
    gen_id: u64,
) -> tokio::sync::mpsc::Receiver<MediaFrameMsg> {
    let (tx, rx) = tokio::sync::mpsc::channel::<MediaFrameMsg>(6);

    if probe.has_audio || stage_dims.is_none() {
        let tx_a = tx.clone();
        let path_a = path.clone();
        rt.spawn(async move {
            let mut ff = tokio::process::Command::new("ffmpeg");
            scrub_media_cmd(&mut ff);
            ff.args([
                "-nostdin",
                "-v",
                "quiet",
                "-protocol_whitelist",
                "file,pipe",
            ]);
            if offset_s > 0.01 {
                ff.args(["-ss", &format!("{offset_s:.3}")]);
            }
            let spawned_ff = ff
                .arg("-i")
                .arg(&path_a)
                .args(["-vn", "-f", "wav", "-"])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn();

            let Ok(mut ff_child) = spawned_ff else {
                let _ = tx_a.send(MediaFrameMsg::AudioEnded).await;
                return;
            };
            let Some(a_stdin) = ff_child
                .stdout
                .take()
                .and_then(|out| out.into_owned_fd().ok())
                .map(std::process::Stdio::from)
            else {
                let _ = ff_child.start_kill();
                let _ = tx_a.send(MediaFrameMsg::AudioEnded).await;
                return;
            };

            let mut ap = tokio::process::Command::new("aplay");
            scrub_media_cmd(&mut ap);
            let spawned_ap = ap
                .arg("-q")
                .stdin(a_stdin)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();

            let Ok(mut ap_child) = spawned_ap else {
                let _ = ff_child.start_kill();
                let _ = tx_a.send(MediaFrameMsg::AudioEnded).await;
                return;
            };

            if let Ok(mut procs) = media_procs().lock() {
                procs.push(ff_child);
            }
            let _ = ap_child.wait().await;
            if MEDIA_GEN.load(Ordering::SeqCst) == gen_id {
                let _ = tx_a.send(MediaFrameMsg::AudioEnded).await;
            }
        });
    }

    if let Some((w, h)) = stage_dims {
        rt.spawn(async move {
            use tokio::io::AsyncReadExt;
            let mut vf = tokio::process::Command::new("ffmpeg");
            scrub_media_cmd(&mut vf);
            vf.args([
                "-nostdin",
                "-v",
                "quiet",
                "-protocol_whitelist",
                "file,pipe",
            ]);
            if offset_s > 0.01 {
                vf.args(["-ss", &format!("{offset_s:.3}")]);
            }
            let spawned_v = vf
                .arg("-i")
                .arg(&path)
                .args([
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgba",
                    "-vf",
                    &format!("scale={w}:{h},fps={MEDIA_VIDEO_FPS}"),
                    "-an",
                    "-",
                ])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn();

            let Ok(mut v_child) = spawned_v else {
                let _ = tx.send(MediaFrameMsg::VideoEnded).await;
                return;
            };
            let Some(mut stdout) = v_child.stdout.take() else {
                let _ = v_child.start_kill();
                let _ = tx.send(MediaFrameMsg::VideoEnded).await;
                return;
            };
            if let Ok(mut procs) = media_procs().lock() {
                procs.push(v_child);
            }
            let frame_bytes = (w as usize) * (h as usize) * 4;
            let mut buf = vec![0u8; frame_bytes];
            loop {
                if MEDIA_GEN.load(Ordering::SeqCst) != gen_id {
                    return;
                }
                match stdout.read_exact(&mut buf).await {
                    Ok(_) => {
                        if tx
                            .send(MediaFrameMsg::Video(w, h, buf.clone()))
                            .await
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(_) => {
                        if MEDIA_GEN.load(Ordering::SeqCst) == gen_id {
                            let _ = tx.send(MediaFrameMsg::VideoEnded).await;
                        }
                        return;
                    }
                }
            }
        });
    }

    rx
}

fn arm_ui_timer(ui: &AppWindow, rt: tokio::runtime::Handle) {
    stop_ui_timer();
    let uw = ui.as_weak();
    let timer = slint::Timer::default();
    timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(40),
        move || {
            if let Some(ui) = uw.upgrade() {
                tick_active_media(&ui, &rt);
            }
        },
    );
    MEDIA_TIMER.with(|t| {
        *t.borrow_mut(UiThread::current()) = Some(timer);
    });
}

fn tick_active_media(ui: &AppWindow, _rt: &tokio::runtime::Handle) {
    let ut = UiThread::current();
    let mut latest_frame: Option<(u32, u32, Vec<u8>)> = None;
    let mut finished_surface: Option<(MediaSurface, f32)> = None;
    let mut progress_update: Option<(f32, String)> = None;

    ACTIVE_MEDIA.with(|cell| {
        let mut borrow = cell.borrow_mut(ut);
        let Some(sess) = borrow.as_mut() else {
            return;
        };
        let Some(started) = sess.started_at else {
            return;
        };
        let elapsed_seg = started.elapsed().as_secs_f32();
        let cur_s = sess.offset_s + elapsed_seg;
        let dur_s = sess.probe.duration_s;

        if let Some(rx) = sess.rx.as_mut() {
            let due_frames = if sess.stage_dims.is_some() {
                (elapsed_seg * MEDIA_VIDEO_FPS) as u64 + 1
            } else {
                u64::MAX
            };
            while sess.shown_frames <= due_frames {
                match rx.try_recv() {
                    Ok(MediaFrameMsg::Video(w, h, px)) => {
                        latest_frame = Some((w, h, px));
                        sess.shown_frames += 1;
                    }
                    Ok(MediaFrameMsg::AudioEnded) => {
                        sess.audio_done = true;
                    }
                    Ok(MediaFrameMsg::VideoEnded) => {
                        sess.video_done = true;
                        break;
                    }
                    Err(_) => break,
                }
            }
        }

        let frac = if dur_s > 0.0 {
            (cur_s / dur_s).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let label = if dur_s > 0.0 {
            format!(
                "{} / {}",
                format_media_clock(cur_s.min(dur_s)),
                format_media_clock(dur_s)
            )
        } else {
            format_media_clock(cur_s)
        };
        progress_update = Some((frac, label));

        let streams_done = sess.audio_done && sess.video_done;
        let time_exceeded =
            dur_s > 0.0 && cur_s >= dur_s + 0.35 && (sess.audio_done || sess.video_done);
        if streams_done || time_exceeded {
            sess.started_at = None;
            sess.offset_s = 0.0;
            finished_surface = Some((sess.surface, dur_s));
        }
    });

    let mb = ui.global::<MediaBridge>();
    if let Some((w, h, px)) = latest_frame {
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&px, w, h);
        mb.set_video_frame(slint::Image::from_rgba8(buf));
    }
    if let Some((frac, label)) = progress_update {
        mb.set_progress(frac);
        mb.set_time_label(label.into());
    }
    if let Some((surface, dur_s)) = finished_surface {
        media_player_kill_all();
        stop_ui_timer();
        mb.set_state("ended".into());
        mb.set_progress(1.0);
        if dur_s > 0.0 {
            let d = format_media_clock(dur_s);
            mb.set_time_label(format!("{d} / {d}").into());
        }
        EOF_HOOK.with(|h| {
            if let Some(cb) = h.borrow(ut).as_ref() {
                cb(ui, surface);
            }
        });
    }
}

/// Start playback of a local cached `path` on `surface` from `offset_s`. UI thread only.
pub(crate) fn media_player_start_file(
    ui: &AppWindow,
    rt: &tokio::runtime::Handle,
    surface: MediaSurface,
    path: PathBuf,
    probe: MediaProbe,
    offset_s: f32,
) {
    media_player_kill_all();
    stop_ui_timer();

    let stage_dims = probe
        .video_dims
        .map(|(sw, sh)| fit_dims(sw, sh, MEDIA_STAGE_MAX_W, MEDIA_STAGE_MAX_H));
    let has_audio = probe.has_audio || stage_dims.is_none();
    let gen_id = MEDIA_GEN.fetch_add(1, Ordering::SeqCst) + 1;
    // Keep MEDIA_GEN equal to gen_id for the newly spawned pipelines.
    MEDIA_GEN.store(gen_id, Ordering::SeqCst);

    let rx = spawn_media_pipelines(rt, path.clone(), offset_s, probe, stage_dims, gen_id);
    let sess = ActiveSession {
        surface,
        path,
        probe,
        stage_dims,
        offset_s,
        started_at: Some(Instant::now()),
        shown_frames: 0,
        audio_done: !has_audio,
        video_done: stage_dims.is_none(),
        rx: Some(rx),
    };

    ACTIVE_MEDIA.with(|m| {
        *m.borrow_mut(UiThread::current()) = Some(sess);
    });

    let mb = ui.global::<MediaBridge>();
    mb.set_active_surface(surface.slug().into());
    mb.set_has_video(stage_dims.is_some());
    mb.set_state("playing".into());
    let dur = probe.duration_s;
    mb.set_progress(if dur > 0.0 {
        (offset_s / dur).clamp(0.0, 1.0)
    } else {
        0.0
    });
    mb.set_time_label(
        if dur > 0.0 {
            format!(
                "{} / {}",
                format_media_clock(offset_s),
                format_media_clock(dur)
            )
        } else {
            format_media_clock(offset_s)
        }
        .into(),
    );
    arm_ui_timer(ui, rt.clone());
}

/// Stage a probed local file into `ACTIVE_MEDIA` without auto-playing (used when Explorer
/// selects a video/audio file so its poster + duration show immediately and `▶` plays instant).
pub(crate) fn media_player_stage_paused(
    ui: &AppWindow,
    surface: MediaSurface,
    path: PathBuf,
    probe: MediaProbe,
    poster: Option<(u32, u32, Vec<u8>)>,
) {
    media_player_kill_all();
    stop_ui_timer();
    let stage_dims = probe
        .video_dims
        .map(|(sw, sh)| fit_dims(sw, sh, MEDIA_STAGE_MAX_W, MEDIA_STAGE_MAX_H));
    let sess = ActiveSession {
        surface,
        path,
        probe,
        stage_dims,
        offset_s: 0.0,
        started_at: None,
        shown_frames: 0,
        audio_done: false,
        video_done: stage_dims.is_none(),
        rx: None,
    };
    ACTIVE_MEDIA.with(|m| {
        *m.borrow_mut(UiThread::current()) = Some(sess);
    });
    let mb = ui.global::<MediaBridge>();
    mb.set_active_surface(surface.slug().into());
    mb.set_has_video(stage_dims.is_some());
    mb.set_state("paused".into());
    mb.set_progress(0.0);
    let dur = probe.duration_s;
    mb.set_time_label(
        if dur > 0.0 {
            format!("0:00 / {}", format_media_clock(dur))
        } else {
            "0:00 / 0:00".to_string()
        }
        .into(),
    );
    if let Some((w, h, px)) = poster {
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&px, w, h);
        mb.set_video_frame(slint::Image::from_rgba8(buf));
    }
}

/// Toggle pause/resume on the active `surface`. Returns `true` if `surface` had a staged session.
pub(crate) fn media_player_toggle_pause(
    ui: &AppWindow,
    rt: &tokio::runtime::Handle,
    surface: MediaSurface,
) -> bool {
    let ut = UiThread::current();
    let action = ACTIVE_MEDIA.with(|cell| {
        let mut borrow = cell.borrow_mut(ut);
        let sess = borrow.as_mut()?;
        if sess.surface != surface {
            return None;
        }
        if let Some(started) = sess.started_at.take() {
            let cur = sess.offset_s + started.elapsed().as_secs_f32();
            sess.offset_s = if sess.probe.duration_s > 0.0 {
                cur.min(sess.probe.duration_s)
            } else {
                cur
            };
            sess.rx = None;
            Some(Err(sess.offset_s))
        } else {
            let resume_from = if sess.probe.duration_s > 0.0
                && sess.offset_s >= (sess.probe.duration_s - 0.1).max(0.0)
            {
                0.0
            } else {
                sess.offset_s
            };
            Some(Ok((sess.path.clone(), sess.probe, resume_from)))
        }
    });

    match action {
        Some(Err(_paused_at)) => {
            media_player_kill_all();
            stop_ui_timer();
            ui.global::<MediaBridge>().set_state("paused".into());
            true
        }
        Some(Ok((path, probe, resume_from))) => {
            media_player_start_file(ui, rt, surface, path, probe, resume_from);
            true
        }
        None => false,
    }
}

/// Seek to `frac` (`0.0..=1.0`) on `surface`. Restarts pipelines if playing, or updates
/// offset + poster frame if paused/ended.
pub(crate) fn media_player_seek(
    ui: &AppWindow,
    rt: &tokio::runtime::Handle,
    surface: MediaSurface,
    frac: f32,
) {
    let ut = UiThread::current();
    let target = ACTIVE_MEDIA.with(|cell| {
        let mut borrow = cell.borrow_mut(ut);
        let sess = borrow.as_mut()?;
        if sess.surface != surface {
            return None;
        }
        let new_off = clamp_seek_offset(frac, sess.probe.duration_s);
        let was_playing = sess.started_at.is_some();
        sess.offset_s = new_off;
        Some((
            sess.path.clone(),
            sess.probe,
            sess.stage_dims,
            new_off,
            was_playing,
        ))
    });

    let Some((path, probe, stage_dims, new_off, was_playing)) = target else {
        return;
    };
    if was_playing {
        media_player_start_file(ui, rt, surface, path, probe, new_off);
    } else {
        let mb = ui.global::<MediaBridge>();
        let dur = probe.duration_s;
        mb.set_progress(if dur > 0.0 {
            (new_off / dur).clamp(0.0, 1.0)
        } else {
            0.0
        });
        mb.set_time_label(
            if dur > 0.0 {
                format!(
                    "{} / {}",
                    format_media_clock(new_off),
                    format_media_clock(dur)
                )
            } else {
                format_media_clock(new_off)
            }
            .into(),
        );
        if let Some((w, h)) = stage_dims {
            let uw = ui.as_weak();
            rt.spawn(async move {
                if let Some((pw, ph, px)) = decode_video_poster(&path, new_off, w, h).await {
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw.upgrade() {
                            let buf =
                                slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                    &px, pw, ph,
                                );
                            ui.global::<MediaBridge>()
                                .set_video_frame(slint::Image::from_rgba8(buf));
                        }
                    })
                    .ok();
                }
            });
        }
    }
}
