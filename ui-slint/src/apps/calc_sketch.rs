//! Calculator (`🧮`) state machine and bidirectional Sketchpad (`🎨`) canvas.

use std::rc::Rc;
use std::sync::Arc;

use serde_json::Value;
use slint::Model;

use crate::*;

thread_local! {
    pub(crate) static SKETCH_STROKES: UiCell<Option<Rc<slint::VecModel<SketchStroke>>>> =
        const { UiCell::new(None) };
    pub(crate) static SKETCH_DATA: UiCell<Vec<StrokeData>> = const { UiCell::new(Vec::new()) };
    pub(crate) static SKETCH_COLOR: UiScalar<i32> = const { UiScalar::new(0) };
    pub(crate) static SKETCH_WIDTH: UiScalar<i32> = const { UiScalar::new(0) };
    pub(crate) static SKETCH_TOOL: UiScalar<i32> = const { UiScalar::new(0) };
    pub(crate) static SKETCH_ANCHOR: UiScalar<(f32, f32)> = const { UiScalar::new((0.0, 0.0)) };
    pub(crate) static SKETCH_CANVAS: UiScalar<(f32, f32)> = const { UiScalar::new((600.0, 433.0)) };
    pub(crate) static CALC: UiCell<Calc> = UiCell::new(Calc::new());
}
// ── Calculator (🧮) — a basic immediate-execution calculator, no agentd ─────────
#[derive(Default)]
pub(crate) struct Calc {
    pub(crate) entry: String,         // the number currently being typed / shown
    pub(crate) acc: f64,              // accumulator (left operand)
    pub(crate) pending: Option<char>, // pending operator
    pub(crate) fresh: bool,           // next digit starts a new entry (after =, op, or boot)
}

impl Calc {
    pub(crate) fn new() -> Self {
        Calc {
            entry: "0".into(),
            acc: 0.0,
            pending: None,
            fresh: true,
        }
    }

    pub(crate) fn cur(&self) -> f64 {
        self.entry.parse().unwrap_or(0.0)
    }

    /// Format a value for the display: trim trailing zeros, guard non-finite.
    pub(crate) fn fmt(v: f64) -> String {
        if !v.is_finite() {
            return "Error".into();
        }
        let s = format!("{v:.10}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        if s.is_empty() || s == "-0" {
            "0".into()
        } else {
            s.to_string()
        }
    }

    pub(crate) fn apply_pending(&mut self) {
        let rhs = self.cur();
        self.acc = match self.pending.take() {
            Some('+') => self.acc + rhs,
            Some('-') => self.acc - rhs,
            Some('*') => self.acc * rhs,
            Some('/') => {
                if rhs == 0.0 {
                    f64::NAN
                } else {
                    self.acc / rhs
                }
            }
            _ => rhs,
        };
    }

    /// Feed one key; returns the new display string.
    pub(crate) fn key(&mut self, k: &str) -> String {
        match k {
            "C" => {
                *self = Calc::new();
            }
            "+" | "-" | "*" | "/" => {
                self.apply_pending();
                self.pending = k.chars().next();
                self.fresh = true;
                return Self::fmt(self.acc);
            }
            "=" => {
                self.apply_pending();
                self.entry = Self::fmt(self.acc);
                self.fresh = true;
                return self.entry.clone();
            }
            "±" => {
                if let Some(rest) = self.entry.strip_prefix('-') {
                    self.entry = rest.to_string();
                } else if self.entry != "0" {
                    self.entry.insert(0, '-');
                }
            }
            "%" => {
                self.entry = Self::fmt(self.cur() / 100.0);
                self.fresh = false;
            }
            "." => {
                if self.fresh {
                    self.entry = "0".into();
                    self.fresh = false;
                }
                if !self.entry.contains('.') {
                    self.entry.push('.');
                }
            }
            d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => {
                if self.fresh {
                    self.entry.clear();
                    self.fresh = false;
                }
                if self.entry == "0" {
                    self.entry = d.to_string();
                } else {
                    self.entry.push_str(d);
                }
            }
            _ => {}
        }
        if self.entry.is_empty() {
            self.entry = "0".into();
        }
        self.entry.clone()
    }
}

// Raw geometry for one stroke — mirrored into a SketchStroke (for rendering) and
// serialised to /api/sketch (for rasterisation).
#[derive(Clone)]
pub(crate) struct StrokeData {
    pub(crate) color_hex: String,
    pub(crate) width: f32,
    pub(crate) points: Vec<(f32, f32)>,
}

// Swatch index → "#rrggbb". MUST mirror SketchpadView.swatches.
pub(crate) const SKETCH_PALETTE: [&str; 5] =
    ["#e6e6eb", "#00d4ff", "#eab308", "#39ff14", "#ef4444"];
// Width index → logical px.
pub(crate) const SKETCH_WIDTHS: [f32; 2] = [2.5, 6.0];

pub(crate) fn sketch_hex(idx: i32) -> &'static str {
    SKETCH_PALETTE
        .get(idx.clamp(0, 4) as usize)
        .copied()
        .unwrap_or("#e6e6eb")
}
pub(crate) fn sketch_width_px(idx: i32) -> f32 {
    SKETCH_WIDTHS
        .get(idx.clamp(0, 1) as usize)
        .copied()
        .unwrap_or(2.5)
}
pub(crate) fn sketch_color(idx: i32) -> slint::Color {
    let h = sketch_hex(idx).trim_start_matches('#');
    let v = u32::from_str_radix(h, 16).unwrap_or(0xe6e6eb);
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// ── Sketchpad helpers (run on the Slint thread) ────────────────────────────────

/// Start a new stroke at (x, y) with the current colour/width.
pub(crate) fn sketch_begin_stroke(x: f32, y: f32) {
    let color_idx = SKETCH_COLOR.with(|c| c.get(UiThread::current()));
    let width_idx = SKETCH_WIDTH.with(|c| c.get(UiThread::current()));
    let hex = sketch_hex(color_idx).to_string();
    let width = sketch_width_px(width_idx);
    SKETCH_DATA.with(|d| {
        d.borrow_mut(UiThread::current()).push(StrokeData {
            color_hex: hex,
            width,
            points: vec![(x, y)],
        })
    });
    SKETCH_STROKES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            model.push(SketchStroke {
                commands: format!("M {x} {y}").into(),
                color: sketch_color(color_idx),
                width,
            });
        }
    });
}

/// Extend the in-progress stroke to (x, y).
pub(crate) fn sketch_extend_stroke(x: f32, y: f32) {
    SKETCH_DATA.with(|d| {
        if let Some(s) = d.borrow_mut(UiThread::current()).last_mut() {
            s.points.push((x, y));
        }
    });
    SKETCH_STROKES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            let n = model.row_count();
            if n > 0 {
                if let Some(mut row) = model.row_data(n - 1) {
                    row.commands = format!("{} L {x} {y}", row.commands).into();
                    model.set_row_data(n - 1, row);
                }
            }
        }
    });
}

/// Build an SVG polyline command string from a point list.
pub(crate) fn sketch_points_to_commands(points: &[(f32, f32)]) -> String {
    let mut s = String::new();
    for (i, (x, y)) in points.iter().enumerate() {
        if i == 0 {
            s.push_str(&format!("M {x} {y}"));
        } else {
            s.push_str(&format!(" L {x} {y}"));
        }
    }
    s
}

/// Point list for a shape tool dragged from anchor (ax, ay) to (x, y).
/// tool: 1 line · 2 rectangle · 3 ellipse (else: a single point).
pub(crate) fn sketch_shape_points(tool: i32, ax: f32, ay: f32, x: f32, y: f32) -> Vec<(f32, f32)> {
    match tool {
        1 => vec![(ax, ay), (x, y)],
        2 => vec![(ax, ay), (x, ay), (x, y), (ax, y), (ax, ay)],
        3 => {
            let (cx, cy) = ((ax + x) / 2.0, (ay + y) / 2.0);
            let (rx, ry) = ((x - ax).abs() / 2.0, (y - ay).abs() / 2.0);
            const N: usize = 48;
            (0..=N)
                .map(|i| {
                    let t = (i as f32 / N as f32) * std::f32::consts::TAU;
                    (cx + rx * t.cos(), cy + ry * t.sin())
                })
                .collect()
        }
        _ => vec![(x, y)],
    }
}

/// Begin a shape: anchor the drag and seed a one-point stroke.
pub(crate) fn sketch_begin_shape(x: f32, y: f32) {
    SKETCH_ANCHOR.with(|a| a.set(UiThread::current(), (x, y)));
    sketch_begin_stroke(x, y);
}

/// Update the in-progress shape stroke to span anchor → (x, y).
pub(crate) fn sketch_update_shape(x: f32, y: f32) {
    let tool = SKETCH_TOOL.with(|t| t.get(UiThread::current()));
    let (ax, ay) = SKETCH_ANCHOR.with(|a| a.get(UiThread::current()));
    let points = sketch_shape_points(tool, ax, ay, x, y);
    let commands = sketch_points_to_commands(&points);
    SKETCH_DATA.with(|d| {
        if let Some(s) = d.borrow_mut(UiThread::current()).last_mut() {
            s.points = points;
        }
    });
    SKETCH_STROKES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            let n = model.row_count();
            if n > 0 {
                if let Some(mut row) = model.row_data(n - 1) {
                    row.commands = commands.into();
                    model.set_row_data(n - 1, row);
                }
            }
        }
    });
}

/// Drop all strokes.
pub(crate) fn sketch_clear_all() {
    SKETCH_DATA.with(|d| d.borrow_mut(UiThread::current()).clear());
    SKETCH_STROKES.with(|m| {
        if let Some(model) = m.borrow(UiThread::current()).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
        }
    });
}

/// Build the /api/sketch JSON body from the captured strokes.
pub(crate) fn sketch_payload(width: f32, height: f32) -> Value {
    let strokes: Vec<Value> = SKETCH_DATA.with(|d| {
        d.borrow(UiThread::current()).iter().map(|s| serde_json::json!({
            "color": s.color_hex,
            "width": s.width,
            "points": s.points.iter().map(|(x, y)| serde_json::json!({ "x": x, "y": y })).collect::<Vec<_>>(),
        })).collect()
    });
    serde_json::json!({
        "width": width.max(1.0).round() as u32,
        "height": height.max(1.0).round() as u32,
        "bg": "#0d0f18",
        "strokes": strokes,
    })
}

// "#rrggbb" (or "rrggbb") → slint::Color, falling back to off-white.
pub(crate) fn hex_to_color(hex: &str) -> slint::Color {
    let h = hex.trim().trim_start_matches('#');
    let v = u32::from_str_radix(h, 16)
        .ok()
        .filter(|_| h.len() == 6)
        .unwrap_or(0xe6e6eb);
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

// One agent-drawn stroke, points in NORMALIZED 0-1 space (scaled to canvas px
// when applied). Built off the Slint thread → only Send data.
pub(crate) struct AgentStroke {
    pub(crate) points: Vec<(f32, f32)>,
    pub(crate) color_hex: String,
    pub(crate) width: f32,
}

// Read an [x, y] pair from a JSON array ([x,y]) or object ({x,y}).
pub(crate) fn read_xy(v: &Value) -> Option<(f32, f32)> {
    if let Some(a) = v.as_array() {
        if a.len() >= 2 {
            return Some((a[0].as_f64()? as f32, a[1].as_f64()? as f32));
        }
    }
    Some((v["x"].as_f64()? as f32, v["y"].as_f64()? as f32))
}

// Parse a `sketch_draw` tool call's `strokes` into normalized AgentStrokes.
// Each stroke is a freehand `points` path or a `shape`+`from`+`to` primitive.
// Coords are clamped to 0-1; invalid/empty strokes are dropped.
pub(crate) fn parse_agent_strokes(args: &Value) -> Vec<AgentStroke> {
    let Some(arr) = args["strokes"].as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for s in arr {
        let color = s["color"].as_str().unwrap_or("#e6e6eb").to_string();
        let width = s["width"].as_f64().unwrap_or(3.0).clamp(0.5, 64.0) as f32;
        let pts: Vec<(f32, f32)> = if let Some(shape) = s["shape"].as_str() {
            match (read_xy(&s["from"]), read_xy(&s["to"])) {
                (Some((ax, ay)), Some((bx, by))) => {
                    let tool = match shape {
                        "line" => 1,
                        "rect" => 2,
                        "ellipse" => 3,
                        _ => 0,
                    };
                    sketch_shape_points(tool, ax, ay, bx, by)
                }
                _ => Vec::new(),
            }
        } else if let Some(ps) = s["points"].as_array() {
            ps.iter().filter_map(read_xy).collect()
        } else {
            Vec::new()
        };
        if pts.is_empty() {
            continue;
        }
        let pts = pts
            .into_iter()
            .map(|(x, y)| (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0)))
            .collect();
        out.push(AgentStroke {
            points: pts,
            color_hex: color,
            width,
        });
    }
    out
}

// Reveal (or focus) the Sketchpad window so the human watches APEX draw.
pub(crate) fn reveal_sketchpad(ui: &AppWindow) {
    WINDOWS.with(|w| {
        if let Some(model) = w.borrow(UiThread::current()).as_ref() {
            wm_launch(ui, model, AppKind::Sketchpad);
        }
    });
}

// Apply agent-drawn strokes to the live canvas (same models the user draws into,
// so the existing save path persists a USER+AGENT composite). Returns the
// /api/sketch payload to persist, or None if nothing changed. Slint thread only.
pub(crate) fn apply_agent_sketch(
    ui: &AppWindow,
    clear: bool,
    strokes: &[AgentStroke],
) -> Option<Value> {
    if clear {
        sketch_clear_all();
    }
    let (cw, ch) = SKETCH_CANVAS.with(|c| c.get(UiThread::current()));
    let (cw, ch) = (cw.max(1.0), ch.max(1.0));
    let mut added = 0;
    for st in strokes {
        let px: Vec<(f32, f32)> = st.points.iter().map(|(x, y)| (x * cw, y * ch)).collect();
        let commands = sketch_points_to_commands(&px);
        let color = hex_to_color(&st.color_hex);
        SKETCH_DATA.with(|d| {
            d.borrow_mut(UiThread::current()).push(StrokeData {
                color_hex: st.color_hex.clone(),
                width: st.width,
                points: px,
            })
        });
        SKETCH_STROKES.with(|m| {
            if let Some(model) = m.borrow(UiThread::current()).as_ref() {
                model.push(SketchStroke {
                    commands: commands.into(),
                    color,
                    width: st.width,
                });
            }
        });
        added += 1;
    }
    if added == 0 && !clear {
        return None;
    }
    reveal_sketchpad(ui);
    Some(sketch_payload(cw, ch))
}

pub(crate) fn wire_calc_and_sketch(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let tx = &shared.ws_tx;
    ui.on_sketch_down(|x, y| {
        if SKETCH_TOOL.with(|t| t.get(UiThread::current())) == 0 {
            sketch_begin_stroke(x, y);
        } else {
            sketch_begin_shape(x, y);
        }
    });
    ui.on_sketch_move(|x, y| {
        if SKETCH_TOOL.with(|t| t.get(UiThread::current())) == 0 {
            sketch_extend_stroke(x, y);
        } else {
            sketch_update_shape(x, y);
        }
    });
    ui.on_sketch_up(|| { /* stroke/shape complete; nothing to finalise */ });
    ui.on_sketch_clear(sketch_clear_all);
    // Canvas reports its pixel size → agent `sketch_draw` scales 0-1 coords to it.
    ui.on_sketch_report_canvas(|w, h| SKETCH_CANVAS.with(|c| c.set(UiThread::current(), (w, h))));
    ui.on_sketch_set_color(|i| SKETCH_COLOR.with(|c| c.set(UiThread::current(), i)));
    ui.on_sketch_set_width(|i| SKETCH_WIDTH.with(|c| c.set(UiThread::current(), i)));
    ui.on_sketch_set_tool(|i| SKETCH_TOOL.with(|t| t.set(UiThread::current(), i)));

    // ── Web launcher: open a URL in the host browser (best-effort) ──────────────

    // ── Calculator: feed a key to the Rust state machine, show the result ───────
    {
        let ui_w = ui.as_weak();
        ui.on_calc_key(move |k| {
            let disp = CALC.with(|c| c.borrow_mut(UiThread::current()).key(&k));
            if let Some(ui) = ui_w.upgrade() {
                ui.set_calc_display(disp.into());
            }
        });
    }

    let rt_h_sk = rt.clone();
    let client_sk = Arc::clone(&http_client);
    let base_sk = http_base.clone();
    let tx_sk = tx.clone();
    ui.on_sketch_send(move |w, h| {
        // Send carries the exact canvas px — refresh the agent-draw scale too
        // (report-canvas only fires from pointer events now, see the view).
        SKETCH_CANVAS.with(|c| c.set(UiThread::current(), (w, h)));
        let payload = sketch_payload(w, h);
        let empty = payload["strokes"].as_array().map(|a| a.is_empty()).unwrap_or(true);
        if empty {
            notify(ToastKind::Warn, "Nothing drawn yet");
            return;
        }
        let client = Arc::clone(&client_sk);
        let base   = base_sk.clone();
        let tx     = tx_sk.clone();
        rt_h_sk.spawn(async move {
            let ok = client.post(format!("{base}/api/sketch"))
                .json(&payload)
                .timeout(std::time::Duration::from_secs(10))
                .send().await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if !ok {
                notify(ToastKind::Error, "Failed to send sketch");
                return;
            }
            notify(ToastKind::Success, "Sent to APEX 👁");
            // Surface the request in the chat + drive APEX to look at it.
            slint::invoke_from_event_loop(|| {
                maybe_push_time_divider();
                push_message(MessageItem {
                    role: "user".into(),
                    text: "🎨 I drew something on the Sketchpad — take a look.".into(),
                    streaming: false,
                    call_id: "".into(), tool_name: "".into(), tool_args: "".into(),
                    tool_output: "".into(), tool_status: "".into(),
                    awaiting_approval: false,
                });
            }).ok();
            let prompt = serde_json::json!({
                "type": "user_prompt",
                "text": "I drew something on the Sketchpad. Use the sketch_snapshot tool to get the image and tell me what you see.",
            }).to_string();
            tx.send(prompt).ok();
        });
    });
}
