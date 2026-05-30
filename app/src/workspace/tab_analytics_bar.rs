//! The bottom status strip that surfaces live analytics for the active
//! terminal pane: which Claude profile it runs under, the shell subtree's
//! CPU/RAM, and today's Claude token usage + estimated cost.
//!
//! This is a free render function (not a `View`): the workspace view owns the
//! [`crate::tab_analytics::model::TabAnalytics`] singleton, drives its refresh
//! on a timer, and reads the latest snapshot here. Returns `None` for
//! non-terminal panes so the strip only shows where it's meaningful.

use chrono::{DateTime, Utc};
use warp_core::ui::theme::color::internal_colors;

use warpui::elements::{
    Container, CrossAxisAlignment, Element, Flex, MainAxisSize, ParentElement, Text,
};

use crate::appearance::Appearance;
use crate::tab_analytics::account_usage::UsageWindow;
use crate::tab_analytics::model::AnalyticsSnapshot;

/// Utilization at or above this percent is shown in the accent color to flag
/// that the account is approaching its limit.
const USAGE_HOT_THRESHOLD: f32 = 80.0;

/// Vertical padding inside the strip. Combined with the ~11px line this yields
/// a compact ~23px-tall strip that reads as a status bar rather than a content
/// row.
const BAR_VERTICAL_PADDING: f32 = 6.0;
/// Horizontal padding inside the strip.
const BAR_HORIZONTAL_PADDING: f32 = 10.0;
/// Font size for the strip text. Slightly smaller than the default UI font so
/// the strip stays unobtrusive.
const BAR_FONT_SIZE: f32 = 11.0;

/// Renders the bottom analytics strip for the active terminal pane, or `None`
/// when the active pane is not a terminal (so non-terminal panes show no bar).
pub fn render_tab_analytics_bar(
    snapshot: &AnalyticsSnapshot,
    appearance: &Appearance,
) -> Option<Box<dyn Element>> {
    if !snapshot.has_terminal {
        return None;
    }

    let theme = appearance.theme();
    let font_family = appearance.ui_font_family();
    // A slightly contrasting fill so the strip separates from the terminal
    // background without drawing too much attention.
    let background = theme.surface_1();
    let label_color = theme.nonactive_ui_text_color().into_solid();
    let value_color = theme.active_ui_text_color().into_solid();
    let accent_color = theme.accent().into_solid();
    let separator_color = theme.disabled_ui_text_color().into_solid();

    let text = |content: String, color| {
        Text::new_inline(content, font_family, BAR_FONT_SIZE)
            .with_color(color)
            .with_selectable(false)
            .soft_wrap(false)
            .finish()
    };

    let separator = |row: &mut Flex| {
        row.add_child(text(" · ".to_owned(), separator_color));
    };

    let mut row = Flex::row()
        .with_main_axis_size(MainAxisSize::Max)
        .with_cross_axis_alignment(CrossAxisAlignment::Center);

    // Profile chip: an accent-colored label so it reads as the identity of the
    // pane. Falls back to "default" when the pane runs without a profile.
    let profile_label = match snapshot.profile_name.as_deref() {
        Some(name) => format!("Claude: {name}"),
        None => "Claude: default".to_owned(),
    };
    row.add_child(
        Container::new(text(profile_label, accent_color))
            .with_horizontal_padding(6.0)
            .with_background(internal_colors::fg_overlay_1(theme))
            .finish(),
    );

    // Real per-account usage from the `/usage` endpoint. These are the headline
    // numbers: genuinely per-account (the token comes from this profile's
    // sandbox), unlike the token/cost figures below which are shared across
    // profiles that link the same session history.
    if let Some(account) = &snapshot.account_usage {
        let now = Utc::now();
        let windows = [
            ("5h", account.five_hour.as_ref()),
            ("wk", account.seven_day.as_ref()),
            ("opus wk", account.seven_day_opus.as_ref()),
            ("sonnet wk", account.seven_day_sonnet.as_ref()),
        ];
        for (name, window) in windows {
            if let Some(window) = window {
                separator(&mut row);
                let color = if window.utilization >= USAGE_HOT_THRESHOLD {
                    accent_color
                } else {
                    value_color
                };
                row.add_child(text(window_label(name, window, now), color));
            }
        }
    }

    separator(&mut row);
    row.add_child(text(
        format!("CPU {:.0}%", snapshot.resources.cpu_percent),
        value_color,
    ));

    separator(&mut row);
    row.add_child(text(
        format!("RAM {}", format_bytes(snapshot.resources.memory_bytes)),
        value_color,
    ));

    separator(&mut row);
    row.add_child(text(
        format!(
            "{} tok today",
            format_count_compact(snapshot.usage.total_tokens)
        ),
        value_color,
    ));

    separator(&mut row);
    row.add_child(text(
        format!("~${:.2} est", snapshot.usage.est_cost_usd),
        value_color,
    ));

    // Optional: a tiny breakdown of the top model by tokens, e.g. "opus 1.2M".
    if let Some((model, counts)) = snapshot
        .usage
        .tokens_by_model
        .iter()
        .max_by_key(|(_, counts)| counts.total())
    {
        let total = counts.total();
        if total > 0 {
            separator(&mut row);
            row.add_child(text(
                format!(
                    "{} {}",
                    short_model_name(model),
                    format_count_compact(total)
                ),
                label_color,
            ));
        }
    }

    Some(
        Container::new(row.finish())
            .with_background(background)
            .with_horizontal_padding(BAR_HORIZONTAL_PADDING)
            .with_vertical_padding(BAR_VERTICAL_PADDING)
            .finish(),
    )
}

/// Formats one usage window as `name X%` with an optional reset hint, e.g.
/// `5h 5% (2h)` or `wk 23% (4d)`.
fn window_label(name: &str, window: &UsageWindow, now: DateTime<Utc>) -> String {
    match format_reset(window.resets_at, now) {
        Some(reset) => format!("{name} {:.0}% ({reset})", window.utilization),
        None => format!("{name} {:.0}%", window.utilization),
    }
}

/// Formats the time until `resets_at` compactly (`15m`, `2h`, `4d`), or `None`
/// when no reset time is known.
fn format_reset(resets_at: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<String> {
    let resets_at = resets_at?;
    let minutes = (resets_at - now).num_minutes();
    if minutes <= 0 {
        Some("now".to_owned())
    } else if minutes < 60 {
        Some(format!("{minutes}m"))
    } else if minutes < 60 * 24 {
        Some(format!("{}h", minutes / 60))
    } else {
        Some(format!("{}d", minutes / (60 * 24)))
    }
}

/// Formats a byte count as a human-readable string: GB above 1 GiB, MB below.
fn format_bytes(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let bytes = bytes as f64;
    if bytes >= GIB {
        format!("{:.1} GB", bytes / GIB)
    } else {
        format!("{:.0} MB", bytes / MIB)
    }
}

/// Formats a count compactly: `M` above a million, `k` above a thousand, else
/// the raw number.
fn format_count_compact(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{:.1}M", count as f64 / 1_000_000.0)
    } else if count >= 1_000 {
        format!("{:.1}k", count as f64 / 1_000.0)
    } else {
        count.to_string()
    }
}

/// Shortens a model id like `claude-opus-4-20250514` to a compact label like
/// `opus` for the per-model breakdown, keeping the strip from overflowing.
fn short_model_name(model: &str) -> &str {
    for known in ["opus", "sonnet", "haiku"] {
        if model.contains(known) {
            return known;
        }
    }
    model
}
