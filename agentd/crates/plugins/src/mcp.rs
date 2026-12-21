use anyhow::{anyhow, Result};
use apexos_core::{ToolOutput, ToolSpec};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
    process::Child,
    sync::{oneshot, Mutex},
};

/// MCP protocol version we negotiate.
const PROTOCOL_VERSION: &str = "2024-11-05";

/// Bounded handshake timeout for `initialize` and `tools/list` so a wedged
/// plugin at startup cannot freeze the supervisor for the 30-minute tool window.
const HANDSHAKE_TIMEOUT_SECS: u64 = 15;

/// Hard ceiling on a single JSON-RPC line from a plugin (`32 MiB`) so a runaway
/// child process emitting gigabytes without a newline cannot OOM `agentd`.
pub const MAX_MCP_FRAME_BYTES: usize = 32 * 1024 * 1024;

/// Outcome of reading a single bounded newline-delimited frame.
pub enum BoundedLine {
    Eof,
    Line(String),
    Oversized { head: String },
}

/// Read up to `\n` with a hard memory cap (`max_bytes`) and lossy UTF-8
/// conversion so neither non-UTF-8 bytes nor an unbounded line kills or OOMs
/// the host reader loop.
pub async fn read_bounded_line<R>(reader: &mut R, max_bytes: usize) -> std::io::Result<BoundedLine>
where
    R: tokio::io::AsyncBufRead + Unpin,
{
    let mut buf = Vec::new();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            if buf.is_empty() && !oversized {
                return Ok(BoundedLine::Eof);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            if !oversized {
                let remaining = max_bytes.saturating_sub(buf.len());
                if pos <= remaining {
                    buf.extend_from_slice(&available[..pos]);
                } else {
                    let keep = remaining.min(4096usize.saturating_sub(buf.len()));
                    buf.extend_from_slice(&available[..keep]);
                    oversized = true;
                }
            }
            reader.consume(pos + 1);
            break;
        } else {
            let len = available.len();
            if !oversized {
                let remaining = max_bytes.saturating_sub(buf.len());
                if len <= remaining {
                    buf.extend_from_slice(available);
                } else {
                    let keep = remaining.min(4096usize.saturating_sub(buf.len()));
                    buf.extend_from_slice(&available[..keep]);
                    oversized = true;
                }
            }
            reader.consume(len);
        }
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    if oversized {
        let head_len = buf.len().min(4096);
        Ok(BoundedLine::Oversized {
            head: String::from_utf8_lossy(&buf[..head_len]).into_owned(),
        })
    } else {
        Ok(BoundedLine::Line(
            String::from_utf8_lossy(&buf).into_owned(),
        ))
    }
}

fn extract_jsonrpc_id_hint(head: &str) -> Option<u64> {
    let idx = head.find("\"id\"")?;
    let after = head[idx + 4..].trim_start();
    let after = after.strip_prefix(':')?.trim_start();
    let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse::<u64>().ok()
}

/// Async JSON-RPC client attached to a child process's stdio.
///
/// Wire format: newline-delimited JSON (no Content-Length framing).
/// A background reader task dispatches incoming response lines to
/// pending oneshot channels keyed by request id.
pub struct McpClient {
    write_tx: tokio::sync::mpsc::Sender<String>,
    pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>>,
    closed: Arc<AtomicBool>,
    next_id: Arc<AtomicU64>,
}

impl McpClient {
    /// Attach to a freshly-spawned child, wiring stdin/stdout.
    /// Call [`initialize`] next; do NOT send any requests before that.
    pub async fn attach(child: &mut Child) -> Result<Self> {
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| anyhow!("child has no stdin"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("child has no stdout"))?;
        let (client, _closed) = Self::attach_io(stdout, stdin).await?;
        Ok(client)
    }

    /// Attach to any async read/write pair (child stdio or a Unix stream).
    /// The returned receiver fires when the reader hits EOF (peer gone).
    pub async fn attach_io<R, W>(stdout: R, mut stdin: W) -> Result<(Self, oneshot::Receiver<()>)>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let pending: Arc<Mutex<HashMap<u64, oneshot::Sender<Value>>>> =
            Arc::new(Mutex::new(HashMap::new()));
        let closed = Arc::new(AtomicBool::new(false));

        let (write_tx, mut write_rx) = tokio::sync::mpsc::channel::<String>(64);

        tokio::spawn(async move {
            while let Some(msg) = write_rx.recv().await {
                if stdin.write_all(msg.as_bytes()).await.is_err() {
                    break;
                }
            }
        });

        let (closed_tx, closed_rx) = oneshot::channel();
        let pending_clone = pending.clone();
        let closed_clone = closed.clone();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            loop {
                match read_bounded_line(&mut reader, MAX_MCP_FRAME_BYTES).await {
                    Ok(BoundedLine::Line(line)) => {
                        let line = line.trim();
                        if line.is_empty() {
                            continue;
                        }
                        let msg: Value = match serde_json::from_str(line) {
                            Ok(v) => v,
                            Err(_) => continue,
                        };
                        if let Some(id) = msg.get("id").and_then(|v| v.as_u64()) {
                            if let Some(tx) = pending_clone.lock().await.remove(&id) {
                                let _ = tx.send(msg);
                            }
                        }
                    }
                    Ok(BoundedLine::Oversized { head }) => {
                        eprintln!(
                            "[mcp] dropped oversized plugin frame (> {} MiB)",
                            MAX_MCP_FRAME_BYTES / (1024 * 1024)
                        );
                        if let Some(id) = extract_jsonrpc_id_hint(&head) {
                            if let Some(tx) = pending_clone.lock().await.remove(&id) {
                                let _ = tx.send(json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": {
                                        "code": -32000,
                                        "message": "MCP response exceeded 32 MiB frame limit"
                                    }
                                }));
                            }
                        }
                    }
                    Ok(BoundedLine::Eof) | Err(_) => break,
                }
            }
            // Peer stdout hit EOF — mark closed and drop all pending oneshot
            // senders under the same lock so in-flight requests fail immediately
            // instead of blocking for AGENTD_TOOL_RESULT_TIMEOUT_SECS (30 min).
            {
                let mut map = pending_clone.lock().await;
                closed_clone.store(true, Ordering::Release);
                map.clear();
            }
            let _ = closed_tx.send(());
        });

        Ok((
            Self {
                write_tx,
                pending,
                closed,
                next_id: Arc::new(AtomicU64::new(1)),
            },
            closed_rx,
        ))
    }

    /// Perform the MCP initialize handshake.
    pub async fn initialize(&self) -> Result<()> {
        self.request_with_timeout(
            "initialize",
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities":    {},
                "clientInfo":      { "name": "agentd", "version": env!("CARGO_PKG_VERSION") },
            }),
            std::time::Duration::from_secs(HANDSHAKE_TIMEOUT_SECS),
        )
        .await?;
        // initialized notification has no id and expects no response.
        self.notify("notifications/initialized", json!({})).await
    }

    /// Retrieve the tool manifest from the server.
    pub async fn list_tools(&self) -> Result<Vec<ToolSpec>> {
        let result = self
            .request_with_timeout(
                "tools/list",
                json!({}),
                std::time::Duration::from_secs(HANDSHAKE_TIMEOUT_SECS),
            )
            .await?;
        let tools = result["tools"]
            .as_array()
            .ok_or_else(|| anyhow!("tools/list: missing tools array"))?;

        tools
            .iter()
            .map(|t| {
                Ok(ToolSpec {
                    name: t["name"]
                        .as_str()
                        .ok_or_else(|| anyhow!("tool missing name"))?
                        .to_string(),
                    description: t
                        .get("description")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string(),
                    input_schema: t.get("inputSchema").cloned().unwrap_or(json!({})),
                })
            })
            .collect()
    }

    /// Invoke a tool by name.
    pub async fn call_tool(&self, name: &str, args: &Value) -> Result<ToolOutput> {
        let result = self
            .request(
                "tools/call",
                json!({
                    "name":      name,
                    "arguments": args,
                }),
            )
            .await?;

        let is_error = result
            .get("isError")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        Ok(ToolOutput {
            ok: !is_error,
            content: result.get("content").cloned().unwrap_or(Value::Null),
        })
    }

    // ── internal ──────────────────────────────────────────────────────────────

    async fn request(&self, method: &str, params: Value) -> Result<Value> {
        // Bounded wait — same knob + default as the turn-level tool timeout
        // (AGENTD_TOOL_RESULT_TIMEOUT_SECS, 1800s), so a plugin that never
        // answers can't wedge a caller forever on either the agent path or a
        // DirectCall, and the pending entry is reclaimed instead of leaking.
        let timeout = std::time::Duration::from_secs(
            std::env::var("AGENTD_TOOL_RESULT_TIMEOUT_SECS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(1800),
        );
        self.request_with_timeout(method, params, timeout).await
    }

    async fn request_with_timeout(
        &self,
        method: &str,
        params: Value,
        timeout: std::time::Duration,
    ) -> Result<Value> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut map = self.pending.lock().await;
            if self.closed.load(Ordering::Acquire) {
                anyhow::bail!("MCP server closed before responding to {method}");
            }
            map.insert(id, tx);
        }

        if let Err(e) = self
            .send_line(&json!({
                "jsonrpc": "2.0",
                "id":      id,
                "method":  method,
                "params":  params,
            }))
            .await
        {
            self.pending.lock().await.remove(&id);
            return Err(e);
        }

        let response = match tokio::time::timeout(timeout, rx).await {
            Ok(r) => r.map_err(|_| anyhow!("MCP server closed before responding to {method}"))?,
            Err(_) => {
                self.pending.lock().await.remove(&id);
                anyhow::bail!(
                    "MCP request timed out after {}s: {method} — the plugin process is \
                     alive but did not answer (hung, or working past this window)",
                    timeout.as_secs()
                );
            }
        };

        if let Some(err) = response.get("error") {
            anyhow::bail!("MCP error on {method}: {err}");
        }
        Ok(response.get("result").cloned().unwrap_or(Value::Null))
    }

    async fn notify(&self, method: &str, params: Value) -> Result<()> {
        self.send_line(&json!({
            "jsonrpc": "2.0",
            "method":  method,
            "params":  params,
        }))
        .await
    }

    async fn send_line(&self, msg: &Value) -> Result<()> {
        let line = format!("{msg}\n");
        self.write_tx
            .send(line)
            .await
            .map_err(|_| anyhow!("MCP writer task is gone"))
    }
}

/// Unwrap a plugin `ToolOutput.content` into the tool's JSON payload. MCP tools
/// return a content array (`[{"type":"text","text":"<json>"}]`); direct callers
/// (the federation relay, workers) want the object back. Falls through to the
/// value itself when it's already a bare object (non-MCP virtual tools).
pub fn tool_output_json(content: &Value) -> Option<Value> {
    if let Some(arr) = content.as_array() {
        for item in arr {
            if item.get("type").and_then(|t| t.as_str()) == Some("text") {
                if let Some(s) = item.get("text").and_then(|t| t.as_str()) {
                    if let Ok(v) = serde_json::from_str::<Value>(s) {
                        return Some(v);
                    }
                }
            }
        }
        return None;
    }
    if let Some(s) = content.as_str() {
        return serde_json::from_str::<Value>(s).ok();
    }
    content.is_object().then(|| content.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_output_json_unwraps_mcp_content_array() {
        let content = json!([{ "type": "text", "text": "{\"id\":\"mem_1\",\"content\":\"x\"}" }]);
        assert_eq!(tool_output_json(&content).unwrap()["id"], "mem_1");
    }

    #[test]
    fn tool_output_json_accepts_bare_object_and_json_string() {
        assert_eq!(
            tool_output_json(&json!({"id": "mem_2"})).unwrap()["id"],
            "mem_2"
        );
        assert_eq!(
            tool_output_json(&json!("{\"id\":\"mem_3\"}")).unwrap()["id"],
            "mem_3"
        );
        assert!(tool_output_json(&json!([{ "type": "text", "text": "not json" }])).is_none());
        assert!(tool_output_json(&json!(42)).is_none());
    }

    #[tokio::test]
    async fn attach_io_handshakes_over_duplex() {
        use tokio::io::{duplex, AsyncBufReadExt, AsyncWriteExt, BufReader};
        let (client_end, server_end) = duplex(4096);
        let (server_r, mut server_w) = tokio::io::split(server_end);
        let (client_r, client_w) = tokio::io::split(client_end);

        tokio::spawn(async move {
            let mut lines = BufReader::new(server_r).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Value = serde_json::from_str(&line).unwrap();
                let method = msg["method"].as_str().unwrap_or("");
                if method == "notifications/initialized" {
                    break;
                }
                if method == "initialize" {
                    let id = msg["id"].clone();
                    let resp = json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": { "protocolVersion": "2024-11-05", "capabilities": {} }
                    });
                    server_w
                        .write_all(format!("{resp}\n").as_bytes())
                        .await
                        .unwrap();
                }
            }
        });

        let (client, _closed) = McpClient::attach_io(client_r, client_w).await.unwrap();
        client.initialize().await.unwrap();
    }

    #[tokio::test]
    async fn eof_fails_pending_and_future_requests_immediately() {
        use tokio::io::duplex;
        let (client_end, server_end) = duplex(4096);
        let (client_r, client_w) = tokio::io::split(client_end);
        let (client, closed) = McpClient::attach_io(client_r, client_w).await.unwrap();

        // Simulate a plugin crashing on startup right after spawn.
        drop(server_end);
        let _ = closed.await;

        let res = tokio::time::timeout(std::time::Duration::from_secs(1), client.initialize())
            .await
            .expect("initialize must fail immediately on EOF, not hang until timeout");
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn inflight_request_wakes_immediately_when_peer_crashes() {
        use tokio::io::duplex;
        let (client_end, server_end) = duplex(4096);
        let (client_r, client_w) = tokio::io::split(client_end);
        let (client, _closed) = McpClient::attach_io(client_r, client_w).await.unwrap();

        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            drop(server_end);
        });

        let res = tokio::time::timeout(std::time::Duration::from_secs(1), client.initialize())
            .await
            .expect("in-flight initialize must wake immediately on EOF");
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn bounded_line_survives_invalid_utf8_and_oversized_frames() {
        let mut raw: Vec<u8> = Vec::new();
        raw.extend_from_slice(b"bad \xff\xfe bytes\n");
        raw.extend_from_slice(b"{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":\"");
        raw.extend(std::iter::repeat_n(b'A', 2048));
        raw.extend_from_slice(b"\"}\nok\n");

        let mut reader = BufReader::new(&raw[..]);
        match read_bounded_line(&mut reader, 512).await.unwrap() {
            BoundedLine::Line(s) => assert!(s.starts_with("bad ")),
            _ => panic!("expected lossy line"),
        }
        match read_bounded_line(&mut reader, 512).await.unwrap() {
            BoundedLine::Oversized { head } => {
                assert_eq!(extract_jsonrpc_id_hint(&head), Some(7));
            }
            _ => panic!("expected oversized frame"),
        }
        match read_bounded_line(&mut reader, 512).await.unwrap() {
            BoundedLine::Line(s) => assert_eq!(s, "ok"),
            _ => panic!("expected stream recovery on next line"),
        }
    }
}
