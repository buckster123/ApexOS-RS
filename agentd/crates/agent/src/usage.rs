//! Token + cache accounting for the human-facing "tokenomics / cache bank" insight (`UB-20`, `U5`).
//!
//! Cumulative since daemon boot, across all sessions and providers. Each completed
//! turn records its token tiers AND prices that turn immediately against the
//! `(backend, model)` that actually executed it — so switching to local `ollama`
//! later never wipes previously accumulated cloud spend to `$0.00`, and Google
//! Gemini / OpenRouter / xAI cache multipliers and `thoughtsTokenCount` reasoning
//! tokens are accounted accurately rather than using Anthropic-only multipliers.

use std::sync::Mutex;

const NANO_USD: f64 = 1_000_000_000.0;

/// Cumulative token counts and provider-accurate cost accounting.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsageStats {
    pub turns: u64,
    /// Uncached input tokens (full price).
    pub input_tokens: u64,
    /// Tokens served from prefix/context cache.
    pub cache_read_tokens: u64,
    /// Tokens written to explicit cache (Anthropic ~1.25× 5m TTL).
    pub cache_creation_tokens: u64,
    /// Visible completion output tokens.
    pub output_tokens: u64,
    /// Reasoning / thinking tokens (`thoughtsTokenCount` / `reasoning_tokens`).
    pub thinking_tokens: u64,
    /// Cumulative actual spend in nano-USD (`1e-9` USD) priced per-turn.
    pub spent_nano_usd: u64,
    /// Cumulative uncached baseline in nano-USD (`1e-9` USD) priced per-turn.
    pub uncached_nano_usd: u64,
    /// Net input-token-equivalents kept off the bill across all providers.
    pub banked_tokens_net: i64,
}

impl UsageStats {
    pub const fn zero() -> Self {
        Self {
            turns: 0,
            input_tokens: 0,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
            output_tokens: 0,
            thinking_tokens: 0,
            spent_nano_usd: 0,
            uncached_nano_usd: 0,
            banked_tokens_net: 0,
        }
    }

    /// All input tokens across the three tiers — the denominator for the hit rate.
    pub fn total_input(&self) -> u64 {
        self.input_tokens + self.cache_read_tokens + self.cache_creation_tokens
    }

    /// Fraction of input served from cache, 0.0–1.0. Zero when nothing has run.
    pub fn cache_hit_rate(&self) -> f64 {
        let t = self.total_input();
        if t == 0 {
            0.0
        } else {
            self.cache_read_tokens as f64 / t as f64
        }
    }

    pub fn spent_usd(&self) -> f64 {
        self.spent_nano_usd as f64 / NANO_USD
    }

    pub fn uncached_usd(&self) -> f64 {
        self.uncached_nano_usd as f64 / NANO_USD
    }

    pub fn saved_usd(&self) -> f64 {
        (self.uncached_usd() - self.spent_usd()).max(0.0)
    }
}

/// Approximate multi-provider input/output price in USD per 1M tokens (`UB-20`).
/// Local substrates (`ollama` / `vllm`) report `(0.0, 0.0)`.
pub fn model_pricing(backend: &str, model: &str) -> (f64, f64) {
    if matches!(backend, "ollama" | "vllm") {
        return (0.0, 0.0);
    }
    let m = model.to_ascii_lowercase();
    if m.contains("flash-lite") {
        (0.10, 0.40)
    } else if m.contains("gemini-2.5-flash")
        || m.contains("gemini-3-flash")
        || m.contains("gemini-3.1-flash")
    {
        (0.30, 2.50)
    } else if m.contains("gemini-2.5-pro") || m.contains("gemini-3") {
        (1.25, 10.0)
    } else if m.contains("grok-4") || m.contains("grok-3") {
        (3.0, 15.0)
    } else if m.contains("haiku") {
        (1.0, 5.0)
    } else if m.contains("sonnet") {
        (3.0, 15.0)
    } else if m.contains("fable") || m.contains("mythos") || m.contains("opus") {
        (10.0, 50.0)
    } else {
        (3.0, 15.0)
    }
}

/// Provider-specific cache read/write multipliers (`(cache_read_mult, cache_write_mult)`).
pub fn cache_multipliers(backend: &str, model: &str) -> (f64, f64) {
    let m = model.to_ascii_lowercase();
    if backend == "anthropic" || m.contains("claude") {
        (0.10, 1.25)
    } else if backend == "gemini" || m.contains("gemini") {
        // Google Gemini implicit/explicit context caching bills cached tokens at 0.25×
        // with no separate per-turn write surcharge on implicit prefix hits.
        (0.25, 1.00)
    } else {
        // OpenAI / xAI / ApexRouter / OpenRouter automatic prefix cache (~0.50× read, 1.0× write).
        (0.50, 1.00)
    }
}

/// Pure per-turn `(spent_usd, uncached_baseline_usd, banked_tokens_delta)` calculator.
pub fn turn_economics(
    backend: &str,
    model: &str,
    input: u64,
    cache_read: u64,
    cache_creation: u64,
    output: u64,
    thinking: u64,
) -> (f64, f64, i64) {
    let (in_price, out_price) = model_pricing(backend, model);
    let (read_mult, write_mult) = cache_multipliers(backend, model);
    let m = 1_000_000.0_f64;
    let total_out = output.saturating_add(thinking) as f64;
    let spent = (input as f64 + cache_creation as f64 * write_mult + cache_read as f64 * read_mult)
        / m
        * in_price
        + total_out / m * out_price;
    let total_in = (input + cache_read + cache_creation) as f64;
    let uncached = total_in / m * in_price + total_out / m * out_price;
    let banked =
        (cache_read as f64 * (1.0 - read_mult)) - (cache_creation as f64 * (write_mult - 1.0));
    (spent.max(0.0), uncached.max(0.0), banked.round() as i64)
}

static USAGE: Mutex<UsageStats> = Mutex::new(UsageStats::zero());

/// Record one completed turn's usage with its exact `(backend, model)` pricing (`UB-20`).
pub fn record_turn_usage_for(
    backend: &str,
    model: &str,
    input: u64,
    cache_read: u64,
    cache_creation: u64,
    output: u64,
    thinking: u64,
) {
    let (spent, uncached, banked) = turn_economics(
        backend,
        model,
        input,
        cache_read,
        cache_creation,
        output,
        thinking,
    );
    let spent_nano = (spent * NANO_USD).round().max(0.0) as u64;
    let uncached_nano = (uncached * NANO_USD).round().max(0.0) as u64;
    if let Ok(mut s) = USAGE.lock() {
        s.turns += 1;
        s.input_tokens += input;
        s.cache_read_tokens += cache_read;
        s.cache_creation_tokens += cache_creation;
        s.output_tokens += output;
        s.thinking_tokens += thinking;
        s.spent_nano_usd = s.spent_nano_usd.saturating_add(spent_nano);
        s.uncached_nano_usd = s.uncached_nano_usd.saturating_add(uncached_nano);
        s.banked_tokens_net = s.banked_tokens_net.saturating_add(banked);
    }
}

/// Legacy 4-arg helper (defaults to Anthropic Sonnet multipliers).
pub fn record_turn_usage(input: u64, cache_read: u64, cache_creation: u64, output: u64) {
    record_turn_usage_for(
        "anthropic",
        "claude-sonnet-4-6",
        input,
        cache_read,
        cache_creation,
        output,
        0,
    );
}

/// Snapshot the cumulative stats (for `GET /api/usage`).
pub fn snapshot() -> UsageStats {
    USAGE.lock().map(|s| *s).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn total_input_sums_all_three_tiers() {
        let u = UsageStats {
            input_tokens: 100,
            cache_read_tokens: 900,
            cache_creation_tokens: 50,
            ..UsageStats::zero()
        };
        assert_eq!(u.total_input(), 1050);
    }

    #[test]
    fn cache_hit_rate_is_read_over_total_input() {
        let u = UsageStats {
            input_tokens: 100,
            cache_read_tokens: 900,
            cache_creation_tokens: 0,
            ..UsageStats::zero()
        };
        assert!((u.cache_hit_rate() - 0.9).abs() < 1e-9);
        assert_eq!(
            UsageStats::zero().cache_hit_rate(),
            0.0,
            "no divide-by-zero on a cold daemon"
        );
    }

    #[test]
    fn provider_economics_distinguish_gemini_anthropic_and_local_ollama_ub20() {
        let (g_spent, g_uncached, g_banked) = turn_economics(
            "gemini",
            "gemini-2.5-pro",
            200_000,
            800_000,
            0,
            10_000,
            5_000,
        );
        // Gemini 0.25x cache read -> 75% discount on 800k cached tokens = 600k banked
        assert_eq!(g_banked, 600_000);
        assert!(g_spent < g_uncached);

        let (o_spent, o_uncached, _) =
            turn_economics("ollama", "qwen3:8b", 100_000, 0, 0, 4_000, 0);
        assert_eq!(o_spent, 0.0);
        assert_eq!(o_uncached, 0.0);
    }
}
