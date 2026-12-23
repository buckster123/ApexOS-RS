//! Adaptive-UI agent staging verbs (`ui_*`) and event reflexes (`Loop 6`).

use std::rc::Rc;

use slint::Model;

use crate::*;
pub(crate) fn ui_latch_bit(k: AppKind) -> u32 {
    1u32 << kind_ordinal(k)
}

/// The `ui_arrange` preset vocabulary (A2). Mirrors apexos-tools' UI_LAYOUTS.
pub(crate) const ARRANGE_LAYOUTS: &[&str] = &["focus", "split", "main-side", "grid"];
/// Gap between tiles and at the desktop edges, logical px.
pub(crate) const ARRANGE_GAP: f32 = 12.0;
/// Pure preset-topology → rects. `n` participating windows in priority order
/// (first = main) + the usable desktop area → up to `n` `(x, y, w, h)` rects
/// in the SAME order. `focus` returns exactly ONE rect — the applier minimizes
/// the remaining participants (that is the preset's meaning). Geometry is
/// unspeakable agent-side; this fn and the WM own every pixel.
pub(crate) fn arrange_rects(
    layout: &str,
    n: usize,
    area_w: f32,
    area_h: f32,
) -> Vec<(f32, f32, f32, f32)> {
    let g = ARRANGE_GAP;
    // Degenerate areas (boot races, tiny windows) still produce sane rects.
    let aw = (area_w - 2.0 * g).max(200.0);
    let ah = (area_h - 2.0 * g).max(150.0);
    if n == 0 || !ARRANGE_LAYOUTS.contains(&layout) {
        return vec![];
    }
    let full = vec![(g, g, aw, ah)];
    match layout {
        "focus" => full, // one rect; the applier minimizes the rest
        _ if n == 1 => full,
        "split" => {
            // n equal columns, left→right in priority order.
            let w = (aw - g * (n as f32 - 1.0)) / n as f32;
            (0..n).map(|i| (g + i as f32 * (w + g), g, w, ah)).collect()
        }
        "main-side" => {
            // Main pane ~62% left; the rest stack equally in the right column.
            let main_w = (aw - g) * 0.62;
            let side_w = aw - g - main_w;
            let side_n = n - 1;
            let side_h = (ah - g * (side_n as f32 - 1.0)) / side_n as f32;
            let mut rects = vec![(g, g, main_w, ah)];
            let side_x = g + main_w + g;
            rects
                .extend((0..side_n).map(|i| (side_x, g + i as f32 * (side_h + g), side_w, side_h)));
            rects
        }
        "grid" => {
            // ceil(sqrt) columns; uniform cells, row-major in priority order.
            let cols = (n as f32).sqrt().ceil() as usize;
            let rows = n.div_ceil(cols);
            let w = (aw - g * (cols as f32 - 1.0)) / cols as f32;
            let h = (ah - g * (rows as f32 - 1.0)) / rows as f32;
            (0..n)
                .map(|i| {
                    let (c, r) = (i % cols, i / cols);
                    (g + c as f32 * (w + g), g + r as f32 * (h + g), w, h)
                })
                .collect()
        }
        _ => vec![],
    }
}

// socket follows another session. Installs/removes arrive as `ui_reflex` tool
// events (they spend a turn-mutation slot like any staging verb); FIRES are
// ambient and never spend one. The human-wins latch applies to `open` fires.

/// Trigger vocabulary. Mirrors apexos-tools `UI_REFLEX_TRIGGERS` — every entry
/// is a global event type this file's `dispatch_event` receives.
pub(crate) const REFLEX_TRIGGERS: &[&str] = &[
    "sensor_alert",
    "wake_triggered",
    "mesh_message",
    "mesh_node_status",
    "goal_state_changed",
    "council_started",
    "evolution_proposed",
    "error",
];
/// Action vocabulary. Mirrors apexos-tools `UI_REFLEX_ACTIONS`.
pub(crate) const REFLEX_ACTIONS: &[&str] = &["open", "focus", "close"];
/// Most reflexes held at once. Mirrors apexos-tools `UI_REFLEX_MAX`.
/// A fired reflex cools down this long — event bursts (goal steps, mesh
/// chatter) must not strobe the shell.
pub(crate) const REFLEX_COOLDOWN_SECS: u64 = 30;

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct ReflexRec {
    pub(crate) on: String,
    #[serde(rename = "do")]
    pub(crate) action: String,
    pub(crate) app: String,
    #[serde(default)]
    pub(crate) fires: u32,
    /// Cooldown stamp — runtime-only, never persisted.
    #[serde(skip)]
    pub(crate) last_fired: Option<std::time::Instant>,
}

thread_local! {
    pub(crate) static AGENT_OPENED: UiScalar<u32> = const { UiScalar::new(0) };
    pub(crate) static UI_LATCHED: UiScalar<u32> = const { UiScalar::new(0) };
    pub(crate) static UI_TURN_MUTATIONS: UiScalar<u32> = const { UiScalar::new(0) };
    pub(crate) static REFLEXES: UiCell<Vec<ReflexRec>> = const { UiCell::new(Vec::new()) };
}

pub(crate) fn reflexes_config_path() -> std::path::PathBuf {
    persona_config_path().with_file_name("reflexes.json")
}

pub(crate) fn reflex_load() {
    let table: Vec<ReflexRec> = std::fs::read_to_string(reflexes_config_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    REFLEXES.with(|r| *r.borrow_mut(UiThread::current()) = table);
}

/// Immediate save — installs and fires are human-scale rare (no debounce needed).
pub(crate) fn reflex_save() {
    let json = REFLEXES
        .with(|r| serde_json::to_string(&*r.borrow(UiThread::current())).unwrap_or_default());
    let path = reflexes_config_path();
    let write = || -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, &json)?;
        std::fs::rename(&tmp, &path)
    };
    if let Err(e) = write() {
        eprintln!("[ui-slint] reflex persist failed: {e}");
    }
}

/// Install (or update) a rule. Keyed by (on, app) — reinstalling updates the
/// action and resets the fire ledger. Returns false only when the table is
/// full and the key is new. Pure; unit-tested.
pub(crate) fn reflex_table_install(
    table: &mut Vec<ReflexRec>,
    on: &str,
    action: &str,
    app: &str,
    max: usize,
) -> bool {
    if let Some(r) = table.iter_mut().find(|r| r.on == on && r.app == app) {
        r.action = action.to_string();
        r.fires = 0;
        r.last_fired = None;
        return true;
    }
    if table.len() >= max {
        return false;
    }
    table.push(ReflexRec {
        on: on.to_string(),
        action: action.to_string(),
        app: app.to_string(),
        fires: 0,
        last_fired: None,
    });
    true
}

/// Remove the (on, app) rule. Returns whether one was removed. Pure; unit-tested.
pub(crate) fn reflex_table_remove(table: &mut Vec<ReflexRec>, on: &str, app: &str) -> bool {
    let before = table.len();
    table.retain(|r| !(r.on == on && r.app == app));
    table.len() != before
}

/// Sync the `SettingsBridge.reflexes` view model on the Slint UI thread (`U2`).
pub(crate) fn sync_settings_reflexes(ui: &AppWindow) {
    let ut = UiThread::current();
    let rows: Vec<ReflexItem> = REFLEXES.with(|r| {
        r.borrow(ut)
            .iter()
            .map(|rec| ReflexItem {
                on_ev: rec.on.clone().into(),
                action: rec.action.clone().into(),
                app: rec.app.clone().into(),
                fires: rec.fires as i32,
            })
            .collect()
    });
    ui.global::<SettingsBridge>()
        .set_reflexes(slint::ModelRc::from(Rc::new(slint::VecModel::from(rows))));
}

/// Apply a `ui_reflex` install/remove verb (the UI is the last validator —
/// unknown vocab is ignored, not an error). Slint thread only.
pub(crate) fn apply_ui_reflex(ui: &AppWindow, args: &serde_json::Value) {
    let on = args["on"].as_str().unwrap_or("");
    let app = args["app"].as_str().unwrap_or("");
    if !REFLEX_TRIGGERS.contains(&on) || kind_from_slug(app).is_none() {
        return;
    }
    if args["remove"].as_bool().unwrap_or(false) {
        let removed =
            REFLEXES.with(|r| reflex_table_remove(&mut r.borrow_mut(UiThread::current()), on, app));
        if removed {
            reflex_save();
            sync_settings_reflexes(ui);
            notify(
                ToastKind::Info,
                format!("⚡ APEX removed a reflex: {on} → {app}"),
            );
        }
        return;
    }
    let action = args["do"].as_str().unwrap_or("");
    if !REFLEX_ACTIONS.contains(&action) {
        return;
    }
    let installed = REFLEXES.with(|r| {
        reflex_table_install(
            &mut r.borrow_mut(UiThread::current()),
            on,
            action,
            app,
            REFLEX_MAX,
        )
    });
    if installed {
        reflex_save();
        sync_settings_reflexes(ui);
        notify(
            ToastKind::Success,
            format!("⚡ APEX installed a reflex: {on} → {action} {app}"),
        );
    }
}

/// Fire the reflexes registered for `trigger` — the below-inference path.
/// Cooldown is consumed per attempt (a latch-suppressed open doesn't retry on
/// every event of a burst); `fires` counts only actual applies. Slint thread.
pub(crate) fn reflex_fire(ui: &AppWindow, trigger: &str) {
    let Some(model) = WINDOWS.with(|w| w.borrow(UiThread::current()).clone()) else {
        return;
    };
    // Collect due rules first — never hold the table borrow across apply calls
    // (they notify → touch other thread-local models).
    let due: Vec<(String, String)> = REFLEXES.with(|r| {
        let mut tbl = r.borrow_mut(UiThread::current());
        let mut due = Vec::new();
        for rec in tbl.iter_mut().filter(|r| r.on == trigger) {
            let cooled = rec
                .last_fired
                .is_none_or(|t| t.elapsed().as_secs() >= REFLEX_COOLDOWN_SECS);
            if cooled {
                rec.last_fired = Some(std::time::Instant::now());
                due.push((rec.action.clone(), rec.app.clone()));
            }
        }
        due
    });
    let mut applied: Vec<(String, String)> = Vec::new();
    for (action, app) in due {
        let Some(kind) = kind_from_slug(&app) else {
            continue;
        };
        let did = match action.as_str() {
            // Latch-aware, no built-in toast — the reflex attribution below
            // names the trigger instead.
            "open" => agent_open_window(ui, &model, kind, false),
            "focus" | "close" => {
                let existed = wm_index_by_kind(&model, kind).is_some();
                apply_ui_verb(
                    ui,
                    if action == "focus" {
                        "ui_focus"
                    } else {
                        "ui_close"
                    },
                    &app,
                );
                existed
            }
            _ => false,
        };
        if did {
            let verb = match action.as_str() {
                "open" => "opened",
                "focus" => "focused",
                _ => "closed",
            };
            notify(
                ToastKind::Info,
                format!("⚡ reflex {verb} {} (on {trigger})", kind_title(kind)),
            );
            applied.push((action, app));
        }
    }
    if !applied.is_empty() {
        REFLEXES.with(|r| {
            let mut tbl = r.borrow_mut(UiThread::current());
            for (action, app) in &applied {
                if let Some(rec) = tbl
                    .iter_mut()
                    .find(|r| r.on == trigger && &r.app == app && &r.action == action)
                {
                    rec.fires += 1;
                }
            }
        });
        reflex_save();
        sync_settings_reflexes(ui);
    }
}

pub(crate) fn agent_open_window(
    ui: &AppWindow,
    model: &Rc<slint::VecModel<WindowDesc>>,
    kind: AppKind,
    toast: bool,
) -> bool {
    let bit = ui_latch_bit(kind);
    if UI_LATCHED.with(|m| m.get(UiThread::current())) & bit != 0 {
        return false; // user overruled this app earlier — the overrule stands
    }
    let existed = wm_index_by_kind(model, kind).is_some();
    let was_agent = AGENT_OPENED.with(|m| m.get(UiThread::current())) & bit != 0;
    // The full menu-launch path — per-app refresh included (a raw wm_launch
    // leaves Settings/Sessions/Terminal windows empty). Runs synchronously;
    // it also clears this kind's latch bits, so the agent marks re-land after
    // it returns. (Occipital is uniform since A3: its auto-reveal suppression
    // IS the latch, so there's no separate flag an agent open could re-arm.)
    ui.invoke_launch_app(kind_ordinal(kind));
    if !existed || was_agent {
        AGENT_OPENED.with(|m| m.set(UiThread::current(), m.get(UiThread::current()) | bit));
    }
    if !existed && toast {
        notify(
            ToastKind::Info,
            format!("🪟 APEX opened {}", kind_title(kind)),
        );
    }
    true
}

pub(crate) fn apply_ui_verb(ui: &AppWindow, verb: &str, app: &str) {
    let Some(kind) = kind_from_slug(app) else {
        return;
    };
    let Some(model) = WINDOWS.with(|w| w.borrow(UiThread::current()).clone()) else {
        return;
    };
    let bit = ui_latch_bit(kind);
    match verb {
        "ui_open" => {
            agent_open_window(ui, &model, kind, true);
        }
        "ui_close" => {
            // Agent-close ≠ user-close: no latch — the latch encodes the
            // human's overrule, not tidying-up.
            if let Some(i) = wm_index_by_kind(&model, kind) {
                // Drag guard (A3): never yank a window out from under the
                // pointer — skip entirely, mark intact.
                if let Some(d) = model.row_data(i) {
                    if d.id == ui.global::<WmState>().get_dragging_id() {
                        return;
                    }
                    // Phase B: capture the final shape before removal.
                    geom_note(d.kind, d.x, d.y, d.w, d.h, d.maximized);
                }
                AGENT_OPENED
                    .with(|m| m.set(UiThread::current(), m.get(UiThread::current()) & !bit));
                model.remove(i);
                wm_refocus_top(ui, &model);
            } else {
                AGENT_OPENED
                    .with(|m| m.set(UiThread::current(), m.get(UiThread::current()) & !bit));
            }
        }
        "ui_focus" => {
            if let Some(i) = wm_index_by_kind(&model, kind) {
                if let Some(id) = model.row_data(i).map(|d| d.id) {
                    wm_update_row(&model, id, |d| d.minimized = false);
                    wm_focus(ui, &model, id);
                }
            }
        }
        _ => {}
    }
}

/// Apply `ui_arrange` (adaptive UI A2): stage participants into a preset
/// topology. Desktop-mode only — the Focus shell has no window layer, so
/// there it is a structural no-op the agent can read via ui_query's
/// shell_mode. Participants: the agent's explicit `apps` (validated,
/// de-duped, latch-respecting, missing windows opened quietly — one arrange
/// = one toast) or, when omitted, the currently visible windows topmost-first
/// (minimized ones the user tucked away are not resurrected). Slint thread only.
pub(crate) fn apply_ui_arrange(ui: &AppWindow, layout: &str, apps: &[String]) {
    if !ARRANGE_LAYOUTS.contains(&layout) {
        return;
    }
    if ui.get_shell_mode() != ShellMode::Desktop {
        return;
    }
    let Some(model) = WINDOWS.with(|w| w.borrow(UiThread::current()).clone()) else {
        return;
    };

    // Resolve participants in priority order (first = main).
    let mut kinds: Vec<AppKind> = Vec::new();
    if apps.is_empty() {
        for i in (0..model.row_count()).rev() {
            if let Some(d) = model.row_data(i) {
                if !d.minimized && !kinds.contains(&d.kind) {
                    kinds.push(d.kind);
                }
            }
        }
        kinds.truncate(ARRANGE_MAX);
    } else {
        let cap = if layout == "focus" { 1 } else { ARRANGE_MAX };
        for slug in apps {
            if kinds.len() >= cap {
                break; // don't open windows that couldn't participate anyway
            }
            let Some(k) = kind_from_slug(slug) else {
                continue;
            };
            if kinds.contains(&k) {
                continue;
            }
            if agent_open_window(ui, &model, k, false) {
                kinds.push(k);
            }
        }
    }
    let Some(&main_kind) = kinds.first() else {
        return;
    };

    let rects = arrange_rects(
        layout,
        kinds.len(),
        ui.get_desktop_area_w(),
        ui.get_desktop_area_h(),
    );
    if rects.is_empty() {
        return;
    }

    // Drag guard (A3): a window under live pointer interaction keeps its
    // geometry — the frame's local drag deltas would commit over whatever we
    // set, and fighting the hand is the one thing an adaptation must never do.
    let dragging = ui.global::<WmState>().get_dragging_id();
    for (i, kind) in kinds.iter().enumerate() {
        let Some(row) = wm_index_by_kind(&model, *kind) else {
            continue;
        };
        let Some(id) = model.row_data(row).map(|d| d.id) else {
            continue;
        };
        if id == dragging {
            continue;
        }
        if let Some(&(x, y, w, h)) = rects.get(i) {
            wm_update_row(&model, id, |d| {
                d.minimized = false;
                d.maximized = false;
                d.x = x;
                d.y = y;
                d.w = w;
                d.h = h;
            });
            // Phase B: an arranged shape is the new remembered shape — APEX's
            // tidy-up survives a restart the same as a hand-placed one.
            geom_note(*kind, x, y, w, h, false);
        }
    }
    // `focus` means ONE thing on stage: every other open window minimizes
    // (reversible from the taskbar — and `arrange_rects` returned one rect).
    if layout == "focus" {
        for i in 0..model.row_count() {
            if let Some(d) = model.row_data(i) {
                if d.kind != main_kind && !d.minimized && d.id != dragging {
                    wm_update_row(&model, d.id, |d| d.minimized = true);
                }
            }
        }
    }
    // The main participant ends on top.
    if let Some(row) = wm_index_by_kind(&model, main_kind) {
        if let Some(id) = model.row_data(row).map(|d| d.id) {
            wm_focus(ui, &model, id);
        }
    }
    notify(
        ToastKind::Info,
        format!("🪟 APEX arranged the desktop ({layout})"),
    );
}

/// Apply `ui_theme` (adaptive UI A2): switch the persona skin through the
/// same chokepoint as the picker — theme + chrome + wallpaper + shell mode +
/// the agent's voice (`set_persona` → the style layer), persisted like a
/// human pick. Policy is allow; the etiquette (offer, don't theme unprompted
/// — the conversational yes is the confirmation) lives soul-side. Slint
/// thread only.
pub(crate) fn apply_ui_theme(ui: &AppWindow, persona: &str) {
    let Some(p) = persona_from_slug(persona) else {
        return;
    };
    apply_persona(ui, p, true);
    notify(
        ToastKind::Info,
        format!("🎨 APEX switched the skin to {}", persona_title(p)),
    );
}
