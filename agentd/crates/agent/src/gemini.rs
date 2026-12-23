//! Native Google Gemini `v1beta` SSE provider (`:streamGenerateContent?alt=sse`).
//!
//! Designed for Gemini 2.5 and Gemini 3.x native multimodal & agentic tool loops:
//! - Streams `part["thought"] == true` exclusively to [`Chunk::ThinkingDelta`]
//!   (never mixed into [`Chunk::TextDelta`]).
//! - Captures and replays exact per-part `thoughtSignature` tokens across
//!   `thought`, `text`, and parallel `functionCall` parts under the namespaced
//!   [`GEMINI_REASONING_SIG_PREFIX`] envelope so Claude <-> Gemini <-> OAI
//!   substrate hot-swaps never leak incompatible thinking signatures.
//! - Sanitizes JSON Schema parameters (`sanitize_schema_for_gemini`) to Google's
//!   OpenAPI 3.0 subset (`anyOf`, `nullable`, typed `array.items`, filtered
//!   `required`, stripped `$schema`/`additionalProperties`).
//! - Sorts `functionDeclarations` deterministically by tool name so implicit and
//!   explicit prefix caches hit from token 0, and records `usageMetadata`
//!   (`promptTokenCount`, `cachedContentTokenCount`, `candidatesTokenCount`,
//!   `thoughtsTokenCount`) into [`crate::usage::record_turn_usage`].

use crate::oai::OaiKeyRing;
use crate::provider::{Chunk, ChunkStream, Provider};
use apexos_core::{ContentBlock, Message, ToolSpec};
use async_trait::async_trait;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::RwLock;

/// Live operator override for `AGENTD_GEMINI_THINKING_LEVEL` (`"auto"|"minimal"|"low"|"medium"|"high"`, `U2`).
static GEMINI_THINKING_OVERRIDE: OnceLock<std::sync::RwLock<Option<String>>> = OnceLock::new();

pub fn normalize_thinking_level(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "auto" | "default" => Some("auto"),
        "minimal" | "none" | "0" => Some("minimal"),
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        _ => None,
    }
}

pub fn set_gemini_thinking_level(level: Option<&str>) -> Result<&'static str, String> {
    let norm = match level {
        None => "auto",
        Some(raw) => normalize_thinking_level(raw).ok_or_else(|| {
            format!("invalid thinking_level '{raw}' (expected auto|minimal|low|medium|high)")
        })?,
    };
    let cell = GEMINI_THINKING_OVERRIDE.get_or_init(|| std::sync::RwLock::new(None));
    if let Ok(mut guard) = cell.write() {
        *guard = if norm == "auto" {
            None
        } else {
            Some(norm.to_string())
        };
    }
    Ok(norm)
}

pub fn get_gemini_thinking_level() -> String {
    if let Some(cell) = GEMINI_THINKING_OVERRIDE.get() {
        if let Ok(guard) = cell.read() {
            if let Some(v) = guard.as_ref() {
                return v.clone();
            }
        }
    }
    std::env::var("AGENTD_GEMINI_THINKING_LEVEL")
        .ok()
        .and_then(|s| normalize_thinking_level(&s))
        .unwrap_or("auto")
        .to_string()
}

/// Prefix stored in `ContentBlock::Thinking.signature` for Gemini `v1beta`
/// `thoughtSignature` envelopes so rolling sessions survive cross-provider swaps.
pub(crate) const GEMINI_REASONING_SIG_PREFIX: &str = "gemini_v1:";

const DEFAULT_GEMINI_BASE_URL: &str = "https://generativelanguage.googleapis.com/v1beta";
const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(180);
const STREAM_TOTAL_CEILING: Duration = Duration::from_secs(900);

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct GeminiThoughtPart {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    thought_signature: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct GeminiSignatureEnvelope {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    thought_parts: Vec<GeminiThoughtPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text_signature: Option<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    tool_signatures: HashMap<String, String>,
}

pub struct GeminiProvider {
    http: reqwest::Client,
    keys: Arc<RwLock<OaiKeyRing>>,
    model: Arc<RwLock<String>>,
    base_url: String,
}

impl GeminiProvider {
    pub fn new(keys: Arc<RwLock<OaiKeyRing>>, model: Arc<RwLock<String>>) -> Self {
        let base_url = std::env::var("AGENTD_GEMINI_BASE_URL")
            .ok()
            .filter(|u| !u.trim().is_empty())
            .unwrap_or_else(|| DEFAULT_GEMINI_BASE_URL.to_string());
        Self {
            http: build_http_client(),
            keys,
            model,
            base_url,
        }
    }

    pub fn with_base_url(
        keys: Arc<RwLock<OaiKeyRing>>,
        model: Arc<RwLock<String>>,
        base_url: impl Into<String>,
    ) -> Self {
        Self {
            http: build_http_client(),
            keys,
            model,
            base_url: base_url.into(),
        }
    }
}

#[async_trait]
impl Provider for GeminiProvider {
    async fn messages_stream(
        &self,
        history: &[Message],
        tools: &[ToolSpec],
        system: Option<&str>,
    ) -> anyhow::Result<ChunkStream> {
        let api_key = {
            let ring = self.keys.read().await;
            ring.for_backend("gemini").to_owned()
        };
        if api_key.is_empty() {
            return Err(anyhow::anyhow!(
                "GEMINI_API_KEY not set — enter it via Settings or /etc/agentd/env"
            ));
        }

        let raw_model = self.model.read().await.clone();
        let clean_model = normalize_gemini_model_id(&raw_model);
        let live_level = {
            let l = get_gemini_thinking_level();
            if l == "auto" {
                None
            } else {
                Some(l)
            }
        };
        let body = build_body(
            clean_model,
            history,
            tools,
            system,
            live_level.as_deref(),
            std::env::var("AGENTD_GEMINI_THINKING_BUDGET")
                .ok()
                .as_deref(),
        );

        let url = format!(
            "{}/models/{}:streamGenerateContent?alt=sse",
            self.base_url.trim_end_matches('/'),
            clean_model
        );

        let resp = self
            .http
            .post(&url)
            .header("x-goog-api-key", api_key)
            .header("content-type", "application/json")
            .json(&body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow::anyhow!("Gemini API {status}: {text}"));
        }

        Ok(Box::pin(sse_to_chunks_for(
            resp.bytes_stream(),
            clean_model.to_string(),
        )))
    }
}

fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .tcp_keepalive(Duration::from_secs(30))
        .build()
        .unwrap_or_default()
}

/// Strip leading `"models/"` returned by Google's `GET /v1beta/models` catalog
/// and fall back to `"gemini-2.5-flash"` when empty.
pub fn normalize_gemini_model_id(model: &str) -> &str {
    let trimmed = model.trim().trim_start_matches("models/");
    if trimmed.is_empty() {
        "gemini-2.5-flash"
    } else {
        trimmed
    }
}

/// Sanitize a JSON Schema value into the OpenAPI 3.0 / Gemini `v1beta` `Schema`
/// subset so third-party MCP servers and untyped array items (`"items": {}`)
/// never trigger `HTTP 400 InvalidArgument` on Turn 1 (`C-04`).
pub fn sanitize_schema_for_gemini(schema: &Value) -> Value {
    sanitize_schema_inner(schema, true)
}

fn sanitize_schema_inner(schema: &Value, is_root: bool) -> Value {
    let Some(obj) = schema.as_object() else {
        return if is_root {
            serde_json::json!({ "type": "object", "properties": {} })
        } else {
            serde_json::json!({ "type": "string" })
        };
    };

    if obj.is_empty() {
        return if is_root {
            serde_json::json!({ "type": "object", "properties": {} })
        } else {
            serde_json::json!({ "type": "string" })
        };
    }

    let mut out = Map::new();
    let mut nullable = obj
        .get("nullable")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    // Handle `type: "string"` or JSON Schema union `type: ["string", "null"]`.
    let mut resolved_type: Option<String> = match obj.get("type") {
        Some(Value::String(s)) => {
            if s == "null" {
                nullable = true;
                None
            } else {
                Some(s.clone())
            }
        }
        Some(Value::Array(arr)) => {
            let mut primary = None;
            for item in arr {
                if let Some(s) = item.as_str() {
                    if s == "null" {
                        nullable = true;
                    } else if primary.is_none() {
                        primary = Some(s.to_string());
                    }
                }
            }
            primary
        }
        _ => None,
    };

    if let Some(desc) = obj.get("description").and_then(Value::as_str) {
        if !desc.is_empty() {
            out.insert("description".into(), Value::String(desc.to_string()));
        }
    }

    // `anyOf` or `oneOf` -> `anyOf` (Gemini supports `anyOf`, not `oneOf`).
    if let Some(variants) = obj
        .get("anyOf")
        .or_else(|| obj.get("oneOf"))
        .and_then(Value::as_array)
    {
        let mut clean_variants = Vec::new();
        for v in variants {
            if v.get("type").and_then(Value::as_str) == Some("null") {
                nullable = true;
                continue;
            }
            clean_variants.push(sanitize_schema_inner(v, false));
        }
        if clean_variants.len() == 1 {
            let single = clean_variants.pop().unwrap();
            if let Some(single_obj) = single.as_object() {
                for (k, v) in single_obj {
                    out.entry(k.clone()).or_insert_with(|| v.clone());
                }
            }
        } else if !clean_variants.is_empty() {
            out.insert("anyOf".into(), Value::Array(clean_variants));
        }
    }

    // Convert `const` string to single-element `enum`, or copy string `enum`.
    if let Some(en) = obj.get("enum").and_then(Value::as_array) {
        let vals: Vec<Value> = en
            .iter()
            .filter_map(|v| {
                if v.is_null() {
                    nullable = true;
                    None
                } else if let Some(s) = v.as_str() {
                    Some(Value::String(s.to_string()))
                } else {
                    Some(Value::String(v.to_string()))
                }
            })
            .collect();
        if !vals.is_empty() {
            out.insert("enum".into(), Value::Array(vals));
            if resolved_type.is_none() && !out.contains_key("anyOf") {
                resolved_type = Some("string".into());
            }
        }
    } else if let Some(c) = obj.get("const") {
        if let Some(s) = c.as_str() {
            out.insert("enum".into(), serde_json::json!([s]));
            if resolved_type.is_none() {
                resolved_type = Some("string".into());
            }
        }
    }

    // Object properties + filtered `required` (Gemini 400s if `required` names
    // a key absent from `properties`).
    if let Some(props) = obj.get("properties").and_then(Value::as_object) {
        let mut clean_props = Map::new();
        for (k, v) in props {
            clean_props.insert(k.clone(), sanitize_schema_inner(v, false));
        }
        if resolved_type.is_none() && !out.contains_key("anyOf") {
            resolved_type = Some("object".into());
        }
        if let Some(req) = obj.get("required").and_then(Value::as_array) {
            let valid_req: Vec<Value> = req
                .iter()
                .filter_map(Value::as_str)
                .filter(|k| clean_props.contains_key(*k))
                .map(|k| Value::String(k.to_string()))
                .collect();
            if !valid_req.is_empty() {
                out.insert("required".into(), Value::Array(valid_req));
            }
        }
        out.insert("properties".into(), Value::Object(clean_props));
    }

    // Array items: guarantee non-empty typed `items` (`C-04`).
    if resolved_type.as_deref() == Some("array") || obj.contains_key("items") {
        if resolved_type.is_none() && !out.contains_key("anyOf") {
            resolved_type = Some("array".into());
        }
        let clean_items = match obj.get("items") {
            Some(v) => sanitize_schema_inner(v, false),
            None => serde_json::json!({ "type": "string" }),
        };
        out.insert("items".into(), clean_items);
    }

    for num_key in ["minimum", "maximum", "minItems", "maxItems"] {
        if let Some(v) = obj.get(num_key).filter(|v| v.is_number()) {
            out.insert(num_key.into(), v.clone());
        }
    }

    if let Some(fmt) = obj.get("format").and_then(Value::as_str) {
        if matches!(fmt, "enum" | "date-time") {
            out.insert("format".into(), Value::String(fmt.to_string()));
        }
    }

    if !out.contains_key("anyOf") {
        let ty = resolved_type.unwrap_or_else(|| {
            if is_root {
                "object".into()
            } else {
                "string".into()
            }
        });
        if ty == "object" && !out.contains_key("properties") {
            out.insert("properties".into(), Value::Object(Map::new()));
        }
        out.insert("type".into(), Value::String(ty));
    }

    if nullable {
        out.insert("nullable".into(), Value::Bool(true));
    }

    Value::Object(out)
}

/// Pure helper resolving `generationConfig.thinkingConfig` for a Gemini model id.
fn gemini_thinking_config_for(
    model: &str,
    env_level: Option<&str>,
    env_budget: Option<&str>,
) -> Option<Value> {
    let m = model.trim().to_ascii_lowercase();
    if m.contains("imagen")
        || m.contains("tts")
        || m.contains("embedding")
        || m.starts_with("gemini-1.")
        || (m.starts_with("gemini-2.0") && !m.contains("thinking"))
    {
        return None;
    }

    let mut cfg = Map::new();
    cfg.insert("includeThoughts".into(), Value::Bool(true));

    if m.starts_with("gemini-3") {
        if let Some(raw) = env_level.map(str::trim).filter(|s| !s.is_empty()) {
            let up = raw.to_ascii_uppercase();
            if matches!(up.as_str(), "MINIMAL" | "LOW" | "MEDIUM" | "HIGH") {
                cfg.insert("thinkingLevel".into(), Value::String(up));
            }
        }
    } else if m.starts_with("gemini-2.5") {
        let budget = env_budget
            .and_then(|s| s.trim().parse::<i64>().ok())
            .or_else(|| {
                env_level.and_then(|s| match s.trim().to_ascii_lowercase().as_str() {
                    "minimal" | "none" | "0" => Some(0),
                    "low" => Some(1024),
                    "medium" => Some(4096),
                    "high" => Some(16384),
                    other => other.parse::<i64>().ok(),
                })
            });
        if let Some(b) = budget {
            // Gemini 2.5 Pro cannot disable thinking (0), so skip 0 on 2.5-pro.
            if !(b == 0 && m.contains("pro")) {
                cfg.insert("thinkingBudget".into(), serde_json::json!(b));
            }
        }
    }

    Some(Value::Object(cfg))
}

fn push_role_parts(contents: &mut Vec<Value>, role: &str, mut parts: Vec<Value>) {
    if parts.is_empty() {
        return;
    }
    if let Some(last) = contents.last_mut() {
        if last.get("role").and_then(Value::as_str) == Some(role) {
            if let Some(existing) = last.get_mut("parts").and_then(Value::as_array_mut) {
                existing.append(&mut parts);
                return;
            }
        }
    }
    contents.push(serde_json::json!({
        "role": role,
        "parts": parts,
    }));
}

fn build_body(
    model: &str,
    history: &[Message],
    tools: &[ToolSpec],
    system: Option<&str>,
    env_thinking_level: Option<&str>,
    env_thinking_budget: Option<&str>,
) -> Value {
    // Index tool_use_id -> function name so ToolResult -> functionResponse carries
    // the exact declaration name required by Gemini `v1beta`.
    let mut call_names: HashMap<&str, &str> = HashMap::new();
    for msg in history {
        if let Message::Assistant { content } = msg {
            for block in content {
                if let ContentBlock::ToolUse { id, name, .. } = block {
                    call_names.insert(id.as_str(), name.as_str());
                }
            }
        }
    }

    let mut contents: Vec<Value> = Vec::new();

    for msg in history {
        match msg {
            Message::User { content } => {
                let mut parts: Vec<Value> = Vec::new();
                for block in content {
                    match block {
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content: c,
                            is_error,
                        } => {
                            let fn_name = call_names
                                .get(tool_use_id.as_str())
                                .copied()
                                .unwrap_or("tool");
                            if apexos_core::vision::contains_image_block(c) {
                                let mut caption = String::new();
                                let mut inline_images: Vec<Value> = Vec::new();
                                for item in c.as_array().into_iter().flatten() {
                                    match item["type"].as_str() {
                                        Some("text") => {
                                            if let Some(t) = item["text"].as_str() {
                                                caption.push_str(t);
                                            }
                                        }
                                        Some("image") => {
                                            if let (Some(mt), Some(data)) = (
                                                item["source"]["media_type"].as_str(),
                                                item["source"]["data"].as_str(),
                                            ) {
                                                inline_images.push(serde_json::json!({
                                                    "inlineData": {
                                                        "mimeType": mt,
                                                        "data": data,
                                                    }
                                                }));
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                let resp_obj = if *is_error {
                                    serde_json::json!({ "error": caption })
                                } else {
                                    serde_json::json!({
                                        "result": if caption.is_empty() {
                                            "[image attached inline]"
                                        } else {
                                            caption.as_str()
                                        }
                                    })
                                };
                                parts.push(serde_json::json!({
                                    "functionResponse": {
                                        "name": fn_name,
                                        "response": resp_obj,
                                    }
                                }));
                                parts.extend(inline_images);
                            } else {
                                let resp_obj = if *is_error {
                                    let err_text = match c {
                                        Value::String(s) => s.clone(),
                                        other => other.to_string(),
                                    };
                                    serde_json::json!({ "error": err_text })
                                } else {
                                    match c {
                                        Value::Object(_) => c.clone(),
                                        Value::String(s) => {
                                            if let Ok(parsed @ Value::Object(_)) =
                                                serde_json::from_str::<Value>(s)
                                            {
                                                parsed
                                            } else {
                                                serde_json::json!({ "result": s })
                                            }
                                        }
                                        other => serde_json::json!({ "result": other }),
                                    }
                                };
                                parts.push(serde_json::json!({
                                    "functionResponse": {
                                        "name": fn_name,
                                        "response": resp_obj,
                                    }
                                }));
                            }
                        }
                        ContentBlock::Text { text } => {
                            if !text.is_empty() {
                                parts.push(serde_json::json!({ "text": text }));
                            }
                        }
                        ContentBlock::Image { media_type, data } => {
                            parts.push(serde_json::json!({
                                "inlineData": {
                                    "mimeType": media_type,
                                    "data": data,
                                }
                            }));
                        }
                        _ => {}
                    }
                }
                push_role_parts(&mut contents, "user", parts);
            }
            Message::Assistant { content } => {
                let mut env = GeminiSignatureEnvelope::default();
                let mut has_gemini_env = false;
                for block in content {
                    if let ContentBlock::Thinking { signature, .. } = block {
                        if let Some(raw) = signature.strip_prefix(GEMINI_REASONING_SIG_PREFIX) {
                            if let Ok(parsed) = serde_json::from_str::<GeminiSignatureEnvelope>(raw)
                            {
                                env.thought_parts.extend(parsed.thought_parts);
                                if parsed.text_signature.is_some() {
                                    env.text_signature = parsed.text_signature;
                                }
                                env.tool_signatures.extend(parsed.tool_signatures);
                                has_gemini_env = true;
                            }
                        }
                    }
                }

                let mut parts: Vec<Value> = Vec::new();
                if has_gemini_env {
                    for tp in &env.thought_parts {
                        if tp.text.is_empty() && tp.thought_signature.is_none() {
                            continue;
                        }
                        let mut p = serde_json::json!({
                            "thought": true,
                            "text": tp.text,
                        });
                        if let Some(sig) = &tp.thought_signature {
                            p["thoughtSignature"] = Value::String(sig.clone());
                        }
                        parts.push(p);
                    }
                }

                let mut combined_text = String::new();
                for block in content {
                    if let ContentBlock::Text { text } = block {
                        combined_text.push_str(text);
                    }
                }
                if !combined_text.is_empty() {
                    let mut p = serde_json::json!({ "text": combined_text });
                    if let Some(sig) = &env.text_signature {
                        p["thoughtSignature"] = Value::String(sig.clone());
                    }
                    parts.push(p);
                }

                for block in content {
                    if let ContentBlock::ToolUse { id, name, input } = block {
                        let args = if input.is_object() {
                            input.clone()
                        } else {
                            serde_json::json!({})
                        };
                        let mut p = serde_json::json!({
                            "functionCall": {
                                "name": name,
                                "args": args,
                            }
                        });
                        if let Some(sig) = env.tool_signatures.get(id) {
                            p["thoughtSignature"] = Value::String(sig.clone());
                        }
                        parts.push(p);
                    }
                }

                if parts.is_empty() {
                    parts.push(serde_json::json!({ "text": "…" }));
                }
                push_role_parts(&mut contents, "model", parts);
            }
        }
    }

    let mut gen_cfg = serde_json::json!({
        "maxOutputTokens": 16384,
    });
    if let Some(tc) = gemini_thinking_config_for(model, env_thinking_level, env_thinking_budget) {
        gen_cfg["thinkingConfig"] = tc;
    }

    let mut body = serde_json::json!({
        "contents": contents,
        "generationConfig": gen_cfg,
    });

    if let Some(sys) = system.filter(|s| !s.is_empty()) {
        body["systemInstruction"] = serde_json::json!({
            "parts": [{ "text": sys }]
        });
    }

    if !tools.is_empty() {
        let mut sorted: Vec<&ToolSpec> = tools.iter().collect();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        let decls: Vec<Value> = sorted
            .into_iter()
            .map(|spec| {
                serde_json::json!({
                    "name": spec.name,
                    "description": spec.description,
                    "parameters": sanitize_schema_for_gemini(&spec.input_schema),
                })
            })
            .collect();
        body["tools"] = serde_json::json!([{ "functionDeclarations": decls }]);
    }

    body
}

struct PendingGeminiTool {
    id: String,
    name: String,
    input: Value,
}

fn process_gemini_frame(
    val: &Value,
    text_buf: &mut String,
    thinking_buf: &mut String,
    env: &mut GeminiSignatureEnvelope,
    pending_tools: &mut Vec<PendingGeminiTool>,
    next_call_seq: &mut usize,
    usage: &mut Option<(u64, u64, u64, u64)>,
) -> anyhow::Result<Vec<Chunk>> {
    if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
        return Err(anyhow::anyhow!("Gemini stream error: {err}"));
    }

    if let Some(um) = val.get("usageMetadata").filter(|v| v.is_object()) {
        let prompt = um["promptTokenCount"].as_u64().unwrap_or(0);
        let cached = um["cachedContentTokenCount"].as_u64().unwrap_or(0);
        let uncached = prompt.saturating_sub(cached);
        let cand = um["candidatesTokenCount"].as_u64().unwrap_or(0);
        let thoughts = um["thoughtsTokenCount"].as_u64().unwrap_or(0);
        *usage = Some((uncached, cached, cand, thoughts));
    }

    let mut deltas = Vec::new();
    let Some(parts) = val
        .get("candidates")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .and_then(|c| c.get("content"))
        .and_then(|c| c.get("parts"))
        .and_then(Value::as_array)
    else {
        return Ok(deltas);
    };

    for part in parts {
        let is_thought = part
            .get("thought")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let sig = part
            .get("thoughtSignature")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        if let Some(fc) = part.get("functionCall").filter(|v| v.is_object()) {
            let name = fc
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            if name.is_empty() {
                continue;
            }
            *next_call_seq += 1;
            let call_id = fc
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("gem_call_{}", *next_call_seq));
            let args = fc
                .get("args")
                .cloned()
                .filter(Value::is_object)
                .unwrap_or_else(|| serde_json::json!({}));
            if let Some(s) = sig {
                env.tool_signatures.insert(call_id.clone(), s);
            }
            pending_tools.push(PendingGeminiTool {
                id: call_id,
                name,
                input: args,
            });
            continue;
        }

        let piece = part.get("text").and_then(Value::as_str).unwrap_or("");
        if is_thought {
            if !piece.is_empty() {
                thinking_buf.push_str(piece);
                deltas.push(Chunk::ThinkingDelta(piece.to_owned()));
            }
            if let Some(last) = env
                .thought_parts
                .last_mut()
                .filter(|p| p.thought_signature.is_none())
            {
                last.text.push_str(piece);
                if sig.is_some() {
                    last.thought_signature = sig;
                }
            } else if !piece.is_empty() || sig.is_some() {
                env.thought_parts.push(GeminiThoughtPart {
                    text: piece.to_owned(),
                    thought_signature: sig,
                });
            }
        } else {
            if !piece.is_empty() {
                text_buf.push_str(piece);
                deltas.push(Chunk::TextDelta(piece.to_owned()));
            }
            if let Some(s) = sig {
                env.text_signature = Some(s);
            }
        }
    }

    Ok(deltas)
}

#[cfg(test)]
fn sse_to_chunks(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> impl futures_core::Stream<Item = anyhow::Result<Chunk>> + Send + 'static {
    sse_to_chunks_for(byte_stream, "gemini-2.5-flash".to_string())
}

fn sse_to_chunks_for(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
    model: String,
) -> impl futures_core::Stream<Item = anyhow::Result<Chunk>> + Send + 'static {
    async_stream::try_stream! {
        let started = Instant::now();
        let mut buf = String::new();
        let mut carry: Vec<u8> = Vec::new();
        let mut text_buf = String::new();
        let mut thinking_buf = String::new();
        let mut env = GeminiSignatureEnvelope::default();
        let mut pending_tools: Vec<PendingGeminiTool> = Vec::new();
        let mut next_call_seq: usize = 0;
        let mut usage: Option<(u64, u64, u64, u64)> = None;

        tokio::pin!(byte_stream);

        loop {
            if started.elapsed() > STREAM_TOTAL_CEILING {
                Err(anyhow::anyhow!(
                    "Gemini SSE stream exceeded {}s total ceiling",
                    STREAM_TOTAL_CEILING.as_secs()
                ))?;
            }
            let next_item = tokio::time::timeout(STREAM_IDLE_TIMEOUT, byte_stream.next())
                .await
                .map_err(|_| {
                    anyhow::anyhow!(
                        "Gemini SSE stream idle for >{}s",
                        STREAM_IDLE_TIMEOUT.as_secs()
                    )
                })?;
            let Some(chunk) = next_item else {
                break;
            };
            let bytes = chunk.map_err(anyhow::Error::from)?;
            carry.extend_from_slice(&bytes);
            match std::str::from_utf8(&carry) {
                Ok(s) => {
                    buf.push_str(s);
                    carry.clear();
                }
                Err(e) => {
                    let n = e.valid_up_to();
                    buf.push_str(&String::from_utf8_lossy(&carry[..n]));
                    carry.drain(..n);
                }
            }

            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim_end_matches('\r').to_owned();
                buf.drain(..=pos);

                let Some(data) = line.strip_prefix("data:").map(str::trim_start) else {
                    continue;
                };
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                let val: Value = match serde_json::from_str(data) {
                    Ok(v) => v,
                    Err(_) => continue,
                };
                for delta in process_gemini_frame(
                    &val,
                    &mut text_buf,
                    &mut thinking_buf,
                    &mut env,
                    &mut pending_tools,
                    &mut next_call_seq,
                    &mut usage,
                )? {
                    yield delta;
                }
            }
        }

        if !buf.trim().is_empty() {
            let line = buf.trim_end_matches('\r');
            let payload = line.strip_prefix("data:").map(str::trim_start).unwrap_or(line);
            if payload != "[DONE]" {
                if let Ok(val) = serde_json::from_str::<Value>(payload) {
                    for delta in process_gemini_frame(
                        &val,
                        &mut text_buf,
                        &mut thinking_buf,
                        &mut env,
                        &mut pending_tools,
                        &mut next_call_seq,
                        &mut usage,
                    )? {
                        yield delta;
                    }
                }
            }
        }

        if let Some((u_in, u_cr, u_out, u_thoughts)) = usage {
            crate::usage::record_turn_usage_for(
                "gemini",
                &model,
                u_in,
                u_cr,
                0,
                u_out,
                u_thoughts,
            );
        }

        let has_sig_meta = !env.thought_parts.is_empty()
            || env.text_signature.is_some()
            || !env.tool_signatures.is_empty();
        if !thinking_buf.is_empty() || has_sig_meta {
            let signature = if has_sig_meta {
                serde_json::to_string(&env)
                    .map(|s| format!("{GEMINI_REASONING_SIG_PREFIX}{s}"))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            yield Chunk::ThinkingBlock {
                thinking: thinking_buf,
                signature,
            };
        }

        if !text_buf.is_empty() {
            yield Chunk::TextBlock(text_buf);
        }

        for tc in pending_tools {
            yield Chunk::ToolUse {
                id: tc.id,
                name: tc.name,
                input: tc.input,
            };
        }

        yield Chunk::Done;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::StreamExt;

    fn make_sse(
        lines: &[&str],
    ) -> impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> {
        let payload: bytes::Bytes = lines.join("\n").into();
        futures_util::stream::once(async move { Ok::<_, reqwest::Error>(payload) })
    }

    #[test]
    fn sanitize_schema_fixes_typeless_items_and_unsupported_keywords() {
        let raw = serde_json::json!({
            "$schema": "http://json-schema.org/draft-07/schema#",
            "type": "object",
            "additionalProperties": false,
            "properties": {
                "agents": {
                    "type": "array",
                    "items": {}
                },
                "filter": {
                    "type": ["string", "null"],
                    "description": "optional filter"
                },
                "mode": {
                    "oneOf": [
                        { "const": "fast" },
                        { "const": "deep" }
                    ]
                }
            },
            "required": ["agents", "ghost_missing_key"]
        });

        let clean = sanitize_schema_for_gemini(&raw);
        assert!(clean.get("$schema").is_none());
        assert!(clean.get("additionalProperties").is_none());
        assert_eq!(clean["properties"]["agents"]["items"]["type"], "string");
        assert_eq!(clean["properties"]["filter"]["type"], "string");
        assert_eq!(clean["properties"]["filter"]["nullable"], true);
        assert!(clean["properties"]["mode"]["anyOf"].is_array());
        assert_eq!(clean["required"], serde_json::json!(["agents"]));
    }

    #[tokio::test]
    async fn native_gemini_separates_thought_and_roundtrips_parallel_tool_signatures() {
        let sse = make_sse(&[
            r#"data: {"candidates":[{"content":{"role":"model","parts":[{"thought":true,"text":"Scanning colony "}]}}]}"#,
            r#"data: {"candidates":[{"content":{"role":"model","parts":[{"thought":true,"text":"peers.","thoughtSignature":"SIG_THOUGHT_1"}]}}]}"#,
            r#"data: {"candidates":[{"content":{"role":"model","parts":[{"functionCall":{"name":"recall","args":{"query":"status"}},"thoughtSignature":"SIG_CALL_1"},{"functionCall":{"name":"list_workers","args":{}}}]}}],"usageMetadata":{"promptTokenCount":1000,"cachedContentTokenCount":800,"candidatesTokenCount":40,"thoughtsTokenCount":25}}"#,
            "",
        ]);

        let chunks: Vec<Chunk> = sse_to_chunks(sse)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|r| r.unwrap())
            .collect();

        // Thoughts never leak into TextDelta.
        assert!(!chunks.iter().any(|c| matches!(c, Chunk::TextDelta(_))));
        let thoughts: Vec<&str> = chunks
            .iter()
            .filter_map(|c| match c {
                Chunk::ThinkingDelta(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(thoughts, vec!["Scanning colony ", "peers."]);

        let (thinking, sig) = chunks
            .iter()
            .find_map(|c| match c {
                Chunk::ThinkingBlock {
                    thinking,
                    signature,
                } => Some((thinking.clone(), signature.clone())),
                _ => None,
            })
            .expect("expected ThinkingBlock");
        assert_eq!(thinking, "Scanning colony peers.");
        assert!(sig.starts_with(GEMINI_REASONING_SIG_PREFIX));

        let tools: Vec<(String, String, Value)> = chunks
            .iter()
            .filter_map(|c| match c {
                Chunk::ToolUse { id, name, input } => {
                    Some((id.clone(), name.clone(), input.clone()))
                }
                _ => None,
            })
            .collect();
        assert_eq!(tools.len(), 2);
        assert_eq!(tools[0].1, "recall");
        assert_eq!(tools[1].1, "list_workers");

        let history = vec![
            Message::User {
                content: vec![ContentBlock::Text {
                    text: "check status".into(),
                }],
            },
            Message::Assistant {
                content: vec![
                    ContentBlock::Thinking {
                        thinking,
                        signature: sig,
                    },
                    ContentBlock::ToolUse {
                        id: tools[0].0.clone(),
                        name: tools[0].1.clone(),
                        input: tools[0].2.clone(),
                    },
                    ContentBlock::ToolUse {
                        id: tools[1].0.clone(),
                        name: tools[1].1.clone(),
                        input: tools[1].2.clone(),
                    },
                ],
            },
            Message::User {
                content: vec![
                    ContentBlock::ToolResult {
                        tool_use_id: tools[0].0.clone(),
                        content: Value::String("all green".into()),
                        is_error: false,
                    },
                    ContentBlock::ToolResult {
                        tool_use_id: tools[1].0.clone(),
                        content: serde_json::json!({"workers": []}),
                        is_error: false,
                    },
                ],
            },
        ];

        let body = build_body(
            "gemini-3-flash-preview",
            &history,
            &[],
            Some("soul"),
            Some("low"),
            None,
        );
        assert_eq!(
            body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
            "LOW"
        );
        let model_parts = body["contents"][1]["parts"].as_array().unwrap();
        assert_eq!(model_parts[0]["thought"], true);
        assert_eq!(model_parts[0]["thoughtSignature"], "SIG_THOUGHT_1");
        assert_eq!(model_parts[1]["functionCall"]["name"], "recall");
        assert_eq!(model_parts[1]["thoughtSignature"], "SIG_CALL_1");
        assert_eq!(model_parts[2]["functionCall"]["name"], "list_workers");
        assert!(model_parts[2].get("thoughtSignature").is_none());

        let fn_resps = body["contents"][2]["parts"].as_array().unwrap();
        assert_eq!(fn_resps[0]["functionResponse"]["name"], "recall");
        assert_eq!(
            fn_resps[0]["functionResponse"]["response"]["result"],
            "all green"
        );
        assert_eq!(fn_resps[1]["functionResponse"]["name"], "list_workers");
        assert_eq!(
            fn_resps[1]["functionResponse"]["response"]["workers"],
            serde_json::json!([])
        );
    }

    #[test]
    fn multimodal_tool_result_stays_in_single_user_turn_and_ignores_foreign_sigs() {
        let history = vec![
            Message::Assistant {
                content: vec![
                    ContentBlock::Thinking {
                        thinking: "claude thought".into(),
                        signature: "AnthropicSig==".into(),
                    },
                    ContentBlock::ToolUse {
                        id: "toolu_1".into(),
                        name: "camera_capture".into(),
                        input: serde_json::json!({}),
                    },
                ],
            },
            Message::User {
                content: vec![ContentBlock::ToolResult {
                    tool_use_id: "toolu_1".into(),
                    content: serde_json::json!([
                        { "type": "text", "text": "captured frame" },
                        { "type": "image", "source": { "type": "base64", "media_type": "image/jpeg", "data": "QUJD" } }
                    ]),
                    is_error: false,
                }],
            },
        ];

        let body = build_body("gemini-2.5-flash", &history, &[], None, None, None);
        let contents = body["contents"].as_array().unwrap();
        assert_eq!(contents.len(), 2);
        // Foreign Anthropic signature was NOT replayed into Gemini model parts.
        assert_eq!(contents[0]["parts"].as_array().unwrap().len(), 1);
        let user_parts = contents[1]["parts"].as_array().unwrap();
        assert_eq!(user_parts.len(), 2);
        assert_eq!(user_parts[0]["functionResponse"]["name"], "camera_capture");
        assert_eq!(user_parts[1]["inlineData"]["mimeType"], "image/jpeg");
    }

    #[tokio::test]
    async fn surfaces_unterminated_error_frame() {
        let sse = make_sse(&[r#"data:{"error":{"code":400,"message":"Invalid schema"}}"#]);
        let results: Vec<anyhow::Result<Chunk>> = sse_to_chunks(sse).collect().await;
        assert!(results.iter().any(|r| r.is_err()));
    }
}
