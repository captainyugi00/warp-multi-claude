//! Builds the environment variables that Warp injects when launching a shell
//! against a particular Claude profile.

use std::collections::HashMap;
use std::ffi::OsString;

use super::profile::ClaudeProfile;

/// Build the environment-variable map for a Claude profile.
///
/// Always sets `CLAUDE_CONFIG_DIR` to the profile's sandboxed `.claude/`
/// directory, then layers the user-supplied `extra_env_vars` on top (which
/// allows overriding `CLAUDE_CONFIG_DIR` if the user really wants to).
pub fn build_env_vars(profile: &ClaudeProfile) -> HashMap<OsString, OsString> {
    let mut env: HashMap<OsString, OsString> = HashMap::new();
    env.insert(
        OsString::from("CLAUDE_CONFIG_DIR"),
        profile.claude_config_dir().into_os_string(),
    );
    for (k, v) in &profile.extra_env_vars {
        env.insert(OsString::from(k), OsString::from(v));
    }
    env
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDateTime;
    use std::path::PathBuf;

    #[test]
    fn build_env_vars_includes_claude_config_dir_and_extras() {
        let mut extras = HashMap::new();
        extras.insert("ANTHROPIC_API_KEY".to_string(), "sk-test".to_string());

        let profile = ClaudeProfile {
            id: 1,
            name: "work".to_string(),
            sandbox_dir: PathBuf::from("/tmp/warp/claude-profiles/work"),
            shared_paths: ClaudeProfile::default_shared_paths(),
            extra_env_vars: extras,
            created_at: NaiveDateTime::default(),
            updated_at: NaiveDateTime::default(),
        };

        let env = build_env_vars(&profile);

        assert_eq!(
            env.get(&OsString::from("CLAUDE_CONFIG_DIR")),
            Some(&profile.claude_config_dir().into_os_string()),
        );
        assert_eq!(
            env.get(&OsString::from("ANTHROPIC_API_KEY")),
            Some(&OsString::from("sk-test")),
        );
    }
}
