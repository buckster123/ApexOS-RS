//! Calculator (`🧮`) state machine (`⌫`, tape, copy) and normalized-coordinate
//! bidirectional Sketchpad (`🎨`) canvas (`U3`, `UB-14`).

use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use serde_json::Value;
use slint::Model;

use crate::*;

const SKETCH_VIEWBOX: f32 = 1000.0;
const SKETCH_ERASER_HEX: &str = "#0d0f18";

thread_local! {
    pub(crate) static SKETCH_STROKES: UiCell<Option<Rc<slint::VecModel<SketchStroke>>>> =
        const { UiCell::new(None) };
    pub(crate) static SKETCH_DATA: UiCell<Vec<StrokeData>> = const { UiCell::new(Vec::new()) };
    pub(crate) static SKETCH_BG_PNG_B64: UiCell<Option<String>> = const { UiCell::new(None) };
    pub(crate) static SKETCH_COLOR: UiScalar<i32> = const { UiScalar::new(0) };
    pub(crate) static SKETCH_WIDTH: UiScalar<i32> = const { UiScalar::new(0) };
    pub(crate) static SKETCH_TOOL: UiScalar<i32> = const { UiScalar::new(0) };
    pub(crate) static SKETCH_ANCHOR: UiScalar<(f32, f32)> = const { UiScalar::new((0.0, 0.0)) };
    pub(crate) static SKETCH_CANVAS: UiScalar<(f32, f32)> = const { UiScalar::new((600.0, 433.0)) };
    pub(crate) static CALC: UiCell<Calc> = UiCell::new(Calc::new());
}

// ── Calculator (🧮) — immediate-execution calculator + tape + `⌫` (`U3`) ──────
#[derive(Default)]
pub(crate) struct Calc {
    pub(crate) entry: String,
    pub(crate) acc: f64,
    pub(crate) pending: Option<char>,
    pub(crate) fresh: bool,
    pub(crate) last_expr: String,
}

impl Calc {
    pub(crate) fn new() -> Self {
        Calc {
            entry: "0".into(),
            acc: 0.0,
            pending: None,
            fresh: true,
            last_expr: String::new(),
        }
    }

    pub(crate) fn cur(&self) -> f64 {
        self.entry.parse().unwrap_or(0.0)
    }

    pub(crate) fn op_glyph(op: char) -> &'static str {
        match op {
            '+' => "+",
            '-' => "−",
            '*' => "×",
            '/' => "÷",
            _ => "",
        }
    }

    /// Armed-operator expression line shown above the primary display (`U3`).
    pub(crate) fn expression(&self) -> String {
        if let Some(op) = self.pending {
            format!("{} {}", Self::fmt(self.acc), Self::op_glyph(op))
        } else {
            self.last_expr.clone()
        }
    }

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
            "⌫" => {
                if self.fresh || self.entry == "Error" {
                    self.entry = "0".into();
                    self.fresh = true;
                } else {
                    self.entry.pop();
                    if self.entry.is_empty() || self.entry == "-" {
                        self.entry = "0".into();
                    }
                }
            }
            "+" | "-" | "*" | "/" => {
                if !(self.fresh && self.pending.is_some()) {
                    self.apply_pending();
                }
                self.pending = k.chars().next();
                self.last_expr.clear();
                self.fresh = true;
                return Self::fmt(self.acc);
            }
            "=" => {
                if let Some(op) = self.pending {
                    let lhs_s = Self::fmt(self.acc);
                    let rhs_s = Self::fmt(self.cur());
                    self.apply_pending();
                    self.last_expr = format!("{lhs_s} {} {rhs_s} =", Self::op_glyph(op));
                } else {
                    self.apply_pending();
                    self.last_expr.clear();
                }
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
                    if self.pending.is_none() {
                        self.last_expr.clear();
                    }
                }
                if !self.entry.contains('.') {
                    self.entry.push('.');
                }
            }
            d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => {
                if self.fresh {
                    self.entry.clear();
                    self.fresh = false;
                    if self.pending.is_none() {
                        self.last_expr.clear();
                    }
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

/// One stroke stored in **normalized `0.0..=1.0` coordinates** (`UB-14` resize-proof!).
#[derive(Clone)]
pub(crate) struct StrokeData {
    pub(crate) color_hex: String,
    pub(crate) width: f32,
    pub(crate) points: Vec<(f32, f32)>,
}

pub(crate) const SKETCH_PALETTE: [&str; 5] =
    ["#e6e6eb", "#00d4ff", "#eab308", "#39ff14", "#ef4444"];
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

pub(crate) fn hex_to_color(hex: &str) -> slint::Color {
    let h = hex.trim().trim_start_matches('#');
    let v = u32::from_str_radix(h, 16)
        .ok()
        .filter(|_| h.len() == 6)
        .unwrap_or(0xe6e6eb);
    slint::Color::from_rgb_u8((v >> 16) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8)
}

fn clamp_norm(nx: f32, ny: f32) -> (f32, f32) {
    (nx.clamp(0.0, 1.0), ny.clamp(0.0, 1.0))
}

/// Convert normalized `0..=1` points into `0..=1000` SVG path commands matching `SketchpadView`'s fixed `viewbox`.
pub(crate) fn sketch_norm_points_to_commands(points: &[(f32, f32)]) -> String {
    let mut s = String::new();
    for (i, (nx, ny)) in points.iter().enumerate() {
        let vx = (nx.clamp(0.0, 1.0) * SKETCH_VIEWBOX * 10.0).round() / 10.0;
        let vy = (ny.clamp(0.0, 1.0) * SKETCH_VIEWBOX * 10.0).round() / 10.0;
        if i == 0 {
            s.push_str(&format!("M {vx} {vy}"));
        } else {
            s.push_str(&format!(" L {vx} {vy}"));
        }
    }
    s
}

fn sync_sketch_can_undo(ui: &AppWindow) {
    let non_empty = SKETCH_DATA.with(|d| !d.borrow(UiThread::current()).is_empty());
    ui.global::<SketchBridge>().set_can_undo(non_empty);
}

/// Start a new freehand or eraser stroke at normalized `(nx, ny)` (`UB-14`).
pub(crate) fn sketch_begin_stroke(ui: &AppWindow, nx: f32, ny: f32) {
    let (nx, ny) = clamp_norm(nx, ny);
    let ut = UiThread::current();
    let tool = SKETCH_TOOL.with(|t| t.get(ut));
    let color_idx = SKETCH_COLOR.with(|c| c.get(ut));
    let width_idx = SKETCH_WIDTH.with(|w| w.get(ut));
    let (hex, width) = if tool == 4 {
        (
            SKETCH_ERASER_HEX.to_string(),
            sketch_width_px(width_idx) * 2.8,
        )
    } else {
        (
            sketch_hex(color_idx).to_string(),
            sketch_width_px(width_idx),
        )
    };
    let pts = vec![(nx, ny)];
    let cmd = sketch_norm_points_to_commands(&pts);
    let col = hex_to_color(&hex);
    SKETCH_DATA.with(|d| {
        d.borrow_mut(ut).push(StrokeData {
            color_hex: hex,
            width,
            points: pts,
        })
    });
    SKETCH_STROKES.with(|m| {
        if let Some(model) = m.borrow(ut).as_ref() {
            model.push(SketchStroke {
                commands: cmd.into(),
                color: col,
                width,
            });
        }
    });
    sync_sketch_can_undo(ui);
}

/// Extend the in-progress freehand/eraser stroke to normalized `(nx, ny)`.
pub(crate) fn sketch_extend_stroke(nx: f32, ny: f32) {
    let (nx, ny) = clamp_norm(nx, ny);
    let ut = UiThread::current();
    let cmd_opt = SKETCH_DATA.with(|d| {
        let mut borrow = d.borrow_mut(ut);
        let s = borrow.last_mut()?;
        s.points.push((nx, ny));
        Some(sketch_norm_points_to_commands(&s.points))
    });
    if let Some(cmds) = cmd_opt {
        SKETCH_STROKES.with(|m| {
            if let Some(model) = m.borrow(ut).as_ref() {
                let n = model.row_count();
                if n > 0 {
                    if let Some(mut row) = model.row_data(n - 1) {
                        row.commands = cmds.into();
                        model.set_row_data(n - 1, row);
                    }
                }
            }
        });
    }
}

/// Point list for a shape tool dragged from anchor `(ax, ay)` to `(x, y)` (normalized `0..=1`).
/// `tool`: `1` line · `2` rectangle · `3` ellipse.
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
                    (
                        (cx + rx * t.cos()).clamp(0.0, 1.0),
                        (cy + ry * t.sin()).clamp(0.0, 1.0),
                    )
                })
                .collect()
        }
        _ => vec![(x, y)],
    }
}

pub(crate) fn sketch_begin_shape(ui: &AppWindow, nx: f32, ny: f32) {
    let (nx, ny) = clamp_norm(nx, ny);
    SKETCH_ANCHOR.with(|a| a.set(UiThread::current(), (nx, ny)));
    sketch_begin_stroke(ui, nx, ny);
}

pub(crate) fn sketch_update_shape(nx: f32, ny: f32) {
    let (nx, ny) = clamp_norm(nx, ny);
    let ut = UiThread::current();
    let tool = SKETCH_TOOL.with(|t| t.get(ut));
    let (ax, ay) = SKETCH_ANCHOR.with(|a| a.get(ut));
    let points = sketch_shape_points(tool, ax, ay, nx, ny);
    let commands = sketch_norm_points_to_commands(&points);
    SKETCH_DATA.with(|d| {
        if let Some(s) = d.borrow_mut(ut).last_mut() {
            s.points = points;
        }
    });
    SKETCH_STROKES.with(|m| {
        if let Some(model) = m.borrow(ut).as_ref() {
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

/// Pop the last stroke (`↶ UNDO`, `U3`).
pub(crate) fn sketch_undo(ui: &AppWindow) {
    let ut = UiThread::current();
    SKETCH_DATA.with(|d| {
        d.borrow_mut(ut).pop();
    });
    SKETCH_STROKES.with(|m| {
        if let Some(model) = m.borrow(ut).as_ref() {
            let n = model.row_count();
            if n > 0 {
                model.remove(n - 1);
            }
        }
    });
    sync_sketch_can_undo(ui);
}

pub(crate) fn sketch_clear_all(ui: &AppWindow) {
    let ut = UiThread::current();
    SKETCH_DATA.with(|d| d.borrow_mut(ut).clear());
    SKETCH_STROKES.with(|m| {
        if let Some(model) = m.borrow(ut).as_ref() {
            while model.row_count() > 0 {
                model.remove(model.row_count() - 1);
            }
        }
    });
    sync_sketch_can_undo(ui);
}

/// Build the `/api/sketch` JSON body scaling normalized `0..=1` points to `(width, height)` (`UB-14`).
pub(crate) fn sketch_payload(width: f32, height: f32) -> Value {
    let w = width.max(16.0);
    let h = height.max(16.0);
    let ut = UiThread::current();
    let strokes: Vec<Value> = SKETCH_DATA.with(|d| {
        d.borrow(ut)
            .iter()
            .map(|s| {
                serde_json::json!({
                    "color": s.color_hex,
                    "width": s.width,
                    "points": s
                        .points
                        .iter()
                        .map(|(nx, ny)| serde_json::json!({ "x": nx * w, "y": ny * h }))
                        .collect::<Vec<_>>(),
                })
            })
            .collect()
    });
    let bg_b64 = SKETCH_BG_PNG_B64.with(|b| b.borrow(ut).clone());
    let mut payload = serde_json::json!({
        "width": w.round() as u32,
        "height": h.round() as u32,
        "bg": SKETCH_ERASER_HEX,
        "strokes": strokes,
    });
    if let Some(b64) = bg_b64 {
        payload["bg_png_b64"] = Value::String(b64);
    }
    payload
}

pub(crate) struct AgentStroke {
    pub(crate) points: Vec<(f32, f32)>,
    pub(crate) color_hex: String,
    pub(crate) width: f32,
}

pub(crate) fn read_xy(v: &Value) -> Option<(f32, f32)> {
    if let Some(a) = v.as_array() {
        if a.len() >= 2 {
            return Some((a[0].as_f64()? as f32, a[1].as_f64()? as f32));
        }
    }
    Some((v["x"].as_f64()? as f32, v["y"].as_f64()? as f32))
}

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
        let pts = pts.into_iter().map(|(x, y)| clamp_norm(x, y)).collect();
        out.push(AgentStroke {
            points: pts,
            color_hex: color,
            width,
        });
    }
    out
}

pub(crate) fn reveal_sketchpad(ui: &AppWindow) {
    WINDOWS.with(|w| {
        if let Some(model) = w.borrow(UiThread::current()).as_ref() {
            wm_launch(ui, model, AppKind::Sketchpad);
        }
    });
}

/// Apply agent-drawn normalized `0..=1` strokes directly into the normalized stroke model (`UB-14`).
pub(crate) fn apply_agent_sketch(
    ui: &AppWindow,
    clear: bool,
    strokes: &[AgentStroke],
) -> Option<Value> {
    if clear {
        sketch_clear_all(ui);
    }
    let ut = UiThread::current();
    let (cw, ch) = SKETCH_CANVAS.with(|c| c.get(ut));
    let mut added = 0;
    for st in strokes {
        let commands = sketch_norm_points_to_commands(&st.points);
        let color = hex_to_color(&st.color_hex);
        SKETCH_DATA.with(|d| {
            d.borrow_mut(ut).push(StrokeData {
                color_hex: st.color_hex.clone(),
                width: st.width,
                points: st.points.clone(),
            })
        });
        SKETCH_STROKES.with(|m| {
            if let Some(model) = m.borrow(ut).as_ref() {
                model.push(SketchStroke {
                    commands: commands.into(),
                    color,
                    width: st.width,
                });
            }
        });
        added += 1;
    }
    sync_sketch_can_undo(ui);
    if added == 0 && !clear {
        return None;
    }
    reveal_sketchpad(ui);
    Some(sketch_payload(cw.max(16.0), ch.max(16.0)))
}

pub(crate) fn wire_calc_and_sketch(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http_client = Arc::clone(&shared.http);
    let http_base = &shared.http_base;
    let tx = &shared.ws_tx;

    {
        let uw = ui.as_weak();
        ui.on_sketch_down(move |nx, ny| {
            let Some(ui) = uw.upgrade() else { return };
            let tool = SKETCH_TOOL.with(|t| t.get(UiThread::current()));
            if tool == 0 || tool == 4 {
                sketch_begin_stroke(&ui, nx, ny);
            } else {
                sketch_begin_shape(&ui, nx, ny);
            }
        });
    }
    ui.on_sketch_move(|nx, ny| {
        let tool = SKETCH_TOOL.with(|t| t.get(UiThread::current()));
        if tool == 0 || tool == 4 {
            sketch_extend_stroke(nx, ny);
        } else {
            sketch_update_shape(nx, ny);
        }
    });
    ui.on_sketch_up(|| {});
    {
        let uw = ui.as_weak();
        ui.on_sketch_clear(move || {
            if let Some(ui) = uw.upgrade() {
                sketch_clear_all(&ui);
            }
        });
    }
    {
        let uw = ui.as_weak();
        ui.global::<SketchBridge>().on_undo(move || {
            if let Some(ui) = uw.upgrade() {
                sketch_undo(&ui);
            }
        });
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<SketchBridge>()
            .on_refresh_bg_candidates(move || {
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw = uw.clone();
                rt_h.spawn(async move {
                    let items = fetch_workspace_images(&client, &base).await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw.upgrade() {
                            let model = Rc::new(slint::VecModel::from(items));
                            ui.global::<SketchBridge>()
                                .set_bg_candidates(slint::ModelRc::from(model));
                        }
                    })
                    .ok();
                });
            });
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(&http_client);
        let base = http_base.clone();
        let uw = ui.as_weak();
        ui.global::<SketchBridge>()
            .on_load_bg_image(move |rel_path, name| {
                let rel = rel_path.to_string();
                let nm = name.to_string();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw = uw.clone();
                rt_h.spawn(async move {
                    let loaded: Option<(u32, u32, Vec<u8>, String)> = async {
                        let resp =
                            with_ws_agent(client.get(format!("{base}/api/workspace/download")))
                                .query(&[("path", rel.as_str())])
                                .timeout(std::time::Duration::from_secs(15))
                                .send()
                                .await
                                .ok()?;
                        if !resp.status().is_success() {
                            return None;
                        }
                        let bytes = resp.bytes().await.ok()?;
                        tokio::task::spawn_blocking(move || {
                            let dyn_img = image::load_from_memory(&bytes).ok()?;
                            let rgba = dyn_img.to_rgba8();
                            let (w, h) = (rgba.width(), rgba.height());
                            let mut png_out = Vec::new();
                            let mut cursor = std::io::Cursor::new(&mut png_out);
                            dyn_img
                                .write_to(&mut cursor, image::ImageFormat::Png)
                                .ok()?;
                            let b64 = base64::engine::general_purpose::STANDARD.encode(&png_out);
                            Some((w, h, rgba.into_raw(), b64))
                        })
                        .await
                        .ok()?
                    }
                    .await;
                    slint::invoke_from_event_loop(move || {
                        let Some(ui) = uw.upgrade() else { return };
                        match loaded {
                            Some((w, h, px, b64)) => {
                                let buf =
                                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
                                        &px, w, h,
                                    );
                                let sb = ui.global::<SketchBridge>();
                                sb.set_bg_image(slint::Image::from_rgba8(buf));
                                sb.set_bg_image_name(nm.clone().into());
                                sb.set_has_bg_image(true);
                                SKETCH_BG_PNG_B64
                                    .with(|b| *b.borrow_mut(UiThread::current()) = Some(b64));
                                notify(ToastKind::Success, format!("Loaded background: {nm}"));
                            }
                            None => notify(ToastKind::Error, "Failed to load background image"),
                        }
                    })
                    .ok();
                });
            });
    }
    {
        let uw = ui.as_weak();
        ui.global::<SketchBridge>().on_clear_bg_image(move || {
            if let Some(ui) = uw.upgrade() {
                let sb = ui.global::<SketchBridge>();
                sb.set_has_bg_image(false);
                sb.set_bg_image_name("".into());
                SKETCH_BG_PNG_B64.with(|b| *b.borrow_mut(UiThread::current()) = None);
            }
        });
    }

    ui.on_sketch_report_canvas(|w, h| SKETCH_CANVAS.with(|c| c.set(UiThread::current(), (w, h))));
    {
        let uw = ui.as_weak();
        ui.on_sketch_set_color(move |i| {
            let ut = UiThread::current();
            SKETCH_COLOR.with(|c| c.set(ut, i));
            // Selecting a colour exits Eraser mode back to freehand pen automatically.
            if SKETCH_TOOL.with(|t| t.get(ut)) == 4 {
                SKETCH_TOOL.with(|t| t.set(ut, 0));
                if let Some(ui) = uw.upgrade() {
                    ui.set_sketch_tool(0);
                }
            }
            if let Some(ui) = uw.upgrade() {
                ui.set_sketch_color(i);
            }
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_sketch_set_width(move |i| {
            SKETCH_WIDTH.with(|w| w.set(UiThread::current(), i));
            if let Some(ui) = uw.upgrade() {
                ui.set_sketch_width(i);
            }
        });
    }
    {
        let uw = ui.as_weak();
        ui.on_sketch_set_tool(move |i| {
            SKETCH_TOOL.with(|t| t.set(UiThread::current(), i));
            if let Some(ui) = uw.upgrade() {
                ui.set_sketch_tool(i);
            }
        });
    }

    // ── Calculator (`🧮`) ────────────────────────────────────────────────────
    {
        let ui_w = ui.as_weak();
        ui.on_calc_key(move |k| {
            let (disp, expr) = CALC.with(|c| {
                let mut calc = c.borrow_mut(UiThread::current());
                let d = calc.key(&k);
                (d, calc.expression())
            });
            if let Some(ui) = ui_w.upgrade() {
                ui.set_calc_display(disp.into());
                ui.global::<CalcBridge>().set_expression(expr.into());
            }
        });
    }
    {
        let ui_w = ui.as_weak();
        ui.global::<CalcBridge>().on_copy_display(move || {
            let Some(ui) = ui_w.upgrade() else { return };
            let val = ui.get_calc_display().to_string();
            if copy_to_system_clipboard(val.clone()) {
                notify(ToastKind::Success, format!("Copied {val}"));
            } else {
                notify(
                    ToastKind::Warn,
                    format!("Result: {val} (no clipboard helper)"),
                );
            }
        });
    }

    // ── Send Sketch to APEX (`👁`) ───────────────────────────────────────────
    let rt_h_sk = rt.clone();
    let client_sk = Arc::clone(&http_client);
    let base_sk = http_base.clone();
    let tx_sk = tx.clone();
    ui.on_sketch_send(move |w, h| {
        let ut = UiThread::current();
        SKETCH_CANVAS.with(|c| c.set(ut, (w, h)));
        let payload = sketch_payload(w, h);
        let strokes_empty = payload["strokes"]
            .as_array()
            .map(|a| a.is_empty())
            .unwrap_or(true);
        let has_bg = payload.get("bg_png_b64").is_some();
        if strokes_empty && !has_bg {
            notify(ToastKind::Warn, "Nothing drawn yet");
            return;
        }
        let client = Arc::clone(&client_sk);
        let base = base_sk.clone();
        let tx = tx_sk.clone();
        rt_h_sk.spawn(async move {
            let ok = with_ws_agent(client.post(format!("{base}/api/sketch")))
                .json(&payload)
                .timeout(std::time::Duration::from_secs(12))
                .send()
                .await
                .map(|r| r.status().is_success())
                .unwrap_or(false);
            if !ok {
                notify(ToastKind::Error, "Failed to send sketch");
                return;
            }
            notify(ToastKind::Success, "Sent to APEX 👁");
            slint::invoke_from_event_loop(|| {
                clear_face_hold();
                maybe_push_time_divider();
                push_message(MessageItem {
                    role: "user".into(),
                    text: "🎨 Sketch sent to APEX".into(),
                    ..Default::default()
                });
            })
            .ok();
            let prompt = serde_json::json!({
                "type": "user_prompt",
                "text": "I drew something on the Sketchpad. Use the sketch_snapshot tool to get the image and tell me what you see.",
            })
            .to_string();
            tx.send(prompt).ok();
        });
    });
}
