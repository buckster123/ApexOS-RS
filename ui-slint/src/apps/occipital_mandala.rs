//! Occipital (`📖`) web reader, pure-Rust Markdown block parser, and Mandala (`☸`) rows.

use std::rc::Rc;

use serde_json::Value;
use slint::Model;

use crate::*;

thread_local! {
    pub(crate) static OCCIPITAL_TRAIL: UiCell<Option<Rc<slint::VecModel<ReaderLink>>>> =
        const { UiCell::new(None) };
    /// Card ID (`"goal3"`, `"worker9"`, `"sub12"`) -> 64-bit session ID string (`U6`).
    pub(crate) static FABRICA_CARD_SESSIONS: UiCell<std::collections::HashMap<String, String>> =
        UiCell::new(std::collections::HashMap::new());
}
// ── Occipital follow-along reader (Phase 9) ─────────────────────────────────────
// The agent's web reads (web_fetch/web_search/web_recall) return a flat,
// `kind`-discriminated payload (Occipital's docs/follow-along.md). agentd's MCP
// client passes the tool result through as the MCP content array
// `[{"type":"text","text":"<json>"}]` (mcp.rs) and Event::ToolResult carries no
// tool name — so we recover the payload from any transport shape and route on
// its `kind`, mirroring how turn.rs recovers the vision sentinel. Markdown is
// parsed into ReaderBlocks and rendered natively (Slint has no webview).

/// Plain (Send) render plan built off the Slint thread; the invoke closure turns
/// the tuples into ReaderBlock/ReaderLink on the Slint thread.
pub(crate) struct OccipitalRender {
    pub(crate) mode: String, // page|results|recall|dom|click|submit|distill|related
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) meta: String,
    pub(crate) badge: String,                                // cache|live|""
    pub(crate) blocks: Vec<(String, String, i32)>,           // kind, text, depth
    pub(crate) links: Vec<(String, String, String, String)>, // label, url, detail, badge
    pub(crate) crumb_label: String,
    pub(crate) crumb_url: String,
}

/// Recover an Occipital payload (an object with a known reader `kind`) from a
/// tool result's content, whatever the transport shape: a bare object, a JSON
/// string, or an MCP text-content array.
///
/// ⚠ Two-places trap: this whitelist and the `build_occipital_render` match
/// arms must move TOGETHER — a kind admitted here without a real arm falls to
/// the honest `_` fallback (visible), but a kind with an arm that isn't listed
/// here is silently dropped before rendering ever runs.
pub(crate) fn occipital_payload(content: &Value) -> Option<Value> {
    fn is_occipital(v: &Value) -> bool {
        matches!(
            v.get("kind").and_then(|k| k.as_str()),
            Some(
                "page" | "results" | "recall" | "dom" | "click" | "submit" | "distill" | "related"
            )
        )
    }
    if is_occipital(content) {
        return Some(content.clone());
    }
    if let Some(s) = content.as_str() {
        if let Ok(v) = serde_json::from_str::<Value>(s) {
            if is_occipital(&v) {
                return Some(v);
            }
        }
    }
    if let Some(arr) = content.as_array() {
        for item in arr {
            if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                if let Some(s) = item.get("text").and_then(|t| t.as_str()) {
                    if let Ok(v) = serde_json::from_str::<Value>(s) {
                        if is_occipital(&v) {
                            return Some(v);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Recover a mandala_status payload (an object carrying a `mandalas` array)
/// from the same three transport shapes as `occipital_payload`: direct object,
/// string-encoded JSON, or an MCP content array. Shape-sniffed — ToolResult
/// carries no tool name (the occipital follow-along idiom).
pub(crate) fn mandala_payload(content: &Value) -> Option<Value> {
    fn is_mandala(v: &Value) -> bool {
        v.get("mandalas").map(|m| m.is_array()).unwrap_or(false)
    }
    if is_mandala(content) {
        return Some(content.clone());
    }
    if let Some(s) = content.as_str() {
        if let Ok(v) = serde_json::from_str::<Value>(s) {
            if is_mandala(&v) {
                return Some(v);
            }
        }
    }
    if let Some(arr) = content.as_array() {
        for item in arr {
            if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                if let Some(s) = item.get("text").and_then(|t| t.as_str()) {
                    if let Ok(v) = serde_json::from_str::<Value>(s) {
                        if is_mandala(&v) {
                            return Some(v);
                        }
                    }
                }
            }
        }
    }
    None
}

/// Build the Mandala window's rows from a mandala_status payload — pure and
/// Send (plain tuples cross to the Slint thread). One flat list, the
/// occipital-block idiom: each mandala contributes a header row, note rows
/// (objective / census / council synthesis), then its cells indented by
/// address depth. Returns (meta line, rows as (text, depth, state, kind)).
pub(crate) fn build_mandala_rows(p: &Value) -> (String, Vec<(String, i32, String, String)>) {
    let empty = vec![];
    let mandalas = p["mandalas"].as_array().unwrap_or(&empty);
    let mut rows: Vec<(String, i32, String, String)> = Vec::new();
    let mut open_total = 0u64;
    for m in mandalas {
        let id = m["mandala"].as_u64().unwrap_or(0);
        let state = m["state"].as_str().unwrap_or("open").to_string();
        let open = m["open_cells"].as_u64().unwrap_or(0);
        open_total += open;
        let mut head = format!(
            "☸ mandala {id} · {} · {} · {open}/{} open",
            m["lattice"].as_str().unwrap_or("?"),
            state,
            m["cells_budget"].as_u64().unwrap_or(64),
        );
        if let Some(e) = m["epoch"].as_u64() {
            head.push_str(&format!(" · epoch {e}"));
        }
        if let Some(fp) = m["fingerprint"].as_str() {
            head.push_str(&format!(" ({fp})"));
        }
        if let Some(o) = m["orbits"].as_u64().filter(|o| *o > 0) {
            head.push_str(&format!(" · ⚠ {o} orbit(s)"));
        }
        if m["repo"].as_str().is_some() {
            head.push_str(" · code");
        }
        rows.push((head, 0, state, "mandala".into()));
        if let Some(obj) = m["objective"].as_str() {
            rows.push((
                format!("◦ {}", obj.chars().take(110).collect::<String>()),
                1,
                String::new(),
                "note".into(),
            ));
        }
        if let Some(census) = m["census"].as_object() {
            if !census.is_empty() {
                let line = census
                    .iter()
                    .map(|(k, v)| format!("{k}×{v}"))
                    .collect::<Vec<_>>()
                    .join("  ");
                rows.push((format!("census {line}"), 1, String::new(), "note".into()));
            }
        }
        if let Some(s) = m["orbit_synthesis"].as_str() {
            rows.push((
                format!("council: {}", s.chars().take(140).collect::<String>()),
                1,
                "orbit".into(),
                "note".into(),
            ));
        }
        for c in m["cells"].as_array().unwrap_or(&empty) {
            let addr = c["addr"].as_str().unwrap_or("?");
            let depth = addr.matches('.').count() as i32 + 1;
            let cstate = c["state"].as_str().unwrap_or("open").to_string();
            let form = c["form"].as_str().unwrap_or("cell");
            let mut line = format!("{addr} · {form} · {cstate}");
            if let Some(w) = c["worker"].as_u64() {
                line.push_str(&format!(" · w{w}"));
            }
            if let Some(n) = c["node"].as_str() {
                line.push_str(&format!(" @ {n}"));
                if let Some(b) = c["body"].as_str() {
                    line.push_str(&format!(" ({b})"));
                }
            }
            if let Some(hist) = c["measure_history"].as_array() {
                if !hist.is_empty() {
                    let tail: Vec<String> = hist
                        .iter()
                        .filter_map(|v| v.as_u64())
                        .map(|n| n.to_string())
                        .collect();
                    line.push_str(&format!(" · m {}", tail.join("→")));
                }
            }
            if c["voucher"].as_bool() == Some(true) {
                line.push_str(" · voucher");
            }
            if c["barrier_opened"].as_bool() == Some(true) {
                line.push_str(" · barrier open");
            } else if c["barrier_timeout_s"].as_u64().is_some() && cstate == "open" {
                line.push_str(" · holding");
            }
            if let Some(rp) = c["reparented_to"].as_str() {
                line.push_str(&format!(" · ⤴ {rp}"));
            }
            let kind = if matches!(form, "gate" | "diamond" | "forge" | "mandala") {
                "gate"
            } else {
                "cell"
            };
            rows.push((line, depth, cstate, kind.into()));
        }
    }
    let meta = if mandalas.is_empty() {
        String::new()
    } else {
        format!(
            "{} mandala(s) · {} open cell(s)",
            mandalas.len(),
            open_total
        )
    };
    (meta, rows)
}

/// Apply a built mandala reading to the tree window (Slint thread only) and
/// reveal it the first time a reading lands — through the SAME latch-aware
/// agent path as the occipital reader: a user-closed window stays closed
/// until the user re-invites it from the menu. Quiet, never toasted.
pub(crate) fn apply_mandala_render(
    ui: &AppWindow,
    meta: String,
    rows: Vec<(String, i32, String, String)>,
) {
    let rows: Vec<MandalaRow> = rows
        .into_iter()
        .map(|(text, depth, state, kind)| MandalaRow {
            text: text.into(),
            depth,
            state: state.into(),
            kind: kind.into(),
        })
        .collect();
    ui.set_mandala_meta(meta.into());
    ui.set_mandala_rows(slint::ModelRc::from(Rc::new(slint::VecModel::from(rows))));
    ui.set_mandala_scroll_tick(ui.get_mandala_scroll_tick() + 1);
    ui.global::<FabricaBridge>().invoke_refresh();
    WINDOWS.with(|w| {
        if let Some(model) = w.borrow(UiThread::current()).as_ref() {
            if wm_index_by_kind(model, AppKind::Mandala).is_none() {
                agent_open_window(ui, model, AppKind::Mandala, false);
            }
        }
    });
}

/// Strip inline markdown to clean reading text: `[t](u)`→t, `![a](u)`→"🖼 a",
/// and the `**`/`*`/`` ` `` emphasis+code markers (links are surfaced separately
/// in the page's link list). Occipital uses `*` for emphasis, never `_`, so
/// underscores in identifiers/URLs are left intact.
pub(crate) fn strip_inline_md(s: &str) -> String {
    fn take_until(chars: &mut std::iter::Peekable<std::str::Chars>, end: char) -> String {
        let mut out = String::new();
        for c in chars.by_ref() {
            if c == end {
                break;
            }
            out.push(c);
        }
        out
    }
    fn skip_paren(chars: &mut std::iter::Peekable<std::str::Chars>) {
        if chars.peek() == Some(&'(') {
            chars.next();
            for c in chars.by_ref() {
                if c == ')' {
                    break;
                }
            }
        }
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            }
            '`' | '*' => {}
            '!' if chars.peek() == Some(&'[') => {
                chars.next();
                let alt = take_until(&mut chars, ']');
                skip_paren(&mut chars);
                if !alt.is_empty() {
                    out.push_str("🖼 ");
                    out.push_str(&alt);
                }
            }
            '[' => {
                let text = take_until(&mut chars, ']');
                if chars.peek() == Some(&'(') {
                    skip_paren(&mut chars);
                    out.push_str(&text);
                } else {
                    out.push('[');
                    out.push_str(&text);
                    out.push(']');
                }
            }
            _ => out.push(c),
        }
    }
    out.trim().to_string()
}

/// Parse reader-mode markdown into a flat list of (kind, text, depth) blocks.
pub(crate) fn parse_reader_markdown(md: &str) -> Vec<(String, String, i32)> {
    let mut blocks: Vec<(String, String, i32)> = Vec::new();
    let mut para = String::new();
    let mut in_code = false;
    let mut code = String::new();

    let flush_para = |para: &mut String, blocks: &mut Vec<(String, String, i32)>| {
        let p = para.trim();
        if !p.is_empty() {
            blocks.push(("p".into(), strip_inline_md(p), 0));
        }
        para.clear();
    };

    for raw in md.lines() {
        if blocks.len() >= OCCIPITAL_MAX_BLOCKS {
            blocks.push(("rule".into(), String::new(), 0));
            blocks.push(("p".into(), "… (page truncated for display)".into(), 0));
            return blocks;
        }
        let trimmed = raw.trim_end();
        let lead = trimmed.trim_start();

        if in_code {
            if lead.starts_with("```") {
                let body = trunc_chars(code.trim_end(), 4000);
                blocks.push(("code".into(), body, 0));
                code.clear();
                in_code = false;
            } else {
                code.push_str(raw);
                code.push('\n');
            }
            continue;
        }

        if lead.starts_with("```") {
            flush_para(&mut para, &mut blocks);
            in_code = true;
        } else if lead.is_empty() {
            flush_para(&mut para, &mut blocks);
        } else if lead.starts_with('#') {
            flush_para(&mut para, &mut blocks);
            let hashes = lead.chars().take_while(|&c| c == '#').count();
            let level = hashes.clamp(1, 3);
            let text = lead.trim_start_matches('#').trim();
            blocks.push((format!("h{level}"), strip_inline_md(text), 0));
        } else if matches!(lead, "---" | "***" | "___" | "- - -") {
            flush_para(&mut para, &mut blocks);
            blocks.push(("rule".into(), String::new(), 0));
        } else if let Some(rest) = bullet_rest(lead) {
            flush_para(&mut para, &mut blocks);
            let indent = trimmed.len() - lead.len();
            let depth = (indent / 2).min(4) as i32;
            blocks.push(("bullet".into(), strip_inline_md(rest), depth));
        } else if let Some(rest) = lead.strip_prefix("> ").or_else(|| lead.strip_prefix(">")) {
            flush_para(&mut para, &mut blocks);
            blocks.push(("quote".into(), strip_inline_md(rest.trim()), 0));
        } else {
            if !para.is_empty() {
                para.push(' ');
            }
            para.push_str(lead);
        }
    }
    flush_para(&mut para, &mut blocks);
    if in_code && !code.trim().is_empty() && blocks.len() < OCCIPITAL_MAX_BLOCKS {
        blocks.push(("code".into(), trunc_chars(code.trim_end(), 4000), 0));
    }
    blocks
}

/// A leading `- ` / `* ` / `+ ` bullet marker → the text after it.
pub(crate) fn bullet_rest(lead: &str) -> Option<&str> {
    for m in ["- ", "* ", "+ "] {
        if let Some(rest) = lead.strip_prefix(m) {
            return Some(rest);
        }
    }
    None
}

pub(crate) fn json_str(v: &Value, key: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string()
}

/// Trim a breadcrumb label to a chip-friendly length (char-safe).
pub(crate) fn cap_crumb(s: &str) -> String {
    let mut out: String = s.chars().take(24).collect();
    if s.chars().count() > 24 {
        out.push('…');
    }
    out
}

pub(crate) fn json_flag(p: &Value, key: &str) -> bool {
    p.get(key).and_then(|x| x.as_bool()).unwrap_or(false)
}

/// (kind, text, depth) — a parsed reader block before Slint conversion.
pub(crate) type BlockPlan = (String, String, i32);
/// (label, url, detail, badge) — a link row before Slint conversion.
pub(crate) type LinkPlan = (String, String, String, String);

/// Markdown blocks + link rows of a page-ish payload — `page`, `click` and
/// `submit` all carry a full page body, so they share this. Occipital inlines
/// each form as a prose annotation (`[form#1 → GET /search — search "q" ·
/// submit "Go"]`); re-kind those to "form" blocks so the view can style the
/// interactive surface as an affordance instead of plain text. A JS-only page
/// that yielded nothing gets an honest empty state rather than a blank fetch.
pub(crate) fn page_blocks_links(p: &Value) -> (Vec<BlockPlan>, Vec<LinkPlan>) {
    let markdown = json_str(p, "markdown");
    let mut blocks = if markdown.is_empty() {
        Vec::new()
    } else {
        parse_reader_markdown(&markdown)
    };
    for b in &mut blocks {
        if b.0 == "p" && b.1.starts_with("[form#") && b.1.ends_with(']') {
            b.0 = "form".into();
            b.1 = b.1[1..b.1.len() - 1].to_string();
        }
    }
    if blocks.is_empty() && json_flag(p, "js_required") {
        blocks.push((
            "quote".into(),
            "This page needs JavaScript — nothing was recoverable from static HTML.".into(),
            0,
        ));
    }
    let links: Vec<(String, String, String, String)> = p
        .get("links")
        .and_then(|l| l.as_array())
        .map(|arr| {
            arr.iter()
                .take(60)
                .map(|l| {
                    let u = json_str(l, "url");
                    let t = json_str(l, "text");
                    let label = if t.trim().is_empty() { u.clone() } else { t };
                    (label, u, String::new(), String::new())
                })
                .filter(|(_, u, _, _)| !u.is_empty())
                .collect()
        })
        .unwrap_or_default();
    (blocks, links)
}

/// Build the (Send) render plan from a recovered Occipital payload.
pub(crate) fn build_occipital_render(p: &Value) -> OccipitalRender {
    let kind = json_str(p, "kind");
    // `submit` reports freshness as `cached` (a POST result is never cached, so
    // `from_cache` would be a lie there); everything else uses `from_cache`.
    let from_cache = match kind.as_str() {
        "submit" => p.get("cached").and_then(|b| b.as_bool()),
        _ => p.get("from_cache").and_then(|b| b.as_bool()),
    };
    let badge = match (kind.as_str(), from_cache) {
        ("recall" | "dom", _) => String::new(),
        (_, Some(true)) => "cache".into(),
        (_, Some(false)) => "live".into(),
        _ => String::new(),
    };

    match kind.as_str() {
        "page" => {
            let url = json_str(p, "url");
            let title = {
                let t = json_str(p, "title");
                if t.is_empty() { url.clone() } else { t }
            };
            let saved = json_str(p, "status") == "saved";
            let (blocks, links) = page_blocks_links(p);
            let mut meta = if saved {
                "📌 saved to memory".into()
            } else {
                format!("{} link{} on page", links.len(), if links.len() == 1 { "" } else { "s" })
            };
            if json_flag(p, "salvaged") {
                meta.push_str(" · salvaged from embedded data");
            }
            let crumb = cap_crumb(&title);
            OccipitalRender {
                mode: "page".into(), title, url, meta, badge, blocks, links,
                crumb_label: crumb, crumb_url: json_str(p, "url"),
            }
        }

        // An interaction result is a page payload plus what the agent DID —
        // same reader layout, the meta line shows the hands.
        "click" => {
            let url = json_str(p, "url");
            let title = {
                let t = json_str(p, "title");
                if t.is_empty() { url.clone() } else { t }
            };
            let (blocks, links) = page_blocks_links(p);
            let mut meta = format!(
                "clicked {} → {}",
                json_str(p, "element"),
                json_str(p, "target_url")
            );
            if let Some(s) = p.get("status").and_then(|x| x.as_u64()) {
                meta.push_str(&format!(" · HTTP {s}"));
            }
            if json_flag(p, "salvaged") {
                meta.push_str(" · salvaged");
            }
            let crumb = cap_crumb(&format!("click: {title}"));
            OccipitalRender {
                mode: "click".into(), title, url, meta, badge, blocks, links,
                crumb_label: crumb, crumb_url: json_str(p, "url"),
            }
        }

        "submit" => {
            let url = json_str(p, "url");
            let title = {
                let t = json_str(p, "title");
                if t.is_empty() { url.clone() } else { t }
            };
            let (blocks, links) = page_blocks_links(p);
            let form = p.get("form").and_then(|x| x.as_u64()).unwrap_or(0);
            let sent: Vec<String> = p
                .get("sent")
                .and_then(|s| s.as_array())
                .map(|arr| {
                    arr.iter()
                        .take(3)
                        .map(|f| format!("{}={}", json_str(f, "name"), json_str(f, "value")))
                        .collect()
                })
                .unwrap_or_default();
            let mut meta = format!(
                "form#{form} {} {}",
                json_str(p, "method").to_uppercase(),
                json_str(p, "action")
            );
            if !sent.is_empty() {
                meta.push_str(&format!(" — {}", sent.join(" · ")));
            }
            if let Some(s) = p.get("status").and_then(|x| x.as_u64()) {
                meta.push_str(&format!(" · HTTP {s}"));
            }
            if json_flag(p, "salvaged") {
                meta.push_str(" · salvaged");
            }
            let crumb = cap_crumb(&format!("form: {title}"));
            OccipitalRender {
                mode: "submit".into(), title, url, meta, badge, blocks, links,
                crumb_label: crumb, crumb_url: json_str(p, "url"),
            }
        }

        // The element registry: links (with their click ordinals) + forms as
        // rows. Agent-facing data, human-legible list — no page body.
        "dom" => {
            let url = json_str(p, "url");
            let title = {
                let t = json_str(p, "title");
                if t.is_empty() { url.clone() } else { t }
            };
            let mut links: Vec<(String, String, String, String)> = p
                .get("links")
                .and_then(|l| l.as_array())
                .map(|arr| {
                    arr.iter()
                        .take(60)
                        .map(|l| {
                            let u = json_str(l, "url");
                            let t = json_str(l, "text");
                            let label = if t.trim().is_empty() { u.clone() } else { t };
                            let idx = l.get("idx").and_then(|x| x.as_u64()).unwrap_or(0);
                            (label, u, String::new(), format!("#{idx}"))
                        })
                        .filter(|(_, u, _, _)| !u.is_empty())
                        .collect()
                })
                .unwrap_or_default();
            let n_links = links.len();
            let forms = p
                .get("forms")
                .and_then(|f| f.as_array())
                .cloned()
                .unwrap_or_default();
            for f in forms.iter().take(20) {
                let idx = f.get("idx").and_then(|x| x.as_u64()).unwrap_or(0);
                let fields: Vec<String> = f
                    .get("fields")
                    .and_then(|x| x.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter(|fd| json_str(fd, "kind") != "hidden")
                            .take(4)
                            .map(|fd| format!("{} \"{}\"", json_str(fd, "kind"), json_str(fd, "name")))
                            .collect()
                    })
                    .unwrap_or_default();
                let mut detail = fields.join(" · ");
                if let Some(s) = f.get("submit").and_then(|x| x.as_str()) {
                    if !detail.is_empty() {
                        detail.push_str(" · ");
                    }
                    detail.push_str(&format!("submit \"{s}\""));
                }
                // url stays empty — a form row is an affordance to read, not a
                // link to steer to (LinkRow ignores clicks on an empty url).
                links.push((
                    format!("form#{idx} → {} {}", json_str(f, "method").to_uppercase(), json_str(f, "action")),
                    String::new(),
                    detail,
                    "form".into(),
                ));
            }
            let n_forms = forms.len();
            let mut meta = format!(
                "{n_links} link{} · {n_forms} form{}",
                if n_links == 1 { "" } else { "s" },
                if n_forms == 1 { "" } else { "s" },
            );
            if json_flag(p, "snapshot") {
                meta.push_str(" · snapshot held");
            }
            if json_flag(p, "js_required") {
                meta.push_str(" · needs JS");
            } else if json_flag(p, "salvaged") {
                meta.push_str(" · salvaged");
            }
            let crumb = cap_crumb(&format!("dom: {title}"));
            OccipitalRender {
                mode: "dom".into(), title, url, meta, badge, blocks: Vec::new(), links,
                crumb_label: crumb, crumb_url: json_str(p, "url"),
            }
        }
        "results" => {
            let query = json_str(p, "query");
            let provider = json_str(p, "provider");
            let links: Vec<(String, String, String, String)> = p
                .get("results")
                .and_then(|r| r.as_array())
                .map(|arr| {
                    arr.iter()
                        .take(60)
                        .map(|r| {
                            let u = json_str(r, "url");
                            let t = json_str(r, "title");
                            let label = if t.trim().is_empty() { u.clone() } else { t };
                            let rank = r.get("rank").and_then(|x| x.as_u64()).unwrap_or(0);
                            (label, u, json_str(r, "snippet"), format!("#{}", rank + 1))
                        })
                        .collect()
                })
                .unwrap_or_default();
            let meta = format!(
                "{}{} result{}",
                if provider.is_empty() { String::new() } else { format!("{provider} · ") },
                links.len(),
                if links.len() == 1 { "" } else { "s" }
            );
            OccipitalRender {
                mode: "results".into(),
                title: query.clone(),
                url: String::new(),
                meta, badge,
                blocks: Vec::new(),
                links,
                crumb_label: cap_crumb(&format!("find: {query}")),
                crumb_url: String::new(),
            }
        }
        "recall" => {
            let query = json_str(p, "query");
            let links: Vec<(String, String, String, String)> = p
                .get("hits")
                .and_then(|h| h.as_array())
                .map(|arr| {
                    arr.iter()
                        .take(60)
                        .map(|h| {
                            let u = json_str(h, "url");
                            let t = json_str(h, "title");
                            let label = if t.trim().is_empty() { u.clone() } else { t };
                            let badge = h
                                .get("score")
                                .and_then(|s| s.as_f64())
                                .map(|s| format!("{s:.2}"))
                                .unwrap_or_else(|| "kw".into());
                            (label, u, json_str(h, "snippet"), badge)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let meta = format!("{} memory hit{}", links.len(), if links.len() == 1 { "" } else { "s" });
            OccipitalRender {
                mode: "recall".into(),
                title: query.clone(),
                url: String::new(),
                meta,
                badge: String::new(),
                blocks: Vec::new(),
                links,
                crumb_label: cap_crumb(&format!("mem: {query}")),
                crumb_url: String::new(),
            }
        }

        // The knowledge web: a curated page's neighbours as rows — the shared
        // terms (the edge label) lead the detail line, the overlap score is
        // the chip. An empty neighbourhood explains itself via the meta.
        "related" => {
            let title = {
                let t = json_str(p, "title");
                if t.is_empty() { json_str(p, "url") } else { t }
            };
            let links: Vec<(String, String, String, String)> = p
                .get("related")
                .and_then(|r| r.as_array())
                .map(|arr| {
                    arr.iter()
                        .take(60)
                        .map(|r| {
                            let u = json_str(r, "url");
                            let t = json_str(r, "title");
                            let label = if t.trim().is_empty() { u.clone() } else { t };
                            let shared: Vec<String> = r
                                .get("shared_entities")
                                .and_then(|a| a.as_array())
                                .into_iter()
                                .flatten()
                                .chain(r.get("shared_tags").and_then(|a| a.as_array()).into_iter().flatten())
                                .filter_map(|v| v.as_str().map(String::from))
                                .collect();
                            let mut detail = json_str(r, "summary_head");
                            if !shared.is_empty() {
                                detail = format!("🏷 {} — {detail}", shared.join(", "));
                            }
                            let score = r
                                .get("score")
                                .and_then(|s| s.as_f64())
                                .map(|s| format!("{s:.1}"))
                                .unwrap_or_default();
                            (label, u, detail, score)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let total = p.get("distilled_total").and_then(|t| t.as_u64()).unwrap_or(0);
            let meta = format!(
                "{} connected page{} · {total} distilled in store",
                links.len(),
                if links.len() == 1 { "" } else { "s" }
            );
            let crumb = cap_crumb(&format!("related: {title}"));
            OccipitalRender {
                mode: "related".into(),
                title,
                url: json_str(p, "url"),
                meta,
                badge: String::new(),
                blocks: Vec::new(),
                links,
                crumb_label: crumb,
                crumb_url: json_str(p, "url"),
            }
        }

        // A distillation is curated knowledge — render each page as a card
        // (title, summary, key-point bullets, a tags/entities line), with the
        // source pages as steerable link rows. Failures and the undistilled
        // backlog are surfaced honestly in the meta + a warning block.
        "distill" => {
            let empty = Vec::new();
            let distilled = p.get("distilled").and_then(|d| d.as_array()).unwrap_or(&empty);
            let failed = p.get("failed").and_then(|f| f.as_array()).unwrap_or(&empty);
            let remaining = p.get("remaining").and_then(|r| r.as_u64()).unwrap_or(0);
            let join = |d: &Value, key: &str| -> String {
                d.get(key)
                    .and_then(|a| a.as_array())
                    .map(|a| a.iter().filter_map(|v| v.as_str()).collect::<Vec<_>>().join(", "))
                    .unwrap_or_default()
            };

            let mut blocks: Vec<BlockPlan> = Vec::new();
            let mut links: Vec<LinkPlan> = Vec::new();
            for (i, d) in distilled.iter().enumerate() {
                let url = json_str(d, "url");
                let title = {
                    let t = json_str(d, "title");
                    if t.is_empty() { url.clone() } else { t }
                };
                if i > 0 {
                    blocks.push(("rule".into(), String::new(), 0));
                }
                blocks.push(("h2".into(), title.clone(), 0));
                let summary = json_str(d, "summary");
                if !summary.is_empty() {
                    blocks.push(("p".into(), summary.clone(), 0));
                }
                for kp in d.get("key_points").and_then(|k| k.as_array()).into_iter().flatten() {
                    if let Some(s) = kp.as_str() {
                        blocks.push(("bullet".into(), s.to_string(), 0));
                    }
                }
                let (tags, entities) = (join(d, "tags"), join(d, "entities"));
                let mut tagline = String::new();
                if !tags.is_empty() {
                    tagline = format!("🏷 {tags}");
                }
                if !entities.is_empty() {
                    if !tagline.is_empty() {
                        tagline.push_str(" · ");
                    }
                    tagline.push_str(&entities);
                }
                if !tagline.is_empty() {
                    blocks.push(("quote".into(), tagline, 0));
                }
                if !url.is_empty() {
                    let cached = d.get("from_cache").and_then(|b| b.as_bool()).unwrap_or(false);
                    let chip = if cached { "cache".into() } else { json_str(d, "backend") };
                    let detail: String = summary.chars().take(160).collect();
                    links.push((title, url, detail, chip));
                }
            }
            for f in failed {
                blocks.push((
                    "quote".into(),
                    format!("⚠ {} — {}", json_str(f, "url"), json_str(f, "error")),
                    0,
                ));
            }
            if distilled.is_empty() && failed.is_empty() {
                blocks.push((
                    "quote".into(),
                    "Nothing to distill — every cached page is already curated.".into(),
                    0,
                ));
            }

            let mut meta = format!(
                "{} page{} distilled",
                distilled.len(),
                if distilled.len() == 1 { "" } else { "s" }
            );
            if !failed.is_empty() {
                meta.push_str(&format!(" · {} failed", failed.len()));
            }
            if remaining > 0 {
                meta.push_str(&format!(" · {remaining} still undistilled"));
            }

            // A single-page distill gets page-like identity: its title/url up
            // top, freshness as the badge, and provenance in the meta.
            let (title, url, badge) = if let [d] = distilled.as_slice() {
                let u = json_str(d, "url");
                let t = {
                    let t = json_str(d, "title");
                    if t.is_empty() { u.clone() } else { t }
                };
                let cached = d.get("from_cache").and_then(|b| b.as_bool()).unwrap_or(false);
                if cached {
                    meta.push_str(" · already current (no LLM spend)");
                } else {
                    let model = json_str(d, "model");
                    if !model.is_empty() {
                        meta.push_str(&format!(" · {model}"));
                    }
                }
                (t, u, if cached { "cache" } else { "live" }.to_string())
            } else {
                (
                    format!(
                        "Distilled {} page{}",
                        distilled.len(),
                        if distilled.len() == 1 { "" } else { "s" }
                    ),
                    String::new(),
                    String::new(),
                )
            };
            let crumb = cap_crumb(&format!("distill: {title}"));
            OccipitalRender {
                mode: "distill".into(),
                title,
                url: url.clone(),
                meta,
                badge,
                blocks,
                links,
                crumb_label: crumb,
                crumb_url: url,
            }
        }

        // Unreachable while the `occipital_payload` whitelist and these arms
        // stay in sync. If they drift, say so — the old `_ => recall` wildcard
        // silently rendered every new kind as "0 memory hits" (the two-places
        // trap), which is exactly the failure this arm exists to make visible.
        other => OccipitalRender {
            mode: "page".into(),
            title: format!("unrenderable payload: kind \"{other}\""),
            url: String::new(),
            meta: "the reader has no renderer for this kind — the gate and the render arms have drifted".into(),
            badge: String::new(),
            blocks: Vec::new(),
            links: Vec::new(),
            crumb_label: cap_crumb(other),
            crumb_url: String::new(),
        },
    }
}

/// Apply a built render plan to the reader window (Slint thread only): set the
/// scalars, rebuild the block/link models, push the trail breadcrumb, and reveal
/// the window the first time APEX browses (unless the user has closed it).
pub(crate) fn apply_occipital_render(ui: &AppWindow, r: OccipitalRender) {
    let blocks: Vec<ReaderBlock> = r
        .blocks
        .into_iter()
        .map(|(kind, text, depth)| ReaderBlock {
            kind: kind.into(),
            text: text.into(),
            depth,
        })
        .collect();
    let links: Vec<ReaderLink> = r
        .links
        .into_iter()
        .map(|(label, url, detail, badge)| ReaderLink {
            label: label.into(),
            url: url.into(),
            detail: detail.into(),
            badge: badge.into(),
        })
        .collect();

    ui.set_occipital_mode(r.mode.into());
    ui.set_occipital_title(r.title.into());
    ui.set_occipital_url(r.url.into());
    ui.set_occipital_meta(r.meta.into());
    ui.set_occipital_badge(r.badge.into());
    ui.set_occipital_blocks(slint::ModelRc::from(Rc::new(slint::VecModel::from(blocks))));
    ui.set_occipital_links(slint::ModelRc::from(Rc::new(slint::VecModel::from(links))));

    // Trail breadcrumb (newest last, cap 8; skip an immediate repeat).
    OCCIPITAL_TRAIL.with(|t| {
        if let Some(model) = t.borrow(UiThread::current()).as_ref() {
            let crumb = ReaderLink {
                label: r.crumb_label.into(),
                url: r.crumb_url.into(),
                detail: "".into(),
                badge: "".into(),
            };
            let dup = model
                .row_count()
                .checked_sub(1)
                .and_then(|i| model.row_data(i))
                .map(|l| l.label == crumb.label)
                .unwrap_or(false);
            if !dup {
                model.push(crumb);
                while model.row_count() > 8 {
                    model.remove(0);
                }
            }
        }
    });

    ui.set_occipital_scroll_tick(ui.get_occipital_scroll_tick() + 1);

    // Reveal the reader the first time APEX browses — an agent act through the
    // SAME latch-aware path as ui_open (A3: the standalone suppress flag folded
    // into the generalized latch): a user-closed reader stays closed until the
    // user re-invites it from the menu. Quiet — auto-reveal never toasted.
    WINDOWS.with(|w| {
        if let Some(model) = w.borrow(UiThread::current()).as_ref() {
            if wm_index_by_kind(model, AppKind::Occipital).is_none() {
                agent_open_window(ui, model, AppKind::Occipital, false);
            }
        }
    });
}

/// Sample render for `APEX_OCCIPITAL_DEMO` (page|results|recall|dom|click|submit|distill|related)
/// — lets the reader window be verified via the snapshot server with no agentd /
/// no network. The samples mirror the real Occipital payload shapes.
pub(crate) fn occipital_demo_render(mode: &str) -> OccipitalRender {
    let payload = match mode.trim() {
        "dom" => serde_json::json!({
            "kind": "dom", "url": "https://www.raspberrypi.com/products/raspberry-pi-5/",
            "title": "Raspberry Pi 5", "from_cache": true, "snapshot": true,
            "salvaged": false, "js_required": false, "content_hash": "abc123",
            "links": [
                {"idx": 1, "text": "official 27W PD supply", "url": "https://www.raspberrypi.com/products/27w-power-supply/"},
                {"idx": 2, "text": "product page", "url": "https://www.raspberrypi.com/products/raspberry-pi-5/"}
            ],
            "forms": [
                {"idx": 1, "action": "https://www.raspberrypi.com/search", "method": "get",
                 "fields": [{"name": "q", "kind": "search", "label": "Search"}], "submit": "Go"}
            ]
        }),
        "click" => serde_json::json!({
            "kind": "click", "element": "link:1",
            "source_url": "https://www.raspberrypi.com/products/raspberry-pi-5/",
            "target_url": "https://www.raspberrypi.com/products/27w-power-supply/",
            "url": "https://www.raspberrypi.com/products/27w-power-supply/",
            "title": "27W USB-C Power Supply", "from_cache": false, "status": null,
            "markdown": "# 27W USB-C Power Supply\n\nThe official Raspberry Pi 27W USB-C PD supply delivers **5V/5A** for full Pi 5 performance and peripheral power.\n\n[form#1 → GET https://www.raspberrypi.com/search — search \"q\" · submit \"Go\"]",
            "links": [{"text": "Raspberry Pi 5", "url": "https://www.raspberrypi.com/products/raspberry-pi-5/"}],
            "forms": [
                {"idx": 1, "action": "https://www.raspberrypi.com/search", "method": "get",
                 "fields": [{"name": "q", "kind": "search"}], "submit": "Go"}
            ],
            "salvaged": false, "js_required": false, "content_hash": "def456"
        }),
        "submit" => serde_json::json!({
            "kind": "submit", "source_url": "https://www.raspberrypi.com/",
            "form": 1, "action": "https://www.raspberrypi.com/search", "method": "get",
            "sent": [{"name": "q", "value": "pi 5 power delivery"}], "status": null, "cached": false,
            "url": "https://www.raspberrypi.com/search?q=pi+5+power+delivery",
            "title": "Search — pi 5 power delivery",
            "markdown": "## Results\n\n- [Raspberry Pi 5](https://www.raspberrypi.com/products/raspberry-pi-5/) — the board itself\n- [27W Power Supply](https://www.raspberrypi.com/products/27w-power-supply/) — the official 5V/5A PD supply",
            "links": [
                {"text": "Raspberry Pi 5", "url": "https://www.raspberrypi.com/products/raspberry-pi-5/"},
                {"text": "27W Power Supply", "url": "https://www.raspberrypi.com/products/27w-power-supply/"}
            ],
            "forms": [], "salvaged": false, "js_required": false, "content_hash": "ghi789"
        }),
        "results" => serde_json::json!({
            "kind": "results", "query": "raspberry pi 5 power delivery",
            "provider": "duckduckgo", "count": 3, "from_cache": false,
            "results": [
                {"title": "Raspberry Pi 5 — 27W Power Supply", "url": "https://www.raspberrypi.com/products/27w-power-supply/", "snippet": "The official 27W USB-C PD supply delivers 5V/5A for full Pi 5 performance and peripheral power.", "rank": 0},
                {"title": "Pi 5 USB-C PD requirements", "url": "https://forums.raspberrypi.com/viewtopic.php?t=357789", "snippet": "Without a 5V/5A PD source the firmware caps downstream USB to 600mA.", "rank": 1},
                {"title": "USB-C PD trigger boards explained", "url": "https://example.com/pd-trigger", "snippet": "A PD trigger negotiates a fixed 5V/5A profile from any compliant USB-C PD brick.", "rank": 2}
            ]
        }),
        "recall" => serde_json::json!({
            "kind": "recall", "query": "pi power delivery", "count": 2,
            "hits": [
                {"url": "https://www.raspberrypi.com/products/27w-power-supply/", "title": "Pi 5 27W PSU", "snippet": "5V/5A USB-C PD — the official supply.", "score": 0.83},
                {"url": "https://forums.raspberrypi.com/viewtopic.php?t=357789", "title": "PD requirements thread", "snippet": "Caps peripherals without 5A.", "score": null}
            ]
        }),
        "related" => serde_json::json!({
            "kind": "related", "url": "https://www.raspberrypi.com/products/raspberry-pi-5/",
            "title": "Raspberry Pi 5", "count": 2, "distilled_total": 7,
            "related": [
                {"url": "https://www.raspberrypi.com/products/27w-power-supply/",
                 "title": "27W Power Supply",
                 "summary_head": "The official 27W USB-C PD supply delivers the 5V/5A profile the Pi 5 needs.",
                 "score": 5.0, "shared_entities": ["Raspberry Pi 5", "USB-C PD"], "shared_tags": ["raspberry-pi"]},
                {"url": "https://forums.raspberrypi.com/viewtopic.php?t=357789",
                 "title": "PD requirements thread",
                 "summary_head": "Without a 5V/5A PD source the firmware caps downstream USB current.",
                 "score": 1.0, "shared_entities": [], "shared_tags": ["power"]}
            ]
        }),
        "distill" => serde_json::json!({
            "kind": "distill", "count": 2,
            "distilled": [
                {"url": "https://www.raspberrypi.com/products/raspberry-pi-5/",
                 "title": "Raspberry Pi 5",
                 "summary": "The Raspberry Pi 5 is a quad-core Cortex-A76 single-board computer at 2.4GHz with up to 16GB RAM. It requires a 5V/5A USB-C PD supply for full performance.",
                 "key_points": ["BCM2712 quad-core Cortex-A76 @ 2.4GHz", "Up to 16GB LPDDR4X RAM", "Needs 27W (5V/5A) USB-C PD for full peripheral power"],
                 "entities": ["Raspberry Pi 5", "BCM2712", "VideoCore VII"],
                 "tags": ["raspberry-pi", "sbc", "hardware"],
                 "model": "llama3.2", "backend": "ollama", "from_cache": false},
                {"url": "https://www.raspberrypi.com/products/27w-power-supply/",
                 "title": "27W Power Supply",
                 "summary": "The official 27W USB-C PD supply delivers the 5V/5A profile the Pi 5 needs; without it downstream USB current is capped.",
                 "key_points": ["5V/5A fixed PD profile", "Firmware caps USB to 600mA on weaker supplies"],
                 "entities": ["USB-C PD"],
                 "tags": ["power", "raspberry-pi"],
                 "model": "llama3.2", "backend": "cache", "from_cache": true}
            ],
            "failed": [{"url": "https://example.com/spa", "error": "page needs JavaScript — nothing to distill"}],
            "remaining": 3
        }),
        _ => serde_json::json!({
            "kind": "page", "url": "https://www.raspberrypi.com/products/raspberry-pi-5/",
            "from_cache": true, "title": "Raspberry Pi 5",
            "markdown": "# Raspberry Pi 5\n\nThe **Raspberry Pi 5** is the latest single-board computer, delivering a *significant* performance uplift over the Pi 4.\n\n## Specifications\n\n- Broadcom BCM2712 quad-core Cortex-A76 @ 2.4GHz\n- VideoCore VII GPU\n- Up to 16GB LPDDR4X RAM\n\n## Power\n\nUse the [official 27W PD supply](https://www.raspberrypi.com/products/27w-power-supply/) for full performance.\n\n> A 5V/5A USB-C PD source is required to power peripherals at full current.\n\n```\nvcgencmd measure_temp\n```\n\n---\n\nMore on the [product page](https://www.raspberrypi.com/products/raspberry-pi-5/).",
            "links": [
                {"text": "official 27W PD supply", "url": "https://www.raspberrypi.com/products/27w-power-supply/"},
                {"text": "product page", "url": "https://www.raspberrypi.com/products/raspberry-pi-5/"}
            ],
            "content_hash": "abc123"
        }),
    };
    build_occipital_render(&payload)
}

pub(crate) fn wire_occipital(ui: &AppWindow, shared: &SharedCtx) {
    let tx = &shared.ws_tx;
    let tx_occ = tx.clone();
    let occ_weak = ui.as_weak();
    ui.on_occipital_steer(move |url| {
        let url = url.trim().to_string();
        if url.is_empty() {
            return;
        }
        clear_face_hold();
        maybe_push_time_divider();
        push_message(MessageItem {
            role: "user".into(),
            text: format!("🧭 go here: {url}").into(),
            ..Default::default()
        });
        let text = format!(
            "(navigation) Go here next: {url}\n\nFetch and read it with web_fetch, then continue."
        );
        let frame = serde_json::json!({ "type": "user_prompt", "text": text }).to_string();
        tx_occ.send(frame).ok();
        if let Some(ui) = occ_weak.upgrade() {
            bump_scroll(&ui);
        }
    });
}

// ── U6: Interactive Fabrica, Mandala Inspector, Evidence & Schedules (`UB-17`) ──

#[derive(Clone, Debug)]
pub(crate) struct FabricaCellPlan {
    pub(crate) mandala_id: i32,
    pub(crate) depth: i32,
    pub(crate) kind: String,
    pub(crate) state: String,
    pub(crate) addr: String,
    pub(crate) form: String,
    pub(crate) headline: String,
    pub(crate) task: String,
    pub(crate) badges: String,
    pub(crate) k_stall: bool,
    pub(crate) orbit_council: String,
    pub(crate) worker_id: i32,
    pub(crate) session_id: String,
    pub(crate) can_cancel: bool,
    pub(crate) can_close_mandala: bool,
}

fn is_terminal_cell_state(s: &str) -> bool {
    matches!(s, "done" | "failed" | "cancelled" | "closed")
}

/// Pure projection of `GET /api/fabrica` into `(summary, slots_label, Vec<FabricaCellPlan>)`.
pub(crate) fn build_fabrica_inspector_cells(
    doc: &Value,
    now_epoch: u64,
) -> (String, String, Vec<FabricaCellPlan>) {
    let empty = Vec::new();
    let mandalas = doc["mandalas"].as_array().unwrap_or(&empty);
    let workers = doc["workers"].as_array().unwrap_or(&empty);
    let slots_used = doc["slots_used"].as_u64().unwrap_or(0);
    let slots_cap = doc["slots_cap"].as_u64().unwrap_or(0);
    let slots_label = if slots_cap > 0 {
        format!("SLOTS {slots_used}/{slots_cap}")
    } else {
        String::new()
    };

    let mut worker_by_id: std::collections::HashMap<u64, &Value> = std::collections::HashMap::new();
    for w in workers {
        if let Some(id) = w["worker_id"].as_u64().or_else(|| w["id"].as_u64()) {
            worker_by_id.insert(id, w);
        }
    }

    let mut claimed_workers: std::collections::HashSet<u64> = std::collections::HashSet::new();
    let mut cells_out: Vec<FabricaCellPlan> = Vec::new();
    let mut open_total = 0u64;

    for m in mandalas {
        let mid = m["mandala"].as_u64().unwrap_or(0);
        let state = m["state"].as_str().unwrap_or("open").to_string();
        let open = m["open_cells"].as_u64().unwrap_or(0);
        open_total += open;
        let lattice = m["lattice"].as_str().unwrap_or("?");
        let budget = m["cells_budget"].as_u64().unwrap_or(64);
        let mut head = format!("☸ Mandala #{mid} · {lattice} · {state} · {open}/{budget} open");
        if let Some(e) = m["epoch"].as_u64().filter(|&e| e > 0) {
            head.push_str(&format!(" · epoch {e}"));
        }
        if let Some(fp) = m["fingerprint"].as_str().filter(|s| !s.is_empty()) {
            head.push_str(&format!(" ({fp})"));
        }
        if let Some(o) = m["orbits"].as_u64().filter(|&o| o > 0) {
            head.push_str(&format!(" · ⚠ {o} orbit(s)"));
        }
        let mut m_badges = Vec::new();
        if let Some(repo) = m["repo"].as_str().filter(|s| !s.is_empty()) {
            m_badges.push(format!("git: {repo}"));
        }
        if let Some(ver) = m["verify"].as_str().filter(|s| !s.is_empty()) {
            m_badges.push(format!("verify: `{}`", trunc_chars(ver, 56)));
        }
        cells_out.push(FabricaCellPlan {
            mandala_id: mid as i32,
            depth: 0,
            kind: "mandala".into(),
            state: state.clone(),
            addr: format!("mandala #{mid}"),
            form: lattice.into(),
            headline: head,
            task: m["objective"].as_str().unwrap_or("").to_string(),
            badges: m_badges.join("  ·  "),
            k_stall: false,
            orbit_council: String::new(),
            worker_id: 0,
            session_id: String::new(),
            can_cancel: false,
            can_close_mandala: open == 0 && state != "closed",
        });

        if let Some(census) = m["census"].as_object() {
            if !census.is_empty() {
                let line = census
                    .iter()
                    .map(|(k, v)| format!("{k}×{v}"))
                    .collect::<Vec<_>>()
                    .join("  ");
                cells_out.push(FabricaCellPlan {
                    mandala_id: mid as i32,
                    depth: 1,
                    kind: "note".into(),
                    state: String::new(),
                    addr: String::new(),
                    form: String::new(),
                    headline: format!("census: {line}"),
                    task: String::new(),
                    badges: String::new(),
                    k_stall: false,
                    orbit_council: String::new(),
                    worker_id: 0,
                    session_id: String::new(),
                    can_cancel: false,
                    can_close_mandala: false,
                });
            }
        }

        let orbit_cid = m["orbit_council"].as_str().unwrap_or("").to_string();
        let orbit_syn = m["orbit_synthesis"].as_str().unwrap_or("");
        if !orbit_cid.is_empty() || !orbit_syn.is_empty() {
            let syn_line = if orbit_syn.is_empty() {
                format!("Orbit deliberation convened ({orbit_cid})")
            } else {
                format!("council: {}", trunc_chars(orbit_syn, 160))
            };
            cells_out.push(FabricaCellPlan {
                mandala_id: mid as i32,
                depth: 1,
                kind: "note".into(),
                state: "orbit".into(),
                addr: String::new(),
                form: String::new(),
                headline: syn_line,
                task: String::new(),
                badges: String::new(),
                k_stall: false,
                orbit_council: orbit_cid,
                worker_id: 0,
                session_id: String::new(),
                can_cancel: false,
                can_close_mandala: false,
            });
        }

        for c in m["cells"].as_array().unwrap_or(&empty) {
            let addr = c["addr"].as_str().unwrap_or("?").to_string();
            let depth = addr.matches('.').count() as i32 + 1;
            let form = c["form"].as_str().unwrap_or("spine").to_string();
            let wid_opt = c["worker"].as_u64();
            if let Some(wid) = wid_opt {
                claimed_workers.insert(wid);
            }
            let joined_wk = wid_opt.and_then(|wid| worker_by_id.get(&wid).copied());

            let live_state = c["worker_state"]
                .as_str()
                .or_else(|| joined_wk.and_then(|w| w["state"].as_str()))
                .unwrap_or_else(|| c["state"].as_str().unwrap_or("open"))
                .to_string();

            let session_id = c["session"]
                .as_str()
                .map(str::to_string)
                .or_else(|| c["session"].as_u64().map(|n| n.to_string()))
                .or_else(|| {
                    joined_wk.and_then(|w| {
                        w["session"]
                            .as_str()
                            .map(str::to_string)
                            .or_else(|| w["session"].as_u64().map(|n| n.to_string()))
                    })
                })
                .filter(|s| s != "0")
                .unwrap_or_default();

            let task = c["summary"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| format!("✓ {s}"))
                .or_else(|| {
                    c["task"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .or_else(|| {
                    joined_wk
                        .and_then(|w| w["task"].as_str())
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                })
                .unwrap_or_default();

            let mut head = format!("{addr} · {form} · {live_state}");
            if let Some(wid) = wid_opt {
                head.push_str(&format!(" · w{wid}"));
            }
            if let Some(node) = c["node"].as_str().filter(|s| !s.is_empty()) {
                head.push_str(&format!(" @ {node}"));
                if let Some(body) = c["body"].as_str().filter(|s| !s.is_empty()) {
                    head.push_str(&format!(" ({body})"));
                }
            }

            let mut badges = Vec::new();
            if let Some(b) = c["batch"]
                .as_u64()
                .or_else(|| joined_wk.and_then(|w| w["batch"].as_u64()))
            {
                badges.push(format!("batch {b}"));
            }
            if let Some(st) = c["step"]
                .as_u64()
                .or_else(|| joined_wk.and_then(|w| w["step"].as_u64()))
            {
                let left = c["steps_left"].as_u64().unwrap_or(0);
                if left > 0 {
                    badges.push(format!("step {st} (budget {left})"));
                } else {
                    badges.push(format!("step {st}"));
                }
            }
            if c["barrier_opened"].as_bool() == Some(true) {
                badges.push("✓ barrier open".into());
            } else if let Some(bt) = c["barrier_timeout_s"].as_u64() {
                if !is_terminal_cell_state(&live_state) {
                    let created = c["created_epoch"].as_u64().unwrap_or(0);
                    if created > 0 && now_epoch > 0 {
                        let deadline = created.saturating_add(bt);
                        let rem = deadline.saturating_sub(now_epoch);
                        badges.push(format!("⏳ barrier {}m{}s", rem / 60, rem % 60));
                    } else {
                        badges.push(format!("⏳ barrier {bt}s"));
                    }
                }
            }
            let hist_vec: Vec<u64> = c["measure_history"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_u64()).collect())
                .unwrap_or_default();
            if !hist_vec.is_empty() {
                let trail = hist_vec
                    .iter()
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join("→");
                badges.push(format!("m {trail}"));
            } else if let Some(mcmd) = c["measure"].as_str().filter(|s| !s.is_empty()) {
                badges.push(format!("measure: `{}`", trunc_chars(mcmd, 32)));
            }
            if c["voucher"].as_bool() == Some(true) {
                badges.push("🎫 voucher".into());
            }
            if let Some(rp) = c["reparented_to"].as_str().filter(|s| !s.is_empty()) {
                badges.push(format!("⤴ reparented {rp}"));
            }

            let k_stall = c["k_stall"].as_bool().unwrap_or_else(|| {
                let n = hist_vec.len();
                n >= 3 && hist_vec[n - 1] >= hist_vec[n - 2] && hist_vec[n - 2] >= hist_vec[n - 3]
            });

            let kind = if matches!(form.as_str(), "gate" | "diamond" | "forge" | "mandala") {
                "gate"
            } else {
                "cell"
            };
            let wid_i32 = wid_opt.unwrap_or(0) as i32;
            let can_cancel = wid_i32 > 0 && !is_terminal_cell_state(&live_state);

            cells_out.push(FabricaCellPlan {
                mandala_id: mid as i32,
                depth,
                kind: kind.into(),
                state: live_state,
                addr: format!("M{mid}:{addr}"),
                form,
                headline: head,
                task,
                badges: badges.join(" · "),
                k_stall,
                orbit_council: String::new(),
                worker_id: wid_i32,
                session_id,
                can_cancel,
                can_close_mandala: false,
            });
        }
    }

    // Surface standalone (non-Mandala) Fabrica workers too so plain `task_fanout` batches are inspectable!
    let mut standalone: Vec<&Value> = workers
        .iter()
        .filter(|w| {
            let wid = w["worker_id"]
                .as_u64()
                .or_else(|| w["id"].as_u64())
                .unwrap_or(0);
            wid > 0 && !claimed_workers.contains(&wid)
        })
        .collect();
    standalone.sort_by_key(|w| {
        w["worker_id"]
            .as_u64()
            .or_else(|| w["id"].as_u64())
            .unwrap_or(0)
    });
    if !standalone.is_empty() {
        cells_out.push(FabricaCellPlan {
            mandala_id: 0,
            depth: 0,
            kind: "mandala".into(),
            state: "open".into(),
            addr: "workers".into(),
            form: "batch".into(),
            headline: format!("⚙ Standalone Fabrica Workers ({})", standalone.len()),
            task: String::new(),
            badges: String::new(),
            k_stall: false,
            orbit_council: String::new(),
            worker_id: 0,
            session_id: String::new(),
            can_cancel: false,
            can_close_mandala: false,
        });
        for w in standalone {
            let wid = w["worker_id"]
                .as_u64()
                .or_else(|| w["id"].as_u64())
                .unwrap_or(0);
            let batch = w["batch"].as_u64().unwrap_or(0);
            let st = w["state"].as_str().unwrap_or("queued").to_string();
            let sid = w["session"]
                .as_str()
                .map(str::to_string)
                .or_else(|| w["session"].as_u64().map(|n| n.to_string()))
                .filter(|s| s != "0")
                .unwrap_or_default();
            let node_part = w["node"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|n| format!(" @ {n}"))
                .unwrap_or_default();
            let task = w["summary"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(|s| format!("✓ {s}"))
                .or_else(|| w["task"].as_str().map(str::to_string))
                .unwrap_or_default();
            cells_out.push(FabricaCellPlan {
                mandala_id: 0,
                depth: 1,
                kind: "cell".into(),
                state: st.clone(),
                addr: format!("w{wid}"),
                form: "worker".into(),
                headline: format!("w{wid} · batch {batch} · {st}{node_part}"),
                task,
                badges: w["step"]
                    .as_u64()
                    .map(|s| format!("step {s}"))
                    .unwrap_or_default(),
                k_stall: false,
                orbit_council: String::new(),
                worker_id: wid as i32,
                session_id: sid,
                can_cancel: !is_terminal_cell_state(&st),
                can_close_mandala: false,
            });
        }
    }

    let summary = if mandalas.is_empty() && workers.is_empty() {
        String::new()
    } else {
        format!(
            "{} mandala(s) · {} open cell(s) · {} worker(s)",
            mandalas.len(),
            open_total,
            workers.len()
        )
    };
    (summary, slots_label, cells_out)
}

/// Format an `agents/<id>.json` evidence JSON payload for the Evidence drawer.
pub(crate) fn format_evidence_drawer(doc: &Value) -> String {
    let ev = doc.get("evidence").unwrap_or(doc);
    let mut out = String::new();
    if let Some(st) = ev["state"].as_str() {
        out.push_str(&format!("State:     {st}\n"));
    }
    if let Some(task) = ev["task"].as_str() {
        out.push_str(&format!("Task:      {task}\n"));
    }
    if let Some(sum) = ev["summary"].as_str().filter(|s| !s.is_empty()) {
        out.push_str(&format!("\nSummary:\n{sum}\n"));
    }
    if let Some(arts) = ev["artifacts"].as_array().filter(|a| !a.is_empty()) {
        out.push_str("\nArtifacts:\n");
        for a in arts {
            if let Some(p) = a.as_str() {
                out.push_str(&format!("  • {p}\n"));
            }
        }
    }
    if let Some(ep) = ev["episode"].as_str().filter(|s| !s.is_empty()) {
        out.push_str(&format!("\nCerebro Episode: {ep}\n"));
    }
    out.push_str("\n── Raw JSON ──\n");
    out.push_str(&serde_json::to_string_pretty(ev).unwrap_or_default());
    out
}

pub(crate) fn wire_fabrica(ui: &AppWindow, shared: &SharedCtx) {
    let rt = &shared.rt;
    let http = &shared.http;
    let base_url = &shared.http_base;

    // 1. Refresh `/api/fabrica` + `/api/schedules` + `/api/approvals/pending` (`UB-17`)
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>().on_refresh(move || {
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let (fab_doc, sched_doc, appr_doc) = tokio::join!(
                    json_get(&client, format!("{base}/api/fabrica")),
                    json_get(&client, format!("{base}/api/schedules")),
                    json_get(&client, format!("{base}/api/approvals/pending")),
                );
                let now_ep = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs())
                    .unwrap_or(0);
                let (summary, slots_label, plans) = build_fabrica_inspector_cells(&fab_doc, now_ep);

                // Extract goals + workers for WorkBoard hydration + session click map
                type BoardCardPlan = (u64, String, String, &'static str, (u8, u8, u8));
                let mut card_sessions: Vec<(String, String)> = Vec::new();
                let mut goal_cards: Vec<BoardCardPlan> = Vec::new();
                if let Some(gs) = fab_doc["goals"].as_array() {
                    for g in gs {
                        let gid = g["goal_id"]
                            .as_u64()
                            .or_else(|| g["id"].as_u64())
                            .unwrap_or(0);
                        if gid == 0 {
                            continue;
                        }
                        if let Some(sid) = g["session"]
                            .as_u64()
                            .map(|n| n.to_string())
                            .or_else(|| g["session"].as_str().map(str::to_string))
                        {
                            card_sessions.push((format!("goal{gid}"), sid));
                        }
                        let obj = trunc_chars(g["objective"].as_str().unwrap_or(""), 60);
                        let step = g["step"].as_u64().unwrap_or(1);
                        let max_s = g["max_steps"].as_u64().unwrap_or(12);
                        let yolo = g["yolo"].as_bool().unwrap_or(false);
                        let st = g["state"].as_str().unwrap_or("acting");
                        let (badge, rgb) = match st {
                            "acting" => ("RUN", (96, 165, 250)),
                            "done" => ("DONE", (52, 211, 153)),
                            "failed" => ("FAIL", (239, 68, 68)),
                            "blocked" => ("BLOCK", (251, 191, 36)),
                            "cancelled" => ("STOP", (148, 163, 184)),
                            _ => ("…", (148, 163, 184)),
                        };
                        let sub = if yolo {
                            format!("⚡ AUTO · step {step}/{max_s}")
                        } else {
                            format!("step {step}/{max_s}")
                        };
                        goal_cards.push((gid, obj, sub, badge, rgb));
                    }
                }

                let mut worker_cards: Vec<BoardCardPlan> = Vec::new();
                if let Some(ws) = fab_doc["workers"].as_array() {
                    for w in ws {
                        let wid = w["worker_id"]
                            .as_u64()
                            .or_else(|| w["id"].as_u64())
                            .unwrap_or(0);
                        if wid == 0 {
                            continue;
                        }
                        if let Some(sid) = w["session"]
                            .as_str()
                            .map(str::to_string)
                            .or_else(|| w["session"].as_u64().map(|n| n.to_string()))
                            .filter(|s| s != "0")
                        {
                            card_sessions.push((format!("worker{wid}"), sid));
                        }
                        let title = trunc_chars(w["task"].as_str().unwrap_or(""), 60);
                        let batch = w["batch"].as_u64().unwrap_or(0);
                        let st = w["state"].as_str().unwrap_or("queued");
                        let (badge, rgb) = match st {
                            "running" => ("RUN", (34, 211, 238)),
                            "blocked" => ("BLOCK", (251, 191, 36)),
                            "parked" => ("PARK", (125, 145, 175)),
                            "done" => ("DONE", (52, 211, 153)),
                            "failed" => ("FAIL", (239, 68, 68)),
                            "cancelled" => ("STOP", (148, 163, 184)),
                            _ => ("QUEUE", (148, 163, 184)),
                        };
                        let mut sub = format!("batch {batch}");
                        if let Some(n) = w["node"].as_str().filter(|s| !s.is_empty()) {
                            sub = format!("@{n} · {sub}");
                        }
                        worker_cards.push((wid, title, sub, badge, rgb));
                    }
                }

                // Parse schedules + wakeups
                let mut sched_rows: Vec<(String, bool, String, String, String, bool)> = Vec::new();
                if let Some(arr) = sched_doc["schedules"].as_array() {
                    for s in arr {
                        let id = s["id"].as_str().unwrap_or("").to_string();
                        if id.is_empty() {
                            continue;
                        }
                        let spec = s["cron"].as_str().unwrap_or("").to_string();
                        let prompt = s["prompt"].as_str().unwrap_or("").to_string();
                        let sess = s["session_id"]
                            .as_str()
                            .map(str::to_string)
                            .or_else(|| s["session_id"].as_u64().map(|n| n.to_string()))
                            .unwrap_or_default();
                        sched_rows.push((id, false, spec, prompt, sess, false));
                    }
                }
                if let Some(arr) = sched_doc["wakeups"].as_array() {
                    for w in arr {
                        let id = w["id"].as_str().unwrap_or("").to_string();
                        if id.is_empty() {
                            continue;
                        }
                        let spec = w["due_at"]
                            .as_str()
                            .map(|s| format!("at {s}"))
                            .or_else(|| w["at"].as_u64().map(|t| format!("epoch {t}")))
                            .unwrap_or_else(|| "one-shot".into());
                        let prompt = w["note"]
                            .as_str()
                            .or_else(|| w["prompt"].as_str())
                            .unwrap_or("")
                            .to_string();
                        let sess = w["session_id"]
                            .as_str()
                            .map(str::to_string)
                            .or_else(|| w["session_id"].as_u64().map(|n| n.to_string()))
                            .unwrap_or_default();
                        let fired = w.get("fired_at").is_some()
                            || w.get("last_run").and_then(|v| v.as_u64()).is_some();
                        sched_rows.push((id, true, spec, prompt, sess, fired));
                    }
                }

                // Parse cross-session pending approvals
                let mut appr_rows: Vec<(String, String, String, String, String)> = Vec::new();
                if let Some(arr) = appr_doc["pending"].as_array() {
                    for p in arr {
                        let cid = p["call_id"]
                            .as_str()
                            .map(str::to_string)
                            .or_else(|| p["call_id"].as_u64().map(|n| n.to_string()))
                            .unwrap_or_default();
                        let sess = p["session"]
                            .as_str()
                            .map(str::to_string)
                            .or_else(|| p["session"].as_u64().map(|n| n.to_string()))
                            .unwrap_or_else(|| "0".into());
                        let nonce = p["nonce_str"]
                            .as_str()
                            .map(str::to_string)
                            .or_else(|| p["nonce"].as_u64().map(|n| n.to_string()))
                            .unwrap_or_default();
                        let tool = p["tool"].as_str().unwrap_or("").to_string();
                        let prev = trunc_chars(&p["args"].to_string(), 72);
                        if !cid.is_empty() && !nonce.is_empty() {
                            appr_rows.push((cid, sess, nonce, tool, prev));
                        }
                    }
                }

                slint::invoke_from_event_loop(move || {
                    let ut = UiThread::current();
                    FABRICA_CARD_SESSIONS.with(|m| {
                        let mut map = m.borrow_mut(ut);
                        for (k, v) in card_sessions {
                            map.insert(k, v);
                        }
                    });
                    for (gid, title, sub, badge, (r, g, b)) in goal_cards {
                        board_goal(gid, title, sub, badge, board_color(r, g, b));
                    }
                    for (wid, title, sub, badge, (r, g, b)) in worker_cards {
                        board_worker(wid, title, sub, badge, board_color(r, g, b));
                    }
                    if let Some(ui) = uw2.upgrade() {
                        let fb = ui.global::<FabricaBridge>();
                        fb.set_summary(summary.into());
                        fb.set_slots_label(slots_label.into());
                        let items: Vec<FabricaCellItem> = plans
                            .into_iter()
                            .map(|p| FabricaCellItem {
                                mandala_id: p.mandala_id,
                                depth: p.depth,
                                kind: p.kind.into(),
                                state: p.state.into(),
                                addr: p.addr.into(),
                                form: p.form.into(),
                                headline: p.headline.into(),
                                task: p.task.into(),
                                badges: p.badges.into(),
                                k_stall: p.k_stall,
                                orbit_council: p.orbit_council.into(),
                                worker_id: p.worker_id,
                                session_id: p.session_id.into(),
                                can_cancel: p.can_cancel,
                                can_close_mandala: p.can_close_mandala,
                            })
                            .collect();
                        fb.set_cells(slint::ModelRc::from(Rc::new(slint::VecModel::from(items))));

                        let s_items: Vec<ScheduleCardItem> = sched_rows
                            .into_iter()
                            .map(
                                |(id, is_wakeup, spec, prompt, session, fired)| ScheduleCardItem {
                                    id: id.into(),
                                    is_wakeup,
                                    spec: spec.into(),
                                    prompt: prompt.into(),
                                    session: session.into(),
                                    fired,
                                },
                            )
                            .collect();
                        fb.set_schedules(slint::ModelRc::from(Rc::new(slint::VecModel::from(
                            s_items,
                        ))));

                        let a_items: Vec<PendingApprovalItem> = appr_rows
                            .into_iter()
                            .map(
                                |(call_id, session, nonce, tool, preview)| PendingApprovalItem {
                                    call_id: call_id.into(),
                                    session: session.into(),
                                    nonce: nonce.into(),
                                    tool: tool.into(),
                                    preview: preview.into(),
                                },
                            )
                            .collect();
                        fb.set_pending_approvals(slint::ModelRc::from(Rc::new(
                            slint::VecModel::from(a_items),
                        )));
                    }
                })
                .ok();
            });
        });
    }

    // 2. Inspect Evidence (`GET /api/fabrica/evidence/{wid}`)
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>()
            .on_inspect_evidence(move |wid, label| {
                let wid = wid.max(0) as u64;
                let label = label.to_string();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let doc = json_get(&client, format!("{base}/api/fabrica/evidence/{wid}")).await;
                    let body = if doc["ok"].as_bool() == Some(true) {
                        format_evidence_drawer(&doc)
                    } else {
                        doc["error"]
                            .as_str()
                            .unwrap_or("No terminal evidence recorded yet (worker may still be live or parked).")
                            .to_string()
                    };
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            let fb = ui.global::<FabricaBridge>();
                            fb.set_evidence_title(format!("{label} (agents/{wid}.json)").into());
                            fb.set_evidence_body(body.into());
                            fb.set_evidence_open(true);
                        }
                    })
                    .ok();
                });
            });
    }

    {
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>().on_close_evidence(move || {
            if let Some(ui) = uw.upgrade() {
                ui.global::<FabricaBridge>().set_evidence_open(false);
            }
        });
    }

    // 3. Nudge / Revive composer & sender
    {
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>()
            .on_open_nudge(move |sid, label| {
                if let Some(ui) = uw.upgrade() {
                    let fb = ui.global::<FabricaBridge>();
                    fb.set_nudge_session(sid);
                    fb.set_nudge_target_label(label);
                }
            });
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>().on_send_nudge(move |sid, msg| {
            let sid_s = sid.trim().to_string();
            let msg_s = msg.trim().to_string();
            if sid_s.is_empty() || msg_s.is_empty() {
                return;
            }
            let client = Arc::clone(&client);
            let base = base.clone();
            let uw2 = uw.clone();
            rt_h.spawn(async move {
                let res = post_json_checked(
                    &client,
                    format!("{base}/api/fabrica/action"),
                    serde_json::json!({
                        "action": "nudge",
                        "session": sid_s,
                        "message": msg_s,
                    }),
                )
                .await;
                slint::invoke_from_event_loop(move || {
                    if let Some(ui) = uw2.upgrade() {
                        match res {
                            Ok(_) => {
                                ui.global::<FabricaBridge>().set_nudge_session("".into());
                                notify(ToastKind::Success, "⚡ Steer prompt delivered");
                                ui.global::<FabricaBridge>().invoke_refresh();
                            }
                            Err(e) => notify(ToastKind::Error, format!("Steer failed: {e}")),
                        }
                    }
                })
                .ok();
            });
        });
    }

    // 4. Cancel Worker / Close Mandala / Cancel Goal / Resume Goal
    let wire_fab_action = |rt_h: tokio::runtime::Handle,
                           client: Arc<reqwest::Client>,
                           base: String,
                           uw2: slint::Weak<AppWindow>,
                           payload: Value,
                           ok_msg: String| {
        rt_h.spawn(async move {
            let res =
                post_json_checked(&client, format!("{base}/api/fabrica/action"), payload).await;
            slint::invoke_from_event_loop(move || {
                if let Some(ui) = uw2.upgrade() {
                    match res {
                        Ok(_) => {
                            notify(ToastKind::Success, ok_msg);
                            ui.global::<FabricaBridge>().invoke_refresh();
                        }
                        Err(e) => notify(ToastKind::Error, format!("Action refused: {e}")),
                    }
                }
            })
            .ok();
        });
    };

    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        let act = wire_fab_action;
        ui.global::<FabricaBridge>().on_cancel_worker(move |wid| {
            act(
                rt_h.clone(),
                Arc::clone(&client),
                base.clone(),
                uw.clone(),
                serde_json::json!({ "action": "worker_cancel", "worker": wid.max(0) }),
                format!("Cancelled worker w{wid}"),
            );
        });
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        let act = wire_fab_action;
        ui.global::<FabricaBridge>().on_close_mandala(move |mid| {
            act(
                rt_h.clone(),
                Arc::clone(&client),
                base.clone(),
                uw.clone(),
                serde_json::json!({ "action": "mandala_close", "mandala": mid.max(0) }),
                format!("Closed Mandala #{mid}"),
            );
        });
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        let act = wire_fab_action;
        ui.global::<FabricaBridge>().on_cancel_goal(move |gid| {
            act(
                rt_h.clone(),
                Arc::clone(&client),
                base.clone(),
                uw.clone(),
                serde_json::json!({ "action": "goal_cancel", "goal_id": gid.max(0) }),
                format!("Cancelled Goal #{gid}"),
            );
        });
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        let act = wire_fab_action;
        ui.global::<FabricaBridge>().on_resume_goal(move |gid| {
            act(
                rt_h.clone(),
                Arc::clone(&client),
                base.clone(),
                uw.clone(),
                serde_json::json!({ "action": "goal_resume", "goal_id": gid.max(0) }),
                format!("Resumed Goal #{gid}"),
            );
        });
    }

    // 5. Open Worker / Goal / Sub-agent session & Orbit Council deep-link
    {
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>()
            .on_open_worker_session(move |sid| {
                if let Some(ui) = uw.upgrade() {
                    ui.invoke_launch_app(kind_ordinal(AppKind::Chat));
                    ui.invoke_restore_session(sid);
                }
            });
    }
    {
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>()
            .on_open_orbit_council(move |cid| {
                if let Some(ui) = uw.upgrade() {
                    ui.invoke_launch_app(kind_ordinal(AppKind::Council));
                    ui.global::<CouncilBridge>().invoke_select_council(cid);
                }
            });
    }
    {
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>()
            .on_board_card_clicked(move |card_id| {
                let cid = card_id.as_str();
                let Some(ui) = uw.upgrade() else { return };
                if let Some(sid) = cid.strip_prefix("sub") {
                    ui.invoke_launch_app(kind_ordinal(AppKind::Chat));
                    ui.invoke_restore_session(sid.into());
                    return;
                }
                let mapped =
                    FABRICA_CARD_SESSIONS.with(|m| m.borrow(UiThread::current()).get(cid).cloned());
                if let Some(sid) = mapped {
                    ui.invoke_launch_app(kind_ordinal(AppKind::Chat));
                    ui.invoke_restore_session(sid.into());
                } else if cid.starts_with("worker") || cid.starts_with("batchappr") {
                    ui.invoke_launch_app(kind_ordinal(AppKind::Mandala));
                } else {
                    ui.invoke_launch_app(kind_ordinal(AppKind::Chat));
                }
            });
    }

    // 6. Cross-session approval decision (`POST /api/approvals/decide`) & Schedule cancel
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>().on_decide_approval(
            move |session, call_id, nonce, approved| {
                let session = session.to_string();
                let call_id = call_id.to_string();
                let nonce = nonce.to_string();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let res = post_json_checked(
                        &client,
                        format!("{base}/api/approvals/decide"),
                        serde_json::json!({
                            "session": session,
                            "call_id": call_id,
                            "nonce": nonce,
                            "approved": approved,
                        }),
                    )
                    .await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            match res {
                                Ok(_) => {
                                    board_clear_blocked(&call_id);
                                    notify(
                                        ToastKind::Success,
                                        if approved {
                                            "✓ Approved pending tool call"
                                        } else {
                                            "✕ Declined pending tool call"
                                        },
                                    );
                                    ui.global::<FabricaBridge>().invoke_refresh();
                                }
                                Err(e) => notify(ToastKind::Error, format!("Approval failed: {e}")),
                            }
                        }
                    })
                    .ok();
                });
            },
        );
    }
    {
        let rt_h = rt.clone();
        let client = Arc::clone(http);
        let base = base_url.clone();
        let uw = ui.as_weak();
        ui.global::<FabricaBridge>()
            .on_cancel_schedule(move |id, is_wakeup| {
                let id_s = id.to_string();
                let client = Arc::clone(&client);
                let base = base.clone();
                let uw2 = uw.clone();
                rt_h.spawn(async move {
                    let res = post_json_checked(
                        &client,
                        format!("{base}/api/schedules/cancel"),
                        serde_json::json!({
                            "id": id_s,
                            "wakeup": is_wakeup,
                        }),
                    )
                    .await;
                    slint::invoke_from_event_loop(move || {
                        if let Some(ui) = uw2.upgrade() {
                            match res {
                                Ok(_) => {
                                    notify(ToastKind::Success, format!("Cancelled {id_s}"));
                                    ui.global::<FabricaBridge>().invoke_refresh();
                                }
                                Err(e) => notify(ToastKind::Error, format!("Cancel failed: {e}")),
                            }
                        }
                    })
                    .ok();
                });
            });
    }

    // Hydrate once at startup so `WorkBoard` & `MandalaView` wake with truth.
    ui.global::<FabricaBridge>().invoke_refresh();
}
