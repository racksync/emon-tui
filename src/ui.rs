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

/// Standard redaction shown for unconfigured/unavailable sensors.
const REDACTED: &str = "******";

/// Gauge label before the first snapshot arrives (`{}` is the icon).
const NO_DATA_LABEL: &str = "{} --";

/// Format an optional sensor reading: runs `f` only when the entity is
/// configured, otherwise yields the standard redaction string.
fn fmt_opt(available: bool, f: impl FnOnce() -> String) -> String {
    if available {
        f()
    } else {
        REDACTED.to_string()
    }
}

/// Filter Home Assistant sentinel states out of a raw status string so
/// "unknown"/"unavailable" are never displayed as if they were real status
/// text. Case-insensitive; unmatched states pass through trimmed.
fn filter_status(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_lowercase().as_str() {
        "" | "unknown" | "unavailable" | "none" | "null" => REDACTED.to_string(),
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

/// Standard two-column row: grey label, bold white value.
fn kv_row<'a>(label: &'a str, value: &'a str) -> Row<'a> {
    kv_row_styled(label, value, theme::value())
}

/// Two-column row with a custom style for the value cell (temperature /
/// voltage / current warnings, date greys).
fn kv_row_styled<'a>(label: &'a str, value: &'a str, value_style: Style) -> Row<'a> {
    Row::new(vec![
        Span::styled(label, theme::label()),
        Span::styled(value, value_style),
    ])
}

/// Three-column row with a trailing dim trend cell.
fn kv_trend_row<'a>(label: &'a str, value: &'a str, trend: &'a str) -> Row<'a> {
    Row::new(vec![
        Span::styled(label, theme::label()),
        Span::styled(value, theme::value()),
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

    // Tables get the height they need (up to 26 rows: 8 for the top cards,
    // 18 for the summary/system cards) as long as the chart keeps 10; the
    // chart takes whatever is left (X2, X3).
    let avail = size.height.saturating_sub(2);
    let fixed = 3 + 3 + 1; // header, gauges, footer
    let tables_h = avail.saturating_sub(fixed + 10).clamp(8, 26);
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
    render_combined_tables(f, app, chunks[2]); // New combined layout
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

    let gauge_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(33),
            Constraint::Percentage(33),
            Constraint::Percentage(34),
        ])
        .margin(0)
        .split(area);

    let solar_val = latest.map(|d| d.solar).unwrap_or(0.0);
    let load_val = latest.map(|d| d.load).unwrap_or(0.0);
    let battery_soc = latest.map(|d| d.battery_soc).unwrap_or(0.0);
    let load_ratio_pct = latest.map(|d| d.load_ratio).unwrap_or(0.0);
    // No snapshot yet: show "--", never a fake live 0 (Z2). SOC is optional:
    // an unavailable sensor is redacted like everywhere else (Z1).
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
        format!("☀️ {REDACTED}")
    } else {
        format!("☀️ {:.1} kW{}", solar_val / 1000.0, held(solar_hold))
    };
    let load_label = if !has_data {
        NO_DATA_LABEL.replace("{}", "🏠")
    } else if load_hold == Hold::Expired {
        format!("🏠 {REDACTED}")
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
        format!("🔋 {REDACTED}")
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
    let battery_segments = chart_segments(&app.history, max_points, max_gap, x_of, chart_battery_w);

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
    let legend = Paragraph::new(Line::from(vec![
        Span::raw(" "),
        Span::styled("━", Style::default().fg(theme::GOLD)),
        Span::styled(" Solar", theme::bold(theme::TEXT)),
        Span::raw("   "),
        Span::styled("━", Style::default().fg(theme::BLUE)),
        Span::styled(" Load", theme::bold(theme::TEXT)),
        Span::raw("   "),
        Span::styled("━", Style::default().fg(theme::GREEN)),
        Span::styled(" Battery", theme::bold(theme::TEXT)),
    ]))
    .alignment(Alignment::Center);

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

fn render_combined_tables(f: &mut Frame, app: &AppState, area: Rect) {
    // Split into two columns
    let columns = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .margin(0)
        .split(area);

    // Card heights (without column headers, just card title + borders):
    // Top row: max(DAILY ENERGY 6 rows, REALTIME 5 rows) + borders(2) = 8 lines
    // Bottom row: max(LIFETIME 1 row, SYSTEM STATUS 11 rows) + borders(2) = 13 lines
    // Both cards in the same horizontal row get equal height

    // Left column: DAILY ENERGY TOTALS (top) + LIFETIME & ADDITIONAL (bottom)
    let left_sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(8), Constraint::Min(0)])
        .margin(0)
        .split(columns[0]);

    // Right column: REALTIME POWER (top) + SYSTEM STATUS (bottom)
    let right_sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(8), Constraint::Min(0)])
        .margin(0)
        .split(columns[1]);

    // Render all four sections
    render_daily_energy_compact(f, app, left_sections[0]);
    render_summary_stats(f, app, left_sections[1]);
    render_realtime_power(f, app, right_sections[0]);
    render_system_status(f, app, right_sections[1]);
}

fn render_realtime_power(f: &mut Frame, app: &AppState, area: Rect) {
    let latest = app.history.back();

    let battery_power = latest.map(|d| d.battery_power).unwrap_or(0.0);
    let battery_voltage = latest.map(|d| d.battery_voltage).unwrap_or(0.0);

    let live = |v: f64, h: Hold| h.is_live().then_some(v);
    let solar_trend = get_power_trend(&app.history, |d| live(d.solar, d.holds.solar));
    let load_trend = get_power_trend(&app.history, |d| live(d.load, d.holds.load));
    let grid_import_trend =
        get_power_trend(&app.history, |d| live(d.grid_import, d.holds.grid_import));
    let grid_export_trend =
        get_power_trend(&app.history, |d| live(d.grid_export, d.holds.grid_export));
    let battery_trend = get_power_trend(&app.history, chart_battery_w);

    // Check if battery is floating
    let is_floating = is_battery_floating(app, battery_voltage, battery_power);

    // "--" before the first snapshot (Z2); "(held)"/"******" for a missing
    // required sensor (Z6).
    let solar_val_str = required_kw(latest, solar_of);
    let load_val_str = required_kw(latest, load_of);
    let grid_import_str = required_kw(latest, grid_import_of);
    let grid_export_str = required_kw(latest, grid_export_of);

    let battery_power_available = latest.map(|d| d.available.battery_power).unwrap_or(false);
    let battery_power_str = fmt_opt(battery_power_available, || {
        format_battery_power(battery_power, is_floating)
    });

    let main_table = Table::new(
        vec![
            kv_trend_row("  Solar Production", &solar_val_str, solar_trend),
            kv_trend_row("  Load Consumption", &load_val_str, load_trend),
            kv_trend_row("  Grid Import", &grid_import_str, grid_import_trend),
            kv_trend_row("  Grid Export", &grid_export_str, grid_export_trend),
            kv_trend_row("  Battery Power", &battery_power_str, battery_trend),
        ],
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

    f.render_widget(main_table, area);
}

fn render_system_status(f: &mut Frame, app: &AppState, area: Rect) {
    let latest = app.history.back();

    let battery_voltage = latest.map(|d| d.battery_voltage).unwrap_or(0.0);
    let battery_power = latest.map(|d| d.battery_power).unwrap_or(0.0);
    let battery_temp = latest.map(|d| d.battery_temp).unwrap_or(0.0);
    let battery_current = latest.map(|d| d.battery_current).unwrap_or(0.0);
    let load_current = latest.map(|d| d.load_current).unwrap_or(0.0);
    let load_power_factor = latest.map(|d| d.load_power_factor).unwrap_or(0.0);
    let grid_power_factor = latest.map(|d| d.grid_power_factor).unwrap_or(0.0);
    let inverter_temp = latest.map(|d| d.inverter_temp).unwrap_or(0.0);
    let inverter_voltage = latest.map(|d| d.inverter_voltage).unwrap_or(0.0);
    // The raw HA state is filtered so "unknown"/"unavailable" never show up
    // as if they were a real inverter status.
    let inverter_status = filter_status(
        latest
            .map(|d| d.inverter_status.as_str())
            .unwrap_or("Unknown"),
    );
    let grid_voltage = latest.map(|d| d.grid_voltage).unwrap_or(0.0);
    let inverter_freq = latest.map(|d| d.inverter_frequency).unwrap_or(0.0);
    let dc_trans_temp = latest.map(|d| d.dc_transformer_temp).unwrap_or(0.0);
    let radiator_temp = latest.map(|d| d.radiator_temp).unwrap_or(0.0);

    let battery_soc_value = battery_soc(latest);
    let battery_soc_available = latest.map(|d| d.available.battery_soc).unwrap_or(false);

    // Calculate remaining battery capacity if battery_capacity_kwh is configured
    // Remaining kWh is already in the SOC gauge; the card keeps the % so it
    // fits the narrow column (X4).
    let battery_soc_str = fmt_opt(battery_soc_available, || {
        format!("{:.1}%", battery_soc_value)
    });

    // Check if battery is floating
    let is_floating = is_battery_floating(app, battery_voltage, battery_power);

    let battery_voltage_available = latest.map(|d| d.available.battery_voltage).unwrap_or(false);
    let battery_voltage_str = fmt_opt(battery_voltage_available, || {
        if is_floating {
            format!("{:.1} V 🟢FLOAT", battery_voltage)
        } else {
            format!("{:.1} V", battery_voltage)
        }
    });

    let battery_current_available = latest.map(|d| d.available.battery_current).unwrap_or(false);
    let battery_current_str = fmt_opt(battery_current_available, || {
        format!("{:.1} A", battery_current)
    });
    let load_current_available = latest.map(|d| d.available.load_current).unwrap_or(false);
    let load_current_str = fmt_opt(load_current_available, || format!("{:.1} A", load_current));
    let load_power_str = required_kw(latest, load_of);
    let load_power_factor_available = latest
        .map(|d| d.available.load_power_factor)
        .unwrap_or(false);
    let load_power_factor_str = fmt_opt(load_power_factor_available, || {
        format!("{:.2}", load_power_factor)
    });
    let grid_power_factor_available = latest
        .map(|d| d.available.grid_power_factor)
        .unwrap_or(false);
    let grid_power_factor_str = fmt_opt(grid_power_factor_available, || {
        format!("{:.2}", grid_power_factor)
    });

    let battery_temp_available = latest.map(|d| d.available.battery_temp).unwrap_or(false);
    let battery_temp_str = fmt_opt(battery_temp_available, || format!("{:.1} °C", battery_temp));
    let inverter_temp_available = latest.map(|d| d.available.inverter_temp).unwrap_or(false);
    let inverter_temp_str = fmt_opt(inverter_temp_available, || {
        format!("{:.1} °C", inverter_temp)
    });
    let inverter_voltage_available = latest
        .map(|d| d.available.inverter_voltage)
        .unwrap_or(false);
    let inverter_voltage_str = fmt_opt(inverter_voltage_available, || {
        format!("{:.1} V", inverter_voltage)
    });

    let grid_voltage_available = latest.map(|d| d.available.grid_voltage).unwrap_or(false);
    let grid_voltage_str = fmt_opt(grid_voltage_available, || format!("{:.1} V", grid_voltage));
    let inverter_freq_available = latest
        .map(|d| d.available.inverter_frequency)
        .unwrap_or(false);
    let inverter_freq_str = fmt_opt(inverter_freq_available, || {
        format!("{:.1} Hz", inverter_freq)
    });
    let dc_trans_temp_available = latest
        .map(|d| d.available.dc_transformer_temp)
        .unwrap_or(false);
    let dc_trans_temp_str = fmt_opt(dc_trans_temp_available, || {
        format!("{:.1} °C", dc_trans_temp)
    });
    let radiator_temp_available = latest.map(|d| d.available.radiator_temp).unwrap_or(false);
    let radiator_temp_str = fmt_opt(radiator_temp_available, || {
        format!("{:.1} °C", radiator_temp)
    });

    // Warning colors judge real readings only: a redacted "******" stays
    // neutral instead of e.g. red for a fake 0 V (Z5).
    let warn = |available: bool, color: Color| -> Color {
        if available {
            color
        } else {
            Color::White
        }
    };

    // Helper function to get temperature color (white for normal, only warn on high temps)
    let get_temp_color = |temp: f64| -> Color {
        if temp >= 35.0 {
            Color::Rgb(255, 165, 0) // Orange for high temp
        } else {
            Color::White // White for normal temps
        }
    };

    // Helper function to get AC voltage color (white for normal, only warn on low voltage)
    let get_voltage_color = |voltage: f64| -> Color {
        if voltage < 210.0 {
            Color::Red // Red for critical low
        } else if voltage < 220.0 {
            Color::Rgb(255, 165, 0) // Orange for low voltage
        } else {
            Color::White // White for normal voltage
        }
    };

    // Helper function to get current color (white for normal, warn on high current)
    let get_current_color = |current: f64| -> Color {
        if current >= 100.0 {
            Color::Red // Red for very high current
        } else if current >= 80.0 {
            Color::Rgb(255, 165, 0) // Orange for high current
        } else {
            Color::White // White for normal current
        }
    };

    // Split area into 2x2 grid
    let vertical_chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(area);

    let top_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(vertical_chunks[0]);

    let bottom_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(vertical_chunks[1]);

    // Top-left: BATTERY
    let battery_table = Table::new(
        vec![
            kv_row("  SOC", &battery_soc_str),
            kv_row("  Voltage", &battery_voltage_str),
            kv_row("  Current", &battery_current_str),
            kv_row_styled(
                "  Temperature",
                &battery_temp_str,
                theme::bold(warn(battery_temp_available, get_temp_color(battery_temp))),
            ),
        ],
        &[Constraint::Length(14), Constraint::Min(0)],
    )
    .block(card(" BATTERY ", theme::ACCENT, theme::ACCENT))
    .column_spacing(3);

    // Top-right: LOAD
    let load_table = Table::new(
        vec![
            kv_row("  Power", &load_power_str),
            kv_row_styled(
                "  Voltage",
                &inverter_voltage_str,
                theme::bold(warn(
                    inverter_voltage_available,
                    get_voltage_color(inverter_voltage),
                )),
            ),
            kv_row_styled(
                "  Current",
                &load_current_str,
                theme::bold(warn(
                    load_current_available,
                    get_current_color(load_current),
                )),
            ),
            kv_row("  Power Factor", &load_power_factor_str),
        ],
        &[Constraint::Length(15), Constraint::Min(0)],
    )
    .block(card(" LOAD ", theme::BLUE, theme::BLUE))
    .column_spacing(3);

    // Bottom-left: GRID
    let grid_table = Table::new(
        vec![
            kv_row_styled(
                "  Voltage",
                &grid_voltage_str,
                theme::bold(warn(
                    grid_voltage_available,
                    get_voltage_color(grid_voltage),
                )),
            ),
            kv_row("  Frequency", &inverter_freq_str),
            kv_row("  Power Factor", &grid_power_factor_str),
        ],
        &[Constraint::Length(15), Constraint::Min(0)],
    )
    .block(card(
        " GRID ",
        Color::Rgb(100, 255, 150),
        Color::Rgb(100, 255, 150),
    ))
    .column_spacing(3);

    // Bottom-right: INVERTER
    let inverter_table = Table::new(
        vec![
            kv_row("  Status", &inverter_status),
            kv_row_styled(
                "  Temperature",
                &inverter_temp_str,
                theme::bold(warn(inverter_temp_available, get_temp_color(inverter_temp))),
            ),
            kv_row_styled(
                "  AC Temp",
                &radiator_temp_str,
                theme::bold(warn(radiator_temp_available, get_temp_color(radiator_temp))),
            ),
            kv_row_styled(
                "  DC Combiner",
                &dc_trans_temp_str,
                theme::bold(warn(dc_trans_temp_available, get_temp_color(dc_trans_temp))),
            ),
        ],
        &[Constraint::Length(14), Constraint::Min(0)],
    )
    .block(card(
        " INVERTER ",
        Color::Rgb(255, 200, 100),
        Color::Rgb(255, 200, 100),
    ))
    .column_spacing(3);

    // Render all 4 tables
    f.render_widget(battery_table, top_chunks[0]);
    f.render_widget(load_table, top_chunks[1]);
    f.render_widget(grid_table, bottom_chunks[0]);
    f.render_widget(inverter_table, bottom_chunks[1]);
}

fn render_daily_energy_compact(f: &mut Frame, app: &AppState, area: Rect) {
    let latest = app.history.back();

    let day_pv = latest.map(|d| d.day_pv_energy).unwrap_or(0.0);
    let day_pv_available = latest.map(|d| d.available.day_pv_energy).unwrap_or(false);
    let day_load = latest.map(|d| d.day_load_energy).unwrap_or(0.0);
    let day_load_available = latest.map(|d| d.available.day_load_energy).unwrap_or(false);
    let day_bat_charge = latest.map(|d| d.day_battery_charge).unwrap_or(0.0);
    let day_bat_charge_available = latest
        .map(|d| d.available.day_battery_charge)
        .unwrap_or(false);
    let day_bat_discharge = latest.map(|d| d.day_battery_discharge).unwrap_or(0.0);
    let day_bat_discharge_available = latest
        .map(|d| d.available.day_battery_discharge)
        .unwrap_or(false);
    let day_grid_import = latest.map(|d| d.day_grid_import).unwrap_or(0.0);
    let day_grid_import_available = latest.map(|d| d.available.day_grid_import).unwrap_or(false);
    let day_grid_export = latest.map(|d| d.day_grid_export).unwrap_or(0.0);
    let day_grid_export_available = latest.map(|d| d.available.day_grid_export).unwrap_or(false);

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
    let items = [
        ("PV Generation", day_pv, day_pv_available, theme::GOLD),
        (
            "Load Consumption",
            day_load,
            day_load_available,
            theme::BLUE,
        ),
        (
            "Battery Charge",
            day_bat_charge,
            day_bat_charge_available,
            theme::GREEN,
        ),
        (
            "Battery Discharge",
            day_bat_discharge,
            day_bat_discharge_available,
            Color::Rgb(255, 165, 0),
        ),
        (
            "Grid Import",
            day_grid_import,
            day_grid_import_available,
            Color::Rgb(255, 100, 100),
        ),
        (
            "Grid Export",
            day_grid_export,
            day_grid_export_available,
            theme::ACCENT,
        ),
    ];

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
        let percentage = if *available {
            (value / max_scale) * 100.0
        } else {
            0.0
        };
        let value_str = fmt_opt(*available, || format!("{:>6.2} kWh", value));

        // Render label (right-aligned) with dimmed color for better hierarchy
        if label_width > 0 {
            let label_area = Rect::new(inner.x, y, label_width, bar_height);
            let label_text = Paragraph::new(format!("{:>18} │", label)).style(theme::label());
            f.render_widget(label_text, label_area);
        }

        // Render value with bright color
        if value_width > 0 {
            let value_area = Rect::new(inner.x + label_width + 1, y, value_width, bar_height);
            let value_text = Paragraph::new(value_str).style(theme::value());
            f.render_widget(value_text, value_area);
        }

        // Render percentage in dimmed color. A non-finite percentage (bad
        // max_daily_energy) renders as the redaction, never "inf%"/"NaN%".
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
                REDACTED.to_string()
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

fn render_summary_stats(f: &mut Frame, app: &AppState, area: Rect) {
    let latest = app.history.back();

    // Get values and availability
    let total_pv_gen = latest.map(|d| d.total_pv_generation).unwrap_or(0.0);
    let total_pv_gen_available = latest
        .map(|d| d.available.total_pv_generation)
        .unwrap_or(false);

    let all_time_energy_peak = latest.map(|d| d.all_time_energy_usage_peak).unwrap_or(0.0);
    let all_time_energy_peak_available = latest
        .map(|d| d.available.all_time_energy_usage_peak)
        .unwrap_or(false);
    let all_time_energy_peak_date_available = latest
        .map(|d| d.available.all_time_energy_usage_peak_date)
        .unwrap_or(false);

    let all_time_load_peak = latest.map(|d| d.all_time_load_peak).unwrap_or(0.0);
    let all_time_load_peak_available = latest
        .map(|d| d.available.all_time_load_peak)
        .unwrap_or(false);

    let all_time_pv_power_peak = latest.map(|d| d.all_time_pv_power_peak).unwrap_or(0.0);
    let all_time_pv_power_peak_available = latest
        .map(|d| d.available.all_time_pv_power_peak)
        .unwrap_or(false);
    let all_time_pv_power_peak_date_available = latest
        .map(|d| d.available.all_time_pv_power_peak_date)
        .unwrap_or(false);

    let all_time_pv_yield_peak = latest.map(|d| d.all_time_pv_yield_peak).unwrap_or(0.0);
    let all_time_pv_yield_peak_available = latest
        .map(|d| d.available.all_time_pv_yield_peak)
        .unwrap_or(false);
    let all_time_pv_yield_peak_date_available = latest
        .map(|d| d.available.all_time_pv_yield_peak_date)
        .unwrap_or(false);

    let daily_pv_power_peak = latest.map(|d| d.daily_pv_power_peak).unwrap_or(0.0);
    let daily_pv_power_peak_available = latest
        .map(|d| d.available.daily_pv_power_peak)
        .unwrap_or(false);
    let daily_pv_power_peak_date_available = latest
        .map(|d| d.available.daily_pv_power_peak_date)
        .unwrap_or(false);

    let load_ratio = latest.map(|d| d.load_ratio).unwrap_or(0.0);
    let night_consume = latest.map(|d| d.night_consume).unwrap_or(0.0);
    let night_consume_available = latest.map(|d| d.available.night_consume).unwrap_or(false);

    let pv_forecast_remain = latest.map(|d| d.pv_forecast_remain).unwrap_or(0.0);
    let pv_forecast_remain_available = latest
        .map(|d| d.available.pv_forecast_remain)
        .unwrap_or(false);
    let pv_forecast_today = latest.map(|d| d.pv_forecast_today).unwrap_or(0.0);
    let pv_forecast_today_available = latest
        .map(|d| d.available.pv_forecast_today)
        .unwrap_or(false);

    let load_energy_yesterday = latest.map(|d| d.load_energy_yesterday).unwrap_or(0.0);
    let load_energy_yesterday_available = latest
        .map(|d| d.available.load_energy_yesterday)
        .unwrap_or(false);
    let load_energy_total = latest.map(|d| d.load_energy_total).unwrap_or(0.0);
    let load_energy_total_available = latest
        .map(|d| d.available.load_energy_total)
        .unwrap_or(false);

    let day_consume = latest.map(|d| d.day_consume).unwrap_or(0.0);
    let day_consume_available = latest.map(|d| d.available.day_consume).unwrap_or(false);

    // Format all strings beforehand to avoid lifetime issues. Peak dates are
    // shown only in their dedicated rows below, never appended to the value.
    let total_pv_str = fmt_opt(total_pv_gen_available, || {
        format!("{:.2} kWh", total_pv_gen)
    });
    let energy_peak_str = fmt_opt(all_time_energy_peak_available, || {
        format!("{:.2} kWh", all_time_energy_peak)
    });
    let load_peak_str = fmt_opt(all_time_load_peak_available, || {
        format!("{:.2} kW", all_time_load_peak / 1000.0)
    });
    let pv_power_peak_str = fmt_opt(all_time_pv_power_peak_available, || {
        format!("{:.2} kW", all_time_pv_power_peak / 1000.0)
    });
    let pv_yield_peak_str = fmt_opt(all_time_pv_yield_peak_available, || {
        format!("{:.2} kWh", all_time_pv_yield_peak)
    });
    let daily_pv_peak_str = fmt_opt(daily_pv_power_peak_available, || {
        format!("{:.2} kW", daily_pv_power_peak / 1000.0)
    });

    let load_ratio_str = match latest.map(|d| d.holds.load) {
        None | Some(Hold::Expired) => REDACTED.to_string(),
        Some(_) => format!("{:.1}%", load_ratio),
    };

    // Calculate day/night consumption with ratios
    let total_day_night = day_consume + night_consume;
    let day_ratio = if total_day_night > 0.0 {
        (day_consume / total_day_night) * 100.0
    } else {
        0.0
    };
    let night_ratio = if total_day_night > 0.0 {
        (night_consume / total_day_night) * 100.0
    } else {
        0.0
    };
    // Both halves are needed; one alone would print a fake 0 and 100/0 (Z4).
    let day_night_ok = day_consume_available && night_consume_available;
    let day_night_consume_str = fmt_opt(day_night_ok, || {
        format!("{:.1}/{:.1} kWh", day_consume, night_consume)
    });
    let day_night_pct_str = if day_night_ok {
        format!("{:.0}% / {:.0}%", day_ratio, night_ratio)
    } else {
        String::new()
    };

    let pv_forecast_today_str = fmt_opt(pv_forecast_today_available, || {
        format!("{:.2} kWh", pv_forecast_today)
    });
    let pv_forecast_remain_str = fmt_opt(pv_forecast_remain_available, || {
        format!("{:.2} kWh", pv_forecast_remain)
    });
    let load_energy_yesterday_str = fmt_opt(load_energy_yesterday_available, || {
        format!("{:.2} kWh", load_energy_yesterday)
    });
    let load_energy_total_str = fmt_opt(load_energy_total_available, || {
        format!("{:.2} kWh", load_energy_total)
    });

    // Peak dates for the dedicated date rows.
    let pv_power_peak_date_str = if all_time_pv_power_peak_date_available {
        latest
            .map(|d| d.all_time_pv_power_peak_date.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let pv_yield_peak_date_str = if all_time_pv_yield_peak_date_available {
        latest
            .map(|d| d.all_time_pv_yield_peak_date.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let daily_pv_power_peak_date_str = if daily_pv_power_peak_date_available {
        latest
            .map(|d| d.daily_pv_power_peak_date.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };
    let energy_peak_date_str = if all_time_energy_peak_date_available {
        latest
            .map(|d| d.all_time_energy_usage_peak_date.clone())
            .unwrap_or_default()
    } else {
        String::new()
    };

    // One row per figure; a peak's date sits beside its value, so the card
    // needs 12 rows instead of 21 (X3). Section rules are kept only when
    // there is room, and rows that do not fit end in a "+N more" line.
    let groups: [&[(&str, &str, &str)]; 5] = [
        &[
            ("Total PV Generated", &total_pv_str, ""),
            (
                "PV Peak, All-Time",
                &pv_power_peak_str,
                &pv_power_peak_date_str,
            ),
            ("PV Yield Peak", &pv_yield_peak_str, &pv_yield_peak_date_str),
            (
                "PV Peak, Today",
                &daily_pv_peak_str,
                &daily_pv_power_peak_date_str,
            ),
        ],
        &[
            ("Load Peak, All-Time", &load_peak_str, ""),
            ("Load Ratio", &load_ratio_str, ""),
            ("Yesterday Load", &load_energy_yesterday_str, ""),
            ("Total Load", &load_energy_total_str, ""),
        ],
        &[("Energy Peak", &energy_peak_str, &energy_peak_date_str)],
        &[("Day/Night Use", &day_night_consume_str, &day_night_pct_str)],
        &[
            ("PV Forecast Today", &pv_forecast_today_str, ""),
            ("PV Forecast Left", &pv_forecast_remain_str, ""),
        ],
    ];
    let inner_rows = area.height.saturating_sub(2) as usize;
    let rows = summary_rows(&groups, inner_rows);

    let table = Table::new(
        rows,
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
fn summary_rows<'a>(groups: &[&[(&'a str, &'a str, &'a str)]], max_rows: usize) -> Vec<Row<'a>> {
    let data: usize = groups.iter().map(|g| g.len()).sum();
    let with_rules = data + groups.len().saturating_sub(1) <= max_rows;
    let mut rows = Vec::new();
    for (gi, group) in groups.iter().enumerate() {
        if with_rules && gi > 0 {
            rows.push(divider_row());
        }
        for (label, value, extra) in group.iter() {
            rows.push(Row::new(vec![
                Span::styled(*label, theme::label()),
                Span::styled(*value, theme::value()),
                Span::styled(*extra, theme::dim()),
            ]));
        }
    }
    if rows.len() > max_rows {
        let keep = max_rows.saturating_sub(1);
        let hidden = groups
            .iter()
            .flat_map(|g| g.iter())
            .count()
            .saturating_sub(keep);
        rows.truncate(keep);
        if max_rows > 0 {
            rows.push(Row::new(vec![format!("+{hidden} more rows")]).style(theme::dim()));
        }
    }
    rows
}

/// Display text for a required sensor's power: "--" before any data,
/// "******" once expired, and a "(held)" marker while a last-good value is
/// shown in place of a missing reading (Z6).
fn required_kw(latest: Option<&PowerData>, get: fn(&PowerData) -> (f64, Hold)) -> String {
    match latest.map(get) {
        None => "--".to_string(),
        Some((_, Hold::Expired)) => REDACTED.to_string(),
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
        let mut config = crate::config::example_config();
        if let Some(h) = history_duration {
            config.home_assistant.history_duration = Some(h.to_string());
        }
        let mut app = AppState::new(config, None);
        let mut prev = None;
        let mut last = base;
        for i in 0..points {
            last = base + step * i;
            let mut map = states(&app.config, skip);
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

    /// Foreground colors of every redacted value ("******") shown in a
    /// system-status card at 160x60.
    fn redacted_fgs(app: &AppState, now: Instant) -> Vec<ratatui::style::Color> {
        let (w, h) = (160usize, 60usize);
        let mut terminal = Terminal::new(TestBackend::new(w as u16, h as u16)).unwrap();
        terminal.draw(|f| render_at(f, app, now, wall())).unwrap();
        let buf = terminal.backend().buffer();
        let mut out = Vec::new();
        for y in 0..h {
            let row = &buf.content[y * w..(y + 1) * w];
            let text: Vec<&str> = row.iter().map(|c| c.symbol()).collect();
            for x in 0..w.saturating_sub(6) {
                if text[x..x + 6].iter().all(|s| *s == "*") {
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
        assert!(solar_row(&text).contains("******"), "{text}");
        assert!(!text.contains("(held)"), "{text}");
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
