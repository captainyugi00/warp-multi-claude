//! Diesel CRUD against the `claude_profiles` SQLite table.
//!
//! Each entry point opens a fresh read/write SQLite connection via
//! [`crate::persistence::establish_rw_connection`]. The persisted model
//! [`crate::persistence::model::ClaudeProfile`] stores `shared_paths` and
//! `extra_env_vars` as JSON strings; we serialize/deserialize them here at
//! the boundary so callers always work with typed Rust values.

#![cfg(feature = "local_fs")]

use std::collections::HashMap;
use std::path::Path;

use anyhow::{Context, Result};
use chrono::Utc;
use diesel::prelude::*;

use super::profile::ClaudeProfile;
use crate::persistence::{
    database_file_path, establish_rw_connection,
    model::{ClaudeProfile as DbClaudeProfile, NewClaudeProfile},
    schema::claude_profiles as claude_profiles_table,
};

/// Open a fresh writable connection to the user's SQLite database.
fn open_conn() -> Result<diesel::sqlite::SqliteConnection> {
    let path = database_file_path();
    let url = path.to_string_lossy().into_owned();
    establish_rw_connection(&url).with_context(|| {
        format!(
            "Could not open writable SQLite connection at {}",
            path.display()
        )
    })
}

/// List every Claude profile in the database, parsed into typed
/// [`ClaudeProfile`] values.
pub fn list_profiles() -> Result<Vec<ClaudeProfile>> {
    use claude_profiles_table::dsl::*;

    let mut conn = open_conn()?;
    let rows: Vec<DbClaudeProfile> = claude_profiles
        .load::<DbClaudeProfile>(&mut conn)
        .context("Could not load claude_profiles rows")?;
    rows.into_iter().map(ClaudeProfile::try_from).collect()
}

/// Insert a new Claude profile and return the resulting [`ClaudeProfile`]
/// (read back from the database so we get the auto-assigned `id`,
/// `created_at`, and `updated_at`).
pub fn insert_profile(
    profile_name: &str,
    sandbox: &Path,
    shared_paths_slice: &[String],
    extras: &HashMap<String, String>,
) -> Result<ClaudeProfile> {
    use claude_profiles_table::dsl::*;

    let shared_paths_json = serde_json::to_string(shared_paths_slice)
        .context("Could not serialize shared_paths to JSON")?;
    let extra_env_vars_json =
        serde_json::to_string(extras).context("Could not serialize extra_env_vars to JSON")?;

    let new_row = NewClaudeProfile {
        name: profile_name.to_string(),
        sandbox_dir: sandbox.to_string_lossy().into_owned(),
        shared_paths: shared_paths_json,
        extra_env_vars: extra_env_vars_json,
    };

    let mut conn = open_conn()?;
    diesel::insert_into(claude_profiles)
        .values(&new_row)
        .execute(&mut conn)
        .with_context(|| format!("Could not insert Claude profile '{}'", profile_name))?;

    // Read the row we just inserted. We look up by name because the row's
    // primary key is auto-generated and we don't have access to
    // `last_insert_rowid()` cleanly from Diesel. Names have a UNIQUE
    // constraint at the schema level, so this is unambiguous.
    let inserted: DbClaudeProfile = claude_profiles
        .filter(name.eq(profile_name))
        .first::<DbClaudeProfile>(&mut conn)
        .with_context(|| {
            format!(
                "Could not read back just-inserted Claude profile '{}'",
                profile_name
            )
        })?;

    ClaudeProfile::try_from(inserted)
}

/// Update an existing Claude profile in-place. Bumps `updated_at` to "now".
pub fn update_profile(
    profile_id: i32,
    profile_name: &str,
    sandbox: &Path,
    shared_paths_slice: &[String],
    extras: &HashMap<String, String>,
) -> Result<ClaudeProfile> {
    let shared_paths_json = serde_json::to_string(shared_paths_slice)
        .context("Could not serialize shared_paths to JSON")?;
    let extra_env_vars_json =
        serde_json::to_string(extras).context("Could not serialize extra_env_vars to JSON")?;

    let now = Utc::now().naive_utc();

    let mut conn = open_conn()?;
    diesel::update(claude_profiles_table::table.find(profile_id))
        .set((
            claude_profiles_table::name.eq(profile_name),
            claude_profiles_table::sandbox_dir.eq(sandbox.to_string_lossy().into_owned()),
            claude_profiles_table::shared_paths.eq(shared_paths_json),
            claude_profiles_table::extra_env_vars.eq(extra_env_vars_json),
            claude_profiles_table::updated_at.eq(now),
        ))
        .execute(&mut conn)
        .with_context(|| format!("Could not update Claude profile id={}", profile_id))?;

    let updated: DbClaudeProfile = claude_profiles_table::table
        .find(profile_id)
        .first::<DbClaudeProfile>(&mut conn)
        .with_context(|| {
            format!(
                "Could not read back just-updated Claude profile id={}",
                profile_id
            )
        })?;

    ClaudeProfile::try_from(updated)
}

/// Delete the Claude profile with the given id. No-op if it doesn't exist.
pub fn delete_profile(profile_id: i32) -> Result<()> {
    use claude_profiles_table::dsl::*;

    let mut conn = open_conn()?;
    diesel::delete(claude_profiles.find(profile_id))
        .execute(&mut conn)
        .with_context(|| format!("Could not delete Claude profile id={}", profile_id))?;
    Ok(())
}
