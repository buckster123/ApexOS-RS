//! Environment for MCP children (finding 11).
//!
//! `spawn_plugin` used to inherit agentd's full environment, so an approved
//! `run_command` (or any escaped tool) could `printenv` the node token and
//! every provider key. Children now start from `env_clear` plus this map.
//!
//! Laws:
//!   1. Node/admin secrets never leave agentd (`AGENTD_TOKEN`, mesh/sensor
//!      tokens, PSK).
//!   2. Provider keys are inherited only by the plugin that needs them
//!      (cerebro/occipital vision, imaginarium proxy token) — never by
//!      `apexos-tools`.
//!   3. `[plugin.env]` overlays, but cannot inject a never-key.
//!   4. Same-uid file access (`/var/lib/agentd/.api_key`) is closed by
//!      Landlock. The shell worker's WAN is closed by an empty netns
//!      (`isolate_network` on `--class=fs` and `--class=dev`).
//!      Camera/gpio live in `apexos-dev`. On a node those three are
//!      sibling units (different uids); this map still applies to
//!      stdio-spawned children (`cargo run` / `APEXOS_TOOLS_SPAWN=stdio`).

use std::collections::{BTreeMap, HashMap};

/// Never inherited, never taken from `[plugin.env]`.
const NEVER: &[&str] = &[
    "AGENTD_TOKEN",
    "CEREBRO_API_TOKEN",
    "MESH_BRIDGE_TOKEN",
    "SENSOR_BRIDGE_TOKEN",
    "APEXNET_PSK",
    "APEXNET_PSK_FILE",
    "EE_AGENTD_TOKEN",
    "ADITUS_TOKEN",
];

/// Non-secret keys every plugin may inherit from the parent if set.
const INHERIT: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LC_MESSAGES",
    "TZ",
    "TMPDIR",
    "TMP",
    "TEMP",
    "RUST_LOG",
    "AGENTD_WORKSPACE",
    "AGENTD_LOG",
    "AGENTD_UI",
    "AGENTD_READ_ROOTS",
    "AGENTD_GIT_ROOTS",
    "AGENTD_USB_EJECT_DIR",
    "AGENTD_USB_PREP_DIR",
    "AGENTD_AGENT_ID",
    "AGENTD_HTTP_FETCH_MODE",
    "AGENTD_HTTP_FETCH_ALLOWLIST",
    "AGENTD_EE_CONNECTORS",
    "AGENTD_PARTS_INVENTORY",
    "AGENTD_HARDWARE_WISHLIST",
    "APEX_NODE_ID",
    "APEX_GPIO_RESERVED",
    "APEXOS_UI_SNAPSHOT_URL",
    "APEXOS_UI_STATE_URL",
    "APEXOS_CAMERA_CMD",
    "APEXOS_CAMERA_DEVICE",
    "APEXOS_LANDLOCK",
    "APEXOS_NETNS",
    "APEXOS_TOOLS_CLASS",
];

fn extra_inherit(plugin_id: &str) -> &'static [&'static str] {
    match plugin_id {
        "cerebro" => &[
            "CEREBRO_EMBED_MODEL",
            "CEREBRO_MODEL_DIR",
            "FASTEMBED_CACHE_DIR",
            "HF_HOME",
            "ANTHROPIC_API_KEY",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "OLLAMA_HOST",
            "CEREBRO_LLM_PROVIDER",
            "CEREBRO_LLM_BASE_URL",
            "CEREBRO_LLM_API_KEY",
            "CEREBRO_LLM_MODEL",
            "CEREBRO_GEMINI_MODEL",
            "CEREBRO_GEMINI_BASE_URL",
            "CEREBRO_GEMINI_VISION_MODEL",
            "CEREBRO_ANTHROPIC_MODEL",
            "CEREBRO_OLLAMA_URL",
            "CEREBRO_OLLAMA_MODEL",
            "CEREBRO_VISION_BACKEND",
            "CEREBRO_VISION_URL",
            "CEREBRO_VISION_MODEL",
            "CEREBRO_VISION_EMBED",
            "CEREBRO_VISION_OPENAI_URL",
            "CEREBRO_VISION_OPENAI_MODEL",
            "CEREBRO_INFER_PRECISION",
            "CEREBRO_INFER_SIMD",
            "CEREBRO_INFER_DEVICE",
            "CEREBRO_VL_JEPA_PATH",
            "CEREBRO_JEPA_ENABLED",
            "CEREBRO_JEPA_MIN_STEPS",
            "CEREBRO_JEPA_RECALL_SEEDS",
            "CEREBRO_JEPA_SURPRISE_GAIN",
            "CEREBRO_JEPA_OFFLINE_REM",
            "CEREBRO_L5_ENABLED",
            "CEREBRO_L5_APICAL_GAIN",
            "CEREBRO_L5_BASAL_FLOOR",
            "CEREBRO_L5_NASCENT_TTL_DAYS",
            "CEREBRO_L5_SPINE_LTP_DELTA",
            "CEREBRO_L5_BTSP_SURPRISE_Z",
            "CEREBRO_L5_BTSP_AROUSAL",
            "CEREBRO_TOPO_ENABLED",
            "CEREBRO_TOPO_GAIN",
            "CEREBRO_TOPO_MAX_CAVITY_SCHEMAS",
            "CEREBRO_TOPO_MAX_1SIMPLEX_TTL_DAYS",
            "CEREBRO_TOPO_MAX_1SIMPLEX_MAX_WEIGHT",
            "CEREBRO_RETAIN_VERSIONS",
            "CEREBRO_RETAIN_DREAM_REPORTS",
            "CEREBRO_RETAIN_AUDIT_ROWS",
        ],
        "occipital" => &[
            "ANTHROPIC_API_KEY",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "OLLAMA_HOST",
        ],
        "imaginarium" => &["IMAGINARIUM_URL", "IMAGINARIUM_TOKEN"],
        "apexos-tools" | "apexos-net" => &[
            "TELEGRAM_BOT_TOKEN",
            "TELEGRAM_CHAT_ID",
            "NTFY_TOPIC",
            "PIPER_MODEL",
        ],
        _ => &[],
    }
}

pub fn is_never_key(key: &str) -> bool {
    NEVER.contains(&key)
}

/// Build the child environment. `parent` is `std::env::var` in production
/// and a stub in tests.
pub fn plugin_child_env(
    plugin_id: &str,
    plugin_env: Option<&HashMap<String, String>>,
    parent: impl Fn(&str) -> Option<String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for key in INHERIT
        .iter()
        .copied()
        .chain(extra_inherit(plugin_id).iter().copied())
    {
        if is_never_key(key) {
            continue;
        }
        if let Some(v) = parent(key) {
            out.insert(key.to_string(), v);
        }
    }
    if let Some(overlay) = plugin_env {
        for (k, v) in overlay {
            if is_never_key(k) {
                continue;
            }
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| (*v).to_string())
        }
    }

    #[test]
    fn tools_do_not_inherit_node_or_provider_secrets() {
        let env = plugin_child_env(
            "apexos-tools",
            None,
            parent(&[
                ("PATH", "/usr/bin"),
                ("AGENTD_WORKSPACE", "/var/lib/agentd/workspace"),
                ("AGENTD_TOKEN", "node-secret"),
                ("ANTHROPIC_API_KEY", "sk-ant"),
                ("XAI_API_KEY", "xai-secret"),
                ("OAI_API_KEY", "oai-secret"),
                ("OPENROUTER_API_KEY", "or-secret"),
                ("MESH_BRIDGE_TOKEN", "mesh"),
                ("SENSOR_BRIDGE_TOKEN", "sens"),
                ("IMAGINARIUM_TOKEN", "imag"),
                ("TELEGRAM_BOT_TOKEN", "tg"),
            ]),
        );
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(
            env.get("AGENTD_WORKSPACE").map(String::as_str),
            Some("/var/lib/agentd/workspace")
        );
        assert_eq!(
            env.get("TELEGRAM_BOT_TOKEN").map(String::as_str),
            Some("tg")
        );
        assert_eq!(env.get("APEXOS_LANDLOCK").map(String::as_str), None);
        let env_ll = plugin_child_env("apexos-tools", None, parent(&[("APEXOS_LANDLOCK", "0")]));
        assert_eq!(env_ll.get("APEXOS_LANDLOCK").map(String::as_str), Some("0"));
        for banned in [
            "AGENTD_TOKEN",
            "ANTHROPIC_API_KEY",
            "XAI_API_KEY",
            "OAI_API_KEY",
            "OPENROUTER_API_KEY",
            "MESH_BRIDGE_TOKEN",
            "SENSOR_BRIDGE_TOKEN",
            "IMAGINARIUM_TOKEN",
        ] {
            assert!(
                !env.contains_key(banned),
                "{banned} leaked into apexos-tools"
            );
        }
    }

    #[test]
    fn cerebro_may_inherit_anthropic_but_not_the_node_token() {
        let env = plugin_child_env(
            "cerebro",
            None,
            parent(&[
                ("ANTHROPIC_API_KEY", "sk-ant"),
                ("AGENTD_TOKEN", "node-secret"),
                ("CEREBRO_DATA_DIR", "/should-not-inherit-this-name"),
            ]),
        );
        assert_eq!(
            env.get("ANTHROPIC_API_KEY").map(String::as_str),
            Some("sk-ant")
        );
        assert!(!env.contains_key("AGENTD_TOKEN"));
        // CEREBRO_DATA_DIR comes from [plugin.env], not a blanket inherit.
        assert!(!env.contains_key("CEREBRO_DATA_DIR"));
    }

    #[test]
    fn imaginarium_inherits_proxy_token_not_xai_key() {
        let env = plugin_child_env(
            "imaginarium",
            None,
            parent(&[
                ("IMAGINARIUM_URL", "http://127.0.0.1:8791"),
                ("IMAGINARIUM_TOKEN", "proxy"),
                ("XAI_API_KEY", "xai-secret"),
            ]),
        );
        assert_eq!(
            env.get("IMAGINARIUM_TOKEN").map(String::as_str),
            Some("proxy")
        );
        assert_eq!(
            env.get("IMAGINARIUM_URL").map(String::as_str),
            Some("http://127.0.0.1:8791")
        );
        assert!(!env.contains_key("XAI_API_KEY"));
    }

    #[test]
    fn plugin_env_cannot_inject_the_node_token() {
        let mut overlay = HashMap::new();
        overlay.insert("AGENTD_TOKEN".into(), "stolen".into());
        overlay.insert("WEATHER_API_KEY".into(), "ok".into());
        let env = plugin_child_env("weather", Some(&overlay), parent(&[]));
        assert!(!env.contains_key("AGENTD_TOKEN"));
        assert_eq!(env.get("WEATHER_API_KEY").map(String::as_str), Some("ok"));
    }

    #[test]
    fn aditus_does_not_inherit_token_or_anthropic() {
        let mut overlay = HashMap::new();
        overlay.insert("ADITUS_TOKEN".into(), "stolen".into());
        overlay.insert("ADITUS_DB".into(), "/var/lib/aditus/aditus.db".into());
        let env = plugin_child_env(
            "aditus",
            Some(&overlay),
            parent(&[
                ("ADITUS_TOKEN", "from-parent"),
                ("ANTHROPIC_API_KEY", "sk-ant"),
                ("AGENTD_TOKEN", "node-secret"),
            ]),
        );
        assert!(!env.contains_key("ADITUS_TOKEN"));
        assert!(!env.contains_key("ANTHROPIC_API_KEY"));
        assert!(!env.contains_key("AGENTD_TOKEN"));
        assert_eq!(
            env.get("ADITUS_DB").map(String::as_str),
            Some("/var/lib/aditus/aditus.db")
        );
    }

    #[test]
    fn plugin_env_overlays_inherited_values() {
        let mut overlay = HashMap::new();
        overlay.insert("RUST_LOG".into(), "debug".into());
        overlay.insert("CEREBRO_DATA_DIR".into(), "/var/lib/agentd/cerebro".into());
        let env = plugin_child_env("cerebro", Some(&overlay), parent(&[("RUST_LOG", "warn")]));
        assert_eq!(env.get("RUST_LOG").map(String::as_str), Some("debug"));
        assert_eq!(
            env.get("CEREBRO_DATA_DIR").map(String::as_str),
            Some("/var/lib/agentd/cerebro")
        );
    }

    #[test]
    fn cerebro_inherits_gemini_jepa_l5_knobs_and_blocks_cerebro_api_token() {
        let mut overlay = HashMap::new();
        overlay.insert("CEREBRO_API_TOKEN".into(), "dashboard-token".into());
        let env = plugin_child_env(
            "cerebro",
            Some(&overlay),
            parent(&[
                ("GEMINI_API_KEY", "g-key"),
                ("CEREBRO_EMBED_MODEL", ""),
                ("CEREBRO_MODEL_DIR", "/var/lib/agentd/cerebro/models"),
                ("CEREBRO_INFER_DEVICE", "vulkan"),
                ("CEREBRO_INFER_PRECISION", "q8_0"),
                (
                    "CEREBRO_VL_JEPA_PATH",
                    "/var/lib/agentd/cerebro/models/vl.safetensors",
                ),
                ("CEREBRO_JEPA_ENABLED", "1"),
                ("CEREBRO_L5_APICAL_GAIN", "0.30"),
                ("CEREBRO_TOPO_GAIN", "0.15"),
                ("CEREBRO_VISION_BACKEND", "gemini"),
                ("CEREBRO_VISION_EMBED", "auto"),
                ("CEREBRO_API_TOKEN", "parent-dashboard-token"),
                ("AGENTD_TOKEN", "node-secret"),
            ]),
        );
        assert_eq!(env.get("GEMINI_API_KEY").map(String::as_str), Some("g-key"));
        assert_eq!(env.get("CEREBRO_EMBED_MODEL").map(String::as_str), Some(""));
        assert_eq!(
            env.get("CEREBRO_MODEL_DIR").map(String::as_str),
            Some("/var/lib/agentd/cerebro/models")
        );
        assert_eq!(
            env.get("CEREBRO_INFER_DEVICE").map(String::as_str),
            Some("vulkan")
        );
        assert_eq!(
            env.get("CEREBRO_INFER_PRECISION").map(String::as_str),
            Some("q8_0")
        );
        assert_eq!(
            env.get("CEREBRO_VL_JEPA_PATH").map(String::as_str),
            Some("/var/lib/agentd/cerebro/models/vl.safetensors")
        );
        assert_eq!(
            env.get("CEREBRO_JEPA_ENABLED").map(String::as_str),
            Some("1")
        );
        assert_eq!(
            env.get("CEREBRO_L5_APICAL_GAIN").map(String::as_str),
            Some("0.30")
        );
        assert_eq!(
            env.get("CEREBRO_TOPO_GAIN").map(String::as_str),
            Some("0.15")
        );
        assert_eq!(
            env.get("CEREBRO_VISION_BACKEND").map(String::as_str),
            Some("gemini")
        );
        assert_eq!(
            env.get("CEREBRO_VISION_EMBED").map(String::as_str),
            Some("auto")
        );
        assert!(!env.contains_key("CEREBRO_API_TOKEN"));
        assert!(!env.contains_key("AGENTD_TOKEN"));

        // Verify apexos-tools never receives GEMINI_API_KEY or CEREBRO_* knobs
        let tools_env = plugin_child_env(
            "apexos-tools",
            None,
            parent(&[
                ("GEMINI_API_KEY", "g-key"),
                ("CEREBRO_JEPA_ENABLED", "1"),
                ("CEREBRO_INFER_DEVICE", "vulkan"),
                ("CEREBRO_TOPO_GAIN", "0.15"),
            ]),
        );
        assert!(!tools_env.contains_key("GEMINI_API_KEY"));
        assert!(!tools_env.contains_key("CEREBRO_JEPA_ENABLED"));
        assert!(!tools_env.contains_key("CEREBRO_INFER_DEVICE"));
        assert!(!tools_env.contains_key("CEREBRO_TOPO_GAIN"));
    }
}
