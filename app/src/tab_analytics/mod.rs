//! Live per-tab analytics primitives: Claude token usage (parsed from session
//! logs), cost estimation, and process-tree CPU/RAM sampling. Pure logic; the
//! app model and status-bar UI that consume these live elsewhere.

pub mod account_usage;
pub mod model;
pub mod pricing;
pub mod resources;
pub mod usage;

use std::collections::BTreeMap;

/// Token counters for one model, summed over a period.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TokenCounts {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_creation: u64,
}

impl TokenCounts {
    pub fn total(&self) -> u64 {
        self.input + self.output + self.cache_read + self.cache_creation
    }
}

/// A profile's Claude usage for the current local day, parsed from session logs.
#[derive(Debug, Clone, Default)]
pub struct UsageSnapshot {
    pub tokens_by_model: BTreeMap<String, TokenCounts>,
    pub total_tokens: u64,
    /// Estimated cost (USD) from token counts x public per-model prices.
    pub est_cost_usd: f64,
}

/// CPU/RAM of a shell process subtree.
#[derive(Debug, Clone, Default)]
pub struct ResourceSnapshot {
    /// Summed CPU usage percent (can exceed 100 across multiple cores).
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub process_count: usize,
}
