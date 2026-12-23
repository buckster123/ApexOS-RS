//! Desktop/Kiosk Window Manager (`G2`), geometry persistence, and `Face` visibility checks.

use std::collections::HashMap;
use std::rc::Rc;

use slint::Model;

use crate::*;
pub(crate) fn kind_from_ordinal(o: i32) -> AppKind {
    match o {
        1 => AppKind::System,
        2 => AppKind::Sensor,
        3 => AppKind::Sessions,
        4 => AppKind::Settings,
        5 => AppKind::Terminal,
        6 => AppKind::Council,
        7 => AppKind::EventLog,
        8 => AppKind::Mesh,
        9 => AppKind::Inference,
        10 => AppKind::AudioEditor,
        11 => AppKind::Sonus,
        12 => AppKind::Notes,
        13 => AppKind::Face,
        14 => AppKind::Sketchpad,
        15 => AppKind::Web,
        16 => AppKind::Calculator,
        17 => AppKind::Explorer,
        18 => AppKind::Occipital,
        19 => AppKind::Board,
        20 => AppKind::Imagine,
        21 => AppKind::Mandala,
        _ => AppKind::Chat,
    }
}

// ── Adaptive UI (Loop 6, docs/adaptive-ui.md) ─────────────────────────────────
// AppKind ↔ ordinal ↔ agent-facing slug. Index in this table IS the ordinal —
// it must mirror `kind_from_ordinal` and the AppKind declaration order
// (types.slint); a unit test locks the agreement. The slugs are the `ui_*` tool
// vocabulary and also live in apexos-tools' UI_APPS — a new AppKind needs a slug
// in both places to be agent-reachable.
pub(crate) const APP_TABLE: &[(AppKind, &str)] = &[
    (AppKind::Chat, "chat"),
    (AppKind::System, "system"),
    (AppKind::Sensor, "sensor"),
    (AppKind::Sessions, "sessions"),
    (AppKind::Settings, "settings"),
    (AppKind::Terminal, "terminal"),
    (AppKind::Council, "council"),
    (AppKind::EventLog, "event-log"),
    (AppKind::Mesh, "mesh"),
    (AppKind::Inference, "inference"),
    (AppKind::AudioEditor, "audio-editor"),
    (AppKind::Sonus, "sonus"),
    (AppKind::Notes, "notes"),
    (AppKind::Face, "face"),
    (AppKind::Sketchpad, "sketchpad"),
    (AppKind::Web, "web"),
    (AppKind::Calculator, "calculator"),
    (AppKind::Explorer, "explorer"),
    (AppKind::Occipital, "occipital"),
    (AppKind::Board, "board"),
    (AppKind::Imagine, "imagine"),
    (AppKind::Mandala, "mandala"),
];

pub(crate) fn kind_ordinal(k: AppKind) -> i32 {
    APP_TABLE.iter().position(|(kk, _)| *kk == k).unwrap_or(0) as i32
}

pub(crate) fn kind_slug(k: AppKind) -> &'static str {
    APP_TABLE
        .iter()
        .find(|(kk, _)| *kk == k)
        .map(|(_, s)| *s)
        .unwrap_or("chat")
}

pub(crate) fn kind_from_slug(s: &str) -> Option<AppKind> {
    APP_TABLE
        .iter()
        .find(|(_, sl)| *sl == s.trim())
        .map(|(k, _)| *k)
}

/// Mirrors app_window_frame.slint `min-w`/`min-h` — keep in sync.
pub(crate) const GEOM_MIN_W: f32 = 220.0;
pub(crate) const GEOM_MIN_H: f32 = 140.0;
/// Below this the desktop area is not believable (pre-first-frame or a broken
/// backend) — restore then floors sizes but won't invent an edge to clamp to.
pub(crate) const GEOM_AREA_LIVE_W: f32 = 320.0;
pub(crate) const GEOM_AREA_LIVE_H: f32 = 240.0;

#[derive(Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct GeomRec {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) w: f32,
    pub(crate) h: f32,
    #[serde(default)]
    pub(crate) maximized: bool,
}

thread_local! {
    pub(crate) static WINDOWS: UiCell<Option<Rc<slint::VecModel<WindowDesc>>>> =
        const { UiCell::new(None) };
    pub(crate) static WIN_NEXT_ID: UiScalar<i32> = const { UiScalar::new(1) };
    pub(crate) static GEOM_STORE: UiCell<HashMap<String, GeomRec>> = UiCell::new(HashMap::new());
    pub(crate) static GEOM_DIRTY: UiScalar<bool> = const { UiScalar::new(false) };
}

pub(crate) fn geometry_config_path() -> std::path::PathBuf {
    persona_config_path().with_file_name("geometry.json")
}

/// Seed the store from disk. Missing or corrupt file = empty store (the file
/// is a cache of preference, never load-bearing — losing it costs a cascade).
pub(crate) fn geom_load() {
    let map: std::collections::HashMap<String, GeomRec> =
        std::fs::read_to_string(geometry_config_path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
    GEOM_STORE.with(|s| *s.borrow_mut(UiThread::current()) = map);
}

/// Upsert one app's shape. No-op (no dirty mark) when unchanged, so idle
/// pointer traffic never schedules a write.
pub(crate) fn geom_note(kind: AppKind, x: f32, y: f32, w: f32, h: f32, maximized: bool) {
    let rec = GeomRec {
        x,
        y,
        w,
        h,
        maximized,
    };
    GEOM_STORE.with(|s| {
        let mut map = s.borrow_mut(UiThread::current());
        let slug = kind_slug(kind);
        if map.get(slug) != Some(&rec) {
            map.insert(slug.to_string(), rec);
            GEOM_DIRTY.with(|d| d.set(UiThread::current(), true));
        }
    });
}

/// Note the current shape of window `id` straight off the model row.
pub(crate) fn geom_note_id(model: &Rc<slint::VecModel<WindowDesc>>, id: i32) {
    if let Some(d) = wm_index_by_id(model, id).and_then(|i| model.row_data(i)) {
        geom_note(d.kind, d.x, d.y, d.w, d.h, d.maximized);
    }
}

pub(crate) fn geom_lookup(kind: AppKind) -> Option<GeomRec> {
    GEOM_STORE.with(|s| s.borrow(UiThread::current()).get(kind_slug(kind)).copied())
}

/// Debounced flush — the 2s timer body. Temp+rename so a mid-write crash
/// can't leave a torn file (the loader tolerates one anyway).
pub(crate) fn geom_flush_if_dirty() {
    if !GEOM_DIRTY.with(|d| d.replace(UiThread::current(), false)) {
        return;
    }
    let json = GEOM_STORE
        .with(|s| serde_json::to_string(&*s.borrow(UiThread::current())).unwrap_or_default());
    let path = geometry_config_path();
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &json)?;
        std::fs::rename(&tmp, &path)
    };
    if let Err(e) = write() {
        eprintln!("[ui-slint] geometry persist failed: {e}");
    }
}

// ── Adaptive UI Phase C — reflexes (docs/adaptive-ui.md §6) ──────────────────
// Agent-installed event→action rules the shell executes directly off its own
// event stream — below inference: zero tokens, zero latency, and they fire off
// GLOBAL events, so a root-session 3am event reaches the shell even when the

pub(crate) fn seed_windows_when_area_live(
    uw: slint::Weak<AppWindow>,
    w: Rc<slint::VecModel<WindowDesc>>,
    tries: u32,
) {
    let Some(ui) = uw.upgrade() else { return };
    let live =
        ui.get_desktop_area_w() >= GEOM_AREA_LIVE_W && ui.get_desktop_area_h() >= GEOM_AREA_LIVE_H;
    if !live && tries < 40 {
        slint::Timer::single_shot(std::time::Duration::from_millis(50), move || {
            seed_windows_when_area_live(uw, w, tries + 1);
        });
        return;
    }
    wm_launch(&ui, &w, AppKind::Chat);
    // Dev: APEX_FACE_AUTOOPEN=1 opens the Face window at launch (single-command
    // verification of the face, GL or 2D). Independent of the render path.
    if std::env::var_os("APEX_FACE_AUTOOPEN").is_some() {
        wm_launch(&ui, &w, AppKind::Face);
    }
    if std::env::var_os("APEX_SKETCH_AUTOOPEN").is_some() {
        wm_launch(&ui, &w, AppKind::Sketchpad);
    }
    // Dev: APEX_OCCIPITAL_DEMO=1 opens the Occipital reader at launch with a
    // sample page so the follow-along window can be verified without agentd
    // (snapshot server). =results|recall|dom|click|submit|distill|related
    // previews those modes. (Its auto-reveal places a window too — same wait applies.)
    if let Some(demo) = std::env::var_os("APEX_OCCIPITAL_DEMO") {
        apply_occipital_render(&ui, occipital_demo_render(&demo.to_string_lossy()));
    }
}

/// Clamp a restored shape into the live desktop area — displays change between
/// sessions (kiosk 1080p ⇄ laptop hidpi), and a remembered rect must never
/// strand a window off-stage. Pure; unit-tested.
pub(crate) fn restore_geom(rec: GeomRec, area_w: f32, area_h: f32) -> (f32, f32, f32, f32) {
    let mut w = rec.w.max(GEOM_MIN_W);
    let mut h = rec.h.max(GEOM_MIN_H);
    if area_w < GEOM_AREA_LIVE_W || area_h < GEOM_AREA_LIVE_H {
        // Area not believable yet — floor sizes, keep the window on-canvas
        // top-left-wards, but don't invent a right/bottom edge.
        return (rec.x.max(0.0), rec.y.max(0.0), w, h);
    }
    w = w.min(area_w);
    h = h.min(area_h);
    let x = rec.x.clamp(0.0, area_w - w);
    let y = rec.y.clamp(0.0, area_h - h);
    (x, y, w, h)
}

pub(crate) fn kind_title(k: AppKind) -> &'static str {
    match k {
        AppKind::Chat => "Chat",
        AppKind::System => "System",
        AppKind::Sensor => "Sensors",
        AppKind::Sessions => "Sessions",
        AppKind::Settings => "Settings",
        AppKind::Terminal => "Terminal",
        AppKind::Council => "Council",
        AppKind::EventLog => "Event Log",
        AppKind::Mesh => "Mesh",
        AppKind::Inference => "Inference",
        AppKind::AudioEditor => "Audio Editor",
        AppKind::Sonus => "Sonus",
        AppKind::Notes => "Notes",
        AppKind::Face => "APEX",
        AppKind::Sketchpad => "Sketchpad",
        AppKind::Web => "Web",
        AppKind::Calculator => "Calculator",
        AppKind::Explorer => "Files",
        AppKind::Occipital => "Occipital",
        AppKind::Board => "Work Board",
        AppKind::Imagine => "Imagine",
        AppKind::Mandala => "Mandalas",
    }
}

/// Default size for a freshly-launched window of `kind`; `n` is the current
/// window count, used to cascade so new windows don't perfectly overlap.
pub(crate) fn default_geom(kind: AppKind, n: i32) -> (f32, f32, f32, f32) {
    let (w, h) = match kind {
        AppKind::Chat => (760.0, 540.0),
        AppKind::System => (440.0, 460.0),
        AppKind::Sensor => (560.0, 480.0),
        AppKind::Sessions => (500.0, 520.0),
        AppKind::Settings => (660.0, 560.0),
        AppKind::Terminal => (640.0, 420.0),
        AppKind::Council => (560.0, 560.0),
        AppKind::EventLog => (560.0, 520.0),
        AppKind::Mesh => (520.0, 460.0),
        AppKind::Inference => (520.0, 520.0),
        AppKind::AudioEditor => (660.0, 600.0),
        AppKind::Sonus => (480.0, 540.0),
        AppKind::Notes => (640.0, 540.0),
        AppKind::Face => (380.0, 460.0),
        AppKind::Sketchpad => (600.0, 580.0),
        AppKind::Web => (460.0, 400.0),
        AppKind::Calculator => (300.0, 440.0),
        AppKind::Explorer => (680.0, 520.0),
        AppKind::Occipital => (720.0, 620.0),
        AppKind::Board => (1040.0, 600.0), // 6 columns since the WORKERS lane (W1a)
        AppKind::Imagine => (900.0, 640.0),
        AppKind::Mandala => (640.0, 620.0),
    };
    let step = (n % 6) as f32 * 30.0;
    (72.0 + step, 32.0 + step, w, h)
}

pub(crate) fn wm_index_by_id(model: &Rc<slint::VecModel<WindowDesc>>, id: i32) -> Option<usize> {
    (0..model.row_count()).find(|&i| model.row_data(i).map(|d| d.id) == Some(id))
}

pub(crate) fn wm_index_by_kind(
    model: &Rc<slint::VecModel<WindowDesc>>,
    kind: AppKind,
) -> Option<usize> {
    (0..model.row_count()).find(|&i| model.row_data(i).map(|d| d.kind) == Some(kind))
}

/// True when a face window exists and is the topmost non-minimised window (`H-22`).
pub(crate) fn face_window_topmost() -> bool {
    WINDOWS.with(|w| {
        w.borrow(UiThread::current()).as_ref().is_some_and(|m| {
            for i in (0..m.row_count()).rev() {
                if let Some(d) = m.row_data(i) {
                    if !d.minimized {
                        return d.kind == AppKind::Face;
                    }
                }
            }
            false
        })
    })
}

/// Gate raw `AfterRendering` GL face drawing strictly on Desktop mode, topmost
/// non-minimised Face window, and no modal overlays (`H-22`).
pub(crate) fn face_gl_should_draw(ui: &AppWindow) -> bool {
    ui.get_shell_mode() == ShellMode::Desktop
        && !ui.get_start_menu_open()
        && !ui.get_notif_center_open()
        && !ui.get_image_picker_open()
        && !ui.get_identity_wizard_open()
        && !ui.get_persona_picker_open()
        && face_window_topmost()
}

/// Move a window to the top of the z-order (end of the model) and mark it focused.
pub(crate) fn wm_focus(ui: &AppWindow, model: &Rc<slint::VecModel<WindowDesc>>, id: i32) {
    if let Some(i) = wm_index_by_id(model, id) {
        let d = model.remove(i);
        model.push(d);
        ui.set_focused_id(id);
    }
}

/// Recompute focus to the top-most non-minimised window (after a close/minimise).
pub(crate) fn wm_refocus_top(ui: &AppWindow, model: &Rc<slint::VecModel<WindowDesc>>) {
    for i in (0..model.row_count()).rev() {
        if let Some(d) = model.row_data(i) {
            if !d.minimized {
                ui.set_focused_id(d.id);
                return;
            }
        }
    }
    ui.set_focused_id(0);
}

pub(crate) fn wm_update_row(
    model: &Rc<slint::VecModel<WindowDesc>>,
    id: i32,
    f: impl FnOnce(&mut WindowDesc),
) {
    if let Some(i) = wm_index_by_id(model, id) {
        if let Some(mut d) = model.row_data(i) {
            f(&mut d);
            model.set_row_data(i, d);
        }
    }
}

/// Open (or reveal) the single window of `kind`: un-minimise + focus if it
/// already exists, else create it with a cascaded default geometry.
pub(crate) fn wm_launch(ui: &AppWindow, model: &Rc<slint::VecModel<WindowDesc>>, kind: AppKind) {
    if let Some(i) = wm_index_by_kind(model, kind) {
        let id = model.row_data(i).map(|d| d.id).unwrap_or(0);
        wm_update_row(model, id, |d| d.minimized = false);
        wm_focus(ui, model, id);
        return;
    }
    let id = WIN_NEXT_ID.with(|c| {
        let v = c.get(UiThread::current());
        c.set(UiThread::current(), v + 1);
        v
    });
    // Phase B: a kind we've seen before re-opens wearing its last shape
    // (clamped to the live desktop area); first-ever opens cascade as always.
    let (x, y, w, h, maximized) = match geom_lookup(kind) {
        Some(rec) => {
            let (x, y, w, h) = restore_geom(rec, ui.get_desktop_area_w(), ui.get_desktop_area_h());
            (x, y, w, h, rec.maximized)
        }
        None => {
            let (x, y, w, h) = default_geom(kind, model.row_count() as i32);
            (x, y, w, h, false)
        }
    };
    model.push(WindowDesc {
        id,
        kind,
        title: kind_title(kind).into(),
        x,
        y,
        w,
        h,
        minimized: false,
        maximized,
    });
    wm_focus(ui, model, id);
}

/// Apply an agent `ui_open` / `ui_close` / `ui_focus` verb (adaptive UI, Loop 6
/// — docs/adaptive-ui.md). Slint thread only. Unknown or inapplicable targets
/// are ignored, not errors — the UI is the last validator; the agent discovers
/// True when the `Face` window is actually visible on screen (`UB-06b`).
pub(crate) fn face_is_visible(ui: &AppWindow) -> bool {
    if ui.get_shell_mode() != ShellMode::Desktop {
        return false;
    }
    let ut = UiThread::current();
    WINDOWS.with(|cell| {
        let borrow = cell.borrow(ut);
        let Some(model) = borrow.as_ref() else {
            return false;
        };
        (0..model.row_count())
            .filter_map(|i| model.row_data(i))
            .any(|w| w.kind == AppKind::Face && !w.minimized)
    })
}

pub(crate) fn wire_window_manager(
    ui: &AppWindow,
    windows: &Rc<slint::VecModel<WindowDesc>>,
    rt: &tokio::runtime::Handle,
    term_url: String,
) {
    {
        let w = windows.clone();
        let uw = ui.as_weak();
        let rt_h_term = rt.clone();
        let term_url = term_url.clone();
        ui.on_launch_app(move |ord| {
            if let Some(ui) = uw.upgrade() {
                let kind = kind_from_ordinal(ord);
                // Adaptive UI: a menu launch is the user's own act — clear any
                // ui_open latch for this app (re-invitation) and release the
                // agent-opened mark (the user owns the window now). The agent
                // path re-marks after this returns, so its bookkeeping holds.
                let bit = ui_latch_bit(kind);
                UI_LATCHED.with(|m| m.set(UiThread::current(), m.get(UiThread::current()) & !bit));
                AGENT_OPENED
                    .with(|m| m.set(UiThread::current(), m.get(UiThread::current()) & !bit));
                wm_launch(&ui, &w, kind);
                // Fire the per-app refresh the legacy tab strip used to trigger on
                // open-view — without it Settings/Sessions windows launch empty.
                match kind {
                    AppKind::Settings => ui.invoke_refresh_settings(),
                    AppKind::Sessions => ui.invoke_refresh_sessions(),
                    AppKind::Terminal => start_terminal(&rt_h_term, &term_url, ui.as_weak()),
                    // Fresh window → default filter (ALL / 24h), matching the
                    // EventLogView's reset state.
                    AppKind::EventLog => ui.invoke_refresh_events("".into(), 24),
                    AppKind::Mesh => ui.invoke_refresh_mesh(),
                    AppKind::Inference => ui.invoke_refresh_inference(),
                    AppKind::AudioEditor => ui.invoke_refresh_audio(),
                    AppKind::Sonus => ui.invoke_refresh_sonus(),
                    AppKind::Notes => ui.invoke_refresh_notes(),
                    AppKind::Explorer => ui.invoke_refresh_explorer(),
                    AppKind::Imagine => ui.invoke_refresh_imagine(),
                    // (Occipital: the menu launch's generic latch-clear above IS
                    // the auto-reveal re-invitation since A3 — no separate flag.)
                    _ => {}
                }
            }
        });
    }
    {
        let w = windows.clone();
        let uw = ui.as_weak();
        ui.on_focus_window(move |id| {
            if let Some(ui) = uw.upgrade() {
                wm_focus(&ui, &w, id);
            }
        });
    }
    {
        let w = windows.clone();
        let uw = ui.as_weak();
        ui.on_close_window(move |id| {
            if let Some(ui) = uw.upgrade() {
                if let Some(i) = wm_index_by_id(&w, id) {
                    if let Some(d) = w.row_data(i) {
                        // Adaptive UI (the human always wins): closing an
                        // agent-opened window latches that app — ui_open is
                        // suppressed for the rest of the session; the agent
                        // sees it in ui_query's `latched` and learns. The
                        // Occipital reader force-latches on ANY user close:
                        // its auto-reveal makes it agent-ish even when the
                        // user opened it (A3 — the old standalone suppress
                        // flag, folded). A menu launch re-invites.
                        let bit = ui_latch_bit(d.kind);
                        if d.kind == AppKind::Occipital
                            || AGENT_OPENED.with(|m| m.get(UiThread::current())) & bit != 0
                        {
                            AGENT_OPENED.with(|m| {
                                m.set(UiThread::current(), m.get(UiThread::current()) & !bit)
                            });
                            UI_LATCHED.with(|m| {
                                m.set(UiThread::current(), m.get(UiThread::current()) | bit)
                            });
                        }
                        // Phase B: the row is about to vanish — capture its
                        // final shape so the next open wears it.
                        geom_note(d.kind, d.x, d.y, d.w, d.h, d.maximized);
                    }
                    w.remove(i);
                }
                wm_refocus_top(&ui, &w);
            }
        });
    }
    {
        let w = windows.clone();
        let uw = ui.as_weak();
        ui.on_minimize_window(move |id| {
            if let Some(ui) = uw.upgrade() {
                wm_update_row(&w, id, |d| d.minimized = true);
                wm_refocus_top(&ui, &w);
            }
        });
    }
    {
        let w = windows.clone();
        let uw = ui.as_weak();
        ui.on_maximize_window(move |id| {
            if let Some(ui) = uw.upgrade() {
                wm_update_row(&w, id, |d| d.maximized = !d.maximized);
                geom_note_id(&w, id);
                wm_focus(&ui, &w, id);
            }
        });
    }
    {
        let w = windows.clone();
        let uw = ui.as_weak();
        ui.on_task_activate(move |id| {
            if let Some(ui) = uw.upgrade() {
                let minimized = wm_index_by_id(&w, id)
                    .and_then(|i| w.row_data(i))
                    .map(|d| d.minimized)
                    .unwrap_or(false);
                if minimized {
                    // Restore: bring it back and focus it.
                    wm_update_row(&w, id, |d| d.minimized = false);
                    wm_focus(&ui, &w, id);
                } else if ui.get_focused_id() == id {
                    // Clicking the already-focused window minimizes it (Windows-style).
                    wm_update_row(&w, id, |d| d.minimized = true);
                    wm_refocus_top(&ui, &w);
                } else {
                    wm_focus(&ui, &w, id);
                }
            }
        });
    }
    {
        let w = windows.clone();
        ui.on_move_window(move |id, x, y| {
            wm_update_row(&w, id, |d| {
                d.x = x;
                d.y = y;
            });
            geom_note_id(&w, id); // fires per pointer-move; the flush is debounced
        });
    }
    {
        let w = windows.clone();
        ui.on_resize_window(move |id, ww, hh| {
            wm_update_row(&w, id, |d| {
                d.w = ww;
                d.h = hh;
            });
            geom_note_id(&w, id);
        });
    }
}
