//! Per-session sandboxed Claude Code profiles.
//!
//! Each profile is a user-defined sandbox directory that the `claude` CLI is
//! pointed at via `CLAUDE_CONFIG_DIR` when Warp spawns a shell. The credentials
//! (`.credentials.json`) live privately inside the sandbox so different
//! accounts don't collide, while session/project/history subpaths are linked
//! back to the real `~/.claude/` so locally-saved Claude sessions remain
//! reachable across profiles.
//!
//! See `crates/persistence/migrations/2026-05-14-120000_add_claude_profiles_table/`
//! for the storage schema.

#![cfg_attr(not(feature = "local_fs"), allow(dead_code))]

pub mod env;
pub mod profile;
pub mod sandbox;

#[cfg(feature = "local_fs")]
mod db;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

pub use profile::ClaudeProfile;

use warpui::{Entity, ModelContext, SingletonEntity};

/// Singleton that owns the in-memory list of Claude profiles. Settings UI and
/// the command palette observe this model so they re-render when profiles are
/// added/removed.
pub struct ClaudeProfilesManager {
    profiles: Vec<Arc<ClaudeProfile>>,
}

/// Event emitted whenever the profile list changes.
#[derive(Debug, Clone)]
pub enum ClaudeProfilesEvent {
    Changed,
}

impl Entity for ClaudeProfilesManager {
    type Event = ClaudeProfilesEvent;
}
impl SingletonEntity for ClaudeProfilesManager {}

impl ClaudeProfilesManager {
    #[cfg_attr(not(feature = "local_fs"), allow(unused_variables))]
    pub fn new(ctx: &mut ModelContext<Self>) -> Self {
        let mut manager = Self {
            profiles: Vec::new(),
        };
        #[cfg(feature = "local_fs")]
        {
            manager.reload(ctx);
        }
        manager
    }

    /// Snapshot of the currently-loaded profiles. Cheap clone of `Arc`s.
    pub fn list(&self) -> Vec<Arc<ClaudeProfile>> {
        self.profiles.clone()
    }

    pub fn get_by_id(&self, id: i32) -> Option<Arc<ClaudeProfile>> {
        self.profiles.iter().find(|p| p.id == id).cloned()
    }

    #[allow(dead_code)]
    pub fn get_by_name(&self, name: &str) -> Option<Arc<ClaudeProfile>> {
        self.profiles.iter().find(|p| p.name == name).cloned()
    }

    /// Re-read the profile list from the database and run sandbox repair on
    /// each so junctions/hard links re-materialize if the user (or an
    /// anti-malware tool) deleted them. Idempotent.
    #[cfg(feature = "local_fs")]
    pub fn reload(&mut self, ctx: &mut ModelContext<Self>) {
        match db::list_profiles() {
            Ok(profiles) => {
                let real_claude_dir = sandbox::real_claude_dir();
                for p in &profiles {
                    if let Err(e) = sandbox::repair_sandbox(p, &real_claude_dir) {
                        log::warn!(
                            "Could not repair sandbox for Claude profile '{name}': {e:?}",
                            name = p.name
                        );
                    }
                }
                self.profiles = profiles.into_iter().map(Arc::new).collect();
                Self::notify_changed(ctx);
            }
            Err(e) => {
                log::warn!("Could not load Claude profiles from database: {e:?}");
            }
        }
    }

    #[cfg(not(feature = "local_fs"))]
    pub fn reload(&mut self, _ctx: &mut ModelContext<Self>) {}

    /// Signal that the profile list changed. We both `emit` (for
    /// `subscribe_to_model` listeners, e.g. the settings page) and `notify`
    /// (for `observe` listeners, e.g. the new-session command-palette data
    /// source). These are two distinct dispatch paths in warpui — emitting
    /// alone would silently skip observers, which is exactly what made newly
    /// created profiles fail to appear in the new-tab picker.
    #[cfg(feature = "local_fs")]
    fn notify_changed(ctx: &mut ModelContext<Self>) {
        ctx.emit(ClaudeProfilesEvent::Changed);
        ctx.notify();
    }

    /// Create a new profile. `sandbox_dir` is optional; if `None`, a
    /// default path under `%APPDATA%\warp\claude-profiles\<slug>` is used.
    /// Materializes the sandbox on disk before returning.
    #[cfg(feature = "local_fs")]
    pub fn create(
        &mut self,
        name: String,
        sandbox_dir: Option<PathBuf>,
        shared_paths: Vec<String>,
        extra_env_vars: HashMap<String, String>,
        ctx: &mut ModelContext<Self>,
    ) -> anyhow::Result<Arc<ClaudeProfile>> {
        let sandbox_dir = sandbox_dir.unwrap_or_else(|| sandbox::default_sandbox_dir(&name));
        let profile = db::insert_profile(&name, &sandbox_dir, &shared_paths, &extra_env_vars)?;
        let real_claude_dir = sandbox::real_claude_dir();
        sandbox::materialize_sandbox(&profile, &real_claude_dir)?;
        let arc = Arc::new(profile);
        self.profiles.push(arc.clone());
        Self::notify_changed(ctx);
        Ok(arc)
    }

    /// Update an existing profile. Re-runs sandbox materialization so newly
    /// added shared paths get linked.
    #[cfg(feature = "local_fs")]
    pub fn update(
        &mut self,
        id: i32,
        name: String,
        sandbox_dir: PathBuf,
        shared_paths: Vec<String>,
        extra_env_vars: HashMap<String, String>,
        ctx: &mut ModelContext<Self>,
    ) -> anyhow::Result<Arc<ClaudeProfile>> {
        let profile = db::update_profile(id, &name, &sandbox_dir, &shared_paths, &extra_env_vars)?;
        let real_claude_dir = sandbox::real_claude_dir();
        sandbox::materialize_sandbox(&profile, &real_claude_dir)?;
        let arc = Arc::new(profile);
        if let Some(slot) = self.profiles.iter_mut().find(|p| p.id == id) {
            *slot = arc.clone();
        } else {
            self.profiles.push(arc.clone());
        }
        Self::notify_changed(ctx);
        Ok(arc)
    }

    /// Delete a profile. If `delete_sandbox` is true, also removes the
    /// sandbox directory from disk (along with any junctions inside it; the
    /// real `~/.claude/` is untouched since junctions are link-only).
    #[cfg(feature = "local_fs")]
    pub fn delete(
        &mut self,
        id: i32,
        delete_sandbox: bool,
        ctx: &mut ModelContext<Self>,
    ) -> anyhow::Result<()> {
        let prior = self.get_by_id(id);
        db::delete_profile(id)?;
        if delete_sandbox {
            if let Some(p) = prior {
                if let Err(e) = sandbox::delete_sandbox(&p) {
                    log::warn!(
                        "Could not delete sandbox dir for Claude profile '{name}': {e:?}",
                        name = p.name
                    );
                }
            }
        }
        self.profiles.retain(|p| p.id != id);
        Self::notify_changed(ctx);
        Ok(())
    }
}

/// Register the singleton with the app context. Wire this from `app/src/lib.rs`
/// alongside the other `*::register(ctx)` calls.
pub fn register(app: &mut impl warpui::AddSingletonModel) {
    app.add_singleton_model(ClaudeProfilesManager::new);
}
