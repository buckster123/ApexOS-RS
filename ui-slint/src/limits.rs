//! Centralized Pi V3D CMA, Nano RAM, and Slint `VecModel` capacity ledger (`H-22`, `D9`, `U0`).
//!
//! Every bounded collection in `ui-slint` pulls its ceiling from this file so
//! KMS / V3D memory budgets can be audited in one place.

/// Maximum chat bubbles retained in the active `MESSAGES` `VecModel`.
pub(crate) const MESSAGES_MODEL_CAP: usize = 300;
/// Maximum display characters retained per tool-call JSON input card (`H-22`).
pub(crate) const TOOL_ARGS_DISPLAY_CAP: usize = 8_000;
/// Maximum display characters retained per tool-result output card (`H-22`).
pub(crate) const TOOL_OUT_DISPLAY_CAP: usize = 12_000;

/// Maximum notification history entries retained in `NOTIF_LOG`.
pub(crate) const NOTIF_LOG_CAP: usize = 100;

/// Maximum active cards per Work Board lane (`goals`, `workers`, `active`, `blocked`, `subagents`).
pub(crate) const BOARD_LANE_CAP: usize = 64;
/// Maximum completed cards in the Work Board `RECENT` lane.
pub(crate) const BOARD_RECENT_CAP: usize = 16;

/// Maximum model rows rendered simultaneously in `SettingsView` (`H-22`).
pub(crate) const MODELS_VIEW_CAP: usize = 60;
/// Maximum Markdown blocks rendered in a single `OccipitalView` reading.
pub(crate) const OCCIPITAL_MAX_BLOCKS: usize = 400;
/// Maximum decoded RGBA poster thumbnails cached in `IMAGINE_THUMBS` (`UB-05`, `H-22`).
pub(crate) const MAX_IMAGINE_THUMBS: usize = 64;
/// Maximum scrollback rows retained in the pure-Rust `VtGrid` primary terminal buffer (`U5`).
pub(crate) const VT_SCROLLBACK_CAP: usize = 500;

/// Adaptive-UI (`ui_*`) maximum windows arranged in one `ui_arrange` verb.
pub(crate) const ARRANGE_MAX: usize = 6;
/// Adaptive-UI (`ui_*`) per-turn mutation rate rail.
pub(crate) const UI_TURN_MUTATION_CAP: u32 = 4;
/// Maximum installed `ui_reflex` rules.
pub(crate) const REFLEX_MAX: usize = 8;

/// Minimum PIN length accepted by `IdentityWizard` (`UB-11` — matches `gateway` & `web/`).
pub(crate) const MIN_PIN_DIGITS: usize = 4;
/// Maximum PIN length accepted by `IdentityWizard` (`UB-11` — matches `gateway` & `web/`).
pub(crate) const MAX_PIN_DIGITS: usize = 8;

/// Minimum horizontal caption width kept visible inside the desktop area on drag (`UB-09`).
pub(crate) const MIN_WINDOW_VISIBLE_X_PX: f32 = 96.0;
/// Minimum vertical room kept at the bottom of the desktop area so a titlebar never ducks under the taskbar (`UB-09`).
pub(crate) const MIN_WINDOW_BOTTOM_MARGIN_PX: f32 = 32.0;
/// Maximum elapsed time between two caption taps to toggle maximize (`U1`, KMS-safe).
pub(crate) const DOUBLE_CLICK_MAX_MS: u128 = 380;
/// Maximum pointer travel (logical px) between two caption taps to count as a double-click (`U1`).
pub(crate) const DOUBLE_CLICK_MAX_DIST_PX: f32 = 12.0;
