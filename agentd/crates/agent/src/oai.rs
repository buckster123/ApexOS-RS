use crate::provider::{Chunk, ChunkStream, Provider};
use apexos_core::{ContentBlock, Message, ToolSpec};
use async_trait::async_trait;
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::RwLock;

/// Prefix stored in `ContentBlock::Thinking.signature` for reasoning metadata
/// captured from OpenAI-compatible endpoints (OpenRouter `reasoning_details`
/// including Gemini encrypted `thought_signature` blocks, and Google OAI-compat
/// per-tool-call `extra_content`).
///
/// Namespacing keeps cross-provider rolling threads safe:
/// - `OaiProvider` only replays `Thinking` blocks carrying this prefix (ignoring
///   Anthropic signatures from earlier turns).
/// - `AnthropicProvider` skips `Thinking` blocks carrying this prefix (or empty
///   signatures) so switching back to Claude never 400s on a foreign signature.
pub(crate) const OAI_REASONING_SIG_PREFIX: &str = "oai_reasoning_v1:";

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct OaiReasoningEnvelope {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    reasoning_details: Vec<Value>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    tool_extra_content: HashMap<String, Value>,
}

/// Per-cloud-backend API keys for native Gemini and OpenAI-compatible endpoints.
///
/// Gemini, ApexRouter, OpenRouter, xAI, and a generic custom OAI slot **coexist** —
/// no first-wins env chain. Selection is by live backend name at request time.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OaiKeyRing {
    /// Generic / custom OAI + vLLM (and unused for local ollama).
    pub oai: String,
    pub openrouter: String,
    pub xai: String,
    /// Native Google Gemini `v1beta` (`x-goog-api-key`).
    pub gemini: String,
    /// Optional local `ApexRouter` (`127.0.0.1:8888`) bearer key.
    pub apexrouter: String,
}

impl OaiKeyRing {
    /// Which ring slot a backend name uses.
    pub fn slot_for_backend(backend: &str) -> &'static str {
        match backend {
            "gemini" => "gemini",
            "apexrouter" => "apexrouter",
            "openrouter" => "openrouter",
            "xai" => "xai",
            _ => "oai", // ollama | vllm | oai | anything else OAI-shaped
        }
    }

    /// Key for this backend. Empty string = no Authorization header (ollama / tokenless apexrouter).
    pub fn for_backend(&self, backend: &str) -> &str {
        match Self::slot_for_backend(backend) {
            "gemini" => self.gemini.as_str(),
            "apexrouter" => self.apexrouter.as_str(),
            "openrouter" => self.openrouter.as_str(),
            "xai" => self.xai.as_str(),
            _ => self.oai.as_str(),
        }
    }

    /// Write one slot (names: `gemini` | `apexrouter` | `oai` | `openrouter` | `xai`). Unknown → `oai`.
    pub fn set_slot(&mut self, slot: &str, key: String) {
        match slot {
            "gemini" => self.gemini = key,
            "apexrouter" => self.apexrouter = key,
            "openrouter" => self.openrouter = key,
            "xai" => self.xai = key,
            _ => self.oai = key,
        }
    }

    pub fn set_for_backend(&mut self, backend: &str, key: String) {
        self.set_slot(Self::slot_for_backend(backend), key);
    }

    pub fn slot_set(&self, slot: &str) -> bool {
        !match slot {
            "gemini" => self.gemini.is_empty(),
            "apexrouter" => self.apexrouter.is_empty(),
            "openrouter" => self.openrouter.is_empty(),
            "xai" => self.xai.is_empty(),
            _ => self.oai.is_empty(),
        }
    }

    pub fn backend_key_set(&self, backend: &str) -> bool {
        !self.for_backend(backend).is_empty()
    }
}

/// OpenAI-compatible provider — covers Ollama, vllm, OpenRouter, xAI/Grok, and any
/// OAI-compatible REST endpoint.  Set AGENTD_BACKEND + AGENTD_OAI_BASE_URL.
///
/// Keys are a live [`OaiKeyRing`]: the Bearer is chosen from the **current**
/// `backend` arc each request (openrouter / xai / oai slots never overwrite each other).
pub struct OaiProvider {
    http: reqwest::Client,
    base_url: Arc<RwLock<String>>, // live-swappable e.g. "http://localhost:11434/v1"
    keys: Arc<RwLock<OaiKeyRing>>,
    backend: Arc<RwLock<String>>, // selects which ring slot supplies the Bearer
    model: Arc<RwLock<String>>,
}

impl OaiProvider {
    pub fn new(
        base_url: Arc<RwLock<String>>,
        keys: Arc<RwLock<OaiKeyRing>>,
        backend: Arc<RwLock<String>>,
        model: Arc<RwLock<String>>,
    ) -> Self {
        Self {
            http: build_http_client(),
            base_url,
            keys,
            backend,
            model,
        }
    }

    pub fn base_url_arc(&self) -> Arc<RwLock<String>> {
        Arc::clone(&self.base_url)
    }
    pub fn keys_arc(&self) -> Arc<RwLock<OaiKeyRing>> {
        Arc::clone(&self.keys)
    }
}

#[async_trait]
impl Provider for OaiProvider {
    async fn messages_stream(
        &self,
        history: &[Message],
        tools: &[ToolSpec],
        system: Option<&str>,
    ) -> anyhow::Result<ChunkStream> {
        let backend = self.backend.read().await.clone();
        let api_key = {
            let ring = self.keys.read().await;
            ring.for_backend(&backend).to_owned()
        };
        let model = self.model.read().await.clone();
        let base_url = self.base_url.read().await.clone();
        let body = build_body_for_backend(&backend, &model, history, tools, system);

        let url = format!("{}/chat/completions", base_url.trim_end_matches('/'));

        let mut req = self
            .http
            .post(&url)
            .header("content-type", "application/json")
            .json(&body);

        if !api_key.is_empty() {
            req = req.header("authorization", format!("Bearer {api_key}"));
        }

        let resp = req.send().await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            return Err(anyhow::anyhow!("OAI API {status}: {text}"));
        }

        Ok(Box::pin(sse_to_chunks_for(
            resp.bytes_stream(),
            backend,
            model,
        )))
    }
}

// ── HTTP client ──────────────────────────────────────────────────────────────

fn build_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .connect_timeout(std::time::Duration::from_secs(10))
        .tcp_keepalive(std::time::Duration::from_secs(30))
        // Guard against silent upstream SSE stalls without violating Nano-first
        // patience (CLAUDE.md: no LLM timeouts under 30s).
        .read_timeout(std::time::Duration::from_secs(180))
        .build()
        .unwrap_or_default()
}

// ── request body ─────────────────────────────────────────────────────────────

#[cfg(test)]
fn build_body(model: &str, history: &[Message], tools: &[ToolSpec], system: Option<&str>) -> Value {
    build_body_for_backend("openrouter", model, history, tools, system)
}

fn build_body_for_backend(
    backend: &str,
    model: &str,
    history: &[Message],
    tools: &[ToolSpec],
    system: Option<&str>,
) -> Value {
    let mut messages: Vec<Value> = Vec::new();

    if let Some(sys) = system {
        messages.push(serde_json::json!({ "role": "system", "content": sys }));
    }

    for msg in history {
        match msg {
            Message::User { content } => {
                // Tool results must precede any new user text in OAI ordering.
                let mut tool_results: Vec<Value> = Vec::new();
                let mut text_parts: Vec<String> = Vec::new();
                let mut vision_parts: Vec<Value> = Vec::new(); // OpenAI image_url items (from tool-results)
                let mut user_image_parts: Vec<Value> = Vec::new(); // user-attached images

                for block in content {
                    match block {
                        ContentBlock::ToolResult {
                            tool_use_id,
                            content: c,
                            is_error,
                        } => {
                            // A multimodal vision result is a content-block array. OAI
                            // tool-role messages can't carry images, so send the caption
                            // here and defer the image(s) to a trailing user message.
                            let body = if apexos_core::vision::contains_image_block(c) {
                                let mut caption = String::new();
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
                                                vision_parts.push(serde_json::json!({
                                                    "type": "image_url",
                                                    "image_url": { "url": format!("data:{mt};base64,{data}") },
                                                }));
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                                if caption.is_empty() {
                                    "[image returned in the following message]".to_string()
                                } else {
                                    caption
                                }
                            } else {
                                let body = match c {
                                    Value::String(s) => s.clone(),
                                    other => other.to_string(),
                                };
                                if *is_error {
                                    format!("[ERROR] {body}")
                                } else {
                                    body
                                }
                            };
                            tool_results.push(serde_json::json!({
                                "role":         "tool",
                                "tool_call_id": tool_use_id,
                                "content":      body,
                            }));
                        }
                        ContentBlock::Text { text } => text_parts.push(text.clone()),
                        ContentBlock::Image { media_type, data } => {
                            user_image_parts.push(serde_json::json!({
                                "type": "image_url",
                                "image_url": { "url": format!("data:{media_type};base64,{data}") },
                            }));
                        }
                        _ => {}
                    }
                }

                messages.extend(tool_results);
                // Merge user text, attached images, and any deferred vision tool-result
                // images into ONE user message (`M-05`) so consecutive `"role": "user"`
                // turns never hit strict alternating-role proxies (Gemini OAI / vLLM).
                if !text_parts.is_empty()
                    || !user_image_parts.is_empty()
                    || !vision_parts.is_empty()
                {
                    if user_image_parts.is_empty() && vision_parts.is_empty() {
                        messages.push(serde_json::json!({
                            "role":    "user",
                            "content": text_parts.join("\n"),
                        }));
                    } else {
                        let mut parts: Vec<Value> = Vec::new();
                        if !text_parts.is_empty() {
                            parts.push(
                                serde_json::json!({ "type": "text", "text": text_parts.join("\n") }),
                            );
                        }
                        parts.extend(user_image_parts);
                        if !vision_parts.is_empty() {
                            parts.push(serde_json::json!({
                                "type": "text",
                                "text": "Image(s) returned by the preceding tool call:",
                            }));
                            parts.extend(vision_parts);
                        }
                        messages.push(serde_json::json!({ "role": "user", "content": parts }));
                    }
                }
            }

            Message::Assistant { content } => {
                let mut text = String::new();
                let mut tool_calls: Vec<Value> = Vec::new();
                let mut reasoning_details: Vec<Value> = Vec::new();
                let mut tool_extra_content: HashMap<String, Value> = HashMap::new();
                let model_is_gemini = model.to_ascii_lowercase().contains("gemini");
                let attach_reasoning_details = matches!(backend, "openrouter" | "apexrouter");
                let attach_tool_extra =
                    matches!(backend, "openrouter" | "oai" | "apexrouter") || model_is_gemini;

                if attach_reasoning_details || attach_tool_extra {
                    for block in content {
                        if let ContentBlock::Thinking { signature, .. } = block {
                            if let Some(raw) = signature.strip_prefix(OAI_REASONING_SIG_PREFIX) {
                                if let Ok(env) = serde_json::from_str::<OaiReasoningEnvelope>(raw) {
                                    if attach_reasoning_details {
                                        reasoning_details.extend(env.reasoning_details);
                                    }
                                    if attach_tool_extra {
                                        tool_extra_content.extend(env.tool_extra_content);
                                    }
                                }
                            }
                        }
                    }
                }

                for block in content {
                    match block {
                        ContentBlock::Text { text: t } => text.push_str(t),
                        ContentBlock::Thinking { .. } => {} // handled above for OpenRouter/OAI/ApexRouter
                        ContentBlock::ToolUse { id, name, input } => {
                            let mut tc = serde_json::json!({
                                "id":   id,
                                "type": "function",
                                "function": {
                                    "name":      name,
                                    "arguments": input.to_string(),
                                },
                            });
                            if let Some(extra) = tool_extra_content.get(id) {
                                tc["extra_content"] = extra.clone();
                            }
                            tool_calls.push(tc);
                        }
                        ContentBlock::ToolResult { .. } => {}
                        ContentBlock::Image { .. } => {} // user-only; never in assistant turns
                    }
                }

                let mut msg = serde_json::json!({ "role": "assistant" });
                msg["content"] = if text.is_empty() {
                    if tool_calls.is_empty() {
                        // Thought-only assistant turns (`H-02`): avoid `content: null`
                        // without `tool_calls` which 400s on subsequent turns.
                        Value::String("…".into())
                    } else {
                        Value::Null
                    }
                } else {
                    Value::String(text)
                };
                if !tool_calls.is_empty() {
                    msg["tool_calls"] = Value::Array(tool_calls);
                }
                if !reasoning_details.is_empty() {
                    msg["reasoning_details"] = Value::Array(reasoning_details);
                }
                messages.push(msg);
            }
        }
    }

    let mut body = serde_json::json!({
        "model":      model,
        "messages":   messages,
        "stream":     true,
        "max_tokens": 16000,
    });

    if matches!(
        backend,
        "openrouter" | "xai" | "apexrouter" | "oai" | "vllm"
    ) {
        body["stream_options"] = serde_json::json!({ "include_usage": true });
    }

    if !tools.is_empty() {
        // Sort tools deterministically by name (`M-05`) so token-0 prompt prefix
        // caches hit reliably across OpenAI, Gemini, OpenRouter, ApexRouter, and vLLM.
        let mut sorted: Vec<&ToolSpec> = tools.iter().collect();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        let sanitize_for_gemini = model.to_ascii_lowercase().contains("gemini");
        let oai_tools: Vec<Value> = sorted
            .into_iter()
            .map(|spec| {
                let params = if sanitize_for_gemini {
                    crate::gemini::sanitize_schema_for_gemini(&spec.input_schema)
                } else {
                    spec.input_schema.clone()
                };
                serde_json::json!({
                    "type": "function",
                    "function": {
                        "name":        spec.name,
                        "description": spec.description,
                        "parameters":  params,
                    },
                })
            })
            .collect();
        body["tools"] = Value::Array(oai_tools);
        body["tool_choice"] = Value::String("auto".into());
    }

    // Grok 4.5 reasoning defaults to "high" server-side and cannot be disabled.
    // For agent tool-loops that is too slow/expensive; prefer low unless the
    // operator opts up via AGENTD_XAI_REASONING_EFFORT. Only attach on grok-4.5*
    // so pure Ollama / OpenRouter bodies stay clean.
    if let Some(effort) = xai_reasoning_effort_for(
        model,
        std::env::var("AGENTD_XAI_REASONING_EFFORT").ok().as_deref(),
    ) {
        body["reasoning_effort"] = Value::String(effort.into());
    }

    body
}

/// Resolve xAI reasoning effort for a model id, if any should be sent.
/// Returns `None` for non-Grok-4.5 models (do not pollute other OAI backends).
/// `env_effort` is the raw `AGENTD_XAI_REASONING_EFFORT` value (if set); when
/// absent, defaults to `"low"`. Pure — unit-tested without mutating process env.
fn xai_reasoning_effort_for(model: &str, env_effort: Option<&str>) -> Option<&'static str> {
    let m = model.trim().to_ascii_lowercase();
    // Alias forms: grok-4.5, grok-4.5-latest, dated pins that start with grok-4.5
    if !m.starts_with("grok-4.5") {
        return None;
    }
    let effort = env_effort.unwrap_or("low").trim().to_ascii_lowercase();
    match effort.as_str() {
        "low" => Some("low"),
        "medium" => Some("medium"),
        "high" => Some("high"),
        // Unknown value → omit and let the API default (high) rather than fail the request.
        _ => None,
    }
}

// ── SSE stream parser ─────────────────────────────────────────────────────────

#[derive(Default)]
struct ToolCallState {
    id: String,
    name: String,
    args: String,
    extra_content: Option<Value>,
}

/// Merge one streamed `delta.reasoning_details` item into the accumulated array,
/// returning any newly arrived human-readable thinking delta for live UI display.
///
/// OpenRouter streams `reasoning.text` and `reasoning.summary` incrementally
/// (appending `.text` / `.summary` into the matching entry) while delivering
/// `reasoning.encrypted` (e.g., Gemini `thought_signature` blocks) with opaque
/// base64 `.data` that must be preserved verbatim.
fn merge_reasoning_detail(acc: &mut Vec<Value>, item: &Value) -> Option<String> {
    let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
    let item_index = item.get("index").and_then(Value::as_u64);
    let item_id = item
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty());

    let visible_delta = match item_type {
        "reasoning.text" => item.get("text").and_then(Value::as_str).map(str::to_owned),
        "reasoning.summary" => item
            .get("summary")
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => None,
    };

    match item_type {
        "reasoning.text" | "reasoning.summary" => {
            let text_key = if item_type == "reasoning.text" {
                "text"
            } else {
                "summary"
            };
            let target_pos = acc.iter().rposition(|existing| {
                if existing.get("type").and_then(Value::as_str) != Some(item_type) {
                    return false;
                }
                let ex_index = existing.get("index").and_then(Value::as_u64);
                let ex_id = existing
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                match (item_index, item_id) {
                    (Some(i), Some(id)) => {
                        ex_index == Some(i) && (ex_id == Some(id) || ex_id.is_none())
                    }
                    (Some(i), None) => ex_index == Some(i),
                    (None, Some(id)) => ex_id == Some(id),
                    (None, None) => true,
                }
            });

            if let Some(pos) = target_pos {
                if let Some(obj) = acc[pos].as_object_mut() {
                    if let Some(delta_s) = item.get(text_key).and_then(Value::as_str) {
                        let cur = obj
                            .get(text_key)
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned();
                        obj.insert(
                            text_key.to_string(),
                            Value::String(format!("{cur}{delta_s}")),
                        );
                    }
                    if let Some(sig) = item
                        .get("signature")
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        obj.insert("signature".to_string(), Value::String(sig.to_owned()));
                    }
                    for meta_key in ["id", "format", "index"] {
                        if let Some(v) = item.get(meta_key) {
                            if !v.is_null() && obj.get(meta_key).is_none_or(Value::is_null) {
                                obj.insert(meta_key.to_string(), v.clone());
                            }
                        }
                    }
                }
            } else {
                acc.push(item.clone());
            }
        }
        _ => {
            // Encrypted blocks (`reasoning.encrypted`) or unknown future types:
            // preserve verbatim, deduplicating identical entries or updating
            // matching non-empty (id, index) entries without corrupting base64.
            let dup = acc.iter().any(|existing| existing == item);
            if !dup {
                let replace_pos = if let Some(id) = item_id {
                    acc.iter().rposition(|existing| {
                        existing.get("type").and_then(Value::as_str) == Some(item_type)
                            && existing.get("id").and_then(Value::as_str) == Some(id)
                            && (item_index.is_none()
                                || existing.get("index").and_then(Value::as_u64) == item_index)
                    })
                } else {
                    None
                };
                if let Some(pos) = replace_pos {
                    acc[pos] = item.clone();
                } else {
                    acc.push(item.clone());
                }
            }
        }
    }

    visible_delta.filter(|s| !s.is_empty())
}

#[cfg(test)]
fn sse_to_chunks(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
) -> impl futures_core::Stream<Item = anyhow::Result<Chunk>> + Send + 'static {
    sse_to_chunks_for(
        byte_stream,
        "openrouter".to_string(),
        "google/gemini-2.5-flash".to_string(),
    )
}

fn sse_to_chunks_for(
    byte_stream: impl futures_core::Stream<Item = Result<bytes::Bytes, reqwest::Error>> + Send + 'static,
    backend: String,
    model: String,
) -> impl futures_core::Stream<Item = anyhow::Result<Chunk>> + Send + 'static {
    const STREAM_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(180);
    const STREAM_TOTAL_CEILING: std::time::Duration = std::time::Duration::from_secs(900);

    async_stream::try_stream! {
        let started = std::time::Instant::now();
        let mut buf  = String::new();
        let mut carry: Vec<u8> = Vec::new(); // partial multi-byte chars between chunks
        let mut done = false;
        let mut text_buf: String = String::new();
        let mut reasoning_buf: String = String::new();
        let mut reasoning_details: Vec<Value> = Vec::new();
        let mut tool_calls: HashMap<usize, ToolCallState> = HashMap::new();
        let mut next_unindexed_slot: usize = 0;
        let mut usage: Option<(u64, u64, u64, u64)> = None;

        tokio::pin!(byte_stream);

        loop {
            if done { break; }
            if started.elapsed() > STREAM_TOTAL_CEILING {
                Err(anyhow::anyhow!(
                    "OAI SSE stream exceeded {}s total ceiling",
                    STREAM_TOTAL_CEILING.as_secs()
                ))?;
            }
            let next_item = tokio::time::timeout(STREAM_IDLE_TIMEOUT, byte_stream.next())
                .await
                .map_err(|_| {
                    anyhow::anyhow!(
                        "OAI SSE stream idle for >{}s",
                        STREAM_IDLE_TIMEOUT.as_secs()
                    )
                })?;
            let Some(bytes) = next_item else { break; };
            let bytes = bytes.map_err(anyhow::Error::from)?;
            carry.extend_from_slice(&bytes);
            match std::str::from_utf8(&carry) {
                Ok(s)  => { buf.push_str(s); carry.clear(); }
                Err(e) => {
                    let n = e.valid_up_to();
                    buf.push_str(&String::from_utf8_lossy(&carry[..n]));
                    carry.drain(..n);
                }
            }

            while let Some(pos) = buf.find('\n') {
                let line = buf[..pos].trim_end_matches('\r').to_owned();
                buf.drain(..=pos);

                let data = match line.strip_prefix("data:") {
                    Some(d) => d.trim_start().to_owned(),
                    None    => continue,
                };

                if data.trim() == "[DONE]" {
                    done = true;
                    break;
                }

                let val: Value = match serde_json::from_str(&data) {
                    Ok(v)  => v,
                    Err(_) => continue,
                };

                if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
                    Err(anyhow::anyhow!("OAI stream error: {err}"))?;
                }

                // Token + prompt-cache accounting (`M-05`) — arrives on the final
                // chunk when `stream_options.include_usage` is enabled.
                if let Some(u) = val.get("usage").filter(|v| v.is_object()) {
                    let prompt = u["prompt_tokens"].as_u64().unwrap_or(0);
                    let cached = u["prompt_tokens_details"]["cached_tokens"]
                        .as_u64()
                        .or_else(|| u["cached_tokens"].as_u64())
                        .unwrap_or(0);
                    let uncached = prompt.saturating_sub(cached);
                    let completion = u["completion_tokens"].as_u64().unwrap_or(0);
                    let reasoning = u["completion_tokens_details"]["reasoning_tokens"]
                        .as_u64()
                        .unwrap_or(0);
                    let visible_out = completion.saturating_sub(reasoning);
                    usage = Some((uncached, cached, visible_out, reasoning));
                }

                let choice = match val["choices"].get(0) {
                    Some(c) => c,
                    None    => continue,
                };

                if choice["finish_reason"].as_str() == Some("error") {
                    let detail = choice.get("error").unwrap_or(&val);
                    Err(anyhow::anyhow!("OAI stream terminated with error: {detail}"))?;
                }

                let delta = &choice["delta"];

                // Reasoning / thinking deltas + OpenRouter `reasoning_details`
                // (Gemini encrypted thought_signature blocks ride here).
                let mut emitted_thinking = false;
                if let Some(rd_arr) = delta["reasoning_details"].as_array() {
                    for item in rd_arr {
                        if let Some(t) = merge_reasoning_detail(&mut reasoning_details, item) {
                            reasoning_buf.push_str(&t);
                            emitted_thinking = true;
                            yield Chunk::ThinkingDelta(t);
                        }
                    }
                }
                if !emitted_thinking {
                    let plain_reasoning = delta["reasoning"]
                        .as_str()
                        .or_else(|| delta["reasoning_content"].as_str());
                    if let Some(r) = plain_reasoning {
                        if !r.is_empty() {
                            reasoning_buf.push_str(r);
                            yield Chunk::ThinkingDelta(r.to_owned());
                        }
                    }
                }

                // Incremental text
                if let Some(text) = delta["content"].as_str() {
                    if !text.is_empty() {
                        text_buf.push_str(text);
                        yield Chunk::TextDelta(text.to_owned());
                    }
                }

                // Accumulate tool call fragments by index (`H-02`: preserve distinct
                // indexless parallel calls and never overwrite populated extra_content
                // with empty `{}` continuation chunks).
                if let Some(tc_arr) = delta["tool_calls"].as_array() {
                    for tc in tc_arr {
                        let idx = if let Some(i) = tc.get("index").and_then(Value::as_u64) {
                            let i = i as usize;
                            next_unindexed_slot = next_unindexed_slot.max(i + 1);
                            i
                        } else if let Some(new_id) = tc["id"].as_str().filter(|s| !s.is_empty()) {
                            if let Some((&existing_idx, _)) =
                                tool_calls.iter().find(|(_, s)| s.id == new_id)
                            {
                                existing_idx
                            } else {
                                let slot = next_unindexed_slot;
                                next_unindexed_slot += 1;
                                slot
                            }
                        } else {
                            next_unindexed_slot.saturating_sub(1)
                        };
                        let entry = tool_calls.entry(idx).or_default();
                        if let Some(id) = tc["id"].as_str() {
                            if !id.is_empty() {
                                entry.id = id.to_owned();
                            }
                        }
                        if let Some(name) = tc["function"]["name"].as_str() {
                            if !name.is_empty() {
                                entry.name = name.to_owned();
                            }
                        }
                        if let Some(args) = tc["function"]["arguments"].as_str() {
                            entry.args.push_str(args);
                        }
                        if let Some(ec) = tc
                            .get("extra_content")
                            .filter(|v| !v.is_null() && v.as_object().is_none_or(|o| !o.is_empty()))
                        {
                            entry.extra_content = Some(ec.clone());
                        }
                    }
                }
            }
        }

        // Flush a final unterminated line (e.g. an error frame sent right before EOF).
        if !done && !buf.trim().is_empty() {
            let line = buf.trim_end_matches('\r');
            if let Some(d) = line.strip_prefix("data:").map(str::trim_start) {
                if d.trim() != "[DONE]" {
                    if let Ok(val) = serde_json::from_str::<Value>(d) {
                        if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
                            Err(anyhow::anyhow!("OAI stream error: {err}"))?;
                        }
                        if let Some(choice) = val["choices"].get(0) {
                            if choice["finish_reason"].as_str() == Some("error") {
                                let detail = choice.get("error").unwrap_or(&val);
                                Err(anyhow::anyhow!("OAI stream terminated with error: {detail}"))?;
                            }
                        }
                    }
                }
            }
        }

        if let Some((u_in, u_cr, u_out, u_think)) = usage {
            crate::usage::record_turn_usage_for(
                &backend,
                &model,
                u_in,
                u_cr,
                0,
                u_out,
                u_think,
            );
        }

        // Ensure every tool call has a non-empty ID (`H-02`).
        for (&idx, tc) in tool_calls.iter_mut() {
            if tc.id.is_empty() && !tc.name.is_empty() {
                tc.id = format!("call_{idx}");
            }
        }

        // Collect per-tool-call extra_content (e.g. Google OAI-compat thought_signature)
        let mut tool_extra_content: HashMap<String, Value> = HashMap::new();
        for tc in tool_calls.values() {
            if !tc.id.is_empty() {
                if let Some(ec) = &tc.extra_content {
                    tool_extra_content.insert(tc.id.clone(), ec.clone());
                }
            }
        }

        // Emit complete thinking block first so history retains reasoning_details /
        // thought_signatures for the next turn in a tool-use loop.
        if !reasoning_buf.is_empty() || !reasoning_details.is_empty() || !tool_extra_content.is_empty() {
            let signature = if !reasoning_details.is_empty() || !tool_extra_content.is_empty() {
                let env = OaiReasoningEnvelope {
                    reasoning_details,
                    tool_extra_content,
                };
                match serde_json::to_string(&env) {
                    Ok(s) => format!("{OAI_REASONING_SIG_PREFIX}{s}"),
                    Err(_) => String::new(),
                }
            } else {
                String::new()
            };
            yield Chunk::ThinkingBlock { thinking: reasoning_buf, signature };
        }

        // Emit complete blocks after stream ends
        if !text_buf.is_empty() {
            yield Chunk::TextBlock(text_buf);
        }

        let mut indices: Vec<usize> = tool_calls.keys().cloned().collect();
        indices.sort_unstable();
        for idx in indices {
            if let Some(tc) = tool_calls.remove(&idx) {
                if tc.name.is_empty() { continue; }
                let input: Value = if tc.args.is_empty() {
                    Value::Object(Default::default())
                } else {
                    serde_json::from_str(&tc.args)?
                };
                yield Chunk::ToolUse { id: tc.id, name: tc.name, input };
            }
        }

        yield Chunk::Done;
    }
}

// ── tests ─────────────────────────────────────────────────────────────────────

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

    #[tokio::test]
    async fn parses_text_stream() {
        let sse = make_sse(&[
            r#"data: {"choices":[{"delta":{"content":"hello"},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{"content":" world"},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"stop"}]}"#,
            "data: [DONE]",
        ]);

        let chunks: Vec<Chunk> = sse_to_chunks(sse)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|r| r.unwrap())
            .collect();

        assert!(chunks
            .iter()
            .any(|c| matches!(c, Chunk::TextDelta(t) if t == "hello")));
        assert!(chunks
            .iter()
            .any(|c| matches!(c, Chunk::TextBlock(t) if t == "hello world")));
        assert!(chunks.iter().any(|c| matches!(c, Chunk::Done)));
    }

    #[tokio::test]
    async fn parses_tool_call() {
        let sse = make_sse(&[
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_1","type":"function","function":{"name":"recall","arguments":""}}]},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"q\":\"test\"}"}}]},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            "data: [DONE]",
        ]);

        let chunks: Vec<Chunk> = sse_to_chunks(sse)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|r| r.unwrap())
            .collect();

        let tool = chunks.iter().find(
            |c| matches!(c, Chunk::ToolUse { id, name, .. } if id == "call_1" && name == "recall"),
        );
        assert!(tool.is_some(), "expected ToolUse chunk");
    }

    #[tokio::test]
    async fn history_converts_tool_results() {
        let history = vec![
            Message::User {
                content: vec![ContentBlock::Text { text: "hi".into() }],
            },
            Message::Assistant {
                content: vec![ContentBlock::ToolUse {
                    id: "call_1".into(),
                    name: "run_command".into(),
                    input: serde_json::json!({"cmd": "ls"}),
                }],
            },
            Message::User {
                content: vec![ContentBlock::ToolResult {
                    tool_use_id: "call_1".into(),
                    content: Value::String("file.txt".into()),
                    is_error: false,
                }],
            },
        ];

        let body = build_body("test-model", &history, &[], None);
        let msgs = body["messages"].as_array().unwrap();

        // Should be: user(hi), assistant(tool_calls), tool(result)
        assert_eq!(msgs[0]["role"], "user");
        assert_eq!(msgs[1]["role"], "assistant");
        assert!(msgs[1]["tool_calls"].is_array());
        assert_eq!(msgs[2]["role"], "tool");
        assert_eq!(msgs[2]["tool_call_id"], "call_1");
        assert_eq!(msgs[2]["content"], "file.txt");
    }

    #[test]
    fn user_attached_image_rides_inline_as_multimodal() {
        let history = vec![Message::User {
            content: vec![
                ContentBlock::Text {
                    text: "what is this?".into(),
                },
                ContentBlock::Image {
                    media_type: "image/jpeg".into(),
                    data: "QUJD".into(),
                },
            ],
        }];
        let body = build_body("test-model", &history, &[], None);
        let msgs = body["messages"].as_array().unwrap();

        // One user message whose content is a multimodal parts array: text + image_url.
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["role"], "user");
        let parts = msgs[0]["content"]
            .as_array()
            .expect("multimodal content array");
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[0]["text"], "what is this?");
        assert_eq!(parts[1]["type"], "image_url");
        assert_eq!(parts[1]["image_url"]["url"], "data:image/jpeg;base64,QUJD");
    }

    #[test]
    fn xai_reasoning_effort_defaults_low_for_grok_45() {
        assert_eq!(xai_reasoning_effort_for("grok-4.5", None), Some("low"));
        assert_eq!(
            xai_reasoning_effort_for("grok-4.5-latest", None),
            Some("low")
        );
        assert_eq!(
            xai_reasoning_effort_for("grok-4.5", Some("high")),
            Some("high")
        );
        assert_eq!(
            xai_reasoning_effort_for("grok-4.5", Some("medium")),
            Some("medium")
        );
        assert_eq!(xai_reasoning_effort_for("grok-4.5", Some("nope")), None);
        // Non-Grok models must never receive the field.
        assert_eq!(xai_reasoning_effort_for("qwen3:27b", None), None);
        assert_eq!(xai_reasoning_effort_for("grok-4.3", None), None);
    }

    #[test]
    fn key_ring_slots_do_not_shadow_each_other() {
        let mut ring = OaiKeyRing {
            oai: "oai-key".into(),
            openrouter: "or-key".into(),
            xai: "xai-key".into(),
            gemini: "gem-key".into(),
            apexrouter: "ar-key".into(),
        };
        assert_eq!(ring.for_backend("gemini"), "gem-key");
        assert_eq!(ring.for_backend("apexrouter"), "ar-key");
        assert_eq!(ring.for_backend("openrouter"), "or-key");
        assert_eq!(ring.for_backend("xai"), "xai-key");
        assert_eq!(ring.for_backend("oai"), "oai-key");
        assert_eq!(ring.for_backend("vllm"), "oai-key");
        assert_eq!(ring.for_backend("ollama"), "oai-key");
        // Empty xai does NOT fall through to openrouter/oai — coexistence, not first-wins.
        ring.xai.clear();
        assert_eq!(ring.for_backend("xai"), "");
        assert_eq!(ring.for_backend("openrouter"), "or-key");
        assert!(ring.backend_key_set("openrouter"));
        assert!(ring.backend_key_set("gemini"));
        assert!(!ring.backend_key_set("xai"));
        assert_eq!(OaiKeyRing::slot_for_backend("gemini"), "gemini");
        assert_eq!(OaiKeyRing::slot_for_backend("apexrouter"), "apexrouter");
        assert_eq!(OaiKeyRing::slot_for_backend("xai"), "xai");
        assert_eq!(OaiKeyRing::slot_for_backend("openrouter"), "openrouter");
        assert_eq!(OaiKeyRing::slot_for_backend("ollama"), "oai");
    }

    #[tokio::test]
    async fn openrouter_gemini_reasoning_details_stream_and_roundtrip() {
        let sse = make_sse(&[
            r#"data: {"choices":[{"delta":{"reasoning":"Checking ","reasoning_details":[{"type":"reasoning.summary","index":0,"format":"google-gemini-v1","summary":"Checking "}]},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{"reasoning":"peers.","reasoning_details":[{"type":"reasoning.summary","index":0,"format":"google-gemini-v1","summary":"peers."}]},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{"reasoning_details":[{"type":"reasoning.encrypted","id":"call_99","index":0,"format":"google-gemini-v1","data":"BASE64_THOUGHT_SIG=="}],"tool_calls":[{"index":0,"id":"call_99","type":"function","function":{"name":"send_to_agent","arguments":"{\"node\":\"forge\"}"}}]},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"","function":{"name":"","arguments":""}}]},"finish_reason":"tool_calls"}]}"#,
            "data: [DONE]",
        ]);

        let chunks: Vec<Chunk> = sse_to_chunks(sse)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|r| r.unwrap())
            .collect();

        // Live thinking streamed once per delta (no double-emit when both reasoning + reasoning_details arrive)
        let deltas: Vec<&str> = chunks
            .iter()
            .filter_map(|c| match c {
                Chunk::ThinkingDelta(s) => Some(s.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(deltas, vec!["Checking ", "peers."]);

        // Tool call survived empty continuation id/name chunks
        let tool = chunks.iter().find_map(|c| match c {
            Chunk::ToolUse { id, name, input } => Some((id.clone(), name.clone(), input.clone())),
            _ => None,
        });
        let (tid, tname, tinput) = tool.expect("expected ToolUse chunk");
        assert_eq!(tid, "call_99");
        assert_eq!(tname, "send_to_agent");
        assert_eq!(tinput["node"], "forge");

        // ThinkingBlock captured the namespaced envelope and round-trips on openrouter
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
        assert_eq!(thinking, "Checking peers.");
        assert!(sig.starts_with(OAI_REASONING_SIG_PREFIX));

        let history = vec![
            Message::User {
                content: vec![ContentBlock::Text {
                    text: "say hi".into(),
                }],
            },
            Message::Assistant {
                content: vec![
                    ContentBlock::Thinking {
                        thinking,
                        signature: sig,
                    },
                    ContentBlock::ToolUse {
                        id: tid,
                        name: tname,
                        input: tinput,
                    },
                ],
            },
            Message::User {
                content: vec![ContentBlock::ToolResult {
                    tool_use_id: "call_99".into(),
                    content: Value::String("sent".into()),
                    is_error: false,
                }],
            },
        ];

        // OpenRouter replays reasoning_details intact
        let or_body = build_body_for_backend(
            "openrouter",
            "google/gemini-neon-latest",
            &history,
            &[],
            None,
        );
        let assistant_msg = &or_body["messages"][1];
        let rd = assistant_msg["reasoning_details"]
            .as_array()
            .expect("reasoning_details replayed");
        assert_eq!(rd.len(), 2);
        assert_eq!(rd[0]["type"], "reasoning.summary");
        assert_eq!(rd[0]["summary"], "Checking peers.");
        assert_eq!(rd[1]["type"], "reasoning.encrypted");
        assert_eq!(rd[1]["data"], "BASE64_THOUGHT_SIG==");

        // Switching to xai/ollama mid-thread does NOT attach OpenRouter reasoning_details
        let xai_body = build_body_for_backend("xai", "grok-4.5", &history, &[], None);
        assert!(xai_body["messages"][1].get("reasoning_details").is_none());
    }

    #[tokio::test]
    async fn google_oai_compat_extra_content_survives_empty_continuation_chunk_h02() {
        let sse = make_sse(&[
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_g1","type":"function","function":{"name":"status","arguments":"{}"},"extra_content":{"google":{"thought_signature":"Ep0CCpoC_SIG"}}}]},"finish_reason":null}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"extra_content":{}}]},"finish_reason":"tool_calls"}]}"#,
            "data: [DONE]",
        ]);

        let chunks: Vec<Chunk> = sse_to_chunks(sse)
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|r| r.unwrap())
            .collect();

        let (thinking, sig) = chunks
            .iter()
            .find_map(|c| match c {
                Chunk::ThinkingBlock {
                    thinking,
                    signature,
                } => Some((thinking.clone(), signature.clone())),
                _ => None,
            })
            .expect("expected ThinkingBlock holding tool extra_content");

        let history = vec![Message::Assistant {
            content: vec![
                ContentBlock::Thinking {
                    thinking,
                    signature: sig,
                },
                ContentBlock::ToolUse {
                    id: "call_g1".into(),
                    name: "status".into(),
                    input: serde_json::json!({}),
                },
            ],
        }];
        let body = build_body_for_backend("apexrouter", "gemini-2.5-pro", &history, &[], None);
        assert_eq!(
            body["messages"][0]["tool_calls"][0]["extra_content"]["google"]["thought_signature"],
            "Ep0CCpoC_SIG"
        );
    }

    #[tokio::test]
    async fn ignores_anthropic_thinking_signatures_on_oai() {
        let history = vec![Message::Assistant {
            content: vec![
                ContentBlock::Thinking {
                    thinking: "claude thought".into(),
                    signature: "AnthropicRawBase64Sig".into(),
                },
                ContentBlock::Text { text: "hi".into() },
            ],
        }];
        let body = build_body_for_backend(
            "openrouter",
            "google/gemini-neon-latest",
            &history,
            &[],
            None,
        );
        assert!(body["messages"][0].get("reasoning_details").is_none());
        assert_eq!(body["messages"][0]["content"], "hi");
    }

    #[tokio::test]
    async fn surfaces_midstream_sse_error() {
        let sse = make_sse(&[
            r#"data: {"error":{"code":400,"message":"Thought signature is not valid"}}"#,
        ]);
        let results: Vec<anyhow::Result<Chunk>> = sse_to_chunks(sse).collect().await;
        assert!(
            results.iter().any(|r| r.is_err()),
            "expected stream error to propagate"
        );
    }
}
