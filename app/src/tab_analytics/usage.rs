//! Parses Claude session logs (`*.jsonl`) to tally today's token usage per
//! model.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use serde::Deserialize;

use crate::tab_analytics::{pricing, TokenCounts, UsageSnapshot};

/// A single session-log line. Unknown fields are ignored, so malformed or
/// unrelated lines simply yield empty values.
#[derive(Debug, Deserialize)]
struct LogLine {
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    message: Option<Msg>,
}

#[derive(Debug, Deserialize)]
struct Msg {
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    usage: Option<Usage>,
}

#[derive(Debug, Deserialize)]
struct Usage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
    #[serde(default)]
    cache_read_input_tokens: u64,
    #[serde(default)]
    cache_creation_input_tokens: u64,
}

/// Computes Claude token usage for `today_local`, parsed from session logs
/// under `<claude_config_dir>/projects/`.
///
/// Returns [`UsageSnapshot::default`] if the projects directory does not exist.
pub fn usage_today(claude_config_dir: &Path, today_local: NaiveDate) -> UsageSnapshot {
    let projects_dir = claude_config_dir.join("projects");
    if !projects_dir.is_dir() {
        return UsageSnapshot::default();
    }

    // The earliest instant that still belongs to `today_local`, used to skip
    // files that were last modified before today.
    let day_start = day_start_systemtime(today_local);

    let mut tokens_by_model: BTreeMap<String, TokenCounts> = BTreeMap::new();

    for path in jsonl_files(&projects_dir) {
        if file_modified_before(&path, day_start) {
            continue;
        }
        accumulate_file(&path, today_local, &mut tokens_by_model);
    }

    let total_tokens = tokens_by_model.values().map(TokenCounts::total).sum();
    let est_cost_usd = pricing::estimate_cost(&tokens_by_model);

    UsageSnapshot {
        tokens_by_model,
        total_tokens,
        est_cost_usd,
    }
}

/// Recursively collects all `*.jsonl` files under `dir` using a manual,
/// dependency-free stack-based walk.
fn jsonl_files(dir: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![dir.to_path_buf()];

    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            if file_type.is_dir() {
                stack.push(path);
            } else if path.extension().is_some_and(|ext| ext == "jsonl") {
                files.push(path);
            }
        }
    }

    files
}

/// Returns the [`SystemTime`] at the start of `today_local` in the local
/// timezone, or [`SystemTime::UNIX_EPOCH`] if the date cannot be represented.
fn day_start_systemtime(today_local: NaiveDate) -> SystemTime {
    let Some(naive_midnight) = today_local.and_hms_opt(0, 0, 0) else {
        return SystemTime::UNIX_EPOCH;
    };
    match Local.from_local_datetime(&naive_midnight).single() {
        Some(local_dt) => local_dt.into(),
        None => SystemTime::UNIX_EPOCH,
    }
}

/// Returns whether `path`'s modified-time is strictly before `day_start`. If
/// the modified-time cannot be read, returns `false` so the file is still
/// parsed.
fn file_modified_before(path: &Path, day_start: SystemTime) -> bool {
    match std::fs::metadata(path).and_then(|metadata| metadata.modified()) {
        Ok(modified) => modified < day_start,
        Err(_) => false,
    }
}

/// Streams `path` line by line, summing token counts for lines that belong to
/// `today_local` into `tokens_by_model`.
fn accumulate_file(
    path: &Path,
    today_local: NaiveDate,
    tokens_by_model: &mut BTreeMap<String, TokenCounts>,
) {
    let Ok(file) = File::open(path) else {
        return;
    };
    let reader = BufReader::new(file);

    for line in reader.lines() {
        let Ok(line) = line else {
            continue;
        };
        accumulate_line(&line, today_local, tokens_by_model);
    }
}

/// Parses a single log line and, if it is an in-scope assistant usage record
/// for `today_local`, adds its token counts to `tokens_by_model`.
fn accumulate_line(
    line: &str,
    today_local: NaiveDate,
    tokens_by_model: &mut BTreeMap<String, TokenCounts>,
) {
    let Ok(parsed) = serde_json::from_str::<LogLine>(line) else {
        return;
    };

    let Some(timestamp) = parsed.timestamp else {
        return;
    };
    if !is_today(&timestamp, today_local) {
        return;
    }

    let Some(message) = parsed.message else {
        return;
    };
    let (Some(model), Some(usage)) = (message.model, message.usage) else {
        return;
    };

    let counts = tokens_by_model.entry(model).or_default();
    counts.input += usage.input_tokens;
    counts.output += usage.output_tokens;
    counts.cache_read += usage.cache_read_input_tokens;
    counts.cache_creation += usage.cache_creation_input_tokens;
}

/// Returns whether an RFC3339 UTC `timestamp` falls on `today_local` once
/// converted to the local timezone.
fn is_today(timestamp: &str, today_local: NaiveDate) -> bool {
    match DateTime::parse_from_rfc3339(timestamp) {
        Ok(parsed) => {
            let local_date = parsed
                .with_timezone(&Utc)
                .with_timezone(&Local)
                .date_naive();
            local_date == today_local
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    /// Creates a unique temporary directory under the system temp dir. We avoid
    /// relying on `tempfile` here so the test is self-contained; the caller is
    /// responsible for cleanup via [`TempDir`]'s `Drop`.
    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new() -> Self {
            let unique = format!(
                "warp_tab_analytics_test_{}_{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            );
            let path = std::env::temp_dir().join(unique);
            std::fs::create_dir_all(&path).expect("should create temp dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn write_line(path: &Path, line: &str) {
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .expect("should open log file");
        writeln!(file, "{line}").expect("should write log line");
    }

    #[test]
    fn only_todays_tokens_are_counted_and_keyed_by_model() {
        let temp = TempDir::new();
        let config_dir = temp.path();
        let nested = config_dir.join("projects").join("my-project");
        std::fs::create_dir_all(&nested).expect("should create nested dir");

        // Pick "today" as the local date of a fixed UTC instant, then build
        // timestamps from that so the test is timezone-independent.
        let today_utc = "2026-05-14T10:13:59.267Z";
        let today_local = DateTime::parse_from_rfc3339(today_utc)
            .expect("valid timestamp")
            .with_timezone(&Local)
            .date_naive();

        let log_path = nested.join("session.jsonl");

        // Today's line: should be counted.
        write_line(
            &log_path,
            r#"{"type":"assistant","timestamp":"2026-05-14T10:13:59.267Z","message":{"model":"claude-opus-4-7","usage":{"input_tokens":6,"output_tokens":909,"cache_read_input_tokens":21202,"cache_creation_input_tokens":10937}}}"#,
        );
        // A past line (2020): should be ignored.
        write_line(
            &log_path,
            r#"{"type":"assistant","timestamp":"2020-01-01T00:00:00.000Z","message":{"model":"claude-opus-4-7","usage":{"input_tokens":1000,"output_tokens":1000,"cache_read_input_tokens":1000,"cache_creation_input_tokens":1000}}}"#,
        );
        // A malformed line: should be skipped without panicking.
        write_line(&log_path, "{not valid json");
        // A line with no usage: should be skipped.
        write_line(
            &log_path,
            r#"{"type":"user","timestamp":"2026-05-14T11:00:00.000Z","message":{"model":"claude-opus-4-7"}}"#,
        );

        let snapshot = usage_today(config_dir, today_local);

        assert_eq!(
            snapshot.tokens_by_model.len(),
            1,
            "exactly one model should be present"
        );
        let counts = snapshot
            .tokens_by_model
            .get("claude-opus-4-7")
            .expect("opus model should be keyed");
        assert_eq!(counts.input, 6);
        assert_eq!(counts.output, 909);
        assert_eq!(counts.cache_read, 21202);
        assert_eq!(counts.cache_creation, 10937);

        let expected_total = 6 + 909 + 21202 + 10937;
        assert_eq!(snapshot.total_tokens, expected_total);
        assert!(snapshot.est_cost_usd > 0.0, "cost should be positive");
    }

    #[test]
    fn missing_projects_dir_returns_default() {
        let temp = TempDir::new();
        // No `projects` subdir created.
        let snapshot = usage_today(temp.path(), Local::now().date_naive());
        assert!(snapshot.tokens_by_model.is_empty());
        assert_eq!(snapshot.total_tokens, 0);
        assert_eq!(snapshot.est_cost_usd, 0.0);
    }
}
