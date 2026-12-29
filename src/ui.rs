use std::collections::VecDeque;
use std::time::Instant;

use ratatui::{
    layout::{Alignment, Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{
        Axis, Block, BorderType, Borders, Chart, Clear, Dataset, Gauge, Padding, Paragraph, Row,
        Table,
    },
    Frame,
};

use std::borrow::Cow;

use crate::config::entity_set as set;
use crate::state::{AppState, FailureKind, Hold, PowerData};

/// Shared palette and text styles. Every repeated color literal in the UI
/// lives here; one-off accents stay inline at their single use site.
mod theme {
    use ratatui::style::{Color, Modifier, Style};

    /// Grey for row labels.
    pub const LABEL: Color = Color::Rgb(180, 180, 180);
    /// Mid grey for secondary text (trends, hints, axis styles).
    pub const DIM: Color = Color::Rgb(150, 150, 150);
    /// Faint grey for tertiary text (ages, percentages).
    pub const FAINT: Color = Color::Rgb(120, 120, 120);
    /// Bright grey for date values, legend text and popup body copy.
    pub const TEXT: Color = Color::Rgb(200, 200, 200);
    /// Shared near-black background for bordered cards.
    pub const CARD_BG: Color = Color::Rgb(5, 5, 10);
    /// Gold accent: solar series, key hints.
    pub const GOLD: Color = Color::Rgb(255, 215, 0);
    /// Light blue accent: load series.
    pub const BLUE: Color = Color::Rgb(138, 161, 255);
    /// Cyan-blue accent: informational highlights, battery card.
    pub const ACCENT: Color = Color::Rgb(100, 200, 255);
    /// Light green accent: battery series.
    pub const GREEN: Color = Color::Rgb(100, 255, 100);

    /// Style for row labels.
    pub fn label() -> Style {
        Style::default().fg(LABEL)
    }

    /// Bold white style for primary values.
    pub fn value() -> Style {
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD)
    }

    /// Style for secondary text.
    pub fn dim() -> Style {
        Style::default().fg(DIM)
    }

    /// Style for tertiary text.
    pub fn faint() -> Style {
        Style::default().fg(FAINT)
    }

    /// Bold style in the given color.
    pub fn bold(c: Color) -> Style {
        Style::default().fg(c).add_modifier(Modifier::BOLD)
    }
}

/// Shown for a configured sensor with no usable reading. A sensor with no
/// entity id configured is hidden instead.
const NA: &str = "N/A";

/// Gauge label before the first snapshot arrives (`{}` is the icon).
const NO_DATA_LABEL: &str = "{} --";

/// Format an optional sensor reading: "--" before the first snapshot, the
/// value from `f` when the reading is usable, otherwise "N/A".
fn fmt_opt(latest: Option<&PowerData>, available: bool, f: impl FnOnce() -> String) -> String {
    match latest {
        None => "--".to_string(),
        Some(_) if available => f(),
        Some(_) => NA.to_string(),
    }
}

/// Filter Home Assistant sentinel states out of a raw status string so
/// "unknown"/"unavailable" are never displayed as if they were real status
/// text. Case-insensitive; unmatched states pass through trimmed.
fn filter_status(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_lowercase().as_str() {
        "" | "unknown" | "unavailable" | "none" | "null" => NA.to_string(),
        _ => trimmed.to_string(),
    }
}

/// Rounded bordered card with the shared dark background. `title_fg` colors
/// the bold title; `border_fg` the border (usually the same accent).
fn card<'a>(title: &'a str, title_fg: Color, border_fg: Color) -> Block<'a> {
    Block::default()
        .title(title)
        .title_style(theme::bold(title_fg))
        .borders(Borders::ALL)
        .border_type(BorderType::Rounded)
        .border_style(Style::default().fg(border_fg))
        .style(Style::default().bg(theme::CARD_BG))
}

/// Value cell: "N/A" is faint so a missing reading does not read as an
/// alarm; anything else uses `style`.
fn value_span<'a>(value: impl Into<Cow<'a, str>>, style: Style) -> Span<'a> {
    let value = value.into();
    let style = if value == NA { theme::faint() } else { style };
    Span::styled(value, style)
}

/// Standard two-column row: grey label, bold white value.
fn kv_row<'a>(label: &'a str, value: impl Into<Cow<'a, str>>) -> Row<'a> {
    kv_row_styled(label, value, theme::value())
}

/// Two-column row with a custom style for the value cell (temperature /
/// voltage / current warnings, date greys).
fn kv_row_styled<'a>(
    label: &'a str,
    value: impl Into<Cow<'a, str>>,
    value_style: Style,
) -> Row<'a> {
    Row::new(vec![
        Span::styled(label, theme::label()),
        value_span(value, value_style),
    ])
}

/// Three-column row with a trailing dim trend cell.
fn kv_trend_row<'a>(label: &'a str, value: impl Into<Cow<'a, str>>, trend: &'a str) -> Row<'a> {
    Row::new(vec![
        Span::styled(label, theme::label()),
        value_span(value, theme::value()),
        Span::styled(trend, theme::dim()),
    ])
}

/// Full-width horizontal divider row for the statistics table.
fn divider_row<'a>() -> Row<'a> {
    const RULE: &str = "─────────────────────────────────────────";
    Row::new(vec![RULE, RULE, RULE]).style(Style::default().fg(Color::Rgb(80, 80, 80)))
}

pub fn render(f: &mut Frame, app: &AppState) {
    render_at(f, app, Instant::now(), chrono::Utc::now());
}

/// Render with an injected clock: `now_mono` drives every age/staleness
/// computation and `now_wall` the header clock and spinner, so a frame is a
/// pure function of `(app, now_mono, now_wall)` and can be golden-tested.
pub fn render_at(
    f: &mut Frame,
    app: &AppState,
    now_mono: Instant,
    now_wall: chrono::DateTime<chrono::Utc>,
) {
    let size = f.area();

    // Minimum terminal size check
    const MIN_WIDTH: u16 = 60;
    const MIN_HEIGHT: u16 = 25;

    if size.width < MIN_WIDTH || size.height < MIN_HEIGHT {
        render_terminal_too_small(f, size, MIN_WIDTH, MIN_HEIGHT);
        return;
    }

    // Tables get the height their configured rows need as long as the chart
    // keeps 10; the chart takes whatever is left (X2, X3). Unconfigured
    // sensors are hidden, so a smaller setup leaves more room for the chart.
    let tables = Tables::build(app);
    let avail = size.height.saturating_sub(2);
    let fixed = 3 + 3 + 1; // header, gauges, footer
    let room = avail.saturating_sub(fixed + 10);
    let tables_h =
        (tables.top_height() + tables.bottom_height()).min(room.max(tables.top_height()));
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .margin(1)
        .constraints([
            Constraint::Length(3),        // Header
            Constraint::Length(3),        // Gauges
            Constraint::Length(tables_h), // Data tables
            Constraint::Min(0),           // Chart
            Constraint::Length(1),        // Footer
        ])
        .split(size);

    render_header(f, app, chunks[0], now_mono, now_wall);
    render_main_gauges(f, app, chunks[1]);
    render_combined_tables(f, app, &tables, chunks[2]);
    render_charts(f, app, chunks[3]);
    render_footer(f, chunks[4]);

    // Render the error popup only until the user dismisses it. Once
    // acknowledged the popup hides but `app.error` stays set, so the header
    // keeps showing the failure state and the last-known-good data behind it
    // stays visible; a successful fetch clears both.
    if app.error.is_some() && !app.error_acknowledged {
        render_error_popup(f, app, size);
    }

    // Render help overlay on top of everything else when requested.
    if app.show_help {
        render_help_overlay(f, size);
    }
}

/// Compute a centered rectangle `width`x`height` within `area`, clamped so it
/// never exceeds the available space.
fn centered_rect(width: u16, height: u16, area: Rect) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect {
        x: area.x + (area.width.saturating_sub(w)) / 2,
        y: area.y + (area.height.saturating_sub(h)) / 2,
        width: w,
        height: h,
    }
}

/// Centered overlay listing the real keybindings. Dismissed by any key press.
fn render_help_overlay(f: &mut Frame, area: Rect) {
    let key_style = theme::bold(theme::GOLD);
    let desc_style = Style::default().fg(theme::TEXT);

    let row = |keys: &str, desc: &str| {
        Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{:<14}", keys), key_style),
            Span::styled(desc.to_string(), desc_style),
        ])
    };

    let lines = vec![
        Line::from(""),
        row("q / Esc / ^C", "Quit"),
        row("space / p", "Pause / resume polling"),
        row("r", "Refresh now"),
        row("?", "Toggle this help"),
        Line::from(""),
        Line::from(Span::styled(
            "Press any key to close",
            theme::dim().add_modifier(Modifier::ITALIC),
        )),
    ];

    // Fits within the 60-col minimum terminal width.
    let popup_area = centered_rect(40, lines.len() as u16 + 2, area);

    let popup = Paragraph::new(lines)
        .block(
            Block::default()
                .title(" HELP ")
                .title_style(theme::bold(Color::LightCyan))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(theme::ACCENT))
                .style(Style::default().bg(Color::Rgb(10, 12, 20))),
        )
        .alignment(Alignment::Left);

    f.render_widget(Clear, popup_area);
    f.render_widget(popup, popup_area);
}

fn render_header(
    f: &mut Frame,
    app: &AppState,
    area: Rect,
    now_mono: Instant,
    now_wall: chrono::DateTime<chrono::Utc>,
) {
    // Age of the last fetch attempt (success or failure); the status badge
    // beside the title shows the age of the last success.
    let update_age_str = app
        .last_fetch
        .map(|t| {
            let secs = now_mono.saturating_duration_since(t).as_secs_f64();
            if secs < 1.0 {
                format!("Last try: {:.1}s ago", secs)
            } else {
                format!("Last try: {:.0}s ago", secs)
            }
        })
        .unwrap_or_else(|| "Last try: --".to_string());

    // Staleness thresholds scale with the configured fetch interval:
    //   LIVE  when age <= 1.5x interval
    //   SYNC  when age <= 3x interval
    //   STALE otherwise
    // The interval is floored at 1s so realtime mode (100ms) does not flap.
    let interval_ms = app.config.home_assistant.fetch_interval_ms();
    let stale_base_ms = (interval_ms as u128).max(1000);

    let (status_text, status_color) = if app.error.is_some() {
        if app.error_kind == Some(FailureKind::Auth) {
            ("AUTH ERROR", Color::LightRed)
        } else if app.paused || app.fetch_stopped {
            // Paused means no retry will happen — claiming RECONNECTING
            // would be a lie. The PAUSED marker is shown alongside.
            ("ERROR", Color::LightRed)
        } else {
            ("RECONNECTING", Color::LightYellow)
        }
    } else {
        match app.last_update {
            None => ("connecting...", Color::Gray),
            Some(t) => {
                let age = now_mono.saturating_duration_since(t).as_millis();
                if age <= stale_base_ms * 3 / 2 {
                    ("LIVE", Color::LightGreen)
                } else if age <= stale_base_ms * 3 {
                    ("SYNC", Color::LightYellow)
                } else {
                    ("STALE", Color::Gray)
                }
            }
        }
    };

    // Human-readable age of the last successful update, shown beside the status.
    let age_str = app
        .last_update
        .map(|t| {
            let secs = now_mono.saturating_duration_since(t).as_secs_f64();
            if secs < 1.0 {
                format!("{:.1}s ago", secs)
            } else {
                format!("{:.0}s ago", secs)
            }
        })
        .unwrap_or_default();

    // Non-panicking: a clock before the epoch just freezes the spinner phase.
    let spinner = match (u128::try_from(now_wall.timestamp_millis()).unwrap_or(0) / 250) % 4 {
        0 => "◴",
        1 => "◷",
        2 => "◶",
        _ => "◵",
    };

    // Get current time in configured timezone with UTC offset format
    let tz = app.config.home_assistant.timezone();
    let now_local = now_wall.with_timezone(&tz);

    // Format: 2026-01-22 17:30:45 ICT
    let time_str = now_local.format("%Y-%m-%d %H:%M:%S %Z").to_string();

    // Realtime only when explicitly configured as 0; otherwise show seconds.
    let is_realtime = app.config.home_assistant.fetch_interval_seconds == Some(0);
    let refresh_str = if is_realtime {
        "Refresh: realtime".to_string()
    } else {
        format!("Refresh: {}s", interval_ms / 1000)
    };

    // Build the second line conditionally based on refresh rate
    let mut second_line_spans = vec![
        Span::raw("  "), // 2 spaces to align "Connected to:" with "Real-time Energy Monitor" (after emoji removal)
    ];

    // Add config path if custom config is used
    if let Some(ref config_path) = app.config_path {
        second_line_spans.push(Span::raw("  ")); // 2 spaces to align with "Connected to:"
        second_line_spans.push(Span::styled(
            format!("Config: {}", config_path.display()),
            theme::bold(Color::Rgb(255, 200, 100)),
        ));
    }

    second_line_spans.push(Span::raw("    "));
    second_line_spans.push(Span::styled("Connected to: ", theme::dim()));
    second_line_spans.push(Span::styled(
        app.config.home_assistant.url.as_str(),
        theme::value(),
    ));
    second_line_spans.push(Span::raw("  |  "));
    second_line_spans.push(Span::styled(
        &refresh_str,
        Style::default().fg(theme::ACCENT),
    ));

    // Only show countdown timer if NOT in realtime mode
    if !is_realtime {
        second_line_spans.push(Span::raw("  |  "));
        second_line_spans.push(Span::styled(update_age_str, theme::faint()));
    }

    let mut first_line_spans = vec![
        Span::styled("Real-time Energy Monitor", theme::bold(Color::LightCyan)),
        Span::raw("  "),
        Span::styled(spinner, Style::default().fg(status_color)),
        Span::raw(" "),
        Span::styled(status_text, theme::bold(status_color)),
    ];

    // Age of the last successful fetch, next to the status indicator.
    if !age_str.is_empty() {
        first_line_spans.push(Span::raw("  "));
        first_line_spans.push(Span::styled(age_str, theme::faint()));
    }

    // PAUSED marker when the periodic fetch loop is stopped.
    if app.paused {
        first_line_spans.push(Span::raw("  "));
        first_line_spans.push(Span::styled("⏸ PAUSED", theme::bold(Color::LightMagenta)));
    }

    // Warn when configured sensors aren't delivering a usable reading — absent
    // from Home Assistant's response (typo'd/removed ids) or reporting an
    // invalid state ("unavailable"/"unknown"). This covers the required sensors
    // too, so one silently holding its last-known-good value is surfaced here
    // rather than hidden behind a LIVE badge. Their values are held/redacted,
    // never faked to 0.0.
    let missing_count = app.missing_entities.len();
    if missing_count > 0 {
        first_line_spans.push(Span::raw("  "));
        first_line_spans.push(Span::styled(
            format!("⚠ {missing_count} sensor(s) unavailable"),
            theme::bold(Color::LightRed),
        ));
    }

    first_line_spans.push(Span::raw("  |  "));
    first_line_spans.push(Span::styled(
        &time_str,
        Style::default().fg(Color::Rgb(200, 200, 100)),
    ));

    let header = Paragraph::new(vec![
        Line::from(first_line_spans),
        Line::from(second_line_spans),
    ])
    .alignment(Alignment::Center);

    f.render_widget(header, area);
}

/// Bordered gauge with the shared fill/label styling. Callers clamp the
/// ratio; the label text is always bold white over the gradient fill.
fn gauge<'a>(
    title: &'a str,
    title_fg: Color,
    border_fg: Color,
    fill: Color,
    ratio: f64,
    label: String,
) -> Gauge<'a> {
    Gauge::default()
        .block(
            Block::default()
                .title(title)
                .title_style(theme::bold(title_fg))
                .borders(Borders::ALL)
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(border_fg)),
        )
        .gauge_style(Style::default().fg(fill).bg(Color::Rgb(20, 20, 20)))
        .label(Span::styled(label, theme::bold(Color::Rgb(255, 255, 255))))
        .ratio(ratio)
}

fn render_main_gauges(f: &mut Frame, app: &AppState, area: Rect) {
    let latest = app.history.back();

    // The SOC gauge is shown only when a SOC sensor is configured.
    let show_soc = set(&app.config.home_assistant.entities.battery_soc);
    let gauge_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(if show_soc {
            vec![
                Constraint::Percentage(33),
                Constraint::Percentage(33),
                Constraint::Percentage(34),
            ]
        } else {
            vec![Constraint::Percentage(50), Constraint::Percentage(50)]
        })
        .margin(0)
        .split(area);

    let solar_val = latest.map(|d| d.solar).unwrap_or(0.0);
    let load_val = latest.map(|d| d.load).unwrap_or(0.0);
    let battery_soc = latest.map(|d| d.battery_soc).unwrap_or(0.0);
    let load_ratio_pct = latest.map(|d| d.load_ratio).unwrap_or(0.0);
    // No snapshot yet: show "--", never a fake live 0 (Z2). SOC is optional:
    // a configured but unusable sensor shows N/A like everywhere else (Z1).
    let has_data = latest.is_some();
    let soc_available = latest.map(|d| d.available.battery_soc).unwrap_or(false);

    // Both gauges honor the configured scale so the bar fill agrees with the
    // percentage in the label and the chart Y-axis (previously a hardcoded
    // 18 kW made a 6 kW system show a third-full bar labeled "100%").
    let max_power = app.config.home_assistant.max_solar_watts();

    // Clamp both ends: ratatui's Gauge asserts 0.0..=1.0, and sensors can
    // legitimately report small negative values (e.g. inverter standby draw).
    let solar_ratio = (solar_val / max_power).clamp(0.0, 1.0);
    let load_ratio = (load_val / max_power).clamp(0.0, 1.0);
    let soc_ratio = if soc_available {
        (battery_soc / 100.0).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let solar_hold = latest.map(|d| d.holds.solar).unwrap_or(Hold::Expired);
    let load_hold = latest.map(|d| d.holds.load).unwrap_or(Hold::Expired);
    let held = |h: Hold| if h.is_live() { "" } else { " (held)" };
    let solar_label = if !has_data {
        NO_DATA_LABEL.replace("{}", "☀️")
    } else if solar_hold == Hold::Expired {
        format!("☀️ {NA}")
    } else {
        format!("☀️ {:.1} kW{}", solar_val / 1000.0, held(solar_hold))
    };
    let load_label = if !has_data {
        NO_DATA_LABEL.replace("{}", "🏠")
    } else if load_hold == Hold::Expired {
        format!("🏠 {NA}")
    } else {
        format!(
            "🏠 {:.1} kW ({:.1}%){}",
            load_val / 1000.0,
            load_ratio_pct,
            held(load_hold)
        )
    };

    // SOC label with optional remaining capacity
    let soc_label = if !has_data {
        NO_DATA_LABEL.replace("{}", "🔋")
    } else if !soc_available {
        format!("🔋 {NA}")
    } else if let Some(capacity_kwh) = app.config.home_assistant.battery_capacity_kwh {
        let remaining_kwh = (battery_soc / 100.0) * capacity_kwh;
        format!("🔋 {:.0}% ({:.2} kWh)", battery_soc, remaining_kwh)
    } else {
        format!("🔋 {:.0}%", battery_soc)
    };

    let soc_color = if soc_available {
        get_rainbow_gradient(soc_ratio)
    } else {
        theme::DIM
    };

    f.render_widget(
        gauge(
            " SOLAR ",
            theme::GOLD,
            Color::Rgb(255, 200, 0),
            get_rainbow_gradient(solar_ratio),
            solar_ratio,
            solar_label,
        ),
        gauge_chunks[0],
    );
    f.render_widget(
        gauge(
            " LOAD ",
            theme::BLUE,
            Color::Rgb(100, 140, 255),
            get_rainbow_gradient(load_ratio),
            load_ratio,
            load_label,
        ),
        gauge_chunks[1],
    );
    if !show_soc {
        return;
    }
    f.render_widget(
        gauge(
            " ESS SOC ",
            soc_color,
            soc_color,
            soc_color,
            soc_ratio,
            soc_label,
        ),
        gauge_chunks[2],
    );
}

/// One decimated chart dataset: every `step`-th history entry as
/// (index, kW) points, indexed by original position so all series and the
/// x-axis bounds stay aligned.
/// Chart points in kW, split into unbroken segments. A segment ends at a
/// sample with no value or where consecutive samples are more than
/// `max_gap` seconds apart. Decimated to about `max_points` per series.
fn chart_segments<X, F>(
    history: &VecDeque<PowerData>,
    max_points: usize,
    max_gap: f64,
    x_of: X,
    get: F,
) -> Vec<Vec<(f64, f64)>>
where
    X: Fn(&PowerData) -> f64,
    F: Fn(&PowerData) -> Option<f64>,
{
    let step = history.len().div_ceil(max_points.max(1)).max(1);
    let mut segments: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut current: Vec<(f64, f64)> = Vec::new();
    let mut last_x: Option<f64> = None;
    for (i, d) in history.iter().enumerate() {
        let x = x_of(d);
        let gap = last_x.is_some_and(|lx| x - lx > max_gap);
        last_x = Some(x);
        match get(d).filter(|w| w.is_finite()) {
            Some(w) if !gap => {
                if i % step == 0 || i + 1 == history.len() {
                    current.push((x, w / 1000.0));
                }
            }
            Some(w) => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
                current.push((x, w / 1000.0));
            }
            None => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
            }
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }
    segments
}

/// Y bounds and labels covering `lo..=hi` kW with at most `max_labels`
/// evenly spaced labels on a 1/2/5 x 10^k step (U6).
fn y_axis(lo: f64, hi: f64, max_labels: usize) -> (f64, f64, Vec<String>) {
    let (lo, hi) = if lo.is_finite() && hi.is_finite() {
        (lo.min(0.0), hi.max(1.0))
    } else {
        (0.0, 1.0)
    };
    let range = hi - lo;
    let max_intervals = max_labels.saturating_sub(1).max(1) as f64;
    let raw = range / max_intervals;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * mag)
        .find(|st| range / st <= max_intervals + 1e-9)
        .unwrap_or(10.0 * mag);
    let min_y = (lo / step).floor() * step;
    let max_y = (hi / step).ceil() * step;
    let decimals = if step >= 1.0 {
        0
    } else {
        (-step.log10().floor()) as usize
    };
    let count = ((max_y - min_y) / step).round() as usize;
    let labels = (0..=count)
        .map(|i| {
            let v = min_y + step * i as f64;
            let v = if v.abs() < step * 1e-6 { 0.0 } else { v };
            format!("{:.*}", decimals, v)
        })
        .collect();
    (min_y, max_y, labels)
}

/// Battery power for the chart, or `None` while the sensor is unavailable so
/// the series has a gap instead of a fake line at 0 (Z3).
fn chart_battery_w(d: &PowerData) -> Option<f64> {
    d.available.battery_power.then_some(d.battery_power)
}

fn render_charts(f: &mut Frame, app: &AppState, area: Rect) {
    // Split area for chart and legend
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(6),    // Chart area
            Constraint::Length(2), // Legend area (increased for multi-line)
        ])
        .split(area);

    // The x axis is time: seconds before the newest sample, mapped so the
    // newest sample sits at the right edge (R13). Labels describe the span
    // the buffer actually covers, so a fresh start is not labelled "120s".
    let window_secs = app.config.home_assistant.get_history_seconds() as f64;
    let interval_secs = app.config.home_assistant.fetch_interval_ms() as f64 / 1000.0;
    let covered_secs = match (app.history.front(), app.history.back()) {
        (Some(first), Some(last)) => last
            .timestamp
            .duration_since(first.timestamp)
            .as_secs_f64()
            .max(1.0),
        _ => 1.0,
    };
    let span = if covered_secs + interval_secs >= window_secs {
        window_secs.max(1.0)
    } else {
        covered_secs.min(window_secs.max(1.0))
    };
    let newest = app.history.back().map(|d| d.timestamp);
    let x_of = |d: &PowerData| -> f64 {
        let age = newest
            .map(|n| n.saturating_duration_since(d.timestamp).as_secs_f64())
            .unwrap_or(0.0);
        span - age
    };
    // A pause, backoff or outage longer than this breaks the line.
    let max_gap = (interval_secs * 2.5).max(2.0);
    let max_points = (chunks[0].width as usize).saturating_mul(2).max(2);

    // Only fresh readings are plotted; held/expired samples leave a gap.
    let solar_segments = chart_segments(&app.history, max_points, max_gap, x_of, |d| {
        d.holds.solar.is_live().then_some(d.solar)
    });
    let load_segments = chart_segments(&app.history, max_points, max_gap, x_of, |d| {
        d.holds.load.is_live().then_some(d.load)
    });
    // No battery line or legend entry without a configured battery sensor.
    let show_battery = set(&app.config.home_assistant.entities.battery_power);
    let battery_segments = if show_battery {
        chart_segments(&app.history, max_points, max_gap, x_of, chart_battery_w)
    } else {
        Vec::new()
    };

    // Y range: the configured scale, widened if a reading exceeds it, with a
    // "nice" step so labels are evenly spaced and few (U6).
    let observed = app
        .history
        .iter()
        .flat_map(|d| [Some(d.solar), Some(d.load), chart_battery_w(d)])
        .flatten()
        .filter(|w| w.is_finite())
        .map(|w| w / 1000.0);
    let (lo, hi) = observed.fold((0.0_f64, 0.0_f64), |(lo, hi), v| (lo.min(v), hi.max(v)));
    let scale_kw = app.config.home_assistant.max_solar_watts() / 1000.0;
    let hi = hi.max(scale_kw);
    let lo = lo.max(-hi);
    let rows = chunks[0].height.saturating_sub(3) as usize;
    let (min_y, max_y, y_labels) = y_axis(lo, hi, (rows / 2).clamp(2, 8));
    let x_max = span;

    let history_display = app.get_history_duration_display();
    let (time_label, time_labels) = time_axis(span);
    let title = format!(" POWER HISTORY ({}) ", history_display);

    // One dataset per unbroken segment, so gaps stay gaps.
    let datasets: Vec<Dataset> = [
        (&solar_segments, theme::GOLD),
        (&load_segments, theme::BLUE),
        (&battery_segments, theme::GREEN),
    ]
    .into_iter()
    .flat_map(|(segments, color)| {
        segments.iter().map(move |points| {
            Dataset::default()
                .marker(ratatui::symbols::Marker::Braille)
                .graph_type(ratatui::widgets::GraphType::Line)
                .style(Style::default().fg(color))
                .data(points)
        })
    })
    .collect();

    let chart = Chart::new(datasets)
        .block(card(
            &title,
            Color::Rgb(255, 180, 100),
            Color::Rgb(200, 120, 50),
        ))
        .x_axis(
            Axis::default()
                .title(time_label)
                .style(theme::dim())
                .bounds([0.0, x_max])
                .labels(time_labels.into_iter().map(Span::raw).collect::<Vec<_>>()),
        )
        .y_axis(
            Axis::default()
                .title("Power (kW)")
                .style(theme::dim())
                .bounds([min_y, max_y])
                .labels(y_labels.into_iter().map(Span::raw).collect::<Vec<_>>()),
        )
        .hidden_legend_constraints((Constraint::Ratio(1, 2), Constraint::Ratio(1, 2)));

    f.render_widget(chart, chunks[0]);

    // Render legend at bottom - more compact and cleaner
    let mut spans = vec![
        Span::raw(" "),
        Span::styled("━", Style::default().fg(theme::GOLD)),
        Span::styled(" Solar", theme::bold(theme::TEXT)),
        Span::raw("   "),
        Span::styled("━", Style::default().fg(theme::BLUE)),
        Span::styled(" Load", theme::bold(theme::TEXT)),
    ];
    if show_battery {
        spans.extend([
            Span::raw("   "),
            Span::styled("━", Style::default().fg(theme::GREEN)),
            Span::styled(" Battery", theme::bold(theme::TEXT)),
        ]);
    }
    let legend = Paragraph::new(Line::from(spans)).alignment(Alignment::Center);

    f.render_widget(legend, chunks[1]);
}

fn render_footer(f: &mut Frame, area: Rect) {
    // Honest, compact key hints that fit within the 60-col minimum width.
    let key_style = theme::bold(theme::GOLD);
    let label_style = theme::dim();
    let sep = || Span::styled("  ", label_style);

    let footer = Paragraph::new(Line::from(vec![
        Span::raw(" "),
        Span::styled("q", key_style),
        Span::styled(" quit", label_style),
        sep(),
        Span::styled("space", key_style),
        Span::styled(" pause", label_style),
        sep(),
        Span::styled("r", key_style),
        Span::styled(" refresh", label_style),
        sep(),
        Span::styled("?", key_style),
        Span::styled(" help", label_style),
    ]))
    .alignment(Alignment::Center);

    f.render_widget(footer, area);
}

/// Every data card, built once per frame from the sensors the config names.
/// A sensor with no entity id is left out; a card with no rows is hidden,
/// and the layout is sized from what remains.
struct Tables {
    daily: Vec<DailyItem>,
    realtime: Vec<Row<'static>>,
    summary: Vec<Vec<SummaryRow>>,
    system: Vec<SysCard>,
}

/// One bar of the daily energy card: label, kWh, available, color.
type DailyItem = (&'static str, f64, bool, Color);

/// One summary line: label, value, extra (date or split).
type SummaryRow = (&'static str, String, String);

/// One system status card (BATTERY, LOAD, GRID, INVERTER).
struct SysCard {
    title: &'static str,
    color: Color,
    label_width: u16,
    rows: Vec<Row<'static>>,
}

impl Tables {
    fn build(app: &AppState) -> Self {
        Tables {
            daily: daily_items(app),
            realtime: realtime_rows(app),
            summary: summary_groups(app),
            system: system_cards(app),
        }
    }

    /// Height of the top card row: the taller of the two cards.
    fn top_height(&self) -> u16 {
        self.daily.len().max(self.realtime.len()) as u16 + 2
    }

    /// Height the summary and system cards need to show every row.
    fn bottom_height(&self) -> u16 {
        let data: usize = self.summary.iter().map(Vec::len).sum();
        let summary = if data == 0 {
            0
        } else {
            data + self.summary.len() - 1 + 2
        };
        let system: usize = self
            .system
            .chunks(2)
            .map(|pair| pair.iter().map(|c| c.rows.len()).max().unwrap_or(0) + 2)
            .sum();
        summary.max(system) as u16
    }
}

/// Two columns when both sides have content, otherwise the one side
/// that does takes the full width.
fn split_pair(area: Rect, left: bool, right: bool) -> (Option<Rect>, Option<Rect>) {
    match (left, right) {
        (true, true) => {
            let c = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
                .split(area);
            (Some(c[0]), Some(c[1]))
        }
        (true, false) => (Some(area), None),
        (false, true) => (None, Some(area)),
        (false, false) => (None, None),
    }
}

fn render_combined_tables(f: &mut Frame, app: &AppState, tables: &Tables, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(tables.top_height()), Constraint::Min(0)])
        .split(area);

    let (daily, realtime) = split_pair(rows[0], !tables.daily.is_empty(), true);
    if let Some(a) = daily {
        render_daily_energy_compact(f, app, &tables.daily, a);
    }
    if let Some(a) = realtime {
        render_realtime_power(f, &tables.realtime, a);
    }

    let has_summary = tables.summary.iter().any(|g| !g.is_empty());
    let (summary, system) = split_pair(rows[1], has_summary, !tables.system.is_empty());
    if let Some(a) = summary {
        render_summary_stats(f, &tables.summary, a);
    }
    if let Some(a) = system {
        render_system_status(f, &tables.system, a);
    }
}

fn realtime_rows(app: &AppState) -> Vec<Row<'static>> {
    let latest = app.history.back();
    let e = &app.config.home_assistant.entities;

    let battery_power = latest.map(|d| d.battery_power).unwrap_or(0.0);
    let battery_voltage = latest.map(|d| d.battery_voltage).unwrap_or(0.0);

    let live = |v: f64, h: Hold| h.is_live().then_some(v);
    let solar_trend = get_power_trend(&app.history, |d| live(d.solar, d.holds.solar));
    let load_trend = get_power_trend(&app.history, |d| live(d.load, d.holds.load));
    let grid_import_trend =
        get_power_trend(&app.history, |d| live(d.grid_import, d.holds.grid_import));
    let grid_export_trend =
        get_power_trend(&app.history, |d| live(d.grid_export, d.holds.grid_export));

    // "--" before the first snapshot (Z2); "(held)"/"N/A" for a missing
    // required sensor (Z6).
    let mut rows = vec![
        kv_trend_row(
            "  Solar Production",
            required_kw(latest, solar_of),
            solar_trend,
        ),
        kv_trend_row(
            "  Load Consumption",
            required_kw(latest, load_of),
            load_trend,
        ),
        kv_trend_row(
            "  Grid Import",
            required_kw(latest, grid_import_of),
            grid_import_trend,
        ),
        kv_trend_row(
            "  Grid Export",
            required_kw(latest, grid_export_of),
            grid_export_trend,
        ),
    ];
    if set(&e.battery_power) {
        let is_floating = is_battery_floating(app, battery_voltage, battery_power);
        let available = latest.map(|d| d.available.battery_power).unwrap_or(false);
        let value = fmt_opt(latest, available, || {
            format_battery_power(battery_power, is_floating)
        });
        let trend = get_power_trend(&app.history, chart_battery_w);
        rows.push(kv_trend_row("  Battery Power", value, trend));
    }
    rows
}

fn render_realtime_power(f: &mut Frame, rows: &[Row<'static>], area: Rect) {
    let table = Table::new(
        rows.to_vec(),
        &[
            Constraint::Length(18),
            Constraint::Min(0),
            Constraint::Length(10),
        ],
    )
    .block(card(
        " REALTIME POWER ",
        theme::ACCENT,
        Color::Rgb(0, 180, 220),
    ))
    .column_spacing(2);
    f.render_widget(table, area);
}

fn system_cards(app: &AppState) -> Vec<SysCard> {
    let latest = app.history.back();
    let e = &app.config.home_assistant.entities;
    let avail = |get: fn(&PowerData) -> bool| latest.map(get).unwrap_or(false);
    let val = |get: fn(&PowerData) -> f64| latest.map(get).unwrap_or(0.0);

    let battery_voltage = val(|d| d.battery_voltage);
    let battery_power = val(|d| d.battery_power);
    let is_floating = is_battery_floating(app, battery_voltage, battery_power);

    // Warning colors judge real readings only: an "N/A" stays neutral
    // instead of e.g. red for a fake 0 V (Z5).
    let warn = |available: bool, color: Color| -> Style {
        theme::bold(if available { color } else { Color::White })
    };
    let temp_color = |temp: f64| -> Color {
        if temp >= 35.0 {
            Color::Rgb(255, 165, 0)
        } else {
            Color::White
        }
    };
    let voltage_color = |voltage: f64| -> Color {
        if voltage < 210.0 {
            Color::Red
        } else if voltage < 220.0 {
            Color::Rgb(255, 165, 0)
        } else {
            Color::White
        }
    };
    let current_color = |current: f64| -> Color {
        if current >= 100.0 {
            Color::Red
        } else if current >= 80.0 {
            Color::Rgb(255, 165, 0)
        } else {
            Color::White
        }
    };

    // A plain reading: hidden when not configured, "N/A" when configured
    // but not usable.
    let plain = |rows: &mut Vec<Row<'static>>,
                 id: &Option<String>,
                 label: &'static str,
                 ok: fn(&PowerData) -> bool,
                 text: &dyn Fn() -> String| {
        if set(id) {
            rows.push(kv_row(label, fmt_opt(latest, avail(ok), text)));
        }
    };
    // A reading with a warning color.
    let colored = |rows: &mut Vec<Row<'static>>,
                   id: &Option<String>,
                   label: &'static str,
                   ok: fn(&PowerData) -> bool,
                   text: &dyn Fn() -> String,
                   color: Color| {
        if set(id) {
            let available = avail(ok);
            rows.push(kv_row_styled(
                label,
                fmt_opt(latest, available, text),
                warn(available, color),
            ));
        }
    };

    let mut battery = Vec::new();
    let soc = battery_soc(latest);
    plain(
        &mut battery,
        &e.battery_soc,
        "  SOC",
        |d| d.available.battery_soc,
        &|| format!("{:.1}%", soc),
    );
    plain(
        &mut battery,
        &e.battery_voltage,
        "  Voltage",
        |d| d.available.battery_voltage,
        &|| {
            if is_floating {
                format!("{:.1} V 🟢FLOAT", battery_voltage)
            } else {
                format!("{:.1} V", battery_voltage)
            }
        },
    );
    let battery_current = val(|d| d.battery_current);
    plain(
        &mut battery,
        &e.battery_current,
        "  Current",
        |d| d.available.battery_current,
        &|| format!("{:.1} A", battery_current),
    );
    let battery_temp = val(|d| d.battery_temp);
    colored(
        &mut battery,
        &e.battery_temp,
        "  Temperature",
        |d| d.available.battery_temp,
        &|| format!("{:.1} °C", battery_temp),
        temp_color(battery_temp),
    );

    // Load power repeats the realtime card, so the LOAD card is shown only
    // when at least one of its own sensors is configured.
    let mut load = vec![kv_row("  Power", required_kw(latest, load_of))];
    let inverter_voltage = val(|d| d.inverter_voltage);
    colored(
        &mut load,
        &e.inverter_voltage,
        "  Voltage",
        |d| d.available.inverter_voltage,
        &|| format!("{:.1} V", inverter_voltage),
        voltage_color(inverter_voltage),
    );
    let load_current = val(|d| d.load_current);
    colored(
        &mut load,
        &e.load_current,
        "  Current",
        |d| d.available.load_current,
        &|| format!("{:.1} A", load_current),
        current_color(load_current),
    );
    let load_pf = val(|d| d.load_power_factor);
    plain(
        &mut load,
        &e.load_power_factor,
        "  Power Factor",
        |d| d.available.load_power_factor,
        &|| format!("{:.2}", load_pf),
    );

    if load.len() == 1 {
        load.clear();
    }

    let mut grid = Vec::new();
    let grid_voltage = val(|d| d.grid_voltage);
    colored(
        &mut grid,
        &e.grid_voltage,
        "  Voltage",
        |d| d.available.grid_voltage,
        &|| format!("{:.1} V", grid_voltage),
        voltage_color(grid_voltage),
    );
    let freq = val(|d| d.inverter_frequency);
    plain(
        &mut grid,
        &e.inverter_frequency,
        "  Frequency",
        |d| d.available.inverter_frequency,
        &|| format!("{:.1} Hz", freq),
    );
    let grid_pf = val(|d| d.grid_power_factor);
    plain(
        &mut grid,
        &e.grid_power_factor,
        "  Power Factor",
        |d| d.available.grid_power_factor,
        &|| format!("{:.2}", grid_pf),
    );

    let mut inverter = Vec::new();
    // The raw HA state is filtered so "unknown"/"unavailable" never show up
    // as if they were a real inverter status.
    let status = latest
        .map(|d| filter_status(&d.inverter_status))
        .unwrap_or_default();
    plain(
        &mut inverter,
        &e.inverter_status,
        "  Status",
        |d| d.available.inverter_status,
        &|| status.clone(),
    );
    for (id, label, ok, get) in [
        (
            &e.inverter_temp,
            "  Temperature",
            (|d: &PowerData| d.available.inverter_temp) as fn(&PowerData) -> bool,
            (|d: &PowerData| d.inverter_temp) as fn(&PowerData) -> f64,
        ),
        (
            &e.radiator_temp,
            "  AC Temp",
            |d| d.available.radiator_temp,
            |d| d.radiator_temp,
        ),
        (
            &e.dc_transformer_temp,
            "  DC Combiner",
            |d| d.available.dc_transformer_temp,
            |d| d.dc_transformer_temp,
        ),
    ] {
        let t = val(get);
        colored(
            &mut inverter,
            id,
            label,
            ok,
            &|| format!("{:.1} °C", t),
            temp_color(t),
        );
    }

    [
        (" BATTERY ", theme::ACCENT, 14, battery),
        (" LOAD ", theme::BLUE, 15, load),
        (" GRID ", Color::Rgb(100, 255, 150), 15, grid),
        (" INVERTER ", Color::Rgb(255, 200, 100), 14, inverter),
    ]
    .into_iter()
    .filter(|(_, _, _, rows)| !rows.is_empty())
    .map(|(title, color, label_width, rows)| SysCard {
        title,
        color,
        label_width,
        rows,
    })
    .collect()
}

/// System cards two to a row; an odd last card takes the full width. Each
/// row is as tall as its taller card.
fn render_system_status(f: &mut Frame, cards: &[SysCard], area: Rect) {
    let pairs: Vec<&[SysCard]> = cards.chunks(2).collect();
    let heights: Vec<Constraint> = pairs
        .iter()
        .map(|p| Constraint::Length(p.iter().map(|c| c.rows.len()).max().unwrap_or(0) as u16 + 2))
        .chain(std::iter::once(Constraint::Min(0)))
        .collect();
    let bands = Layout::default()
        .direction(Direction::Vertical)
        .constraints(heights)
        .split(area);
    for (band, pair) in bands.iter().zip(pairs) {
        let (l, r) = split_pair(*band, true, pair.len() > 1);
        for (rect, c) in [l, r].into_iter().flatten().zip(pair) {
            let table = Table::new(
                c.rows.clone(),
                &[Constraint::Length(c.label_width), Constraint::Min(0)],
            )
            .block(card(c.title, c.color, c.color))
            .column_spacing(3);
            f.render_widget(table, rect);
        }
    }
}

fn daily_items(app: &AppState) -> Vec<DailyItem> {
    let latest = app.history.back();
    let e = &app.config.home_assistant.entities;
    type Get = fn(&PowerData) -> (f64, bool);
    let items: [(&Option<String>, &'static str, Get, Color); 6] = [
        (
            &e.day_pv_energy,
            "PV Generation",
            |d| (d.day_pv_energy, d.available.day_pv_energy),
            theme::GOLD,
        ),
        (
            &e.day_load_energy,
            "Load Consumption",
            |d| (d.day_load_energy, d.available.day_load_energy),
            theme::BLUE,
        ),
        (
            &e.day_battery_charge,
            "Battery Charge",
            |d| (d.day_battery_charge, d.available.day_battery_charge),
            theme::GREEN,
        ),
        (
            &e.day_battery_discharge,
            "Battery Discharge",
            |d| (d.day_battery_discharge, d.available.day_battery_discharge),
            Color::Rgb(255, 165, 0),
        ),
        (
            &e.day_grid_import,
            "Grid Import",
            |d| (d.day_grid_import, d.available.day_grid_import),
            Color::Rgb(255, 100, 100),
        ),
        (
            &e.day_grid_export,
            "Grid Export",
            |d| (d.day_grid_export, d.available.day_grid_export),
            theme::ACCENT,
        ),
    ];
    items
        .into_iter()
        .filter(|(id, ..)| set(id))
        .map(|(_, label, get, color)| {
            let (value, available) = latest.map(get).unwrap_or((0.0, false));
            (label, value, available, color)
        })
        .collect()
}

fn render_daily_energy_compact(f: &mut Frame, app: &AppState, items: &[DailyItem], area: Rect) {
    let has_data = app.history.back().is_some();
    // Configurable scale from config, default to 100 kWh
    let max_scale = app.config.home_assistant.max_daily_energy.unwrap_or(100.0);

    let block = card(
        " DAILY ENERGY TOTALS ",
        Color::Rgb(255, 150, 255),
        Color::Rgb(200, 50, 200),
    );

    let inner = block.inner(area);
    f.render_widget(block, area);

    // Column widths derived from the card's inner width with saturating math
    // so nothing can draw past the right border at the 60-col minimum. The
    // bar shrinks first, then the percentage, then the value column; each
    // column keeps a 1-cell gap to the next.
    let label_width = 20u16.min(inner.width);
    let value_width = 13u16.min(inner.width.saturating_sub(label_width + 1));
    let pct_width = 6u16.min(inner.width.saturating_sub(label_width + value_width + 2));
    let bar_width = inner
        .width
        .saturating_sub(label_width + value_width + pct_width + 3);

    // Render each bar
    let bar_height = 1;
    for (idx, (label, value, available, color)) in items.iter().enumerate() {
        let y = inner.y + idx as u16;
        if y >= inner.y + inner.height {
            break;
        }

        // Scale bar based on configurable max_daily_energy range. Non-finite
        // ratios (max_scale 0/invalid) collapse to an empty bar.
        let normalized_value = if *available {
            let ratio = (value / max_scale).min(1.0);
            if ratio.is_finite() {
                ratio
            } else {
                0.0
            }
        } else {
            0.0
        };
        let filled_bar_width = (normalized_value * bar_width as f64) as u16;
        let percentage = (value / max_scale) * 100.0;
        let value_str = match (has_data, *available) {
            (false, _) => "--".to_string(),
            (true, true) => format!("{:>6.2} kWh", value),
            (true, false) => NA.to_string(),
        };

        // Render label (right-aligned) with dimmed color for better hierarchy
        if label_width > 0 {
            let label_area = Rect::new(inner.x, y, label_width, bar_height);
            let label_text = Paragraph::new(format!("{:>18} │", label)).style(theme::label());
            f.render_widget(label_text, label_area);
        }

        // Render value with bright color, or a faint N/A.
        if value_width > 0 {
            let value_area = Rect::new(inner.x + label_width + 1, y, value_width, bar_height);
            let style = if *available {
                theme::value()
            } else {
                theme::faint()
            };
            f.render_widget(Paragraph::new(value_str).style(style), value_area);
        }

        // Percentage in dimmed color; blank when there is no reading, and a
        // non-finite percentage (bad max_daily_energy) is never "inf%".
        if pct_width > 0 {
            let pct_area = Rect::new(
                inner.x + label_width + value_width + 2,
                y,
                pct_width,
                bar_height,
            );
            let pct_str = if *available && percentage.is_finite() {
                format!("{:>5.0}%", percentage)
            } else {
                String::new()
            };
            let pct_text = Paragraph::new(pct_str).style(theme::faint());
            f.render_widget(pct_text, pct_area);
        }

        let bar_x_start = inner.x + label_width + value_width + pct_width + 3;

        // Render background bar (full scale, low opacity - using darker version of color)
        if bar_width > 0 {
            let bg_bar_area = Rect::new(bar_x_start, y, bar_width, bar_height);

            // Create dimmed version of the color (reduce RGB values by ~80% for low opacity effect)
            let dim_color = match color {
                Color::Rgb(r, g, b) => Color::Rgb(r / 5, g / 5, b / 5),
                _ => Color::Rgb(25, 25, 25),
            };

            let bg_bar = Block::default().style(Style::default().bg(dim_color));
            f.render_widget(bg_bar, bg_bar_area);
        }

        // Render filled bar with gradient (actual value, full brightness)
        if filled_bar_width > 0 {
            // Create gradient by dividing bar into segments
            let gradient_steps = filled_bar_width.min(10); // Max 10 steps for performance
            let step_width = filled_bar_width as f64 / gradient_steps as f64;

            for step in 0..gradient_steps {
                let segment_x = bar_x_start + (step as f64 * step_width) as u16;
                let next_segment_x = bar_x_start + ((step + 1) as f64 * step_width) as u16;
                let segment_width = next_segment_x.saturating_sub(segment_x);

                if segment_width == 0 {
                    continue;
                }

                // Calculate gradient color based on position (0.0 to 1.0)
                let position = step as f64 / gradient_steps as f64;
                let gradient_color = apply_gradient(*color, position);

                let segment_area = Rect::new(segment_x, y, segment_width, bar_height);
                let segment = Block::default().style(Style::default().bg(gradient_color));
                f.render_widget(segment, segment_area);
            }
        }
    }
}

fn summary_groups(app: &AppState) -> Vec<Vec<SummaryRow>> {
    let latest = app.history.back();
    let e = &app.config.home_assistant.entities;

    // A value row: shown when its value or date entity is configured.
    type Num = fn(&PowerData) -> (f64, bool);
    type Date = fn(&PowerData) -> (String, bool);
    let row = |label: &'static str,
               id: &Option<String>,
               date_id: Option<&Option<String>>,
               get: Num,
               date: Option<Date>,
               fmt: fn(f64) -> String|
     -> Option<SummaryRow> {
        let date_set = date_id.is_some_and(set);
        if !set(id) && !date_set {
            return None;
        }
        let value = if set(id) {
            match latest.map(get) {
                None => "--".to_string(),
                Some((v, true)) => fmt(v),
                Some((_, false)) => NA.to_string(),
            }
        } else {
            String::new()
        };
        let extra = match (date_set, latest, date) {
            (true, Some(d), Some(get_date)) => match get_date(d) {
                (s, true) => s,
                (_, false) => NA.to_string(),
            },
            _ => String::new(),
        };
        Some((label, value, extra))
    };
    let kwh = |v: f64| format!("{:.2} kWh", v);
    let kw = |w: f64| format!("{:.2} kW", w / 1000.0);

    let pv = [
        row(
            "Total PV Generated",
            &e.total_pv_generation,
            None,
            |d| (d.total_pv_generation, d.available.total_pv_generation),
            None,
            kwh,
        ),
        row(
            "PV Peak, All-Time",
            &e.all_time_pv_power_peak,
            Some(&e.all_time_pv_power_peak_date),
            |d| (d.all_time_pv_power_peak, d.available.all_time_pv_power_peak),
            Some(|d| {
                (
                    d.all_time_pv_power_peak_date.clone(),
                    d.available.all_time_pv_power_peak_date,
                )
            }),
            kw,
        ),
        row(
            "PV Yield Peak",
            &e.all_time_pv_yield_peak,
            Some(&e.all_time_pv_yield_peak_date),
            |d| (d.all_time_pv_yield_peak, d.available.all_time_pv_yield_peak),
            Some(|d| {
                (
                    d.all_time_pv_yield_peak_date.clone(),
                    d.available.all_time_pv_yield_peak_date,
                )
            }),
            kwh,
        ),
        row(
            "PV Peak, Today",
            &e.daily_pv_power_peak,
            Some(&e.daily_pv_power_peak_date),
            |d| (d.daily_pv_power_peak, d.available.daily_pv_power_peak),
            Some(|d| {
                (
                    d.daily_pv_power_peak_date.clone(),
                    d.available.daily_pv_power_peak_date,
                )
            }),
            kw,
        ),
    ];

    // Load ratio comes from the required load sensor, so it is always shown.
    let load_ratio = match latest.map(|d| (d.load_ratio, d.holds.load)) {
        None => "--".to_string(),
        Some((_, Hold::Expired)) => NA.to_string(),
        Some((r, _)) => format!("{:.1}%", r),
    };
    let load = [
        row(
            "Load Peak, All-Time",
            &e.all_time_load_peak,
            None,
            |d| (d.all_time_load_peak, d.available.all_time_load_peak),
            None,
            kw,
        ),
        Some(("Load Ratio", load_ratio, String::new())),
        row(
            "Yesterday Load",
            &e.load_energy_yesterday,
            None,
            |d| (d.load_energy_yesterday, d.available.load_energy_yesterday),
            None,
            kwh,
        ),
        row(
            "Total Load",
            &e.load_energy_total,
            None,
            |d| (d.load_energy_total, d.available.load_energy_total),
            None,
            kwh,
        ),
    ];

    let energy = [row(
        "Energy Peak",
        &e.all_time_energy_usage_peak,
        Some(&e.all_time_energy_usage_peak_date),
        |d| {
            (
                d.all_time_energy_usage_peak,
                d.available.all_time_energy_usage_peak,
            )
        },
        Some(|d| {
            (
                d.all_time_energy_usage_peak_date.clone(),
                d.available.all_time_energy_usage_peak_date,
            )
        }),
        kwh,
    )];

    // Day/night needs both halves; one alone would print a fake 0 and
    // 100/0 (Z4), so it is N/A unless both are usable.
    let day_night = if set(&e.day_consume) || set(&e.night_consume) {
        let (value, extra) = match latest {
            None => ("--".to_string(), String::new()),
            Some(d) if d.available.day_consume && d.available.night_consume => {
                let total = d.day_consume + d.night_consume;
                let pct = |v: f64| if total > 0.0 { v / total * 100.0 } else { 0.0 };
                (
                    format!("{:.1}/{:.1} kWh", d.day_consume, d.night_consume),
                    format!("{:.0}% / {:.0}%", pct(d.day_consume), pct(d.night_consume)),
                )
            }
            Some(_) => (NA.to_string(), String::new()),
        };
        Some(("Day/Night Use", value, extra))
    } else {
        None
    };

    let forecast = [
        row(
            "PV Forecast Today",
            &e.pv_forecast_today,
            None,
            |d| (d.pv_forecast_today, d.available.pv_forecast_today),
            None,
            kwh,
        ),
        row(
            "PV Forecast Left",
            &e.pv_forecast_remain,
            None,
            |d| (d.pv_forecast_remain, d.available.pv_forecast_remain),
            None,
            kwh,
        ),
    ];

    [
        pv.into_iter().flatten().collect::<Vec<_>>(),
        load.into_iter().flatten().collect(),
        energy.into_iter().flatten().collect(),
        day_night.into_iter().collect(),
        forecast.into_iter().flatten().collect(),
    ]
    .into_iter()
    .filter(|g| !g.is_empty())
    .collect()
}

fn render_summary_stats(f: &mut Frame, groups: &[Vec<SummaryRow>], area: Rect) {
    let inner_rows = area.height.saturating_sub(2) as usize;
    let table = Table::new(
        summary_rows(groups, inner_rows),
        &[
            Constraint::Length(20),
            Constraint::Length(13),
            Constraint::Min(0),
        ],
    )
    .block(
        card(
            "  SUMMARY & STATISTICS  ",
            Color::Rgb(180, 180, 255),
            Color::Rgb(120, 120, 200),
        )
        .padding(Padding::horizontal(1)),
    )
    .column_spacing(1);

    f.render_widget(table, area);
}

/// Lay out summary groups into at most `max_rows` rows: rules between
/// groups only if everything still fits, otherwise a final "+N more" row.
fn summary_rows(groups: &[Vec<SummaryRow>], max_rows: usize) -> Vec<Row<'static>> {
    let data: usize = groups.iter().map(|g| g.len()).sum();
    let with_rules = data + groups.len().saturating_sub(1) <= max_rows;
    let mut rows = Vec::new();
    for (gi, group) in groups.iter().enumerate() {
        if with_rules && gi > 0 {
            rows.push(divider_row());
        }
        for (label, value, extra) in group.iter() {
            let style = if value == NA {
                theme::faint()
            } else {
                theme::value()
            };
            rows.push(Row::new(vec![
                Span::styled(*label, theme::label()),
                Span::styled(value.clone(), style),
                Span::styled(extra.clone(), theme::dim()),
            ]));
        }
    }
    if rows.len() > max_rows {
        let keep = max_rows.saturating_sub(1);
        let hidden = data.saturating_sub(keep);
        rows.truncate(keep);
        if max_rows > 0 {
            rows.push(Row::new(vec![format!("+{hidden} more rows")]).style(theme::dim()));
        }
    }
    rows
}

/// Display text for a required sensor's power: "--" before any data,
/// "N/A" once expired, and a "(held)" marker while a last-good value is
/// shown in place of a missing reading (Z6).
fn required_kw(latest: Option<&PowerData>, get: fn(&PowerData) -> (f64, Hold)) -> String {
    match latest.map(get) {
        None => "--".to_string(),
        Some((_, Hold::Expired)) => NA.to_string(),
        Some((w, Hold::Held { .. })) => format!("{:.2} kW (held)", w / 1000.0),
        Some((w, Hold::Live)) => format!("{:.2} kW", w / 1000.0),
    }
}

fn solar_of(d: &PowerData) -> (f64, Hold) {
    (d.solar, d.holds.solar)
}
fn load_of(d: &PowerData) -> (f64, Hold) {
    (d.load, d.holds.load)
}
fn grid_import_of(d: &PowerData) -> (f64, Hold) {
    (d.grid_import, d.holds.grid_import)
}
fn grid_export_of(d: &PowerData) -> (f64, Hold) {
    (d.grid_export, d.holds.grid_export)
}

fn battery_soc(latest: Option<&PowerData>) -> f64 {
    latest.map(|d| d.battery_soc).unwrap_or(0.0)
}

fn is_battery_floating(app: &AppState, battery_voltage: f64, battery_power: f64) -> bool {
    let float_voltage_threshold = app
        .config
        .home_assistant
        .battery_float_voltage
        .unwrap_or(54.0);
    let voltage_tolerance = 0.5;

    (battery_voltage >= float_voltage_threshold - voltage_tolerance)
        && (battery_voltage <= float_voltage_threshold + voltage_tolerance)
        && battery_power.abs() < 50.0
}

/// Direction of the last change. `get_value` returns None for samples with
/// no real reading. A change counts only beyond a dead band of 50 W or 5 %
/// of the larger magnitude, so a steady -2 W or 0 -> 1 W reads Stable (U4).
fn get_power_trend<F>(history: &VecDeque<PowerData>, get_value: F) -> &'static str
where
    F: Fn(&PowerData) -> Option<f64>,
{
    let mut recent = history.iter().rev().take(2).map(&get_value);
    let (Some(Some(current)), Some(Some(previous))) = (recent.next(), recent.next()) else {
        return "—";
    };
    trend_label(previous, current)
}

fn trend_label(previous: f64, current: f64) -> &'static str {
    let band = (0.05 * previous.abs().max(current.abs())).max(50.0);
    if current - previous > band {
        "↑ Rising"
    } else if previous - current > band {
        "↓ Falling"
    } else {
        "→ Stable"
    }
}

fn format_battery_power(power: f64, is_floating: bool) -> String {
    if power > 10.0 {
        format!("🔌 {:.2} kW (Charging)", power / 1000.0)
    } else if power < -10.0 {
        format!("⚡ {:.2} kW (Discharging)", (-power) / 1000.0)
    } else if is_floating {
        "Idle (Floating)".to_string()
    } else {
        "Idle".to_string()
    }
}

fn get_rainbow_gradient(ratio: f64) -> Color {
    // Rainbow gradient: Red -> Orange -> Yellow -> Green -> Cyan -> Light Blue (50 steps, no magenta)
    // Darker, saturated colors for better white text readability
    // All colors scaled to ~50% brightness
    let colors = [
        Color::Rgb(180, 0, 0),   // 0 - Red (darker)
        Color::Rgb(180, 10, 0),  // 1
        Color::Rgb(180, 20, 0),  // 2
        Color::Rgb(180, 30, 0),  // 3
        Color::Rgb(180, 40, 0),  // 4
        Color::Rgb(180, 50, 0),  // 5 - Red-Orange
        Color::Rgb(180, 60, 0),  // 6
        Color::Rgb(180, 70, 0),  // 7
        Color::Rgb(180, 80, 0),  // 8
        Color::Rgb(180, 90, 0),  // 9
        Color::Rgb(180, 100, 0), // 10 - Orange
        Color::Rgb(180, 110, 0), // 11
        Color::Rgb(180, 120, 0), // 12
        Color::Rgb(180, 130, 0), // 13
        Color::Rgb(180, 140, 0), // 14
        Color::Rgb(180, 150, 0), // 15 - Orange-Yellow
        Color::Rgb(180, 155, 0), // 16
        Color::Rgb(180, 160, 0), // 17
        Color::Rgb(180, 165, 0), // 18
        Color::Rgb(180, 170, 0), // 19
        Color::Rgb(180, 175, 0), // 20 - Yellow
        Color::Rgb(160, 175, 0), // 21
        Color::Rgb(140, 175, 0), // 22
        Color::Rgb(120, 175, 0), // 23
        Color::Rgb(100, 175, 0), // 24
        Color::Rgb(80, 175, 0),  // 25 - Yellow-Green
        Color::Rgb(60, 175, 0),  // 26
        Color::Rgb(40, 175, 0),  // 27
        Color::Rgb(20, 175, 0),  // 28
        Color::Rgb(0, 175, 0),   // 30 - Green
        Color::Rgb(0, 175, 20),  // 31
        Color::Rgb(0, 175, 40),  // 32
        Color::Rgb(0, 175, 60),  // 33
        Color::Rgb(0, 175, 80),  // 34
        Color::Rgb(0, 175, 100), // 35 - Green-Cyan
        Color::Rgb(0, 175, 120), // 36
        Color::Rgb(0, 175, 140), // 37
        Color::Rgb(0, 175, 160), // 38 - Cyan
        Color::Rgb(0, 160, 175), // 39
        Color::Rgb(0, 145, 175), // 40
        Color::Rgb(0, 130, 175), // 41
        Color::Rgb(0, 115, 175), // 42 - Cyan-Blue
        Color::Rgb(5, 105, 165), // 43
        Color::Rgb(10, 95, 155), // 44
        Color::Rgb(15, 85, 145), // 45
        Color::Rgb(20, 75, 135), // 46 - Medium Blue (darker)
        Color::Rgb(25, 80, 140), // 47
        Color::Rgb(30, 85, 145), // 48
        Color::Rgb(35, 90, 150), // 49
    ];

    // Smooth interpolation
    let pos = ratio * (colors.len() - 1) as f64;
    let idx = pos.floor() as usize;
    let next_idx = (idx + 1).min(colors.len() - 1);
    let t = pos - idx as f64;

    if t < 0.001 {
        colors[idx]
    } else {
        let Color::Rgb(r1, g1, b1) = colors[idx] else {
            unreachable!()
        };
        let Color::Rgb(r2, g2, b2) = colors[next_idx] else {
            unreachable!()
        };

        Color::Rgb(
            (r1 as f64 + (r2 as f64 - r1 as f64) * t) as u8,
            (g1 as f64 + (g2 as f64 - g1 as f64) * t) as u8,
            (b1 as f64 + (b2 as f64 - b1 as f64) * t) as u8,
        )
    }
}

fn apply_gradient(base_color: Color, position: f64) -> Color {
    // Apply gradient from darker (left) to brighter (right)
    // position ranges from 0.0 (darkest) to 1.0 (brightest)
    if let Color::Rgb(r, g, b) = base_color {
        // Start at 40% brightness, end at 100% brightness
        let brightness_factor = 0.4 + (0.6 * position);
        Color::Rgb(
            (r as f64 * brightness_factor) as u8,
            (g as f64 * brightness_factor) as u8,
            (b as f64 * brightness_factor) as u8,
        )
    } else {
        base_color
    }
}

fn render_error_popup(f: &mut Frame, app: &AppState, area: Rect) {
    if let Some(error) = &app.error {
        // Calculate popup size (centered, 60% width, height sized to content)
        let popup_width = (area.width as f32 * 0.6).min(80.0) as u16;

        // Wrap the message first so the height can grow with it — a fixed
        // height clips the dismiss hint when the message wraps to several
        // lines at narrow widths.
        let error_msg = error.to_string();
        let max_line_width = (popup_width as usize).saturating_sub(6);
        let wrapped_lines = wrap_text(&error_msg, max_line_width);

        // 4 heading lines + message + 2 trailer lines, plus 2 border rows.
        let content_lines = wrapped_lines.len() as u16 + 6;
        let popup_height = (content_lines + 2).max(10).min(area.height);

        let popup_area = centered_rect(popup_width, popup_height, area);

        // Clear the area behind the popup
        f.render_widget(Clear, popup_area);

        let (title, next_step) = error_popup_text(app);
        let mut text_lines = vec![
            Line::from(Span::styled(title, theme::bold(Color::Rgb(255, 100, 100)))),
            Line::from(""),
            Line::from(Span::styled(
                next_step,
                Style::default()
                    .fg(theme::TEXT)
                    .add_modifier(Modifier::ITALIC),
            )),
            Line::from(""),
        ];

        for line in wrapped_lines {
            text_lines.push(Line::from(Span::styled(
                line,
                Style::default().fg(Color::White),
            )));
        }

        text_lines.push(Line::from(""));
        text_lines.push(Line::from(Span::styled(
            "Press any key to dismiss",
            theme::dim().add_modifier(Modifier::ITALIC),
        )));

        let popup = Paragraph::new(text_lines)
            .block(
                Block::default()
                    .borders(Borders::ALL)
                    .border_type(BorderType::Rounded)
                    .border_style(Style::default().fg(Color::Rgb(255, 50, 50)))
                    .style(Style::default().bg(Color::Rgb(30, 10, 10))),
            )
            .alignment(Alignment::Center);

        f.render_widget(popup, popup_area);
    }
}

/// Popup title and next-step line for the current error. Says what actually
/// happens next: no "Auto-reconnecting" when nothing will retry (R5).
fn error_popup_text(app: &AppState) -> (&'static str, &'static str) {
    if app.fetch_stopped {
        return ("⚠ BACKGROUND FETCH STOPPED", "No more updates will arrive.");
    }
    let title = match app.error_kind {
        Some(FailureKind::Auth) => {
            return (
                "⚠ AUTHENTICATION FAILED",
                "Check the token in your config, then press r to retry.",
            )
        }
        Some(FailureKind::Server) => "⚠ HOME ASSISTANT ERROR",
        Some(FailureKind::Data) => "⚠ UNEXPECTED RESPONSE",
        Some(FailureKind::Network) | None => "⚠ CONNECTION ERROR",
    };
    if app.paused {
        (title, "Paused: press r to retry or space to resume.")
    } else {
        (title, "Retrying automatically...")
    }
}

fn wrap_text(text: &str, max_width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut current_line = String::new();

    for word in text.split_whitespace() {
        if current_line.is_empty() {
            current_line = word.to_string();
        } else if current_line.len() + word.len() < max_width {
            current_line.push(' ');
            current_line.push_str(word);
        } else {
            lines.push(current_line.clone());
            current_line = word.to_string();
        }
    }

    if !current_line.is_empty() {
        lines.push(current_line);
    }

    lines
}

fn render_terminal_too_small(f: &mut Frame, area: Rect, min_width: u16, min_height: u16) {
    let msg = "Terminal too small!".to_string();
    let min_size = format!("Minimum size: {}x{}", min_width, min_height);
    let current_size = format!("Current size: {}x{}", area.width, area.height);
    let resize_msg = "Resize terminal to continue...".to_string();

    let lines = vec![
        Line::from(msg),
        Line::from(""),
        Line::from(min_size),
        Line::from(current_size),
        Line::from(""),
        Line::from(resize_msg),
    ];

    // Clamp both dimensions to the actual area: on a terminal shorter than
    // the popup, an unclamped Rect would make `Clear` index out of bounds
    // and panic on every frame — in the one code path meant to handle tiny
    // terminals.
    let popup_area = centered_rect(40, lines.len() as u16 + 2, area);

    let paragraph = Paragraph::new(lines).alignment(Alignment::Center).block(
        Block::default()
            .borders(Borders::ALL)
            .border_type(BorderType::Rounded)
            .border_style(Style::default().fg(Color::Red))
            .style(Style::default().bg(Color::Black)),
    );

    f.render_widget(Clear, popup_area);
    f.render_widget(paragraph, popup_area);
}

/// X-axis title and five evenly spaced labels for a history span of
/// `span_secs`. The unit follows the span (s up to 3 min, min up to 3 h,
/// then h) and the decimals follow the label step, so a span of a few
/// seconds never collapses into a row of "0.0".
fn time_axis(span_secs: f64) -> (&'static str, [String; 5]) {
    let span_secs = if span_secs.is_finite() {
        span_secs.max(0.0)
    } else {
        0.0
    };
    let (title, span) = if span_secs <= 180.0 {
        ("Time (s)", span_secs)
    } else if span_secs <= 3.0 * 3600.0 {
        ("Time (min)", span_secs / 60.0)
    } else {
        ("Time (h)", span_secs / 3600.0)
    };
    let step = span / 4.0;
    let decimals = if step < 1.0 {
        2
    } else if step < 10.0 && step.fract() != 0.0 {
        1
    } else {
        0
    };
    let labels = std::array::from_fn(|i| {
        if i == 0 {
            "0".to_string()
        } else {
            format!("{:.*}", decimals, step * i as f64)
        }
    });
    (title, labels)
}

#[cfg(test)]
mod time_axis_tests {
    use super::time_axis;

    fn labels(span: f64) -> (&'static str, Vec<String>) {
        let (t, l) = time_axis(span);
        (t, l.to_vec())
    }

    #[test]
    fn short_span_keeps_resolution() {
        assert_eq!(
            labels(1.0),
            (
                "Time (s)",
                vec![
                    "0".into(),
                    "0.25".into(),
                    "0.50".into(),
                    "0.75".into(),
                    "1.00".into()
                ]
            )
        );
    }

    #[test]
    fn full_windows_use_whole_numbers() {
        assert_eq!(labels(60.0).1, ["0", "15", "30", "45", "60"]);
        assert_eq!(
            labels(120.0),
            (
                "Time (s)",
                vec![
                    "0".into(),
                    "30".into(),
                    "60".into(),
                    "90".into(),
                    "120".into()
                ]
            )
        );
        assert_eq!(
            labels(600.0),
            (
                "Time (min)",
                vec![
                    "0".into(),
                    "2.5".into(),
                    "5.0".into(),
                    "7.5".into(),
                    "10.0".into()
                ]
            )
        );
        assert_eq!(
            labels(3600.0),
            (
                "Time (min)",
                vec![
                    "0".into(),
                    "15".into(),
                    "30".into(),
                    "45".into(),
                    "60".into()
                ]
            )
        );
        assert_eq!(
            labels(48.0 * 3600.0),
            (
                "Time (h)",
                vec![
                    "0".into(),
                    "12".into(),
                    "24".into(),
                    "36".into(),
                    "48".into()
                ]
            )
        );
    }

    #[test]
    fn degenerate_spans_do_not_panic() {
        assert_eq!(labels(0.0).1, ["0", "0.00", "0.00", "0.00", "0.00"]);
        assert_eq!(labels(f64::NAN).0, "Time (s)");
        assert_eq!(labels(-5.0).1[4], "0.00");
    }
}

#[cfg(test)]
mod chart_tests {
    use super::{trend_label, y_axis};

    #[test]
    fn trend_has_a_dead_band() {
        assert_eq!(trend_label(-2.0, -2.0), "→ Stable");
        assert_eq!(trend_label(0.0, 1.0), "→ Stable");
        assert_eq!(trend_label(1000.0, 1040.0), "→ Stable");
        assert_eq!(trend_label(1000.0, 1100.0), "↑ Rising");
        assert_eq!(trend_label(-1000.0, -1200.0), "↓ Falling");
    }

    #[test]
    fn y_axis_uses_few_even_labels() {
        assert_eq!(
            y_axis(0.0, 18.0, 8),
            (
                0.0,
                20.0,
                vec!["0", "5", "10", "15", "20"]
                    .into_iter()
                    .map(String::from)
                    .collect::<Vec<_>>()
            )
        );
        let (lo, hi, labels) = y_axis(-4.3, 18.0, 8);
        assert_eq!((lo, hi), (-5.0, 20.0));
        assert_eq!(labels.len(), 6);
        let (_, hi, labels) = y_axis(0.0, 100.0, 8);
        assert_eq!(hi, 100.0);
        assert!(labels.len() <= 8, "{labels:?}");
        let (_, hi, labels) = y_axis(0.0, 1.5, 6);
        assert_eq!(hi, 1.5);
        assert_eq!(labels.first().unwrap(), "0.0");
        let (_, _, labels) = y_axis(f64::NAN, f64::INFINITY, 4);
        assert!(!labels.is_empty());
    }
}

#[cfg(test)]
mod golden_tests {
    //! Text snapshots of whole frames. Colors are not captured (a later
    //! cell-style check is needed for Z5). Regenerate after an intended UI
    //! change with `EMON_BLESS=1 cargo test golden` and review the diff.
    use super::*;
    use crate::state::test_fixtures::states;
    use crate::state::{snapshot_from_states, AppState};
    use chrono::{DateTime, TimeZone, Utc};
    use ratatui::{backend::TestBackend, Terminal};
    use std::path::PathBuf;
    use std::time::Duration;

    const BATTERY: &[&str] = &[
        "battery_power",
        "battery_voltage",
        "battery_soc",
        "battery_temp",
        "battery_current",
    ];

    fn wall() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 1, 15, 3, 0, 0).unwrap()
    }

    /// App with `points` fetches `step` apart, starting at `base`. Returns
    /// the app and the monotonic "now" (0.7 s after the last fetch).
    fn app_with(
        base: Instant,
        points: u32,
        step: Duration,
        skip: &[&str],
        history_duration: Option<&str>,
    ) -> (AppState, Instant) {
        app_with_unset(base, points, step, skip, history_duration, &[])
    }

    /// Like `app_with`, but the config leaves out the `unset` entity keys
    /// (HA still reports them, so only the config decides what is shown).
    fn app_with_unset(
        base: Instant,
        points: u32,
        step: Duration,
        skip: &[&str],
        history_duration: Option<&str>,
        unset: &[&str],
    ) -> (AppState, Instant) {
        let full = crate::config::example_config();
        let mut config = crate::config::example_config_without(unset);
        if let Some(h) = history_duration {
            config.home_assistant.history_duration = Some(h.to_string());
        }
        let mut app = AppState::new(config, None);
        let mut prev = None;
        let mut last = base;
        for i in 0..points {
            last = base + step * i;
            let mut map = states(&full, skip);
            // Gentle synthetic ramp so the chart lines are not all flat.
            if let Some(s) = map.get_mut(&app.config.home_assistant.entities.solar_production) {
                s.state = (5200 + 20 * i).to_string();
            }
            let out = snapshot_from_states(&map, &app.config, prev.as_ref(), last);
            app.missing_entities = out.missing;
            prev = Some(out.data.clone());
            app.history.push_back(out.data);
        }
        if points > 0 {
            app.last_fetch = Some(last);
            app.last_update = Some(last);
        }
        (app, last + Duration::from_millis(700))
    }

    fn frame_text(app: &AppState, now: Instant, w: u16, h: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(w, h)).unwrap();
        terminal.draw(|f| render_at(f, app, now, wall())).unwrap();
        let buf = terminal.backend().buffer();
        let mut out = String::new();
        for y in 0..h as usize {
            let row: String = buf.content[y * w as usize..(y + 1) * w as usize]
                .iter()
                .map(|c| c.symbol())
                .collect();
            out.push_str(row.trim_end());
            out.push('\n');
        }
        out
    }

    fn assert_golden(name: &str, actual: &str) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(format!("{name}.txt"));
        if std::env::var_os("EMON_BLESS").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, actual).unwrap();
            return;
        }
        let expected = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("missing golden {}; run with EMON_BLESS=1", path.display()));
        assert!(
            expected == actual,
            "golden {name} differs; rerun with EMON_BLESS=1 and review the diff\n{actual}"
        );
    }

    fn live() -> (AppState, Instant) {
        app_with(Instant::now(), 24, Duration::from_secs(5), &[], None)
    }

    // records Z2: zeros shown before any data has arrived.
    #[test]
    fn golden_before_first_fetch() {
        let (app, now) = app_with(Instant::now(), 0, Duration::from_secs(5), &[], None);
        assert_golden("before_first_fetch_120x40", &frame_text(&app, now, 120, 40));
    }

    // records U1 (peak rows printed in W labelled kW) at 160x60, where all
    // three peak rows are visible; X3 (stats rows clipped) at 120x40.
    #[test]
    fn golden_live() {
        let (app, now) = live();
        assert_golden("live_120x40", &frame_text(&app, now, 120, 40));
        assert_golden("live_160x60", &frame_text(&app, now, 160, 60));
    }

    // records Z1 (SOC gauge 0% while the card redacts) and Z3 (battery
    // series drawn at 0).
    #[test]
    fn golden_battery_unavailable() {
        let (app, now) = app_with(Instant::now(), 24, Duration::from_secs(5), BATTERY, None);
        assert_golden(
            "battery_unavailable_120x40",
            &frame_text(&app, now, 120, 40),
        );
        assert_golden(
            "battery_unavailable_160x60",
            &frame_text(&app, now, 160, 60),
        );
    }

    // records U7: x-axis labels right after start with a 1m window.
    #[test]
    fn golden_short_coverage() {
        let (app, now) = app_with(Instant::now(), 2, Duration::from_secs(1), &[], Some("1m"));
        assert_golden("short_coverage_120x40", &frame_text(&app, now, 120, 40));
    }

    #[test]
    fn golden_too_small() {
        let (app, now) = live();
        assert_golden("too_small_80x24", &frame_text(&app, now, 80, 24));
    }

    /// Foreground colors of every "N/A" shown at 160x60.
    fn redacted_fgs(app: &AppState, now: Instant) -> Vec<ratatui::style::Color> {
        let (w, h) = (160usize, 60usize);
        let mut terminal = Terminal::new(TestBackend::new(w as u16, h as u16)).unwrap();
        terminal.draw(|f| render_at(f, app, now, wall())).unwrap();
        let buf = terminal.backend().buffer();
        let mut out = Vec::new();
        for y in 0..h {
            let row = &buf.content[y * w..(y + 1) * w];
            let text: Vec<&str> = row.iter().map(|c| c.symbol()).collect();
            for x in 0..w.saturating_sub(3) {
                if text[x..x + 3] == ["N", "/", "A"] {
                    out.push(row[x].fg);
                }
            }
        }
        out
    }

    // R13: an outage longer than the gap limit splits the line; samples
    // with no value split it too.
    #[test]
    fn chart_segments_break_at_gaps() {
        let (mut app, _) = app_with(Instant::now(), 4, Duration::from_secs(5), &[], None);
        // Shift the last two samples 60 s later: an outage.
        for d in app.history.iter_mut().skip(2) {
            d.timestamp += Duration::from_secs(60);
        }
        let newest = app.history.back().unwrap().timestamp;
        let x_of = |d: &PowerData| -> f64 {
            120.0 - newest.saturating_duration_since(d.timestamp).as_secs_f64()
        };
        let segs = chart_segments(&app.history, 100, 12.5, x_of, |d| Some(d.solar));
        assert_eq!(segs.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
        let segs = chart_segments(&app.history, 100, 1e9, x_of, |d| {
            (d.solar < 5230.0).then_some(d.solar)
        });
        assert_eq!(segs.iter().map(Vec::len).collect::<Vec<_>>(), [2]);
        assert_eq!(segs[0].last().unwrap().0, x_of(&app.history[1]));
    }

    // Z5: a redacted reading never gets a warning color from its fake 0.
    #[test]
    fn redacted_readings_are_not_warning_colored() {
        let skip = ["grid_voltage", "inverter_voltage", "load_current"];
        let (app, now) = app_with(Instant::now(), 3, Duration::from_secs(5), &skip, None);
        let fgs = redacted_fgs(&app, now);
        assert!(fgs.len() >= 3, "expected redacted cells, got {fgs:?}");
        for fg in fgs {
            assert!(
                fg != ratatui::style::Color::Red && fg != ratatui::style::Color::Rgb(255, 165, 0),
                "warning color {fg:?} on a redacted value"
            );
        }
    }

    // Z4: day/night split needs both halves.
    #[test]
    fn day_night_split_is_redacted_when_one_half_is_missing() {
        let (app, now) = app_with(
            Instant::now(),
            3,
            Duration::from_secs(5),
            &["night_consume"],
            None,
        );
        let text = frame_text(&app, now, 160, 80);
        assert!(!text.contains("100.0/0.0%"), "{text}");
    }

    /// Live app whose solar sensor then goes missing for `gap` seconds.
    fn solar_missing_for(gap: u64) -> (AppState, Instant) {
        let base = Instant::now();
        let (mut app, _) = app_with(base, 24, Duration::from_secs(5), &[], None);
        let last = app.history.back().unwrap().clone();
        let at = last.timestamp + Duration::from_secs(gap);
        let map = states(&app.config, &["solar_production"]);
        let out = snapshot_from_states(&map, &app.config, Some(&last), at);
        app.missing_entities = out.missing;
        app.history.push_back(out.data);
        app.last_fetch = Some(at);
        app.last_update = Some(at);
        (app, at + Duration::from_millis(700))
    }

    // Z6: a missing required sensor is marked while held, then redacted.
    #[test]
    fn missing_required_sensor_is_marked_held_then_redacted() {
        let (app, now) = solar_missing_for(10);
        let text = frame_text(&app, now, 160, 60);
        let solar_row = |t: &str| {
            t.lines()
                .find(|l| l.contains("Solar Production"))
                .unwrap()
                .to_string()
        };
        assert!(solar_row(&text).contains("5.66 kW (held)"), "{text}");

        let (app, now) = solar_missing_for(61);
        let text = frame_text(&app, now, 160, 60);
        assert!(solar_row(&text).contains("N/A"), "{text}");
        assert!(!text.contains("(held)"), "{text}");
    }

    /// Every optional key: unset all of them for a required-only config.
    const OPTIONAL: &[&str] = &[
        "load_current",
        "load_power_factor",
        "essential_power",
        "battery_power",
        "battery_voltage",
        "battery_soc",
        "battery_temp",
        "battery_current",
        "inverter_temp",
        "inverter_voltage",
        "inverter_status",
        "inverter_frequency",
        "dc_transformer_temp",
        "radiator_temp",
        "grid_voltage",
        "grid_ct_power",
        "grid_power_factor",
        "day_battery_charge",
        "day_battery_discharge",
        "day_grid_import",
        "day_grid_export",
        "day_load_energy",
        "day_pv_energy",
        "total_pv_generation",
        "remaining_solar",
        "all_time_energy_usage_peak",
        "all_time_energy_usage_peak_date",
        "all_time_load_peak",
        "all_time_pv_power_peak",
        "all_time_pv_power_peak_date",
        "all_time_pv_yield_peak",
        "all_time_pv_yield_peak_date",
        "daily_pv_power_peak",
        "daily_pv_power_peak_date",
        "night_consume",
        "day_consume",
        "load_energy_yesterday",
        "load_energy_total",
        "pv_forecast_remain",
        "pv_forecast_today",
    ];

    // Unset sensors are hidden: rows, whole cards, the SOC gauge and the
    // battery chart line. Configured but missing ones show N/A.
    #[test]
    fn unset_sensors_are_hidden_and_missing_ones_show_na() {
        let (app, now) = app_with_unset(
            Instant::now(),
            24,
            Duration::from_secs(5),
            &[],
            None,
            BATTERY,
        );
        let text = frame_text(&app, now, 160, 60);
        for gone in ["ESS SOC", "BATTERY", "Battery Power", "━ Battery", "N/A"] {
            assert!(!text.contains(gone), "{gone} still shown\n{text}");
        }
        assert!(app.missing_entities.is_empty());

        let (app, now) = app_with(Instant::now(), 24, Duration::from_secs(5), BATTERY, None);
        let text = frame_text(&app, now, 160, 60);
        for shown in ["ESS SOC", "BATTERY", "Battery Power", "N/A"] {
            assert!(text.contains(shown), "{shown} missing\n{text}");
        }
        assert_eq!(app.missing_entities.len(), BATTERY.len());
    }

    // A required-only config: two gauges, the realtime and load cards, and
    // a chart that gets the rest of the screen.
    #[test]
    fn golden_required_only() {
        let (app, now) = app_with_unset(
            Instant::now(),
            24,
            Duration::from_secs(5),
            &[],
            None,
            OPTIONAL,
        );
        assert!(app.missing_entities.is_empty());
        assert_golden("required_only_120x40", &frame_text(&app, now, 120, 40));
    }

    // R5: the popup says what will actually happen for each error kind.
    #[test]
    fn error_popup_matches_the_failure_kind() {
        use crate::state::{FailureKind, FetchFailure};
        let (mut app, now) = live();
        app.apply(Err(FetchFailure {
            kind: FailureKind::Auth,
            message: "Home Assistant API returned status 401 Unauthorized".into(),
        }));
        let text = frame_text(&app, now, 120, 40);
        assert!(text.contains("AUTHENTICATION FAILED"), "{text}");
        assert!(text.contains("AUTH ERROR"), "{text}");
        assert!(!text.contains("Retrying automatically"), "{text}");

        let (mut app, now) = live();
        app.apply(Err(FetchFailure {
            kind: FailureKind::Network,
            message: "connection refused".into(),
        }));
        app.paused = true;
        let text = frame_text(&app, now, 120, 40);
        assert!(text.contains("CONNECTION ERROR"), "{text}");
        assert!(text.contains("Paused: press r to retry"), "{text}");
        assert!(!text.contains("Retrying automatically"), "{text}");
    }

    #[test]
    fn render_never_panics_at_any_size() {
        let cases = [
            live(),
            app_with(Instant::now(), 0, Duration::from_secs(5), &[], None),
            app_with(Instant::now(), 24, Duration::from_secs(5), BATTERY, None),
        ];
        let widths = (1..=220).step_by(23).chain([59, 60, 61, 79, 80, 81]);
        let heights: Vec<u16> = (1..=80).step_by(9).chain([24, 25, 26]).collect();
        for w in widths {
            for &h in &heights {
                for (app, now) in &cases {
                    let _ = frame_text(app, *now, w, h);
                }
            }
        }
    }
}
