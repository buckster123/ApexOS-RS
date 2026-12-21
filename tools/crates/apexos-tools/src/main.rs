// The `tools::list()` schema is one large `json!` array literal; the extra git
// tool schemas push it past serde_json's default macro recursion depth (128).
#![recursion_limit = "256"]

use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

mod tools;

struct ToolsArgs {
    class: Option<tools::ToolClass>,
    listen: Option<std::path::PathBuf>,
}

fn parse_args() -> Result<ToolsArgs, String> {
    let mut class = None;
    let mut listen = None;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        if let Some(v) = a.strip_prefix("--class=") {
            class = tools::parse_class(v)?;
            continue;
        }
        if a == "--class" {
            let v = args
                .next()
                .ok_or_else(|| "--class needs a value (fs, net, dev, or all)".to_string())?;
            class = tools::parse_class(&v)?;
            continue;
        }
        if let Some(v) = a.strip_prefix("--listen=") {
            listen = Some(std::path::PathBuf::from(v));
            continue;
        }
        if a == "--listen" {
            let v = args
                .next()
                .ok_or_else(|| "--listen needs a socket path".to_string())?;
            listen = Some(std::path::PathBuf::from(v));
            continue;
        }
        return Err(format!("unknown argument: {a}"));
    }
    if class.is_none() {
        class = match std::env::var("APEXOS_TOOLS_CLASS") {
            Ok(v) => tools::parse_class(&v)?,
            Err(_) => None,
        };
    }
    Ok(ToolsArgs { class, listen })
}

fn main() {
    let ToolsArgs { class, listen } = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("[apexos-tools] {e}");
            std::process::exit(2);
        }
    };

    // Bind before Landlock so --listen on /run/apexos (PR 2) keeps its fd.
    // Resolve /etc/passwd peer-UID policy BEFORE Landlock too (`H-16`).
    let peer_policy = listen.as_ref().map(|_| PeerUidPolicy::resolve());
    let listener = listen.map(|path| bind_listen(&path));

    // Finding 11: fs and dev workers drop into an empty netns. The net worker
    // keeps the host network. Compat (no --class) stays on the host net.
    if matches!(
        class,
        Some(tools::ToolClass::Fs) | Some(tools::ToolClass::Dev)
    ) {
        match apexos_confine::isolate_network() {
            apexos_confine::NetnsStatus::Isolated => {
                eprintln!("[apexos-tools] netns isolated");
            }
            apexos_confine::NetnsStatus::Disabled => {
                eprintln!("[apexos-tools] netns disabled (APEXOS_NETNS)");
            }
            apexos_confine::NetnsStatus::Unsupported => {
                eprintln!(
                    "[apexos-tools] netns unsupported — this worker still shares the host net"
                );
            }
            apexos_confine::NetnsStatus::Error(e) => {
                eprintln!(
                    "[apexos-tools] netns failed ({e}) — this worker still shares the host net"
                );
            }
        }
    }

    // Finding 11 part 2: same-uid DAC still sees /var/lib/agentd/.api_key.
    // Only the device worker (and the unclassed compat process) get /dev.
    // The shell worker must not — run_command would inherit it.
    let grant_devices = matches!(class, None | Some(tools::ToolClass::Dev));
    match apexos_confine::restrict_tools_worker_for(grant_devices) {
        apexos_confine::LandlockStatus::Restricted { abi } => {
            eprintln!("[apexos-tools] landlock restricted (abi {abi})");
        }
        apexos_confine::LandlockStatus::Disabled => {
            eprintln!("[apexos-tools] landlock disabled (APEXOS_LANDLOCK)");
        }
        apexos_confine::LandlockStatus::Unsupported => {
            eprintln!("[apexos-tools] landlock unsupported — same-uid residual remains");
        }
        apexos_confine::LandlockStatus::Error(e) => {
            eprintln!("[apexos-tools] landlock failed ({e}) — same-uid residual remains");
        }
    }

    if let Some(listener) = listener {
        eprintln!(
            "[apexos-tools] listening on {}",
            listener
                .local_addr()
                .map(|a| a
                    .as_pathname()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "fd".into()))
                .unwrap_or_else(|_| "?".into())
        );
        serve_listen(
            listener,
            class,
            peer_policy.unwrap_or_else(PeerUidPolicy::resolve),
        );
    } else {
        let stdin = io::stdin();
        let stdout = io::stdout();
        serve_rpc(stdin.lock(), stdout.lock(), class);
    }
}

fn bind_listen(path: &std::path::Path) -> std::os::unix::net::UnixListener {
    let _ = std::fs::remove_file(path);
    if let Some(dir) = path.parent() {
        if !dir.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(dir);
        }
    }
    match std::os::unix::net::UnixListener::bind(path) {
        Ok(l) => {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660));
            l
        }
        Err(e) => {
            eprintln!("[apexos-tools] listen {}: {e}", path.display());
            std::process::exit(2);
        }
    }
}

const MAX_RPC_FRAME_BYTES: usize = 32 * 1024 * 1024;

#[derive(Debug, Clone)]
struct PeerUidPolicy {
    explicit_uid: Option<u32>,
    my_uid: u32,
    agentd_uid: Option<u32>,
    worker_uids: Vec<u32>,
}

impl PeerUidPolicy {
    fn resolve() -> Self {
        let explicit_uid = std::env::var("APEXOS_ALLOWED_PEER_UID")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok());
        let my_uid = unsafe { libc::geteuid() };
        let agentd_uid = lookup_uid_by_name("agentd");
        let worker_uids = ["apexos-tools", "apexos-net", "apexos-dev"]
            .into_iter()
            .filter_map(lookup_uid_by_name)
            .collect();
        Self {
            explicit_uid,
            my_uid,
            agentd_uid,
            worker_uids,
        }
    }

    /// Verify a connected UNIX socket peer's UID (`H-16`):
    /// - `root` (`0`) is always permitted.
    /// - If `APEXOS_ALLOWED_PEER_UID` is set, only that UID (or `0`) may connect.
    /// - When this process runs as one of the privilege-separated worker accounts
    ///   (`apexos-tools`, `apexos-net`, `apexos-dev`), ONLY `agentd` (or `0`) may
    ///   connect — blocking cross-worker `fs -> net` / `fs -> dev` lateral hops!
    /// - In local dev/CI runs (running as an ordinary developer UID), `my_uid` or
    ///   `agentd` is permitted, while worker accounts remain rejected.
    fn allows(&self, peer_uid: u32) -> bool {
        if peer_uid == 0 {
            return true;
        }
        if let Some(allowed) = self.explicit_uid {
            return peer_uid == allowed;
        }
        if self.worker_uids.contains(&self.my_uid) {
            return self.agentd_uid == Some(peer_uid);
        }
        if self.worker_uids.contains(&peer_uid) {
            return false;
        }
        peer_uid == self.my_uid || self.agentd_uid == Some(peer_uid)
    }
}

fn lookup_uid_by_name(name: &str) -> Option<u32> {
    let c_name = std::ffi::CString::new(name).ok()?;
    let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
    let mut result: *mut libc::passwd = std::ptr::null_mut();
    let mut buf = vec![0u8; 4096];
    let rc = unsafe {
        libc::getpwnam_r(
            c_name.as_ptr(),
            &mut pwd,
            buf.as_mut_ptr() as *mut libc::c_char,
            buf.len(),
            &mut result,
        )
    };
    if rc == 0 && !result.is_null() {
        Some(pwd.pw_uid)
    } else {
        None
    }
}

fn socket_peer_uid(stream: &std::os::unix::net::UnixStream) -> io::Result<u32> {
    use std::os::unix::io::AsRawFd;
    let mut cred: libc::ucred = unsafe { std::mem::zeroed() };
    let mut len = std::mem::size_of::<libc::ucred>() as libc::socklen_t;
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            &mut cred as *mut libc::ucred as *mut libc::c_void,
            &mut len,
        )
    };
    if rc != 0 || len as usize != std::mem::size_of::<libc::ucred>() {
        return Err(io::Error::last_os_error());
    }
    Ok(cred.uid)
}

fn serve_listen(
    listener: std::os::unix::net::UnixListener,
    class: Option<tools::ToolClass>,
    peer_policy: PeerUidPolicy,
) {
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                match socket_peer_uid(&stream) {
                    Ok(uid) if peer_policy.allows(uid) => {}
                    Ok(uid) => {
                        eprintln!(
                            "[apexos-tools] rejected unauthorized unix socket peer uid={uid}"
                        );
                        continue;
                    }
                    Err(e) => {
                        eprintln!("[apexos-tools] SO_PEERCRED failed: {e}");
                        continue;
                    }
                }
                let reader = match stream.try_clone() {
                    Ok(s) => io::BufReader::new(s),
                    Err(e) => {
                        eprintln!("[apexos-tools] clone: {e}");
                        continue;
                    }
                };
                serve_rpc(reader, stream, class);
            }
            Err(e) => {
                eprintln!("[apexos-tools] accept: {e}");
                break;
            }
        }
    }
}

fn read_bounded_rpc_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> io::Result<Option<Option<String>>> {
    let mut buf = Vec::new();
    let mut oversized = false;
    loop {
        let available = reader.fill_buf()?;
        if available.is_empty() {
            if buf.is_empty() && !oversized {
                return Ok(None);
            }
            break;
        }
        if let Some(pos) = available.iter().position(|&b| b == b'\n') {
            if !oversized {
                let remaining = max_bytes.saturating_sub(buf.len());
                if pos <= remaining {
                    buf.extend_from_slice(&available[..pos]);
                } else {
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
                    oversized = true;
                }
            }
            reader.consume(len);
        }
    }
    if oversized {
        return Ok(Some(None));
    }
    if buf.last() == Some(&b'\r') {
        buf.pop();
    }
    Ok(Some(Some(String::from_utf8_lossy(&buf).into_owned())))
}

fn serve_rpc<R: BufRead, W: Write>(mut input: R, mut out: W, class: Option<tools::ToolClass>) {
    while let Ok(Some(frame)) = read_bounded_rpc_line(&mut input, MAX_RPC_FRAME_BYTES) {
        let Some(line) = frame else {
            eprintln!("[apexos-tools] dropped oversized RPC frame");
            continue;
        };
        if line.trim().is_empty() {
            continue;
        }

        let req: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue,
        };

        let id = req.get("id").cloned().unwrap_or(Value::Null);
        let method = req["method"].as_str().unwrap_or("");

        let response = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": "2024-11-05",
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": "apexos-tools", "version": "0.1.0" }
                }
            }),
            "notifications/initialized" => continue,
            "tools/list" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": { "tools": tools::list_for(class) }
            }),
            "tools/call" => {
                let params = &req["params"];
                let name = params["name"].as_str().unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let result = tools::call_for(name, &args, class);
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": result
                })
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "error": { "code": -32601, "message": "method not found" }
            }),
        };

        let _ = writeln!(out, "{}", serde_json::to_string(&response).unwrap());
        let _ = out.flush();
    }
}

#[cfg(test)]
mod peer_tests {
    use super::*;

    #[test]
    fn peer_uid_policy_blocks_cross_worker_sockets() {
        let prod_net = PeerUidPolicy {
            explicit_uid: None,
            my_uid: 997, // apexos-net
            agentd_uid: Some(995),
            worker_uids: vec![996, 997, 998],
        };
        assert!(prod_net.allows(995), "agentd must connect");
        assert!(prod_net.allows(0), "root must connect");
        assert!(
            !prod_net.allows(996),
            "apexos-tools-fs must NOT hop to tools-net.sock"
        );
        assert!(
            !prod_net.allows(997),
            "self-hop from escaped child must NOT connect"
        );
        assert!(!prod_net.allows(1000), "unprivileged local user rejected");

        // Verify live SO_PEERCRED extraction over UnixStream::pair().
        let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
        let uid = socket_peer_uid(&a).unwrap();
        assert_eq!(uid, unsafe { libc::geteuid() });
    }
}
