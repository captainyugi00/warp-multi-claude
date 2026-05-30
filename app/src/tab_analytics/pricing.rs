//! Public per-model Claude token prices and cost estimation.

use std::collections::BTreeMap;

use crate::tab_analytics::TokenCounts;

/// USD price per 1,000,000 tokens for a single model.
struct ModelPricing {
    input: f64,
    output: f64,
    cache_creation: f64,
    cache_read: f64,
}

const OPUS_PRICING: ModelPricing = ModelPricing {
    input: 15.0,
    output: 75.0,
    cache_creation: 18.75,
    cache_read: 1.50,
};

const SONNET_PRICING: ModelPricing = ModelPricing {
    input: 3.0,
    output: 15.0,
    cache_creation: 3.75,
    cache_read: 0.30,
};

const HAIKU_PRICING: ModelPricing = ModelPricing {
    input: 0.80,
    output: 4.0,
    cache_creation: 1.0,
    cache_read: 0.08,
};

/// Number of tokens that each per-million price applies to.
const TOKENS_PER_PRICE_UNIT: f64 = 1_000_000.0;

/// Resolves the price table for `model`, matching the model name
/// case-insensitively by substring. Unknown models fall back to Sonnet
/// pricing.
fn pricing_for_model(model: &str) -> &'static ModelPricing {
    let model = model.to_ascii_lowercase();
    if model.contains("opus") {
        &OPUS_PRICING
    } else if model.contains("haiku") {
        &HAIKU_PRICING
    } else {
        // Covers "sonnet" explicitly and all unknown models.
        &SONNET_PRICING
    }
}

/// Estimates the total USD cost of the given per-model token counts using
/// public per-million-token prices.
pub fn estimate_cost(tokens_by_model: &BTreeMap<String, TokenCounts>) -> f64 {
    tokens_by_model
        .iter()
        .map(|(model, counts)| {
            let pricing = pricing_for_model(model);
            (counts.input as f64 * pricing.input
                + counts.output as f64 * pricing.output
                + counts.cache_creation as f64 * pricing.cache_creation
                + counts.cache_read as f64 * pricing.cache_read)
                / TOKENS_PER_PRICE_UNIT
        })
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opus_one_million_input_and_output() {
        let mut tokens_by_model = BTreeMap::new();
        tokens_by_model.insert(
            "claude-opus-4-7".to_string(),
            TokenCounts {
                input: 1_000_000,
                output: 1_000_000,
                cache_read: 0,
                cache_creation: 0,
            },
        );

        // 1M input * $15/M + 1M output * $75/M = 90.0
        let cost = estimate_cost(&tokens_by_model);
        assert!((cost - 90.0).abs() < 1e-9, "expected 90.0, got {cost}");
    }

    #[test]
    fn unknown_model_falls_back_to_sonnet() {
        let mut tokens_by_model = BTreeMap::new();
        tokens_by_model.insert(
            "some-future-model".to_string(),
            TokenCounts {
                input: 1_000_000,
                output: 0,
                cache_read: 0,
                cache_creation: 0,
            },
        );

        // Sonnet input price is $3/M.
        let cost = estimate_cost(&tokens_by_model);
        assert!((cost - 3.0).abs() < 1e-9, "expected 3.0, got {cost}");
    }

    #[test]
    fn haiku_cache_pricing() {
        let mut tokens_by_model = BTreeMap::new();
        tokens_by_model.insert(
            "claude-haiku-4".to_string(),
            TokenCounts {
                input: 0,
                output: 0,
                cache_read: 1_000_000,
                cache_creation: 1_000_000,
            },
        );

        // 1M cache_read * $0.08/M + 1M cache_creation * $1.0/M = 1.08
        let cost = estimate_cost(&tokens_by_model);
        assert!((cost - 1.08).abs() < 1e-9, "expected 1.08, got {cost}");
    }
}
