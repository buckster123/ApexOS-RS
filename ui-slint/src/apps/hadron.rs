//! Native `HadronView` (`⚛`, `U7`, `AppKind::Hadron`, ordinal `22`, slug `"hadron"`):
//! Pure-Slint KMS-safe 4-Ring Synchrotron (`Linac -> PS -> SPS -> LHC`),
//! counter-rotating `Matter ↻` & `Antimatter ↺` isotope pips (`H`/`He`/`C`/`Ne`/`Ar`),
//! `TT10` Multi-Crate Wavefront bar, Particle Bunch Table, `VSM S3` Homeostat
//! sparkline, `D24` Micro-JEPA/Layer-5 cognitive lift, Live Flight Feed,
//! `RunDossier` drawer, `P6` Beam Dump / `S4` Pivot, and `:7520` 3D Observatory launcher.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;

use crate::*;

/// Width and height (logical px) of `ring-stage` in `hadron_view.slint`
/// (`VerticalLayout { width: 280px; padding: 10px; }` -> `260.0 × 224.0`).
/// Normalizing X and Y by each dimension separately places pips directly on the
/// exact circular ring perimeters (`r = 27, 50, 73, 96` px).
pub(crate) const HADRON_STAGE_W_PX: f32 = 260.0;
pub(crate) const HADRON_STAGE_H_PX: f32 = 224.0;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HadronPipPlan {
    pub(crate) x_norm: f32,
    pub(crate) y_norm: f32,
    pub(crate) label: String,
    pub(crate) polarity: String,
    pub(crate) coulomb: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct HadronParticlePlan {
    pub(crate) id: String,
    pub(crate) module: String,
    pub(crate) polarity: String,
    pub(crate) ring: String,
    pub(crate) octant: String,
    pub(crate) isotope: String,
    pub(crate) coulomb: bool,
    pub(crate) k: f32,
    pub(crate) f: f32,
    pub(crate) l: f32,
    pub(crate) c: f32,
    pub(crate) composite: f32,
    pub(crate) loc: i32,
    pub(crate) diagnostic: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ParsedHadronSnapshot {
    pub(crate) run_id: String,
    pub(crate) task_title: String,
    pub(crate) phase: String,
    pub(crate) current_ring: String,
    pub(crate) target_ring: String,
    pub(crate) reaction_line: String,
    pub(crate) tokens_line: String,
    pub(crate) collision_line: String,
    pub(crate) wavefront_line: String,
    pub(crate) s3_line: String,
    pub(crate) cognitive_line: String,
    pub(crate) s3_sparkline: Vec<f32>,
    pub(crate) pips: Vec<HadronPipPlan>,
    pub(crate) particles: Vec<HadronParticlePlan>,
    pub(crate) feed: Vec<(String, bool, String)>,
}

/// Map `Hadron-RS` ring identifier to its exact concentric ring radius in `hadron_view.slint`.
pub(crate) fn hadron_ring_radius_px(ring: &str) -> f32 {
    match ring.trim().to_ascii_lowercase().as_str() {
        "linac" => 27.0,
        "ps" => 50.0,
        "sps" => 73.0,
        "lhc" => 96.0,
        _ => 27.0,
    }
}

/// Map `Hadron-RS` `ElementTier` (or LOC fallback) to periodic isotope glyph (`H`, `He`, `C`, `Ne`, `Ar`).
pub(crate) fn hadron_isotope_label(element_tier: Option<&str>, loc: usize) -> &'static str {
    if let Some(t) = element_tier {
        match t.trim().to_ascii_lowercase().as_str() {
            "h" | "hydrogen" => return "H",
            "he" | "helium" => return "He",
            "c" | "carbon" => return "C",
            "ne" | "neon" => return "Ne",
            "ar" | "argon" => return "Ar",
            _ => {}
        }
    }
    match loc {
        0..=160 => "H",
        161..=380 => "He",
        381..=700 => "C",
        701..=1000 => "Ne",
        _ => "Ar",
    }
}

fn hadron_octant_index(octant: &str) -> u32 {
    let lower = octant.trim().to_ascii_lowercase();
    match lower.as_str() {
        "p1" | "1" | "injection" | "inject" => 0,
        "p2" | "2" | "rf_cavity" | "rf" | "accelerate" => 1,
        "p3" | "3" | "collimator" | "clean" => 2,
        "p4" | "4" | "focus_quad" | "focus" => 3,
        "p5" | "5" | "ip1_atlas" | "ip5_cms" | "atlas" | "cms" | "collision" | "collide" => 4,
        "p6" | "6" | "beam_dump" | "dump" => 5,
        "p7" | "7" | "chromatic" | "audit" => 6,
        "p8" | "8" | "extraction" | "extract" => 7,
        _ => {
            if let Some(d) = lower.chars().find(|c| ('1'..='8').contains(c)) {
                (d as u32).saturating_sub('1' as u32)
            } else {
                0
            }
        }
    }
}

/// Project a particle `(ring, polarity, octant, orbit, slot)` onto normalized `(x_norm, y_norm)`
/// coordinates in `0.0..=1.0`, counter-rotating `matter` (`↻` clockwise) against
/// `antimatter` (`↺` counter-clockwise).
pub(crate) fn project_synchrotron_pip(
    ring: &str,
    polarity: &str,
    octant: &str,
    orbit: u32,
    slot_in_bunch: usize,
) -> (f32, f32) {
    let r_px = hadron_ring_radius_px(ring);
    let oct_idx = hadron_octant_index(octant);
    let oct_rad = std::f32::consts::TAU / 8.0;
    let slot_spread = (slot_in_bunch as f32) * 0.24;
    let step = (oct_idx as f32 + (orbit as f32) * 1.25) * oct_rad + slot_spread;

    let pol = polarity.trim().to_ascii_lowercase();
    let theta = match pol.as_str() {
        "antimatter" => -std::f32::consts::FRAC_PI_2 - step,
        "matter" => -std::f32::consts::FRAC_PI_2 + step,
        _ => -std::f32::consts::FRAC_PI_2 + slot_spread,
    };

    let x_norm = (0.5 + (r_px / HADRON_STAGE_W_PX) * theta.cos()).clamp(0.06, 0.94);
    let y_norm = (0.5 + (r_px / HADRON_STAGE_H_PX) * theta.sin()).clamp(0.06, 0.94);
    (x_norm, y_norm)
}

fn normalize_hadron_phase(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "extracted" | "done" | "complete" => "extracted",
        "beam_dumped" | "beamdumped" | "aborted" | "failed" => "beam_dumped",
        "circulating" | "running" | "active" => "circulating",
        _ => "waiting",
    }
}

fn normalize_hadron_ring(raw: &str, fallback: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "linac" => "linac".into(),
        "ps" => "ps".into(),
        "sps" => "sps".into(),
        "lhc" => "lhc".into(),
        _ => fallback.into(),
    }
}

/// Pure `Send` parser for `/api/hadron/poll` (`hadron_poll` + `state.json` disk fallback).
pub(crate) fn parse_hadron_poll_snapshot(doc: &Value) -> ParsedHadronSnapshot {
    let run_id = doc["run_id"]
        .as_str()
        .or_else(|| doc["bunch_id"].as_str())
        .unwrap_or("")
        .to_string();
    let task_raw = doc["task"].as_str().unwrap_or("").trim();
    let task_title = if task_raw.is_empty() {
        if run_id.is_empty() {
            "Waiting for beam injection…".to_string()
        } else {
            format!("Run {}", trunc_chars(&run_id, 12))
        }
    } else {
        trunc_chars(task_raw, 96)
    };

    let raw_phase = doc["phase"]
        .as_str()
        .or_else(|| doc["status"].as_str())
        .unwrap_or("waiting");
    let phase = normalize_hadron_phase(raw_phase).to_string();
    let current_ring = normalize_hadron_ring(doc["current_ring"].as_str().unwrap_or(""), "linac");
    let target_ring = normalize_hadron_ring(doc["target_ring"].as_str().unwrap_or(""), "lhc");

    let orbits = doc["total_orbits"].as_u64().unwrap_or(0);
    let coulomb = doc["coulomb_ignitions"].as_u64().unwrap_or(0);
    let reaction = doc["reaction"].as_str().unwrap_or("").trim();
    let reaction_line = if !reaction.is_empty() {
        if coulomb > 0 {
            format!("{reaction} · {orbits} orbit(s) · {coulomb}↯ Coulomb")
        } else {
            format!("{reaction} · {orbits} orbit(s)")
        }
    } else if orbits > 0 || coulomb > 0 {
        format!("{orbits} orbit(s) · {coulomb}↯ Coulomb")
    } else {
        String::new()
    };

    let total_tok = doc["total_tokens"].as_u64().unwrap_or(0);
    let cloud_tok = doc["cloud_tokens"].as_u64().unwrap_or(0);
    let local_tok = doc["local_tokens"].as_u64().unwrap_or(0);
    let tokens_line = if total_tok > 0 || cloud_tok > 0 || local_tok > 0 {
        if cloud_tok > 0 || local_tok > 0 {
            format!("Tokens: {total_tok} (cloud {cloud_tok} · local {local_tok})")
        } else {
            format!("Tokens: {total_tok}")
        }
    } else {
        String::new()
    };

    let es = &doc["energy_summary"];
    let collision_line = if es.is_object() {
        let passed_opt = es["last_collision_passed"].as_bool();
        let p_tests = es["collision_passed_tests"].as_u64().unwrap_or(0);
        let t_tests = es["collision_total_tests"].as_u64().unwrap_or(0);
        let min_comp = es["min_composite"].as_f64().unwrap_or(0.0);
        match (passed_opt, t_tests > 0) {
            (Some(true), true) => format!(
                "Collision ✓ {p_tests}/{t_tests} blind Antimatter tests · floor {:.0}%",
                min_comp * 100.0
            ),
            (Some(false), true) => format!(
                "Collision ✗ {p_tests}/{t_tests} blind Antimatter tests · floor {:.0}%",
                min_comp * 100.0
            ),
            (_, true) => format!("Collision {p_tests}/{t_tests} tests"),
            _ if min_comp > 0.0 => format!("Bunch floor composite: {:.0}%", min_comp * 100.0),
            _ => String::new(),
        }
    } else {
        String::new()
    };

    let wavefront_line = if let Some(wfs) = doc["wavefronts"].as_array().filter(|a| !a.is_empty()) {
        let idx = doc["active_wavefront_idx"].as_u64().unwrap_or(0) as usize;
        let bt = doc["cross_crate_backtracks"].as_u64().unwrap_or(0);
        let active_names = wfs
            .get(idx)
            .and_then(|v| {
                v.as_array().map(|arr| {
                    arr.iter()
                        .filter_map(|x| x.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                })
            })
            .or_else(|| wfs.get(idx).and_then(|v| v.as_str()).map(str::to_string))
            .unwrap_or_default();
        if active_names.is_empty() {
            format!(
                "TT10 Wavefront {}/{} · backtracks {bt}",
                (idx + 1).min(wfs.len()),
                wfs.len()
            )
        } else {
            format!(
                "TT10 Wavefront {}/{}: {active_names} · backtracks {bt}",
                (idx + 1).min(wfs.len()),
                wfs.len()
            )
        }
    } else {
        String::new()
    };

    let s3 = &doc["s3_homeostat"];
    let s3_line = if s3.is_object() {
        let u = s3["u"].as_f64().unwrap_or(0.0);
        let ema = s3["ema_failure"].as_f64().unwrap_or(0.0);
        let permits = s3["permits"].as_u64().unwrap_or(0);
        let max_p = s3["max_permits"].as_u64().unwrap_or(0);
        let cap = s3["diff_cap"].as_u64().unwrap_or(0);
        if max_p > 0 || cap > 0 || u > 0.0 || ema > 0.0 {
            format!("VSM S3: u={u:.2} · EMA={ema:.2} · permits {permits}/{max_p} · diff≤{cap}")
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let spark_src = doc["s3_ema_sparkline"]
        .as_array()
        .or_else(|| s3["s3_ema_sparkline"].as_array());
    let s3_sparkline: Vec<f32> = spark_src
        .map(|arr| {
            let len = arr.len();
            let skip = len.saturating_sub(32);
            arr.iter()
                .skip(skip)
                .filter_map(|v| v.as_f64())
                .map(|x| (x as f32).clamp(0.0, 1.0))
                .collect()
        })
        .unwrap_or_default();

    let cog = &doc["cognitive"];
    let cognitive_line = if cog.is_object() {
        let jepa = cog["jepa_steps"].as_u64().unwrap_or(0);
        let gamma = cog["jepa_maturity_gamma"].as_f64().unwrap_or(0.0);
        let z = cog["peak_surprise_z"].as_f64().unwrap_or(0.0);
        let it = cog["l5_it_tokens"].as_u64().unwrap_or(0);
        let pt = cog["l5_pt_tokens"].as_u64().unwrap_or(0);
        let sch_m = cog["schemas_matched"].as_u64().unwrap_or(0);
        let sch_n = cog["schemas_minted"].as_u64().unwrap_or(0);
        let dreams = cog["micro_dreams"].as_u64().unwrap_or(0);
        if jepa > 0 || it > 0 || pt > 0 || sch_m > 0 || sch_n > 0 || dreams > 0 {
            format!(
                "D24 JEPA γ={gamma:.2} ({jepa} steps, z={z:.1}) · L5 IT/PT {it}/{pt} · Schemas {sch_m}/+{sch_n} · Dreams {dreams}"
            )
        } else {
            String::new()
        }
    } else {
        String::new()
    };

    let mut pips = Vec::new();
    let mut particles = Vec::new();
    if let Some(parr) = doc["particles"].as_array() {
        let mut matter_slot = 0usize;
        let mut antimatter_slot = 0usize;
        let mut neutral_slot = 0usize;

        for p in parr {
            if p["fissioned"].as_bool() == Some(true) {
                continue;
            }
            let id = p["id"].as_str().unwrap_or("").to_string();
            let module = p["module_name"]
                .as_str()
                .or_else(|| p["module"].as_str())
                .unwrap_or("root")
                .to_string();
            let pkg = p["package_name"].as_str().unwrap_or("").trim();
            let mod_display = if !pkg.is_empty() && pkg != module {
                format!("{pkg}::{module}")
            } else {
                module
            };
            let polarity = p["polarity"]
                .as_str()
                .unwrap_or("matter")
                .to_ascii_lowercase();
            let ring = normalize_hadron_ring(p["ring"].as_str().unwrap_or(""), &current_ring);
            let octant = p["octant"]
                .as_str()
                .or_else(|| p["station_badge"].as_str())
                .unwrap_or("P1")
                .to_string();
            let loc = p["loc"].as_u64().unwrap_or(0) as usize;
            let isotope = hadron_isotope_label(p["element_tier"].as_str(), loc).to_string();
            let coulomb_active = p["coulomb_active"].as_bool().unwrap_or(false);
            let orbit = p["orbit"].as_u64().unwrap_or(orbits) as u32;

            let en = &p["energy"];
            let k = en["kinetic"].as_f64().unwrap_or(0.0) as f32;
            let f = en["focus"].as_f64().unwrap_or(0.0) as f32;
            let l = en["luminosity"].as_f64().unwrap_or(0.0) as f32;
            let c = en["coherence"].as_f64().unwrap_or(0.0) as f32;
            let composite = p["composite"]
                .as_f64()
                .map(|v| v as f32)
                .unwrap_or_else(|| (k + f + l + c) * 0.25);
            let diagnostic = p["last_diagnostic"]
                .as_str()
                .map(|s| trunc_chars(s.trim(), 110))
                .unwrap_or_default();

            if p["apoptosed"].as_bool() != Some(true) && pips.len() < 32 {
                let slot = match polarity.as_str() {
                    "antimatter" => {
                        let s = antimatter_slot;
                        antimatter_slot += 1;
                        s
                    }
                    "matter" => {
                        let s = matter_slot;
                        matter_slot += 1;
                        s
                    }
                    _ => {
                        let s = neutral_slot;
                        neutral_slot += 1;
                        s
                    }
                };
                let (x_norm, y_norm) =
                    project_synchrotron_pip(&ring, &polarity, &octant, orbit, slot);
                pips.push(HadronPipPlan {
                    x_norm,
                    y_norm,
                    label: isotope.clone(),
                    polarity: polarity.clone(),
                    coulomb: coulomb_active,
                });
            }

            if particles.len() < 48 {
                particles.push(HadronParticlePlan {
                    id,
                    module: mod_display,
                    polarity,
                    ring,
                    octant,
                    isotope,
                    coulomb: coulomb_active,
                    k,
                    f,
                    l,
                    c,
                    composite,
                    loc: loc as i32,
                    diagnostic,
                });
            }
        }
    }

    let mut feed = Vec::new();
    if let Some(farr) = doc["feed"].as_array() {
        let skip = farr.len().saturating_sub(32);
        for item in farr.iter().skip(skip) {
            let tag = item["tag"].as_str().unwrap_or("BEAM").to_string();
            let ok = item["ok"].as_bool().unwrap_or(true);
            let summary = trunc_chars(item["summary"].as_str().unwrap_or(""), 140);
            if !summary.is_empty() {
                feed.push((tag, ok, summary));
            }
        }
    }

    ParsedHadronSnapshot {
        run_id,
        task_title,
        phase,
        current_ring,
        target_ring,
        reaction_line,
        tokens_line,
        collision_line,
        wavefront_line,
        s3_line,
        cognitive_line,
        s3_sparkline,
        pips,
        particles,
        feed,
    }
}

/// Parse `/api/hadron/runs` into `(id, short_label, status)` pills.
pub(crate) fn parse_hadron_run_choices(doc: &Value) -> Vec<(String, String, String)> {
    let Some(arr) = doc["runs"].as_array() else {
        return Vec::new();
    };
    arr.iter()
        .take(8)
        .filter_map(|r| {
            let id = r["run_id"]
                .as_str()
                .or_else(|| r["bunch_id"].as_str())?
                .trim();
            if id.is_empty() {
                return None;
            }
            let short_id = trunc_chars(id, 8);
            let ring = r["current_ring"]
                .as_str()
                .or_else(|| r["ring"].as_str())
                .unwrap_or("lhc");
            let status = normalize_hadron_phase(
                r["status"]
                    .as_str()
                    .or_else(|| r["phase"].as_str())
                    .unwrap_or("waiting"),
            );
            Some((
                id.to_string(),
                format!("{short_id} · {ring}"),
                status.to_string(),
            ))
        })
        .collect()
}

/// Detect a `hadron_*` MCP `Event::ToolResult` for WS follow-along auto-reveal (`U7`).
pub(crate) fn hadron_follow_along_run_id(
    tool_name: &str,
    content: &Value,
) -> Option<Option<String>> {
    let is_hadron_tool = tool_name.starts_with("hadron_");
    let parsed_obj: Option<Value> = if content.is_object() {
        Some(content.clone())
    } else if let Some(s) = content.as_str() {
        serde_json::from_str::<Value>(s).ok()
    } else {
        None
    };

    let run_id = parsed_obj.as_ref().and_then(|v| {
        v["run_id"]
            .as_str()
            .or_else(|| v["bunch_id"].as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    });

    let shape_match = parsed_obj.as_ref().is_some_and(|v| {
        v.get("s3_homeostat").is_some()
            || (v.get("bunch_id").is_some() && v.get("current_ring").is_some())
    });

    if is_hadron_tool || shape_match {
        Some(run_id)
    } else {
        None
    }
}

pub(crate) fn apply_hadron_follow_along(ui: &AppWindow, run_id: Option<String>) {
    WINDOWS.with(|w| {
        if let Some(model) = w.borrow(UiThread::current()).as_ref() {
            if wm_index_by_kind(model, AppKind::Hadron).is_none() {
                agent_open_window(ui, model, AppKind::Hadron, false);
            }
        }
    });
    let hb = ui.global::<HadronBridge>();
    if let Some(rid) = run_id {
        hb.invoke_select_run(rid.into());
    } else {
        hb.invoke_refresh();
    }
}

fn apply_parsed_hadron_snapshot(ui: &AppWindow, snap: ParsedHadronSnapshot) {
    let hb = ui.global::<HadronBridge>();
    if !snap.run_id.is_empty() {
        hb.set_active_run_id(snap.run_id.into());
    }
    hb.set_task_title(snap.task_title.into());
    hb.set_phase(snap.phase.into());
    hb.set_current_ring(snap.current_ring.into());
    hb.set_target_ring(snap.target_ring.into());
    hb.set_reaction_line(snap.reaction_line.into());
    hb.set_tokens_line(snap.tokens_line.into());
    hb.set_collision_line(snap.collision_line.into());
    hb.set_wavefront_line(snap.wavefront_line.into());
    hb.set_s3_line(snap.s3_line.into());
    hb.set_cognitive_line(snap.cognitive_line.into());

    hb.set_s3_sparkline(slint::ModelRc::from(Rc::new(slint::VecModel::from(
        snap.s3_sparkline,
    ))));

    let pip_items: Vec<HadronPipItem> = snap
        .pips
        .into_iter()
        .map(|p| HadronPipItem {
            x_norm: p.x_norm,
            y_norm: p.y_norm,
            label: p.label.into(),
            polarity: p.polarity.into(),
            coulomb: p.coulomb,
        })
        .collect();
    hb.set_pips(slint::ModelRc::from(Rc::new(slint::VecModel::from(
        pip_items,
    ))));

    let part_items: Vec<HadronParticleItem> = snap
        .particles
        .into_iter()
        .map(|p| HadronParticleItem {
            id: p.id.into(),
            module: p.module.into(),
            polarity: p.polarity.into(),
            ring: p.ring.into(),
            octant: p.octant.into(),
            isotope: p.isotope.into(),
            coulomb: p.coulomb,
            k: p.k,
            f: p.f,
            l: p.l,
            c: p.c,
            composite: p.composite,
            loc: p.loc,
            diagnostic: p.diagnostic.into(),
        })
        .collect();
    hb.set_particles(slint::ModelRc::from(Rc::new(slint::VecModel::from(
        part_items,
    ))));

    let feed_items: Vec<HadronFeedItem> = snap
        .feed
        .into_iter()
        .map(|(tag, ok, summary)| HadronFeedItem {
            tag: tag.into(),
            ok,
            summary: summary.into(),
        })
        .collect();
    hb.set_feed(slint::ModelRc::from(Rc::new(slint::VecModel::from(
        feed_items,
    ))));
}

async fn fetch_and_apply_hadron_poll(
    client: Arc<reqwest::Client>,
    base: String,
    run_id: String,
    uw: slint::Weak<AppWindow>,
) {
    let url = if run_id.trim().is_empty() {
        format!("{base}/api/hadron/poll")
    } else {
        format!(
            "{base}/api/hadron/poll?run_id={}",
            percent_encode_component(run_id.trim())
        )
    };
    let Ok(resp) = client
        .get(url)
        .timeout(std::time::Duration::from_secs(7))
        .send()
        .await
    else {
        return;
    };
    let Ok(doc) = resp.json::<Value>().await else {
        return;
    };
    if doc["ok"].as_bool() != Some(true) {
        return;
    }
    let parsed = parse_hadron_poll_snapshot(&doc);
    slint::invoke_from_event_loop(move || {
        if let Some(ui) = uw.upgrade() {
            apply_parsed_hadron_snapshot(&ui, parsed);
        }
    })
    .ok();
}

pub(crate) fn wire_hadron(ui: &AppWindow, shared: &SharedCtx) {
    let host = web_host(&shared.http_base);
    ui.global::<HadronBridge>()
        .set_viz_url(format!("http://{host}:7520").into());

    // 1. Refresh reach + runs + active poll snapshot
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        ui.global::<HadronBridge>().on_refresh(move || {
            let Some(ui_now) = uw.upgrade() else { return };
            let current_active = ui_now
                .global::<HadronBridge>()
                .get_active_run_id()
                .to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let (reach_res, runs_res) = tokio::join!(
                    client
                        .get(format!("{base}/api/hadron/reach"))
                        .timeout(std::time::Duration::from_secs(5))
                        .send(),
                    client
                        .get(format!("{base}/api/hadron/runs"))
                        .timeout(std::time::Duration::from_secs(6))
                        .send(),
                );
                let reach_doc = match reach_res {
                    Ok(r) => r.json::<Value>().await.unwrap_or(Value::Null),
                    Err(_) => Value::Null,
                };
                let runs_doc = match runs_res {
                    Ok(r) => r.json::<Value>().await.unwrap_or(Value::Null),
                    Err(_) => Value::Null,
                };

                let installed = reach_doc["installed"].as_bool().unwrap_or(false);
                let plugin_live = reach_doc["plugin_live"].as_bool().unwrap_or(false)
                    || runs_doc["plugin_live"].as_bool().unwrap_or(false);
                let viz_online = reach_doc["viz_online"].as_bool().unwrap_or(false);
                let choices = parse_hadron_run_choices(&runs_doc);
                let target_run = if !current_active.is_empty() {
                    current_active
                } else {
                    choices
                        .first()
                        .map(|(id, _, _)| id.clone())
                        .unwrap_or_default()
                };

                let uw_ui = uw2.clone();
                let target_for_ui = target_run.clone();
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw_ui.upgrade() {
                        let hb = ui.global::<HadronBridge>();
                        hb.set_installed(installed);
                        hb.set_plugin_live(plugin_live);
                        hb.set_viz_online(viz_online);
                        let rows: Vec<HadronRunChoice> = choices
                            .into_iter()
                            .map(|(id, label, status)| HadronRunChoice {
                                id: id.into(),
                                label: label.into(),
                                status: status.into(),
                            })
                            .collect();
                        hb.set_runs(slint::ModelRc::from(Rc::new(slint::VecModel::from(rows))));
                        if !target_for_ui.is_empty() {
                            hb.set_active_run_id(target_for_ui.into());
                        }
                    }
                })
                .ok();

                if !target_run.is_empty() {
                    fetch_and_apply_hadron_poll(client, base, target_run, uw2).await;
                }
            });
        });
    }

    // 2. Select run pill
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        ui.global::<HadronBridge>().on_select_run(move |rid| {
            let rid_str = rid.trim().to_string();
            if rid_str.is_empty() {
                return;
            }
            if let Some(ui_now) = uw.upgrade() {
                let hb = ui_now.global::<HadronBridge>();
                hb.set_active_run_id(rid_str.clone().into());
                hb.set_dossier_open(false);
            }
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                fetch_and_apply_hadron_poll(client, base, rid_str, uw2).await;
            });
        });
    }

    // 3. Inject new coding task into Linac / target ring
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        ui.global::<HadronBridge>()
            .on_start_run(move |task, target_ring| {
                let task_s = task.trim().to_string();
                if task_s.is_empty() {
                    return;
                }
                let ring_s = target_ring.trim().to_string();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let payload = serde_json::json!({
                        "task": task_s,
                        "target_ring": if ring_s.is_empty() { "lhc" } else { &ring_s },
                    });
                    match post_json_checked(&client, format!("{base}/api/hadron/start"), payload)
                        .await
                    {
                        Ok(doc) => {
                            let new_rid = doc["run_id"]
                                .as_str()
                                .or_else(|| doc["bunch_id"].as_str())
                                .unwrap_or("")
                                .to_string();
                            slint::invoke_from_event_loop(move || {
                                notify(ToastKind::Success, "⚛ Beam injected into Hadron Linac");
                                if let Some(ui) = uw2.upgrade() {
                                    let hb = ui.global::<HadronBridge>();
                                    if !new_rid.is_empty() {
                                        hb.set_active_run_id(new_rid.into());
                                    }
                                    hb.set_phase("circulating".into());
                                    hb.invoke_refresh();
                                }
                            })
                            .ok();
                        }
                        Err(err) => {
                            slint::invoke_from_event_loop(move || {
                                notify(ToastKind::Error, format!("Hadron start failed: {err}"));
                            })
                            .ok();
                        }
                    }
                });
            });
    }

    // 4. System-5 Intervention (`P6` Beam Dump Abort / `S4` Pivot)
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        ui.global::<HadronBridge>().on_intervene(move |action| {
            let Some(ui_now) = uw.upgrade() else { return };
            let rid = ui_now
                .global::<HadronBridge>()
                .get_active_run_id()
                .trim()
                .to_string();
            if rid.is_empty() {
                return;
            }
            let act_s = action.trim().to_string();
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let payload = serde_json::json!({
                    "run_id": rid,
                    "action": act_s,
                });
                match post_json_checked(&client, format!("{base}/api/hadron/intervene"), payload)
                    .await
                {
                    Ok(_) => {
                        let label = if act_s == "abort" {
                            "☢ P6 Beam Dump executed"
                        } else {
                            "⚖ S4 Homeostat Pivot signaled"
                        };
                        slint::invoke_from_event_loop(move || {
                            notify(ToastKind::Warn, label);
                            if let Some(ui) = uw2.upgrade() {
                                ui.global::<HadronBridge>().invoke_refresh();
                            }
                        })
                        .ok();
                    }
                    Err(e) => {
                        slint::invoke_from_event_loop(move || {
                            notify(ToastKind::Error, format!("Intervention failed: {e}"));
                        })
                        .ok();
                    }
                }
            });
        });
    }

    // 5. Open / Close deterministic `RunDossier` Markdown drawer
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        ui.global::<HadronBridge>().on_open_dossier(move || {
            let Some(ui_now) = uw.upgrade() else { return };
            let rid = ui_now
                .global::<HadronBridge>()
                .get_active_run_id()
                .trim()
                .to_string();
            ui_now.global::<HadronBridge>().set_dossier_open(true);
            ui_now
                .global::<HadronBridge>()
                .set_dossier_markdown("Loading deterministic RunDossier…".into());
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let url = if rid.is_empty() {
                    format!("{base}/api/hadron/dossier")
                } else {
                    format!(
                        "{base}/api/hadron/dossier?run_id={}",
                        percent_encode_component(&rid)
                    )
                };
                let md = match client
                    .get(url)
                    .timeout(std::time::Duration::from_secs(8))
                    .send()
                    .await
                {
                    Ok(r) => match r.json::<Value>().await {
                        Ok(doc) if doc["ok"].as_bool() == Some(true) => doc["markdown"]
                            .as_str()
                            .map(str::to_string)
                            .unwrap_or_else(|| {
                                serde_json::to_string_pretty(&doc["dossier"]).unwrap_or_default()
                            }),
                        Ok(doc) => format!(
                            "RunDossier unavailable: {}",
                            doc["error"].as_str().unwrap_or("no dossier recorded yet")
                        ),
                        Err(e) => format!("RunDossier parse error: {e}"),
                    },
                    Err(e) => format!("RunDossier request failed: {e}"),
                };
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        ui.global::<HadronBridge>().set_dossier_markdown(md.into());
                    }
                })
                .ok();
            });
        });
    }
    {
        let uw = ui.as_weak();
        ui.global::<HadronBridge>().on_close_dossier(move || {
            if let Some(ui) = uw.upgrade() {
                ui.global::<HadronBridge>().set_dossier_open(false);
            }
        });
    }

    // 6. Launch `:7520` 3D GPU Synchrotron Observatory (`H-21` token-scrubbed)
    {
        let uw = ui.as_weak();
        ui.global::<HadronBridge>().on_open_viz_browser(move || {
            let Some(ui) = uw.upgrade() else { return };
            let url = ui.global::<HadronBridge>().get_viz_url().to_string();
            let is_desktop = std::env::var_os("DISPLAY").is_some()
                || std::env::var_os("WAYLAND_DISPLAY").is_some();
            if is_desktop {
                let mut cmd = std::process::Command::new("xdg-open");
                cmd.env_remove("AGENTD_TOKEN")
                    .env_remove("CEREBRO_API_TOKEN")
                    .env_remove("IMAGINARIUM_TOKEN")
                    .arg(&url)
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                let _ = cmd.spawn();
            }
            notify(ToastKind::Info, format!("🌐 Hadron 3D Collider: {url}"));
        });
    }

    // 7. Visibility-gated 1.5s circulating flight poller (zero idle CPU/IO when closed)
    {
        let rt_h = shared.rt.clone();
        let client = Arc::clone(&shared.http);
        let base = shared.http_base.clone();
        let uw = ui.as_weak();
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(1500),
            move || {
                let Some(ui) = uw.upgrade() else { return };
                if !app_kind_is_visible(&ui, AppKind::Hadron) {
                    return;
                }
                let hb = ui.global::<HadronBridge>();
                if hb.get_phase().as_str() != "circulating" {
                    return;
                }
                let rid = hb.get_active_run_id().trim().to_string();
                if rid.is_empty() {
                    return;
                }
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    fetch_and_apply_hadron_poll(client, base, rid, uw2).await;
                });
            },
        );
        std::mem::forget(timer);
    }
}
