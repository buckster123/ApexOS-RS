/// Tests for McpClient + Supervisor.
///
/// Unit tests use an inline Python mock server (requires python3).
/// CerebroCortex integration test is #[ignore] — run with:
///   cargo test -p apexos-plugins -- --include-ignored cerebro
use apexos_plugins::McpClient;
use std::process::Stdio;
use tokio::process::Command;

fn python_mock_server() -> &'static str {
    // Minimal MCP server: handles initialize, tools/list, tools/call.
    // Ignores notifications (no id field).
    r#"
import sys, json
sys.stdout.reconfigure(line_buffering=True)
TOOLS = [{"name":"mock_tool","description":"A test tool","inputSchema":{"type":"object","properties":{}}}]
for raw in sys.stdin:
    raw = raw.strip()
    if not raw: continue
    msg = json.loads(raw)
    if "id" not in msg: continue
    m = msg.get("method","")
    if m == "initialize":
        r = {"protocolVersion":"2024-11-05","capabilities":{},"serverInfo":{"name":"mock","version":"0.1"}}
    elif m == "tools/list":
        r = {"tools": TOOLS}
    elif m == "tools/call":
        r = {"content":[{"type":"text","text":"called:" + msg["params"]["name"]}],"isError":False}
    else:
        r = {}
    print(json.dumps({"jsonrpc":"2.0","id":msg["id"],"result":r}))
    sys.stdout.flush()
"#
}

async fn spawn_mock() -> (apexos_plugins::McpClient, tokio::process::Child) {
    let python = std::env::var("PYTHON3").unwrap_or_else(|_| "python3".into());
    let mut child = Command::new(&python)
        .args(["-c", python_mock_server()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn mock server (is python3 in PATH?)");

    let client = McpClient::attach(&mut child).await.unwrap();
    (client, child)
}

#[tokio::test]
async fn handshake_and_list_tools() {
    let (client, _child) = spawn_mock().await;
    client.initialize().await.unwrap();
    let tools = client.list_tools().await.unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0].name, "mock_tool");
    assert_eq!(tools[0].description, "A test tool");
}

#[tokio::test]
async fn call_tool_returns_output() {
    let (client, _child) = spawn_mock().await;
    client.initialize().await.unwrap();
    let out = client
        .call_tool("mock_tool", &serde_json::json!({}))
        .await
        .unwrap();
    assert!(out.ok);
    // content is a JSON array of {type,text} blocks
    let text = out.content[0]["text"].as_str().unwrap();
    assert_eq!(text, "called:mock_tool");
}

// ── Real CerebroCortex-RS sibling binary ──────────────────────────────────────

fn resolve_cerebro_mcp_bin() -> Option<std::path::PathBuf> {
    if let Ok(explicit) = std::env::var("CEREBRO_MCP_BIN") {
        let p = std::path::PathBuf::from(explicit);
        if p.exists() {
            return Some(p);
        }
    }
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for rel in [
        "../../../..//CerebroCortex-RS/target/release/cerebro-mcp",
        "../../../../CerebroCortex-RS/target/release/cerebro-mcp",
        "../../../../CerebroCortex-RS/target/debug/cerebro-mcp",
    ] {
        let candidate = manifest_dir.join(rel);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    let installed = std::path::PathBuf::from("/usr/local/bin/cerebro-mcp");
    installed.exists().then_some(installed)
}

#[tokio::test]
#[ignore]
async fn cerebro_handshake_and_tool_list() {
    let bin = resolve_cerebro_mcp_bin()
        .expect("cerebro-mcp not found (set CEREBRO_MCP_BIN or build ../CerebroCortex-RS)");
    let tmp = tempfile::TempDir::new().expect("tempdir");

    let mut child = Command::new(&bin)
        .env("CEREBRO_DATA_DIR", tmp.path())
        .env("CEREBRO_EMBED_MODEL", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn cerebro-mcp");

    let client = McpClient::attach(&mut child).await.unwrap();
    client.initialize().await.unwrap();

    let tools = client.list_tools().await.unwrap();
    assert_eq!(
        tools.len(),
        67,
        "expected all 67 advertised tools from CerebroCortex-RS"
    );
}

#[tokio::test]
#[ignore]
async fn cerebro_recall_tool_call() {
    let bin = resolve_cerebro_mcp_bin()
        .expect("cerebro-mcp not found (set CEREBRO_MCP_BIN or build ../CerebroCortex-RS)");
    let tmp = tempfile::TempDir::new().expect("tempdir");

    let mut child = Command::new(&bin)
        .env("CEREBRO_DATA_DIR", tmp.path())
        .env("CEREBRO_EMBED_MODEL", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();

    let client = McpClient::attach(&mut child).await.unwrap();
    client.initialize().await.unwrap();

    let out = client
        .call_tool(
            "recall",
            &serde_json::json!({
                "query": "ApexOS",
                "limit": 1,
            }),
        )
        .await
        .unwrap();

    assert!(out.ok, "recall returned is_error=true: {:?}", out.content);
}
