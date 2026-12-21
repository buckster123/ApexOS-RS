# Specification: `apex-computer` — Pure-Rust Multi-Surface Computer Use for ApexOS-RS

## 1. Overview & Architectural Fit

`apex-computer` is a pure-Rust, hardware-aware computer-use subsystem built natively for the `ApexOS-RS` workspace (`Nano→Titan` hardware tiers; `Kiosk`, `Headless`, and `Desktop` operating modes) while remaining standalone-usable as a binary for external AI harnesses (Gemini CLI, Zed, JetBrains, Claude Code, custom ACP/MCP pipelines).

### 1.1 Cognitive & Subsystem Boundaries in `ApexOS-RS`
- **`occipital` vs. `apex-computer`**: `occipital` is the physical camera/world sensory lens; `apex-computer` is **digital GUI, display, and interactive TTY embodiment**.
- **`apexos-tools` vs. `apex-computer`**: `apexos-tools` handles stateless OS, filesystem, and one-shot command execution; `apex-computer` provides stateful desktop perception/input, semantic accessibility trees, persistent 2D-rendered PTY/TUI sessions (`vt100`), and opportunistic browser CDP control.
- **Pure-Rust Workspace Rule**: Core `ApexOS-RS` builds cleanly via `cargo build --release --workspace` without Chromium, Electron, or mandatory C/C++ `bindgen` toolchains. Default features in `apex-computer` are strictly pure Rust; C-header-dependent backends (`xcap`/`pipewire-rs`) and opportunistic external browser control (`chromiumoxide`) are opt-in Cargo features enabled on capable desktop tiers.

### 1.2 Four Unified Surfaces
Every interface wraps the same `ComputerEngine` and `schemars` v1 tool schemas:
1. **MCP (`--mcp` stdio & `--mcp-unix PATH` `AF_UNIX`)**: Primary integration surface for `agentd` (supporting both `APEXOS_TOOLS_SPAWN=stdio` dev mode and privilege-separated `AF_UNIX` production mode) and external MCP clients.
2. **CLI (`apex-computer SUBCOMMAND`)**: Direct shell invocation, scripting, and sub-agent execution (routing over the local daemon socket when active to avoid virtual-device teardown races).
3. **ACP (`--acp`)**: Agent Client Protocol v1 proxy using `agent-client-protocol` (`3.6`), injecting `apex-computer` MCP capabilities into any ACP session (`NewSessionRequest` / `agent-client-protocol-rmcp`) and letting permission prompts flow natively to the ACP client UI.
4. **HTTP / WebSocket (`--serve 127.0.0.1:8790`)**: Loopback-default Axum REST + binary WebSocket frame/input stream for PWA live preview and authenticated multi-node mesh desktop control (uses `:8790` per `docs/CHARTER.md` `D17` so it never collides with `callosum` on `:8788` or `ui-slint` snapshot on `:8789`).

---

## 2. Workspace Layout & Crate Architecture

Added directly to the root `Cargo.toml` workspace `members` under `tools/crates/` (inheriting shared `[workspace.dependencies]` for `tokio`, `serde`, `serde_json`, `axum`, `thiserror`, and `tracing`):

```text
tools/crates/
├── apex-computer-core/          # Hardware-aware pure-Rust engine library
│   ├── Cargo.toml
│   └── src/
│       ├── lib.rs
│       ├── detect.rs            # Runtime & install-time display/input/session probe
│       ├── coords.rs            # Explicit coordinate-space mapper (normalized_1000, image, physical)
│       ├── screen/
│       │   ├── mod.rs           # ScreenBackend trait + scale/crop/WebP-JPEG encoder
│       │   ├── slint_ipc.rs     # Primary Pi Kiosk hook (/run/apexos/ui-computer.sock -> apexos-rs-ui)
│       │   ├── wayland_portal.rs# Pure-Rust XDG ScreenCast/Screenshot + restore_token (ashpd)
│       │   ├── wayland_wlr.rs   # Pure-Rust wlr-screencopy / ext-image-copy (Pi OS labwc, Sway)
│       │   ├── x11_pure.rs      # Pure-Rust X11 ShmGetImage/GetImage (x11rb)
│       │   ├── xcap_ext.rs      # Opt-in cross-platform xcap backend (macOS/Win/Linux+PipeWire)
│       │   └── drm_dumb.rs      # Fallback linear dumb-buffer DRM readback (when CAP_SYS_ADMIN present)
│       ├── input/
│       │   ├── mod.rs           # InputBackend trait + rate/bounds guard
│       │   ├── slint_ipc.rs     # Synthetic WindowEvent dispatch into apexos-rs-ui
│       │   ├── wayland_portal.rs# XDG RemoteDesktop keysym + absolute pointer + Clipboard paste (ashpd)
│       │   ├── uinput_linux.rs  # Persistent /dev/uinput EV_ABS tablet + XKB-aware keyboard
│       │   └── enigo_pure.rs    # Cross-platform fallback (x11rb / wayland / libei_tokio / macOS / Win)
│       ├── a11y/
│       │   ├── mod.rs           # Bounded UI tree query & pruning engine
│       │   └── linux_atspi.rs   # Batched AT-SPI2 D-Bus walker (atspi 0.29)
│       ├── pty/
│       │   └── mod.rs           # Stateful PTY sessions (portable-pty 0.9 + vt100 2D screen grid)
│       ├── browser/
│       │   └── mod.rs           # Opportunistic CDP attach/launch controller (chromiumoxide 0.9)
│       └── sandbox.rs           # Landlock path exemptions + coordinate/window confinement policy
└── apex-computer/               # Multi-surface binary entrypoint
    ├── Cargo.toml
    └── src/
        ├── main.rs              # Clap router (CLI subcommands, --mcp, --mcp-unix, --acp, --serve)
        ├── surface_cli.rs       # Human & --json CLI output (+ optional daemon socket fast-path)
        ├── surface_mcp.rs       # rmcp v3 server over stdio and AF_UNIX
        ├── surface_acp.rs       # agent-client-protocol v3.6 (Proxy.v1) MCP injector
        └── surface_http.rs      # Axum REST + WebSocket MJPEG/WebP stream (Bearer/mesh-auth gated)
```

---

## 3. Hardware, Session & Pi Adaptation Matrix

### 3.1 Runtime Backend Selection (`detect.rs`)

Backend probing runs in deterministic priority order per capability without manual config:

| Target Environment | Display / Session | Primary Screen Backend | Primary Input Backend | Semantic A11y | Browser CDP |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **Ubuntu Desktop (Wayland)** | GNOME / KDE (`XDG_SESSION_TYPE=wayland`) | `ashpd` `ScreenCast` (persistent `restore_token`) or `Screenshot` (opt-in `xcap`) | `ashpd` `RemoteDesktop` (keysym + abs pointer) → `/dev/uinput` (`EV_ABS`) | `atspi` (D-Bus) | `chromiumoxide` (if browser binary found) |
| **Ubuntu / Linux Desktop (X11)** | Xorg (`DISPLAY`) | `x11rb` pure-Rust capture (or opt-in `xcap`) | `/dev/uinput` (`EV_ABS`) → `enigo` (`x11rb`) | `atspi` (D-Bus) | `chromiumoxide` (if browser binary found) |
| **Raspberry Pi OS Desktop** | `labwc` / `wayfire` (`wlroots` Wayland) | `wayland_wlr` (`wlr-screencopy` / `ext-image-copy`, zero popup) | `/dev/uinput` (`EV_ABS` tablet + keyboard) → `enigo` (`wayland`) | `atspi` (if session active) | Disabled on Nano/Micro; optional on Standard+ |
| **Raspberry Pi ApexOS Kiosk** | `apexos-rs-ui` (Slint KMS/DRM, `User=apexos-ui`) | `slint_ipc` (`/run/apexos/ui-computer.sock` frame snapshot); `drm_dumb` fallback | `slint_ipc` synthetic Slint `WindowEvent` → `/dev/uinput` | Slint widget metadata via `slint_ipc` | Disabled |
| **Headless Server / VM** | None or `Xvfb` / headless Wayland | `x11rb` on `:99` (if `Xvfb` active) or disabled (PTY-only mode) | `/dev/uinput` / `enigo` (if virtual display active) | Optional | `chromiumoxide` (`--headless=new` if installed) |
| **macOS / Windows** | Quartz / DWM | `xcap` | `enigo` | Stub (Phase 4+) | `chromiumoxide` |

### 3.2 Crucial Linux & Raspberry Pi Engineering Rules

1. **Zero-Root Pi Kiosk Control (`slint_ipc` in `apexos-rs-ui`)**:
   - Modern Linux kernels restrict `DRM_IOCTL_MODE_GETFB` / `GETFB2` to DRM master or `CAP_SYS_ADMIN`, and Pi 4/5 (`vc4`/`v3d`) EGL scanout buffers typically use Broadcom/ARM tiled modifiers rather than linear RGB.
   - Instead of requiring `APEXOS_UI_AS_ROOT` or `cap_sys_admin`, add a small behind-feature `AF_UNIX` endpoint (`/run/apexos/ui-computer.sock`, mode `0660`, group `apexos-ui` or `apexos`) to `apexos-rs-ui` that returns the current window buffer (or software-rendered snapshot) and accepts synthetic `slint::platform::WindowEvent` pointer/key events.
2. **Wayland Permission Persistence (No Modal Storms)**:
   - Never cold-open a fresh XDG Portal session per `screen_capture` call on GNOME/KDE. Cache the user-approved `restore_token` in `~/.local/state/apexos/computer/portal_token` (`0600`) and keep the `RemoteDesktop` / `ScreenCast` session alive across tool calls in daemon/MCP mode.
3. **`/dev/uinput` Physics (Absolute Tablet, Multi-Monitor & Settle Delay)**:
   - Register the virtual pointer as an **`EV_ABS` direct/tablet device** (`ABS_X` / `ABS_Y` `0..=32767`, `BTN_LEFT`, `BTN_RIGHT`, `BTN_MIDDLE` + wheel device) rather than relative `EV_REL`, avoiding `libinput` acceleration drift on Wayland.
   - Map `(x, y)` against the **total logical desktop bounding box** across all active monitors (not single-monitor physical resolution) so multi-monitor clicks land accurately.
   - Keep `/dev/uinput` fds open for the lifetime of `--mcp` / `--mcp-unix` / `--serve`. For standalone one-shot CLI invocations when no daemon socket is active, sleep `200ms` after `UI_DEV_CREATE` and `50ms` after `SYN_REPORT` before closing so `udev` and `libinput` do not drop the event.
4. **Non-US Keyboard Layout Safety (`no` / Nordic / Unicode)**:
   - `/dev/uinput` operates on raw hardware scan codes below XKB (`--release` and `/` mis-map on Norwegian layouts if hardcoded to US-QWERTY).
   - For `type_text`: prefer `ashpd` `RemoteDesktop::notify_keyboard_keysym` on portal Wayland sessions; when using `uinput`, resolve active XKB layout keycodes/modifiers (or paste via clipboard + `Ctrl+V` / `Ctrl+Shift+V` for non-ASCII Unicode strings). Reserve raw `uinput` keycodes for `key_press` and `key_combo`.
5. **Session Bridging & Landlock Compatibility**:
   - In `APEXOS_TOOLS_SPAWN=stdio` / desktop app runs, `agentd` spawns `apex-computer --mcp` directly in the user session.
   - In production systemd runs where `agentd` is isolated from the desktop session, `apex-computer --mcp-unix /run/apexos/computer.sock` runs as a `systemd --user` graphical-session service (`After=graphical-session.target`) so it inherits `WAYLAND_DISPLAY`, `DISPLAY`, PipeWire, and `DBUS_SESSION_BUS_ADDRESS`, exposing the permissioned `AF_UNIX` socket to `agentd`.
   - When `Landlock` is active, explicitly permit `/dev/uinput`, `$XDG_RUNTIME_DIR`, `/run/apexos`, and `~/.local/state/apexos/computer`.
6. **Dedicated `uinput` Group (Least Privilege)**:
   - Do **not** add service users to the general `input` group (which grants read access to physical `/dev/input/event*` keyboards). `install.sh` creates a dedicated **`uinput`** group (`write`-only injection via `/dev/uinput`):
     - `/etc/modules-load.d/apex-uinput.conf` → `uinput`
     - `/etc/udev/rules.d/99-apex-uinput.rules` → `KERNEL=="uinput", SUBSYSTEM=="misc", MODE="0660", GROUP="uinput", OPTIONS+="static_node=uinput"`

---

## 4. Unified Tool Schema (`schemars = "1"`)

1. **`computer_capabilities`**:
   - Read-only probe returning active display server, monitor geometries (logical bounds + scale factors), active screen/input/a11y/cdp backends, and degraded-mode hints.
2. **`screen_capture`**:
   - Args: `monitor_id` (optional), `region` `{x, y, w, h}` (optional), `max_width` (default `1280`), `format` (`"webp"` | `"jpeg"` | `"png"`, default `"webp"` quality `80`).
   - Returns: MCP image content block (or base64/file path on CLI/HTTP) + metadata `{ capture_id, monitor_id, image_width, image_height, logical_bounds, scale_factor }`.
3. **`ui_tree`** *(when AT-SPI or `slint_ipc` metadata active)*:
   - Token-bounded defaults: `active_window_only = true`, `interactive_only = true` (prunes invisible, zero-area, and layout-only nodes), `max_depth = 5`, `max_nodes = 400`, optional `query_text` or `point` `{x, y}` hit-test.
   - Ensures `org.a11y.Status.IsEnabled = true` and uses batched AT-SPI cache reads.
4. **`mouse_action`**:
   - Args: `action` (`"move"` | `"click"` | `"double_click"` | `"right_click"` | `"middle_click"` | `"down"` | `"up"` | `"drag"` | `"scroll"`), `x`, `y`, `to_x`/`to_y` (for `drag`), `scroll_dx`/`scroll_dy`, `monitor_id` (optional), and explicit **`coord_space`**:
     - `"normalized_1000"` (default — maps `0..=1000` directly to target monitor/capture bounds; matches Gemini native vision/computer-use coordinates without manual scaling math).
     - `"image"` (requires `capture_id` or `source_width`/`source_height`).
     - `"physical"` (raw monitor logical/physical coordinates).
5. **`keyboard_action`**:
   - Args: `action` (`"type_text"` | `"key_press"` | `"key_combo"`), `text` (layout-safe / clipboard-fallback capable), `keys` (e.g. `["Ctrl", "Shift", "P"]`).
6. **`pty_session`**:
   - Args: `action` (`"open"` | `"write"` | `"send_keys"` | `"read"` | `"resize"` | `"close"` | `"list"`), `session_id`, `cols` (default `120`), `rows` (default `36`), `mode` (`"screen"` | `"scrollback"`).
   - Wraps blocking `portable-pty` I/O inside `spawn_blocking` + Tokio channels and maintains a `vt100::Parser` per session so `"screen"` mode returns a clean, ANSI-stripped 2D TUI viewport (`htop`, `vim`, `cargo watch`, `gdb`, `ssh`).
7. **`browser_action`** *(compiled & advertised only when `cdp` enabled and browser available)*:
   - Args: `action` (`"connect_or_launch"` | `"navigate"` | `"click_selector"` | `"fill_selector"` | `"eval_js"` | `"a11y_snapshot"` | `"close"`).
   - Connects to an existing debug port if provided, otherwise launches an isolated profile under `~/.local/state/apexos/computer/browser-profile` with **`LC_ALL=C` and `LANG=C`** set in the child environment (preventing `chromiumoxide` port-parse timeouts on non-English locales) and deterministic `SIGTERM`/`Drop` child reaping.

---

## 5. `ApexOS-RS` Integration (`plugins.toml`, `policy.toml`, ACP, HTTP)

### 5.1 `config/plugins.toml` & `config/policy.toml`
Register the MCP plugin in `config/plugins.toml` (supporting stdio in dev and `AF_UNIX` where configured):

```toml
[[plugin]]
id = "computer"
cmd = "/usr/local/bin/apex-computer"
args = ["--mcp"]
restart = "on-failure"
```

Add default rules to `config/policy.toml` so `install.sh`'s `sync_policy_rules` additively syncs them onto live nodes and `agentd` hot-reloads + journals actions into `Cerebro` episodes:
- **Allow / Read tier**: `computer_capabilities`, `screen_capture`, `ui_tree`
- **Approval / Guarded tier**: `mouse_action`, `keyboard_action`, `pty_session`, `browser_action` (triggers `agentd` inline approval cards unless elevated by operator policy, and journals action metadata for `Cerebro`).

### 5.2 ACP v1 Proxy Surface (`--acp`)
- Built on **`agent-client-protocol` `3.6`** (`Proxy.v1()`, `features = ["stdio", "process", "schemars"]`) and **`agent-client-protocol-rmcp` `3.6`**.
- **Default Universal Mode**: Intercepts `NewSessionRequest` (and session load/resume) flowing from an ACP Client (Zed, JetBrains, Gemini CLI, or future ACP `agentd`) to a downstream ACP Agent, appending `apex-computer --mcp` to the session's `mcp_servers` list. The downstream ACP Agent spawns/connects to the MCP server directly and routes `session/request_permission` prompts back to the editor natively.
- **Conductor Compatibility**: Works standalone (`apex-computer --acp -- <agent-cmd>`) or inside an `agent-client-protocol-conductor` proxy chain.

### 5.3 HTTP / WebSocket Surface (`--serve`)
- Binds `127.0.0.1:8790` by default (avoiding `:8788` `callosum` and `:8789` `ui-slint`). Non-loopback binds (`0.0.0.0` or mesh IPs) refuse to start unless `--auth-token-file` / `APEX_COMPUTER_TOKEN` or ApexOS mesh peer verification is configured.
- `POST /api/v1/tool/{tool_name}` executes any unified tool schema.
- `GET /ws/stream` streams binary WebP/JPEG frames (throttled to configurable `1..15` FPS on change detection) and accepts JSON input events for PWA remote preview.

---

## 6. Verified Late-2026 Dependencies (`Cargo.toml`)

> **Note for Coding Agent**: Inherit `tokio`, `serde`, `serde_json`, `axum`, `thiserror`, and `tracing` from the root `ApexOS-RS` `[workspace.dependencies]` where already defined, and run `cargo info <crate>` if locking exact patch versions.

### `tools/crates/apex-computer-core/Cargo.toml`

```toml
[package]
name = "apex-computer-core"
version = "0.1.0"
edition = "2024" # Match root ApexOS-RS workspace edition (2021 or 2024)

[features]
default = ["pty", "slint-ipc"] # 100% pure-Rust default so workspace builds anywhere
linux-pure-desktop = ["wayland-portal", "wayland-wlr", "x11-pure", "uinput", "enigo-pure", "atspi"]
pi-kiosk = ["slint-ipc", "uinput", "pty"]
pi-desktop = ["wayland-wlr", "x11-pure", "uinput", "enigo-pure", "pty"]

slint-ipc = []
wayland-portal = ["dep:ashpd"]
wayland-wlr = ["dep:wayland-client", "dep:wayland-protocols-wlr", "dep:rustix"]
x11-pure = ["dep:x11rb"]
xcap-capture = ["dep:xcap"] # Opt-in: requires libclang/libpipewire-0.3-dev on Linux; primary on macOS/Win
drm-capture = ["dep:drm"]   # Opt-in fallback for linear dumb-buffers when CAP_SYS_ADMIN present
uinput = ["dep:evdev", "dep:xkbcommon-dl"] # Pure-Rust/dlopen XKB lookup without hard build-time C link
enigo-pure = ["dep:enigo"]
pty = ["dep:portable-pty", "dep:vt100"]
atspi = ["dep:atspi"]
cdp = ["dep:chromiumoxide"]

[dependencies]
tokio = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
schemars = "1"
base64 = "0.22"
image = { version = "0.25", default-features = false, features = ["jpeg", "png", "webp"] }

# Pure-Rust Linux / Wayland / X11 / Input / PTY backends
ashpd = { version = "0.14", default-features = false, features = ["tokio"], optional = true }
wayland-client = { version = "0.31", optional = true }
wayland-protocols-wlr = { version = "0.3", features = ["client"], optional = true }
rustix = { version = "1", features = ["shm", "fs"], optional = true }
x11rb = { version = "0.13", features = ["shm", "randr"], optional = true }
evdev = { version = "0.13", features = ["tokio"], optional = true }
xkbcommon-dl = { version = "0.4", optional = true }
enigo = { version = "0.6", default-features = false, features = ["x11rb", "wayland", "libei_tokio"], optional = true }
portable-pty = { version = "0.9", optional = true }
vt100 = { version = "0.15", optional = true }
atspi = { version = "0.29", optional = true }

# Opt-in extended / cross-platform backends
xcap = { version = "0.9", optional = true }
drm = { version = "0.14", optional = true }
chromiumoxide = { version = "0.9", optional = true }
```

### `tools/crates/apex-computer/Cargo.toml`

```toml
[package]
name = "apex-computer"
version = "0.1.0"
edition = "2024" # Match root ApexOS-RS workspace edition

[features]
default = ["mcp", "linux-pure-desktop"]
linux-pure-desktop = ["apex-computer-core/linux-pure-desktop", "apex-computer-core/pty"]
desktop-full = ["linux-pure-desktop", "apex-computer-core/cdp", "acp", "http"]
pi-kiosk = ["mcp", "apex-computer-core/pi-kiosk"]
pi-desktop = ["mcp", "apex-computer-core/pi-desktop"]

mcp = ["dep:rmcp"]
acp = ["dep:agent-client-protocol", "dep:agent-client-protocol-rmcp", "mcp"]
http = ["dep:axum"]

[dependencies]
apex-computer-core = { path = "../apex-computer-core", default-features = false }
tokio = { workspace = true }
serde = { workspace = true }
serde_json = { workspace = true }
thiserror = { workspace = true }
tracing = { workspace = true }
schemars = "1"
clap = { version = "4", features = ["derive"] }

# MCP v3 (omit default chrono feature for RUSTSEC-2026-0543 & leaner binary)
rmcp = { version = "3", default-features = false, features = ["base64", "macros", "server", "transport-io"], optional = true }

# ACP v3.6 (no default features since 3.0; explicitly enable stdio, process, schemars)
agent-client-protocol = { version = "3.6", features = ["stdio", "process", "schemars"], optional = true }
agent-client-protocol-rmcp = { version = "3.6", optional = true }

# HTTP / WS Surface
axum = { version = "0.8", features = ["ws"], optional = true }
```

---

## 7. Phased Implementation Roadmap (For Coding Agent)

### Phase 1: Pure-Rust Core, Coordinate Mapper & PTY (`apex-computer-core`)
- [ ] Add `tools/crates/apex-computer-core` and `tools/crates/apex-computer` to workspace `Cargo.toml` and verify `cargo check --workspace` passes with zero extra C system headers.
- [ ] Implement `detect.rs` (probing `XDG_SESSION_TYPE`, `WAYLAND_DISPLAY`, `DISPLAY`, `/run/apexos/ui-computer.sock`, `/dev/uinput` write access, `org.a11y.Bus`, and system browser binaries) and `coords.rs` (`normalized_1000`, `image`, `physical`).
- [ ] Implement pure-Rust screen backends (`x11_pure.rs`, `wayland_portal.rs` with `restore_token`, `wayland_wlr.rs` for Pi OS `labwc`) + WebP/JPEG downscaler.
- [ ] Implement `uinput_linux.rs` (`EV_ABS` direct tablet + XKB-aware/portal keyboard + 200ms CLI one-shot settle guard) and `pty/mod.rs` (`portable-pty` + `vt100` 2D screen grid).

### Phase 2: CLI, MCP (`stdio` + `AF_UNIX`), Policy & Slint Kiosk Hook
- [ ] Build `surface_cli.rs` (`probe`, `screenshot`, `click`, `type`, `pty`) with `--json` output and daemon-socket forwarding when `apex-computer` daemon is live.
- [ ] Build `surface_mcp.rs` using `rmcp = "3"` over both `--mcp` (stdio) and `--mcp-unix` (`AF_UNIX`).
- [ ] Add the lightweight `/run/apexos/ui-computer.sock` frame/event hook in `apexos-rs-ui` and wire `slint_ipc.rs` so Pi Kiosk (`User=apexos-ui`) gets rootless screen capture and synthetic Slint touch/mouse/key injection.
- [ ] Register in `config/plugins.toml` and add tiered rules to `config/policy.toml`; test inline approval cards and `Cerebro` episode journaling inside `agentd`.

### Phase 3: Bounded AT-SPI, Opportunistic CDP & `install.sh` Integration
- [ ] Implement `linux_atspi.rs` (`atspi = "0.29"`) with strict `active_window_only`, `interactive_only`, `max_depth = 5`, `max_nodes = 400`, and `(x, y)` hit-testing.
- [ ] Implement `browser/mod.rs` (`chromiumoxide = "0.9"`, `desktop-full` feature) with connect-or-launch, mandatory `LC_ALL=C` spawn env, and clean child reaping.
- [ ] Update `install.sh` and `apexos-update`: configure `/etc/modules-load.d/apex-uinput.conf`, `99-apex-uinput.rules` (`GROUP="uinput"`), `systemd --user` graphical bridge unit on Ubuntu Desktop, Landlock path exemptions, and hardware-tier feature flag selection (`pi-kiosk` / `pi-desktop` / `desktop-full`).

### Phase 4: ACP v1 Proxy & Authenticated Mesh HTTP/WS Stream
- [ ] Implement `surface_acp.rs` (`agent-client-protocol = "3.6"`, `Proxy.v1()`) to inject `apex-computer` MCP tools into ACP sessions for Gemini CLI, Zed, JetBrains, and `agent-client-protocol-conductor` chains.
- [ ] Implement `surface_http.rs` (`axum = "0.8"`) with loopback-by-default binding, Bearer/mesh token enforcement on non-loopback binds, and frame-diff throttled WebSocket streaming for the ApexOS PWA.
