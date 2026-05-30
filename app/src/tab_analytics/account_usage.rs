//! Per-account Claude usage, fetched from the same endpoint the in-REPL
//! `/usage` command uses: `GET https://api.anthropic.com/api/oauth/usage`,
//! authenticated with the profile's OAuth access token.
//!
//! This is genuinely per-account: each Claude profile keeps its own
//! `.credentials.json` inside its sandbox `.claude/` dir (credentials are NOT
//! shared/junctioned, unlike sessions/projects), so reading the token from a
//! given config dir yields that account's usage.

use std::path::Path;

use anyhow::{bail, Context, Result};
use chrono::{DateTime, Utc};
use serde::Deserialize;

const USAGE_URL: &str = "https://api.anthropic.com/api/oauth/usage";
const OAUTH_BETA: &str = "oauth-2025-04-20";

/// One rate-limit window (e.g. the rolling 5-hour or 7-day window).
#[derive(Debug, Clone, Default)]
pub struct UsageWindow {
    /// Percent of the limit consumed, 0-100.
    pub utilization: f32,
    /// When this window's allowance resets, if known.
    pub resets_at: Option<DateTime<Utc>>,
}

/// The subset of the `/usage` response we surface.
#[derive(Debug, Clone, Default)]
pub struct AccountUsage {
    pub five_hour: Option<UsageWindow>,
    pub seven_day: Option<UsageWindow>,
    pub seven_day_opus: Option<UsageWindow>,
    pub seven_day_sonnet: Option<UsageWindow>,
}

#[derive(Deserialize)]
struct RawWindow {
    utilization: Option<f64>,
    resets_at: Option<String>,
}

#[derive(Deserialize)]
struct RawUsage {
    five_hour: Option<RawWindow>,
    seven_day: Option<RawWindow>,
    seven_day_opus: Option<RawWindow>,
    seven_day_sonnet: Option<RawWindow>,
}

#[derive(Deserialize)]
struct Credentials {
    #[serde(rename = "claudeAiOauth")]
    claude_ai_oauth: Option<OauthCreds>,
}

#[derive(Deserialize)]
struct OauthCreds {
    #[serde(rename = "accessToken")]
    access_token: String,
}

impl From<RawWindow> for UsageWindow {
    fn from(raw: RawWindow) -> Self {
        Self {
            utilization: raw.utilization.unwrap_or(0.0) as f32,
            resets_at: raw
                .resets_at
                .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
                .map(|dt| dt.with_timezone(&Utc)),
        }
    }
}

impl From<RawUsage> for AccountUsage {
    fn from(raw: RawUsage) -> Self {
        Self {
            five_hour: raw.five_hour.map(UsageWindow::from),
            seven_day: raw.seven_day.map(UsageWindow::from),
            seven_day_opus: raw.seven_day_opus.map(UsageWindow::from),
            seven_day_sonnet: raw.seven_day_sonnet.map(UsageWindow::from),
        }
    }
}

/// Read the OAuth access token from `<config_dir>/.credentials.json`.
fn read_access_token(config_dir: &Path) -> Result<String> {
    let cred_path = config_dir.join(".credentials.json");
    let bytes = std::fs::read(&cred_path)
        .with_context(|| format!("Could not read {}", cred_path.display()))?;
    let creds: Credentials =
        serde_json::from_slice(&bytes).context("Could not parse .credentials.json")?;
    let oauth = creds
        .claude_ai_oauth
        .context("No claudeAiOauth section in credentials")?;
    Ok(oauth.access_token)
}

/// Fetch the account's current usage for the account authenticated in
/// `config_dir`. Returns an error if there are no credentials (account not
/// logged in), the token is rejected, or the network call fails.
pub async fn fetch_account_usage(config_dir: &Path) -> Result<AccountUsage> {
    let token = read_access_token(config_dir)?;

    let client = reqwest::Client::new();
    let response = client
        .get(USAGE_URL)
        .bearer_auth(token)
        .header("anthropic-beta", OAUTH_BETA)
        .send()
        .await
        .context("Usage request failed")?;

    let status = response.status();
    if !status.is_success() {
        bail!("Usage endpoint returned HTTP {status}");
    }

    let raw: RawUsage = response
        .json()
        .await
        .context("Could not parse usage JSON")?;
    Ok(raw.into())
}
