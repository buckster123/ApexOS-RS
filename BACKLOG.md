# BACKLOG.md — ApexOS-RS Active Roadmap & Outstanding Work

> **Historical Ledger:** Shipped June–August 2026 mk1, Fabrica, and ApexNET wave narratives are preserved verbatim in [`docs/archive/2026-08-03-BACKLOG-HISTORY.md`](docs/archive/2026-08-03-BACKLOG-HISTORY.md).  
> **December 2026 Audit & Makeover Ledger:** [`docs/MAKEOVER_AND_REVIEW_PLAN.md`](docs/MAKEOVER_AND_REVIEW_PLAN.md) & [`docs/reviews/2026-12-21-FULL-REVIEW.md`](docs/reviews/2026-12-21-FULL-REVIEW.md) — **all 82/82 adversarial audit findings (`C-01..C-18`, `H-01..H-26`, `M-01..M-24`, `L-01..L-14`) closed and verified across PRs `#405`–`#414` + `CerebroCortex-RS#50`.**  
> **UI Refresh & Sibling Cockpit Blueprint (`U0`–`U8`):** [`docs/UI_REFRESH_AND_MAKEOVER_PLAN.md`](docs/UI_REFRESH_AND_MAKEOVER_PLAN.md) — **all 9 slices (`U0`–`U8`) and all 22 UI/gateway bugs (`UB-01..UB-22`) + KMS field hotfixes shipped and verified live on desktop & Pi hardware across PRs `#419`–`#429` + `Hadron-RS#56`.**

---

## ✅ Recently Shipped — Cyber-Aurum UI Refresh, 24-App Shell & Sibling Cockpits (`U0`–`U8`, `PR #419`–`#429`)

- **`ui-slint` Modularization, `!Send` `UiThread` Guard & Cyber-Aurum Shell (`U0`, `U1`, `#419`, `#420`, `#428`, `#429`):** Split the `13.3k`-LOC `ui-slint/src/main.rs` monolith into 27 domain modules gated by compile-time `!Send` `UiThread` / `UiCell<T>` tokens (`D9`); shipped flagship **Cyber-Aurum** obsidian-and-gold theme across all 6 personas, 8-way window resize + snap zones + double-click maximize, searchable Start Menu & Focus all-apps drawer, 4–8 digit PIN parity + session lock, Pi V3D `effects_high` FBO gating, 10 GiB non-zram `ensure_build_swap` headroom, `ExecStopPost` `vtcon*` KMS console recovery, and a whole-shell 24-app headless `MinimalSoftwareWindow` launch-and-render test gate (`69/69` green).
- **Gemini Reasoning Chat, FTS5 Sessions, 6-Tab Settings & Pure-Rust Telemetry (`U2`, `U5`, `#421`, `#424`):** Live collapsible `Event::AgentThinking` (`thought`) cards, `hello{resume_session}` WS reconnect continuity, Copy-Code blocks, queued prompts, `session-rag` FTS5 search + rename/unarchive, 6-tab honest Settings (`Node Health`, `Session-RAG`, `Reflex` ledger), zero-fork `/proc` + `statvfs` `GET /api/telemetry`, Vast.ai `$/hr` spend & tunnel-loss banner, and **Colony Web & Observatories Hub** (`:8765`, `:8791/:8792`, `:7320`, `:7420`, `:7520`, `:7664`, `:8080`, `:8888`).
- **Pure-Rust VT100/ANSI TUI Terminal, Client-Side Media & Creative Studio Mk2 (`U3`, `U4`, `U5`, `#422`, `#423`, `#424`):** Zero-dep `vt_grid.rs` VT100/xterm cell grid + `?1049h` alternate screen buffer over env-scrubbed `/terminal-ws` (live `htop` / `hadron top` verified on Pi KMS kiosks!), unified client-side desktop/kiosk audio+video player across **Sonus**, **Audio Editor**, and **Files**, **Imaginarium Studio Mk2** (`GET /v1/models`, free `POST /v1/estimate`, `$0` local Blender 5.2.6 LTS & animated SVG craft, Audio/Visual Forge Mk2, Screening Room review inbox, `imagine_save`, Cutting Room v1.1), normalized **Sketchpad** + Undo + background image, Markdown **Notes** preview + dirty guard, and **Face** kiosk screensaver.
- **Fabrica Mandala Inspector, Approvals Hydration, 4-Tier ApexNET & Sibling Cockpits (`U6`, `U7`, `U8`, `#425`–`#427`, `Hadron-RS#56`):** `GET /api/approvals/pending` reconnect hydration, global `GET /api/fabrica` + `GET /api/schedules` powering interactive **Mandala** per-cell Evidence/Revive/Nudge/Stop + Orbit-Council deep-links, honest 4-Tier **ApexNET** (`ConnectivityState`, ESP32-S3 BLE Brainstem, Tier-4 USB Courier) in **Mesh**, native **ApexAstro Sky Deck** (`🔭`, Nordic `ABK`/`SOD`/`NUR`/`LER` aurora alerts, solar wind, FITS/ZTF plates, DSN/seismology), opt-in **Hadron 4-Ring Synchrotron Deck** (`⚛`, `--hadron` — recommended for fat `Pro`/`Titan` nodes), **Headless/Mobile `web/` PWA Cockpit v2** (`parseJsonPreserving64Bit` 64-bit `SessionId` lexer, `☸` Autonomy & `🛰` Mesh drawers, iOS persistent `<audio>` TTS), and [`docs/workflow-canvas.md`](docs/workflow-canvas.md) (`CanvasGraph v1` charter).

## ✅ Recently Shipped — December 2026 Gemini-Era Makeover (`S1-pre`, `S0`–`S3`)

- **Unbundled `../CerebroCortex-RS` Cognitive Substrate (`PR #406`, `CerebroCortex-RS#50`–`#60`):** Removed the ~15k-LOC embedded `cerebro/` copy; wired standalone `CerebroCortex-RS` (`67` MCP tools, pure-Rust `cerebro-infer` `Separated Q8_0` SIMD + opt-in `--cerebro-vulkan` CubeCL UMA + `384d` `VlJepaPredictor`/`SIGReg`, Micro-JEPA latent predictors, Layer-5 apical bursts, Directed Simplicial & Cavity Topology, 8-phase Dream consolidation, Lucida `:8765` observatory) into `install.sh` with `--no-default-features` + explicit `CEREBRO_EMBED_MODEL=""` on 512 MB `Nano` boards (`D4`, `D5`).
- **First-Class Native Google Gemini `v1beta` + `ApexRouter` `:8888` (`PR #410`):** Native Gemini `v1beta` SSE (`thought` vs `TextDelta` separation, `gemini_v1:` `thoughtSignature` preservation, `thinkingConfig`, schema sanitizer), first-class `"apexrouter"` (`http://127.0.0.1:8888/v1`), sorted `tools` across all providers for byte-stable token-0 prompt prefix caching, and unified multi-provider token/cache accounting (`usage.rs`).
- **Gateway, Sandbox, Tool-Worker & Courier Hardening (`PR #407`, `PR #408`, `PR #413`):** `<id>.agent` session sidecars, WebSocket `Origin == Host` CSWSH guard, per-agent Guest HTTP workspace confinement, 53-bit CSPRNG approval nonces, `.git` write/filter-driver guards, `Beneath` (`openat2`) courier spooling, per-worker `0750 <worker>:agentd` UNIX socket dirs + `SO_PEERCRED`, root-owned `/var/lib/apexos-self-update` watchdog state, and recursive `PKNAME` + btrfs-aware `usb-prep` disk guards.
- **Session Lifecycle, Bus Command Lane & ApexNET Radio Hardening (`PR #409`, `PR #411`):** Cold `.jsonl.gz` inflate-on-resume, `Bus::subscribe_commands()` for `goal`/`worker` drivers, `"visibility": "private"` on internal journals/councils/mandalas, single `replay.accept()` + domain-separated `blake3::derive_key` brainstem provisioning + `223 B` HCI extended-advertising cap (`esp` Xtensa verified).
- **Slint Shell, Pi V3D Stability & Headless `web/` PWA Cockpit (`PR #412`):** Moved `ui-slint` snapshot port off `:8788` (Callosum) to `127.0.0.1:8789` (`D17`), capped tool-card/model buffers + gated `jarvis-pulse`/`FaceGl` to eliminate Pi V3D `femtovg` CMA crashes, migrated Slint `SessionId` to 64-bit-safe strings, added `GET /api/cerebro` Lucida token isolation, and upgraded `web/` with reconnect `resume_session`, single-use download tickets, **Sessions Drawer**, and Owner-gated **Node Settings Sheet**.
- **Charter, CI & Interactive Colony Observatory (`PR #405`, `PR #414`):** Added [`GEMINI.md`](GEMINI.md), [`docs/CHARTER.md`](docs/CHARTER.md) (`D1–D18`), offline GitHub Actions CI, Apache-2.0 `default-members` isolation (`D8`), flagship `README.md`, and the zero-dep GitHub Pages showcase (`https://buckster123.github.io/ApexOS-RS/`).

---

## 🎯 Active Next-Arc Priorities

### 1. Default `config/soul.md` Gemini-Era Identity & Capabilities Refresh
- **Seed Soul Rework (`config/soul.md`):** Align fresh-node `soul.md` (`Agent ID: APEX`) with the Gemini-first multi-provider substrate (`gemini` `v1beta`, `apexrouter` `:8888`, Anthropic, OpenRouter, xAI, Ollama, Vast.ai), `CerebroCortex-RS` Mk2 (`Micro-JEPA`, `Layer-5` BTSP, Topology, private/shared federation etiquette), **Fabrica Workers & Mandala Mode** (`task_fanout`, `mandala_create`, Orbit Councils), 4-Tier **ApexNET** (LAN, ESP32-S3 BLE Brainstem, `APEX-*` USB Courier), 24-app **Cyber-Aurum** stage etiquette, and hot-loaded sibling idioms (`Imaginarium` Mk2 preflight spend honesty, `ApexAstro`, and `Hadron` fat-node `Pro`/`Titan` sizing discipline) while preserving strict timeless prompt-cache hygiene.

### 2. Workflow / Canvas Builder (`docs/workflow-canvas.md` Implementation)
- **Interactive Two-Way `CanvasGraph v1` Surface:** Implement the chartered visual node-and-wire builder ([`docs/workflow-canvas.md`](docs/workflow-canvas.md)) over real registered tools, `CerebroCortex-RS` procedures, and Fabrica `task_fanout` blocks — exportable as USB-portable skill TOMLs and Cerebro procedures, with bidirectional agent drawing (`canvas_draw` / `canvas_snapshot`).

### 3. ApexNET Tier 2b/3 — LoRa Radio & Digest Sync (`docs/apexnet.md` `P6`)
- **LoRa SX1262 Brainstem Driver (`P6`):** Extend `firmware/brainstem` beyond raw-HCI BLE Gossip (`Tier 2a`) to SX1262 LoRa (`Tier 3`) on Heltec V3 / LilyGo T3-S3 boards, carrying compact `Digest` (≤96 B) and `CourierManifest`/`CourierReceipt` frames across kilometer-scale links.
- **Radio Inbound Named-Session Routing & Auto-Drain:** Route addressed BLE/LoRa envelopes into named peer sessions and auto-drain queued `Courier` outbox items over `WifiLan` when LAN connectivity recovers without a full tier transition.

### 4. Fabrica Peer-Clone Code Mandalas (`docs/fabrica.md`)
- **Peer-Clone Code Mandalas (Deferred Trigger):** Enable `goal_create{mode:"code"}` with remote cells once the multi-node git worktree / bundle mirror contract is chartered.

### 5. Occipital Knowledge Hub — Periodic Digests & Freshness (`../Occipital-RS`)
- **Topic Digests & Stale-Entry Refresh:** Periodic *"what did I read about X"* digest synthesis (mirroring nightly dream digests) and content-hash staleness re-fetch/re-distill passes, plus `cerebro-infer` web-memory embedding alignment.

### 6. Sibling Ecosystem Tracks (Separate Repos — Lego-Piece Posture)
- **`Hadron-RS` Fat-Node Skill & Delegation Posture:** Keep `--hadron` (`APEXOS_HADRON=1`) targeted at fat `Pro`/`Titan` nodes (or single serialized runs); smaller `Nano`–`Standard` boards should delegate heavy multi-crate `cargo` collider verification to a `Pro`/`Titan` mesh peer via `agent_spawn{node}` (`mesh_capabilities`) so concurrent builds never saturate SBC CPU/RAM.
- **`ApexOS-Enterprise` Alignment:** Re-sync pinned `apexos-confine` / `apexos-ee-dispatch` path dependencies against post-makeover `ApexOS-RS` `main` (`.cargo/config.enterprise.toml.example`).
- **`ApexHub` & Colony-to-Colony (`C2C`):** Stage A read-only skill/procedure showcase hub; Stage B internet `C2C` strictly gated behind an X25519/Noise identity charter (LAN bearer tokens never cross WAN).
- **Hardware Field Matrix:** Validate `install.sh` on Radxa Rock 3C (`Micro`/`Standard` non-Pi SBC) once provisioned off SD storage.

---

## 🧹 Low-Priority Polish & Tech-Debt Backlog

- **Runtime MCP `notifications/tools/list_changed`:** Refresh `PluginSupervisor`'s `tool_registry` dynamically on id-less MCP notification frames without restarting `agentd`.
- **Streamed Partial Text on `UserCancel`:** Accumulate in-flight assistant text deltas into shared session state before task abort so `⊘ turn cancelled` preserves partial streamed paragraphs.
- **Per-Agent Policy Overrides:** Allow guest identities in `identities.toml` to carry tighter per-agent `[rules]` overrides on top of node `policy.toml`.
- **Native `ui-slint` Extras:** Dedicated live `Camera` viewfinder window and SDK guide `05`–`07` line-anchor refresh.
