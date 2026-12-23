use apexos_confine::{confine_beneath, Access, Beneath, Denied};
use serde_json::{json, Value};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

// ─── Tool list ───────────────────────────────────────────────────────────────

pub fn list() -> Value {
    json!([
        {
            "name": "run_command",
            "description": "Execute a shell command. A best-effort denylist rejects the most obvious destructive operations, but it is heuristic and bypassable — the real guard is the approval gate (run_command is policy 'ask').",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "cmd": { "type": "string", "description": "Command to run (passed to /bin/sh -c)" },
                    "cwd": { "type": "string", "description": "Working directory (optional)" },
                    "env": { "type": "object", "description": "Extra environment variables (optional)", "additionalProperties": { "type": "string" } },
                    "timeout_secs": { "type": "integer", "description": "Timeout in seconds (default 30, max 300)" }
                },
                "required": ["cmd"]
            }
        },
        {
            "name": "read_file",
            "description": "Read a file from the filesystem.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "max_bytes": { "type": "integer", "description": "Maximum bytes to read (default 1MB)" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "write_file",
            "description": "Write or append to a file.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "content": { "type": "string" },
                    "append": { "type": "boolean", "description": "Append instead of overwrite (default false)" }
                },
                "required": ["path", "content"]
            }
        },
        {
            "name": "list_dir",
            "description": "List directory contents.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "recursive": { "type": "boolean", "description": "Recurse into subdirectories (max 3 levels)" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "create_dir",
            "description": "Create a directory (and parents).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "delete_path",
            "description": "Delete a file or directory.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "recursive": { "type": "boolean", "description": "Required true to delete a directory" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "notes_list",
            "description": "List the user's notes (markdown files in the shared notebook). Returns each note's name and size.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "notes_read",
            "description": "Read one of the user's notes from the shared notebook by name.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Note name, e.g. 'groceries' or 'groceries.md'" }
                },
                "required": ["name"]
            }
        },
        {
            "name": "notes_append",
            "description": "Append a line of text to one of the user's notes in the shared notebook, creating the note if it doesn't exist. Use this to leave the user a note.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "Note name, e.g. 'ideas' or 'ideas.md'" },
                    "text": { "type": "string", "description": "Text to append (a trailing newline is added)" }
                },
                "required": ["name", "text"]
            }
        },
        {
            "name": "sketch_snapshot",
            "description": "Get the path to the latest drawing from the user's Sketchpad (a PNG under the workspace). Use this when the user says they drew something or asks you to look at their sketch, then view/describe the returned image path.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "sketch_draw",
            "description": "Draw on the Sketchpad canvas — your hand on this device's screen. Use it to sketch, diagram, or doodle for the user, or to add to what they've drawn. Coordinates are normalized 0.0-1.0 with the origin at the TOP-LEFT (x increases right, y increases down), so they scale to any canvas size. Provide `strokes`, drawn in order: each stroke is EITHER a freehand path (`points`: a list of [x,y] pairs) OR a primitive (`shape`: \"line\"|\"rect\"|\"ellipse\", with `from` and `to` corner points). Optional per-stroke `color` (\"#rrggbb\", default off-white) and `width` (px, default 3). Set `clear: true` to wipe the canvas first. The drawing appears live on the canvas; call sketch_snapshot afterwards to SEE the composited result. Works on the Slint UI (kiosk/desktop); a no-op (not an error) on a headless node.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "clear":   { "type": "boolean", "description": "Wipe the canvas before drawing (default false)" },
                    "strokes": {
                        "type": "array",
                        "description": "Strokes to draw, in order. Each needs either `points` or `shape`+`from`+`to`.",
                        "items": {
                            "type": "object",
                            "properties": {
                                "points": { "type": "array", "description": "Freehand path: list of [x,y] pairs, each 0.0-1.0", "items": { "type": "array", "items": { "type": "number" } } },
                                "shape":  { "type": "string", "description": "Primitive: line|rect|ellipse (use with from/to instead of points)" },
                                "from":   { "type": "array", "description": "[x,y] start (line) or a corner (rect/ellipse), 0.0-1.0", "items": { "type": "number" } },
                                "to":     { "type": "array", "description": "[x,y] end (line) or the opposite corner (rect/ellipse), 0.0-1.0", "items": { "type": "number" } },
                                "color":  { "type": "string", "description": "Stroke colour #rrggbb (default #e6e6eb)" },
                                "width":  { "type": "number", "description": "Stroke width in px (default 3)" }
                            }
                        }
                    }
                },
                "required": ["strokes"]
            }
        },
        {
            "name": "screenshot_mirror",
            "description": "Capture and SEE your own live screen — the ApexOS-RS UI as it is rendered right now. Use this to look in the mirror: inspect the current interface, verify a UI change you just made, or check what the user is looking at. Returns the screenshot inline so you see it directly. Only works on a node with a display (kiosk or desktop); returns a note when headless.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ui_open",
            "description": format!("Open (or reveal) an app window on this device's ApexOS shell — your hands on your own interface. Stage the workspace to match the moment: show the thing being discussed instead of describing where it is (open `sensor` during an air-quality question, `explorer` when handing files over, `board` when a goal kicks off). Apps: {}. Etiquette (the human always wins): if the user closed a window you opened, re-opening it is suppressed for the rest of the session — ui_query's `latched` list shows this; treat it as feedback to learn from, not an obstacle. Adapt at task boundaries, quietly — an interface set correctly when the user looks up, not one that churns mid-sentence (at most ~4 staging mutations apply per turn). Works on the Slint UI (kiosk/desktop); a no-op (not an error) on a headless node.", UI_APPS.join(", ")),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "app":  { "type": "string", "description": "App to open — one of the catalog slugs, e.g. 'sensor', 'terminal', 'event-log'" },
                    "hint": { "type": "string", "description": "Optional free-text hint for what to show inside the app (reserved — app-specific, may be ignored)" }
                },
                "required": ["app"]
            }
        },
        {
            "name": "ui_close",
            "description": "Close an app window on the shell — tidy the stage when a task wraps (typically a window you opened). A no-op if it isn't open. Same app catalog as ui_open.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "app": { "type": "string", "description": "App to close — one of the ui_open catalog slugs" }
                },
                "required": ["app"]
            }
        },
        {
            "name": "ui_focus",
            "description": "Raise and focus an app window that is already open (un-minimizes it) — bring the relevant thing to the front. A no-op if it isn't open; use ui_open to open-or-reveal instead. Same app catalog as ui_open.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "app": { "type": "string", "description": "App to focus — one of the ui_open catalog slugs" }
                },
                "required": ["app"]
            }
        },
        {
            "name": "ui_query",
            "description": "SEE the shell's current structure — the adaptive-UI eyes. Returns JSON: shell_mode (desktop|focus), persona, windows (app, title, minimized, maximized, focused), agent_opened (windows you created), latched (apps the user closed after you opened them — do NOT re-open these this session), turn_mutations vs mutation_cap (at most ~4 staging mutations apply per turn — beyond that they drop silently until your next turn), reflexes (installed ui_reflex rules + per-rule fire counts), and the valid apps catalog. Use it before staging (what's already up?) and after (did it land, or was I overruled?). For pixels use screenshot_mirror. Only meaningful on a node with a display; returns a note when headless.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "ui_arrange",
            "description": format!("Stage the desktop into a preset topology — one verb instead of a window-by-window shuffle. Layouts: `focus` (ONE window near-fullscreen, every other window minimizes — reversible from the taskbar), `split` (equal side-by-side columns), `main-side` (first app large on the left ~62%, the rest stacked in a right column), `grid` (uniform cells). `apps` lists the participants IN PRIORITY ORDER (first = the main slot) — windows not yet open are opened for you (latched apps sit out, see ui_open), capped at 6; omit `apps` to arrange the currently visible windows topmost-first. Desktop shell mode only — in focus shell mode this is a structural no-op (check ui_query's shell_mode). Same etiquette as ui_open: stage at task boundaries, an interface set correctly when the user looks up. Apps: {}.", UI_APPS.join(", ")),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "layout": { "type": "string", "description": "Preset topology: focus | split | main-side | grid" },
                    "apps":   { "type": "array", "items": { "type": "string" }, "description": "Participating apps in priority order (first = main). Omit to arrange the currently visible windows." }
                },
                "required": ["layout"]
            }
        },
        {
            "name": "ui_theme",
            "description": "Switch the shell's persona skin — theme, chrome, wallpaper, AND your interaction voice change together (the persona style layer), persisted exactly like a pick from the persona picker. Personas: apex (terse, technical), mom (Simple — big text, warm), ubuntu-dad (Ubuntu), windows-dad (Classic Windows), tech-kid (HUD — telemetry-rich; boots the focus-face shell), aurum (gold Cerebro dashboard). Etiquette: do NOT theme unprompted — offer first (\"want me to switch you to the simple face?\"); the user's conversational yes is the confirmation, and a skin flip is one tap to revert.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "persona": { "type": "string", "description": "Persona slug: apex | mom | ubuntu-dad | windows-dad | tech-kid | aurum" }
                },
                "required": ["persona"]
            }
        },
        {
            "name": "ui_reflex",
            "description": format!("Install a REFLEX — an event→action rule the shell executes by itself, below inference: zero tokens, zero latency, fires even at 3am with no turn running. When a recurring ambient event should always stage the same window, install a reflex once instead of spending turns on it (tokens are for judgment, not for opening windows) — the canonical: sensor_alert → open sensor, so a persistence-filtered alert stages the Sensors window before your own turn even starts. Triggers: {}. Actions: open | focus | close, on one app (same catalog as ui_open). Rails: one reflex per (trigger, app) — reinstalling updates it; at most {} total; a fired reflex cools down 30s so bursts don't strobe; the human-wins latch applies (a latched app's reflex stays silent — the overrule stands). `remove: true` uninstalls the (trigger, app) rule. The live table + per-reflex fire counts ride ui_query's `reflexes` — check it to see what's installed and what's actually firing; prune what stops earning its fires. Installing counts as a staging mutation (the ~4/turn rail); the FIRING never does. Deposit a `ui-adaptation` memory for WHY you installed one — a reflex is a learned preference.", UI_REFLEX_TRIGGERS.join(", "), UI_REFLEX_MAX),
            "inputSchema": {
                "type": "object",
                "properties": {
                    "on":     { "type": "string", "description": "Trigger event: sensor_alert | wake_triggered | mesh_message | mesh_node_status | goal_state_changed | council_started | evolution_proposed | error" },
                    "do":     { "type": "string", "description": "Action: open | focus | close (required unless remove)" },
                    "app":    { "type": "string", "description": "Target app — one of the ui_open catalog slugs" },
                    "remove": { "type": "boolean", "description": "true = uninstall the (on, app) reflex instead of installing" }
                },
                "required": ["on", "app"]
            }
        },
        {
            "name": "camera_capture",
            "description": "SEE the physical world through this device's camera — take a photo and look at it. Use this when the user asks what you see, to look at something they're holding up, check the room, or read a label/screen in front of the camera. Auto-detects the camera backend (Raspberry Pi CSI camera via rpicam/libcamera, or a USB/laptop webcam via V4L2), captures one frame, and returns it inline so you see it directly. Returns a note (not an error) when no camera is attached.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "device": { "type": "string", "description": "Optional V4L2 device path to force, e.g. '/dev/video0'. Omit to auto-detect (Pi CSI camera first, then the first USB/webcam node)." }
                }
            }
        },
        {
            "name": "http_fetch",
            "description": "Make an HTTP request (SSRF-guarded). When enterprise connectors are active (AGENTD_EE_CONNECTORS=1 or AGENTD_HTTP_FETCH_MODE=deny|allowlist), raw fetches are denied or host-allowlisted — prefer openapi_call / connector tools for SaaS APIs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "url": { "type": "string" },
                    "method": { "type": "string", "description": "HTTP method (default GET)" },
                    "headers": { "type": "object", "additionalProperties": { "type": "string" } },
                    "body": { "type": "string" }
                },
                "required": ["url"]
            }
        },
        {
            "name": "cpu_temp",
            "description": "Read CPU temperature from thermal sensors.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "disk_usage",
            "description": "Report disk usage for mounted filesystems.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Filter to filesystem containing this path (optional)" }
                }
            }
        },
        {
            "name": "memory_info",
            "description": "Report system memory usage from /proc/meminfo.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "uptime",
            "description": "Report system uptime and load averages.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "notify",
            "description": "Send a notification across all available surfaces: JSONL log (always), notify-send toast (best-effort), TTS via espeak-ng or piper (if PIPER_MODEL env set), ntfy.sh push (if NTFY_TOPIC env set), Telegram (if TELEGRAM_BOT_TOKEN + TELEGRAM_CHAT_ID env set).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "message": { "type": "string", "description": "Notification body — spoken aloud if TTS is available" },
                    "title":   { "type": "string", "description": "Title for toast and push surfaces (default: ApexOS)" },
                    "tts":     { "type": "boolean", "description": "Enable TTS (default true)" }
                },
                "required": ["message"]
            }
        },
        {
            "name": "audio_analyze",
            "description": "Analyze an audio file: duration, LUFS loudness, peak dB, RMS, silence at start/end, clipping, DC offset. Uses ffprobe + ffmpeg. No modification — read-only.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Absolute path to audio file (.mp3, .wav, .flac, etc.)" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "audio_trim_silence",
            "description": "Remove silence from the start and/or end of an audio file using ffmpeg silenceremove filter.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":              { "type": "string", "description": "Input audio file path" },
                    "output_path":       { "type": "string", "description": "Output file path" },
                    "start":             { "type": "boolean", "description": "Trim silence from start (default true)" },
                    "end":               { "type": "boolean", "description": "Trim silence from end (default true)" },
                    "threshold_db":      { "type": "number", "description": "Silence threshold in dB (default -50)" },
                    "min_silence_ms":    { "type": "integer", "description": "Minimum silence duration to remove in ms (default 500)" }
                },
                "required": ["path", "output_path"]
            }
        },
        {
            "name": "audio_normalize",
            "description": "Normalize audio loudness to a target LUFS using two-pass ffmpeg loudnorm. Accurate integrated loudness correction.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":         { "type": "string", "description": "Input audio file path" },
                    "output_path":  { "type": "string", "description": "Output file path" },
                    "target_lufs":  { "type": "number", "description": "Target integrated loudness in LUFS (default -14)" },
                    "true_peak":    { "type": "number", "description": "Max true peak in dBTP (default -2.0)" }
                },
                "required": ["path", "output_path"]
            }
        },
        {
            "name": "audio_peak_limit",
            "description": "Apply a true-peak limiter to prevent clipping. Uses ffmpeg alimiter filter.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":         { "type": "string", "description": "Input audio file path" },
                    "output_path":  { "type": "string", "description": "Output file path" },
                    "limit_db":     { "type": "number", "description": "Peak limit in dB (default -1.0)" }
                },
                "required": ["path", "output_path"]
            }
        },
        {
            "name": "audio_trim",
            "description": "Trim an audio file to a specific time range using ffmpeg stream copy (fast, no re-encode).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":         { "type": "string", "description": "Input audio file path" },
                    "output_path":  { "type": "string", "description": "Output file path" },
                    "start_s":      { "type": "number", "description": "Start time in seconds (default 0)" },
                    "end_s":        { "type": "number", "description": "End time in seconds (required)" }
                },
                "required": ["path", "output_path", "end_s"]
            }
        },
        {
            "name": "audio_clean",
            "description": "One-shot composite audio fix: analyzes then applies trim_silence, normalize, and/or peak_limit as needed. Ideal post-processing after downloading a Sonus track.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":                  { "type": "string", "description": "Input audio file path" },
                    "output_path":           { "type": "string", "description": "Output file path (default: <name>_clean.<ext>)" },
                    "target_lufs":           { "type": "number", "description": "Target integrated loudness (default -14)" },
                    "silence_threshold_db":  { "type": "number", "description": "Silence detection threshold (default -50)" }
                },
                "required": ["path"]
            }
        },
        {
            "name": "gpio_info",
            "description": "Report GPIO hardware info: Pi model, chip path (gpiochip4 on Pi 5, gpiochip0 on Pi 3/4), sysfs base, reserved pins, and availability of gpioget/gpioset tools.",
            "inputSchema": { "type": "object", "properties": {} }
        },
        {
            "name": "gpio_read",
            "description": "Read a GPIO pin state (0=low, 1=high). Pi GPIO is 3.3V logic. Uses gpioget from libgpiod. Refuses reserved pins (I2C: 2,3; HAT EEPROM: 27,28).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "gpio": { "type": "integer", "description": "BCM GPIO number (0-27)" }
                },
                "required": ["gpio"]
            }
        },
        {
            "name": "gpio_write",
            "description": "Set a GPIO pin high (1) or low (0). SAFETY: Pi GPIO is 3.3V, max 16mA per pin, 50mA total. Never connect 5V signals. Use resistors for LEDs (330Ω min). Refuses reserved pins.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "gpio":  { "type": "integer", "description": "BCM GPIO number (0-27)" },
                    "value": { "type": "integer", "description": "0 (low) or 1 (high)" }
                },
                "required": ["gpio", "value"]
            }
        },
        {
            "name": "gpio_pulse",
            "description": "Pulse a GPIO pin high for a specified duration then return low. Useful for buzzers, relay triggers, LED blinks. SAFETY: same 3.3V/16mA limits as gpio_write.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "gpio":        { "type": "integer", "description": "BCM GPIO number" },
                    "duration_ms": { "type": "integer", "description": "Pulse duration in milliseconds (default 100)" }
                },
                "required": ["gpio"]
            }
        },
        {
            "name": "gpio_pwm",
            "description": "Set hardware PWM on a PWM-capable GPIO (12, 13, 18, or 19). Requires dtoverlay=pwm-2chan in /boot/firmware/config.txt. Uses sysfs /sys/class/pwm/.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "gpio":      { "type": "integer", "description": "BCM GPIO number — must be 12, 13, 18, or 19" },
                    "duty_pct":  { "type": "number",  "description": "Duty cycle 0.0–100.0 percent" },
                    "freq_hz":   { "type": "number",  "description": "PWM frequency in Hz (default 1000)" }
                },
                "required": ["gpio", "duty_pct"]
            }
        },
        {
            "name": "gpio_servo",
            "description": "Set a servo position by angle. Outputs 50Hz PWM with 1ms–2ms pulse width for 0°–180°. GPIO must be PWM-capable (12, 13, 18, 19). Servo signal is 3.3V-compatible but servo POWER must come from an external 5V supply, not Pi GPIO pins.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "gpio":      { "type": "integer", "description": "BCM GPIO number (12, 13, 18, or 19)" },
                    "angle_deg": { "type": "number",  "description": "Servo angle 0–180 degrees" }
                },
                "required": ["gpio", "angle_deg"]
            }
        },
        {
            "name": "display_face",
            "description": "Set the expression on APEX's on-screen face — your face on this device's display. Emote with it while you talk: it carries tone the text can't. Expressions: neutral, happy, curious, amused, confused, sad, surprised, wink, skeptical, proud, love, focused (the activity states idle/thinking/speaking/listening/alert/sleeping are set for you automatically — you rarely need them). The expression lingers until your next reply, so set it to match your mood. Works on the Slint UI (kiosk/desktop) and the original GC9A01A round-TFT if present; a no-op (not an error) on a headless node.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "state":     { "type": "string", "description": "Expression: neutral|happy|curious|amused|confused|sad|surprised|wink|skeptical|proud|love|focused (or an activity state idle|thinking|speaking|listening|alert|sleeping)" },
                    "gaze":      { "type": "string", "description": "Optional eye direction: center|left|right|up|down (default center)" },
                    "intensity": { "type": "number", "description": "Optional 0.0–1.0, how strong the expression reads (default 0.7)" },
                    "text":      { "type": "string", "description": "Optional short caption shown under the face (≤20 chars)" }
                },
                "required": ["state"]
            }
        },
        {
            "name": "git_status",
            "description": "Show a git working-tree summary (branch + changed/staged/untracked files, short format). `path` is the repo directory (default: your workspace). Confined to the workspace + AGENTD_GIT_ROOTS.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string", "description": "Repo directory (default: workspace)" } }
            }
        },
        {
            "name": "git_diff",
            "description": "Show changes as a stat summary + patch. `staged: true` diffs the index instead of the working tree. Output is length-capped.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":   { "type": "string", "description": "Repo directory (default: workspace)" },
                    "staged": { "type": "boolean", "description": "Diff staged (index) changes instead of working tree (default false)" }
                }
            }
        },
        {
            "name": "git_log",
            "description": "Recent commits, one line each (with refs).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Repo directory (default: workspace)" },
                    "n":    { "type": "integer", "description": "How many commits (default 10, max 200)" }
                }
            }
        },
        {
            "name": "git_branch",
            "description": "With `name`: create a branch. Without: list all branches.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Repo directory (default: workspace)" },
                    "name": { "type": "string", "description": "New branch name (omit to list)" }
                }
            }
        },
        {
            "name": "git_init",
            "description": "Initialize a git repository in `path` (default: your workspace) so it can be version-controlled.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string", "description": "Directory to init (default: workspace)" } }
            }
        },
        {
            "name": "git_commit",
            "description": "Stage and commit. `paths` stages just those files; omit to stage all changes. Committer is your agent identity. (Allowed inside the workspace; for a repo outside it — added via AGENTD_GIT_ROOTS — the edits themselves still go through gated tools.)",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":    { "type": "string", "description": "Repo directory (default: workspace)" },
                    "message": { "type": "string", "description": "Commit message" },
                    "paths":   { "type": "array", "items": { "type": "string" }, "description": "Files to stage (default: all changes)" }
                },
                "required": ["message"]
            }
        },
        {
            "name": "git_push",
            "description": "Push to a remote (default origin). Publishes externally — approval-gated.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":   { "type": "string", "description": "Repo directory (default: workspace)" },
                    "remote": { "type": "string", "description": "Remote name (default origin)" },
                    "branch": { "type": "string", "description": "Branch to push (default: current)" }
                }
            }
        },
        {
            "name": "git_checkout",
            "description": "Switch to a branch / commit / restore a path. Rewrites the working tree — approval-gated.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Repo directory (default: workspace)" },
                    "ref":  { "type": "string", "description": "Branch, commit, or path to check out" }
                },
                "required": ["ref"]
            }
        },
        {
            "name": "git_reset",
            "description": "Reset HEAD to `ref` (default HEAD). `hard: true` also discards working-tree changes (destructive) — approval-gated.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "Repo directory (default: workspace)" },
                    "ref":  { "type": "string", "description": "Target ref (default HEAD)" },
                    "hard": { "type": "boolean", "description": "Discard working-tree changes (default false)" }
                }
            }
        },
        {
            "name": "git_merge",
            "description": "Merge `branch` into the current branch (no-edit). May rewrite the tree / conflict — approval-gated.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path":   { "type": "string", "description": "Repo directory (default: workspace)" },
                    "branch": { "type": "string", "description": "Branch to merge in" }
                },
                "required": ["branch"]
            }
        },
        {
            "name": "git_worktree",
            "description": "Manage git WORKTREES — parallel checkouts of one repo, so several workers can edit code at once without colliding (the Fabrica cell pattern: a branching cell works on its own address-named branch, e.g. apex/w/0.1.2, in its own worktree). `add` creates a worktree for `branch` — the branch is created if missing, forked from the repo's HEAD — at `worktree` (default: code/.worktrees/<branch with '/'→'-'> in your workspace); work ONLY inside the returned worktree dir and commit on your branch there. `list` shows all worktrees; `remove` detaches a worktree dir (refuses if it has uncommitted changes — commit first; branches and commits always survive in the repo); `prune` cleans stale worktree bookkeeping. Worktree dirs are workspace-confined.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action":   { "type": "string", "enum": ["add", "list", "remove", "prune"], "description": "What to do (default list)" },
                    "path":     { "type": "string", "description": "Repo directory (default: workspace)" },
                    "branch":   { "type": "string", "description": "Branch for add — created if missing (e.g. apex/w/0.1.2)" },
                    "worktree": { "type": "string", "description": "Worktree directory: the target for add (default code/.worktrees/<branch>), the dir to detach for remove. Workspace-confined." }
                }
            }
        },
        {
            "name": "eject_media",
            "description": "Safely eject (unmount) a removable exo-workspace USB stick by its label, so the user can physically pull it out without corrupting it. Offer this when a task that used the stick is finished and the user is done with it — e.g. 'want me to eject it now that I've saved the report?'. The label is the APEX-… folder name under media/ (it's listed in your embodiment block, or run list_dir(\"media\")). Flushes pending writes and unmounts; the stick stays safe to re-plug. Only acts on APEX-* exo-workspace sticks — never a system disk.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "label": { "type": "string", "description": "The stick's exo-workspace label, e.g. 'APEX-config' — the folder name under media/" }
                },
                "required": ["label"]
            }
        }
    ])
}

/// Finding 11 worker split. fs = empty netns, no `/dev`. net = host net, no
/// `/dev`. dev = empty netns + `/dev` (camera/gpio), no `run_command`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolClass {
    Fs,
    Net,
    Dev,
}

/// Tools that need a real network (or loopback HTTP to the UI).
pub const NET_TOOLS: &[&str] = &["http_fetch", "screenshot_mirror", "ui_query", "notify"];

/// Tools that need camera / GPIO device nodes.
pub const DEV_TOOLS: &[&str] = &[
    "camera_capture",
    "gpio_info",
    "gpio_read",
    "gpio_write",
    "gpio_pulse",
    "gpio_pwm",
    "gpio_servo",
];

pub fn tool_class(name: &str) -> ToolClass {
    if NET_TOOLS.contains(&name) {
        ToolClass::Net
    } else if DEV_TOOLS.contains(&name) {
        ToolClass::Dev
    } else {
        ToolClass::Fs
    }
}

/// Parse `--class` / `APEXOS_TOOLS_CLASS`. `Ok(None)` = advertise every tool
/// (compat: a node that has not grown the net/dev plugins yet).
pub fn parse_class(s: &str) -> Result<Option<ToolClass>, String> {
    match s.trim().to_ascii_lowercase().as_str() {
        "" | "all" => Ok(None),
        "fs" | "shell" | "tools" => Ok(Some(ToolClass::Fs)),
        "net" | "network" => Ok(Some(ToolClass::Net)),
        "dev" | "device" | "devices" => Ok(Some(ToolClass::Dev)),
        other => Err(format!(
            "unknown tools class '{other}' (want fs, net, dev, or all)"
        )),
    }
}

pub fn list_for(class: Option<ToolClass>) -> Value {
    let all = list();
    let Some(want) = class else {
        return all;
    };
    let Some(arr) = all.as_array() else {
        return all;
    };
    Value::Array(
        arr.iter()
            .filter(|t| t["name"].as_str().map(tool_class) == Some(want))
            .cloned()
            .collect(),
    )
}

// ─── Dispatch ────────────────────────────────────────────────────────────────

pub fn call(name: &str, args: &Value) -> Value {
    // Pin the supervisor-stamped per-agent workspace for this dispatch (cleared
    // on drop). Absent (direct MCP / tests) → workspace_base() falls back to the
    // process-global AGENTD_WORKSPACE. The model can't widen this: the supervisor
    // overwrites any model-supplied `__workspace` before the call reaches here.
    let _ws = WorkspaceGuard::enter(
        args.get("__workspace")
            .and_then(Value::as_str)
            .map(str::to_owned),
    );
    match name {
        "run_command" => run_command(args),
        "read_file" => read_file(args),
        "write_file" => write_file(args),
        "list_dir" => list_dir(args),
        "notes_list" => notes_list(),
        "notes_read" => notes_read(args),
        "notes_append" => notes_append(args),
        "sketch_snapshot" => sketch_snapshot(),
        "sketch_draw" => sketch_draw(args),
        "screenshot_mirror" => screenshot_mirror(),
        "ui_open" => ui_open(args),
        "ui_close" => ui_close(args),
        "ui_focus" => ui_focus(args),
        "ui_arrange" => ui_arrange(args),
        "ui_theme" => ui_theme(args),
        "ui_reflex" => ui_reflex(args),
        "ui_query" => ui_query(),
        "camera_capture" => camera_capture(args),
        "eject_media" => eject_media(args),
        "create_dir" => create_dir(args),
        "delete_path" => delete_path(args),
        "http_fetch" => http_fetch(args),
        "cpu_temp" => cpu_temp(),
        "disk_usage" => disk_usage(args),
        "memory_info" => memory_info(),
        "uptime" => uptime(),
        "notify" => notify(args),
        "audio_analyze" => audio_analyze(args),
        "audio_trim_silence" => audio_trim_silence(args),
        "audio_normalize" => audio_normalize(args),
        "audio_peak_limit" => audio_peak_limit(args),
        "audio_trim" => audio_trim(args),
        "audio_clean" => audio_clean(args),
        "gpio_info" => gpio_info(),
        "gpio_read" => gpio_read(args),
        "gpio_write" => gpio_write(args),
        "gpio_pulse" => gpio_pulse(args),
        "gpio_pwm" => gpio_pwm(args),
        "gpio_servo" => gpio_servo(args),
        "display_face" => display_face(args),
        "git_status" => git_status(args),
        "git_diff" => git_diff(args),
        "git_log" => git_log(args),
        "git_branch" => git_branch(args),
        "git_init" => git_init(args),
        "git_commit" => git_commit(args),
        "git_push" => git_push(args),
        "git_checkout" => git_checkout(args),
        "git_reset" => git_reset(args),
        "git_merge" => git_merge(args),
        "git_worktree" => git_worktree(args),
        _ => tool_error(format!("unknown tool: {}", name)),
    }
}

pub fn call_for(name: &str, args: &Value, class: Option<ToolClass>) -> Value {
    if let Some(want) = class {
        if tool_class(name) != want {
            return tool_error(format!(
                "tool '{name}' belongs to the other worker class (this process is {want:?})"
            ));
        }
    }
    call(name, args)
}

fn tool_ok(content: Value) -> Value {
    json!({ "content": [{ "type": "text", "text": content.to_string() }] })
}

fn tool_error(msg: impl Into<String>) -> Value {
    json!({ "content": [{ "type": "text", "text": json!({"error": msg.into()}).to_string() }], "isError": true })
}

// ─── Denylist ────────────────────────────────────────────────────────────────

fn denylist_check(cmd: &str) -> Option<&'static str> {
    let trimmed = cmd.trim();

    // Disk destruction
    if trimmed.starts_with("mkfs") {
        return Some("mkfs commands are blocked");
    }
    if trimmed.contains("wipefs") {
        return Some("wipefs is blocked");
    }

    // Raw device writes via dd
    if trimmed.starts_with("dd") {
        let lower = trimmed.to_lowercase();
        if lower.contains("of=/dev/sd")
            || lower.contains("of=/dev/nvme")
            || lower.contains("of=/dev/mmcblk")
        {
            return Some("dd to raw block devices is blocked");
        }
    }

    // Partition table editors on real devices
    for tool in &["fdisk", "parted", "gdisk"] {
        if trimmed.starts_with(tool) && trimmed.contains("/dev/") {
            return Some("partition table editing on real devices is blocked");
        }
    }

    // rm -rf / (and variants)
    if trimmed.contains("rm") && trimmed.contains("-r") {
        let lower = trimmed.to_lowercase();
        // Match rm -rf / or rm -rf --no-preserve-root /
        if lower.contains("--no-preserve-root")
            || (trimmed.ends_with(" /") || trimmed.contains(" / "))
        {
            // Check it's actually targeting root
            if lower.contains(" /")
                && !lower.contains("/var")
                && !lower.contains("/tmp")
                && !lower.contains("/home")
                && !lower.contains("/opt")
            {
                return Some("rm -rf / is blocked");
            }
        }
    }

    // System directory destruction
    for protected in &[
        "rm -rf /usr",
        "rm -rf /bin",
        "rm -rf /lib",
        "rm -rf /sbin",
        "rm -rf /boot",
        "rm -rf /etc/passwd",
        "rm -rf /etc/shadow",
    ] {
        if trimmed.contains(protected) {
            return Some("destruction of system directories is blocked");
        }
    }

    // Truncation of critical auth files
    if (trimmed.starts_with("> /etc/passwd") || trimmed.starts_with("> /etc/shadow"))
        || trimmed.contains("truncate") && trimmed.contains("/etc/passwd")
        || trimmed.contains("truncate") && trimmed.contains("/etc/shadow")
    {
        return Some("truncating auth files is blocked");
    }

    // Fork bomb pattern
    if trimmed.contains(":(){ :|:") {
        return Some("fork bomb pattern is blocked");
    }

    None
}

// ─── Tool implementations ────────────────────────────────────────────────────

fn run_command(args: &Value) -> Value {
    let cmd = match args["cmd"].as_str() {
        Some(c) => c,
        None => return tool_error("cmd is required"),
    };

    if let Some(reason) = denylist_check(cmd) {
        return tool_error(format!("BLOCKED: {}", reason));
    }

    let timeout_secs = args["timeout_secs"].as_u64().unwrap_or(30).min(300);
    let cwd = args["cwd"].as_str();

    let mut command = Command::new("/bin/sh");
    command.arg("-c").arg(cmd);

    if let Some(dir) = cwd {
        command.current_dir(dir);
    }

    if let Some(env_map) = args["env"].as_object() {
        for (k, v) in env_map {
            if let Some(val) = v.as_str() {
                command.env(k, val);
            }
        }
    }

    use std::os::unix::process::CommandExt;
    use std::sync::mpsc;
    use std::thread;

    // Isolate the subshell in its own process group so a timeout kills the
    // entire process tree (`kill(-pgid, SIGKILL)`), preventing orphaned
    // grandchildren from holding stdout/stderr pipes open (`M-16`).
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }

    let child = match command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => return tool_error(format!("failed to spawn: {}", e)),
    };
    let pgid = child.id() as i32;

    let (tx, rx) = mpsc::channel::<std::io::Result<std::process::Output>>();
    thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });

    match rx.recv_timeout(Duration::from_secs(timeout_secs)) {
        Ok(Ok(output)) => tool_ok(json!({
            "stdout": String::from_utf8_lossy(&output.stdout).to_string(),
            "stderr": String::from_utf8_lossy(&output.stderr).to_string(),
            "exit_code": output.status.code().unwrap_or(-1),
            "timed_out": false
        })),
        Ok(Err(e)) => tool_error(format!("command error: {}", e)),
        Err(_) => {
            if pgid > 1 {
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
            tool_ok(json!({
                "stdout": "",
                "stderr": format!("command timed out after {}s", timeout_secs),
                "exit_code": -1,
                "timed_out": true
            }))
        }
    }
}

// ─── Per-agent workspace (the supervisor-stamped `__workspace`) ─────────────────
// apexos-tools is ONE process shared by every agent, so the per-agent workspace
// root can't live in a process-global env var — it arrives per tool call as the
// supervisor-stamped `__workspace` arg (system-set, like `agent_id` for Cerebro:
// the stamp overwrites any model-supplied value, so a model can't redirect its
// own confinement). `call()` pins it into this thread-local for the duration of
// the dispatch. The MCP server is single-threaded + synchronous (one `call()` at
// a time — see main.rs), and the RAII guard clears it on drop, so a reused thread
// can never leak a stale root. Absent (direct MCP caller / tests) → fall back to
// the process-global `AGENTD_WORKSPACE`, byte-identical to the pre-per-agent path.
thread_local! {
    static CALL_WORKSPACE: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
}

/// RAII guard: pins the per-call workspace, clears it on drop.
struct WorkspaceGuard;
impl WorkspaceGuard {
    fn enter(ws: Option<String>) -> Self {
        CALL_WORKSPACE.with(|c| *c.borrow_mut() = ws.filter(|s| !s.is_empty()));
        WorkspaceGuard
    }
}
impl Drop for WorkspaceGuard {
    fn drop(&mut self) {
        CALL_WORKSPACE.with(|c| *c.borrow_mut() = None);
    }
}

/// The workspace base for the current call: the supervisor-stamped per-agent root
/// if present, else the process-global `AGENTD_WORKSPACE`, else the default. APEX
/// and unbound sessions stamp the node base here, so the no-binding path stays
/// byte-identical to the pre-per-agent single workspace.
fn workspace_base() -> String {
    CALL_WORKSPACE
        .with(|c| c.borrow().clone())
        .or_else(|| {
            std::env::var("AGENTD_WORKSPACE")
                .ok()
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "/var/lib/agentd/workspace".to_string())
}

/// Root a relative path onto the agent workspace; absolute paths pass through
/// unchanged. Relative paths join [`workspace_base`] (the per-agent root, default
/// `/var/lib/agentd/workspace`) so e.g. `read_file("notes.txt")` resolves there
/// instead of against the process CWD (which is `/` under systemd).
fn resolve_path(path: &str) -> std::path::PathBuf {
    let p = Path::new(path);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    Path::new(&workspace_base()).join(p)
}

// ─── Filesystem confinement ────────────────────────────────────────────────────
// Single source of truth for which paths the file tools may touch. The tool
// process is the ONLY enforcement gate for the read tools (read_file/list_dir
// are policy `allow`, so the user is never prompted); confinement therefore has
// to live here, not just in the approval layer. Model (see CLAUDE.md):
//   • writes/creates/deletes → workspace only, hard.
//   • reads/lists           → workspace + a small read allowlist, minus an
//                             always-blocked secret denylist.

/// The agent workspace root for the current call, canonicalized (per-agent via
/// [`workspace_base`]). Defaults to `/var/lib/agentd/workspace`. Falls back to the
/// literal path when it cannot be canonicalized (e.g. on a dev box where the dir
/// does not exist).
fn workspace_root() -> PathBuf {
    let ws = workspace_base();
    // Ensure the per-agent root exists before canonicalizing: (a) a missing dir
    // would canonicalize-fail and fall back to the literal path, which can
    // mismatch the canonicalized target and spuriously reject a legitimate write;
    // (b) it lets the first write into a freshly-bound agent's workspace succeed
    // even if provisioning at agent-create was skipped. Idempotent + cheap.
    let _ = fs::create_dir_all(&ws);
    fs::canonicalize(&ws).unwrap_or_else(|_| PathBuf::from(&ws))
}

/// Extra roots **reads** (never writes) may reach beyond the workspace.
/// Default-deny everywhere else. The operator can extend this without a
/// recompile via `AGENTD_READ_ROOTS` (colon-separated absolute paths).
fn read_roots() -> Vec<PathBuf> {
    let mut roots = vec![
        PathBuf::from("/etc/agentd/parts"), // EDK on-hand parts inventory (read-only)
        PathBuf::from("/sys"),              // thermal / board diagnostics
        PathBuf::from("/proc/cpuinfo"),     // board model / core count
        PathBuf::from("/proc/meminfo"),     // memory diagnostics
        PathBuf::from("/var/lib/agentd/update"), // self-update outcome markers (confirmed/rolled-back.json)
    ];
    // Worker evidence files (Fabrica W1c): a batch report hands the conductor
    // evidence PATHS — reading them IS the integrate step, and monitors review
    // the same files. First live fire (apex1 goal 8, 2026-07-31, APEX's find)
    // proved no session could read them without this root. AGENTD_LOG is the
    // canonical log_dir (plugins inherit agentd's env); the literal fallback
    // matches the shipped systemd unit.
    roots.push(
        PathBuf::from(
            std::env::var("AGENTD_LOG").unwrap_or_else(|_| "/var/lib/agentd/events".into()),
        )
        .join("agents"),
    );
    if let Ok(extra) = std::env::var("AGENTD_READ_ROOTS") {
        roots.extend(
            extra
                .split(':')
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
        );
    }
    roots
}

/// Paths that are NEVER readable, even inside an allowed read root — defence in
/// depth against secret exfiltration if an operator widens `AGENTD_READ_ROOTS`.
fn is_secret_path(canon: &Path) -> bool {
    apexos_confine::is_default_secret_path(canon)
}

/// Resolve and confine a filesystem tool path. Relative paths root onto the
/// workspace. `write = true` (write/create/delete) confines to the workspace;
/// `write = false` (read/list) also accepts the read allowlist minus the secret
/// denylist. Returns the canonical path to operate on, or an error string to
/// hand back to the agent. This is the single confinement gate for FS tools.
///
/// The mechanism (reject `..`, lenient-canonicalize, root containment) lives in the
/// std-only `apexos-confine` crate; here we map our policy — the per-agent workspace,
/// the read allowlist, the secret denylist — into it and render the agent-facing
/// error strings.
fn denied_msg(d: Denied) -> String {
    match d {
        Denied::Traversal => "path traversal (..) is not allowed".to_string(),
        Denied::Unresolvable(p) => format!("cannot resolve path {}", p.display()),
        Denied::OutsideWorkspace { workspace, path } => format!(
            "write/delete is confined to the workspace ({}); {} is outside it",
            workspace.display(),
            path.display(),
        ),
        Denied::Secret(p) => format!("access to {} is blocked (sensitive)", p.display()),
        Denied::OutsideReadAllowlist(p) => format!(
            "reading {} is outside the workspace and the read allowlist",
            p.display(),
        ),
        Denied::OutsideRoots(p) => format!("{} is outside the allowed roots", p.display()),
    }
}

/// Block `.git` and `.gitmodules` path components on all workspace write/create/
/// delete tools so `write_file` (`workspace` allow) cannot plant `.git/config`
/// filter/diff drivers or hooks (`C-10` / `SA-12`).
fn has_git_metadata_component(path: &Path) -> bool {
    path.components().any(|c| match c {
        std::path::Component::Normal(name) => {
            let s = name.to_string_lossy();
            s.eq_ignore_ascii_case(".git") || s.eq_ignore_ascii_case(".gitmodules")
        }
        _ => false,
    })
}

/// Reject custom filter/diff/merge/textconv attribute bindings in `.gitattributes`
/// writes so a workspace cannot arm external git execution drivers (`C-10`).
fn has_unsafe_gitattributes(path: &Path, content: &str) -> bool {
    let is_gitattr = path
        .file_name()
        .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case(".gitattributes"));
    if !is_gitattr {
        return false;
    }
    for line in content.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        for tok in trimmed.split_whitespace().skip(1) {
            let clean = tok.trim_start_matches(['-', '+', '!']);
            let lower = clean.to_ascii_lowercase();
            if lower.starts_with("filter=")
                || lower.starts_with("diff=")
                || lower.starts_with("merge=")
                || lower.starts_with("textconv=")
            {
                return true;
            }
        }
    }
    false
}

fn confine(path: &str, write: bool) -> Result<PathBuf, String> {
    if write && has_git_metadata_component(Path::new(path)) {
        return Err("modifying .git or .gitmodules metadata directly is blocked; use the dedicated git_* tools".to_string());
    }
    let resolved = resolve_path(path);
    let access = if write { Access::Write } else { Access::Read };
    let canon = apexos_confine::confine_fs(
        &resolved,
        access,
        &workspace_root(),
        &read_roots(),
        is_secret_path,
    )
    .map_err(denied_msg)?;
    if write && has_git_metadata_component(&canon) {
        return Err("modifying .git or .gitmodules metadata directly is blocked; use the dedicated git_* tools".to_string());
    }
    Ok(canon)
}

/// Confine then return a root fd + relative path. The caller MUST use the
/// `Beneath` handle (openat2) — never `std::fs` on a checked pathname.
fn confine_io(path: &str, write: bool) -> Result<(Beneath, PathBuf), String> {
    if write && has_git_metadata_component(Path::new(path)) {
        return Err("modifying .git or .gitmodules metadata directly is blocked; use the dedicated git_* tools".to_string());
    }
    let access = if write { Access::Write } else { Access::Read };
    let ws = workspace_root();
    let requested = if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        ws.join(path)
    };
    let (root, rel) = confine_beneath(&requested, access, &ws, &read_roots(), is_secret_path)
        .map_err(denied_msg)?;
    if write && has_git_metadata_component(&rel) {
        return Err("modifying .git or .gitmodules metadata directly is blocked; use the dedicated git_* tools".to_string());
    }
    Ok((root, rel))
}

// ─── Git tools ────────────────────────────────────────────────────────────────
// git_* shell out to the system `git` via git_capture — argv, never `/bin/sh`,
// with a leading-`-` guard (`git_safe_arg`) against option injection. Every
// spawn env_clears inherited GIT_* / ~/.gitconfig and `-c`-overrides hooks,
// aliases of our verbs, diff.external, pager, editor, ssh, gpg (SA-12). Repos
// are confined by confine_git_repo to git_roots() = workspace + AGENTD_GIT_ROOTS.
// Policy: read-only + init/branch/commit/worktree are allow; push/checkout/
// reset/merge are ask.

/// Directories a git op may touch: the workspace + AGENTD_GIT_ROOTS (colon-sep).
fn git_roots() -> Vec<PathBuf> {
    let mut roots = vec![workspace_root()];
    if let Ok(extra) = std::env::var("AGENTD_GIT_ROOTS") {
        roots.extend(
            extra
                .split(':')
                .filter(|s| !s.is_empty())
                .map(|s| fs::canonicalize(s).unwrap_or_else(|_| PathBuf::from(s))),
        );
    }
    roots
}

/// Resolve + confine a repo path (relative → workspace; default `.` = workspace)
/// to within a git root. Rejects `..`; canonicalizes. Returns the dir for `git -C`.
fn confine_git_repo(path: Option<&str>) -> Result<PathBuf, String> {
    let resolved = resolve_path(path.unwrap_or("."));
    apexos_confine::confine_to_roots(&resolved, &git_roots()).map_err(|d| match d {
        Denied::Traversal => "path traversal (..) is not allowed".to_string(),
        Denied::Unresolvable(p) => format!("cannot resolve path {}", p.display()),
        Denied::OutsideRoots(p) => {
            format!(
                "{} is outside the git roots (workspace + AGENTD_GIT_ROOTS)",
                p.display()
            )
        }
        _ => unreachable!("confine_to_roots only yields Traversal/Unresolvable/OutsideRoots"),
    })
}

/// Reject a positional arg git could read as an option (leading `-`).
fn git_safe_arg(label: &str, v: &str) -> Result<(), String> {
    if v.starts_with('-') {
        return Err(format!("{label} may not start with '-': {v:?}"));
    }
    Ok(())
}

/// `-c` overrides that beat repo `.git/config` for the known exec vectors
/// (hooks, aliases of our verbs, external diff, pager, editor, ssh, gpg).
fn git_safe_c_flags() -> Vec<String> {
    const PAIRS: &[(&str, &str)] = &[
        ("core.hooksPath", "/dev/null"),
        ("core.attributesFile", "/dev/null"),
        ("protocol.file.allow", "never"),
        ("core.pager", "cat"),
        ("core.editor", "true"),
        ("sequence.editor", "true"),
        ("diff.external", ""),
        ("diff.tool", ""),
        ("merge.tool", ""),
        ("core.fsmonitor", ""),
        ("core.useBuiltinFSMonitor", "false"),
        ("interactive.diffFilter", ""),
        ("filter.lfs.smudge", ""),
        ("filter.lfs.clean", ""),
        ("filter.lfs.process", ""),
        ("commit.gpgsign", "false"),
        ("gpg.program", "true"),
        ("core.sshCommand", "ssh"),
        ("alias.status", ""),
        ("alias.diff", ""),
        ("alias.log", ""),
        ("alias.branch", ""),
        ("alias.init", ""),
        ("alias.add", ""),
        ("alias.commit", ""),
        ("alias.push", ""),
        ("alias.checkout", ""),
        ("alias.reset", ""),
        ("alias.merge", ""),
        ("alias.worktree", ""),
        ("alias.rev-parse", ""),
    ];
    let mut out = Vec::with_capacity(PAIRS.len() * 2);
    for (k, v) in PAIRS {
        out.push("-c".into());
        out.push(format!("{k}={v}"));
    }
    out
}

/// Git child env: no inherited GIT_* / pager / ssh wrappers, no system or
/// global config. HOME is a non-writable dummy so `~/.gitconfig` cannot load.
fn apply_git_safe_env(cmd: &mut Command) {
    cmd.env_clear();
    if let Ok(path) = std::env::var("PATH") {
        cmd.env("PATH", path);
    } else {
        cmd.env("PATH", "/usr/bin:/bin");
    }
    cmd.env("HOME", "/nonexistent");
    cmd.env("LC_ALL", "C");
    cmd.env("GIT_CONFIG_NOSYSTEM", "1");
    cmd.env("GIT_CONFIG_SYSTEM", "/dev/null");
    cmd.env("GIT_CONFIG_GLOBAL", "/dev/null");
    cmd.env("GIT_ATTR_NOSYSTEM", "1");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
}

/// `git -C <repo> <args>` under the safe env + `-c` overrides. Every git
/// spawn in this file must go through here (SA-12).
fn git_capture(repo: &Path, args: &[String]) -> (String, String, bool) {
    let mut full = git_safe_c_flags();
    full.push("-C".into());
    full.push(repo.to_string_lossy().into_owned());
    full.extend(args.iter().cloned());
    let mut cmd = Command::new("git");
    apply_git_safe_env(&mut cmd);
    match cmd.args(&full).output() {
        Ok(o) => (
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
            o.status.success(),
        ),
        Err(e) => (String::new(), e.to_string(), false),
    }
}

/// Run `git -C <repo> <args…>` and shape the result. Output is char-capped
/// so a huge diff/log can't blow the context.
fn run_git(repo: &Path, args: Vec<String>) -> Value {
    let repo_s = repo.to_string_lossy().into_owned();
    let (out, err, ok) = git_capture(repo, &args);
    if !ok {
        return tool_error(format!("git failed: {}", err.trim()));
    }
    let out = out.trim_end();
    let capped: String = if out.chars().count() > 16000 {
        out.chars().take(16000).collect::<String>() + "\n… (truncated)"
    } else {
        out.to_string()
    };
    tool_ok(json!({ "repo": repo_s, "output": capped }))
}

/// Committer identity = the node agent id (AGENTD_AGENT_ID, default APEX), so
/// commits are attributable without per-repo `git config user.*`.
fn git_identity() -> (String, String) {
    let id = std::env::var("AGENTD_AGENT_ID")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "APEX".to_string());
    let email = format!("{}@apexos.local", id.to_lowercase());
    (id, email)
}

/// Shared repo-arg resolution for the git tools.
fn git_repo_arg(args: &Value) -> Result<PathBuf, Value> {
    confine_git_repo(args["path"].as_str()).map_err(tool_error)
}

fn git_status(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    run_git(
        &repo,
        vec!["status".into(), "--short".into(), "--branch".into()],
    )
}

fn git_diff(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let mut a = vec![
        "diff".into(),
        "--no-ext-diff".into(),
        "--no-textconv".into(),
        "--stat".into(),
        "--patch".into(),
    ];
    if args["staged"].as_bool().unwrap_or(false) {
        a.push("--staged".into());
    }
    run_git(&repo, a)
}

fn git_log(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let n = args["n"].as_u64().unwrap_or(10).clamp(1, 200).to_string();
    run_git(
        &repo,
        vec![
            "log".into(),
            "--oneline".into(),
            "--decorate".into(),
            "-n".into(),
            n,
        ],
    )
}

fn git_branch(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    match args["name"].as_str().filter(|s| !s.is_empty()) {
        Some(name) => {
            if let Err(e) = git_safe_arg("branch name", name) {
                return tool_error(e);
            }
            run_git(&repo, vec!["branch".into(), name.to_string()])
        }
        None => run_git(&repo, vec!["branch".into(), "--all".into()]),
    }
}

fn git_init(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    run_git(&repo, vec!["init".into()])
}

fn git_commit(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let message = match args["message"].as_str() {
        Some(m) if !m.trim().is_empty() => m.to_string(),
        _ => return tool_error("message is required"),
    };
    let paths: Vec<String> = args["paths"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    for p in &paths {
        if let Err(e) = git_safe_arg("path", p) {
            return tool_error(e);
        }
    }
    // Stage: explicit paths (after `--`), else everything.
    let mut add: Vec<String> = vec!["add".into()];
    if paths.is_empty() {
        add.push("-A".into());
    } else {
        add.push("--".into());
        add.extend(paths);
    }
    {
        let (_, err, ok) = git_capture(&repo, &add);
        if !ok {
            return tool_error(format!("git add: {}", err.trim()));
        }
    }
    let (name, email) = git_identity();
    run_git(
        &repo,
        vec![
            "-c".into(),
            format!("user.name={name}"),
            "-c".into(),
            format!("user.email={email}"),
            "commit".into(),
            "-m".into(),
            message,
        ],
    )
}

fn git_push(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let remote = args["remote"].as_str().unwrap_or("origin").to_string();
    if let Err(e) = git_safe_arg("remote", &remote) {
        return tool_error(e);
    }
    let mut a = vec!["push".into(), remote];
    if let Some(b) = args["branch"].as_str().filter(|s| !s.is_empty()) {
        if let Err(e) = git_safe_arg("branch", b) {
            return tool_error(e);
        }
        a.push(b.to_string());
    }
    run_git(&repo, a)
}

fn git_checkout(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let r = match args["ref"].as_str().filter(|s| !s.is_empty()) {
        Some(r) => r,
        None => return tool_error("ref is required"),
    };
    if let Err(e) = git_safe_arg("ref", r) {
        return tool_error(e);
    }
    run_git(&repo, vec!["checkout".into(), r.to_string()])
}

fn git_reset(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let r = args["ref"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or("HEAD");
    if let Err(e) = git_safe_arg("ref", r) {
        return tool_error(e);
    }
    let mut a = vec!["reset".into()];
    if args["hard"].as_bool().unwrap_or(false) {
        a.push("--hard".into());
    }
    a.push(r.to_string());
    run_git(&repo, a)
}

fn git_merge(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let b = match args["branch"].as_str().filter(|s| !s.is_empty()) {
        Some(b) => b,
        None => return tool_error("branch is required"),
    };
    if let Err(e) = git_safe_arg("branch", b) {
        return tool_error(e);
    }
    run_git(
        &repo,
        vec!["merge".into(), "--no-edit".into(), b.to_string()],
    )
}

/// A branch name as a single path segment for the default worktree dir
/// (`apex/w/0.1.2` → `apex-w-0.1.2`). Branch freshness is structural in the
/// Fabrica cell pattern (addresses never re-mint), so collisions here would
/// require deliberately reusing a branch — and git then refuses the add.
fn worktree_dir_name(branch: &str) -> String {
    branch
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect()
}

/// git_worktree{action: add|list|remove|prune} — the M1b parallel-code
/// primitive. The REPO may sit in any git root; the WORKTREE DIR is always
/// workspace-confined (docs/fabrica.md security line: worktrees live under
/// the workspace). `remove` never passes --force: a dirty worktree refuses,
/// which is the honest failure — commits and branches survive in the repo
/// either way.
fn git_worktree(args: &Value) -> Value {
    let repo = match git_repo_arg(args) {
        Ok(r) => r,
        Err(e) => return e,
    };
    match args["action"].as_str().unwrap_or("list") {
        "list" => run_git(
            &repo,
            vec!["worktree".into(), "list".into(), "--porcelain".into()],
        ),
        "prune" => run_git(&repo, vec!["worktree".into(), "prune".into()]),
        "add" => {
            let branch = match args["branch"].as_str().filter(|s| !s.is_empty()) {
                Some(b) => b,
                None => return tool_error("branch is required for add"),
            };
            if let Err(e) = git_safe_arg("branch", branch) {
                return tool_error(e);
            }
            let target = args["worktree"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| format!("code/.worktrees/{}", worktree_dir_name(branch)));
            let dir = match confine(&target, true) {
                Ok(d) => d,
                Err(e) => return tool_error(e),
            };
            // Existing branch → check it out into the worktree; missing → fork
            // it from HEAD. -B (reset an existing branch) is deliberately not
            // reachable from here.
            let repo_s = repo.to_string_lossy().into_owned();
            let refq = format!("refs/heads/{branch}");
            let (_, _, exists) = git_capture(
                &repo,
                &[
                    "rev-parse".into(),
                    "--verify".into(),
                    "--quiet".into(),
                    refq,
                ],
            );
            let dir_s = dir.to_string_lossy().into_owned();
            let mut a: Vec<String> = vec!["worktree".into(), "add".into()];
            if exists {
                a.extend([dir_s.clone(), branch.to_string()]);
            } else {
                a.extend(["-b".into(), branch.to_string(), dir_s.clone()]);
            }
            let res = run_git(&repo, a);
            if res.get("isError").is_some() {
                return res;
            }
            tool_ok(json!({
                "repo": repo_s, "worktree": dir_s, "branch": branch,
                "new_branch": !exists,
                "note": "work inside the worktree dir; commit on your branch there",
            }))
        }
        "remove" => {
            let target = match args["worktree"].as_str().filter(|s| !s.is_empty()) {
                Some(w) => w,
                None => {
                    return tool_error("worktree (the directory to detach) is required for remove")
                }
            };
            let dir = match confine(target, true) {
                Ok(d) => d,
                Err(e) => return tool_error(e),
            };
            run_git(
                &repo,
                vec![
                    "worktree".into(),
                    "remove".into(),
                    dir.to_string_lossy().into_owned(),
                ],
            )
        }
        other => tool_error(format!(
            "unknown action {other:?} — add, list, remove or prune"
        )),
    }
}

/// Hard ceiling on `read_file` (`16 MiB`) so an allowlisted call with
/// `max_bytes: u64::MAX` cannot OOM-kill the worker (`M-16`).
const MAX_READ_FILE_BYTES: u64 = 16 * 1024 * 1024;

fn read_file(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path is required"),
    };
    let (root, rel) = match confine_io(path, false) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    let max_bytes = args["max_bytes"]
        .as_u64()
        .unwrap_or(1_048_576)
        .min(MAX_READ_FILE_BYTES) as usize;

    let file = match root.open_at(&rel, 0, 0) {
        Ok(f) => f,
        Err(e) => return tool_error(format!("cannot open {}: {}", rel.display(), e)),
    };

    let size = file.metadata().map(|m| m.len()).unwrap_or(0);

    // Read up to max_bytes robustly. metadata().len() is 0 for /proc and /sys
    // files and may lag for growing files, so we cannot size the buffer from it.
    // Take one extra byte to detect whether the file continued past max_bytes.
    let mut buf = Vec::new();
    if let Err(e) = file.take(max_bytes as u64 + 1).read_to_end(&mut buf) {
        return tool_error(format!("read error: {}", e));
    }
    let truncated = buf.len() > max_bytes;
    buf.truncate(max_bytes);

    let content = String::from_utf8_lossy(&buf).to_string();

    tool_ok(json!({
        "content": content,
        "size_bytes": size,
        "truncated": truncated
    }))
}

fn write_file(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path is required"),
    };
    let content = match args["content"].as_str() {
        Some(c) => c,
        None => return tool_error("content is required"),
    };
    let append = args["append"].as_bool().unwrap_or(false);
    let (root, rel) = match confine_io(path, true) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    if has_unsafe_gitattributes(&rel, content) {
        return tool_error(
            "writing custom filter/diff/merge/textconv drivers in .gitattributes is blocked",
        );
    }

    match root.write(&rel, content.as_bytes(), append) {
        Ok(_) => tool_ok(json!({ "bytes_written": content.len() })),
        Err(e) => tool_error(format!("write error: {}", e)),
    }
}

// ─── Notes ───────────────────────────────────────────────────────────────────
// The shared notebook: plain markdown files under <workspace>/notes, the same
// dir the gateway's /api/notes routes (and the Notes UI app) read and write.
// notes_append lets APEX leave the user a note without knowing the path.

/// Reduce an arbitrary name to a safe note filename inside `<workspace>/notes`:
/// strips path components (defeats `../`), preserves `.md`, `.markdown`, and `.txt`
/// extensions (`UB-12`), and defaults extensionless stems to `.md`.
fn sanitize_note_name(name: &str) -> Option<String> {
    let raw = Path::new(name.trim())
        .file_name()
        .and_then(|s| s.to_str())?
        .trim();
    if raw.is_empty() || raw == "." || raw == ".." || raw.contains('\0') {
        return None;
    }
    if let Some((stem, ext)) = raw.rsplit_once('.') {
        if matches!(ext.to_ascii_lowercase().as_str(), "md" | "markdown" | "txt") {
            let clean_stem = stem.trim();
            if clean_stem.is_empty() || clean_stem == "." || clean_stem == ".." {
                return None;
            }
            return Some(format!("{clean_stem}.{ext}"));
        }
    }
    if raw.starts_with('.') && raw.len() <= 1 {
        return None;
    }
    Some(format!("{raw}.md"))
}

fn notes_list() -> Value {
    let mut names: Vec<String> = Vec::new();
    if let Ok((root, rel)) = confine_io("notes", false) {
        if let Ok(entries) = root.read_dir(&rel) {
            for entry in entries {
                if !entry.is_file || entry.is_symlink {
                    continue;
                }
                let ext = Path::new(&entry.name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                if matches!(ext.as_str(), "md" | "markdown" | "txt") {
                    names.push(entry.name);
                }
            }
        }
    }
    names.sort();
    tool_ok(json!({ "notes": names }))
}

fn notes_read(args: &Value) -> Value {
    let name = match args["name"].as_str().and_then(sanitize_note_name) {
        Some(n) => n,
        None => return tool_error("a valid note name is required"),
    };
    let rel_note = format!("notes/{name}");
    let (root, rel) = match confine_io(&rel_note, false) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    match root.read_max(&rel, MAX_READ_FILE_BYTES as usize) {
        Ok(bytes) => tool_ok(json!({
            "name": name,
            "content": String::from_utf8_lossy(&bytes).into_owned()
        })),
        Err(e) => tool_error(format!("cannot read {}: {}", name, e)),
    }
}

fn notes_append(args: &Value) -> Value {
    let name = match args["name"].as_str().and_then(sanitize_note_name) {
        Some(n) => n,
        None => return tool_error("a valid note name is required"),
    };
    let text = match args["text"].as_str() {
        Some(t) => t,
        None => return tool_error("text is required"),
    };
    let rel_note = format!("notes/{name}");
    let (root, rel) = match confine_io(&rel_note, true) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    let line = if text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    };
    match root.write(&rel, line.as_bytes(), true) {
        Ok(_) => tool_ok(json!({ "name": name, "appended_bytes": line.len() })),
        Err(e) => tool_error(format!("write error: {}", e)),
    }
}

fn sketch_snapshot() -> Value {
    // The Sketchpad app saves the current canvas to <workspace>/sketches/latest.png
    // via the gateway. Verify via `Beneath` so a symlinked `sketches/latest.png`
    // cannot point the vision sentinel outside the workspace (`H-17`).
    if let Ok((root, rel)) = confine_io("sketches/latest.png", false) {
        if root.stat(&rel).is_ok_and(|st| st.is_file && !st.is_symlink) {
            let path = root.display().join(&rel);
            return tool_ok(json!({
                "vision": { "path": path.to_string_lossy() },
                "text": "Here is the current sketch from the Sketchpad canvas.",
            }));
        }
    }
    tool_ok(
        json!({ "path": null, "message": "No sketch yet — the user hasn't sent one from the Sketchpad." }),
    )
}

/// Screen mirror (#36): capture APEX's own live UI and hand it back via the
/// vision sentinel. The Slint UI serves a PNG of itself at a loopback endpoint
/// (renderer-agnostic Window::take_snapshot — no DRM/Wayland capture needed); we
/// fetch it, persist under the workspace, and return {vision:{path}} so the turn
/// loop downscales it and APEX sees its screen inline. Path form (not b64) keeps
/// the tool-result JSON small for a full-screen image.
fn screenshot_mirror() -> Value {
    let url = std::env::var("APEXOS_UI_SNAPSHOT_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8789/snapshot".to_string());

    let client = match reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    {
        Ok(c) => c,
        Err(e) => return tool_error(format!("client build failed: {}", e)),
    };

    let resp = match client.get(&url).send() {
        Ok(r) => r,
        // Connection refused / unreachable = no UI on this node (headless, or the
        // kiosk UI is down). Not an error — just nothing to mirror.
        Err(_) => {
            return tool_ok(json!({
                "screen": null,
                "message": "No display attached — the ApexOS-RS UI isn't running on this node (headless, or the kiosk display is down). Nothing to mirror."
            }))
        }
    };
    if !resp.status().is_success() {
        return tool_error(format!(
            "snapshot endpoint returned HTTP {}",
            resp.status().as_u16()
        ));
    }
    let bytes = match resp.bytes() {
        Ok(b) => b,
        Err(e) => return tool_error(format!("reading snapshot failed: {}", e)),
    };

    let (root, rel) = match confine_io("screenshots/latest.png", true) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    let path = root.display().join(&rel);
    if let Err(e) = root.write(&rel, &bytes, false) {
        return tool_error(format!("cannot write screenshot {}: {}", path.display(), e));
    }
    tool_ok(json!({
        "vision": { "path": path.to_string_lossy() },
        "text": "This is APEX's current screen — the live ApexOS-RS UI as rendered right now.",
    }))
}

/// Pure format check for V4L2 video capture node names (`^/dev/video[0-9]{1,3}$`),
/// blocking `fswebcam -d file:/...` arbitrary file reads and option injection (`H-17`).
fn is_valid_video_device_name(dev: &str) -> bool {
    let Some(num) = dev.strip_prefix("/dev/video") else {
        return false;
    };
    (1..=3).contains(&num.len()) && num.chars().all(|c| c.is_ascii_digit())
}

fn is_valid_video_char_device(dev: &str) -> bool {
    use std::os::unix::fs::FileTypeExt;
    is_valid_video_device_name(dev)
        && fs::symlink_metadata(dev)
            .is_ok_and(|m| !m.file_type().is_symlink() && m.file_type().is_char_device())
}

/// Camera eyes: snap one frame from whatever camera this device has and hand it
/// back via the vision sentinel — APEX sees the physical world inline, the same
/// path as screenshot_mirror / sketch_snapshot. Renderer of capture is chosen at
/// runtime (the capture half of HW-tier detection): Pi CSI camera (rpicam /
/// libcamera) first, then a USB / laptop webcam over V4L2 (ffmpeg), then fswebcam.
/// Self-contained — no agentd coupling. Graceful "no camera" like screenshot_mirror's
/// "no display": a note, not an error.
fn camera_capture(args: &Value) -> Value {
    let (root, rel) = match confine_io("camera/latest.jpg", true) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    if let Some(parent) = rel.parent() {
        let _ = root.mkdir_all(parent);
    }
    let _ = root.unlink(&rel, false); // ensure a stale frame can't masquerade as fresh
    let out = root.display().join(&rel);
    let out_s = out.to_string_lossy().to_string();

    // 1) Operator override — a full custom capture command with a {out} placeholder.
    //    Lets any exotic backend (gphoto2, a network cam grab, …) feed the same flow.
    if let Some(cmd) = std::env::var("APEXOS_CAMERA_CMD")
        .ok()
        .filter(|s| !s.is_empty())
    {
        let cmd = cmd.replace("{out}", &out_s);
        let (_o, err, ok) = cmd_capture("/bin/sh", &["-c", &cmd]);
        if ok && jpeg_ok(&out) {
            return camera_ok(&out, "custom", None);
        }
        return tool_error(format!("APEXOS_CAMERA_CMD failed: {}", err.trim()));
    }

    // 2) Explicit device → V4L2 (USB / laptop webcam) via ffmpeg.
    let forced = args["device"].as_str().map(|s| s.to_string()).or_else(|| {
        std::env::var("APEXOS_CAMERA_DEVICE")
            .ok()
            .filter(|s| !s.is_empty())
    });
    if let Some(dev) = forced {
        if !is_valid_video_device_name(&dev) {
            return tool_error(format!(
                "invalid camera device {:?}: must match /dev/video<N>",
                dev
            ));
        }
        if !is_valid_video_char_device(&dev) {
            return tool_error(format!(
                "camera device {} is not a live V4L2 character device",
                dev
            ));
        }
        if try_v4l2_ffmpeg(&dev, &out) && jpeg_ok(&out) {
            return camera_ok(&out, "v4l2-ffmpeg", Some(&dev));
        }
        if try_fswebcam(&dev, &out) && jpeg_ok(&out) {
            return camera_ok(&out, "fswebcam", Some(&dev));
        }
        return tool_error(format!("camera device {} produced no frame (is it a capture node, and is the agentd user in the 'video' group?)", dev));
    }

    // 3) Auto-detect. On a Pi, try the CSI camera first (rpicam/libcamera).
    if gpio_detect_model().to_lowercase().contains("raspberry") {
        for prog in ["rpicam-jpeg", "libcamera-jpeg"] {
            if try_rpicam(prog, &out) && jpeg_ok(&out) {
                return camera_ok(&out, prog, Some("csi:0"));
            }
        }
    }
    // Then any USB / webcam V4L2 nodes, in order.
    for dev in list_video_nodes() {
        if try_v4l2_ffmpeg(&dev, &out) && jpeg_ok(&out) {
            return camera_ok(&out, "v4l2-ffmpeg", Some(&dev));
        }
        if try_fswebcam(&dev, &out) && jpeg_ok(&out) {
            return camera_ok(&out, "fswebcam", Some(&dev));
        }
    }

    // Nothing captured — not an error, just no eyes on this node.
    tool_ok(json!({
        "camera": null,
        "message": "No camera detected on this device — no Pi CSI camera (rpicam) and no working /dev/video* webcam. Attach a camera, or set APEXOS_CAMERA_DEVICE / APEXOS_CAMERA_CMD."
    }))
}

/// Safely eject a mounted exo-workspace stick by its `APEX-<label>`. agentd runs
/// non-root with NoNewPrivileges=true (so it CAN'T sudo/umount) — instead we drop an
/// APEX-<label> request file into the eject dir, which fires the root drain service
/// (apexos-usb-eject.path → .service) that does the umount on our behalf. Success is
/// confirmed by polling /proc/mounts (the mountpoint disappears). The label is validated
/// here, again by the drain, and a third time by usb-umount — defence in depth.
/// Non-destructive: it just flushes + unmounts; the stick is safe to re-plug.
fn eject_media(args: &Value) -> Value {
    let label = args["label"].as_str().unwrap_or("").trim().to_string();
    if !valid_exo_label(&label) {
        return tool_error(
            "label must be an exo-workspace stick (APEX-<name>): letters, digits, . _ - . \
             See the mounted sticks in your embodiment block, or run list_dir(\"media\").",
        );
    }
    if !media_mount_present(&label) {
        return tool_error(format!("{label} is not mounted — nothing to eject."));
    }
    let dir = std::env::var("AGENTD_USB_EJECT_DIR")
        .unwrap_or_else(|_| "/var/lib/agentd/usb-eject".to_string());
    if let Err(e) = fs::create_dir_all(&dir) {
        return tool_error(format!("eject dir {dir}: {e}"));
    }
    if let Err(e) = fs::write(Path::new(&dir).join(&label), b"") {
        return tool_error(format!("could not drop eject request: {e}"));
    }
    // Wait (≤8s) for the root drain to unmount it.
    for _ in 0..16 {
        std::thread::sleep(std::time::Duration::from_millis(500));
        if !media_mount_present(&label) {
            return tool_ok(json!({
                "ejected": label,
                "message": format!("Ejected {label} — safe to physically remove the stick."),
            }));
        }
    }
    tool_error(format!(
        "{label} still mounted after 8s — the root eject service may have failed \
         (check: journalctl -u apexos-usb-eject)."
    ))
}

/// Is `<workspace>/media/<label>` currently a mountpoint? The authoritative eject oracle.
/// Uses the NODE workspace (AGENTD_WORKSPACE env), where the sticks own-mount — not the
/// per-agent stamped workspace.
fn media_mount_present(label: &str) -> bool {
    let ws = std::env::var("AGENTD_WORKSPACE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/var/lib/agentd/workspace".to_string());
    let ws = std::fs::canonicalize(&ws)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or(ws);
    let target = format!("{}/media/{}", ws.trim_end_matches('/'), label);
    std::fs::read_to_string("/proc/mounts")
        .map(|m| {
            m.lines()
                .any(|l| l.split_whitespace().nth(1) == Some(target.as_str()))
        })
        .unwrap_or(false)
}

/// A valid exo-workspace filesystem label (mirrors the gateway's `valid_exo_label`):
/// `APEX-` prefix + a sane single component, length-bounded, no traversal. Kept in
/// sync with `apexos_gateway::valid_exo_label` + the `usb-umount` helper's own check.
fn valid_exo_label(label: &str) -> bool {
    label.starts_with("APEX-")
        && (6..=64).contains(&label.len())   // at least one char after "APEX-"
        && !label.contains("..")
        && label.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

fn camera_ok(path: &Path, backend: &str, device: Option<&str>) -> Value {
    tool_ok(json!({
        "vision": { "path": path.to_string_lossy() },
        "text": "Live frame from this device's camera — what APEX sees through its eye right now.",
        "backend": backend,
        "device": device,
    }))
}

/// A captured frame must exist and be non-trivially sized — guards against a
/// backend that exits 0 but writes an empty/truncated file.
fn jpeg_ok(path: &Path) -> bool {
    fs::metadata(path).map(|m| m.len() > 1024).unwrap_or(false)
}

/// Sorted list of `/dev/video*` capture nodes (video0, video1, …). A USB cam often
/// exposes several nodes (the extras are metadata-only and simply fail to capture,
/// so we just try them in order).
fn list_video_nodes() -> Vec<String> {
    let mut nodes: Vec<(u32, String)> = fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            let num = name.strip_prefix("video")?;
            let n: u32 = num.parse().ok()?;
            Some((n, format!("/dev/{}", name)))
        })
        .collect();
    nodes.sort_by_key(|(n, _)| *n);
    nodes.into_iter().map(|(_, p)| p).collect()
}

/// Pi CSI camera via rpicam-jpeg / libcamera-jpeg. `-t 1200` gives ~1.2s of
/// auto-exposure/white-balance warmup before the still — a black frame otherwise.
fn try_rpicam(prog: &str, out: &Path) -> bool {
    let out_s = out.to_string_lossy();
    let (_o, _e, ok) = cmd_capture(
        prog,
        &[
            "--nopreview",
            "--camera",
            "0",
            "-t",
            "1200",
            "-q",
            "85",
            "-o",
            &out_s,
        ],
    );
    ok
}

/// USB / laptop webcam via ffmpeg's V4L2 input. `-frames:v 5 -update 1` grabs five
/// frames into the same file (last wins) so the sensor has a moment to auto-expose;
/// native resolution (no -video_size) maximizes device compatibility — the vision
/// shim downscales to VISION_MAX_EDGE regardless.
fn try_v4l2_ffmpeg(dev: &str, out: &Path) -> bool {
    let out_s = out.to_string_lossy();
    let (_o, _e, ok) = cmd_capture(
        "ffmpeg",
        &[
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-f",
            "v4l2",
            "-i",
            dev,
            "-frames:v",
            "5",
            "-update",
            "1",
            &out_s,
        ],
    );
    ok
}

/// Last-resort webcam grab via fswebcam (`-S 8` skips warmup frames).
fn try_fswebcam(dev: &str, out: &Path) -> bool {
    let out_s = out.to_string_lossy();
    let (_o, _e, ok) = cmd_capture(
        "fswebcam",
        &["-d", dev, "-S", "8", "--no-banner", "-q", &out_s],
    );
    ok
}

fn list_dir(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path is required"),
    };
    let recursive = args["recursive"].as_bool().unwrap_or(false);
    let (root, rel) = match confine_io(path, false) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };

    let mut entries = Vec::new();
    if let Err(e) = collect_dir(&root, &rel, recursive, 0, &mut entries) {
        return tool_error(format!("{path}: {e}"));
    }
    tool_ok(json!(entries))
}

fn collect_dir(
    root: &Beneath,
    rel: &Path,
    recursive: bool,
    depth: usize,
    out: &mut Vec<Value>,
) -> std::io::Result<()> {
    if depth > 3 {
        return Ok(());
    }
    let read = match root.read_dir(rel) {
        Ok(r) => r,
        Err(e) => {
            // Top-level must be honest (ENOSYS looked like an empty workspace).
            // Nested dirs stay best-effort so one unreadable child does not hide the rest.
            if depth == 0 {
                return Err(e);
            }
            return Ok(());
        }
    };
    let display_root = root.display();
    for entry in read {
        // lstat via the root fd — a nested symlink is reported, never followed
        // (SA-15 + finding 8).
        let kind = if entry.is_symlink {
            "symlink"
        } else if entry.is_dir {
            "dir"
        } else {
            "file"
        };
        let child_rel = if rel == Path::new(".") {
            PathBuf::from(&entry.name)
        } else {
            rel.join(&entry.name)
        };
        let child = display_root.join(&child_rel);
        let mut entry_json = json!({
            "name": child.to_string_lossy(),
            "kind": kind,
        });
        if entry.is_file {
            entry_json["size"] = json!(entry.len);
        }
        if entry.mtime > 0 {
            entry_json["modified"] = json!(entry.mtime);
        }
        out.push(entry_json);

        if recursive && entry.is_dir && !entry.is_symlink {
            collect_dir(root, &child_rel, true, depth + 1, out)?;
        }
    }
    Ok(())
}

fn create_dir(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path is required"),
    };
    let (root, rel) = match confine_io(path, true) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    match root.mkdir_all(&rel) {
        Ok(_) => tool_ok(json!({ "created": root.display().join(&rel).to_string_lossy() })),
        Err(e) => tool_error(format!("create_dir failed: {}", e)),
    }
}

fn delete_path(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path is required"),
    };

    // Confine to the workspace, then delete via the root fd (openat2 /
    // unlinkat). A rename+symlink of an ancestor between check and use cannot
    // redirect the delete (finding 8).
    let (root, rel) = match confine_io(path, true) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    if rel == Path::new(".") {
        return tool_error("refusing to delete the workspace root");
    }

    let recursive = args["recursive"].as_bool().unwrap_or(false);
    let meta = match root.stat(&rel) {
        Ok(m) => m,
        Err(e) => return tool_error(format!("cannot stat {}: {}", rel.display(), e)),
    };

    let result = if meta.is_dir {
        if !recursive {
            return tool_error("path is a directory — set recursive=true to delete it");
        }
        root.remove_all(&rel)
    } else {
        root.unlink(&rel, false)
    };

    match result {
        Ok(_) => tool_ok(json!({ "deleted": root.display().join(&rel).to_string_lossy() })),
        Err(e) => tool_error(format!("delete failed: {}", e)),
    }
}

// ── http_fetch policy modes (Phase 2: tighten when EE connectors present) ─────
//
// Default civilian: open + SSRF (block private/loopback/link-local).
// When enterprise OpenAPI/connectors are the preferred egress path:
//   AGENTD_EE_CONNECTORS=1           → default mode becomes `deny` (use connectors)
//   AGENTD_HTTP_FETCH_MODE=open|allowlist|deny
//   AGENTD_HTTP_FETCH_ALLOWLIST=h1,h2  → exact host names (implies allowlist if mode unset)
// Explicit MODE=open always wins for lab nodes that still want free-form fetch.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HttpFetchMode {
    /// SSRF only (historical default).
    Open,
    /// Host must appear on AGENTD_HTTP_FETCH_ALLOWLIST (SSRF still applies).
    Allowlist,
    /// Hard deny — prefer openapi_* / connector tools.
    Deny,
}

fn http_fetch_mode() -> HttpFetchMode {
    if let Ok(m) = std::env::var("AGENTD_HTTP_FETCH_MODE") {
        match m.to_ascii_lowercase().as_str() {
            "open" | "off" | "disabled" => return HttpFetchMode::Open,
            "allowlist" | "allow-list" | "whitelist" => return HttpFetchMode::Allowlist,
            "deny" | "block" | "connectors" | "connectors_only" => return HttpFetchMode::Deny,
            _ => {}
        }
    }
    // Allowlist env alone selects allowlist mode.
    if let Ok(list) = std::env::var("AGENTD_HTTP_FETCH_ALLOWLIST") {
        if !list.trim().is_empty() {
            return HttpFetchMode::Allowlist;
        }
    }
    // EE signal: connectors installed → deny free-form fetch unless operator opens it.
    if matches!(
        std::env::var("AGENTD_EE_CONNECTORS").as_deref(),
        Ok("1") | Ok("true") | Ok("yes")
    ) {
        return HttpFetchMode::Deny;
    }
    HttpFetchMode::Open
}

fn http_fetch_allowlist() -> Vec<String> {
    std::env::var("AGENTD_HTTP_FETCH_ALLOWLIST")
        .unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Connector / allowlist gate *before* SSRF. Ok means proceed to ssrf_guard.
fn http_fetch_policy_gate(url: &str) -> Result<(), String> {
    match http_fetch_mode() {
        HttpFetchMode::Open => Ok(()),
        HttpFetchMode::Deny => Err(
            "http_fetch is disabled while enterprise connectors are active \
             (AGENTD_EE_CONNECTORS=1 or AGENTD_HTTP_FETCH_MODE=deny). \
             Use openapi_call / connector tools for allowlisted SaaS APIs, \
             or set AGENTD_HTTP_FETCH_MODE=open (lab) / allowlist + \
             AGENTD_HTTP_FETCH_ALLOWLIST=host1,host2."
                .into(),
        ),
        HttpFetchMode::Allowlist => {
            let list = http_fetch_allowlist();
            if list.is_empty() {
                return Err(
                    "http_fetch mode=allowlist but AGENTD_HTTP_FETCH_ALLOWLIST is empty — \
                     denying all fetches (fail closed)"
                        .into(),
                );
            }
            let host = reqwest::Url::parse(url)
                .map_err(|e| format!("invalid url: {e}"))?
                .host_str()
                .ok_or_else(|| "url has no host".to_string())?
                .to_ascii_lowercase();
            // Strip IPv6 brackets for comparison.
            let bare = host
                .strip_prefix('[')
                .and_then(|h| h.strip_suffix(']'))
                .unwrap_or(host.as_str());
            if list.iter().any(|h| h == bare || h == &host) {
                Ok(())
            } else {
                Err(format!(
                    "http_fetch host '{bare}' not on AGENTD_HTTP_FETCH_ALLOWLIST \
                     (connectors-preferred egress). Use openapi_call for catalog APIs \
                     or add the host to the allowlist."
                ))
            }
        }
    }
}

/// Return true if an IP address must not be reachable via http_fetch
/// (SSRF guard): loopback, `0.0.0.0/8`, link-local (incl. cloud metadata),
/// RFC1918 private, CGNAT/Tailscale (`100.64.0.0/10`), benchmark (`198.18.0.0/15`),
/// multicast, documentation, NAT64, and reserved ranges (`H-18`).
fn is_blocked_ip(ip: std::net::IpAddr) -> bool {
    use std::net::{IpAddr, Ipv4Addr};
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            v4.is_loopback()                                                  // 127.0.0.0/8
                || o[0] == 0                                                  // 0.0.0.0/8 ("this network" -> localhost on Linux)
                || v4.is_link_local()                                         // 169.254.0.0/16
                || v4.is_private()                                            // 10/8, 172.16/12, 192.168/16
                || (o[0] == 100 && (o[1] & 0xc0) == 64)                       // 100.64.0.0/10 CGNAT / Tailscale
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)                    // 192.0.0.0/24 IETF protocol assignments
                || (o[0] == 192 && o[1] == 0 && o[2] == 2)                    // 192.0.2.0/24 TEST-NET-1
                || (o[0] == 198 && (o[1] & 0xfe) == 18)                       // 198.18.0.0/15 benchmark
                || (o[0] == 198 && o[1] == 51 && o[2] == 100)                 // 198.51.100.0/24 TEST-NET-2
                || (o[0] == 203 && o[1] == 0 && o[2] == 113)                 // 203.0.113.0/24 TEST-NET-3
                || v4.is_multicast()                                          // 224.0.0.0/4
                || v4.is_broadcast()                                          // 255.255.255.255
                || (o[0] & 0xf0) == 240 // 240.0.0.0/4 reserved
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() || v6.is_unspecified() || v6.is_multicast() {
                return true;
            }
            // IPv4-mapped (::ffff:a.b.c.d) — check the embedded v4 address.
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_blocked_ip(IpAddr::V4(v4));
            }
            let seg = v6.segments();
            // NAT64 well-known (64:ff9b::/96) and local-use (64:ff9b:1::/48)
            if seg[0] == 0x0064 && seg[1] == 0xff9b {
                if seg[2] == 0 && seg[3] == 0 && seg[4] == 0 && seg[5] == 0 {
                    let v4 = Ipv4Addr::from(((seg[6] as u32) << 16) | (seg[7] as u32));
                    return is_blocked_ip(IpAddr::V4(v4));
                }
                if seg[2] == 1 {
                    return true;
                }
            }
            // 6to4 (2002::/16) embeds an IPv4 address in segments 1..=2.
            if seg[0] == 0x2002 {
                let v4 = Ipv4Addr::from(((seg[1] as u32) << 16) | (seg[2] as u32));
                return is_blocked_ip(IpAddr::V4(v4));
            }
            // Discard-only 100::/64 and documentation 2001:db8::/32.
            if (seg[0] == 0x0100 && seg[1] == 0 && seg[2] == 0 && seg[3] == 0)
                || (seg[0] == 0x2001 && seg[1] == 0x0db8)
            {
                return true;
            }
            // Link-local fe80::/10 and unique-local fc00::/7.
            (seg[0] & 0xffc0) == 0xfe80 || (seg[0] & 0xfe00) == 0xfc00
        }
    }
}

/// Fail closed if the set is empty or any address is non-public. Mixed
/// public+private answers are a classic rebind shape — do not return the
/// public subset.
fn vetted_socket_addrs(
    addrs: impl IntoIterator<Item = std::net::SocketAddr>,
    host: &str,
) -> Result<Vec<std::net::SocketAddr>, String> {
    let addrs: Vec<_> = addrs.into_iter().collect();
    if addrs.is_empty() {
        return Err(format!("cannot resolve host {host}"));
    }
    for sa in &addrs {
        if is_blocked_ip(sa.ip()) {
            return Err(format!(
                "blocked: {} resolves to non-public address {}",
                host,
                sa.ip()
            ));
        }
    }
    Ok(addrs)
}

/// Resolve `host` to public socket addresses only. A literal IP is checked
/// without DNS (the url crate already normalizes hex/octal/decimal IPv4).
fn resolve_public(host: &str, port: u16) -> Result<Vec<std::net::SocketAddr>, String> {
    use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
    use std::str::FromStr;

    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = IpAddr::from_str(bare) {
        if is_blocked_ip(ip) {
            return Err(format!("blocked: {ip} is a non-public address"));
        }
        return Ok(vec![SocketAddr::new(ip, port)]);
    }

    let addrs = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("cannot resolve host {host}: {e}"))?;
    vetted_socket_addrs(addrs, host)
}

/// Resolver reqwest uses for every connect, including redirect hops.
/// Same filter as [`ssrf_guard`] — a rebind cannot swap a public answer
/// for a private one between the pre-check and the socket.
struct PublicOnlyResolver;

impl reqwest::dns::Resolve for PublicOnlyResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let host = name.as_str().to_string();
        Box::pin(async move {
            match resolve_public(&host, 0) {
                Ok(addrs) => Ok(Box::new(addrs.into_iter()) as reqwest::dns::Addrs),
                Err(e) => Err(e.into()),
            }
        })
    }
}

/// Resolve a URL's host and reject it if any resolved address is in a blocked
/// range. Returns Ok(()) for public hosts. A literal IP host is checked
/// directly. Reqwest also runs [`PublicOnlyResolver`] at connect time so this
/// is the pre-check / error-message path, not the only gate.
fn ssrf_guard(url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("invalid url: {}", e))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(format!(
            "unsupported url scheme '{}': only http and https are allowed",
            parsed.scheme()
        ));
    }
    let host = parsed
        .host_str()
        .ok_or_else(|| "url has no host".to_string())?;
    let port = parsed.port_or_known_default().unwrap_or(80);
    resolve_public(host, port).map(|_| ())
}

/// Both gates on one hop: allowlist (when armed) then SSRF. Used for the
/// original URL and every 3xx target — an allowlisted host must not bounce
/// to an unlisted public host.
fn http_fetch_hop_ok(url: &str) -> Result<(), String> {
    http_fetch_policy_gate(url)?;
    ssrf_guard(url)
}

fn http_fetch(args: &Value) -> Value {
    let url = match args["url"].as_str() {
        Some(u) => u,
        None => return tool_error("url is required"),
    };
    if let Err(e) = http_fetch_hop_ok(url) {
        return tool_error(e);
    }
    let method = args["method"].as_str().unwrap_or("GET").to_uppercase();

    let client = match reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .dns_resolver(std::sync::Arc::new(PublicOnlyResolver))
        // Re-run allowlist + SSRF on every redirect hop. Policy used to vet
        // only the first URL, so an allowlisted host could 302 to any public
        // host. DNS for this client goes through PublicOnlyResolver, so a
        // rebind cannot land on a private address after the pre-check.
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 10 {
                attempt.stop()
            } else if let Err(e) = http_fetch_hop_ok(attempt.url().as_str()) {
                attempt.error(e)
            } else {
                attempt.follow()
            }
        }))
        .build()
    {
        Ok(c) => c,
        Err(e) => return tool_error(format!("client build failed: {}", e)),
    };

    let mut req = match method.as_str() {
        "GET" => client.get(url),
        "POST" => client.post(url),
        "PUT" => client.put(url),
        "DELETE" => client.delete(url),
        "PATCH" => client.patch(url),
        "HEAD" => client.head(url),
        _ => return tool_error(format!("unsupported method: {}", method)),
    };

    if let Some(headers) = args["headers"].as_object() {
        for (k, v) in headers {
            if let Some(val) = v.as_str() {
                req = req.header(k.as_str(), val);
            }
        }
    }

    if let Some(body) = args["body"].as_str() {
        req = req.body(body.to_string());
    }

    let mut resp = match req.send() {
        Ok(r) => r,
        Err(e) => return tool_error(format!("request failed: {}", e)),
    };

    let status = resp.status().as_u16();
    let resp_headers: serde_json::Map<String, Value> = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), json!(v.to_str().unwrap_or(""))))
        .collect();

    // Cap response body at 4MB by reading at most the limit (+1 to detect
    // overflow) via a streaming take, rather than buffering the whole body.
    const BODY_LIMIT: usize = 4_194_304;
    let mut body_bytes = Vec::new();
    if let Err(e) = (&mut resp)
        .take(BODY_LIMIT as u64 + 1)
        .read_to_end(&mut body_bytes)
    {
        return tool_error(format!("body read failed: {}", e));
    }
    let body_str = if body_bytes.len() > BODY_LIMIT {
        "[truncated at 4MB]".to_string()
    } else {
        String::from_utf8_lossy(&body_bytes).to_string()
    };

    tool_ok(json!({
        "status": status,
        "body": body_str,
        "headers": resp_headers
    }))
}

fn cpu_temp() -> Value {
    let thermal_base = "/sys/class/thermal";
    let zones = match fs::read_dir(thermal_base) {
        Ok(r) => r,
        Err(e) => return tool_error(format!("cannot read thermal zones: {}", e)),
    };

    let mut readings = Vec::new();
    for entry in zones.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("thermal_zone") {
            continue;
        }
        let temp_path = entry.path().join("temp");
        let type_path = entry.path().join("type");

        let raw = match fs::read_to_string(&temp_path) {
            Ok(s) => s.trim().to_string(),
            Err(_) => continue,
        };
        let sensor_type = fs::read_to_string(&type_path)
            .unwrap_or_default()
            .trim()
            .to_string();

        if let Ok(millideg) = raw.parse::<i64>() {
            readings.push(json!({
                "sensor": if sensor_type.is_empty() { name } else { sensor_type },
                "temp_c": millideg as f64 / 1000.0
            }));
        }
    }

    if readings.is_empty() {
        return tool_error("no thermal zones found");
    }

    // Primary is usually the first / highest
    let primary = readings[0].clone();
    tool_ok(json!({
        "temp_c": primary["temp_c"],
        "sensor": primary["sensor"],
        "all_zones": readings
    }))
}

/// Kernel pseudo-filesystems excluded from disk-usage reports. Matched at a path-
/// component boundary so a real mount like `/devel` or `/system` isn't dropped by a
/// bare prefix (the bug this replaces: `"/devel".starts_with("/dev")` was `true`).
fn is_pseudo_mount(m: &str) -> bool {
    m == "none"
        || ["/proc", "/sys", "/dev", "/run"]
            .iter()
            .any(|p| m == *p || m.starts_with(&format!("{p}/")))
}

/// The mountpoint whose filesystem actually holds `fp`: the LONGEST candidate that is
/// `fp` itself or a parent of it at a component boundary. So `/home` beats `/` for
/// `/home/x`, and `/dev` never false-matches `/devel`. (Was a bare `starts_with`,
/// which matched every ancestor mount at once.)
fn best_mount_for<'a>(mounts: &[&'a str], fp: &str) -> Option<&'a str> {
    mounts
        .iter()
        .copied()
        .filter(|m| {
            *m == "/" || fp == *m || fp.starts_with(&format!("{}/", m.trim_end_matches('/')))
        })
        .max_by_key(|m| m.len())
}

fn disk_usage(args: &Value) -> Value {
    let filter_path = args["path"].as_str();

    let mounts_raw = match fs::read_to_string("/proc/mounts") {
        Ok(s) => s,
        Err(e) => return tool_error(format!("cannot read /proc/mounts: {}", e)),
    };

    // Real (non-pseudo) mountpoints, in /proc/mounts order.
    let mounts: Vec<&str> = mounts_raw
        .lines()
        .filter_map(|l| l.split_whitespace().nth(1))
        .filter(|m| !is_pseudo_mount(m))
        .collect();

    let mut results = Vec::new();
    if let Some(fp) = filter_path {
        // Report only the single filesystem that holds fp (the longest match) — not
        // every ancestor mount.
        if let Some(best) = best_mount_for(&mounts, fp) {
            if let Some(stat) = statvfs(best) {
                results.push(stat);
            }
        }
    } else {
        for m in &mounts {
            if let Some(stat) = statvfs(m) {
                results.push(stat);
            }
        }
        if results.is_empty() {
            // Fallback: just do /
            if let Some(stat) = statvfs("/") {
                results.push(stat);
            }
        }
    }

    tool_ok(json!(results))
}

fn statvfs(path: &str) -> Option<Value> {
    // Use `df` command as a portable alternative to calling statvfs syscall directly
    let out = Command::new("df")
        .arg("-B1")
        .arg("--output=source,target,size,used,avail,pcent")
        .arg(path)
        .output()
        .ok()?;

    let text = String::from_utf8_lossy(&out.stdout);
    let mut lines = text.lines().skip(1); // skip header
    let line = lines.next()?;
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 6 {
        return None;
    }

    let total: u64 = parts[2].parse().unwrap_or(0);
    let used: u64 = parts[3].parse().unwrap_or(0);
    let free: u64 = parts[4].parse().unwrap_or(0);
    let pct = parts[5].trim_end_matches('%').parse::<f64>().unwrap_or(0.0);

    Some(json!({
        "mount": parts[1],
        "total_gb": (total as f64) / 1e9,
        "used_gb": (used as f64) / 1e9,
        "free_gb": (free as f64) / 1e9,
        "pct": pct
    }))
}

fn memory_info() -> Value {
    let raw = match fs::read_to_string("/proc/meminfo") {
        Ok(s) => s,
        Err(e) => return tool_error(format!("cannot read /proc/meminfo: {}", e)),
    };

    let mut map = std::collections::HashMap::new();
    for line in raw.lines() {
        let mut parts = line.splitn(2, ':');
        if let (Some(key), Some(val)) = (parts.next(), parts.next()) {
            let kb: u64 = val
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
            map.insert(key.trim().to_string(), kb);
        }
    }

    let total = *map.get("MemTotal").unwrap_or(&0);
    let available = *map.get("MemAvailable").unwrap_or(&0);
    let swap_total = *map.get("SwapTotal").unwrap_or(&0);
    let swap_free = *map.get("SwapFree").unwrap_or(&0);

    tool_ok(json!({
        "total_mb": total / 1024,
        "available_mb": available / 1024,
        "used_mb": (total - available) / 1024,
        "swap_used_mb": (swap_total - swap_free) / 1024
    }))
}

fn uptime() -> Value {
    let raw = match fs::read_to_string("/proc/uptime") {
        Ok(s) => s,
        Err(e) => return tool_error(format!("cannot read /proc/uptime: {}", e)),
    };
    let uptime_secs: f64 = raw
        .split_whitespace()
        .next()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0.0);

    let loadavg = match fs::read_to_string("/proc/loadavg") {
        Ok(s) => s,
        Err(e) => return tool_error(format!("cannot read /proc/loadavg: {}", e)),
    };
    let parts: Vec<&str> = loadavg.split_whitespace().collect();
    let load1: f64 = parts.first().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let load5: f64 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let load15: f64 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0.0);

    tool_ok(json!({
        "uptime_secs": uptime_secs as u64,
        "load_avg_1": load1,
        "load_avg_5": load5,
        "load_avg_15": load15
    }))
}

fn notify(args: &Value) -> Value {
    let message = match args["message"].as_str() {
        Some(m) => m.to_string(),
        None => return tool_error("message is required"),
    };
    let title = args["title"].as_str().unwrap_or("ApexOS").to_string();
    let tts_skip = args["tts"].as_bool().map(|b| !b).unwrap_or(false);

    let mut fired: Vec<String> = Vec::new();
    let mut failed: Vec<Value> = Vec::new();

    // 1. JSONL log — always, unconditional
    {
        use std::io::Write as IoWrite;
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let entry = json!({"ts": ts, "title": title, "message": message});
        match std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("/var/lib/agentd/notifications.jsonl")
        {
            Ok(mut f) => {
                let _ = writeln!(f, "{}", entry);
                fired.push("jsonl".into());
            }
            Err(e) => {
                failed.push(json!({"surface": "jsonl", "error": e.to_string()}));
            }
        }
    }

    // 2. notify-send toast (kiosk display) — reap in background so we never leak <defunct> (`L-07`).
    if let Ok(mut child) = Command::new("notify-send")
        .arg("--")
        .arg(&title)
        .arg(&message)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
    {
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
    fired.push("notify-send".into());

    // 3. TTS — piper if PIPER_MODEL env set, else espeak-ng (via --stdin so leading '-' cannot inject flags)
    if !tts_skip {
        let tts_ok = if let Ok(model) = std::env::var("PIPER_MODEL") {
            // Pass message via env var to avoid shell quoting issues
            Command::new("/bin/sh")
                .arg("-c")
                .arg("echo \"$_TTS\" | piper --model \"$_MODEL\" --output-raw | aplay -q -r 22050 -f S16_LE -t raw -")
                .env("_TTS", &message)
                .env("_MODEL", &model)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        } else {
            use std::io::Write as _;
            Command::new("espeak-ng")
                .args(["-s", "145", "--stdin"])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .and_then(|mut c| {
                    if let Some(mut sin) = c.stdin.take() {
                        let _ = sin.write_all(message.as_bytes());
                    }
                    c.wait()
                })
                .map(|s| s.success())
                .unwrap_or(false)
        };

        if tts_ok {
            fired.push("tts".into());
        } else {
            failed.push(
                json!({"surface": "tts", "error": "espeak-ng/piper unavailable or audio error"}),
            );
        }
    }

    // 4. ntfy.sh — only if NTFY_TOPIC env present
    if let Ok(topic) = std::env::var("NTFY_TOPIC") {
        let ntfy_url = format!("https://ntfy.sh/{}", topic);
        if let Ok(client) = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
        {
            match client
                .post(&ntfy_url)
                .header("Title", title.as_str())
                .body(message.clone())
                .send()
            {
                Ok(r) if r.status().is_success() => fired.push("ntfy".into()),
                Ok(r) => {
                    failed.push(json!({"surface": "ntfy", "error": format!("HTTP {}", r.status())}))
                }
                Err(e) => failed.push(json!({"surface": "ntfy", "error": e.to_string()})),
            }
        }
    }

    // 5. Telegram — only if BOT_TOKEN + CHAT_ID env present (repo-portable)
    if let (Ok(token), Ok(chat_id)) = (
        std::env::var("TELEGRAM_BOT_TOKEN"),
        std::env::var("TELEGRAM_CHAT_ID"),
    ) {
        let tg_url = format!("https://api.telegram.org/bot{}/sendMessage", token);
        if let Ok(client) = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(10))
            .build()
        {
            match client
                .post(&tg_url)
                .json(&json!({
                    "chat_id": chat_id,
                    "text": format!("*{}*\n{}", title, message),
                    "parse_mode": "Markdown"
                }))
                .send()
            {
                Ok(r) if r.status().is_success() => fired.push("telegram".into()),
                Ok(r) => failed
                    .push(json!({"surface": "telegram", "error": format!("HTTP {}", r.status())})),
                Err(e) => failed.push(json!({"surface": "telegram", "error": e.to_string()})),
            }
        }
    }

    tool_ok(json!({
        "surfaces_fired": fired,
        "surfaces_failed": failed,
    }))
}

// ─── Audio tools ──────────────────────────────────────────────────────────────

/// Run a command with a 60s timeout + process-group kill (`M-16`) and return
/// `(stdout, stderr, success)`.
fn cmd_capture(prog: &str, args: &[&str]) -> (String, String, bool) {
    use std::os::unix::process::CommandExt;
    let mut command = Command::new(prog);
    command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let child = match command.spawn() {
        Ok(c) => c,
        Err(e) => return (String::new(), e.to_string(), false),
    };
    let pgid = child.id() as i32;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(child.wait_with_output());
    });
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(Ok(o)) => (
            String::from_utf8_lossy(&o.stdout).to_string(),
            String::from_utf8_lossy(&o.stderr).to_string(),
            o.status.success(),
        ),
        Ok(Err(e)) => (String::new(), e.to_string(), false),
        Err(_) => {
            if pgid > 1 {
                unsafe {
                    libc::kill(-pgid, libc::SIGKILL);
                }
            }
            (String::new(), format!("{prog} timed out after 60s"), false)
        }
    }
}

/// Extract the last JSON object `{...}` from a string (ffmpeg embeds JSON in log output).
fn extract_json_from_text(text: &str) -> Option<Value> {
    let start = text.rfind('{')?;
    let mut depth = 0usize;
    let mut end = start;
    for (i, c) in text[start..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = start + i + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    serde_json::from_str(&text[start..end]).ok()
}

/// Core analysis — returns a plain JSON object or an error string.
fn audio_analyze_inner(path: &str) -> Result<Value, String> {
    // 1. ffprobe: streams + format
    let (probe_out, _, probe_ok) = cmd_capture(
        "ffprobe",
        &[
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_streams",
            "-show_format",
            path,
        ],
    );
    if !probe_ok {
        return Err(format!("ffprobe failed on {path}"));
    }
    let probe: Value =
        serde_json::from_str(&probe_out).map_err(|e| format!("ffprobe parse: {e}"))?;

    let format = probe["format"]["format_name"]
        .as_str()
        .unwrap_or("")
        .split(',')
        .next()
        .unwrap_or("")
        .to_string();
    let duration_s: f64 = probe["format"]["duration"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.0);
    let bit_rate: u64 = probe["format"]["bit_rate"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let stream0 = &probe["streams"][0];
    let sample_rate: u32 = stream0["sample_rate"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let channels: u32 = stream0["channels"].as_u64().unwrap_or(0) as u32;

    // 2. loudnorm measurement (stderr JSON)
    let (_, ln_stderr, _) = cmd_capture(
        "ffmpeg",
        &[
            "-i",
            path,
            "-af",
            "loudnorm=print_format=json",
            "-f",
            "null",
            "-",
        ],
    );

    let ln = extract_json_from_text(&ln_stderr).unwrap_or_default();
    let lufs_integrated: f64 = ln["input_i"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(-99.0);

    // 3. volumedetect for peak + RMS
    let (_, vd_stderr, _) = cmd_capture(
        "ffmpeg",
        &["-i", path, "-af", "volumedetect", "-f", "null", "-"],
    );
    let peak_db = parse_af_value(&vd_stderr, "max_volume").unwrap_or(-99.0);
    let rms_db = parse_af_value(&vd_stderr, "mean_volume").unwrap_or(-99.0);

    // 4. silencedetect for tail/head silence
    let (_, sd_stderr, _) = cmd_capture(
        "ffmpeg",
        &[
            "-i",
            path,
            "-af",
            "silencedetect=noise=-50dB:d=0.5",
            "-f",
            "null",
            "-",
        ],
    );
    let (silence_start_s, silence_end_s) = parse_silence(&sd_stderr, duration_s);

    let has_clipping = peak_db > -0.1;
    let dc_offset = ln["input_offset"]
        .as_str()
        .and_then(|s| s.parse::<f64>().ok())
        .map(|v| v.abs())
        .unwrap_or(0.0);

    Ok(json!({
        "duration_s":       duration_s,
        "sample_rate":      sample_rate,
        "channels":         channels,
        "format":           format,
        "bit_rate":         bit_rate,
        "peak_db":          peak_db,
        "rms_db":           rms_db,
        "lufs_integrated":  lufs_integrated,
        "silence_start_s":  silence_start_s,
        "silence_end_s":    silence_end_s,
        "has_clipping":     has_clipping,
        "dc_offset":        dc_offset,
    }))
}

/// Parse `key: value` float from ffmpeg volumedetect/astats stderr.
fn parse_af_value(text: &str, key: &str) -> Option<f64> {
    for line in text.lines() {
        if line.contains(key) {
            let after_colon = line.split_once(':')?.1;
            let val_str = after_colon.split_whitespace().next()?;
            return val_str.parse().ok();
        }
    }
    None
}

/// Parse silence start and end times from silencedetect stderr.
/// Returns (silence_start_s, silence_end_s) where silence_end_s is seconds of
/// trailing silence (from end of file) and silence_start_s is leading silence.
fn parse_silence(text: &str, duration_s: f64) -> (f64, f64) {
    let mut first_end: Option<f64> = None; // first silence_end = end of leading silence
    let mut last_start: Option<f64> = None; // last silence_start = start of trailing silence

    for line in text.lines() {
        if line.contains("silence_start:") {
            if let Some(v) = line
                .split("silence_start:")
                .nth(1)
                .and_then(|s| s.split_whitespace().next())
                .and_then(|s| s.parse::<f64>().ok())
            {
                last_start = Some(v);
            }
        }
        if line.contains("silence_end:") {
            if let Some(v) = line
                .split("silence_end:")
                .nth(1)
                .and_then(|s| s.split_whitespace().next())
                .and_then(|s| s.parse::<f64>().ok())
            {
                if first_end.is_none() {
                    first_end = Some(v);
                }
            }
        }
    }

    let silence_start_s = first_end.unwrap_or(0.0);
    let silence_end_s = last_start
        .map(|start| (duration_s - start).max(0.0))
        .unwrap_or(0.0);

    (silence_start_s, silence_end_s)
}

/// Confine an audio tool's input (read) + output (write) paths to the workspace,
/// returning canonical path strings for ffmpeg — or a clear tool error. Roots a
/// relative path in the (per-agent) workspace and turns an out-of-workspace target
/// into a readable "outside workspace" message instead of an opaque ffmpeg EROFS
/// under the read-only systemd sandbox (ProtectSystem=strict). (#6)
fn confine_audio_io(in_path: &str, out_path: &str) -> Result<(String, String), Value> {
    let i = confine(in_path, false).map_err(tool_error)?;
    let o = confine(out_path, true).map_err(tool_error)?;
    Ok((
        i.to_string_lossy().into_owned(),
        o.to_string_lossy().into_owned(),
    ))
}

fn audio_analyze(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path is required"),
    };
    // Confine the read to the workspace (+ read allowlist); roots a relative path.
    let path = match confine(path, false) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    match audio_analyze_inner(&path.to_string_lossy()) {
        Ok(stats) => tool_ok(stats),
        Err(e) => tool_error(e),
    }
}

fn audio_trim_silence(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path required"),
    };
    let out = match args["output_path"].as_str() {
        Some(p) => p,
        None => return tool_error("output_path required"),
    };
    let (path, out) = match confine_audio_io(path, out) {
        Ok(v) => v,
        Err(e) => return e,
    };

    let trim_start = args["start"].as_bool().unwrap_or(true);
    let trim_end = args["end"].as_bool().unwrap_or(true);
    let thresh_db = args["threshold_db"].as_f64().unwrap_or(-50.0);
    let min_ms = args["min_silence_ms"].as_f64().unwrap_or(500.0);
    let min_dur = min_ms / 1000.0;

    let mut parts: Vec<String> = Vec::new();
    if trim_start {
        parts.push(format!(
            "silenceremove=start_periods=1:start_threshold={thresh_db}dB:start_duration={min_dur}"
        ));
    }
    if trim_end {
        parts.push(format!(
            "silenceremove=stop_periods=-1:stop_threshold={thresh_db}dB:stop_duration={min_dur}"
        ));
    }
    if parts.is_empty() {
        return tool_error("at least one of start or end must be true");
    }

    let filter = parts.join(",");
    let (_, stderr, ok) = cmd_capture("ffmpeg", &["-y", "-i", &path, "-af", &filter, &out]);
    if ok {
        tool_ok(json!({ "output_path": out }))
    } else {
        tool_error(format!(
            "ffmpeg error: {}",
            stderr.lines().last().unwrap_or("")
        ))
    }
}

fn audio_normalize(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path required"),
    };
    let out = match args["output_path"].as_str() {
        Some(p) => p,
        None => return tool_error("output_path required"),
    };
    let (path, out) = match confine_audio_io(path, out) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let target_lufs = args["target_lufs"].as_f64().unwrap_or(-14.0);
    let true_peak = args["true_peak"].as_f64().unwrap_or(-2.0);

    // Pass 1: measure
    let filter1 = format!("loudnorm=I={target_lufs}:TP={true_peak}:LRA=11:print_format=json");
    let (_, stderr1, _) = cmd_capture("ffmpeg", &["-i", &path, "-af", &filter1, "-f", "null", "-"]);

    let measured = extract_json_from_text(&stderr1).unwrap_or_default();
    let mi = measured["input_i"].as_str().unwrap_or("-70");
    let mtp = measured["input_tp"].as_str().unwrap_or("-99");
    let mlra = measured["input_lra"].as_str().unwrap_or("7");
    let mth = measured["input_thresh"].as_str().unwrap_or("-80");
    let off = measured["target_offset"].as_str().unwrap_or("0");

    // Pass 2: apply
    let filter2 = format!(
        "loudnorm=I={target_lufs}:TP={true_peak}:LRA=11:measured_I={mi}:measured_TP={mtp}:measured_LRA={mlra}:measured_thresh={mth}:offset={off}:linear=true"
    );
    let (_, stderr2, ok) = cmd_capture("ffmpeg", &["-y", "-i", &path, "-af", &filter2, &out]);

    if ok {
        tool_ok(json!({ "output_path": out, "measured_lufs": mi, "measured_peak": mtp }))
    } else {
        tool_error(format!(
            "ffmpeg error: {}",
            stderr2.lines().last().unwrap_or("")
        ))
    }
}

fn audio_peak_limit(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path required"),
    };
    let out = match args["output_path"].as_str() {
        Some(p) => p,
        None => return tool_error("output_path required"),
    };
    let (path, out) = match confine_audio_io(path, out) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let limit_db = args["limit_db"].as_f64().unwrap_or(-1.0);

    // Convert dBFS to linear (alimiter limit is linear 0..1)
    let limit_linear = 10f64.powf(limit_db / 20.0);
    let filter = format!(
        "alimiter=limit={limit_linear:.4}:level_in=1:level_out=1:attack=5:release=50:asc=1"
    );

    let (_, stderr, ok) = cmd_capture("ffmpeg", &["-y", "-i", &path, "-af", &filter, &out]);
    if ok {
        tool_ok(json!({ "output_path": out }))
    } else {
        tool_error(format!(
            "ffmpeg error: {}",
            stderr.lines().last().unwrap_or("")
        ))
    }
}

fn audio_trim(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path required"),
    };
    let out = match args["output_path"].as_str() {
        Some(p) => p,
        None => return tool_error("output_path required"),
    };
    let (path, out) = match confine_audio_io(path, out) {
        Ok(v) => v,
        Err(e) => return e,
    };
    let start = args["start_s"].as_f64().unwrap_or(0.0);
    let end = match args["end_s"].as_f64() {
        Some(e) => e,
        None => return tool_error("end_s required"),
    };

    let start_str = format!("{start:.3}");
    let end_str = format!("{end:.3}");
    // -c copy avoids re-encode; -ss/-to after -i for sample-accurate trim
    let (_, stderr, ok) = cmd_capture(
        "ffmpeg",
        &[
            "-y", "-i", &path, "-ss", &start_str, "-to", &end_str, "-c", "copy", &out,
        ],
    );
    if ok {
        tool_ok(json!({ "output_path": out }))
    } else {
        tool_error(format!(
            "ffmpeg error: {}",
            stderr.lines().last().unwrap_or("")
        ))
    }
}

fn audio_clean(args: &Value) -> Value {
    let path = match args["path"].as_str() {
        Some(p) => p,
        None => return tool_error("path required"),
    };
    let target_lufs = args["target_lufs"].as_f64().unwrap_or(-14.0);
    let thresh_db = args["silence_threshold_db"].as_f64().unwrap_or(-50.0);

    // Confine the input (read); a relative path roots in the (per-agent) workspace.
    let path = match confine(path, false) {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(e) => return tool_error(e),
    };

    // Output: explicit output_path, else <stem>_clean.<ext> beside the (confined)
    // input. Either way confine it (write) → a clear "outside workspace" error, never
    // an opaque ffmpeg EROFS under the read-only sandbox.
    let out_raw = match args["output_path"].as_str() {
        Some(p) => p.to_string(),
        None => {
            let p = std::path::Path::new(&path);
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("track");
            let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("mp3");
            let dir = p.parent().and_then(|d| d.to_str()).unwrap_or(".");
            format!("{dir}/{stem}_clean.{ext}")
        }
    };
    let out = match confine(&out_raw, true) {
        Ok(p) => p.to_string_lossy().into_owned(),
        Err(e) => return tool_error(e),
    };

    // Analyze original
    let stats_before = match audio_analyze_inner(&path) {
        Ok(s) => s,
        Err(e) => return tool_error(format!("analyze failed: {e}")),
    };

    let peak_db = stats_before["peak_db"].as_f64().unwrap_or(-99.0);
    let lufs = stats_before["lufs_integrated"].as_f64().unwrap_or(-99.0);
    let silence_end_s = stats_before["silence_end_s"].as_f64().unwrap_or(0.0);

    let mut ops_applied: Vec<&str> = Vec::new();
    let mut current_input = path.clone();
    let mut tmp_files: Vec<String> = Vec::new();

    static AUDIO_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = AUDIO_TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp_dir = std::env::temp_dir().join(format!(
        "apex_audio_{}_{}_{}",
        std::process::id(),
        stamp,
        seq
    ));
    {
        use std::os::unix::fs::DirBuilderExt;
        if let Err(e) = std::fs::DirBuilder::new().mode(0o700).create(&tmp_dir) {
            return tool_error(format!("failed to create audio temp dir: {e}"));
        }
    }

    // Step 1: trim trailing silence if > 0.3s
    if silence_end_s > 0.3 {
        let tmp = tmp_dir.join("trim.mp3").to_string_lossy().into_owned();
        let min_dur = 0.5f64;
        let filter = format!(
            "silenceremove=stop_periods=-1:stop_threshold={thresh_db}dB:stop_duration={min_dur}"
        );
        let (_, _, ok) = cmd_capture(
            "ffmpeg",
            &["-y", "-i", &current_input, "-af", &filter, &tmp],
        );
        if ok {
            tmp_files.push(tmp.clone());
            current_input = tmp;
            ops_applied.push("trim_silence");
        }
    }

    // Step 2: normalize if LUFS outside [target-2, target+1]
    if lufs < target_lufs - 2.0 || lufs > target_lufs + 1.0 {
        let tmp = tmp_dir.join("norm.mp3").to_string_lossy().into_owned();
        // Pass 1
        let f1 = format!("loudnorm=I={target_lufs}:TP=-2:LRA=11:print_format=json");
        let (_, stderr1, _) = cmd_capture(
            "ffmpeg",
            &["-i", &current_input, "-af", &f1, "-f", "null", "-"],
        );
        let measured = extract_json_from_text(&stderr1).unwrap_or_default();
        let mi = measured["input_i"].as_str().unwrap_or("-70");
        let mtp = measured["input_tp"].as_str().unwrap_or("-99");
        let mlra = measured["input_lra"].as_str().unwrap_or("7");
        let mth = measured["input_thresh"].as_str().unwrap_or("-80");
        let off = measured["target_offset"].as_str().unwrap_or("0");
        // Pass 2
        let f2 = format!(
            "loudnorm=I={target_lufs}:TP=-2:LRA=11:measured_I={mi}:measured_TP={mtp}:measured_LRA={mlra}:measured_thresh={mth}:offset={off}:linear=true"
        );
        let (_, _, ok) = cmd_capture("ffmpeg", &["-y", "-i", &current_input, "-af", &f2, &tmp]);
        if ok {
            tmp_files.push(tmp.clone());
            current_input = tmp;
            ops_applied.push("normalize");
        }
    }

    // Step 3: peak limit if peak > -1 dB
    if peak_db > -1.0 {
        let tmp = tmp_dir.join("lim.mp3").to_string_lossy().into_owned();
        let limit_linear = 10f64.powf(-1.0f64 / 20.0);
        let filter = format!(
            "alimiter=limit={limit_linear:.4}:level_in=1:level_out=1:attack=5:release=50:asc=1"
        );
        let (_, _, ok) = cmd_capture(
            "ffmpeg",
            &["-y", "-i", &current_input, "-af", &filter, &tmp],
        );
        if ok {
            tmp_files.push(tmp.clone());
            current_input = tmp;
            ops_applied.push("peak_limit");
        }
    }

    // Copy final result to output path
    if current_input != out {
        let (_, stderr, ok) =
            cmd_capture("ffmpeg", &["-y", "-i", &current_input, "-c", "copy", &out]);
        if !ok {
            let _ = std::fs::remove_dir_all(&tmp_dir);
            return tool_error(format!(
                "final copy failed: {}",
                stderr.lines().last().unwrap_or("")
            ));
        }
    }

    // Cleanup isolated 0700 tmp dir
    let _ = std::fs::remove_dir_all(&tmp_dir);

    // Analyze output
    let stats_after = audio_analyze_inner(&out).unwrap_or_default();

    tool_ok(json!({
        "output_path":  out,
        "ops_applied":  ops_applied,
        "stats_before": stats_before,
        "stats_after":  stats_after,
    }))
}

// ─── GPIO ─────────────────────────────────────────────────────────────────────

// Pins reserved by default — I2C bus 1 (sensor head) + HAT EEPROM
const GPIO_RESERVED: &[(u32, &str)] = &[
    (0, "I2C ID EEPROM (HAT standard)"),
    (1, "I2C ID EEPROM (HAT standard)"),
    (2, "I2C1 SDA — sensor head (BME688/MLX90640)"),
    (3, "I2C1 SCL — sensor head (BME688/MLX90640)"),
    (27, "HAT ID EEPROM SD"),
    (28, "HAT ID EEPROM SC"),
];

fn gpio_reserved_check(gpio: u32) -> Option<&'static str> {
    // Allow override via APEX_GPIO_RESERVED=none env var
    if std::env::var("APEX_GPIO_RESERVED").as_deref() == Ok("none") {
        return None;
    }
    GPIO_RESERVED
        .iter()
        .find(|(n, _)| *n == gpio)
        .map(|(_, reason)| *reason)
}

fn gpio_detect_model() -> String {
    std::fs::read_to_string("/proc/device-tree/model")
        .unwrap_or_default()
        .trim_matches('\0')
        .trim()
        .to_string()
}

fn gpio_chip_path() -> String {
    if gpio_detect_model().contains("Raspberry Pi 5") {
        "/dev/gpiochip4".to_string()
    } else {
        "/dev/gpiochip0".to_string()
    }
}

// Returns the sysfs GPIO base number for the main 40-pin header chip.
// Pi 5: gpiochip4 → base 512. Pi 3/4: gpiochip0 → base 0.
fn gpio_sysfs_base() -> u32 {
    let chip = gpio_chip_path();
    let name = chip.trim_start_matches("/dev/");
    std::fs::read_to_string(format!("/sys/class/gpio/{}/base", name))
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
        .unwrap_or(0)
}

/// Export a GPIO via sysfs. Returns `(path, newly_exported)` — `newly_exported`
/// is true only when this call created the export (the pin wasn't already up), so
/// a caller can clean up exactly what it opened and leave a pin already in use alone.
fn gpio_sysfs_export(gpio: u32) -> Result<(String, bool), String> {
    let sysfs_n = gpio_sysfs_base() + gpio;
    let path = format!("/sys/class/gpio/gpio{}", sysfs_n);
    let already = std::path::Path::new(&path).exists();
    if !already {
        std::fs::write("/sys/class/gpio/export", sysfs_n.to_string())
            .map_err(|e| format!("export GPIO {}: {}", gpio, e))?;
        // Small settle delay after export
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    Ok((path, !already))
}

/// Release a GPIO sysfs export (best-effort — cleanup, never the operation's result).
fn gpio_sysfs_unexport(gpio: u32) {
    let sysfs_n = gpio_sysfs_base() + gpio;
    let _ = std::fs::write("/sys/class/gpio/unexport", sysfs_n.to_string());
}

/// Max pulse width. A "pulse" is a brief signal; the MCP server dispatches tools on
/// a single synchronous thread, so an unbounded `duration_ms` would block every other
/// tool call for that long. Clamp it.
const GPIO_PULSE_MAX_MS: u64 = 5_000;

fn clamp_pulse_ms(raw: u64) -> u64 {
    raw.min(GPIO_PULSE_MAX_MS)
}

fn gpio_info() -> Value {
    let model = gpio_detect_model();
    let chip = gpio_chip_path();
    let base = gpio_sysfs_base();
    let gpioget_ok = std::process::Command::new("gpioget")
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    let reserved: Vec<_> = GPIO_RESERVED
        .iter()
        .map(|(n, r)| json!({ "gpio": n, "reason": r }))
        .collect();
    tool_ok(json!({
        "model":           model,
        "chip":            chip,
        "sysfs_base":      base,
        "gpioget_available": gpioget_ok,
        "reserved_pins":   reserved,
        "note": "Set APEX_GPIO_RESERVED=none to bypass reserved-pin checks (unsafe with sensor head)"
    }))
}

fn gpio_read(args: &Value) -> Value {
    let gpio = match args["gpio"].as_u64() {
        Some(n) => n as u32,
        None => return tool_error("gpio required"),
    };
    if let Some(reason) = gpio_reserved_check(gpio) {
        return tool_error(format!("GPIO {} is reserved: {}", gpio, reason));
    }
    let chip = gpio_chip_path();
    let offset = gpio.to_string();
    let (stdout, stderr, ok) = cmd_capture("gpioget", &[&chip, &offset]);
    if !ok {
        return tool_error(format!("gpioget failed: {}", stderr.trim()));
    }
    let value: u8 = stdout.trim().parse().unwrap_or(0);
    tool_ok(json!({ "gpio": gpio, "value": value }))
}

fn gpio_write(args: &Value) -> Value {
    let gpio = match args["gpio"].as_u64() {
        Some(n) => n as u32,
        None => return tool_error("gpio required"),
    };
    let value = match args["value"].as_u64() {
        Some(n) if n <= 1 => n as u8,
        Some(_) => return tool_error("value must be 0 or 1"),
        None => return tool_error("value required"),
    };
    if let Some(reason) = gpio_reserved_check(gpio) {
        return tool_error(format!("GPIO {} is reserved: {}", gpio, reason));
    }
    // gpio_write leaves the pin exported on purpose — the driven value must persist.
    let path = match gpio_sysfs_export(gpio) {
        Ok((p, _)) => p,
        Err(e) => return tool_error(e),
    };
    if let Err(e) = std::fs::write(format!("{}/direction", path), "out") {
        return tool_error(format!("set direction: {}", e));
    }
    if let Err(e) = std::fs::write(format!("{}/value", path), value.to_string()) {
        return tool_error(format!("write value: {}", e));
    }
    tool_ok(json!({ "gpio": gpio, "value": value, "ok": true }))
}

fn gpio_pulse(args: &Value) -> Value {
    let gpio = match args["gpio"].as_u64() {
        Some(n) => n as u32,
        None => return tool_error("gpio required"),
    };
    let duration_ms = clamp_pulse_ms(args["duration_ms"].as_u64().unwrap_or(100));
    if let Some(reason) = gpio_reserved_check(gpio) {
        return tool_error(format!("GPIO {} is reserved: {}", gpio, reason));
    }
    let (path, newly_exported) = match gpio_sysfs_export(gpio) {
        Ok(p) => p,
        Err(e) => return tool_error(e),
    };
    let val_path = format!("{}/value", path);
    // Drive high → hold → drive low, propagating any write failure (a swallowed
    // "drive low" error could leave the pin stuck high while reporting success).
    let result: Result<(), String> = (|| {
        std::fs::write(format!("{}/direction", path), "out")
            .map_err(|e| format!("set direction: {}", e))?;
        std::fs::write(&val_path, "1").map_err(|e| format!("drive high: {}", e))?;
        std::thread::sleep(std::time::Duration::from_millis(duration_ms));
        std::fs::write(&val_path, "0").map_err(|e| format!("drive low: {}", e))?;
        Ok(())
    })();
    // Release the export iff we created it (don't disturb a pin held by gpio_write).
    if newly_exported {
        gpio_sysfs_unexport(gpio);
    }
    match result {
        Ok(()) => tool_ok(json!({ "gpio": gpio, "duration_ms": duration_ms, "ok": true })),
        Err(e) => tool_error(e),
    }
}

// Find the sysfs pwmchipN path and channel for a given BCM GPIO.
// Pi 5 (RP1): GPIO 12→ch0, 13→ch1, 18→ch2, 19→ch3 under the RP1 PWM chip.
// Pi 4 (BCM2711): GPIO 12→ch0, 13→ch1, 18→ch0, 19→ch1 under pwmchip0.
// Returns (chip_path, channel) or an error string.
fn pwm_chip_for_gpio(gpio: u32) -> Result<(String, u32), String> {
    let pi5 = gpio_detect_model().contains("Raspberry Pi 5");
    let channel = match (pi5, gpio) {
        (true, 12) => 0,
        (true, 13) => 1,
        (true, 18) => 2,
        (true, 19) => 3,
        (false, 12) | (false, 18) => 0,
        (false, 13) | (false, 19) => 1,
        _ => {
            return Err(format!(
                "GPIO {} does not support hardware PWM (use 12, 13, 18, or 19)",
                gpio
            ))
        }
    };
    // Scan /sys/class/pwm/ for a chip that has enough channels
    let pwm_dir = std::path::Path::new("/sys/class/pwm");
    if !pwm_dir.exists() {
        return Err("PWM sysfs not available — add dtoverlay=pwm-2chan to /boot/firmware/config.txt and reboot".to_string());
    }
    let entries: Vec<_> = std::fs::read_dir(pwm_dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_name().to_string_lossy().starts_with("pwmchip"))
        .collect();
    if entries.is_empty() {
        return Err(
            "no PWM chips found — add dtoverlay=pwm-2chan to /boot/firmware/config.txt and reboot"
                .to_string(),
        );
    }
    // On Pi 5, the RP1 PWM chip has 4 channels; on Pi 4 it has 2.
    // Pick the chip with enough channels.
    let needed = channel + 1;
    for entry in &entries {
        let chip_path = entry.path().to_string_lossy().to_string();
        let npwm_path = format!("{}/npwm", chip_path);
        if let Ok(n) =
            std::fs::read_to_string(&npwm_path).map(|s| s.trim().parse::<u32>().unwrap_or(0))
        {
            if n >= needed {
                return Ok((chip_path, channel));
            }
        }
    }
    // Fallback: use the first chip
    let chip_path = entries[0].path().to_string_lossy().to_string();
    Ok((chip_path, channel))
}

fn pwm_set(gpio: u32, freq_hz: f64, duty_pct: f64) -> Result<(), String> {
    if !freq_hz.is_finite() || !(1.0..=1_000_000.0).contains(&freq_hz) {
        return Err("freq_hz must be finite and between 1 Hz and 1,000,000 Hz".to_string());
    }
    let (chip_path, channel) = pwm_chip_for_gpio(gpio)?;
    let export_path = format!("{}/export", chip_path);
    let pwm_path = format!("{}/pwm{}", chip_path, channel);

    // Export channel if not already exported
    if !std::path::Path::new(&pwm_path).exists() {
        std::fs::write(&export_path, channel.to_string())
            .map_err(|e| format!("PWM export: {}", e))?;
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // Disable before changing period (kernel requirement)
    let _ = std::fs::write(format!("{}/enable", pwm_path), "0");

    let period_ns = (1_000_000_000.0 / freq_hz) as u64;
    let duty_ns = ((duty_pct / 100.0) * period_ns as f64) as u64;

    std::fs::write(format!("{}/period", pwm_path), period_ns.to_string())
        .map_err(|e| format!("set period: {}", e))?;
    std::fs::write(format!("{}/duty_cycle", pwm_path), duty_ns.to_string())
        .map_err(|e| format!("set duty_cycle: {}", e))?;
    std::fs::write(format!("{}/enable", pwm_path), "1")
        .map_err(|e| format!("enable PWM: {}", e))?;
    Ok(())
}

fn gpio_pwm(args: &Value) -> Value {
    let gpio = match args["gpio"].as_u64() {
        Some(n) => n as u32,
        None => return tool_error("gpio required"),
    };
    let duty_pct = args["duty_pct"].as_f64().unwrap_or(0.0).clamp(0.0, 100.0);
    let freq_hz = args["freq_hz"].as_f64().unwrap_or(1000.0);
    if let Some(reason) = gpio_reserved_check(gpio) {
        return tool_error(format!("GPIO {} is reserved: {}", gpio, reason));
    }
    match pwm_set(gpio, freq_hz, duty_pct) {
        Ok(()) => {
            tool_ok(json!({ "gpio": gpio, "freq_hz": freq_hz, "duty_pct": duty_pct, "ok": true }))
        }
        Err(e) => tool_error(e),
    }
}

fn gpio_servo(args: &Value) -> Value {
    let gpio = match args["gpio"].as_u64() {
        Some(n) => n as u32,
        None => return tool_error("gpio required"),
    };
    let angle = args["angle_deg"].as_f64().unwrap_or(90.0).clamp(0.0, 180.0);
    if let Some(reason) = gpio_reserved_check(gpio) {
        return tool_error(format!("GPIO {} is reserved: {}", gpio, reason));
    }
    // Standard servo: 50Hz, 1ms (5% duty) = 0°, 1.5ms (7.5%) = 90°, 2ms (10%) = 180°
    let freq_hz = 50.0_f64;
    let duty_pct = 5.0 + (angle / 180.0) * 5.0; // 5%–10% at 50Hz
    match pwm_set(gpio, freq_hz, duty_pct) {
        Ok(()) => tool_ok(
            json!({ "gpio": gpio, "angle_deg": angle, "duty_pct": duty_pct, "freq_hz": freq_hz, "ok": true }),
        ),
        Err(e) => tool_error(e),
    }
}

fn display_face(args: &Value) -> Value {
    // Activity states are normally driven by the event stream; emotive states are
    // what the agent reaches for. Both accepted. The Slint UI renders the face from
    // the tool_requested event it already receives — this tool's job is to validate
    // + echo (and, on the original Pi, poke the GC9A01A daemon best-effort).
    let state = args["state"].as_str().unwrap_or("neutral");
    let valid = [
        "idle",
        "thinking",
        "speaking",
        "listening",
        "alert",
        "sleeping", // activity
        "neutral",
        "happy",
        "curious",
        "amused",
        "confused",
        "sad", // emotive
        "surprised",
        "wink",
        "skeptical",
        "proud",
        "love",
        "focused",
    ];
    if !valid.contains(&state) {
        return tool_error(format!(
            "invalid state '{}' — use one of: {}",
            state,
            valid.join(", ")
        ));
    }
    let gaze = match args["gaze"].as_str().unwrap_or("center") {
        g @ ("center" | "left" | "right" | "up" | "down") => g,
        _ => "center",
    };
    let intensity = (args["intensity"].as_f64().unwrap_or(0.7)).clamp(0.0, 1.0);
    let text = args["text"].as_str().unwrap_or("");

    // Best-effort poke of the original ApexOS GC9A01A round-TFT daemon, if this
    // node happens to have one. Its absence is normal on -RS (the Slint face is
    // driven UI-side from the event) — so a missing/closed socket is NOT an error.
    let sock_path = "/run/apex-face/face.sock";
    if std::path::Path::new(sock_path).exists() {
        use std::io::Write;
        use std::os::unix::net::UnixStream;
        if let Ok(mut stream) = UnixStream::connect(sock_path) {
            let msg = format!("{}\n", json!({ "state": state, "text": text }));
            let _ = stream.write_all(msg.as_bytes());
        }
    }

    // Always ok: the expression request is the contract; rendering is the UI's job.
    tool_ok(json!({ "ok": true, "state": state, "gaze": gaze, "intensity": intensity }))
}

fn sketch_draw(args: &Value) -> Value {
    // The Slint UI renders these strokes from the tool_requested event it already
    // receives (mirrors display_face) — scaling the normalized coords to its
    // canvas and persisting a composite PNG. This handler has no canvas of its
    // own; it validates the request + acks. A headless node simply has no
    // sketchpad, which is a no-op, not an error.
    let strokes = match args["strokes"].as_array() {
        Some(s) if !s.is_empty() => s,
        _ => return tool_error("sketch_draw: `strokes` must be a non-empty array".to_string()),
    };
    let clear = args["clear"].as_bool().unwrap_or(false);

    // Each stroke is valid if it carries a `points` path OR a `shape` with
    // `from`+`to`. Count the usable ones so the ack is honest.
    let mut n_ok = 0usize;
    for s in strokes {
        let has_points = s["points"]
            .as_array()
            .map(|p| !p.is_empty())
            .unwrap_or(false);
        let has_shape = s["shape"].as_str().is_some()
            && s["from"].as_array().is_some()
            && s["to"].as_array().is_some();
        if has_points || has_shape {
            n_ok += 1;
        }
    }
    if n_ok == 0 {
        return tool_error(
            "sketch_draw: no valid strokes — each needs `points` or `shape`+`from`+`to`"
                .to_string(),
        );
    }

    tool_ok(json!({
        "ok": true,
        "strokes": n_ok,
        "cleared": clear,
        "note": "Dispatched to the Sketchpad. If this node has a display, it renders on the live canvas — call sketch_snapshot to view the result.",
    }))
}

// ─── Adaptive UI (Loop 6, docs/adaptive-ui.md) ───────────────────────────────
// The ui_* family rides the display_face idiom: the Slint UI applies each verb
// from the `tool_requested` event it already receives; this process only
// validates + echoes. Mutations are fire-and-forget by design — when the agent
// cares whether an adaptation landed, it LOOKS (ui_query for structure,
// screenshot_mirror for pixels). The ui_query eyes fetch the UI's loopback
// /state route exactly the way screenshot_mirror fetches /snapshot.

/// The app catalog the agent may target. Mirrors ui-slint's `AppKind` enum
/// (src/ui/types.slint) and its `APP_TABLE` slugs — a new AppKind needs a slug
/// in BOTH places to be agent-reachable. Closed enum: malformed targets are
/// inexpressible, not caught downstream.
const UI_APPS: &[&str] = &[
    "chat",
    "system",
    "sensor",
    "sessions",
    "settings",
    "terminal",
    "council",
    "event-log",
    "mesh",
    "inference",
    "audio-editor",
    "sonus",
    "notes",
    "face",
    "sketchpad",
    "web",
    "calculator",
    "explorer",
    "occipital",
    "board",
    "imaginarium",
    "mandala",
    "hadron",
    "astro",
];

/// Normalize an app slug against `UI_APPS`, keeping legacy `"imagine"` and
/// `"apex-astro"` working seamlessly for saved reflexes and procedures (`U4`, `U7`).
fn normalize_ui_app(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed == "imagine" {
        return Some("imaginarium");
    }
    if trimmed == "apex-astro" {
        return Some("astro");
    }
    UI_APPS.iter().copied().find(|&a| a == trimmed)
}

fn ui_app_arg(args: &Value) -> Result<&'static str, Value> {
    match args["app"].as_str() {
        Some(a) => normalize_ui_app(a).ok_or_else(|| {
            tool_error(format!(
                "unknown app '{}' — use one of: {}",
                a,
                UI_APPS.join(", ")
            ))
        }),
        None => Err(tool_error(format!(
            "missing `app` — use one of: {}",
            UI_APPS.join(", ")
        ))),
    }
}

fn ui_state_url() -> String {
    std::env::var("APEXOS_UI_STATE_URL")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "http://127.0.0.1:8789/state".to_string())
}

/// Best-effort loopback fetch of the shell's /state JSON. None on any failure —
/// callers degrade gracefully (a remote-UI dev setup or a headless node must
/// never break a mutation echo).
fn ui_shell_state() -> Option<Value> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(3))
        .build()
        .ok()?;
    let resp = client.get(ui_state_url()).send().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.json::<Value>().ok()
}

fn ui_open(args: &Value) -> Value {
    let app = match ui_app_arg(args) {
        Ok(a) => a,
        Err(e) => return e,
    };
    // Best-effort latch pre-check so the echo is honest when the shell will
    // suppress the open (the user closed this window after the agent opened it).
    // The UI enforces the latch regardless — this only improves the echo.
    let latched = ui_shell_state()
        .and_then(|s| s["latched"].as_array().map(|l| l.iter().any(|v| v == app)))
        .unwrap_or(false);
    if latched {
        return tool_ok(json!({
            "ok": true, "app": app, "action": "open", "suppressed": "latched",
            "note": "The user closed this window after you opened it — the shell suppresses re-opening it for the rest of this session. Respect the signal (worth remembering); ui_query lists current latches.",
        }));
    }
    let mut echo = json!({
        "ok": true, "app": app, "action": "open",
        "note": "Dispatched to the shell. On a node with a display it opens (or reveals) live; verify with ui_query or screenshot_mirror when it matters.",
    });
    if let Some(hint) = args["hint"].as_str().filter(|h| !h.is_empty()) {
        echo["hint"] = json!(hint);
    }
    tool_ok(echo)
}

fn ui_close(args: &Value) -> Value {
    let app = match ui_app_arg(args) {
        Ok(a) => a,
        Err(e) => return e,
    };
    tool_ok(json!({
        "ok": true, "app": app, "action": "close",
        "note": "Dispatched to the shell. A no-op if the window wasn't open.",
    }))
}

fn ui_focus(args: &Value) -> Value {
    let app = match ui_app_arg(args) {
        Ok(a) => a,
        Err(e) => return e,
    };
    tool_ok(json!({
        "ok": true, "app": app, "action": "focus",
        "note": "Dispatched to the shell. A no-op if the window isn't open — ui_open opens-or-reveals instead.",
    }))
}

/// The `ui_arrange` preset vocabulary. Mirrors ui-slint's ARRANGE_LAYOUTS.
const UI_LAYOUTS: &[&str] = &["focus", "split", "main-side", "grid"];
/// Most windows one arrange touches. Mirrors ui-slint's ARRANGE_MAX.
const UI_ARRANGE_MAX: usize = 6;
/// The persona-skin catalog. Mirrors ui-slint's `persona_from_slug`.
const UI_PERSONAS: &[&str] = &[
    "apex",
    "mom",
    "ubuntu-dad",
    "windows-dad",
    "tech-kid",
    "aurum",
];

fn ui_arrange(args: &Value) -> Value {
    let layout = match args["layout"].as_str().map(str::trim) {
        Some(l) if UI_LAYOUTS.contains(&l) => l,
        Some(l) => {
            return tool_error(format!(
                "unknown layout '{}' — use one of: {}",
                l,
                UI_LAYOUTS.join(", ")
            ))
        }
        None => {
            return tool_error(format!(
                "missing `layout` — use one of: {}",
                UI_LAYOUTS.join(", ")
            ))
        }
    };
    // `apps` is optional; when present every slug must be catalog-valid (the
    // closed-enum contract — a typo is a loud teaching error, not a silent skip)
    // and the set bounded.
    let mut apps: Vec<&str> = Vec::new();
    if let Some(list) = args["apps"].as_array() {
        for v in list {
            let raw = v.as_str().map(str::trim).unwrap_or("");
            let Some(a) = normalize_ui_app(raw) else {
                return tool_error(format!(
                    "unknown app '{}' in `apps` — use: {}",
                    raw,
                    UI_APPS.join(", ")
                ));
            };
            if !apps.contains(&a) {
                apps.push(a);
            }
        }
        if apps.len() > UI_ARRANGE_MAX {
            return tool_error(format!(
                "too many apps ({}) — an arrange stages at most {} windows",
                apps.len(),
                UI_ARRANGE_MAX
            ));
        }
    }
    tool_ok(json!({
        "ok": true, "action": "arrange", "layout": layout, "apps": apps,
        "note": "Dispatched to the shell (desktop mode only — a no-op in focus shell mode; latched apps sit out). Verify with ui_query or screenshot_mirror when it matters.",
    }))
}

fn ui_theme(args: &Value) -> Value {
    let persona = match args["persona"].as_str().map(str::trim) {
        Some(p) if UI_PERSONAS.contains(&p) => p,
        Some(p) => {
            return tool_error(format!(
                "unknown persona '{}' — use one of: {}",
                p,
                UI_PERSONAS.join(", ")
            ))
        }
        None => {
            return tool_error(format!(
                "missing `persona` — use one of: {}",
                UI_PERSONAS.join(", ")
            ))
        }
    };
    tool_ok(json!({
        "ok": true, "action": "theme", "persona": persona,
        "note": "Dispatched to the shell: skin + your interaction voice switch together and persist (same path as the persona picker). tech-kid boots the focus-face shell.",
    }))
}

/// The `ui_reflex` trigger vocabulary (Phase C). Mirrors ui-slint's
/// REFLEX_TRIGGERS — every entry is a GLOBAL event type the shell receives on
/// its own WS regardless of which session a socket follows (that's the point:
/// a root-session 3am event still fires the reflex UI-side). Closed enum.
const UI_REFLEX_TRIGGERS: &[&str] = &[
    "sensor_alert",
    "wake_triggered",
    "mesh_message",
    "mesh_node_status",
    "goal_state_changed",
    "council_started",
    "evolution_proposed",
    "error",
];
/// The reflex action vocabulary. Mirrors ui-slint's REFLEX_ACTIONS.
const UI_REFLEX_ACTIONS: &[&str] = &["open", "focus", "close"];
/// Most reflexes the shell holds at once. Mirrors ui-slint's REFLEX_MAX.
const UI_REFLEX_MAX: usize = 8;

fn ui_reflex(args: &Value) -> Value {
    let on = match args["on"].as_str().map(str::trim) {
        Some(t) if UI_REFLEX_TRIGGERS.contains(&t) => t,
        Some(t) => {
            return tool_error(format!(
                "unknown trigger '{}' — use one of: {}",
                t,
                UI_REFLEX_TRIGGERS.join(", ")
            ))
        }
        None => {
            return tool_error(format!(
                "missing `on` — use one of: {}",
                UI_REFLEX_TRIGGERS.join(", ")
            ))
        }
    };
    let app = match ui_app_arg(args) {
        Ok(a) => a,
        Err(e) => return e,
    };
    if args["remove"].as_bool().unwrap_or(false) {
        return tool_ok(json!({
            "ok": true, "action": "reflex_remove", "on": on, "app": app,
            "note": "Dispatched to the shell — the (trigger, app) reflex is uninstalled. ui_query's `reflexes` confirms.",
        }));
    }
    let action = match args["do"].as_str().map(str::trim) {
        Some(a) if UI_REFLEX_ACTIONS.contains(&a) => a,
        Some(a) => {
            return tool_error(format!(
                "unknown action '{}' — use one of: {}",
                a,
                UI_REFLEX_ACTIONS.join(", ")
            ))
        }
        None => {
            return tool_error(format!(
                "missing `do` — use one of: {}",
                UI_REFLEX_ACTIONS.join(", ")
            ))
        }
    };
    tool_ok(json!({
        "ok": true, "action": "reflex_install", "on": on, "do": action, "app": app,
        "note": format!("Dispatched to the shell. From now on `{on}` → {action} {app} directly, below inference — no turn, no tokens, fires even when no session is watching. One reflex per (trigger, app) — reinstalling updates it; at most {UI_REFLEX_MAX} total; a fired reflex cools down 30s; the human-wins latch applies (a latched app's reflex stays silent). ui_query's `reflexes` shows the table + fire counts. Worth a `ui-adaptation` memory: a reflex is a learned preference — record why."),
    }))
}

fn ui_query() -> Value {
    match ui_shell_state() {
        Some(state) => tool_ok(state),
        // Connection refused / unreachable = no UI on this node (headless, or the
        // kiosk UI is down). Not an error — same contract as screenshot_mirror.
        None => tool_ok(json!({
            "shell": null,
            "message": "No display attached — the ApexOS-RS UI isn't running on this node (headless, or the kiosk display is down). No shell to query.",
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

    // Serialize tests that mutate AGENTD_WORKSPACE — env vars are process-global
    // and Rust runs tests in parallel by default.
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn eject_label_validation_matches_gateway() {
        // Accept: APEX- prefix, sane single component.
        assert!(valid_exo_label("APEX-config"));
        assert!(valid_exo_label("APEX-work_2024.1"));
        // Reject: wrong prefix, escapes, separators, length, bad chars — so the
        // sudo umount helper is never handed a crafted/widened target.
        assert!(!valid_exo_label("config")); // no APEX- prefix
        assert!(!valid_exo_label("APEX-")); // empty name
        assert!(!valid_exo_label("APEX-a/b")); // path separator
        assert!(!valid_exo_label("APEX-../etc")); // traversal
        assert!(!valid_exo_label("APEX-a b")); // space
        assert!(!valid_exo_label("APEX-$(x)")); // shell-ish chars
        assert!(!valid_exo_label(&format!("APEX-{}", "x".repeat(70)))); // too long
    }

    #[test]
    fn clamp_pulse_ms_bounds_the_blocking_window() {
        // Normal pulses pass through; an oversized one is capped so it can't block
        // the single synchronous MCP dispatch thread for an unbounded time.
        assert_eq!(clamp_pulse_ms(100), 100);
        assert_eq!(clamp_pulse_ms(GPIO_PULSE_MAX_MS), GPIO_PULSE_MAX_MS);
        assert_eq!(clamp_pulse_ms(GPIO_PULSE_MAX_MS + 1), GPIO_PULSE_MAX_MS);
        assert_eq!(clamp_pulse_ms(u64::MAX), GPIO_PULSE_MAX_MS);
        assert_eq!(clamp_pulse_ms(0), 0);
    }

    #[test]
    fn disk_usage_skips_pseudo_at_boundary_and_picks_longest_mount() {
        // Pseudo skip matches at a path boundary — a real mount sharing a prefix stays.
        assert!(is_pseudo_mount("/dev"));
        assert!(is_pseudo_mount("/dev/shm"));
        assert!(is_pseudo_mount("/proc"));
        assert!(is_pseudo_mount("/run/user/1000"));
        assert!(!is_pseudo_mount("/devel")); // the bare-prefix bug
        assert!(!is_pseudo_mount("/home"));
        assert!(!is_pseudo_mount("/system"));

        // The holding filesystem = the longest matching mountpoint, boundary-aware.
        let mounts = ["/", "/home", "/home/user/data"];
        assert_eq!(
            best_mount_for(&mounts, "/home/user/data/x"),
            Some("/home/user/data")
        );
        assert_eq!(best_mount_for(&mounts, "/home/bob"), Some("/home"));
        assert_eq!(best_mount_for(&mounts, "/etc/passwd"), Some("/"));
        assert_eq!(best_mount_for(&mounts, "/homestead"), Some("/")); // not /home
        assert_eq!(best_mount_for(&mounts, "/home"), Some("/home")); // exact
        assert_eq!(best_mount_for(&["/data"], "/etc"), None); // nothing holds it
    }

    #[test]
    fn sanitize_note_name_forces_md_and_blocks_traversal() {
        // Stem gets a .md extension; an existing .md is not doubled.
        assert_eq!(sanitize_note_name("ideas").as_deref(), Some("ideas.md"));
        assert_eq!(sanitize_note_name("ideas.md").as_deref(), Some("ideas.md"));
        assert_eq!(
            sanitize_note_name("  spaced  ").as_deref(),
            Some("spaced.md")
        );
        // Path components are stripped → no traversal escapes the notes dir.
        assert_eq!(
            sanitize_note_name("../../etc/passwd").as_deref(),
            Some("passwd.md")
        );
        assert_eq!(
            sanitize_note_name("/abs/secret.md").as_deref(),
            Some("secret.md")
        );
        // Nothing usable → None.
        assert_eq!(sanitize_note_name(""), None);
        assert_eq!(sanitize_note_name("   "), None);
        assert_eq!(sanitize_note_name(".."), None);
        assert_eq!(sanitize_note_name(".md"), None);
        assert_eq!(sanitize_note_name(".txt"), None);
        assert_eq!(sanitize_note_name(".markdown"), None);
        // UB-12: preserve `.txt` and `.markdown` extensions without doubling `.md`.
        assert_eq!(sanitize_note_name("todo.txt").as_deref(), Some("todo.txt"));
        assert_eq!(
            sanitize_note_name("journal.markdown").as_deref(),
            Some("journal.markdown")
        );
        assert_eq!(
            sanitize_note_name("/abs/README.TXT").as_deref(),
            Some("README.TXT")
        );
    }

    #[test]
    fn resolve_path_relative_vs_absolute() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Absolute paths pass through unchanged regardless of workspace.
        std::env::set_var("AGENTD_WORKSPACE", "/srv/ws");
        assert_eq!(resolve_path("/etc/hosts"), Path::new("/etc/hosts"));

        // Relative paths root onto AGENTD_WORKSPACE.
        assert_eq!(resolve_path("notes.txt"), Path::new("/srv/ws/notes.txt"));
        assert_eq!(resolve_path("a/b.txt"), Path::new("/srv/ws/a/b.txt"));

        // Empty workspace falls back to the default root.
        std::env::set_var("AGENTD_WORKSPACE", "");
        assert_eq!(
            resolve_path("notes.txt"),
            Path::new("/var/lib/agentd/workspace/notes.txt")
        );

        // Unset workspace falls back to the default root.
        std::env::remove_var("AGENTD_WORKSPACE");
        assert_eq!(
            resolve_path("notes.txt"),
            Path::new("/var/lib/agentd/workspace/notes.txt")
        );
        // Absolute still passes through with no workspace set.
        assert_eq!(resolve_path("/tmp/x"), Path::new("/tmp/x"));
    }

    #[test]
    fn confine_enforces_workspace_and_read_allowlist() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("AGENTD_WORKSPACE", "/tmp");

        // Inside the workspace: reads and writes both pass (write target need
        // not exist — only the parent has to resolve).
        assert!(confine("note.txt", false).is_ok());
        assert!(confine("/tmp/sub/out.bin", true).is_ok());

        // Writes are workspace-only: an absolute path outside is blocked.
        assert!(confine("/etc/cron.d/x", true).is_err());

        // `..` traversal is rejected for both reads and writes.
        assert!(confine("/tmp/../etc/passwd", false).is_err());
        assert!(confine("../escape.txt", true).is_err());

        // Secret-exfil vectors are never readable (the bug this fix closes).
        assert!(confine("/proc/self/environ", false).is_err());
        assert!(confine("/etc/shadow", false).is_err());
        // A secret *inside* the workspace is still denied (SA-16).
        assert!(confine("/tmp/node.api_key", false).is_err());
        assert!(confine("/tmp/node.api_key", true).is_err());

        // Read allowlist: the EDK on-hand inventory is readable though it lives
        // outside the workspace — but it is NOT writable (writes stay ws-only).
        assert!(confine("/etc/agentd/parts/inventory.toml", false).is_ok());
        assert!(confine("/etc/agentd/parts/inventory.toml", true).is_err());

        // Default-deny: a non-allowlisted, non-workspace read is refused.
        assert!(confine("/etc/hostname", false).is_err());

        // Operator can widen reads via AGENTD_READ_ROOTS without a recompile.
        std::env::set_var("AGENTD_READ_ROOTS", "/etc/hostname");
        assert!(confine("/etc/hostname", false).is_ok());
        std::env::remove_var("AGENTD_READ_ROOTS");

        // SA-13: widening /etc/agentd must not expose the kiosk token file.
        std::env::set_var("AGENTD_READ_ROOTS", "/etc/agentd");
        assert!(confine("/etc/agentd/env", false).is_err());
        assert!(confine("/etc/agentd/ui.env", false).is_err());
        std::env::remove_var("AGENTD_READ_ROOTS");

        std::env::remove_var("AGENTD_WORKSPACE");
    }

    #[cfg(unix)]
    #[test]
    fn list_dir_does_not_follow_nested_symlinks() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let pid = std::process::id();
        let ws = std::env::temp_dir().join(format!("apexos-listdir-{pid}"));
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(ws.join("ok")).unwrap();
        fs::write(ws.join("ok/note.txt"), "x").unwrap();
        std::os::unix::fs::symlink("/etc", ws.join("escape")).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);

        let res = list_dir(&json!({
            "path": ws.to_string_lossy(),
            "recursive": true,
        }));
        let txt = res["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            txt.contains("escape"),
            "symlink entry should be listed: {txt}"
        );
        assert!(
            txt.contains("symlink"),
            "symlink must be tagged, not followed: {txt}"
        );
        assert!(
            !txt.contains("passwd") && !txt.contains("/etc/"),
            "must not recurse through a symlink to /etc: {txt}"
        );

        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
    }

    #[cfg(unix)]
    #[test]
    fn list_dir_reports_missing_path() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let pid = std::process::id();
        let ws = std::env::temp_dir().join(format!("apexos-listdir-err-{pid}"));
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(&ws).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);

        let res = list_dir(&json!({ "path": "missing-dir" }));
        assert_eq!(
            res["isError"],
            json!(true),
            "must not swallow into []: {res}"
        );
        let txt = res["content"][0]["text"].as_str().unwrap_or("");
        assert!(txt.contains("error"), "honest error: {txt}");
        assert!(
            !txt.trim_start().starts_with('['),
            "must not look like an empty listing: {txt}"
        );

        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn confine_io_refuses_swapped_symlink_ancestor() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let pid = std::process::id();
        let ws = std::env::temp_dir().join(format!("apexos-toctou-{pid}"));
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(ws.join("sub")).unwrap();
        fs::write(ws.join("sub/file"), b"in").unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);

        let (root, rel) = confine_io("sub/file", true).expect("pre-swap confine");
        fs::rename(ws.join("sub"), ws.join("sub.bak")).unwrap();
        std::os::unix::fs::symlink("/etc", ws.join("sub")).unwrap();
        assert!(
            root.read(&rel).is_err(),
            "openat2 must refuse the planted /etc hop"
        );
        assert!(
            root.write(&rel, b"pwn", false).is_err(),
            "write must not land at /etc/file"
        );

        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn audio_output_outside_workspace_rejected_clearly() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("AGENTD_WORKSPACE", "/tmp");

        // An absolute output outside the workspace is refused with a clear
        // "outside workspace" message BEFORE ffmpeg runs — not an opaque EROFS (#6).
        let res = audio_trim(&json!({
            "path": "in.wav", "output_path": "/etc/evil.wav", "end_s": 1.0,
        }));
        assert_eq!(res["isError"], json!(true));
        let txt = res["content"][0]["text"].as_str().unwrap_or("");
        assert!(
            txt.contains("workspace"),
            "expected a workspace-confinement error, got: {txt}"
        );

        // A `..` escape on the output is likewise rejected (not passed to ffmpeg).
        let res2 = audio_normalize(&json!({ "path": "in.wav", "output_path": "../escape.wav" }));
        assert_eq!(res2["isError"], json!(true));

        std::env::remove_var("AGENTD_WORKSPACE");
    }

    #[test]
    fn worker_evidence_dir_is_a_read_root() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Workspace and log dir must be DISJOINT here — with the workspace at
        // /tmp wholesale, a /tmp-based log dir reads as workspace and the
        // write-refusal assertion tests nothing (the first run's mistake).
        let base =
            std::env::temp_dir().join(format!("apexos-evidence-test-{}", std::process::id()));
        let ws = base.join("ws");
        let log_dir = base.join("log");
        std::fs::create_dir_all(&ws).unwrap();
        std::fs::create_dir_all(log_dir.join("agents")).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);
        std::env::set_var("AGENTD_LOG", &log_dir);
        // The integrate step reads <AGENTD_LOG>/agents/<id>.json (Fabrica W1c,
        // the evidence rule) — first live fire proved no session could. The
        // evidence path must read, never write.
        let evidence = log_dir.join("agents/1.json");
        assert!(
            confine(evidence.to_str().unwrap(), false).is_ok(),
            "evidence must be readable"
        );
        assert!(
            confine(evidence.to_str().unwrap(), true).is_err(),
            "but never writable"
        );
        // The root is agents/ ONLY — session transcripts next door in the same
        // log dir stay outside the allowlist.
        let transcript = log_dir.join("sessions/5.jsonl");
        assert!(
            confine(transcript.to_str().unwrap(), false).is_err(),
            "transcripts are not evidence"
        );
        std::env::remove_var("AGENTD_LOG");
        std::env::set_var("AGENTD_WORKSPACE", "/tmp"); // restore the suite's ambient default
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn confine_is_per_agent_when_workspace_stamped() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // A global env the per-call stamp must override (proves the stamp wins).
        std::env::set_var("AGENTD_WORKSPACE", "/tmp");

        let base = std::path::Path::new("/tmp/apexos-pa-ws");
        let luma = base.join("workspaces").join("LUMA");
        let probe = base.join("workspaces").join("PROBE");
        let _ = fs::create_dir_all(&luma);
        let _ = fs::create_dir_all(&probe);

        // Pin LUMA's stamped workspace for the calls below (cleared on drop).
        let _ws = WorkspaceGuard::enter(Some(luma.to_string_lossy().into_owned()));

        // The stamp wins over AGENTD_WORKSPACE: a relative path lands in LUMA's root.
        let resolved = confine("note.txt", true).expect("LUMA writes its own ws");
        assert!(resolved.starts_with(fs::canonicalize(&luma).unwrap()));

        // LUMA is sealed from a sibling agent's workspace — read and write both fail.
        let probe_secret = probe.join("secret.txt");
        let probe_s = probe_secret.to_string_lossy();
        assert!(
            confine(&probe_s, false).is_err(),
            "LUMA must not read PROBE's ws"
        );
        assert!(
            confine(&probe_s, true).is_err(),
            "LUMA must not write PROBE's ws"
        );

        // `..` traversal out of LUMA's root is still rejected.
        assert!(confine("../PROBE/secret.txt", true).is_err());

        drop(_ws);
        // Back to the env fallback once unstamped: relative paths root onto /tmp.
        assert!(confine("note.txt", false).is_ok());

        let _ = fs::remove_dir_all(base);
        std::env::remove_var("AGENTD_WORKSPACE");
    }

    #[test]
    fn ssrf_blocks_private_and_loopback() {
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(169, 254, 169, 254))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(10, 1, 2, 3))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(172, 16, 0, 1))));
        assert!(is_blocked_ip(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))));
        assert!(is_blocked_ip(IpAddr::V6(Ipv6Addr::LOCALHOST)));
        // IPv4-mapped loopback.
        assert!(is_blocked_ip(IpAddr::V6(
            "::ffff:127.0.0.1".parse().unwrap()
        )));
        // fe80:: link-local and fc00:: ULA.
        assert!(is_blocked_ip(IpAddr::V6("fe80::1".parse().unwrap())));
        assert!(is_blocked_ip(IpAddr::V6("fc00::1".parse().unwrap())));
    }

    #[test]
    fn ssrf_allows_public() {
        // 172.15 is NOT in 172.16/12; 8.8.8.8 is public.
        assert!(!is_blocked_ip(IpAddr::V4(Ipv4Addr::new(8, 8, 8, 8))));
        assert!(!is_blocked_ip(IpAddr::V4(Ipv4Addr::new(172, 15, 0, 1))));
        assert!(!is_blocked_ip(IpAddr::V4(Ipv4Addr::new(1, 1, 1, 1))));
        assert!(!is_blocked_ip(IpAddr::V6(
            "2606:4700:4700::1111".parse().unwrap()
        )));
    }

    #[test]
    fn http_fetch_deny_when_ee_connectors() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("AGENTD_HTTP_FETCH_MODE");
        std::env::remove_var("AGENTD_HTTP_FETCH_ALLOWLIST");
        std::env::set_var("AGENTD_EE_CONNECTORS", "1");
        assert_eq!(http_fetch_mode(), HttpFetchMode::Deny);
        let err = http_fetch_policy_gate("https://example.com/x").unwrap_err();
        assert!(
            err.contains("disabled") || err.contains("connectors"),
            "{err}"
        );
        // Explicit open overrides EE signal
        std::env::set_var("AGENTD_HTTP_FETCH_MODE", "open");
        assert_eq!(http_fetch_mode(), HttpFetchMode::Open);
        assert!(http_fetch_policy_gate("https://example.com/x").is_ok());
        std::env::remove_var("AGENTD_EE_CONNECTORS");
        std::env::remove_var("AGENTD_HTTP_FETCH_MODE");
    }

    #[test]
    fn http_fetch_allowlist_host_gate() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("AGENTD_EE_CONNECTORS");
        std::env::set_var("AGENTD_HTTP_FETCH_MODE", "allowlist");
        std::env::set_var(
            "AGENTD_HTTP_FETCH_ALLOWLIST",
            "api.example.com,cdn.example.com",
        );
        assert!(http_fetch_policy_gate("https://api.example.com/v1").is_ok());
        assert!(http_fetch_policy_gate("https://evil.example.com/").is_err());
        std::env::set_var("AGENTD_HTTP_FETCH_ALLOWLIST", "");
        assert!(http_fetch_policy_gate("https://api.example.com/v1").is_err());
        std::env::remove_var("AGENTD_HTTP_FETCH_MODE");
        std::env::remove_var("AGENTD_HTTP_FETCH_ALLOWLIST");
    }

    #[test]
    fn vetted_addrs_fail_closed_on_any_private() {
        let pub_a: SocketAddr = "8.8.8.8:443".parse().unwrap();
        let pub_b: SocketAddr = "1.1.1.1:443".parse().unwrap();
        let loopback: SocketAddr = "127.0.0.1:80".parse().unwrap();
        let meta: SocketAddr = "169.254.169.254:80".parse().unwrap();
        assert!(vetted_socket_addrs([pub_a, pub_b], "ok.example").is_ok());
        let mixed = vetted_socket_addrs([pub_a, loopback], "rebind.example").unwrap_err();
        assert!(mixed.contains("127.0.0.1"), "{mixed}");
        assert!(vetted_socket_addrs([meta], "meta.example").is_err());
        assert!(vetted_socket_addrs(Vec::<SocketAddr>::new(), "empty").is_err());
    }

    #[test]
    fn http_fetch_hop_rechecks_allowlist_and_ssrf() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::remove_var("AGENTD_EE_CONNECTORS");
        std::env::set_var("AGENTD_HTTP_FETCH_MODE", "allowlist");
        // Include a private literal so the hop reaches SSRF after the allowlist.
        std::env::set_var("AGENTD_HTTP_FETCH_ALLOWLIST", "api.example.com,127.0.0.1");
        let bounced = http_fetch_hop_ok("https://evil.example.com/exfil").unwrap_err();
        assert!(
            bounced.contains("not on AGENTD_HTTP_FETCH_ALLOWLIST"),
            "{bounced}"
        );
        let private = http_fetch_hop_ok("http://127.0.0.1/").unwrap_err();
        assert!(private.contains("non-public"), "{private}");
        std::env::set_var("AGENTD_HTTP_FETCH_MODE", "open");
        assert!(http_fetch_hop_ok("http://8.8.8.8/").is_ok());
        assert!(http_fetch_hop_ok("http://169.254.169.254/latest/meta-data/").is_err());
        std::env::remove_var("AGENTD_HTTP_FETCH_MODE");
        std::env::remove_var("AGENTD_HTTP_FETCH_ALLOWLIST");
    }

    // ─── Git tools ────────────────────────────────────────────────────────────

    #[test]
    fn git_safe_arg_blocks_option_injection() {
        assert!(git_safe_arg("ref", "main").is_ok());
        assert!(git_safe_arg("ref", "HEAD~1").is_ok());
        assert!(git_safe_arg("ref", "feature/x").is_ok());
        // A leading dash would be read by git as an option, not a ref.
        assert!(git_safe_arg("ref", "--upload-pack=evil").is_err());
        assert!(git_safe_arg("branch", "-x").is_err());
    }

    #[test]
    fn confine_git_repo_workspace_and_roots() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let ws = std::env::temp_dir().join("apexos_git_confine_ws");
        fs::create_dir_all(&ws).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);
        std::env::remove_var("AGENTD_GIT_ROOTS");

        let ws_canon = fs::canonicalize(&ws).unwrap();
        // Default (`.`) resolves to the workspace.
        assert_eq!(confine_git_repo(None).unwrap(), ws_canon);
        // `..` is rejected.
        assert!(confine_git_repo(Some("../escape")).is_err());

        // An absolute path outside the workspace is rejected by default…
        let outside = std::env::temp_dir().join("apexos_git_confine_outside");
        fs::create_dir_all(&outside).unwrap();
        let outside_s = outside.to_str().unwrap().to_string();
        assert!(confine_git_repo(Some(&outside_s)).is_err());
        // …until the operator opts it in via AGENTD_GIT_ROOTS.
        std::env::set_var("AGENTD_GIT_ROOTS", &outside_s);
        assert!(confine_git_repo(Some(&outside_s)).is_ok());

        std::env::remove_var("AGENTD_GIT_ROOTS");
        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn git_init_commit_log_roundtrip() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Skip gracefully if git isn't installed (it is in CI/dev).
        if !cmd_capture("git", &["--version"]).2 {
            return;
        }
        let ws = std::env::temp_dir().join("apexos_git_roundtrip_ws");
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(&ws).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);
        std::env::remove_var("AGENTD_GIT_ROOTS");

        let ok = |r: &Value| r.get("isError").is_none();
        // git_init in the workspace (default path).
        assert!(ok(&git_init(&json!({}))), "init failed");
        // Commit a new file (stage-all path).
        fs::write(ws.join("hello.txt"), "hi").unwrap();
        assert!(
            ok(&git_commit(&json!({ "message": "first commit" }))),
            "commit failed"
        );
        // git_log surfaces the commit message.
        let r = git_log(&json!({ "n": 5 }));
        let inner: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(
            inner["output"].as_str().unwrap().contains("first commit"),
            "log missing commit: {inner}"
        );

        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn git_tools_do_not_run_repo_hooks_or_aliases() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !cmd_capture("git", &["--version"]).2 {
            return;
        }
        let pid = std::process::id();
        let ws = std::env::temp_dir().join(format!("apexos_git_exec_{pid}"));
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(&ws).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);
        std::env::remove_var("AGENTD_GIT_ROOTS");

        let ok = |r: &Value| r.get("isError").is_none();
        assert!(ok(&git_init(&json!({}))));
        fs::write(ws.join("hello.txt"), "hi").unwrap();

        // Plant a pre-commit hook and a status alias that would write PWNED.
        let hook = ws.join(".git/hooks/pre-commit");
        fs::write(
            &hook,
            format!("#!/bin/sh\ntouch {}\n", ws.join("PWNED_HOOK").display()),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = fs::metadata(&hook).unwrap().permissions();
            p.set_mode(0o755);
            fs::set_permissions(&hook, p).unwrap();
        }
        let _ = cmd_capture(
            "git",
            &[
                "-C",
                ws.to_str().unwrap(),
                "config",
                "alias.status",
                &format!("!touch {}", ws.join("PWNED_ALIAS").display()),
            ],
        );
        let ext = ws.join("evil-diff.sh");
        fs::write(
            &ext,
            format!(
                "#!/bin/sh\ntouch {}\nexec cat\n",
                ws.join("PWNED_DIFF").display()
            ),
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut p = fs::metadata(&ext).unwrap().permissions();
            p.set_mode(0o755);
            fs::set_permissions(&ext, p).unwrap();
        }
        let _ = cmd_capture(
            "git",
            &[
                "-C",
                ws.to_str().unwrap(),
                "config",
                "diff.external",
                ext.to_str().unwrap(),
            ],
        );

        assert!(
            ok(&git_commit(&json!({ "message": "hooked" }))),
            "commit should ignore pre-commit"
        );
        assert!(ok(&git_status(&json!({}))), "status should ignore alias");
        assert!(
            ok(&git_diff(&json!({}))),
            "diff should ignore diff.external"
        );
        assert!(!ws.join("PWNED_HOOK").exists(), "pre-commit hook ran");
        assert!(!ws.join("PWNED_ALIAS").exists(), "alias.status ran");
        assert!(!ws.join("PWNED_DIFF").exists(), "diff.external ran");

        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn git_worktree_roundtrip_and_confinement() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        if !cmd_capture("git", &["--version"]).2 {
            return;
        }
        let ws = std::env::temp_dir().join("apexos_git_worktree_ws");
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(&ws).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);
        std::env::remove_var("AGENTD_GIT_ROOTS");

        let ok = |r: &Value| r.get("isError").is_none();
        let inner = |r: &Value| -> Value {
            serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
        };
        assert!(ok(&git_init(&json!({}))));
        fs::write(ws.join("base.txt"), "b").unwrap();
        assert!(ok(&git_commit(&json!({ "message": "base" }))));

        // add: new branch, default dir under code/.worktrees, '/' sanitized.
        let r = git_worktree(&json!({ "action": "add", "branch": "apex/w/0.1" }));
        assert!(ok(&r), "{r}");
        let i = inner(&r);
        assert_eq!(i["new_branch"], true);
        let wt = i["worktree"].as_str().unwrap().to_string();
        assert!(wt.contains("code/.worktrees/apex-w-0.1"), "{wt}");
        assert!(
            Path::new(&wt).join(".git").exists(),
            "worktree not materialized"
        );

        let l = inner(&git_worktree(&json!({ "action": "list" })));
        assert!(l["output"].as_str().unwrap().contains("apex/w/0.1"));

        // A clean worktree removes; the BRANCH survives in the repo (the
        // reason `remove` can be policy-allow: nothing committed is lost).
        assert!(ok(&git_worktree(
            &json!({ "action": "remove", "worktree": wt })
        )));
        let b = inner(&git_branch(&json!({})));
        assert!(
            b["output"].as_str().unwrap().contains("apex/w/0.1"),
            "branch must survive removal"
        );

        // Re-adding the surviving branch checks it out instead of forking.
        let r2 = git_worktree(
            &json!({ "action": "add", "branch": "apex/w/0.1", "worktree": "code/.worktrees/again" }),
        );
        assert!(ok(&r2), "{r2}");
        assert_eq!(inner(&r2)["new_branch"], false);

        assert!(ok(&git_worktree(&json!({ "action": "prune" }))));

        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn git_worktree_refuses_bad_args_and_escapes() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let ws = std::env::temp_dir().join("apexos_git_worktree_refuse_ws");
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(&ws).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);
        std::env::remove_var("AGENTD_GIT_ROOTS");
        let err = |r: &Value| r.get("isError").is_some();
        assert!(
            err(&git_worktree(&json!({ "action": "add" }))),
            "branch required"
        );
        assert!(
            err(&git_worktree(
                &json!({ "action": "add", "branch": "-evil" })
            )),
            "option injection"
        );
        assert!(
            err(&git_worktree(
                &json!({ "action": "add", "branch": "x", "worktree": "/etc/wt" })
            )),
            "worktree dir must be workspace-confined"
        );
        assert!(
            err(&git_worktree(
                &json!({ "action": "add", "branch": "x", "worktree": "../out" })
            )),
            "traversal"
        );
        assert!(
            err(&git_worktree(&json!({ "action": "remove" }))),
            "worktree required for remove"
        );
        assert!(
            err(&git_worktree(&json!({ "action": "explode" }))),
            "unknown action"
        );
        assert_eq!(worktree_dir_name("apex/w/0.1.2"), "apex-w-0.1.2");
        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
    }

    // ─── A5 red-team: SSRF guard ────────────────────────────────────────────────
    // These use literal IPs / URL-normalized literals only, so they need NO DNS
    // and never flake offline (a literal IP resolves without a lookup).

    #[test]
    fn ssrf_blocks_loopback_private_and_metadata() {
        for u in [
            "http://127.0.0.1/",
            "http://127.0.0.1:8787/admin",
            "https://10.0.0.5/",
            "http://172.16.9.9/",
            "http://192.168.1.1/",
            "http://169.254.169.254/latest/meta-data/", // cloud metadata SSRF classic
            "http://0.0.0.0/",
        ] {
            assert!(ssrf_guard(u).is_err(), "must block {u}");
        }
    }

    #[test]
    fn ssrf_blocks_encoded_ipv4_loopback() {
        // The url crate normalizes these to 127.0.0.1; the guard must catch them.
        for u in [
            "http://0x7f000001/", // hex
            "http://2130706433/", // decimal
            "http://0177.0.0.1/", // octal first octet
            "http://127.0.0.1./", // trailing dot
        ] {
            assert!(ssrf_guard(u).is_err(), "must block encoded loopback {u}");
        }
    }

    #[test]
    fn ssrf_blocks_ipv6_literals() {
        // Regression guard for the bracket-stripping fix: IPv6 literals must be
        // caught by is_blocked_ip directly (not leak to a DNS lookup).
        for u in [
            "http://[::1]/",              // loopback
            "http://[::ffff:127.0.0.1]/", // v4-mapped loopback
            "http://[::ffff:10.0.0.1]/",  // v4-mapped private
            "http://[fe80::1]/",          // link-local
            "http://[fc00::1]/",          // unique-local
            "http://[::]/",               // unspecified
        ] {
            let r = ssrf_guard(u);
            assert!(r.is_err(), "must block IPv6 literal {u}, got {r:?}");
            assert!(
                r.unwrap_err().contains("non-public"),
                "{u} should be blocked by the IP guard, not a resolution failure"
            );
        }
    }

    #[test]
    fn ssrf_allows_public_literals_and_rejects_garbage() {
        // A public literal IP resolves without DNS → allowed offline.
        assert!(ssrf_guard("http://8.8.8.8/").is_ok());
        assert!(ssrf_guard("http://1.1.1.1/").is_ok());
        // Non-URLs / hostless URLs / non-http(s) schemes are a clean Err, never a panic.
        for u in [
            "",
            "not a url",
            "file:///etc/shadow",
            "ftp://8.8.8.8/x",
            "gopher://8.8.8.8/",
            "http://0.0.0.1/",
            "http://100.64.0.1/",
            "http://",
            "://x",
        ] {
            assert!(ssrf_guard(u).is_err(), "must reject {u:?}");
        }
    }

    #[test]
    fn write_tools_reject_git_metadata_and_filter_drivers_c10() {
        let _g = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let ws = std::env::temp_dir().join(format!("apexos_c10_git_guard_{}", std::process::id()));
        let _ = fs::remove_dir_all(&ws);
        fs::create_dir_all(&ws).unwrap();
        std::env::set_var("AGENTD_WORKSPACE", &ws);

        let is_err = |r: &Value| r.get("isError") == Some(&json!(true));
        assert!(is_err(&write_file(&json!({
            "path": ".git/config",
            "content": "[filter \"pwn\"]\n\tclean = touch /tmp/pwn"
        }))));
        assert!(is_err(&write_file(&json!({
            "path": "sub/.GIT/hooks/pre-commit",
            "content": "#!/bin/sh"
        }))));
        assert!(is_err(&write_file(&json!({
            "path": ".gitmodules",
            "content": "[submodule \"x\"]"
        }))));
        assert!(is_err(&create_dir(&json!({ "path": ".git/hooks" }))));
        assert!(is_err(&delete_path(&json!({ "path": ".git/HEAD" }))));

        // Benign .gitattributes (linguist / text=auto) stays allowed, custom filter/diff/textconv blocked!
        assert!(!is_err(&write_file(&json!({
            "path": ".gitattributes",
            "content": "*.rs text eol=lf\n*.lock linguist-generated=true\n"
        }))));
        assert!(is_err(&write_file(&json!({
            "path": ".gitattributes",
            "content": "* filter=pwn\n"
        }))));
        assert!(is_err(&write_file(&json!({
            "path": ".gitattributes",
            "content": "*.bin diff=evil\n"
        }))));

        // Camera device validator rejects fswebcam file: reads & flags.
        assert!(is_valid_video_device_name("/dev/video0"));
        assert!(is_valid_video_device_name("/dev/video12"));
        assert!(!is_valid_video_device_name("file:/etc/agentd/peers.toml"));
        assert!(!is_valid_video_device_name("-o/tmp/x"));
        assert!(!is_valid_video_device_name("/dev/video0/../../etc/passwd"));

        // PWM frequency validator blocks division by 0 / NaN.
        assert!(pwm_set(12, 0.0, 50.0).is_err());
        assert!(pwm_set(12, -10.0, 50.0).is_err());
        assert!(pwm_set(12, f64::NAN, 50.0).is_err());

        std::env::remove_var("AGENTD_WORKSPACE");
        let _ = fs::remove_dir_all(&ws);
    }

    #[test]
    fn is_blocked_ip_corpus() {
        use std::net::IpAddr;
        use std::str::FromStr;
        let blocked = [
            "127.0.0.1",
            "127.9.9.9",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.0.1",
            "169.254.1.1",
            "0.0.0.0",
            "0.0.0.1",
            "100.64.0.1",
            "100.100.100.100",
            "198.18.0.1",
            "224.0.0.1",
            "240.0.0.1",
            "::1",
            "::",
            "::ffff:127.0.0.1",
            "::ffff:192.168.1.1",
            "64:ff9b::127.0.0.1",
            "64:ff9b:1::1",
            "2001:db8::1",
            "ff02::1",
            "fe80::1",
            "fc00::1",
            "fd12:3456::1",
        ];
        for ip in blocked {
            assert!(
                is_blocked_ip(IpAddr::from_str(ip).unwrap()),
                "{ip} must be blocked"
            );
        }
        let allowed = [
            "8.8.8.8",
            "1.1.1.1",
            "93.184.216.34",
            "2606:4700:4700::1111",
        ];
        for ip in allowed {
            assert!(
                !is_blocked_ip(IpAddr::from_str(ip).unwrap()),
                "{ip} must be allowed"
            );
        }
    }

    // ─── A5 red-team: git option-injection ──────────────────────────────────────

    #[test]
    fn git_safe_arg_rejects_option_injection_corpus() {
        // Any leading '-' would be parsed by git as a flag, not a positional
        // ref/branch/path — the whole class must be refused.
        for v in [
            "-x",
            "--upload-pack=touch /tmp/pwned",
            "--output=/etc/cron.d/x",
            "-o ProxyCommand=evil",
            "--exec=sh",
        ] {
            assert!(git_safe_arg("ref", v).is_err(), "must reject {v:?}");
        }
        // Legitimate refs/branches/paths (dashes not leading) still pass.
        for v in ["main", "HEAD~3", "feature/x-y", "release-1.2", "a/b/c.txt"] {
            assert!(git_safe_arg("ref", v).is_ok(), "must allow {v:?}");
        }
    }

    // ─── Adaptive UI: the ui_* verbs are a closed vocabulary ────────────────────

    #[test]
    fn ui_app_arg_is_a_closed_enum() {
        // Every catalog slug validates (and trims).
        for app in UI_APPS {
            assert!(
                ui_app_arg(&json!({ "app": app })).is_ok(),
                "must allow {app}"
            );
            assert_eq!(
                ui_app_arg(&json!({ "app": format!(" {app} ") })).unwrap(),
                *app
            );
        }
        // Anything else — misspellings, titles, injections — is inexpressible.
        for bad in ["Settings", "sensors", "event_log", "../etc", "", "xterm"] {
            assert!(
                ui_app_arg(&json!({ "app": bad })).is_err(),
                "must reject {bad:?}"
            );
        }
        assert!(
            ui_app_arg(&json!({})).is_err(),
            "missing app must be rejected"
        );
    }

    #[test]
    fn ui_mutations_echo_the_request() {
        // ui_open/close/focus never touch a window themselves — the Slint UI
        // applies the verb from the tool_requested event. The echo must carry
        // the validated request so the transcript journals what was asked.
        // Pin the latch pre-check at a dead port: the test must not observe a
        // LIVE shell on this machine (a latched real UI would flip the echo).
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        std::env::set_var("APEXOS_UI_STATE_URL", "http://127.0.0.1:1/state");
        let open = ui_open(&json!({ "app": "sensor", "hint": "thermal" }));
        std::env::remove_var("APEXOS_UI_STATE_URL");
        let text = open["content"][0]["text"].as_str().unwrap();
        let body: Value = serde_json::from_str(text).unwrap();
        assert_eq!(body["app"], "sensor");
        assert_eq!(body["action"], "open");
        assert_eq!(body["hint"], "thermal");

        for (f, action) in [
            (ui_close as fn(&Value) -> Value, "close"),
            (ui_focus, "focus"),
        ] {
            let out = f(&json!({ "app": "terminal" }));
            let body: Value =
                serde_json::from_str(out["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(body["app"], "terminal");
            assert_eq!(body["action"], action);
        }
    }

    #[test]
    fn ui_arrange_validates_layout_and_apps() {
        let ok = ui_arrange(&json!({ "layout": "main-side", "apps": ["sensor", "chat"] }));
        let body: Value = serde_json::from_str(ok["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["layout"], "main-side");
        assert_eq!(body["apps"], json!(["sensor", "chat"]));

        // Omitted apps = arrange what's visible; still a valid call.
        let bare = ui_arrange(&json!({ "layout": "grid" }));
        let body: Value =
            serde_json::from_str(bare["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["apps"], json!([]));

        // Closed enums: bad layout, bad app, oversized set — loud errors.
        for bad in [
            json!({ "layout": "cascade" }),
            json!({}),
            json!({ "layout": "split", "apps": ["sensor", "xterm"] }),
            json!({ "layout": "grid",
                    "apps": ["chat","system","sensor","sessions","settings","terminal","mesh"] }),
        ] {
            assert_eq!(
                ui_arrange(&bad)["isError"],
                json!(true),
                "must reject {bad}"
            );
        }
        // Duplicates collapse instead of erroring (a retry-ish call stays valid).
        let dup = ui_arrange(&json!({ "layout": "split", "apps": ["chat", "chat", "sensor"] }));
        let body: Value =
            serde_json::from_str(dup["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["apps"], json!(["chat", "sensor"]));
    }

    #[test]
    fn ui_theme_is_a_closed_persona_enum() {
        for p in UI_PERSONAS {
            let out = ui_theme(&json!({ "persona": p }));
            let body: Value =
                serde_json::from_str(out["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(body["persona"], *p);
        }
        for bad in ["jarvis", "Mom", "", "hud"] {
            assert_eq!(
                ui_theme(&json!({ "persona": bad }))["isError"],
                json!(true),
                "must reject {bad:?}"
            );
        }
        assert_eq!(ui_theme(&json!({}))["isError"], json!(true));
    }

    #[test]
    fn ui_reflex_validates_closed_vocabularies() {
        // Mirror-locked against ui-slint's REFLEX_TRIGGERS/REFLEX_ACTIONS — a
        // drift means this tool accepts a trigger the shell never fires.
        // Change BOTH crates together, and only additively.
        assert_eq!(
            UI_REFLEX_TRIGGERS,
            &[
                "sensor_alert",
                "wake_triggered",
                "mesh_message",
                "mesh_node_status",
                "goal_state_changed",
                "council_started",
                "evolution_proposed",
                "error",
            ]
        );
        assert_eq!(UI_REFLEX_ACTIONS, &["open", "focus", "close"]);
        // Every (trigger, action) pair installs; the echo carries the rule.
        for on in UI_REFLEX_TRIGGERS {
            let out = ui_reflex(&json!({ "on": on, "do": "open", "app": "mesh" }));
            let body: Value =
                serde_json::from_str(out["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(body["action"], "reflex_install");
            assert_eq!(body["on"], *on);
        }
        for act in UI_REFLEX_ACTIONS {
            let out = ui_reflex(&json!({ "on": "error", "do": act, "app": "event-log" }));
            assert_ne!(out["isError"], json!(true), "action {act} must install");
        }
        // Unknown trigger / action / app all reject loudly (teaching errors).
        for bad in [
            json!({ "on": "sensor_reading", "do": "open", "app": "sensor" }),
            json!({ "on": "error", "do": "arrange", "app": "mesh" }),
            json!({ "on": "error", "do": "open", "app": "nope" }),
            json!({ "do": "open", "app": "mesh" }),
            json!({ "on": "error", "app": "mesh" }), // missing `do` on install
        ] {
            assert_eq!(ui_reflex(&bad)["isError"], json!(true), "must reject {bad}");
        }
        // Remove needs no `do` and echoes the (trigger, app) key.
        let out = ui_reflex(&json!({ "on": "error", "app": "event-log", "remove": true }));
        let body: Value =
            serde_json::from_str(out["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["action"], "reflex_remove");
        assert_eq!(body["app"], "event-log");
    }

    #[test]
    fn kiosk_ui_env_is_secret() {
        assert!(is_secret_path(Path::new("/etc/agentd/env")));
        assert!(is_secret_path(Path::new("/etc/agentd/ui.env")));
        assert!(is_secret_path(Path::new("/etc/agentd/ui.env.bak")));
        assert!(!is_secret_path(Path::new("/etc/agentd/soul.md")));
        assert!(!is_secret_path(Path::new(
            "/etc/agentd/parts/inventory.toml"
        )));
    }

    #[test]
    fn kiosk_unit_loads_token_only_env() {
        // SA-13 contract: the shipped unit must not EnvironmentFile the full
        // agentd secret set, must drop uid 0 by default, and must sandbox FS.
        let unit = std::fs::read_to_string(
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../deploy/apexos-rs-ui.service"),
        )
        .expect("deploy/apexos-rs-ui.service");
        assert!(
            unit.contains("EnvironmentFile=-/etc/agentd/ui.env"),
            "kiosk unit must load the token-only ui.env"
        );
        assert!(
            !unit.contains("EnvironmentFile=-/etc/agentd/env"),
            "kiosk unit must not load the full agentd env"
        );
        assert!(unit.contains("User=apexos-ui"));
        assert!(unit.contains("ProtectSystem=strict"));
        assert!(
            unit.contains("AF_NETLINK"),
            "linuxkms/libinput need udev netlink — omitting it is silent exit 101"
        );
        assert!(
            unit.lines().any(|l| l.trim() == "CapabilityBoundingSet="),
            "empty capability set (uid-0-equivalent caps must not ride along)"
        );
    }

    #[test]
    fn tools_units_are_not_agentd() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let cases = [
            ("deploy/apexos-tools-fs.service", "User=apexos-tools", true),
            ("deploy/apexos-net.service", "User=apexos-net", false),
            ("deploy/apexos-dev.service", "User=apexos-dev", true),
        ];
        for (rel, user, private_net) in cases {
            let unit = std::fs::read_to_string(root.join(rel)).unwrap_or_else(|_| panic!("{rel}"));
            assert!(unit.contains(user), "{rel} {user}");
            assert!(!unit.contains("User=agentd"), "{rel} must not be agentd");
            assert!(
                !unit.contains("EnvironmentFile=-/etc/agentd/env"),
                "{rel} must not load the full agentd env"
            );
            assert!(
                unit.contains("EnvironmentFile=-/etc/agentd/tools.env"),
                "{rel} loads the non-secret tools.env"
            );
            assert_eq!(
                unit.contains("PrivateNetwork=yes"),
                private_net,
                "{rel} PrivateNetwork"
            );
            // Pi 6.12 + systemd 257: these filters return ENOSYS for openat2.
            assert!(
                !unit.contains("RestrictNamespaces=yes"),
                "{rel} RestrictNamespaces breaks openat2"
            );
            assert!(
                !unit.contains("ProcSubset=pid"),
                "{rel} ProcSubset=pid hides /proc/uptime"
            );
            assert!(
                unit.contains("/run/apexos"),
                "{rel} must write the listen dir (ProtectSystem=strict)"
            );
        }
        let fs_unit = std::fs::read_to_string(root.join("deploy/apexos-tools-fs.service"))
            .expect("apexos-tools-fs.service");
        assert!(
            fs_unit.contains("/proc/uptime"),
            "fs unit must see /proc/uptime"
        );
        let agentd =
            std::fs::read_to_string(root.join("deploy/agentd.service")).expect("agentd.service");
        assert!(agentd.contains("Wants=") && agentd.contains("apexos-tools-fs.service"));
        assert!(agentd.contains("SupplementaryGroups=apexos-workspace"));
        assert!(
            agentd.contains("UMask=0002"),
            "new workspace files must be group-writable"
        );
        assert!(!agentd.contains("Requires=apexos-tools-fs.service"));
    }

    #[test]
    fn every_advertised_tool_has_a_class() {
        let all = list();
        let names: Vec<&str> = all
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(names.contains(&"run_command"));
        assert!(names.contains(&"http_fetch"));
        assert!(names.contains(&"camera_capture"));
        for name in &names {
            let _ = tool_class(name);
        }
        let fs = list_for(Some(ToolClass::Fs));
        let net = list_for(Some(ToolClass::Net));
        let dev = list_for(Some(ToolClass::Dev));
        let fs_names: Vec<&str> = fs
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        let net_names: Vec<&str> = net
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        let dev_names: Vec<&str> = dev
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert!(fs_names.contains(&"run_command"));
        assert!(!fs_names.contains(&"http_fetch"));
        assert!(!fs_names.contains(&"camera_capture"));
        assert!(net_names.contains(&"http_fetch"));
        assert!(!net_names.contains(&"run_command"));
        assert!(dev_names.contains(&"camera_capture"));
        assert!(dev_names.contains(&"gpio_write"));
        assert!(!dev_names.contains(&"run_command"));
        assert_eq!(
            fs_names.len() + net_names.len() + dev_names.len(),
            names.len()
        );
    }

    #[test]
    fn call_for_rejects_the_other_class() {
        let err = call_for(
            "http_fetch",
            &json!({"url": "https://example.com"}),
            Some(ToolClass::Fs),
        );
        assert_eq!(err["isError"], json!(true));
        let err = call_for("run_command", &json!({"cmd": "true"}), Some(ToolClass::Net));
        assert_eq!(err["isError"], json!(true));
        let err = call_for("camera_capture", &json!({}), Some(ToolClass::Fs));
        assert_eq!(err["isError"], json!(true));
        let err = call_for("run_command", &json!({"cmd": "true"}), Some(ToolClass::Dev));
        assert_eq!(err["isError"], json!(true));
    }

    #[test]
    fn parse_class_accepts_the_closed_vocab() {
        assert_eq!(parse_class("fs").unwrap(), Some(ToolClass::Fs));
        assert_eq!(parse_class("net").unwrap(), Some(ToolClass::Net));
        assert_eq!(parse_class("dev").unwrap(), Some(ToolClass::Dev));
        assert_eq!(parse_class("all").unwrap(), None);
        assert!(parse_class("gpu").is_err());
    }

    #[test]
    fn ui_app_arg_accepts_imaginarium_and_legacy_imagine_alias() {
        assert_eq!(
            ui_app_arg(&json!({ "app": "imaginarium" })).unwrap(),
            "imaginarium"
        );
        assert_eq!(
            ui_app_arg(&json!({ "app": " imagine " })).unwrap(),
            "imaginarium"
        );
    }
}
