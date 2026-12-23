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
/// Maximum bytes buffered in the legacy text terminal scrollback.
pub(crate) const TERM_BUF_CAP: usize = 60_000;

/// Adaptive-UI (`ui_*`) maximum windows arranged in one `ui_arrange` verb.
pub(crate) const ARRANGE_MAX: usize = 6;
/// Adaptive-UI (`ui_*`) per-turn mutation rate rail.
pub(crate) const UI_TURN_MUTATION_CAP: u32 = 4;
/// Maximum installed `ui_reflex` rules.
pub(crate) const REFLEX_MAX: usize = 8;
