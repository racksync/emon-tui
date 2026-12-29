use anyhow::{Context, Result};
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

/// Token placeholder shipped in `config.toml.example`. A test checks that
/// the default template carries exactly this value.
const PLACEHOLDER_TOKEN: &str = "your_long_lived_access_token_here";

/// Default config written on first run. Single source of truth with the
/// example file, so the two can never drift apart.
const DEFAULT_CONFIG_TEMPLATE: &str = include_str!("../config.toml.example");

/// Upper bound for the history window (48 hours). Larger values size the
/// ring buffer into multi-TB territory, and an allocation that large aborts
/// without unwinding — skipping terminal restoration entirely.
const MAX_HISTORY_SECONDS: usize = 48 * 60 * 60;

/// Upper bound for `fetch_interval_seconds` (24 hours).
const MAX_FETCH_INTERVAL_SECONDS: u64 = 86_400;

/// Upper bound for `max_solar_power` (1 MW). Anything larger is almost
/// certainly a milliwatts typo, and it makes the chart Y-axis build millions
/// of labels per frame.
const MAX_SOLAR_POWER_WATTS: f64 = 1_000_000.0;

/// True when an optional entity id is configured (present and not blank).
/// An unset sensor is not fetched and its row is hidden.
pub fn entity_set(id: &Option<String>) -> bool {
    id.as_deref().is_some_and(|i| !i.trim().is_empty())
}

#[derive(Debug, Deserialize, Clone)]
pub struct Config {
    pub home_assistant: HomeAssistantConfig,
}

impl Config {
    /// Trim stray whitespace from string fields in place, so the runtime uses
    /// the same values `validate()` checks. A trailing space in `url` would
    /// otherwise pass validation but break every HTTP request.
    fn normalize(&mut self) {
        let ha = &mut self.home_assistant;
        ha.url = ha.url.trim().to_string();
        ha.token = ha.token.trim().to_string();
        if let Some(tz) = &mut ha.timezone {
            *tz = tz.trim().to_string();
        }
        if let Some(duration) = &mut ha.history_duration {
            *duration = duration.trim().to_string();
        }
    }

    /// Validate the configuration at startup, before entering raw mode.
    ///
    /// Rules:
    /// - `home_assistant.url` must be non-empty and start with `http://` or `https://`.
    /// - `home_assistant.token` must be non-empty and not the placeholder from
    ///   the default config template.
    /// - `home_assistant.history_duration`, if present, must parse via
    ///   `parse_duration` to a non-zero number of seconds, at most 48 hours.
    /// - `home_assistant.history_seconds` (deprecated), if present, must be
    ///   non-zero and at most 48 hours.
    /// - `home_assistant.fetch_interval_seconds`, if present, must be at most
    ///   24 hours (0 = realtime stays valid).
    /// - `home_assistant.max_solar_power`, if present, must be finite,
    ///   positive, and at most 1 MW.
    /// - `home_assistant.max_daily_energy`, `battery_capacity_kwh`, and
    ///   `battery_float_voltage`, if present, must be finite and positive.
    /// - `home_assistant.timezone`, if present, must be a valid IANA name.
    pub fn validate(&self) -> Result<()> {
        let ha = &self.home_assistant;

        let url = ha.url.trim();
        if url.is_empty() {
            anyhow::bail!(
                "config error: home_assistant.url is empty - set your Home Assistant URL (e.g. http://homeassistant.local:8123)"
            );
        }
        check_url(url)?;

        for (key, id) in [
            ("solar_production", &ha.entities.solar_production),
            ("grid_import", &ha.entities.grid_import),
            ("grid_export", &ha.entities.grid_export),
            ("load_consumption", &ha.entities.load_consumption),
        ] {
            if id.trim().is_empty() {
                anyhow::bail!(
                    "config error: home_assistant.entities.{key} is empty - it is required; set the entity id of that sensor"
                );
            }
        }

        if ha.token.trim().is_empty() {
            anyhow::bail!(
                "config error: home_assistant.token is empty - set a long-lived access token"
            );
        }
        if ha.token.trim() == PLACEHOLDER_TOKEN {
            anyhow::bail!(
                "config error: home_assistant.token is still the default placeholder - set a real long-lived access token (create one in Home Assistant under Profile > Security)"
            );
        }

        if let Some(duration_str) = &ha.history_duration {
            if !duration_str.trim().is_empty() {
                match parse_duration(duration_str) {
                    None => anyhow::bail!(
                        "config error: home_assistant.history_duration '{}' is invalid - use a value like \"180s\", \"3m\", or \"1h\"",
                        duration_str
                    ),
                    // A zero-length window would empty the history buffer on
                    // every tick, leaving the chart permanently blank.
                    Some(0) => anyhow::bail!(
                        "config error: home_assistant.history_duration '{}' is zero - use a positive duration like \"180s\", \"3m\", or \"1h\"",
                        duration_str
                    ),
                    // Beyond 48h the ring buffer capacity explodes into an
                    // allocation abort that skips terminal restoration.
                    Some(seconds) if seconds > MAX_HISTORY_SECONDS => anyhow::bail!(
                        "config error: home_assistant.history_duration '{}' exceeds the 48 hour maximum - use \"48h\" or less",
                        duration_str
                    ),
                    Some(_) => {}
                }
            }
        }

        if let Some(seconds) = ha.history_seconds {
            if seconds == 0 {
                anyhow::bail!(
                    "config error: home_assistant.history_seconds is zero - use a positive value, or switch to history_duration (e.g. \"3m\")"
                );
            }
            if seconds > MAX_HISTORY_SECONDS {
                anyhow::bail!(
                    "config error: home_assistant.history_seconds {} exceeds the 48 hour maximum ({} seconds) - use a smaller value, or switch to history_duration (e.g. \"48h\")",
                    seconds,
                    MAX_HISTORY_SECONDS
                );
            }
        }

        if let Some(interval) = ha.fetch_interval_seconds {
            if interval > MAX_FETCH_INTERVAL_SECONDS {
                anyhow::bail!(
                    "config error: home_assistant.fetch_interval_seconds {} exceeds the 24 hour maximum ({} seconds)",
                    interval,
                    MAX_FETCH_INTERVAL_SECONDS
                );
            }
        }

        if let Some(watts) = ha.max_solar_power {
            if !watts.is_finite() || watts <= 0.0 {
                anyhow::bail!(
                    "config error: home_assistant.max_solar_power {} must be a finite positive number of Watts",
                    watts
                );
            }
            if watts > MAX_SOLAR_POWER_WATTS {
                anyhow::bail!(
                    "config error: home_assistant.max_solar_power {} exceeds the 1 MW ({} W) maximum - the value is in Watts",
                    watts,
                    MAX_SOLAR_POWER_WATTS
                );
            }
        }

        if let Some(kwh) = ha.max_daily_energy {
            if !kwh.is_finite() || kwh <= 0.0 {
                anyhow::bail!(
                    "config error: home_assistant.max_daily_energy {} must be a finite positive number of kWh",
                    kwh
                );
            }
        }

        if let Some(kwh) = ha.battery_capacity_kwh {
            if !kwh.is_finite() || kwh <= 0.0 {
                anyhow::bail!(
                    "config error: home_assistant.battery_capacity_kwh {} must be a finite positive number of kWh",
                    kwh
                );
            }
        }

        if let Some(volts) = ha.battery_float_voltage {
            if !volts.is_finite() || volts <= 0.0 {
                anyhow::bail!(
                    "config error: home_assistant.battery_float_voltage {} must be a finite positive number of Volts",
                    volts
                );
            }
        }

        if let Some(tz) = &ha.timezone {
            let tz = tz.trim();
            if !tz.is_empty() && tz.parse::<chrono_tz::Tz>().is_err() {
                anyhow::bail!(
                    "config error: home_assistant.timezone '{}' is not a valid IANA timezone (e.g. \"Asia/Bangkok\")",
                    tz
                );
            }
        }

        Ok(())
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct HomeAssistantConfig {
    pub url: String,
    pub token: String,
    pub entities: Entities,
    pub max_solar_power: Option<f64>,
    pub battery_float_voltage: Option<f64>,
    pub battery_capacity_kwh: Option<f64>,
    #[serde(default)]
    pub history_duration: Option<String>,
    #[serde(default)]
    pub history_seconds: Option<usize>, // Deprecated, kept for backward compatibility
    pub timezone: Option<String>,
    pub max_daily_energy: Option<f64>,
    pub fetch_interval_seconds: Option<u64>,
}

impl HomeAssistantConfig {
    /// Fetch interval in milliseconds: `Some(0)` = realtime (~100ms),
    /// `Some(n)` = n seconds, `None` = 5 second default.
    pub fn fetch_interval_ms(&self) -> u64 {
        match self.fetch_interval_seconds {
            Some(0) => 100,
            Some(s) => s.saturating_mul(1000),
            None => 5000,
        }
    }

    /// The configured display timezone, falling back to Asia/Bangkok when
    /// unset or unparseable.
    pub fn timezone(&self) -> chrono_tz::Tz {
        self.timezone
            .as_deref()
            .and_then(|s| s.parse::<chrono_tz::Tz>().ok())
            .unwrap_or(chrono_tz::Asia::Bangkok)
    }

    /// Maximum solar power in Watts for gauge/chart scaling (default 18 kW).
    pub fn max_solar_watts(&self) -> f64 {
        self.max_solar_power.unwrap_or(18000.0)
    }

    /// Parse history_duration (e.g., "180s", "3m", "1h") and return seconds
    /// Falls back to history_seconds if history_duration is not set
    pub fn get_history_seconds(&self) -> usize {
        // Try history_duration first
        if let Some(duration_str) = &self.history_duration {
            if let Some(seconds) = parse_duration(duration_str) {
                return seconds;
            }
        }

        // Fall back to history_seconds for backward compatibility
        self.history_seconds.unwrap_or(120)
    }

    /// Get formatted display string for history duration
    /// Returns user-defined format (e.g., "3m", "1h") or falls back to seconds format
    pub fn get_history_duration_display(&self) -> String {
        // If history_duration is set, format it for display
        if let Some(duration_str) = &self.history_duration {
            return format_duration_display(duration_str);
        }

        // Fall back to history_seconds format
        let seconds = self.history_seconds.unwrap_or(120);
        format!("{}s", seconds)
    }
}

/// Format duration string for display
/// Converts "3m" -> "3min", "1h" -> "1h", "180s" -> "180s"
fn format_duration_display(duration_str: &str) -> String {
    let duration_str = duration_str.trim();

    if duration_str.is_empty() {
        return "120s".to_string();
    }

    // Find where the unit starts (first non-digit character)
    let split_pos = match duration_str
        .chars()
        .position(|c| !c.is_ascii_digit() && c != '.')
    {
        Some(pos) => pos,
        None => return duration_str.to_string(),
    };

    let (number_str, unit_str) = duration_str.split_at(split_pos);

    // Map unit to display format
    let display_unit = match unit_str.to_lowercase().as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" => "s",
        "m" | "min" | "mins" | "minute" | "minutes" => "min",
        "h" | "hr" | "hrs" | "hour" | "hours" => "h",
        _ => unit_str,
    };

    format!("{}{}", number_str, display_unit)
}

/// Parse duration string like "180s", "3m", "1h" into seconds
fn parse_duration(duration_str: &str) -> Option<usize> {
    let duration_str = duration_str.trim();

    if duration_str.is_empty() {
        return None;
    }

    // Find where the unit starts (first non-digit character)
    let split_pos = duration_str
        .chars()
        .position(|c| !c.is_ascii_digit() && c != '.')?;

    let (number_str, unit_str) = duration_str.split_at(split_pos);
    let number: f64 = number_str.parse().ok()?;

    let multiplier = match unit_str.to_lowercase().as_str() {
        "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
        "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
        "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
        _ => return None,
    };

    Some((number * multiplier) as usize)
}
#[derive(Debug, Deserialize, Clone)]
pub struct Entities {
    // Core power sensors
    pub solar_production: String,
    pub grid_import: String,
    pub grid_export: String,
    pub load_consumption: String,
    pub load_current: Option<String>,

    // Battery sensors
    pub battery_power: Option<String>,
    pub battery_voltage: Option<String>,
    pub battery_soc: Option<String>,
    pub battery_temp: Option<String>,
    pub battery_current: Option<String>,

    // Inverter sensors
    pub inverter_temp: Option<String>,
    pub inverter_voltage: Option<String>,
    pub inverter_status: Option<String>,

    // Grid sensors
    pub grid_voltage: Option<String>,
    pub grid_ct_power: Option<String>,
    pub inverter_frequency: Option<String>,

    // Power factor sensors
    pub load_power_factor: Option<String>,
    pub grid_power_factor: Option<String>,

    // Daily energy sensors
    pub day_battery_charge: Option<String>,
    pub day_battery_discharge: Option<String>,
    pub day_grid_import: Option<String>,
    pub day_grid_export: Option<String>,
    pub day_load_energy: Option<String>,
    pub day_pv_energy: Option<String>,

    // Total energy sensors
    pub total_pv_generation: Option<String>,
    pub remaining_solar: Option<String>,

    // Temperature sensors
    pub dc_transformer_temp: Option<String>,
    pub radiator_temp: Option<String>,

    // Essential power
    pub essential_power: Option<String>,

    // Statistics sensors
    pub all_time_energy_usage_peak: Option<String>,
    pub all_time_energy_usage_peak_date: Option<String>,
    pub all_time_load_peak: Option<String>,
    pub all_time_pv_power_peak: Option<String>,
    pub all_time_pv_power_peak_date: Option<String>,
    pub all_time_pv_yield_peak: Option<String>,
    pub all_time_pv_yield_peak_date: Option<String>,
    pub daily_pv_power_peak: Option<String>,
    pub daily_pv_power_peak_date: Option<String>,
    pub night_consume: Option<String>,
    pub pv_forecast_remain: Option<String>,
    pub pv_forecast_today: Option<String>,
    pub load_energy_yesterday: Option<String>,
    pub load_energy_total: Option<String>,
    pub day_consume: Option<String>,
}

fn get_config_dir() -> Result<PathBuf> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .context("Failed to determine home directory")?;

    let config_dir = PathBuf::from(home).join(".emon");

    if !config_dir.exists() {
        // The directory holds config.toml with the HA token - create it
        // owner-only so the token is never exposed to other local users.
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&config_dir)
                .with_context(|| {
                    format!("Failed to create config directory at {:?}", config_dir)
                })?;
        }
        #[cfg(not(unix))]
        fs::create_dir_all(&config_dir)
            .with_context(|| format!("Failed to create config directory at {:?}", config_dir))?;
    }

    Ok(config_dir)
}

fn get_config_path() -> Result<PathBuf> {
    let config_dir = get_config_dir()?;
    Ok(config_dir.join("config.toml"))
}

/// Check `home_assistant.url`: http(s) with a host, no user:password (it
/// would be shown in the header), no query or fragment (C3).
fn check_url(url: &str) -> Result<()> {
    let parsed = reqwest::Url::parse(url).map_err(|e| {
        anyhow::anyhow!(
            "config error: home_assistant.url '{url}' is not a valid URL ({e}) - use e.g. http://homeassistant.local:8123"
        )
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        anyhow::bail!(
            "config error: home_assistant.url '{url}' must start with http:// or https://"
        );
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        anyhow::bail!("config error: home_assistant.url '{url}' has no host");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        anyhow::bail!(
            "config error: home_assistant.url must not contain a user name or password - authentication uses the token"
        );
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        anyhow::bail!("config error: home_assistant.url '{url}' must not have a query (?...) or fragment (#...)");
    }
    Ok(())
}

/// Keys in `[home_assistant]` and `[home_assistant.entities]` that are not
/// in the example config (plus the deprecated `history_seconds`). A typo
/// would otherwise be ignored and silently fall back to a default (C1).
pub(crate) fn unknown_keys(content: &str) -> Result<Vec<String>> {
    let known: toml::Value = toml::from_str(DEFAULT_CONFIG_TEMPLATE)?;
    let given: toml::Value = toml::from_str(content)?;
    let table = |v: &toml::Value, path: &[&str]| -> Option<toml::map::Map<String, toml::Value>> {
        let mut cur = v;
        for p in path {
            cur = cur.get(p)?;
        }
        cur.as_table().cloned()
    };
    let mut unknown = Vec::new();
    for (path, extra) in [
        (vec!["home_assistant"], vec!["history_seconds", "entities"]),
        (vec!["home_assistant", "entities"], vec![]),
    ] {
        let known_keys = table(&known, &path).unwrap_or_default();
        for key in table(&given, &path).unwrap_or_default().keys() {
            if !known_keys.contains_key(key) && !extra.contains(&key.as_str()) {
                unknown.push(format!("{}.{key}", path.join(".")));
            }
        }
    }
    if let Some(top) = given.as_table() {
        unknown.extend(top.keys().filter(|k| *k != "home_assistant").cloned());
    }
    Ok(unknown)
}

/// Result of loading the config.
pub enum Loaded {
    Config(Box<Config>),
    /// No config existed at the default path; a template was written there.
    CreatedDefault(PathBuf),
}

/// Path the config is read from.
pub fn config_path(custom_path: Option<&Path>) -> Result<PathBuf> {
    match custom_path {
        Some(p) => Ok(p.to_path_buf()),
        None => get_config_path(),
    }
}

pub fn load_config_at(custom_path: Option<&Path>) -> Result<Loaded> {
    let path = config_path(custom_path)?;
    let path_str = path.display().to_string();

    if !path.exists() {
        // A mistyped -c path must not leave a stray config behind (C4).
        if custom_path.is_some() {
            anyhow::bail!(
                "config file not found: {path_str} (check the -c path, or run emon without -c to create ~/.emon/config.toml)"
            );
        }
        create_default_config(&path)?;
        return Ok(Loaded::CreatedDefault(path));
    }

    // Best-effort: tighten a pre-existing config to owner-only if it is
    // group/other-accessible - it contains the HA token. Errors are ignored
    // (e.g. a filesystem that doesn't support permission changes).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(metadata) = fs::metadata(&path) {
            if metadata.permissions().mode() & 0o077 != 0 {
                let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
            }
        }
    }

    let content = fs::read_to_string(&path)
        .with_context(|| format!("Failed to read config file from {}", path_str))?;

    let mut config: Config = toml::from_str(&content)
        .with_context(|| format!("Failed to parse config file from {}", path_str))?;
    let unknown = unknown_keys(&content)?;
    if !unknown.is_empty() {
        anyhow::bail!(
            "config error in {path_str}: unknown key(s): {} - check the spelling against config.toml.example",
            unknown.join(", ")
        );
    }
    config.normalize();

    Ok(Loaded::Config(Box::new(config)))
}

fn create_default_config(path: &PathBuf) -> Result<()> {
    // Write atomically: stage a temp file next to the destination, tighten it
    // to owner-only (it will hold the real HA token once edited), then rename
    // it into place so a crash never leaves a half-written config behind.
    let tmp_path = path.with_extension("toml.tmp");

    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp_path)
            .with_context(|| format!("Failed to create default config at {}", path.display()))?;
        file.write_all(DEFAULT_CONFIG_TEMPLATE.as_bytes())
            .with_context(|| format!("Failed to create default config at {}", path.display()))?;
        // `mode` above only applies when the temp file is newly created; a
        // stale one from an interrupted run may be looser, so tighten again.
        fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600))
            .with_context(|| format!("Failed to create default config at {}", path.display()))?;
    }
    #[cfg(not(unix))]
    fs::write(&tmp_path, DEFAULT_CONFIG_TEMPLATE)
        .with_context(|| format!("Failed to create default config at {}", path.display()))?;

    fs::rename(&tmp_path, path)
        .with_context(|| format!("Failed to create default config at {}", path.display()))?;

    Ok(())
}

/// Built-in config for `--demo`: the example config with a dummy token and a
/// label in place of the URL. Never read from or written to disk.
pub fn demo_config() -> Config {
    let mut config: Config =
        toml::from_str(DEFAULT_CONFIG_TEMPLATE).expect("example config parses");
    config.home_assistant.token = "demo".to_string();
    config.home_assistant.url = "demo (synthetic data)".to_string();
    config.normalize();
    config
}

/// Test helper: the shipped example config with a non-placeholder token,
/// normalized exactly as `load_config_at` would leave it.
#[cfg(test)]
pub(crate) fn example_config() -> Config {
    let mut config: Config =
        toml::from_str(DEFAULT_CONFIG_TEMPLATE).expect("example config parses");
    config.home_assistant.token = "test-token".to_string();
    config.normalize();
    config
}

/// Test helper: the example config with the given entity keys removed,
/// as if the user had deleted those lines.
#[cfg(test)]
pub(crate) fn example_config_without(keys: &[&str]) -> Config {
    let text: String = DEFAULT_CONFIG_TEMPLATE
        .lines()
        .filter(|l| {
            !keys.iter().any(|k| {
                l.trim_start()
                    .strip_prefix(k)
                    .is_some_and(|r| r.trim_start().starts_with('='))
            })
        })
        .map(|l| format!("{l}\n"))
        .collect();
    let mut config: Config = toml::from_str(&text).expect("example config parses");
    config.home_assistant.token = "test-token".to_string();
    config.normalize();
    config
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_duration_seconds() {
        assert_eq!(parse_duration("180s"), Some(180));
    }

    #[test]
    fn parse_duration_minutes() {
        assert_eq!(parse_duration("3m"), Some(180));
    }

    #[test]
    fn parse_duration_hours() {
        assert_eq!(parse_duration("1h"), Some(3600));
    }

    #[test]
    fn parse_duration_invalid() {
        assert_eq!(parse_duration("bad"), None);
        assert_eq!(parse_duration(""), None);
        // Numeric with no unit has no non-digit split point -> None.
        assert_eq!(parse_duration("120"), None);
        // Unknown unit -> None.
        assert_eq!(parse_duration("5x"), None);
    }

    /// Build a minimal valid config, with extra `[home_assistant]` keys
    /// appended, for exercising `validate()`.
    fn test_config(extra_ha_keys: &str) -> Config {
        let toml_str = format!(
            r#"
[home_assistant]
url = "http://ha.local:8123"
token = "secret"
{extra_ha_keys}

[home_assistant.entities]
solar_production = "sensor.solar"
grid_import = "sensor.grid_in"
grid_export = "sensor.grid_out"
load_consumption = "sensor.load"
"#
        );
        toml::from_str(&toml_str).expect("test config should deserialize")
    }

    #[test]
    fn validate_accepts_minimal_config() {
        assert!(test_config("").validate().is_ok());
    }

    #[test]
    fn validate_rejects_bad_url() {
        let mut config = test_config("");
        config.home_assistant.url = String::new();
        assert!(config.validate().is_err());
        config.home_assistant.url = "ha.local:8123".to_string();
        assert!(config.validate().is_err());
    }

    #[test]
    fn validate_rejects_empty_token() {
        let mut config = test_config("");
        config.home_assistant.token = "  ".to_string();
        assert!(config.validate().is_err());
    }

    #[test]
    fn validate_rejects_bad_history_duration() {
        assert!(test_config(r#"history_duration = "garbage""#)
            .validate()
            .is_err());
        // Zero-length window would empty the buffer every tick.
        assert!(test_config(r#"history_duration = "0s""#)
            .validate()
            .is_err());
        assert!(test_config(r#"history_duration = "3m""#).validate().is_ok());
    }

    #[test]
    fn validate_rejects_bad_timezone() {
        assert!(test_config(r#"timezone = "Asia/Bankok""#)
            .validate()
            .is_err());
        assert!(test_config(r#"timezone = "Asia/Bangkok""#)
            .validate()
            .is_ok());
    }

    #[test]
    fn default_template_parses_with_placeholder_token() {
        let config: Config =
            toml::from_str(DEFAULT_CONFIG_TEMPLATE).expect("default template must parse");
        assert_eq!(config.home_assistant.token, PLACEHOLDER_TOKEN);
    }

    #[test]
    fn default_template_is_rejected_until_token_is_set() {
        let mut config: Config = toml::from_str(DEFAULT_CONFIG_TEMPLATE).unwrap();
        config.normalize();
        assert!(config.validate().is_err());
        config.home_assistant.token = "secret".to_string();
        assert!(config.validate().is_ok());
    }

    #[test]
    fn validate_checks_url_properly() {
        for bad in [
            "http://",
            "ftp://ha.local",
            "http://user:pw@ha.local:8123",
            "http://ha.local:8123/?x=1",
            "ha.local:8123",
        ] {
            let mut c = test_config("");
            c.home_assistant.url = bad.to_string();
            assert!(c.validate().is_err(), "{bad} should be rejected");
        }
        for good in [
            "http://ha.local:8123",
            "https://ha.example.org/",
            "http://ha.example.org:8123/ha",
        ] {
            let mut c = test_config("");
            c.home_assistant.url = good.to_string();
            assert!(c.validate().is_ok(), "{good} should be accepted");
        }
    }

    #[test]
    fn validate_rejects_empty_required_entity() {
        let mut c = test_config("");
        c.home_assistant.entities.grid_export = "  ".to_string();
        let err = c.validate().unwrap_err().to_string();
        assert!(err.contains("grid_export"), "{err}");
    }

    #[test]
    fn unknown_keys_are_reported() {
        let mut text = DEFAULT_CONFIG_TEMPLATE.to_string();
        assert!(unknown_keys(&text).unwrap().is_empty());
        text = text.replace("fetch_interval_seconds", "fetch_interval_secs");
        text = text.replace("battery_soc =", "battery_socc =");
        let found = unknown_keys(&text).unwrap();
        assert_eq!(
            found,
            [
                "home_assistant.fetch_interval_secs",
                "home_assistant.entities.battery_socc"
            ]
        );
    }

    #[test]
    fn missing_custom_path_is_an_error_and_creates_nothing() {
        let path =
            std::env::temp_dir().join(format!("emon-test-missing-{}.toml", std::process::id()));
        let _ = fs::remove_file(&path);
        assert!(load_config_at(Some(&path)).is_err());
        assert!(!path.exists());
    }

    #[test]
    fn validate_rejects_placeholder_token() {
        let mut config = test_config("");
        config.home_assistant.token = PLACEHOLDER_TOKEN.to_string();
        assert!(config.validate().is_err());
    }

    #[test]
    fn validate_rejects_oversize_history_duration() {
        assert!(test_config(r#"history_duration = "49h""#)
            .validate()
            .is_err());
        // 48h is the inclusive maximum.
        assert!(test_config(r#"history_duration = "48h""#)
            .validate()
            .is_ok());
    }

    #[test]
    fn validate_rejects_bad_history_seconds() {
        // Zero would empty the buffer every tick, same as history_duration.
        assert!(test_config("history_seconds = 0").validate().is_err());
        assert!(test_config("history_seconds = 172801").validate().is_err());
        assert!(test_config("history_seconds = 172800").validate().is_ok());
    }

    #[test]
    fn validate_rejects_oversize_fetch_interval() {
        assert!(test_config("fetch_interval_seconds = 86401")
            .validate()
            .is_err());
        assert!(test_config("fetch_interval_seconds = 86400")
            .validate()
            .is_ok());
        // 0 stays valid: realtime mode.
        assert!(test_config("fetch_interval_seconds = 0").validate().is_ok());
    }

    #[test]
    fn validate_rejects_bad_max_solar_power() {
        assert!(test_config("max_solar_power = 0.0").validate().is_err());
        assert!(test_config("max_solar_power = -1.0").validate().is_err());
        assert!(test_config("max_solar_power = nan").validate().is_err());
        assert!(test_config("max_solar_power = inf").validate().is_err());
        // Above 1 MW: almost certainly a milliwatts typo.
        assert!(test_config("max_solar_power = 18000000.0")
            .validate()
            .is_err());
        assert!(test_config("max_solar_power = 18000.0").validate().is_ok());
    }

    #[test]
    fn validate_rejects_bad_max_daily_energy() {
        // Zero causes inf%/NaN% rendering in the daily energy bars.
        assert!(test_config("max_daily_energy = 0.0").validate().is_err());
        assert!(test_config("max_daily_energy = nan").validate().is_err());
        assert!(test_config("max_daily_energy = 100.0").validate().is_ok());
    }

    #[test]
    fn validate_rejects_bad_battery_settings() {
        assert!(test_config("battery_capacity_kwh = 0.0")
            .validate()
            .is_err());
        assert!(test_config("battery_float_voltage = -54.0")
            .validate()
            .is_err());
        assert!(
            test_config("battery_capacity_kwh = 15.36\nbattery_float_voltage = 54.0")
                .validate()
                .is_ok()
        );
    }

    #[test]
    fn normalize_trims_whitespace() {
        let mut config = test_config("timezone = \" Asia/Bangkok \"\nhistory_duration = \" 3m \"");
        config.home_assistant.url = " http://ha.local:8123 ".to_string();
        config.home_assistant.token = " secret ".to_string();

        config.normalize();

        let ha = &config.home_assistant;
        assert_eq!(ha.url, "http://ha.local:8123");
        assert_eq!(ha.token, "secret");
        assert_eq!(ha.timezone.as_deref(), Some("Asia/Bangkok"));
        assert_eq!(ha.history_duration.as_deref(), Some("3m"));
    }

    #[test]
    fn fetch_interval_ms_mapping() {
        // Some(0) = realtime, Some(n) = n seconds, None = 5s default.
        assert_eq!(
            test_config("fetch_interval_seconds = 0")
                .home_assistant
                .fetch_interval_ms(),
            100
        );
        assert_eq!(
            test_config("fetch_interval_seconds = 3")
                .home_assistant
                .fetch_interval_ms(),
            3000
        );
        assert_eq!(test_config("").home_assistant.fetch_interval_ms(), 5000);

        // Saturates instead of overflowing on absurd values.
        let mut config = test_config("");
        config.home_assistant.fetch_interval_seconds = Some(u64::MAX);
        assert_eq!(config.home_assistant.fetch_interval_ms(), u64::MAX);
    }

    #[test]
    fn timezone_accessor_parses_and_falls_back() {
        assert_eq!(
            test_config(r#"timezone = "UTC""#).home_assistant.timezone(),
            chrono_tz::UTC
        );
        // Unset falls back to Asia/Bangkok.
        assert_eq!(
            test_config("").home_assistant.timezone(),
            chrono_tz::Asia::Bangkok
        );
        // So does an unparseable name.
        let mut config = test_config("");
        config.home_assistant.timezone = Some("Not/AZone".to_string());
        assert_eq!(config.home_assistant.timezone(), chrono_tz::Asia::Bangkok);
    }

    #[test]
    fn max_solar_watts_default_and_override() {
        assert_eq!(test_config("").home_assistant.max_solar_watts(), 18000.0);
        assert_eq!(
            test_config("max_solar_power = 9000.0")
                .home_assistant
                .max_solar_watts(),
            9000.0
        );
    }
}
