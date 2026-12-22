# BACKLOG.md — ApexOS-RS Active Roadmap & Outstanding Work

> **Historical Ledger:** Shipped June–August 2026 mk1, Fabrica, and ApexNET wave narratives are preserved verbatim in [`docs/archive/2026-08-03-BACKLOG-HISTORY.md`](docs/archive/2026-08-03-BACKLOG-HISTORY.md).  
> **December 2026 Audit & Makeover Ledger:** [`docs/MAKEOVER_AND_REVIEW_PLAN.md`](docs/MAKEOVER_AND_REVIEW_PLAN.md) & [`docs/reviews/2026-12-21-FULL-REVIEW.md`](docs/reviews/2026-12-21-FULL-REVIEW.md) — **all 82/82 adversarial audit findings (`C-01..C-18`, `H-01..H-26`, `M-01..M-24`, `L-01..L-14`) closed and verified across PRs `#405`–`#414` + `CerebroCortex-RS#50`.**

---

## ✅ Recently Shipped — December 2026 Gemini-Era Makeover (`S1-pre`, `S0`–`S3`)

- **Unbundled `../CerebroCortex-RS` Cognitive Substrate (`PR #406`, `CerebroCortex-RS#50`):** Removed the ~15k-LOC embedded `cerebro/` copy; wired standalone `CerebroCortex-RS` (`67` MCP tools, Micro-JEPA latent predictors, Layer-5 apical bursts, 8-phase Dream consolidation, Lucida `:8765` observatory) into `install.sh` with `--no-default-features` + explicit `CEREBRO_EMBED_MODEL=""` on 512 MB `Nano` boards (`D4`, `D5`).
- **First-Class Native Google Gemini `v1beta` + `ApexRouter` `:8888` (`PR #410`):** Native Gemini `v1beta` SSE (`thought` vs `TextDelta` separation, `gemini_v1:` `thoughtSignature` preservation, `thinkingConfig`, schema sanitizer), first-class `"apexrouter"` (`http://127.0.0.1:8888/v1`), sorted `tools` across all providers for byte-stable token-0 prompt prefix caching, and unified multi-provider token/cache accounting (`usage.rs`).
- **Gateway, Sandbox, Tool-Worker & Courier Hardening (`PR #407`, `PR #408`, `PR #413`):** `<id>.agent` session sidecars, WebSocket `Origin == Host` CSWSH guard, per-agent Guest HTTP workspace confinement, 53-bit CSPRNG approval nonces, `.git` write/filter-driver guards, `Beneath` (`openat2`) courier spooling, per-worker `0750 <worker>:agentd` UNIX socket dirs + `SO_PEERCRED`, root-owned `/var/lib/apexos-self-update` watchdog state, and recursive `PKNAME` + btrfs-aware `usb-prep` disk guards.
- **Session Lifecycle, Bus Command Lane & ApexNET Radio Hardening (`PR #409`, `PR #411`):** Cold `.jsonl.gz` inflate-on-resume, `Bus::subscribe_commands()` for `goal`/`worker` drivers, `"visibility": "private"` on internal journals/councils/mandalas, single `replay.accept()` + domain-separated `blake3::derive_key` brainstem provisioning + `223 B` HCI extended-advertising cap (`esp` Xtensa verified).
- **Slint Shell, Pi V3D Stability & Headless `web/` PWA Cockpit (`PR #412`):** Moved `ui-slint` snapshot port off `:8788` (Callosum) to `127.0.0.1:8789` (`D17`), capped tool-card/model buffers + gated `jarvis-pulse`/`FaceGl` to eliminate Pi V3D `femtovg` CMA crashes, migrated Slint `SessionId` to 64-bit-safe strings, added `GET /api/cerebro` Lucida token isolation, and upgraded `web/` with reconnect `resume_session`, single-use download tickets, **Sessions Drawer**, and Owner-gated **Node Settings Sheet**.
- **Charter, CI & Interactive Colony Observatory (`PR #405`, `PR #414`):** Added [`GEMINI.md`](GEMINI.md), [`docs/CHARTER.md`](docs/CHARTER.md) (`D1–D18`), offline GitHub Actions CI, Apache-2.0 `default-members` isolation (`D8`), flagship `README.md`, and the zero-dep GitHub Pages showcase (`https://buckster123.github.io/ApexOS-RS/`).

---

## 🎯 Active Next-Arc Priorities

### 1. ApexNET Tier 2b/3 — LoRa Radio & Digest Sync (`docs/apexnet.md` `P6`)
- **LoRa SX1262 Brainstem Driver (`P6`):** Extend `firmware/brainstem` beyond raw-HCI BLE Gossip (`Tier 2a`) to SX1262 LoRa (`Tier 3`) on Heltec V3 / LilyGo T3-S3 boards, carrying compact `Digest` (≤96 B) and `CourierManifest`/`CourierReceipt` frames across kilometer-scale links.
- **Radio Inbound Named-Session Routing & Auto-Drain:** Route addressed BLE/LoRa envelopes into named peer sessions and auto-drain queued `Courier` outbox items over `WifiLan` when LAN connectivity recovers without a full tier transition.

### 2. Fabrica & Approvals UX Follow-Ons (`docs/fabrica.md`)
- **Queryable Pending Approvals (`GET /api/approvals/pending`):** Expose `SupervisorCmd::QueryApprovals` so native `ui-slint` and `web/` seed the Work Board / chat with already-pending tool approvals on mid-turn reconnects instead of waiting for the next event delta.
- **Mandala Per-Cell Controls (`ui-slint` & `web/`):** Add inline revive / cancel action buttons on individual cells in `MandalaView` (wiring to existing `send_to_agent` / `worker_cancel` endpoints).
- **Peer-Clone Code Mandalas (Deferred Trigger):** Enable `goal_create{mode:"code"}` with remote cells once the multi-node git worktree / bundle mirror contract is chartered.

### 3. Workflow / Canvas Builder (In-Repo Flagship Feature)
- **Two-Way Skill & Procedure Canvas:** Visual node graph over real registered tools, `CerebroCortex-RS` procedures, and Fabrica `task_fanout` blocks — exportable as USB-portable skill TOMLs and Cerebro procedures, with bidirectional agent drawing (following the `sketch_draw` idiom). Charter block model first in `docs/design.md`.

### 4. Desktop Media & Studio Ergonomics (`docs/imagine-studio.md`)
- **Client-Side Desktop Audio & General Workspace Media Player:** Play `/api/sonus/stream` and workspace `.mp4`/`.wav` assets client-side inside `ui-slint` on desktop nodes (matching browser TTS and bypassing system-user PipeWire isolation), and rename the native `"Imagine"` app surface to `"Imaginarium"`.
- **Follow-Along Studio Reveal & `imagine_save`:** Optional latch-aware auto-reveal when the agent kicks off media jobs, plus a workspace-pull helper for daemon-owned Imaginarium library assets.
- **System-Wide Headless Blender Provisioning for `imaginarium.service`:** `imaginarium_craft_blender` already wraps Blender natively (no extra Blender MCP needed), but `imaginarium.service` runs with `ProtectHome=yes` as `User=imaginarium`, so user-installed `~/.../blender` binaries are invisible to `:8791`. Add an optional `--blender` / `/opt/blender` -> `/usr/local/bin/blender` symlink check in `install.sh` so sandboxed `imaginarium.service` discovers Blender out of the box on GPU/workstation nodes.

### 5. Occipital Knowledge Hub — Periodic Digests & Freshness (`../Occipital-RS`)
- **Topic Digests & Stale-Entry Refresh:** Periodic *"what did I read about X"* digest synthesis (mirroring nightly dream digests) and content-hash staleness re-fetch/re-distill passes.

### 6. Sibling Ecosystem Tracks (Separate Repos — Lego-Piece Posture)
- **`ApexOS-Enterprise` Alignment:** Re-sync pinned `apexos-confine` / `apexos-ee-dispatch` path dependencies against post-makeover `ApexOS-RS` `main` (`.cargo/config.enterprise.toml.example`).
- **`ApexHub` & Colony-to-Colony (`C2C`):** Stage A read-only skill/procedure showcase hub; Stage B internet `C2C` strictly gated behind an X25519/Noise identity charter (LAN bearer tokens never cross WAN).
- **Hardware Field Matrix:** Validate `install.sh` on Radxa Rock 3C (`Micro`/`Standard` non-Pi SBC) once provisioned off SD storage.

---

## 🧹 Low-Priority Polish & Tech-Debt Backlog

- **Runtime MCP `notifications/tools/list_changed`:** Refresh `PluginSupervisor`'s `tool_registry` dynamically on id-less MCP notification frames without restarting `agentd`.
- **Streamed Partial Text on `UserCancel`:** Accumulate in-flight assistant text deltas into shared session state before task abort so `⊘ turn cancelled` preserves partial streamed paragraphs.
- **Per-Agent Policy Overrides:** Allow guest identities in `identities.toml` to carry tighter per-agent `[rules]` overrides on top of node `policy.toml`.
- **Native `ui-slint` Extras:** Full ANSI/VTE grid terminal (for curses TUI apps), ambient idle screensaver mode for `FaceView`, live `Camera` viewfinder window, `MeshMemoryShared` toast, and SDK guide `05`–`07` line-anchor refresh.
