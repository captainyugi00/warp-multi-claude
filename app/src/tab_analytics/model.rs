//! The app-facing analytics model. Holds a persistent process sampler and the
//! latest [`AnalyticsSnapshot`] for the active terminal pane. The workspace
//! view drives [`TabAnalytics::refresh`] on a timer, passing the active pane's
//! profile id + shell pid; the bottom status bar reads [`TabAnalytics::snapshot`].

use std::path::{Path, PathBuf};

use warpui::{Entity, ModelContext, SingletonEntity};

use crate::claude_profiles::{sandbox, ClaudeProfilesManager};
use crate::pane_group::ActivePaneAnalyticsInfo;

use super::account_usage::AccountUsage;
use super::resources::ResourceSampler;
use super::{account_usage, usage, ResourceSnapshot, UsageSnapshot};

/// Recompute the (heavier) session-log usage parse once every N refresh ticks.
/// Resource sampling, which is cheap, happens every tick.
const USAGE_RECOMPUTE_EVERY_TICKS: u64 = 3;

/// Re-fetch the per-account `/usage` data (a network call) at most once every
/// N ticks. At the ~2s tick interval this is roughly every 60s.
const ACCOUNT_USAGE_REFETCH_EVERY_TICKS: u64 = 30;

/// Everything the status bar needs for the currently active terminal pane.
#[derive(Debug, Clone, Default)]
pub struct AnalyticsSnapshot {
    /// Name of the Claude profile the active pane runs under, if any.
    pub profile_name: Option<String>,
    /// Whether the active pane is a terminal with a live shell process.
    pub has_terminal: bool,
    pub resources: ResourceSnapshot,
    pub usage: UsageSnapshot,
    /// Real per-account usage from the `/usage` endpoint, if it has been
    /// fetched for the active pane's account.
    pub account_usage: Option<AccountUsage>,
}

pub struct TabAnalytics {
    sampler: ResourceSampler,
    snapshot: AnalyticsSnapshot,
    tick: u64,
    /// Cached usage keyed by the config dir it was computed for, so we don't
    /// reparse session logs on every tick.
    cached_usage: Option<(PathBuf, UsageSnapshot)>,
    /// Per-account `/usage` data, the config dir it was fetched for, the tick
    /// of the last fetch, and whether a fetch is currently in flight.
    account_usage: Option<(PathBuf, AccountUsage)>,
    account_usage_last_fetch_tick: u64,
    account_usage_fetching: bool,
}

impl TabAnalytics {
    pub fn new(_ctx: &mut ModelContext<Self>) -> Self {
        Self {
            sampler: ResourceSampler::new(),
            snapshot: AnalyticsSnapshot::default(),
            tick: 0,
            cached_usage: None,
            account_usage: None,
            account_usage_last_fetch_tick: 0,
            account_usage_fetching: false,
        }
    }

    pub fn snapshot(&self) -> &AnalyticsSnapshot {
        &self.snapshot
    }

    /// Recompute the snapshot for the given active-pane info. Cheap to call on
    /// a short interval: resource sampling runs every call, session-log parsing
    /// is throttled via [`USAGE_RECOMPUTE_EVERY_TICKS`].
    pub fn refresh(&mut self, info: ActivePaneAnalyticsInfo, ctx: &mut ModelContext<Self>) {
        self.tick = self.tick.wrapping_add(1);

        // Resolve the profile name and the `.claude` config dir whose session
        // logs we should read. A pane with no profile (or an unknown id) falls
        // back to the real `~/.claude`, which is what an unsandboxed `claude`
        // uses.
        let (profile_name, config_dir) = match info.claude_profile_id {
            Some(id) => match ClaudeProfilesManager::as_ref(ctx).get_by_id(id) {
                Some(profile) => (Some(profile.name.clone()), profile.claude_config_dir()),
                None => (None, sandbox::real_claude_dir()),
            },
            None => (None, sandbox::real_claude_dir()),
        };

        let resources = info
            .pid
            .map(|pid| self.sampler.sample(pid))
            .unwrap_or_default();

        let usage = self.usage_for(&config_dir);

        self.maybe_fetch_account_usage(&config_dir, ctx);
        // Only surface account usage that matches the current account's config
        // dir, so switching tabs never shows another account's numbers.
        let account_usage = self
            .account_usage
            .as_ref()
            .filter(|(dir, _)| dir.as_path() == config_dir.as_path())
            .map(|(_, usage)| usage.clone());

        self.snapshot = AnalyticsSnapshot {
            profile_name,
            has_terminal: info.pid.is_some(),
            resources,
            usage,
            account_usage,
        };
        ctx.notify();
    }

    /// Kick off an async `/usage` fetch for `config_dir` if we don't have fresh
    /// data for it and one isn't already in flight. The result is stored back
    /// on the model when it completes.
    fn maybe_fetch_account_usage(&mut self, config_dir: &Path, ctx: &mut ModelContext<Self>) {
        if self.account_usage_fetching {
            return;
        }
        let have_current = self
            .account_usage
            .as_ref()
            .is_some_and(|(dir, _)| dir.as_path() == config_dir);
        let stale = self.tick.wrapping_sub(self.account_usage_last_fetch_tick)
            >= ACCOUNT_USAGE_REFETCH_EVERY_TICKS;
        if have_current && !stale {
            return;
        }

        self.account_usage_fetching = true;
        self.account_usage_last_fetch_tick = self.tick;
        let dir = config_dir.to_path_buf();
        ctx.spawn(
            async move {
                let result = account_usage::fetch_account_usage(&dir).await;
                (dir, result)
            },
            |me, (dir, result), ctx| {
                me.account_usage_fetching = false;
                match result {
                    Ok(usage) => me.account_usage = Some((dir, usage)),
                    Err(e) => {
                        log::debug!("Could not fetch per-account Claude usage: {e:#}");
                        // Drop stale data for this dir so we don't show numbers
                        // for an account that's no longer reachable.
                        if me
                            .account_usage
                            .as_ref()
                            .is_some_and(|(cached, _)| cached.as_path() == dir.as_path())
                        {
                            me.account_usage = None;
                        }
                    }
                }
                ctx.notify();
            },
        );
    }

    fn usage_for(&mut self, dir: &Path) -> UsageSnapshot {
        let dir_changed = self
            .cached_usage
            .as_ref()
            .map(|(cached_dir, _)| cached_dir.as_path() != dir)
            .unwrap_or(true);
        let recompute = dir_changed || self.tick % USAGE_RECOMPUTE_EVERY_TICKS == 1;

        if recompute {
            let today = chrono::Local::now().date_naive();
            let snapshot = usage::usage_today(dir, today);
            self.cached_usage = Some((dir.to_path_buf(), snapshot));
        }

        self.cached_usage
            .as_ref()
            .map(|(_, snapshot)| snapshot.clone())
            .unwrap_or_default()
    }
}

impl Entity for TabAnalytics {
    type Event = ();
}
impl SingletonEntity for TabAnalytics {}

/// Register the analytics singleton. Wire from `app/src/lib.rs` next to the
/// other `*::register(ctx)` calls.
pub fn register(app: &mut impl warpui::AddSingletonModel) {
    app.add_singleton_model(TabAnalytics::new);
}
