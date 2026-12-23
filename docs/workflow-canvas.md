# Flagship Two-Way Workflow / Canvas Builder — Wire & File Charter (`U8`)

> **Status:** Architectural & Wire Contract (`CanvasGraph v1`, locked in Slice `U8` of [`docs/UI_REFRESH_AND_MAKEOVER_PLAN.md`](UI_REFRESH_AND_MAKEOVER_PLAN.md))
> **Scope:** Dual-surface visual workflow editor (`ui-slint` KMS-safe vector node graph + `web/` zero-build SVG/touch canvas), USB-portable `.canvas.toml` artifact format, `CerebroCortex-RS` procedural memory export/import, and bidirectional `canvas_*` Adaptive-UI Loop 6 co-authoring tools.

---

## 1. Design Stance

ApexOS treats visual workflows not as an external no-code SaaS silo, but as **inspectable, deterministic Rust state machines** co-authored by the human operator and the node's resident agent (`APEX`):

1. **Deterministic Rust Execution, Zero `eval`:** Every canvas compiles to a typed `CanvasGraph` DAG (with bounded `loop_until` back-edges) executed by an `agentd` workflow driver. Every tool or LLM step traverses the exact same `PolicyEngine` (`allow` / `ask` / `deny`), `apexos-confine::Beneath` (`openat2`), and 53-bit CSPRNG approval gates as interactive turns (`CHARTER.md` `D1`–`D3`).
2. **True Two-Way Co-Authoring (Loop 6 Extension):** When the human drags or wires blocks on screen, `APEX` sees the live graph via `canvas_read`; when `APEX` proposes or patches blocks via `canvas_patch`, the nodes materialize and wire up live on screen at 60fps — while respecting human ownership locks (`locked_by_human: true`).
3. **KMS-Safe & Zero-Build Dual Surface:**
   - **Native (`ui-slint`, `AppKind::Canvas`, slug `"canvas"`):** Pure Slint vector rectangles, ports, and cubic SVG path wires (`0` `drop-shadow-blur` FBOs so Pi 4/5 `linuxkms` V3D holds 60fps).
   - **Headless / Tablet (`web/lib/canvas.js`):** Zero-build vanilla-JS SVG + pointer-events pan/zoom stage served from `/var/lib/agentd/ui/lib/canvas.js`.
4. **Sneakernet & Colony Portable:** Workflows live as human-readable `<workspace>/workflows/<slug>.canvas.toml` files — git-diffable, directly copyable onto `APEX-*` USB exo-workspace sticks, shippable across Tier-4 Courier, and distillable into `CerebroCortex-RS` `MemoryType::Procedural` schemas (where fitness is re-earned per node embodiment, never blindly trusted).

---

## 2. Canonical Graph Schema (`CanvasGraph v1` / `.canvas.toml`)

Confined strictly under `<agent_workspace>/workflows/<slug>.canvas.toml` (`^[a-z0-9][a-z0-9_-]{0,62}\.canvas\.toml$`, symlinks refused via `Beneath`).

```toml
schema = "apexos.canvas.v1"
id = "nordic-substorm-alert-and-plate"
title = "Nordic Substorm Watch → ZTF Sky Plate → Screening Room"
author = "APEX"
created_at = "2026-12-23T22:30:00Z"

[budget]
max_steps = 24
max_wall_secs = 600
# Hard spend ceiling (`CHARTER.md` D15): workflow preflight calls free estimate hooks
# (`imaginarium_estimate` / token budget) and halts for human approval if exceeded.
max_estimated_usd = 0.00

[[nodes]]
id = "trig_wx"
kind = "trigger"
op = "cron"                         # manual | cron | sensor_alert | mesh_inbox | usb_plugged | astro_substorm
x = 0.08                            # normalized 0.0..1.0 stage coordinates (resolution-independent, UB-14!)
y = 0.24
locked_by_human = false
[nodes.params]
cron = "0 */15 * * * *"

[[nodes]]
id = "poll_nur"
kind = "mcp_tool"
op = "astro_space_weather"
x = 0.32
y = 0.24
[nodes.params]
station = "NUR"

[[nodes]]
id = "guard_aurora"
kind = "branch_guard"
op = "json_predicate"               # json_predicate | exit_zero | surprise_z_gte
x = 0.56
y = 0.24
[nodes.params]
pointer = "/data/kiosk_alert_recommended"
equals = true

[[nodes]]
id = "notify_deck"
kind = "prompt_turn"
op = "agent_turn"
x = 0.80
y = 0.24
[nodes.params]
persona = "tech-kid"
prompt_template = "Aurora substorm active over NUR ({{poll_nur.summary}}). Open `astro` UI and summarize L1 Bz + |dB/dt|."

[[edges]]
from = "trig_wx"
from_port = "fire"
to = "poll_nur"
to_port = "in"

[[edges]]
from = "poll_nur"
from_port = "ok"
to = "guard_aurora"
to_port = "in"

[[edges]]
from = "guard_aurora"
from_port = "true"
to = "notify_deck"
to_port = "in"
```

### Closed Node-Kind Vocabulary (`v1`)

| `kind` | Allowed `op`s | Ports (`out`) | Security & Policy Gate |
| :--- | :--- | :--- | :--- |
| `trigger` | `manual`, `cron`, `sensor_alert`, `mesh_inbox`, `usb_plugged`, `astro_substorm` | `fire` | Entry root only (`in_degree == 0`). |
| `mcp_tool` | Any registered tool in `ToolRegistry` | `ok`, `err` | Validated against `ToolSpec.input_schema`; gated by `PolicyEngine` (`ask` pauses node in `AwaitingApproval` with 53-bit nonce). |
| `prompt_turn` | `agent_turn` | `done`, `err` | Runs an isolated `SessionId` child turn with template bindings `{{node_id.field}}` (data-tagged, never raw shell). |
| `fabrica_mandala` | `ring`, `quad`, `hex` | `converged`, `orbit_stalled` | Launches a bounded Fabrica Mandala (`cells_budget <= 32`) with explicit `verify` command. |
| `council` | `deliberate` | `consensus`, `split` | Runs multi-agent `Council` synthesis (`rounds <= 4`). |
| `hadron_ring` | `linac`, `ps`, `sps`, `lhc` | `extracted`, `beam_dumped` | Requires `--hadron` + explicit human `"ask"` approval before beam injection (`D15`). |
| `branch_guard` | `json_predicate`, `surprise_z_gte`, `contains_text` | `true`, `false` | Pure deterministic Rust evaluator (zero regex backtracking / zero JS/shell eval). |
| `loop_until` | `bounded_retry` | `body`, `exit` | Explicit back-edge controller; `max_iters` hard-capped at `16`. |
| `human_gate` | `approve`, `screening_room_vote` | `approved`, `rejected` | Blocks workflow in `Parked` state until human approves in UI/PWA or Imaginarium Screening Room. |
| `courier_drop` | `usb_outbox`, `apexnet_gossip` | `queued`, `err` | Confined via `Beneath` spool (`H-15`) or `MAX_QUEUED_MESSAGE = 190` B radio check (`C-14`). |

---

## 3. Bidirectional `canvas_*` Wire Contract

Follows the Adaptive-UI Loop 6 pattern ([`docs/adaptive-ui.md`](adaptive-ui.md)): agent mutations are validated in Rust, respect human override latches, and cap live UI mutations per turn (`UI_TURN_MUTATION_CAP`).

### Agent Tools

1. `canvas_list()` $\rightarrow$ Lists `workflows/*.canvas.toml` in the caller's confined workspace.
2. `canvas_read(slug)` $\rightarrow$ Returns `{ schema, id, title, budget, nodes, edges, validation_errors, active_run }`.
3. `canvas_patch(slug, ops[])` $\rightarrow$ Applies atomic graph delta operations (`policy = "allow"` for draft edits; refuses mutating any node with `locked_by_human = true`):
   - `{ "op": "upsert_node", "node": { ... } }`
   - `{ "op": "remove_node", "id": "poll_nur" }`
   - `{ "op": "connect", "from": "a", "from_port": "ok", "to": "b", "to_port": "in" }`
   - `{ "op": "disconnect", "from": "a", "to": "b" }`
   - `{ "op": "set_budget", "max_steps": 16, "max_estimated_usd": 0.0 }`
   - `{ "op": "auto_layout" }` (deterministic Sugiyama layered `0.0..1.0` rank layout)
4. `canvas_validate(slug)` $\rightarrow$ Pure Rust static verifier checking:
   - Acyclicity (except edges owned by a `loop_until` node with `max_iters <= 16`),
   - All `mcp_tool` names exist in the node's live `ToolRegistry` (reporting missing optional siblings such as `--hadron` or `--imaginarium` honestly as `blocked_tools`),
   - Estimated spend ceiling (`max_estimated_usd`) via `$0` preflight estimation (`D15`).
5. `canvas_run(slug, trigger_payload?)` $\rightarrow$ `policy = "ask"` by default (`"allow"` only for `$0` read-only graphs explicitly marked `trusted = true` by an Owner via REST).
6. `canvas_export_procedure(slug)` / `canvas_import_procedure(memory_id, slug)`:
   - Serializes the validated `.canvas.toml` into `CerebroCortex-RS` via `store_procedure` with tags `["workflow-canvas", "canvas:v1", "slug:<slug>"]`.
   - Every completed or aborted `canvas_run` grades the linked procedure via `record_procedure_outcome(procedure_id, success, notes)`!
   - When replicated across peers via `mesh_procedure_send`, the receiving node strips sender salience/outcomes (`gotchas.md` Procedure Replication invariant) AND strips any `trusted = true` flag so imported workflows always require fresh local Owner review.

### Gateway REST & WebSocket Events

- `GET /api/canvas` / `GET /api/canvas/{slug}` (`user_gated` workspace-scoped read)
- `POST /api/canvas/{slug}` (`user_gated` save/patch from human UI; sets `locked_by_human` when pinned)
- `POST /api/canvas/{slug}/run` & `POST /api/canvas/runs/{run_id}/abort` (`admin_gated`)
- Additive `apexos-protocol` `Event` variants (reserved for the Canvas build arc; must pass `no_std + alloc` wire gate `D6`):
  - `Event::CanvasPatched { slug: String, rev: u64, author: String }`
  - `Event::CanvasNodeState { run_id: String, slug: String, node_id: String, state: String, detail: String }`

---

## 4. Non-Negotiable Security & Performance Invariants

- **Normalized `0.0..=1.0` Coordinates (`UB-14`):** Node positions `(x, y)` are stored normalized (`0.0..=1.0` over a virtual `1600×1000` stage) so workflows authored on a `1920×1080` desktop render cleanly on an `800×480` 7" Pi kiosk and a `390×844` phone screen.
- **No Privilege Escalation via `.canvas.toml`:** `.canvas.toml` NEVER carries `policy_mode = "yolo"`, raw shell hooks, or environment overrides. A USB-imported or peer-shared workflow executes strictly under the local node's `/etc/agentd/policy.toml` and caller `AuthRole`.
- **Zero FBO Blur on KMS:** Active-node glow in `ui-slint` uses 2px high-contrast Cyber-Aurum border rings (`Palette.primary` / `Palette.success`), never animated `drop-shadow-blur` (`UB-06a`).
