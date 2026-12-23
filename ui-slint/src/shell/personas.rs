//! Persona catalogue, theme mapping, and KMS/V3D `effects_high` tier gating (`G4`, `UB-06`).

use std::rc::Rc;

use crate::*;
// ── Persona system (G4) ───────────────────────────────────────────────────────
// A persona bundles theme + chrome + wallpaper + default shell mode. Resolution
// lives here (CLAUDE.md / ui-glowup.md §5): apply_persona sets the Slint
// Personas global (chrome/wallpaper derive from it) + Palette.theme + shell-mode
// together, then persists. Ordinals mirror the Personas global:
// 0 apex · 1 mom · 2 ubuntu-dad · 3 windows-dad · 4 tech-kid · 5 aurum.

pub(crate) fn persona_from_ordinal(o: i32) -> Persona {
    match o {
        1 => Persona::Mom,
        2 => Persona::UbuntuDad,
        3 => Persona::WindowsDad,
        4 => Persona::TechKid,
        5 => Persona::Aurum,
        _ => Persona::Apex,
    }
}

pub(crate) fn persona_slug(p: Persona) -> &'static str {
    match p {
        Persona::Apex => "apex",
        Persona::Mom => "mom",
        Persona::UbuntuDad => "ubuntu-dad",
        Persona::WindowsDad => "windows-dad",
        Persona::TechKid => "tech-kid",
        Persona::Aurum => "aurum",
    }
}

pub(crate) fn persona_from_slug(s: &str) -> Option<Persona> {
    Some(match s.trim() {
        "apex" => Persona::Apex,
        "mom" => Persona::Mom,
        "ubuntu-dad" => Persona::UbuntuDad,
        "windows-dad" => Persona::WindowsDad,
        "tech-kid" => Persona::TechKid,
        "aurum" => Persona::Aurum,
        _ => return None,
    })
}

pub(crate) fn persona_theme(p: Persona) -> Theme {
    match p {
        Persona::Apex => Theme::ApexOS,
        Persona::Mom => Theme::MacOS,
        Persona::UbuntuDad => Theme::Gnome,
        Persona::WindowsDad => Theme::Windows,
        Persona::TechKid => Theme::Jarvis,
        Persona::Aurum => Theme::Aurum,
    }
}

// Default shell mode per persona (desktop-default; the tech kid boots to the
// HUD Focus face). Tier-clamped to Focus on the femtovg Nano renderer.
pub(crate) fn persona_default_mode(p: Persona) -> ShellMode {
    match p {
        Persona::TechKid => ShellMode::Focus,
        _ => ShellMode::Desktop,
    }
}

pub(crate) fn is_femtovg() -> bool {
    std::env::var("SLINT_BACKEND")
        .map(|b| b.contains("femtovg"))
        .unwrap_or(false)
}

// G5 tier-2 (agent style preamble): the outbound WS sender + the active persona
// slug, process-global so `apply_persona` (Slint thread) can push a live
// `set_persona` frame and the WS task (tokio thread) can re-send the current
// persona on every (re)connect. agentd maps the persona → a response-style fragment
// it appends to the system prompt, so the agent's voice matches the chosen face.

/// Pure resolver for `Palette.effects_high` (`UB-06`).
pub(crate) fn effects_high_from_env(
    effects_env: Option<&str>,
    slint_backend: Option<&str>,
) -> bool {
    if let Some(raw) = effects_env.map(str::trim).filter(|s| !s.is_empty()) {
        if raw.eq_ignore_ascii_case("high")
            || raw == "1"
            || raw.eq_ignore_ascii_case("true")
            || raw.eq_ignore_ascii_case("on")
        {
            return true;
        }
        if raw.eq_ignore_ascii_case("low")
            || raw == "0"
            || raw.eq_ignore_ascii_case("false")
            || raw.eq_ignore_ascii_case("off")
        {
            return false;
        }
    }
    let backend = slint_backend.unwrap_or("").to_ascii_lowercase();
    !(backend.contains("linuxkms") || backend.contains("software") || backend.contains("femtovg"))
}

pub(crate) fn effects_high_active() -> bool {
    effects_high_from_env(
        std::env::var("APEXOS_UI_EFFECTS").ok().as_deref(),
        std::env::var("SLINT_BACKEND").ok().as_deref(),
    )
}

/// Pure resolver for `Palette.touch_mode` (`U1` enlarged hit-targets on touch kiosks / `Simple`).
pub(crate) fn touch_mode_from_env(
    touch_env: Option<&str>,
    slint_backend: Option<&str>,
    persona: Persona,
) -> bool {
    if let Some(raw) = touch_env.map(str::trim).filter(|s| !s.is_empty()) {
        if raw == "1" || raw.eq_ignore_ascii_case("true") || raw.eq_ignore_ascii_case("on") {
            return true;
        }
        if raw == "0" || raw.eq_ignore_ascii_case("false") || raw.eq_ignore_ascii_case("off") {
            return false;
        }
    }
    let backend = slint_backend.unwrap_or("").to_ascii_lowercase();
    backend.contains("linuxkms") || persona == Persona::Mom
}

pub(crate) fn touch_mode_active(persona: Persona) -> bool {
    touch_mode_from_env(
        std::env::var("APEXOS_UI_TOUCH").ok().as_deref(),
        std::env::var("SLINT_BACKEND").ok().as_deref(),
        persona,
    )
}
pub(crate) static CURRENT_PERSONA: std::sync::OnceLock<std::sync::Mutex<String>> =
    std::sync::OnceLock::new();

/// The active persona slug (defaults to "apex" before any persona is applied).
pub(crate) fn current_persona_slug() -> String {
    CURRENT_PERSONA
        .get()
        .and_then(|m| m.lock().ok().map(|s| s.clone()))
        .unwrap_or_else(|| "apex".into())
}

/// Record the active persona + push a live `set_persona` if the WS is up (no-op
/// before connect — the connect path re-sends `current_persona_slug()` anyway).
pub(crate) fn update_persona_voice(slug: &str) {
    let cell = CURRENT_PERSONA.get_or_init(|| std::sync::Mutex::new("apex".into()));
    if let Ok(mut s) = cell.lock() {
        *s = slug.to_string();
    }
    if let Some(tx) = WS_TX.get() {
        let _ = tx.send(serde_json::json!({ "type": "set_persona", "persona": slug }).to_string());
    }
}

pub(crate) fn apply_persona(ui: &AppWindow, p: Persona, persist: bool) {
    ui.global::<Personas>().set_current(p);
    // Tell agentd the active persona so the agent's *voice* matches the face (G5
    // tier-2). Runs at boot (persisted persona) + on every live switch.
    update_persona_voice(persona_slug(p));
    ui.global::<Palette>().set_theme(persona_theme(p));
    ui.global::<Palette>()
        .set_effects_high(effects_high_active());
    ui.global::<Palette>().set_touch_mode(touch_mode_active(p));
    let filter = ui.global::<ShellBridge>().get_start_filter().to_string();
    refresh_start_apps(ui, &filter);
    let mode = if is_femtovg() {
        ShellMode::Focus
    } else {
        persona_default_mode(p)
    };
    ui.set_shell_mode(mode);
    if persist {
        if let Err(e) = persist_persona(p) {
            eprintln!("[ui-slint] persona persist failed: {e}");
        }
    }
}

pub(crate) fn persona_config_path() -> std::path::PathBuf {
    let base = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}/.config",
                std::env::var("HOME").unwrap_or_else(|_| ".".into())
            )
        });
    std::path::PathBuf::from(base)
        .join("apexos-rs")
        .join("persona")
}

pub(crate) fn persist_persona(p: Persona) -> std::io::Result<()> {
    let path = persona_config_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, persona_slug(p))
}

pub(crate) fn load_persona() -> Option<Persona> {
    std::fs::read_to_string(persona_config_path())
        .ok()
        .and_then(|s| persona_from_slug(&s))
}

// ── Adaptive UI Phase B — geometry persistence (docs/adaptive-ui.md §5) ──────
// The UI remembers its *shape*: per-AppKind last-known window rect + maximized,
// persisted UI-locally beside the persona file. Cerebro remembers the *why*
// (`ui-adaptation` deposits); this file is the mechanical half — don't blur
// them. Deliberately shape-not-session: the open window SET is never restored
// (a fresh boot starts clean; windows re-open on demand wearing their last
// shape). move/resize callbacks fire per pointer-move, so notes only mark a
// dirty flag and a 2s Slint Timer debounces the actual file write.

pub(crate) fn persona_rgb(hex: u32) -> slint::Color {
    slint::Color::from_rgb_u8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

// The persona catalogue — backs the first-boot wizard + the picker tiles.
pub(crate) fn build_persona_defs() -> Vec<PersonaDef> {
    let row =
        |id: i32, name: &str, title: &str, tagline: &str, glyph: &str, swatch: u32, bg: u32| {
            PersonaDef {
                id,
                name: name.into(),
                title: title.into(),
                tagline: tagline.into(),
                glyph: glyph.into(),
                swatch: persona_rgb(swatch),
                swatch_bg: persona_rgb(bg),
            }
        };
    vec![
        row(
            0,
            "Apex",
            "CYBER-AURUM",
            "Obsidian & alchemical gold — every surface exposed.",
            "⬢",
            0xe2a921,
            0x0a0c12,
        ),
        row(
            1,
            "Simple",
            "WARM",
            "Big text, plain language, voice-friendly.",
            "☺",
            0x007aff,
            0xf5f5f7,
        ),
        row(
            2,
            "Ubuntu",
            "BALANCED",
            "A familiar Linux desktop with moderate detail.",
            "◆",
            0xe95420,
            0x2c001e,
        ),
        row(
            3,
            "Classic",
            "GUIDED",
            "Friendly and guided — classic Windows affordances.",
            "▣",
            0x0078d4,
            0x0b1a2e,
        ),
        row(
            4,
            "HUD",
            "TECH KID",
            "Telemetry-rich and fast — shows the reasoning.",
            "⬡",
            0x00d4ff,
            0x000a14,
        ),
        row(
            5,
            "Aurum",
            "MEMORY",
            "Gold dashboard skin for the cerebro mind.",
            "⚗",
            0xd4a017,
            0x1a0f00,
        ),
    ]
}

pub(crate) fn persona_title(p: Persona) -> &'static str {
    match p {
        Persona::Apex => "Apex",
        Persona::Mom => "Simple",
        Persona::UbuntuDad => "Ubuntu",
        Persona::WindowsDad => "Classic",
        Persona::TechKid => "HUD",
        Persona::Aurum => "Aurum",
    }
}

pub(crate) fn wire_personas(ui: &AppWindow) {
    ui.global::<Personas>()
        .set_defs(slint::ModelRc::from(Rc::new(slint::VecModel::from(
            build_persona_defs(),
        ))));
    match load_persona() {
        Some(p) => apply_persona(ui, p, false),
        None => {
            apply_persona(ui, Persona::Apex, false);
            ui.set_first_boot(true);
        }
    }
    let uw = ui.as_weak();
    ui.global::<Personas>().on_pick(move |ord| {
        if let Some(ui) = uw.upgrade() {
            apply_persona(&ui, persona_from_ordinal(ord), true);
        }
    });
}
