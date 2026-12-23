//! Work Board (`🗂`) kanban models and multi-agent Council (`⚖`) updates.

use std::collections::HashMap;
use std::rc::Rc;

use slint::Model;

use crate::*;
// ── Work Board (🗂) ───────────────────────────────────────────────────────────
// Four live column models, mutated in place from the WS event stream (Phase 1 of
// docs/ideas/state-machine-eval.md — read-only, view-driven). All board_* helpers
// run on the Slint thread (called from inside invoke_from_event_loop), so the
// thread-local BOARD is race-free, like MESSAGES / EVENTS.
pub(crate) struct BoardModels {
    pub(crate) goals: Rc<slint::VecModel<BoardCard>>, // autonomous goals, keyed by "goal<id>"
    pub(crate) workers: Rc<slint::VecModel<BoardCard>>, // fanned-out workers, keyed by "worker<id>" (Fabrica W1a)
    pub(crate) active: Rc<slint::VecModel<BoardCard>>,  // the current turn (one card)
    pub(crate) blocked: Rc<slint::VecModel<BoardCard>>, // pending approvals, keyed by call id
    pub(crate) subagents: Rc<slint::VecModel<BoardCard>>, // live sub-agents, keyed by "sub<session>"
    pub(crate) recent: Rc<slint::VecModel<BoardCard>>, // finished turns / evolutions / mesh (capped)
}

pub(crate) fn board_color(r: u8, g: u8, b: u8) -> slint::Color {
    slint::Color::from_rgb_u8(r, g, b)
}

pub(crate) fn board_with(f: impl FnOnce(&BoardModels)) {
    BOARD.with(|b| {
        if let Some(bm) = b.borrow(UiThread::current()).as_ref() {
            f(bm);
        }
    });
}

pub(crate) fn board_find(m: &slint::VecModel<BoardCard>, id: &str) -> Option<usize> {
    (0..m.row_count()).find(|&i| m.row_data(i).map(|c| c.id == id).unwrap_or(false))
}

pub(crate) fn board_remove(m: &slint::VecModel<BoardCard>, id: &str) {
    if let Some(i) = board_find(m, id) {
        m.remove(i);
    }
}

pub(crate) fn board_upsert(m: &slint::VecModel<BoardCard>, card: BoardCard) {
    match board_find(m, &card.id) {
        Some(i) => m.set_row_data(i, card),
        None => {
            if m.row_count() >= BOARD_LANE_CAP {
                m.remove(0);
            }
            m.push(card);
        }
    }
}

pub(crate) fn board_card(
    id: &str,
    title: String,
    subtitle: String,
    badge: &str,
    c: slint::Color,
) -> BoardCard {
    BoardCard {
        id: id.into(),
        title: title.into(),
        subtitle: subtitle.into(),
        badge: badge.into(),
        accent: c,
    }
}

/// Upsert the single "Active" card (the current turn) with a fresh subtitle.
pub(crate) fn board_active(subtitle: &str) {
    board_with(|bm| {
        board_upsert(
            &bm.active,
            board_card(
                "turn",
                "Agent turn".into(),
                subtitle.into(),
                "RUN",
                board_color(96, 165, 250),
            ),
        )
    });
}

pub(crate) fn board_add_blocked(call_id: &str, tool: &str, preview: &str) {
    board_with(|bm| {
        board_upsert(
            &bm.blocked,
            board_card(
                call_id,
                format!("approve: {tool}"),
                preview.into(),
                "ASK",
                board_color(251, 191, 36),
            ),
        )
    });
}

pub(crate) fn board_clear_blocked(call_id: &str) {
    board_with(|bm| board_remove(&bm.blocked, call_id));
}

pub(crate) fn board_add_subagent(session: u64, prompt: &str) {
    let sub: String = prompt.chars().take(80).collect();
    board_with(|bm| {
        board_upsert(
            &bm.subagents,
            board_card(
                &format!("sub{session}"),
                format!("Sub-agent {session}"),
                sub,
                "SUB",
                board_color(167, 139, 250),
            ),
        )
    });
}

pub(crate) fn board_remove_subagent(session: u64) {
    board_with(|bm| board_remove(&bm.subagents, &format!("sub{session}")));
}

pub(crate) fn board_push_recent(title: String, subtitle: String, badge: &str, c: slint::Color) {
    board_with(|bm| {
        bm.recent
            .insert(0, board_card("", title, subtitle, badge, c));
        while bm.recent.row_count() > BOARD_RECENT_CAP {
            bm.recent.remove(bm.recent.row_count() - 1);
        }
    });
}

/// Upsert an autonomous goal's card in the GOALS column (keyed by goal id, so the
/// card updates in place through Acting → Done/Failed).
pub(crate) fn board_goal(id: u64, title: String, subtitle: String, badge: &str, c: slint::Color) {
    board_with(|bm| {
        board_upsert(
            &bm.goals,
            board_card(&format!("goal{id}"), title, subtitle, badge, c),
        )
    });
}

/// Upsert a fanned-out worker's card in the WORKERS column (keyed by worker id,
/// so the card updates in place through Queued → Running → Done/Parked/Failed).
pub(crate) fn board_worker(id: u64, title: String, subtitle: String, badge: &str, c: slint::Color) {
    board_with(|bm| {
        board_upsert(
            &bm.workers,
            board_card(&format!("worker{id}"), title, subtitle, badge, c),
        )
    });
}

// Per-batch approval digests (W1d, the digest principle): N workers awaiting
// approvals collapse to ONE card per batch in NEEDS APPROVAL with a count —
// never N cards. Driven off WorkerStateChanged (Blocked + the driver's
// "awaiting approval — " detail prefix, a pinned contract); the underlying
// per-call approval mechanics are untouched. Slint-thread-only, like BOARD.
thread_local! {
    pub(crate) static COUNCIL: UiCell<Option<Rc<slint::VecModel<CouncilAgent>>>> =
        const { UiCell::new(None) };
    pub(crate) static BOARD: UiCell<Option<BoardModels>> = const { UiCell::new(None) };
    pub(crate) static WORKER_APPR: UiCell<HashMap<u64, std::collections::HashSet<u64>>> =
        UiCell::new(HashMap::new());
}

pub(crate) fn board_worker_approval(batch: u64, worker: u64, awaiting: bool) {
    WORKER_APPR.with(|m| {
        let mut m = m.borrow_mut(UiThread::current());
        let set = m.entry(batch).or_default();
        if awaiting {
            set.insert(worker);
        } else {
            set.remove(&worker);
        }
        let n = set.len();
        if n == 0 {
            m.remove(&batch);
        }
        board_with(|bm| {
            let key = format!("batchappr{batch}");
            if n == 0 {
                board_remove(&bm.blocked, &key);
            } else {
                board_upsert(
                    &bm.blocked,
                    board_card(
                        &key,
                        format!("Batch {batch} workers"),
                        format!("{n} approval{} pending", if n == 1 { "" } else { "s" }),
                        "BATCH",
                        board_color(251, 191, 36),
                    ),
                );
            }
        });
    });
}

/// The (main-session) turn finished: drop the Active card + THIS turn's stale
/// per-call asks, and drop a "done" card into Recent. The sweep is SURGICAL
/// (M1d fix of the M1b field finding): batch approval digests (`batchappr…`)
/// belong to WORKERS whose turns are still suspended on a card — a main-
/// session turn completing says nothing about them, and the old whole-lane
/// drain made live approvals visually absent (a Blocked worker read as dead).
pub(crate) fn board_turn_done() {
    board_with(|bm| {
        board_remove(&bm.active, "turn");
        let mut i = 0;
        while i < bm.blocked.row_count() {
            let keep = bm
                .blocked
                .row_data(i)
                .map(|c| c.id.starts_with("batchappr"))
                .unwrap_or(false);
            if keep {
                i += 1;
            } else {
                bm.blocked.remove(i);
            }
        }
    });
    board_push_recent(
        "Turn complete".into(),
        String::new(),
        "DONE",
        board_color(148, 163, 184),
    );
}

/// palette (indexed by `idx`) when a council agent supplies no colour.
pub(crate) fn council_accent(hex: Option<&str>, idx: usize) -> slint::Color {
    const FALLBACK: [(u8, u8, u8); 6] = [
        (0x00, 0xd4, 0xff),
        (0xd7, 0x77, 0x57),
        (0xff, 0xc1, 0x07),
        (0x82, 0x7d, 0xbd),
        (0x4a, 0xde, 0x80),
        (0xf4, 0x72, 0xb6),
    ];
    if let Some(h) = hex {
        let h = h.trim_start_matches('#');
        if h.len() == 6 {
            if let Ok(n) = u32::from_str_radix(h, 16) {
                return slint::Color::from_rgb_u8((n >> 16) as u8, (n >> 8) as u8, n as u8);
            }
        }
    }
    let (r, g, b) = FALLBACK[idx % FALLBACK.len()];
    slint::Color::from_rgb_u8(r, g, b)
}

/// Mutate the council agent with the given id (delta append / done).
pub(crate) fn council_update(id: &str, f: impl FnOnce(&mut CouncilAgent)) {
    COUNCIL.with(|c| {
        if let Some(model) = c.borrow(UiThread::current()).as_ref() {
            for i in 0..model.row_count() {
                if let Some(mut a) = model.row_data(i) {
                    if a.id == id {
                        f(&mut a);
                        model.set_row_data(i, a);
                        return;
                    }
                }
            }
        }
    });
}
