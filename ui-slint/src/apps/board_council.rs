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
    pub(crate) static COUNCIL_ROUNDS: UiCell<Vec<CouncilRoundItem>> =
        const { UiCell::new(Vec::new()) };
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

// ── U6: Multi-Round Council History, Hydration & Human `butt-in` Steering ───

pub(crate) fn format_council_agent_meta(backend: Option<&str>, model: Option<&str>) -> String {
    match (
        backend.filter(|s| !s.is_empty()),
        model.filter(|s| !s.is_empty()),
    ) {
        (Some(b), Some(m)) => {
            let short_m = m.rsplit('/').next().unwrap_or(m);
            format!("{b} · {short_m}")
        }
        (Some(b), None) => b.to_string(),
        (None, Some(m)) => m.rsplit('/').next().unwrap_or(m).to_string(),
        (None, None) => String::new(),
    }
}

/// Snapshot the just-finished round (`prev_round`) from `COUNCIL` into `COUNCIL_ROUNDS`
/// before `Event::CouncilRoundStart` clears `COUNCIL` for the next round (`U6`).
pub(crate) fn snapshot_completed_council_round(ui: &AppWindow, prev_round: i32) {
    let ut = UiThread::current();
    let transcript = COUNCIL.with(|c| {
        c.borrow(ut)
            .as_ref()
            .map(|model| {
                (0..model.row_count())
                    .filter_map(|i| model.row_data(i))
                    .filter(|a| !a.text.is_empty())
                    .map(|a| format!("[{}]: {}", a.persona, a.text))
                    .collect::<Vec<_>>()
                    .join("\n\n")
            })
            .unwrap_or_default()
    });
    if transcript.is_empty() {
        return;
    }
    let conv_pct = (ui.get_council_convergence().clamp(0.0, 1.0) * 100.0).round() as i32;
    let agr = ui
        .global::<CouncilBridge>()
        .get_current_agreements()
        .to_string();
    COUNCIL_ROUNDS.with(|r| {
        let mut rounds = r.borrow_mut(ut);
        rounds.push(CouncilRoundItem {
            round: prev_round,
            convergence_pct: conv_pct,
            agreements: agr.into(),
            transcript: transcript.into(),
            expanded: false,
        });
        ui.global::<CouncilBridge>()
            .set_rounds(slint::ModelRc::from(Rc::new(slint::VecModel::from(
                rounds.clone(),
            ))));
    });
}

pub(crate) type CouncilRoundPlan = (i32, i32, String, String);

/// Pure parser turning `GET /api/council/{id}` `"events"` JSONL array into:
/// `(Vec<CouncilRoundPlan>, latest_conv, latest_agreements, latest_agent_texts)`.
pub(crate) fn parse_council_detail_rounds(
    events: &[serde_json::Value],
) -> (Vec<CouncilRoundPlan>, f32, String, HashMap<String, String>) {
    let mut max_round: i32 = 0;
    let mut by_round_texts: std::collections::BTreeMap<i32, Vec<(String, String)>> =
        std::collections::BTreeMap::new();
    let mut by_round_conv: HashMap<i32, (f32, String)> = HashMap::new();

    for ev in events {
        match ev["type"].as_str().unwrap_or("") {
            "round_start" => {
                if let Some(r) = ev["round"].as_i64() {
                    max_round = max_round.max(r as i32);
                }
            }
            "agent_done" => {
                let r = ev["round"].as_i64().unwrap_or(1) as i32;
                max_round = max_round.max(r);
                let ag = ev["agent"].as_str().unwrap_or("?").to_string();
                let txt = ev["text"].as_str().unwrap_or("").to_string();
                if !txt.is_empty() {
                    by_round_texts.entry(r).or_default().push((ag, txt));
                }
            }
            "round_done" => {
                let r = ev["round"].as_i64().unwrap_or(1) as i32;
                max_round = max_round.max(r);
                let conv = ev["convergence"].as_f64().unwrap_or(0.0) as f32;
                let agr = ev["agreements"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str())
                            .collect::<Vec<_>>()
                            .join(" · ")
                    })
                    .unwrap_or_default();
                by_round_conv.insert(r, (conv, agr));
            }
            _ => {}
        }
    }

    let mut prior_rounds = Vec::new();
    let mut latest_agent_texts = HashMap::new();
    for (r, entries) in &by_round_texts {
        if *r == max_round {
            for (ag, txt) in entries {
                latest_agent_texts.insert(ag.clone(), txt.clone());
            }
        } else {
            let (conv, agr) = by_round_conv
                .get(r)
                .cloned()
                .unwrap_or((0.0, String::new()));
            let pct = (conv.clamp(0.0, 1.0) * 100.0).round() as i32;
            let transcript = entries
                .iter()
                .map(|(ag, txt)| format!("[{ag}]: {txt}"))
                .collect::<Vec<_>>()
                .join("\n\n");
            prior_rounds.push((*r, pct, agr, transcript));
        }
    }
    let (latest_conv, latest_agr) = by_round_conv
        .get(&max_round)
        .cloned()
        .unwrap_or((0.0, String::new()));
    (prior_rounds, latest_conv, latest_agr, latest_agent_texts)
}

pub(crate) fn wire_council(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http = &shared.http;
    let base_url = &shared.http_base;

    // 1. Refresh `GET /api/council` history strip (auto-hydrating latest session if idle)
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        ui.global::<CouncilBridge>().on_refresh(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let doc = json_get(&client, format!("{base}/api/council")).await;
                let mut choices: Vec<(String, String, String)> = Vec::new();
                if let Some(arr) = doc.as_array() {
                    for r in arr.iter().rev().take(8) {
                        let id = r["id"].as_str().unwrap_or("").to_string();
                        if id.is_empty() {
                            continue;
                        }
                        let st = r["status"].as_str().unwrap_or("complete").to_string();
                        let topic_head = trunc_chars(r["topic"].as_str().unwrap_or(""), 18);
                        let label = if topic_head.is_empty() {
                            id.clone()
                        } else {
                            format!("{id} · {topic_head}")
                        };
                        choices.push((id, label, st));
                    }
                }
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        let cb = ui.global::<CouncilBridge>();
                        let first_id = choices.first().map(|c| c.0.clone()).unwrap_or_default();
                        let items: Vec<CouncilSessionChoice> = choices
                            .into_iter()
                            .map(|(id, label, status)| CouncilSessionChoice {
                                id: id.into(),
                                label: label.into(),
                                status: status.into(),
                            })
                            .collect();
                        cb.set_history(slint::ModelRc::from(Rc::new(slint::VecModel::from(items))));
                        if cb.get_active_id().is_empty() && !first_id.is_empty() {
                            cb.invoke_select_council(first_id.into());
                        }
                    }
                })
                .ok();
            });
        });
    }

    // 2. Select & hydrate `GET /api/council/{id}`
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        ui.global::<CouncilBridge>()
            .on_select_council(move |council_id| {
                let cid = council_id.trim().to_string();
                if cid.is_empty() {
                    return;
                }
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let doc = json_get(&client, format!("{base}/api/council/{cid}")).await;
                    if doc.get("error").is_some() || doc.is_null() {
                        return;
                    }
                    let topic = doc["topic"].as_str().unwrap_or("").to_string();
                    let status = doc["status"].as_str().unwrap_or("complete").to_string();
                    let rounds_n = doc["rounds"].as_u64().unwrap_or(0) as i32;
                    let synthesis = doc["synthesis"].as_str().unwrap_or("").to_string();
                    let empty_evs = Vec::new();
                    let evs = doc["events"].as_array().unwrap_or(&empty_evs);
                    let (prior_rounds, conv, agr, latest_texts) = parse_council_detail_rounds(evs);

                    let mut agent_rows: Vec<(
                        String,
                        String,
                        Option<String>,
                        String,
                        String,
                        bool,
                    )> = Vec::new();
                    if let Some(ags) = doc["agents"].as_array() {
                        for a in ags {
                            let id = a["id"].as_str().unwrap_or("").to_string();
                            let persona = a["persona"].as_str().unwrap_or("");
                            let disp = if persona.is_empty() {
                                id.clone()
                            } else {
                                persona.to_string()
                            };
                            let meta = format_council_agent_meta(
                                a["backend"].as_str(),
                                a["model"].as_str(),
                            );
                            let col = a["color"].as_str().map(str::to_string);
                            let txt = latest_texts.get(&id).cloned().unwrap_or_default();
                            let done = status != "running" || !txt.is_empty();
                            agent_rows.push((id, disp, col, meta, txt, done));
                        }
                    }

                    slint::invoke_from_event_loop(move || {
                        let ut = UiThread::current();
                        if let Some(ui) = uw2.upgrade() {
                            let agents: Vec<CouncilAgent> = agent_rows
                                .into_iter()
                                .enumerate()
                                .map(|(i, (id, persona, col, meta, text, done))| CouncilAgent {
                                    id: id.into(),
                                    persona: persona.into(),
                                    accent: council_accent(col.as_deref(), i),
                                    text: text.into(),
                                    done,
                                    meta: meta.into(),
                                })
                                .collect();
                            COUNCIL.with(|c| {
                                if let Some(m) = c.borrow(ut).as_ref() {
                                    m.set_vec(agents);
                                }
                            });
                            let r_items: Vec<CouncilRoundItem> = prior_rounds
                                .into_iter()
                                .map(|(round, pct, agreements, transcript)| CouncilRoundItem {
                                    round,
                                    convergence_pct: pct,
                                    agreements: agreements.into(),
                                    transcript: transcript.into(),
                                    expanded: false,
                                })
                                .collect();
                            COUNCIL_ROUNDS.with(|r| *r.borrow_mut(ut) = r_items.clone());

                            let cb = ui.global::<CouncilBridge>();
                            cb.set_active_id(cid.into());
                            cb.set_current_agreements(agr.into());
                            cb.set_rounds(slint::ModelRc::from(Rc::new(slint::VecModel::from(
                                r_items,
                            ))));

                            let running = status == "running";
                            ui.set_council_topic(topic.into());
                            ui.set_council_active(running);
                            ui.set_council_status(status.into());
                            ui.set_council_round(rounds_n);
                            ui.set_council_convergence(conv);
                            ui.set_council_synthesis(synthesis.into());
                        }
                    })
                    .ok();
                });
            });
    }

    // 3. Toggle prior-round accordion
    {
        let uw = ui.as_weak();
        ui.global::<CouncilBridge>().on_toggle_round(move |idx| {
            let i = idx.max(0) as usize;
            let ut = UiThread::current();
            COUNCIL_ROUNDS.with(|r| {
                let mut rounds = r.borrow_mut(ut);
                if let Some(item) = rounds.get_mut(i) {
                    item.expanded = !item.expanded;
                }
                if let Some(ui) = uw.upgrade() {
                    ui.global::<CouncilBridge>()
                        .set_rounds(slint::ModelRc::from(Rc::new(slint::VecModel::from(
                            rounds.clone(),
                        ))));
                }
            });
        });
    }

    // 4. Human `butt-in` steering (`POST /api/council/{id}/butt-in`)
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        ui.global::<CouncilBridge>()
            .on_send_butt_in(move |message| {
                let msg = message.trim().to_string();
                let Some(ui) = uw.upgrade() else { return };
                let cid = ui.global::<CouncilBridge>().get_active_id().to_string();
                if cid.is_empty() || msg.is_empty() {
                    return;
                }
                let client = Arc::clone(&client);
                let base = base.clone();
                rt_h.spawn(async move {
                    let res = post_json_checked(
                        &client,
                        format!("{base}/api/council/{cid}/butt-in"),
                        serde_json::json!({ "message": msg }),
                    )
                    .await;
                    slint::invoke_from_event_loop(move || match res {
                        Ok(_) => {
                            notify(ToastKind::Success, "⚡ Injected steering into live Council")
                        }
                        Err(e) => notify(ToastKind::Error, format!("Council steer failed: {e}")),
                    })
                    .ok();
                });
            });
    }
}
