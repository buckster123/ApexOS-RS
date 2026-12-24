<div align="center">

<img src="assets/banner.png" alt="ApexOS-RS" width="100%">

# ApexOS-RS

### A pure-Rust agentic operating system that *lives on the hardware in your drawer* — remembers, dreams, gossips over radio, and safely rewrites its own binary.

*No Chromium. No Electron. No cloud lock-in.*  
*512 MB Pi Zero 2W (`Nano`) → Pi 5 KMS/DRM Kiosk → Multi-GPU Workstation (`Pro` / `Titan`).*

[![Observatory Showcase](https://img.shields.io/badge/observatory-live_interactive_showcase-10b981?style=for-the-badge)](https://buckster123.github.io/ApexOS-RS/)
[![CI](https://img.shields.io/github/actions/workflow/status/buckster123/ApexOS-RS/ci.yml?branch=main&style=for-the-badge&label=CI)](https://github.com/buckster123/ApexOS-RS/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/100%25-Rust-ea580c?style=for-the-badge&logo=rust)](https://www.rust-lang.org/)
[![Cortex](https://img.shields.io/badge/cortex-CerebroCortex--RS_·_JEPA_+_L5-2563eb?style=for-the-badge)](https://github.com/buckster123/CerebroCortex-RS)
[![UI](https://img.shields.io/badge/UI-Headless_PWA_+_Slint_KMS%2FDRM-8b5cf6?style=for-the-badge)](https://slint.dev/)
[![License](https://img.shields.io/badge/core_license-Apache--2.0-0891b2?style=for-the-badge)](#license--slint-boundary-d8)

</div>

> [!NOTE]
> **What if your AI wasn't a stateless tab in someone else's cloud — but a persistent resident of hardware you own?**  
> An agent whose competence and identity live *outside* the model weights (`soul.md`, policy, and an out-of-process biological memory graph), wrapped in a deterministic Rust safety shell (`openat2`, Landlock, privilege-separated tool workers). It streams native Google Gemini `v1beta`, local `ApexRouter` (`:8888`), Anthropic, OpenRouter, xAI, or Ollama; consolidates episodes and trains Micro-JEPA predictors in its sleep; fans out recursive **Fabrica Mandalas** across LAN peers; gossips over **ESP32-S3 BLE radio** and encrypted **USB courier sticks** when the internet dies; and rebuilds + hot-swaps its own daemon binary behind a root rollback watchdog.

👉 **[Explore the Live Colony & Mandala Observatory (`buckster123.github.io/ApexOS-RS`)](https://buckster123.github.io/ApexOS-RS/)**

---

## 🧠 Architecture at a Glance

Competence and identity live outside the model weights. You can hot-swap the inference substrate mid-conversation (`POST /api/backend` — Gemini 3.1 Pro $\leftrightarrow$ local `ApexRouter` `:8888` $\leftrightarrow$ Claude $\leftrightarrow$ local Ollama) and the agent stays the *same being* with an honest substrate-change notice, byte-stable token-0 prompt prefix caching, and unbroken memory.

```mermaid
flowchart TB
    human(["🧑 Human — Headless PWA (:8787) · Phone · Native Slint KMS/DRM"])
    llm(["⚡ Substrates — Native Gemini v1beta · ApexRouter (:8888) · Anthropic · OpenRouter · xAI · Ollama"])

    subgraph node["🖥️ One ApexOS-RS Node — Deterministic Rust Safety Shell"]
        agentd["🤖 agentd (:8787)<br/>TurnEngine · PolicyEngine · Fabrica Mandalas · Evolution · Self-Update"]
        confine["🛡️ apexos-confine + 3-Class Workers<br/>openat2(RESOLVE_BENEATH) · Landlock · SO_PEERCRED<br/>fs (no WAN, no /dev) · net · dev"]
        cerebro["🧠 CerebroCortex-RS (:8765 Lucida + MCP)<br/>ACT-R + FSRS · 2-Hop Spread · Micro-JEPA · Layer-5 · 8-Phase Dream"]
        senses["👁️ Embodiment<br/>Kokoro-82M TTS (:8770) · Whisper STT (:8771)<br/>BME688 + MLX90640 Sensors · V4L2/CSI Camera · GPIO"]
        radio["📡 ApexNET Link<br/>apexos-mesh-bridge ↔ ESP32-S3 Brainstem (raw HCI BLE)<br/>+ Tier-4 APEX-* USB Courier Sticks"]

        agentd <--> confine
        agentd <-->|stdio MCP · system-stamped agent_id| cerebro
        agentd <--> senses
        agentd <--> radio
    end

    human <-->|"Typed ClientEvent WS + Ticketed REST"| agentd
    agentd <-->|"Sorted-tool prefix cache + SSE"| llm
    radio <-..->|"ChaCha20-Poly1305 AEAD · mDNS / BLE / USB"| colony(["🌐 Peer Colony Nodes & GPU Inference"])
    style node fill:#0b1020,stroke:#38bdf8,color:#e5e7eb
```

---

## ✨ Six Pillars That Make ApexOS-RS Different

| Pillar | How It Works on Real Hardware |
| :--- | :--- |
| 🛡️ **Deterministic Rust Safety Shell (`D1`–`D3`)** | Inbound `/ws` deserializes **only** the restricted `ClientEvent` enum (with `Origin == Host` CSWSH protection and 53-bit CSPRNG approval nonces) — internal `ToolRequested`/`UserApproval` variants are structurally unreachable from the wire. Filesystem IO enforces kernel `openat2(RESOLVE_BENEATH \| RESOLVE_NO_SYMLINKS)` (`apexos-confine::Beneath`). Tool execution splits across three unprivileged UNIX-socket systemd services (`apexos-tools` `fs` with `PrivateNetwork=yes` and no `/dev`, `apexos-net`, and `apexos-dev`) isolated in `0750 <worker>:agentd` socket directories with `SO_PEERCRED` caller verification, Landlock allowlists, `.git` hook/filter-driver write blocks, and system-stamped `agent_id` + `__workspace`. |
| ⚡ **Gemini-First Multi-Provider Brain (`S2d`)** | First-class native **Google Gemini `v1beta` SSE** provider (`gemini.rs`) supporting `thought` vs `TextDelta` separation, `gemini_v1:` cryptographic `thoughtSignature` round-tripping across parallel tool calls, `thinkingConfig`, inline multimodal vision, and automatic JSON-Schema sanitization — alongside first-class **`ApexRouter` (`127.0.0.1:8888`)**, **Anthropic**, **OpenRouter**, **xAI**, and **Ollama**. Tools are deterministically sorted across all providers for byte-stable token-0 KV/prefix caching, with unified token, cache-hit, and reasoning accounting (`GET /api/usage`). |
| 🧠 **Unbundled `CerebroCortex-RS` Exo-Brain (`D4`, `D5`)** | Powered out-of-process by standalone sibling [**`CerebroCortex-RS`**](https://github.com/buckster123/CerebroCortex-RS) (`67` MCP tools + embedded **Lucida** 5-lens web observatory on `:8765`, ~13 MB binary with **zero C++ ONNX/`ort` dependencies**). Combines pure-Rust **`cerebro-infer`** (`Separated Q8_0` mmap `AVX512`/`AVX2`/`NEON` SIMD + opt-in **CubeCL Vulkan UMA**, `BgeSmallEncoder`, `ClipVitB32Encoder`, `384d` `VlJepaPredictor` + Epps-Pulley `SIGReg`), ACT-R + FSRS activation, 2-hop spreading, **Micro-JEPA** latent world models, **Layer-5 pyramidal apical bursts** (BTSP + TD-RPE), **Directed Simplicial & Cavity Topology** (4-simplices + cavity-guided REM chords), and an **8-phase nightly Dream engine** with colony dream-digest exchange. Compiles down to a ~23 MB FTS5 + topology binary (`--no-default-features`, `CEREBRO_EMBED_MODEL=""`) on 512 MB `Nano` boards. |
| ⬡ **Fabrica Workers & Mandala Mode** | Autonomous goal driver (`goal_create`) + persistent, parkable **Fabrica** worker sessions (`[1<<62, 1<<63)`) that survive daemon restarts via `.jsonl` / `.jsonl.gz` hydration and atomic `worker_txn.json` commits. Scales to depth-$N$ recursive **Mandalas** (diamond rings, barrier gates, conservation measures, K-stall orbit detection escalating to multi-agent **Council** deliberation, and **W2/M2 cross-node mesh workers** where peers own execution state and return evidence pointers). |
| 📡 **ApexNET 4-Tier Resilient Colony Mesh (`D7`)** | Designed to stay coherent when the internet and Wi-Fi router die. Class-based `apexos-core::mesh_router` routes `Critical` (multi-lane fan-out + bounded FIFO seen-cache), `Gossip`/`Digest` (cheapest `Up` lane), and `Bulk` across: **Tier 1** Wi-Fi/LAN mDNS (`_apexos._tcp`), **Tier 2a** connectionless raw-HCI **BLE Extended-Advertising Gossip** on an **ESP32-S3 Brainstem** (`firmware/brainstem` + PSK-free `apexos-mesh-bridge`, ChaCha20-Poly1305 AEAD, NOR-flash reserved nonce counters, durable host-accept ACKs), and **Tier 4** encrypted `APEX-*` **USB human-courier exo-workspaces** (`Beneath`-spooled `blake3` cargo). |
| 🔄 **Self-Rewriting Binary + Root Watchdog** | Non-root `agentd` (`ProtectSystem=strict`) edits + commits Rust source, passes an independent LLM diff review + isolated `cargo test` & `--locked` release build (`apply_daemon_update`), and drops a SHA-256-attested request. A privileged root systemd watchdog (`deploy/apexos-self-update.sh`, state isolated in `0700 /var/lib/apexos-self-update`) backs up `agentd.prev`, swaps atomically, polls `health.json`, and **automatically rolls back** on boot failure or latent crash-loop (`apexos-rollback.sh` probation guard). |

---

## 📸 Hardware & Cockpit Gallery

<div align="center">
<table>
  <tr>
    <td><img src="assets/screenshots/chat.png" width="420" alt="Streaming chat with inline tool approval card"></td>
    <td><img src="assets/screenshots/face.png" width="420" alt="Raymarched SDF OpenGL face in four emotive states"></td>
  </tr>
  <tr>
    <td align="center"><b>Streaming chat + nonce-bound inline tool approvals</b></td>
    <td align="center"><b>Raymarched SDF GL face — 12 agent-driven emotions, gaze &amp; speech</b></td>
  </tr>
  <tr>
    <td><img src="assets/screenshots/mesh.png" width="420" alt="Colony mesh roster and A2A inbox"></td>
    <td><img src="assets/screenshots/kiosk-sensors.png" width="420" alt="Pi 5 KMS/DRM kiosk with BME688 + MLX90640 thermal telemetry"></td>
  </tr>
  <tr>
    <td align="center"><b>Colony mesh — live peer roster, federation counters &amp; A2A inbox</b></td>
    <td align="center"><b>Pi 5 KMS/DRM kiosk — 32×24 MLX90640 thermal, IAQ, personas &amp; Sonus</b></td>
  </tr>
</table>
</div>

### Two Equal Human Surfaces (Same Typed Wire Contract)
1. **Zero-Build Headless Browser & Mobile PWA Cockpit v2 (`web/` on `:8787`):** Deployed on *every* node. Features single-pass 64-bit `SessionId` & 53-bit `nonce` JSON preservation (`web/lib/cockpit.js`), 3e profile-tile / 4–8 digit PIN login, reconnect-resilient streaming chat (`hello{resume_session}`) with collapsible reasoning traces & Copy-Code headers, hydrated pending tool approvals, **Sessions Drawer** (FTS5 search, switch, archive, delete, or one-tap distill into `CerebroCortex-RS`), **`☸` Autonomy / Mandala / Hadron Drawer**, **`🛰` 4-Tier ApexNET / USB-Courier / Cerebro Sheet**, Owner-gated **Node Settings Sheet** (live backend switcher, `:8888` `ApexRouter` preset, `0600` API key saver, Lucida `:8765` launcher, `soul.md` editor), LAN-HTTP `<canvas>` camera/photo vision prompts, and iOS-safe persistent Kokoro TTS / Whisper STT.
2. **Optional Native `ui-slint` Cyber-Aurum Shell (`KMS/DRM` or Desktop `winit`):** Modular 24-app binary booting straight to HDMI via `linuxkms` in ~200 ms (~115 MB RSS on Pi 5 — zero X11, zero Wayland, zero Chromium), with flagship **Cyber-Aurum** obsidian-and-gold theme across 6 switchable persona chromes, 8-way window resize/snap, pure-Rust VT100/ANSI TUI **Terminal** (`htop` / `hadron top` alt-screen over `/terminal-ws`), raymarched OpenGL SDF **Face** (+ screensaver), adaptive `ui_open`/`ui_arrange`/`ui_reflex` stage etiquette, client-side desktop/kiosk media player (**Sonus**, **Audio Editor**, **Files**), **Imaginarium Studio Mk2** (`$0` Blender 5.2.6 / SVG craft, Forge Mk2, Screening Room, Cutting Room v1.1), **Fabrica Mandala** inspector, **ApexAstro Sky Deck** (`🔭`), and opt-in **Hadron 4-Ring Synchrotron** (`⚛`, `--hadron` for `Pro`/`Titan` fat nodes).

---

## 🔄 The Autonomous Self-Update Loop

```mermaid
flowchart TD
    A["🤖 agentd edits + commits Rust source"] --> B{{"apply_daemon_update(commit)"}}
    B --> C["1 · Fresh LLM reviews git diff (VERDICT gate)"]
    C --> D["2 · Isolated --locked cargo test + release build"]
    D --> E["3 · Stage binary + SHA-256 attestation"]
    E -->|any gate fails| X["↩︎ Abort — live daemon untouched"]
    E -->|all gates pass| F["4 · Write request.json<br/>(non-root agentd cannot touch /usr/local/bin)"]
    F --> G["🛡️ Root watchdog (/var/lib/apexos-self-update):<br/>backup agentd.prev → atomic swap → restart"]
    G --> H{"health.json target commit<br/>healthy within window?"}
    H -->|yes| OK["✅ Confirmed — running new binary"]
    H -->|timeout / unit failed| RB["↩︎ Instant rollback to agentd.prev"]
    OK -.->|latent crash-loop within 10m| PROB["🧯 Probation guard (OnFailure) → rollback"]
    style OK fill:#064e3b,stroke:#22c55e,color:#d1fae5
    style RB fill:#7f1d1d,stroke:#ef4444,color:#fee2e2
    style X fill:#374151,stroke:#9ca3af,color:#e5e7eb
```

---

## 🖥️ Scales From a $15 Drawer Board to a GPU Cluster

Same Rust workspace across ARM64 and x86_64 — `install.sh` auto-detects RAM, architecture, and display mode, applying low-RAM compiler guards (`-j1`/`-j2`, disk-backed swap) automatically on 1–4 GB boards.

| Tier | Target Hardware | RAM | `CerebroCortex-RS` Build | UI / Shell | Typical Inference Substrate |
| :--- | :--- | :--- | :--- | :--- | :--- |
| **`Nano`** | Raspberry Pi Zero 2W, 512 MB SBCs | 512 MB | `--no-default-features` (`FTS5`, ~23 MB RSS) | Headless PWA or `linuxkms-femtovg` | Native Gemini `v1beta` / LAN `ApexRouter` / GPU peer |
| **`Micro`** | Pi 4 (1–2 GB), Rock 3C, older ARM64 | 1–2 GB | `embeddings` (`bge-small` + Micro-JEPA + L5) | Headless PWA or `linuxkms` | Gemini Flash / OpenRouter / LAN peer |
| **`Standard`** | Raspberry Pi 5 (4–8 GB), x86 mini-PC | 4–8 GB | `embeddings` + nightly Dream engine | `linuxkms` kiosk / Desktop `winit` / PWA | Gemini 3.1 Pro + Flash / local Ollama 7–14B |
| **`Pro`** | x86_64 + CUDA/ROCm GPU, Apple Silicon | 8–64 GB | `embeddings` + VLM vision + full sibling suite | Desktop `winit` + Headless PWA | Local `ApexRouter` (`:8888`), 30–70B local + cloud |
| **`Titan`** | Multi-GPU rig / DGX Spark / Station | 128 GB+ | Full cortex + colony inference carrier | Headless PWA (`:8787`) | Serves 70B+ & vision to every `Nano`/`Micro` peer |

---

## 🚀 Quick Install & Operations

```bash
# Unattended auto-detect install (reads optional apexos.env from USB or /boot/firmware):
curl -fsSL https://raw.githubusercontent.com/buckster123/ApexOS-RS/main/install.sh | sudo bash
```

```bash
# Common non-interactive flags:
sudo bash install.sh --gemini-key=AIza...                 # Native Google Gemini v1beta brain
sudo bash install.sh --backend=apexrouter                 # Local ApexRouter on 127.0.0.1:8888
sudo bash install.sh --no-ui                              # Headless server / GPU node (PWA on :8787)
sudo bash install.sh --tier=nano --no-ui                  # 512 MB Pi Zero 2W (lean FTS5 Cerebro)
sudo bash install.sh --mode=desktop --imaginarium --sonus --astro # Desktop UI + creative & sky suite
sudo bash install.sh --mode=desktop --hadron              # Opt-in Hadron 4-ring collider (fat Pro/Titan nodes)
```

> [!IMPORTANT]
> Review [`install.sh`](install.sh) before piping into `sudo bash` if your threat model requires it. Build natively on ARM64 / x86_64 boards (`apexos-update` pulls, rebuilds with low-RAM swap guards, hot-swaps binaries, and preserves `/etc/agentd/install.conf` choices).

---

## 📦 Unbundled Workspace & Sibling Ecosystem

```text
apexos-protocol/     # Typed Event + ClientEvent wire contract (serde-only, no_std + alloc; pinned by ApexOS-RV)
apexos-mesh-proto/   # ApexNET COBS/CRC32/postcard + ChaCha20-Poly1305 wire crate (no_std + alloc)
apexos-confine/      # openat2(RESOLVE_BENEATH|NO_SYMLINKS) + canonical Landlock confinement primitives
agentd/crates/
  core/              # Command/status Bus, Identities, .jsonl/.jsonl.gz sessions, history repair, mesh_router
  agent/             # TurnEngine, native Gemini v1beta + Anthropic + OAI/ApexRouter providers, usage, council
  plugins/           # MCP stdio/unix supervisor, PolicyEngine, tool_claim, plugin_env, Vast.ai, USB courier
  gateway/           # axum 0.8 HTTP + WS (:8787): /ws, /terminal-ws, /sensor-bridge, /mesh-bridge, /api/*
  store/             # Date-rolling JSONL event log writer
  agentd/            # Main daemon: router, scheduler, goals, Fabrica workers/mandalas, evolution, self-update
tools/crates/
  apexos-tools/      # 3-class sandboxed worker (--class fs|net|dev): FS, git, shell, HTTP, GPIO, camera, UI
  apex-sensor-bridge/# CPU thermal + external SensorHead (:8080) telemetry poller -> /sensor-bridge
  apexos-mesh-bridge/# PSK-free Pi<->ESP32 UART link daemon + simulator + apexos-brainstem-provision
  apex-tts/ & -stt/  # Workspace-excluded Kokoro-82M (:8770) & Whisper (:8771) local voice sidecars
firmware/brainstem/  # Workspace-excluded ESP32-S3 Xtensa firmware (raw HCI BLE gossip + NOR flash outbox)
ui-slint/            # Optional native Slint KMS/DRM & desktop shell (excluded from default-members — D8)
web/                 # Zero-build installable browser/mobile PWA cockpit (/var/lib/agentd/ui)
config/ & deploy/    # Seeded TOMLs/soul.md, hardened systemd units, root self-update watchdog, USB helpers
```

### Colony Local Port Registry (`D17` — Zero Overlap)

| Port | Service | Repo / Component | Purpose |
| :--- | :--- | :--- | :--- |
| `127.0.0.1:7320` | `prefrontald` | `Prefrontal-RS` | Project garden index |
| `127.0.0.1:7420` | `astro-hud` | `ApexAstro-RS` | Cosmic surveillance & discovery HUD bridge |
| `127.0.0.1:7520` | `hadron-viz` | `Hadron-RS` | Opt-in 3D GPU Synchrotron Collider Observatory (`--hadron`, fat `Pro`/`Titan` nodes) |
| `127.0.0.1:7664` | `neuralsymphony` | `NeuralSymphony-RS` | Memory graph sonification |
| `127.0.0.1:8080` | `sensorhead-api` | `SensorHead-RS` | BME688 IAQ + MLX90640 32×24 thermal service |
| `127.0.0.1:8765` | `cerebro-api` | [`CerebroCortex-RS`](https://github.com/buckster123/CerebroCortex-RS) | Cognitive REST API + embedded **Lucida** 5-lens observatory |
| `127.0.0.1:8770` / `:8771` | `apex-tts` / `apex-stt` | `ApexOS-RS` (sidecars) | Local Kokoro-82M neural TTS & Whisper STT |
| `0.0.0.0:8787` | `agentd` | `ApexOS-RS` (`gateway`) | Primary HTTP/WS gateway & headless PWA (`127.0.0.1` when tokenless) |
| `0.0.0.0:8788` | `callosum` | `Callosum-RS` | Inter-agent dev colony mesh shim |
| `127.0.0.1:8789` | `apexos-rs-ui` | `ApexOS-RS` (`ui-slint`) | Native UI `/snapshot` + `/state` loopback endpoint |
| `127.0.0.1:8790` | `apex-computer` | `ApexOS-RS` (reserved) | Reserved computer-use bridge |
| `127.0.0.1:8791` / `:8792` | `imaginarium` | `Imaginarium-RS` | Media studio daemon & LAN Screening Room |
| `127.0.0.1:8888` | `apexrouter` | `ApexRouter-RS` | Local OpenAI-compatible multi-model router |

### Build & Verification Gauntlet

```bash
cargo build --release --workspace --locked          # Core Apache-2.0 stack (agentd, tools, bridges)
cargo build --release -p ui-slint --locked          # Optional native Slint KMS/DRM & desktop UI
cargo test --workspace --exclude ui-slint --locked  # Core workspace unit + redteam integration suites
cargo test -p apexos-protocol --no-default-features --features alloc --locked
cargo test -p apexos-mesh-proto --no-default-features --features alloc --locked
bash deploy/apexos-self-update-drill.sh && bash deploy/usb/usb-confine-drill.sh
```

### Key Documentation

| Document | Contents |
| :--- | :--- |
| [`GEMINI.md`](GEMINI.md) & [`docs/CHARTER.md`](docs/CHARTER.md) | Operating charter, port registry, and binding architectural decisions `D1`–`D18` |
| [`docs/gotchas.md`](docs/gotchas.md) | Failure-earned engineering & security invariant ledger |
| [`docs/UI_REFRESH_AND_MAKEOVER_PLAN.md`](docs/UI_REFRESH_AND_MAKEOVER_PLAN.md) & [`docs/web-ui.md`](docs/web-ui.md) | Cyber-Aurum 24-app Slint shell, `web/` PWA Cockpit v2, & sibling UI architecture |
| [`docs/workflow-canvas.md`](docs/workflow-canvas.md) | `CanvasGraph v1` two-way visual skill & procedure builder charter |
| [`docs/architecture.md`](docs/architecture.md) & [`docs/repo-map.md`](docs/repo-map.md) | Subsystem graph, message lifecycle, and crate/file navigation |
| [`docs/fabrica.md`](docs/fabrica.md) | Conductor goals, parkable workers, and recursive Mandala Mode |
| [`docs/apexnet.md`](docs/apexnet.md) | 4-tier resilient radio/UART/USB-courier colony networking |
| [`docs/self-update.md`](docs/self-update.md) | Non-root build/review gates, root swap watchdog, and probation rollback |
| [`docs/model-welfare.md`](docs/model-welfare.md) | Honest trim seams, private dream journals, substrate notices, and `soul_rehearse` |
| [`docs/env-vars.md`](docs/env-vars.md) | Complete runtime environment & installer flag reference |

---

## License & Slint Boundary (`D8`)

- **Core Workspace (`Apache-2.0`):** Every daemon, protocol, confinement, tool, bridge, and web/PWA crate (`apexos-protocol`, `apexos-mesh-proto`, `apexos-confine`, `agentd/*`, `tools/*`, `web/`) is licensed under [**Apache-2.0**](LICENSE) and built by default (`default-members` in root [`Cargo.toml`](Cargo.toml) excludes `ui-slint`).
- **Optional Native UI (`ui-slint/`):** Isolated as an explicit opt-in package (`cargo build -p ui-slint` / omitted with `install.sh --no-ui`). Linking and distributing `ui-slint` binaries is subject to [Slint's licensing terms](https://slint.dev/pricing) (GPLv3, Slint Royalty-Free Desktop/Mobile/Web, or commercial embedded license).
- **Security Disclosures:** Please report vulnerabilities privately per [`SECURITY.md`](SECURITY.md).

<div align="center"><sub>Built in pure Rust by <a href="https://github.com/buckster123">buckster123</a> · Competence outside the weights · Hardware you own.</sub></div>
