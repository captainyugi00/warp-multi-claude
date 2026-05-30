//! Rust-side, fully-parsed view of a Claude profile row.
//!
//! The database stores `shared_paths` and `extra_env_vars` as JSON strings;
//! [`ClaudeProfile`] exposes them as typed Rust values. The
//! [`TryFrom<persistence::model::ClaudeProfile>`] impl performs the parsing.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Context;
use chrono::NaiveDateTime;

/// A Claude Code profile that owns its own sandbox `.claude/` directory.
///
/// The sandbox dir is what `CLAUDE_CONFIG_DIR` points at when Warp spawns a
/// shell against this profile. Anything listed in [`Self::shared_paths`] is
/// symlinked/junctioned back to the real `~/.claude/` so locally-saved
/// sessions remain reachable across profiles.
#[derive(Debug, Clone)]
pub struct ClaudeProfile {
    pub id: i32,
    pub name: String,
    pub sandbox_dir: PathBuf,
    /// Relative paths under `.claude/` that should be linked back to real `~/.claude/`.
    /// Defaults: ["sessions", "projects", "plans", "tasks", "history.jsonl"].
    pub shared_paths: Vec<String>,
    /// Additional env vars applied on session launch (e.g. `ANTHROPIC_API_KEY`).
    pub extra_env_vars: HashMap<String, String>,
    #[allow(dead_code)]
    pub created_at: NaiveDateTime,
    #[allow(dead_code)]
    pub updated_at: NaiveDateTime,
}

impl ClaudeProfile {
    /// Default shared-paths list used when creating a new profile.
    ///
    /// Anything in this list is linked back to the real `~/.claude/` so it is
    /// shared across profiles. Everything else (notably `.credentials.json`)
    /// stays private to the sandbox.
    pub fn default_shared_paths() -> Vec<String> {
        vec![
            "sessions".to_string(),
            "projects".to_string(),
            "plans".to_string(),
            "tasks".to_string(),
            "history.jsonl".to_string(),
        ]
    }

    /// The actual `.claude/` directory inside this profile's sandbox — this
    /// is what `CLAUDE_CONFIG_DIR` is set to.
    pub fn claude_config_dir(&self) -> PathBuf {
        self.sandbox_dir.join(".claude")
    }
}

impl TryFrom<crate::persistence::model::ClaudeProfile> for ClaudeProfile {
    type Error = anyhow::Error;

    fn try_from(row: crate::persistence::model::ClaudeProfile) -> anyhow::Result<Self> {
        let shared_paths: Vec<String> =
            serde_json::from_str(&row.shared_paths).with_context(|| {
                format!(
                    "Could not parse shared_paths JSON for Claude profile '{}'",
                    row.name
                )
            })?;
        let extra_env_vars: HashMap<String, String> = serde_json::from_str(&row.extra_env_vars)
            .with_context(|| {
                format!(
                    "Could not parse extra_env_vars JSON for Claude profile '{}'",
                    row.name
                )
            })?;
        Ok(ClaudeProfile {
            id: row.id,
            name: row.name,
            sandbox_dir: PathBuf::from(row.sandbox_dir),
            shared_paths,
            extra_env_vars,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
    }
}
