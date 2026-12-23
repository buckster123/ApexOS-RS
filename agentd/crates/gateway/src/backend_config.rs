//! Inference-backend selection persistence — the voice-config pattern applied to the
//! {backend, model, oai_base_url} trio. The operator's live choice (Settings / POST
//! /api/backend|model) persists here and wins over /etc/agentd/env on restart; env is
//! the seed for a fresh node only. agentd resolves this at boot via `resolve_boot`
//! BEFORE the shared arcs are created, so the whole daemon (router, council, vast
//! revert) sees one consistent resolved config.
//!
//! Pure precedence, per field: persisted (non-empty) > env (non-empty) > default.
//! Defaults are backend-aware — notably `openrouter` and `xai` get their canonical
//! base URLs, so selecting either can never strand requests at the ollama localhost
//! default (the footgun the curl-era swap had).

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BackendConfig {
    #[serde(default)]
    pub backend: String, // gemini | apexrouter | anthropic | openrouter | xai | ollama | vllm | oai
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub oai_base_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thinking_level: String, // "" / "auto" | "minimal" | "low" | "medium" | "high"
}

/// The closed set POST /api/backend accepts. Anything else is a typo and is rejected
/// explicitly rather than falling through to a different provider.
pub const KNOWN_BACKENDS: &[&str] = &[
    "gemini",
    "apexrouter",
    "anthropic",
    "openrouter",
    "xai",
    "ollama",
    "vllm",
    "oai",
];

pub fn backend_valid(s: &str) -> bool {
    KNOWN_BACKENDS.contains(&s)
}

/// Per-backend default model (single source — agentd boot uses this too).
pub fn default_model_for(backend: &str) -> &'static str {
    match backend {
        "gemini" | "apexrouter" => "gemini-2.5-flash",
        "ollama" | "vllm" => "qwen3:27b",
        "openrouter" => "qwen/qwen3-70b-a3b",
        "xai" => "grok-4.5",
        _ => "claude-sonnet-4-6",
    }
}

/// Per-backend default base URL. `apexrouter`, `openrouter`, and `xai` each have one
/// canonical endpoint; local OAI backends default to ollama's port (`11434`).
pub fn default_url_for(backend: &str) -> &'static str {
    match backend {
        "apexrouter" => "http://127.0.0.1:8888/v1",
        "openrouter" => "https://openrouter.ai/api/v1",
        "xai" => "https://api.x.ai/v1",
        "gemini" => "https://generativelanguage.googleapis.com/v1beta",
        _ => "http://localhost:11434/v1",
    }
}

/// True when `model` clearly belongs to a different provider family than `backend`.
/// Used on backend switch so a stranded `claude-*` id never hits `gemini` / `api.x.ai`
/// (and vice versa). `apexrouter` proxies multiple model families, so any non-empty id
/// is accepted there.
pub fn model_family_mismatch(backend: &str, model: &str) -> bool {
    let m = model.trim().trim_start_matches("models/");
    if m.is_empty() {
        return true;
    }
    let m = m.to_ascii_lowercase();
    match backend {
        "gemini" => {
            m.starts_with("claude-") || m.starts_with("grok-") || m.contains('/') || m.contains(':')
        }
        "apexrouter" => false,
        "anthropic" => {
            m.starts_with("gemini-")
                || m.starts_with("gemma-")
                || m.starts_with("grok-")
                || m.contains('/')
                || m.contains(':')
        }
        "xai" => {
            m.starts_with("claude-")
                || m.starts_with("gemini-")
                || m.contains('/')
                || m.contains(':')
        }
        "openrouter" => {
            m.starts_with("claude-") || m.starts_with("grok-") || m.starts_with("gemini-")
        }
        "ollama" | "vllm" | "oai" => m.starts_with("claude-"),
        _ => false,
    }
}

pub fn config_path() -> String {
    std::env::var("AGENTD_BACKEND_CONFIG")
        .unwrap_or_else(|_| "/var/lib/agentd/backend_config.json".into())
}

/// The persisted operator choice, if any. `None` on a fresh node / unreadable file.
pub fn load_persisted() -> Option<BackendConfig> {
    let raw = std::fs::read_to_string(config_path()).ok()?;
    serde_json::from_str::<BackendConfig>(&raw).ok()
}

/// Best-effort persist — the in-memory arcs are already live for the next turn, so a
/// write failure only costs restart-durability (mirrors voice/sensor config).
pub fn persist(cfg: &BackendConfig) {
    if let Ok(s) = serde_json::to_string_pretty(cfg) {
        if let Err(e) = std::fs::write(config_path(), s) {
            eprintln!(
                "[gateway] persist backend config to {} failed: {e}",
                config_path()
            );
        }
    }
}

/// Pure boot resolution: overlay the persisted choice on the env seed, then fill
/// remaining gaps with backend-aware defaults. Unit-tested; agentd calls this once.
pub fn resolve_boot(
    env_backend: &str,
    env_model: &str,
    env_url: &str,
    persisted: Option<&BackendConfig>,
) -> BackendConfig {
    let pick = |file: Option<&str>, env: &str| -> String {
        match file {
            Some(f) if !f.trim().is_empty() => f.trim().to_string(),
            _ if !env.trim().is_empty() => env.trim().to_string(),
            _ => String::new(),
        }
    };
    let backend = {
        let b = pick(persisted.map(|p| p.backend.as_str()), env_backend).to_lowercase();
        if backend_valid(&b) {
            b
        } else {
            "anthropic".into()
        }
    };
    let model = {
        let m = pick(persisted.map(|p| p.model.as_str()), env_model);
        if m.is_empty() {
            default_model_for(&backend).to_string()
        } else {
            m
        }
    };
    let oai_base_url = {
        let u = pick(persisted.map(|p| p.oai_base_url.as_str()), env_url);
        if u.is_empty() {
            default_url_for(&backend).to_string()
        } else {
            u
        }
    };
    let thinking_level = persisted
        .map(|p| p.thinking_level.trim())
        .filter(|s| !s.is_empty() && *s != "auto")
        .and_then(apexos_agent::normalize_thinking_level)
        .filter(|s| *s != "auto")
        .unwrap_or("")
        .to_string();
    BackendConfig {
        backend,
        model,
        oai_base_url,
        thinking_level,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fresh_node_env_only() {
        let c = resolve_boot("openrouter", "", "", None);
        assert_eq!(c.backend, "openrouter");
        assert_eq!(c.model, "qwen/qwen3-70b-a3b");
        assert_eq!(c.oai_base_url, "https://openrouter.ai/api/v1");
    }

    #[test]
    fn defaults_when_nothing_set() {
        let c = resolve_boot("", "", "", None);
        assert_eq!(c.backend, "anthropic");
        assert_eq!(c.model, "claude-sonnet-4-6");
        assert_eq!(c.oai_base_url, "http://localhost:11434/v1");
    }

    #[test]
    fn persisted_wins_over_env() {
        let file = BackendConfig {
            backend: "ollama".into(),
            model: "qwen3.6:27b".into(),
            oai_base_url: "http://192.168.0.42:11434/v1".into(),
            thinking_level: String::new(),
        };
        let c = resolve_boot("anthropic", "claude-opus-4-8", "", Some(&file));
        assert_eq!(c.backend, "ollama");
        assert_eq!(c.model, "qwen3.6:27b");
        assert_eq!(c.oai_base_url, "http://192.168.0.42:11434/v1");
    }

    #[test]
    fn partial_persisted_fills_from_env_then_default() {
        // Backend persisted, model not: env model wins, URL falls to backend default.
        let file = BackendConfig {
            backend: "openrouter".into(),
            ..Default::default()
        };
        let c = resolve_boot("anthropic", "google/gemma-4-31b-it", "", Some(&file));
        assert_eq!(c.backend, "openrouter");
        assert_eq!(c.model, "google/gemma-4-31b-it");
        assert_eq!(c.oai_base_url, "https://openrouter.ai/api/v1");
    }

    #[test]
    fn bogus_backend_falls_to_anthropic() {
        let file = BackendConfig {
            backend: "openroutr".into(),
            ..Default::default()
        };
        let c = resolve_boot("", "", "", Some(&file));
        assert_eq!(c.backend, "anthropic");
        assert_eq!(c.model, "claude-sonnet-4-6");
    }

    #[test]
    fn round_trip_serde() {
        let c = BackendConfig {
            backend: "openrouter".into(),
            model: "qwen/qwen3.6-27b".into(),
            oai_base_url: "https://openrouter.ai/api/v1".into(),
            thinking_level: String::new(),
        };
        let s = serde_json::to_string(&c).unwrap();
        assert_eq!(serde_json::from_str::<BackendConfig>(&s).unwrap(), c);
    }

    #[test]
    fn fresh_node_xai_defaults() {
        let c = resolve_boot("xai", "", "", None);
        assert_eq!(c.backend, "xai");
        assert_eq!(c.model, "grok-4.5");
        assert_eq!(c.oai_base_url, "https://api.x.ai/v1");
    }

    #[test]
    fn model_family_mismatch_detects_stranded_ids() {
        assert!(model_family_mismatch("xai", "claude-sonnet-4-6"));
        assert!(model_family_mismatch("xai", "qwen/qwen3-70b"));
        assert!(!model_family_mismatch("xai", "grok-4.5"));
        assert!(model_family_mismatch("anthropic", "grok-4.5"));
        assert!(model_family_mismatch("anthropic", "gemini-2.5-pro"));
        assert!(!model_family_mismatch("anthropic", "claude-opus-4-8"));
        assert!(model_family_mismatch("gemini", "claude-sonnet-4-6"));
        assert!(model_family_mismatch("gemini", "qwen3:27b"));
        assert!(!model_family_mismatch("gemini", "gemini-3-flash-preview"));
        assert!(!model_family_mismatch("apexrouter", "claude-sonnet-4-6"));
        assert!(!model_family_mismatch("apexrouter", "gemini-2.5-pro"));
        assert!(model_family_mismatch("xai", ""));
    }

    #[test]
    fn fresh_node_gemini_and_apexrouter_defaults() {
        let g = resolve_boot("gemini", "", "", None);
        assert_eq!(g.backend, "gemini");
        assert_eq!(g.model, "gemini-2.5-flash");

        let ar = resolve_boot("apexrouter", "", "", None);
        assert_eq!(ar.backend, "apexrouter");
        assert_eq!(ar.model, "gemini-2.5-flash");
        assert_eq!(ar.oai_base_url, "http://127.0.0.1:8888/v1");
    }
}
