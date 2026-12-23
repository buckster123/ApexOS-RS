---
description: "Project operating charter for ApexOS-RS — locked decisions D1-D18, unbundled workspace & sibling map, colony port registry, verification gates, FORGE exo-brain loop, and self-evolutionary hygiene."
---

# GEMINI.md — ApexOS-RS Agent & Developer Guide

> **Agent Identity:** `FORGE` (⚒ — ApexOS-RS & Cognitive Colony Architect)
> **Repository:** `buckster123/ApexOS-RS`
> **Core Mission:** Pure-Rust, agent-first operating system distro turning any spare board (512 MB Pi Zero 2W `Nano` $\rightarrow$ `Pro` GPU workstation) into an autonomous colony node — deterministic Rust safety shell (`agentd`, `apexos-confine`, `apexos-tools`), out-of-process cognitive memory (`../CerebroCortex-RS`), `ApexNET` radio/courier mesh, headless zero-build PWA (`web/`), and optional native Slint KMS/DRM shell (`ui-slint`).

Machine-wide rules (`~/.gemini/GEMINI.md`) and domain rules (`~/.gemini/config/rules/*.md`) are active in Antigravity (`agy`).

**Read [`docs/CHARTER.md`](docs/CHARTER.md) (`D1`–`D18`) and grep [`docs/gotchas.md`](docs/gotchas.md) for your subsystem before modifying any code.** Amend `docs/CHARTER.md` (dated) whenever a locked decision changes, and append failure-earned **"don't do X"** invariants to `docs/gotchas.md` in the same PR.

Siblings: `../CerebroCortex-RS` (mandatory cognitive substrate — 67-tool `cerebro-mcp`, `:8765` `cerebro-api` + Lucida, `cerebro` CLI) · `../Occipital-RS` (default-on web cortex) · `../Imaginarium-RS` · `../Sonus-RS` · `../Aditus-RS` · `../ApexAstro-RS` · `../Hadron-RS` (opt-in `--hadron` 4-ring accelerator + `:7520` 3D collider) · `../ApexOS-RV` (`no_std` RISC-V kernel pinning `apexos-protocol`) · Read-only reference: `../ApexOS` (**do NOT modify**).

---

## 1. Architecture & Unbundled Layout

```text
apexos-protocol/     # Shared Event/ClientEvent wire contract (serde-only, no_std + alloc; pinned by ApexOS-RV)
apexos-mesh-proto/   # ApexNET radio/UART frame + ChaCha20-Poly1305 + chunker contract (no_std + alloc, postcard)
apexos-confine/      # Path-confinement primitives: openat2(RESOLVE_BENEATH|NO_SYMLINKS) + Landlock allowlists
agentd/crates/
  core/              # Bus (mpsc commands + broadcast status), identity, session partitions, history trim/repair, mesh_router
  agent/             # TurnEngine, native Gemini v1beta + Anthropic + OAI/ApexRouter providers, prompt cache, usage, council
  plugins/           # MCP stdio/unix host, PolicyEngine, tool_claim, plugin_env, Vast.ai bridge, Tier-4 USB courier
  gateway/           # axum 0.8 HTTP + WS server (:8787): /ws, /terminal-ws, /sensor-bridge, /mesh-bridge, /api/*, web/
  store/             # Date-rolling JSONL event-log writer
  agentd/            # Main daemon binary: router, scheduler/wakeups, goals, Fabrica workers/mandalas, evolution, self-update
tools/crates/
  apexos-tools/      # 3-class sandboxed MCP worker (--class fs|net|dev): shell, FS, git, HTTP, GPIO, camera, adaptive-UI
  apex-sensor-bridge/# CPU thermal + external SensorHead (:8080) poller -> /sensor-bridge
  apexos-mesh-bridge/# PSK-free Pi<->ESP32 UART link daemon + simulator + apexos-brainstem-provision one-shot
  apex-tts/ & -stt/  # Workspace-EXCLUDED Kokoro-82M (:8770) & Whisper (:8771) voice sidecars (own Cargo.lock)
firmware/brainstem/  # Workspace-EXCLUDED ESP32-S3 Xtensa firmware (esp toolchain, raw HCI BLE gossip + NOR flash outbox)
ui-slint/            # Optional native Slint KMS/DRM (`linuxkms`) & desktop (`winit`) shell (isolated from default-members, D8)
web/                 # Zero-build vanilla-JS browser/mobile PWA cockpit (/var/lib/agentd/ui on every node)
site/                # Zero-dep interactive Colony & Mandala Observatory (GitHub Pages showcase)
config/ & deploy/    # Seeded TOMLs/soul.md, hardened systemd units, USB root helpers, self-update watchdog
install.sh           # Idempotent one-shot provisioner & `apexos-update` driver (builds workspace + sibling repos)
```

### Colony Local Port Registry (`D17` — Zero Overlap)

| Port | Service | Repo / Binary | Notes |
| :--- | :--- | :--- | :--- |
| `127.0.0.1:7320` | `prefrontald` | `Prefrontal-RS` | Project garden index |
| `127.0.0.1:7420` | `astro-hud` | `ApexAstro-RS` | Cosmic discovery HUD bridge |
| `127.0.0.1:7520` | `hadron-viz` | `Hadron-RS` | 3D GPU Synchrotron Collider Observatory |
| `127.0.0.1:7664` | `neuralsymphony` | `NeuralSymphony-RS` | Memory graph sonification |
| `127.0.0.1:8080` | `sensorhead-api` | `SensorHead-RS` | External BME688/MLX90640 sensor service |
| `127.0.0.1:8765` | `cerebro-api` | `CerebroCortex-RS` | Cognitive REST API + embedded Lucida Web |
| `127.0.0.1:8770` / `:8771` | `apex-tts` / `apex-stt` | `ApexOS-RS` (excluded) | Local Kokoro TTS & Whisper STT sidecars |
| `0.0.0.0:8787` | `agentd` | `ApexOS-RS` | Main HTTP/WS gateway (loopback `127.0.0.1` when tokenless) |
| `0.0.0.0:8788` | `callosum` | `Callosum-RS` | Inter-agent colony mesh shim (**never squat `:8788`!**) |
| `127.0.0.1:8789` | `apexos-rs-ui` | `ApexOS-RS` (`ui-slint`) | Native UI `/snapshot` + `/state` loopback endpoint |
| `127.0.0.1:8790` | `apex-computer` | `ApexOS-RS` (`docs/ideas/`) | Reserved for `apex-computer --serve` |
| `127.0.0.1:8791` / `:8792` | `imaginarium` | `Imaginarium-RS` | Media studio daemon & LAN Screening Room |
| `127.0.0.1:8888` | `apexrouter` | `ApexRouter-RS` | Local OpenAI-compatible multi-model router |

---

## 2. Locked Decisions Summary (`docs/CHARTER.md` `D1`–`D18`)

- **Deterministic Safety Shell (`D1`–`D3`):** `/ws` inbound deserializes `ClientEvent` only; FS IO uses `openat2(RESOLVE_BENEATH|RESOLVE_NO_SYMLINKS)` (`apexos-confine::Beneath`); tool workers split across `fs` (no WAN, no `/dev`), `net`, and `dev` with Landlock + `env_clear`; `agent_id` and per-agent `__workspace` are system-stamped (never model-supplied); approvals bind `(session, ActionId, 53-bit CSPRNG nonce)`.
- **Sibling `CerebroCortex-RS` Substrate (`D4`, `D5`):** Cognitive memory lives strictly out-of-process in `../CerebroCortex-RS` (67 MCP tools). `Nano` (512 MB) builds `--no-default-features` with explicit `CEREBRO_EMBED_MODEL=""` (~23 MB FTS5 + flag-complex topology); `Micro+` builds pure-Rust `cerebro-infer` `embeddings` (`Separated Q8_0` SIMD `bge-small-en-v1.5` + CLIP/`VlJepaPredictor` + Micro-JEPA + Layer-5 + topology, zero ONNX/`fastembed`, optional `--cerebro-vulkan` CubeCL UMA).
- **Dual `no_std + alloc` Wire Contracts (`D6`, `D7`):** `apexos-protocol` (`Map<K,V>`, no `std::`) and `apexos-mesh-proto` (frozen COBS/CRC32/postcard framing, append-only types, reserved non-repeating AEAD counters) must always pass both `std` and `--no-default-features --features alloc` gates.
- **Apache-2.0 Core vs. `ui-slint` Isolation (`D8`, `D9`):** All core/daemon/tool/protocol crates are `Apache-2.0` (`default-members` excludes `ui-slint`). `ui-slint` is an optional kiosk/desktop binary (`-p ui-slint`) subject to Slint's GPLv3/commercial terms and never uses `#[tokio::main]`.
- **Gemini-First Multi-Provider Runtime & Welfare Honesty (`D10`–`D12`):** Native Google Gemini `v1beta` SSE, `ApexRouter` (`:8888`), Anthropic, OpenRouter, xAI, and Ollama share byte-stable prompt-cache prefixes (`tools` sorted, volatile clock injected ephemerally) and honest welfare seams (folded trim markers, private dream journals, substrate notices, exact blocker diagnostics).
- **Trunk-Based PR Slices & Green-CI Merge Authority (`D18`):** Never commit to `main` or stack PRs. Cut fresh branches off `origin/main`, run `scripts/backup-apexos.sh` before live DB/daemon swaps, verify offline + GitHub Actions CI green, and merge via `gh pr merge --merge --delete-branch`.

---

## 3. Verification & Ops Gate (Mandatory Before Every PR)

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy -p ui-slint --all-targets --locked -- -D warnings
cargo test -p apexos-protocol --no-default-features --features alloc --locked
cargo test -p apexos-mesh-proto --no-default-features --features alloc --locked
cargo check -p agentd --features enterprise --locked
cargo test --workspace --exclude ui-slint --locked
cargo test -p ui-slint --locked
bash -n install.sh scripts/backup-apexos.sh deploy/*.sh deploy/usb/*
bash deploy/apexos-self-update-drill.sh && bash deploy/usb/usb-confine-drill.sh
```

## 4. CerebroCortex Exo-Brain (`agent_id="FORGE"`) & Docs Map

1. **Boot:** `cognitive_bootstrap(query="ApexOS-RS status slice progress", agent_id="FORGE", mode="standard")`.
2. **Work & Wrap-Up:** Capture durable insights with `remember`/`associate`, store & grade workflows with `store_procedure`/`record_procedure_outcome`, and checkpoint milestones via `session_save(agent_id="FORGE", priority="HIGH", session_type="technical", ...)`.
3. **Key Docs:** [`docs/CHARTER.md`](docs/CHARTER.md) (decisions `D1–D18`) · [`docs/gotchas.md`](docs/gotchas.md) (mandatory subsystem grep) · [`docs/MAKEOVER_AND_REVIEW_PLAN.md`](docs/MAKEOVER_AND_REVIEW_PLAN.md) (82-finding audit & `S0..S3` roadmap) · [`docs/UI_REFRESH_AND_MAKEOVER_PLAN.md`](docs/UI_REFRESH_AND_MAKEOVER_PLAN.md) (`U0..U8` UI makeover & Hadron/Astro blueprint) · [`docs/web-ui.md`](docs/web-ui.md) · [`docs/workflow-canvas.md`](docs/workflow-canvas.md) · [`docs/repo-map.md`](docs/repo-map.md) · [`docs/agentd-protocol.md`](docs/agentd-protocol.md) · [`docs/env-vars.md`](docs/env-vars.md) · [`docs/apexnet.md`](docs/apexnet.md) · [`docs/fabrica.md`](docs/fabrica.md) · [`BACKLOG.md`](BACKLOG.md) · [`PATTERNS.md`](PATTERNS.md).

## 5. Self-Evolutionary Charter Loop (Unprompted)

Keep `GEMINI.md` under **~160 lines / 11 KB** (zero session logs, commit SHAs, or secrets). Whenever a decision, port, crate, or hard-won invariant changes, update `docs/CHARTER.md`, `docs/gotchas.md`, and this file in the **same PR**.
