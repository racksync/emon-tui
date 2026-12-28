use anyhow::Context;
use chrono::{DateTime, NaiveDate, NaiveDateTime};
use chrono_tz::Tz;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot};

use crate::config::{Config, Entities};
use crate::homeassistant::{EntityState, HttpStatus, StateSource};

/// Hard cap on history entries, enforced after time-based pruning. Protects
/// against unbounded memory growth if the time-based window ever admits more
/// entries than expected (e.g. long windows combined with realtime fetches).
const MAX_HISTORY_ENTRIES: usize = 50_000;

/// Ceiling for the exponential fetch backoff on consecutive failures.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

/// Wall-clock vs monotonic divergence beyond which a sleep/wake (or large
/// manual clock change) is assumed. Normal frame jitter is milliseconds; a
/// macOS nap diverges by the full sleep duration.
const CLOCK_JUMP_THRESHOLD: Duration = Duration::from_secs(5);

/// Tracks which Home Assistant entities are usable for display.
/// After a fetch, a field is true only when the entity is configured,
/// present in the fetched state map, and reporting a valid (non-marker)
/// state. Before the first fetch there is no snapshot at all.
#[derive(Debug, Clone)]
pub struct EntityAvailability {
    pub load_current: bool,
    pub battery_power: bool,
    pub battery_voltage: bool,
    pub battery_soc: bool,
    pub battery_temp: bool,
    pub battery_current: bool,
    pub inverter_temp: bool,
    pub inverter_voltage: bool,
    pub inverter_frequency: bool,
    // Configured but not read by the UI (inverter status shown from PowerData directly).
    // Fetched and configurable but not displayed yet (planned for P2 pages).
    #[allow(dead_code)]
    pub inverter_status: bool,
    pub grid_voltage: bool,
    // Configured but not read by the UI.
    // Fetched and configurable but not displayed yet (planned for P2 pages).
    #[allow(dead_code)]
    pub grid_ct_power: bool,
    pub load_power_factor: bool,
    pub grid_power_factor: bool,
    pub day_battery_charge: bool,
    pub day_battery_discharge: bool,
    pub day_grid_import: bool,
    pub day_grid_export: bool,
    pub day_load_energy: bool,
    pub day_pv_energy: bool,
    pub total_pv_generation: bool,
    // Configured but not read by the UI.
    // Fetched and configurable but not displayed yet (planned for P2 pages).
    #[allow(dead_code)]
    pub remaining_solar: bool,
    pub dc_transformer_temp: bool,
    pub radiator_temp: bool,
    // Configured but not read by the UI.
    // Fetched and configurable but not displayed yet (planned for P2 pages).
    #[allow(dead_code)]
    pub essential_power: bool,
    pub all_time_energy_usage_peak: bool,
    pub all_time_energy_usage_peak_date: bool,
    pub all_time_load_peak: bool,
    pub all_time_pv_power_peak: bool,
    pub all_time_pv_power_peak_date: bool,
    pub all_time_pv_yield_peak: bool,
    pub all_time_pv_yield_peak_date: bool,
    pub daily_pv_power_peak: bool,
    pub daily_pv_power_peak_date: bool,
    pub night_consume: bool,
    pub pv_forecast_remain: bool,
    pub pv_forecast_today: bool,
    pub load_energy_yesterday: bool,
    pub load_energy_total: bool,
    pub day_consume: bool,
}

impl EntityAvailability {
    /// Availability as actually observed in a fetched state map: an entity is
    /// available only if it is configured, present in the map, and its state
    /// is not an invalid marker ("unknown", "unavailable", ...). A broken
    /// sensor therefore redacts to "******" in the UI instead of rendering a
    /// fake live 0.0.
    fn from_states(states: &HashMap<String, EntityState>, e: &Entities) -> Self {
        let ok: HashMap<&str, bool> = optional_sensors(e)
            .into_iter()
            .map(|(key, id, kind)| (key, reading(states, id, kind).is_some()))
            .collect();
        EntityAvailability {
            load_current: ok["load_current"],
            load_power_factor: ok["load_power_factor"],
            essential_power: ok["essential_power"],
            battery_power: ok["battery_power"],
            battery_voltage: ok["battery_voltage"],
            battery_soc: ok["battery_soc"],
            battery_temp: ok["battery_temp"],
            battery_current: ok["battery_current"],
            inverter_temp: ok["inverter_temp"],
            inverter_voltage: ok["inverter_voltage"],
            inverter_status: ok["inverter_status"],
            inverter_frequency: ok["inverter_frequency"],
            dc_transformer_temp: ok["dc_transformer_temp"],
            radiator_temp: ok["radiator_temp"],
            grid_voltage: ok["grid_voltage"],
            grid_ct_power: ok["grid_ct_power"],
            grid_power_factor: ok["grid_power_factor"],
            day_battery_charge: ok["day_battery_charge"],
            day_battery_discharge: ok["day_battery_discharge"],
            day_grid_import: ok["day_grid_import"],
            day_grid_export: ok["day_grid_export"],
            day_load_energy: ok["day_load_energy"],
            day_pv_energy: ok["day_pv_energy"],
            total_pv_generation: ok["total_pv_generation"],
            remaining_solar: ok["remaining_solar"],
            all_time_energy_usage_peak: ok["all_time_energy_usage_peak"],
            all_time_energy_usage_peak_date: ok["all_time_energy_usage_peak_date"],
            all_time_load_peak: ok["all_time_load_peak"],
            all_time_pv_power_peak: ok["all_time_pv_power_peak"],
            all_time_pv_power_peak_date: ok["all_time_pv_power_peak_date"],
            all_time_pv_yield_peak: ok["all_time_pv_yield_peak"],
            all_time_pv_yield_peak_date: ok["all_time_pv_yield_peak_date"],
            daily_pv_power_peak: ok["daily_pv_power_peak"],
            daily_pv_power_peak_date: ok["daily_pv_power_peak_date"],
            night_consume: ok["night_consume"],
            day_consume: ok["day_consume"],
            load_energy_yesterday: ok["load_energy_yesterday"],
            load_energy_total: ok["load_energy_total"],
            pv_forecast_remain: ok["pv_forecast_remain"],
            pv_forecast_today: ok["pv_forecast_today"],
        }
    }
}

/// How one of the four required sensors got its value in a snapshot.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hold {
    /// Fresh reading from this fetch.
    Live,
    /// Missing or invalid now: the value is the last good reading, taken at
    /// `since`, held for at most `hold_limit`.
    Held { since: Instant },
    /// Missing longer than the hold limit, or never seen: no value (Z6).
    Expired,
}

impl Hold {
    pub fn is_live(self) -> bool {
        self == Hold::Live
    }
}

/// Hold state of the four required sensors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RequiredHolds {
    pub solar: Hold,
    pub grid_import: Hold,
    pub grid_export: Hold,
    pub load: Hold,
}

/// How long a required sensor may show its last good value: three fetch
/// intervals, but never less than a minute so a short blip does not blank it.
pub(crate) fn hold_limit(interval: Duration) -> Duration {
    (interval * 3).max(Duration::from_secs(60))
}

/// Resolve one required sensor. `live` is this fetch's reading (None when
/// missing/invalid); `prev` is the previous snapshot's (value, hold, taken at).
pub(crate) fn resolve_required(
    live: Option<f64>,
    prev: Option<(f64, Hold, Instant)>,
    now: Instant,
    limit: Duration,
) -> (f64, Hold) {
    let held = |value: f64, since: Instant| {
        if now.saturating_duration_since(since) <= limit {
            (value, Hold::Held { since })
        } else {
            (0.0, Hold::Expired)
        }
    };
    match (live, prev) {
        (Some(v), _) => (v, Hold::Live),
        (None, Some((v, Hold::Live, taken))) => held(v, taken),
        (None, Some((v, Hold::Held { since }, _))) => held(v, since),
        (None, Some((_, Hold::Expired, _))) | (None, None) => (0.0, Hold::Expired),
    }
}

#[derive(Debug, Clone)]
pub struct PowerData {
    // Core power readings
    pub solar: f64,
    pub grid_import: f64,
    pub grid_export: f64,
    pub load: f64,
    pub load_current: f64,
    // Tracks which optional entities are usable for display
    pub available: EntityAvailability,

    // Battery readings
    pub battery_power: f64,
    pub battery_voltage: f64,
    pub battery_soc: f64,
    pub battery_temp: f64,
    pub battery_current: f64,

    // Inverter readings
    pub inverter_temp: f64,
    pub inverter_voltage: f64,
    pub inverter_frequency: f64,
    pub inverter_status: String,

    // Grid readings
    pub grid_voltage: f64,
    // Fetched and configurable but not displayed yet (planned for P2 pages).
    #[allow(dead_code)]
    pub grid_ct_power: f64,

    // Power factor
    pub load_power_factor: f64,
    pub grid_power_factor: f64,

    // Daily energy totals
    pub day_battery_charge: f64,
    pub day_battery_discharge: f64,
    pub day_grid_import: f64,
    pub day_grid_export: f64,
    pub day_load_energy: f64,
    pub day_pv_energy: f64,

    // Total energy
    pub total_pv_generation: f64,
    // Fetched and configurable but not displayed yet (planned for P2 pages).
    #[allow(dead_code)]
    pub remaining_solar: f64,

    // Additional temperatures
    pub dc_transformer_temp: f64,
    pub radiator_temp: f64,

    // Essential power
    // Fetched and configurable but not displayed yet (planned for P2 pages).
    #[allow(dead_code)]
    pub essential_power: f64,

    // Statistics
    pub all_time_energy_usage_peak: f64,
    pub all_time_energy_usage_peak_date: String,
    pub all_time_load_peak: f64,
    pub all_time_pv_power_peak: f64,
    pub all_time_pv_power_peak_date: String,
    pub all_time_pv_yield_peak: f64,
    pub all_time_pv_yield_peak_date: String,
    pub daily_pv_power_peak: f64,
    pub daily_pv_power_peak_date: String,
    pub load_ratio: f64,
    pub night_consume: f64,
    pub pv_forecast_remain: f64,
    pub pv_forecast_today: f64,
    pub load_energy_yesterday: f64,
    pub load_energy_total: f64,
    pub day_consume: f64,

    pub timestamp: Instant,
    /// Whether each required sensor is live, held or expired.
    pub holds: RequiredHolds,
}

/// Result of one successful fetch: the parsed snapshot plus which configured
/// entity ids were absent from the `/api/states` response (sorted).
#[derive(Debug)]
pub struct FetchOutcome {
    pub data: PowerData,
    pub missing: Vec<String>,
}

/// What kind of failure a fetch hit. Decides the retry policy and what the
/// UI tells the user (R5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FailureKind {
    /// 401/403: the token is wrong or revoked. Retrying will not help.
    Auth,
    /// Home Assistant answered with another error status.
    Server,
    /// The response could not be parsed.
    Data,
    /// Could not reach Home Assistant (DNS, refused, timeout, ...).
    Network,
}

/// A failed fetch: its kind plus the full message for the popup.
#[derive(Debug, Clone, PartialEq)]
pub struct FetchFailure {
    pub kind: FailureKind,
    pub message: String,
}

/// Classify a fetch error by the typed causes in its chain.
pub(crate) fn classify(err: &anyhow::Error) -> FailureKind {
    for cause in err.chain() {
        if let Some(HttpStatus(code)) = cause.downcast_ref::<HttpStatus>() {
            return if matches!(code, 401 | 403) {
                FailureKind::Auth
            } else {
                FailureKind::Server
            };
        }
        if let Some(e) = cause.downcast_ref::<reqwest::Error>() {
            if e.is_decode() {
                return FailureKind::Data;
            }
        }
        if cause.downcast_ref::<serde_json::Error>().is_some() {
            return FailureKind::Data;
        }
    }
    FailureKind::Network
}

/// Control messages from the UI loop to the background fetch task.
#[derive(Debug)]
pub enum FetchCommand {
    /// Immediate one-shot fetch, honored even while paused.
    Refresh,
    /// Pause/resume the periodic fetch cadence.
    SetPaused(bool),
    /// The machine slept or the clock jumped: forget held values and fetch
    /// now, so nothing from before the jump is shown as current (R8).
    ClockJump,
}

#[derive(Debug)]
pub struct AppState {
    pub config: Config,
    pub config_path: Option<PathBuf>,
    pub history: VecDeque<PowerData>,
    pub last_fetch: Option<Instant>,
    pub error: Option<String>,
    /// True once the user dismissed the current error popup with a key press.
    /// The error itself stays set (the header keeps showing the failure) until
    /// a successful fetch clears both.
    pub error_acknowledged: bool,
    /// Configured entity ids absent from the last successful fetch (sorted).
    /// Empty when every configured entity was present.
    pub missing_entities: Vec<String>,
    /// When true, the periodic fetch loop is skipped (manual `r` refresh still works).
    pub paused: bool,
    /// Instant of the last successfully applied fetch. `None` until the first
    /// success. Drives the staleness indicator (LIVE/SYNC/STALE) in the UI.
    pub last_update: Option<Instant>,
    /// When true, the centered keybinding help overlay is shown. Toggled by `?`
    /// and dismissed by any key press.
    pub show_help: bool,
    /// True once the background fetch task has ended on its own (panic or
    /// unexpected exit). No retry will happen after that.
    pub fetch_stopped: bool,
    /// Kind of the current error, when it came from a fetch.
    pub error_kind: Option<FailureKind>,
}

impl AppState {
    pub fn new(config: Config, config_path: Option<PathBuf>) -> Self {
        Self {
            config,
            config_path,
            history: VecDeque::new(),
            last_fetch: None,
            error: None,
            error_acknowledged: false,
            missing_entities: Vec::new(),
            paused: false,
            last_update: None,
            show_help: false,
            fetch_stopped: false,
            error_kind: None,
        }
    }

    /// Apply one fetch result delivered by the background task: push history,
    /// prune the time window, enforce the entry cap, and update the
    /// error/staleness bookkeeping. Never blocks and never touches the network.
    /// The fetch task is gone (R3, R4): say so instead of silently going
    /// STALE. Data stays on screen but nothing will update it any more.
    pub fn fetch_task_stopped(&mut self, message: String) {
        self.fetch_stopped = true;
        self.error = Some(format!("{message}. Restart emon to reconnect."));
        self.error_acknowledged = false;
    }

    pub fn apply(&mut self, result: Result<FetchOutcome, FetchFailure>) {
        match result {
            Ok(outcome) => {
                self.missing_entities = outcome.missing;
                self.history.push_back(outcome.data);

                // Prune by elapsed wall-clock time so the window covers the
                // configured duration regardless of fetch interval, then apply
                // the hard entry cap as a memory-safety backstop.
                let max_age =
                    Duration::from_secs(self.config.home_assistant.get_history_seconds() as u64);
                prune_expired(&mut self.history, Instant::now(), max_age, |d| d.timestamp);
                enforce_entry_cap(&mut self.history, MAX_HISTORY_ENTRIES);

                let now = Instant::now();
                self.last_fetch = Some(now);
                self.last_update = Some(now);
                self.error = None;
                self.error_kind = None;
                self.error_acknowledged = false;
            }
            Err(failure) => {
                // last_fetch is the last attempt, failed or not (X6).
                self.last_fetch = Some(Instant::now());
                // A previously acknowledged popup stays acknowledged while the
                // failure streak continues; only a success resets the cycle so
                // the popup can reappear for the next distinct outage.
                self.error = Some(failure.message);
                self.error_kind = Some(failure.kind);
            }
        }
    }

    /// React to a detected sleep/wake clock jump: the chart would otherwise
    /// splice yesterday's curve seamlessly onto now, and the staleness
    /// indicator would lie "LIVE" (Instants pause during macOS sleep). Drop
    /// the history and staleness anchors so the UI shows "connecting..."/STALE
    /// until the next real fetch.
    pub fn handle_clock_jump(&mut self) {
        self.history.clear();
        self.last_update = None;
        self.last_fetch = None;
    }

    pub fn get_history_duration_display(&self) -> String {
        self.config.home_assistant.get_history_duration_display()
    }
}

/// Background fetch loop, spawned once at startup. Owns the HTTP client and a
/// config clone so the UI loop never awaits the network. Sends every fetch
/// result over `results`; honors pause/refresh commands from `commands`.
///
/// Cadence: the first fetch fires immediately, then every configured interval.
/// Consecutive failures back off exponentially (capped at 30s) so a down Home
/// Assistant is not hammered 10x/second in realtime mode. Exits when either
/// channel closes (the main loop dropped its ends).
pub async fn run_fetch_loop<S: StateSource>(
    source: Arc<S>,
    config: Config,
    mut commands: mpsc::UnboundedReceiver<FetchCommand>,
    results: mpsc::Sender<Result<FetchOutcome, FetchFailure>>,
) {
    let interval = Duration::from_millis(config.home_assistant.fetch_interval_ms());
    let mut paused = false;
    let mut consecutive_failures: u32 = 0;
    // Last successful snapshot, fed back into the next fetch so required
    // sensors can hold their last-known-good value while missing/invalid.
    let mut last_good: Option<PowerData> = None;
    // Absolute deadline of the next timed fetch. Commands never push it back
    // (R7); the first fetch is immediate.
    let mut next_at = tokio::time::Instant::now();
    // After an auth failure only a manual refresh retries: a wrong token
    // will not fix itself, and hammering HA with it fills its login log (R5).
    let mut auth_blocked = false;

    loop {
        let fetch_now = tokio::select! {
            cmd = commands.recv() => match cmd {
                // Command channel closed: the main loop exited.
                None => return,
                Some(cmd) => apply_command(cmd, &mut paused, &mut last_good, &mut next_at),
            },
            _ = tokio::time::sleep_until(next_at), if !paused && !auth_blocked => true,
        };
        if !fetch_now {
            continue;
        }

        let result = fetch_power_data(source.as_ref(), &config, last_good.as_ref()).await;
        match &result {
            Ok(outcome) => {
                consecutive_failures = 0;
                auth_blocked = false;
                last_good = Some(outcome.data.clone());
            }
            Err(failure) => {
                consecutive_failures = consecutive_failures.saturating_add(1);
                auth_blocked = failure.kind == FailureKind::Auth;
            }
        }
        next_at = tokio::time::Instant::now() + backoff_delay(interval, consecutive_failures);

        // Commands that queued up during the fetch: refreshes are answered
        // by the fetch that just finished (R6); pause/clock-jump still apply.
        while let Ok(cmd) = commands.try_recv() {
            if !matches!(cmd, FetchCommand::Refresh) {
                apply_command(cmd, &mut paused, &mut last_good, &mut next_at);
            }
        }

        // Result channel closed: the main loop exited.
        if results.send(result).await.is_err() {
            return;
        }
    }
}

/// Apply one command to the loop state. Returns true when it asks for an
/// immediate fetch.
fn apply_command(
    cmd: FetchCommand,
    paused: &mut bool,
    last_good: &mut Option<PowerData>,
    next_at: &mut tokio::time::Instant,
) -> bool {
    match cmd {
        FetchCommand::Refresh => true,
        FetchCommand::ClockJump => {
            *last_good = None;
            *next_at = tokio::time::Instant::now();
            true
        }
        FetchCommand::SetPaused(p) => {
            let resumed = *paused && !p;
            *paused = p;
            // Resume fetches right away instead of after a full interval (R7).
            if resumed {
                *next_at = tokio::time::Instant::now();
            }
            false
        }
    }
}

/// Spawn `run_fetch_loop` plus a watcher. The receiver yields a message if
/// the loop ever ends while the UI is still running: a panic (with its
/// message) or an unexpected return. Nothing is dropped silently (R3, R4).
pub fn spawn_fetch_loop<S: StateSource>(
    source: Arc<S>,
    config: Config,
    commands: mpsc::UnboundedReceiver<FetchCommand>,
    results: mpsc::Sender<Result<FetchOutcome, FetchFailure>>,
) -> oneshot::Receiver<String> {
    let inner = tokio::spawn(run_fetch_loop(source, config, commands, results));
    let (tx, rx) = oneshot::channel();
    tokio::spawn(async move {
        let message = match inner.await {
            Ok(()) => "Background fetch stopped".to_string(),
            Err(e) if e.is_panic() => {
                let payload = e.into_panic();
                let detail = payload
                    .downcast_ref::<&str>()
                    .map(|s| s.to_string())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown panic".to_string());
                format!("Background fetch crashed: {detail}")
            }
            Err(e) => format!("Background fetch stopped: {e}"),
        };
        let _ = tx.send(message);
    });
    rx
}

/// Network + parse half of a fetch: one `GET /api/states` request resolved
/// into a `PowerData` snapshot plus the list of configured-but-absent entity
/// ids. Needs no `&mut AppState`; errors come back as display strings with
/// the anyhow context chain preserved.
///
/// `prev` is the previous successful snapshot: the four required sensors hold
/// their last-known-good value when missing or reporting an invalid state
/// (0.0 only when there is no previous value). Optional sensors resolve to
/// 0.0/empty and are flagged unavailable, which the UI redacts to "******".
async fn fetch_power_data<S: StateSource>(
    source: &S,
    config: &Config,
    prev: Option<&PowerData>,
) -> Result<FetchOutcome, FetchFailure> {
    let wanted = configured_entity_ids(&config.home_assistant.entities);
    let states = source
        .get_all_states(&wanted)
        .await
        .context("Failed to fetch Home Assistant states")
        .map_err(|e| FetchFailure {
            kind: classify(&e),
            message: format!("{:#}", e),
        })?;

    Ok(snapshot_from_states(&states, config, prev, Instant::now()))
}

/// Pure half of a fetch: map one `/api/states` response onto a `PowerData`
/// snapshot taken at `now`. No I/O and no clock reads, so it is testable.
/// What a sensor's state means, which decides how it is parsed and which
/// unit it is converted to at the boundary (U2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    /// Power, stored in W. Accepts W, kW, MW.
    Power,
    /// Energy, stored in kWh. Accepts Wh, kWh, MWh.
    Energy,
    /// Any other number, used as reported (V, A, °C, Hz, %, ...).
    Number,
    /// Text or a timestamp.
    Text,
}

/// Every optional sensor: config key, configured id, kind. The single list
/// that availability, values, the fetch filter and the missing count use.
pub(crate) fn optional_sensors(e: &Entities) -> [(&'static str, Option<&str>, Kind); 40] {
    use Kind::*;
    [
        ("load_current", e.load_current.as_deref(), Number),
        ("load_power_factor", e.load_power_factor.as_deref(), Number),
        ("essential_power", e.essential_power.as_deref(), Power),
        ("battery_power", e.battery_power.as_deref(), Power),
        ("battery_voltage", e.battery_voltage.as_deref(), Number),
        ("battery_soc", e.battery_soc.as_deref(), Number),
        ("battery_temp", e.battery_temp.as_deref(), Number),
        ("battery_current", e.battery_current.as_deref(), Number),
        ("inverter_temp", e.inverter_temp.as_deref(), Number),
        ("inverter_voltage", e.inverter_voltage.as_deref(), Number),
        ("inverter_status", e.inverter_status.as_deref(), Text),
        (
            "inverter_frequency",
            e.inverter_frequency.as_deref(),
            Number,
        ),
        (
            "dc_transformer_temp",
            e.dc_transformer_temp.as_deref(),
            Number,
        ),
        ("radiator_temp", e.radiator_temp.as_deref(), Number),
        ("grid_voltage", e.grid_voltage.as_deref(), Number),
        ("grid_ct_power", e.grid_ct_power.as_deref(), Power),
        ("grid_power_factor", e.grid_power_factor.as_deref(), Number),
        (
            "day_battery_charge",
            e.day_battery_charge.as_deref(),
            Energy,
        ),
        (
            "day_battery_discharge",
            e.day_battery_discharge.as_deref(),
            Energy,
        ),
        ("day_grid_import", e.day_grid_import.as_deref(), Energy),
        ("day_grid_export", e.day_grid_export.as_deref(), Energy),
        ("day_load_energy", e.day_load_energy.as_deref(), Energy),
        ("day_pv_energy", e.day_pv_energy.as_deref(), Energy),
        (
            "total_pv_generation",
            e.total_pv_generation.as_deref(),
            Energy,
        ),
        ("remaining_solar", e.remaining_solar.as_deref(), Energy),
        (
            "all_time_energy_usage_peak",
            e.all_time_energy_usage_peak.as_deref(),
            Energy,
        ),
        (
            "all_time_energy_usage_peak_date",
            e.all_time_energy_usage_peak_date.as_deref(),
            Text,
        ),
        ("all_time_load_peak", e.all_time_load_peak.as_deref(), Power),
        (
            "all_time_pv_power_peak",
            e.all_time_pv_power_peak.as_deref(),
            Power,
        ),
        (
            "all_time_pv_power_peak_date",
            e.all_time_pv_power_peak_date.as_deref(),
            Text,
        ),
        (
            "all_time_pv_yield_peak",
            e.all_time_pv_yield_peak.as_deref(),
            Energy,
        ),
        (
            "all_time_pv_yield_peak_date",
            e.all_time_pv_yield_peak_date.as_deref(),
            Text,
        ),
        (
            "daily_pv_power_peak",
            e.daily_pv_power_peak.as_deref(),
            Power,
        ),
        (
            "daily_pv_power_peak_date",
            e.daily_pv_power_peak_date.as_deref(),
            Text,
        ),
        ("night_consume", e.night_consume.as_deref(), Energy),
        ("day_consume", e.day_consume.as_deref(), Energy),
        (
            "load_energy_yesterday",
            e.load_energy_yesterday.as_deref(),
            Energy,
        ),
        ("load_energy_total", e.load_energy_total.as_deref(), Energy),
        (
            "pv_forecast_remain",
            e.pv_forecast_remain.as_deref(),
            Energy,
        ),
        ("pv_forecast_today", e.pv_forecast_today.as_deref(), Energy),
    ]
}

/// A finite number, or None for anything else (Z7: "N/A" or "NaN" is not
/// a reading of 0).
fn parse_number(state: &str) -> Option<f64> {
    state.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

/// Convert `value` reported in `unit` to the base unit of `kind` (W for
/// power, kWh for energy). A missing unit means the base unit; a unit that
/// does not fit the kind (e.g. kWh on a power sensor) is not a reading.
pub(crate) fn to_base_unit(value: f64, unit: Option<&str>, kind: Kind) -> Option<f64> {
    let unit = unit.map(str::trim).filter(|u| !u.is_empty());
    let factor = match (kind, unit) {
        (Kind::Power, None) => 1.0,
        (Kind::Power, Some(u)) => match u.to_ascii_lowercase().as_str() {
            "w" => 1.0,
            "kw" => 1e3,
            "mw" => 1e6,
            _ => return None,
        },
        (Kind::Energy, None) => 1.0,
        (Kind::Energy, Some(u)) => match u.to_ascii_lowercase().as_str() {
            "wh" => 1e-3,
            "kwh" => 1.0,
            "mwh" => 1e3,
            _ => return None,
        },
        (Kind::Number | Kind::Text, _) => 1.0,
    };
    Some(value * factor)
}

/// A usable reading of one sensor.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value<'a> {
    Num(f64),
    Text(&'a str),
}

/// The usable reading of `id` as `kind`, or None when it is not configured,
/// absent, an invalid marker, not a number, or in a unit that does not fit.
pub(crate) fn reading<'a>(
    states: &'a HashMap<String, EntityState>,
    id: Option<&str>,
    kind: Kind,
) -> Option<Value<'a>> {
    let entity = states.get(id.filter(|i| !i.trim().is_empty())?)?;
    let state = entity.state.as_str();
    if is_invalid_state(state) {
        return None;
    }
    if kind == Kind::Text {
        return Some(Value::Text(state));
    }
    let unit = entity.attributes.unit_of_measurement.as_deref();
    to_base_unit(parse_number(state)?, unit, kind).map(Value::Num)
}

pub(crate) fn snapshot_from_states(
    states: &HashMap<String, EntityState>,
    config: &Config,
    prev: Option<&PowerData>,
    now: Instant,
) -> FetchOutcome {
    let entities = &config.home_assistant.entities;
    let tz = config.home_assistant.timezone();
    let sensors = optional_sensors(entities);
    let values: HashMap<&str, Option<Value>> = sensors
        .iter()
        .map(|(key, id, kind)| (*key, reading(states, *id, *kind)))
        .collect();
    let num = |key: &str| -> f64 {
        match values[key] {
            Some(Value::Num(v)) => v,
            _ => 0.0,
        }
    };
    let text = |key: &str| -> Option<&str> {
        match values[key] {
            Some(Value::Text(t)) => Some(t),
            _ => None,
        }
    };
    let date = |key: &str| -> String {
        text(key)
            .map(|s| parse_entity_date(s, tz))
            .unwrap_or_default()
    };
    let limit = hold_limit(Duration::from_millis(
        config.home_assistant.fetch_interval_ms(),
    ));
    let required = |id: &str, prev: Option<(f64, Hold, Instant)>| -> (f64, Hold) {
        let live = match reading(states, Some(id), Kind::Power) {
            Some(Value::Num(v)) => Some(v),
            _ => None,
        };
        resolve_required(live, prev, now, limit)
    };

    let (solar, solar_hold) = required(
        &entities.solar_production,
        prev.map(|p| (p.solar, p.holds.solar, p.timestamp)),
    );
    let (grid_import, grid_import_hold) = required(
        &entities.grid_import,
        prev.map(|p| (p.grid_import, p.holds.grid_import, p.timestamp)),
    );
    let (grid_export, grid_export_hold) = required(
        &entities.grid_export,
        prev.map(|p| (p.grid_export, p.holds.grid_export, p.timestamp)),
    );
    let (load, load_hold) = required(
        &entities.load_consumption,
        prev.map(|p| (p.load, p.holds.load, p.timestamp)),
    );

    let max_solar_watts = config.home_assistant.max_solar_watts();
    let load_ratio = if max_solar_watts > 0.0 {
        (load / max_solar_watts) * 100.0
    } else {
        0.0
    };

    let data = PowerData {
        solar,
        grid_import,
        grid_export,
        load,
        load_current: num("load_current"),
        available: EntityAvailability::from_states(states, entities),
        battery_power: num("battery_power"),
        battery_voltage: num("battery_voltage"),
        battery_soc: num("battery_soc"),
        battery_temp: num("battery_temp"),
        battery_current: num("battery_current"),
        inverter_temp: num("inverter_temp"),
        inverter_voltage: num("inverter_voltage"),
        inverter_frequency: num("inverter_frequency"),
        inverter_status: text("inverter_status")
            .map(str::to_string)
            .unwrap_or_else(|| "Unknown".to_string()),
        grid_voltage: num("grid_voltage"),
        grid_ct_power: num("grid_ct_power"),
        load_power_factor: num("load_power_factor"),
        grid_power_factor: num("grid_power_factor"),
        day_battery_charge: num("day_battery_charge"),
        day_battery_discharge: num("day_battery_discharge"),
        day_grid_import: num("day_grid_import"),
        day_grid_export: num("day_grid_export"),
        day_load_energy: num("day_load_energy"),
        day_pv_energy: num("day_pv_energy"),
        total_pv_generation: num("total_pv_generation"),
        remaining_solar: num("remaining_solar"),
        dc_transformer_temp: num("dc_transformer_temp"),
        radiator_temp: num("radiator_temp"),
        essential_power: num("essential_power"),
        all_time_energy_usage_peak: num("all_time_energy_usage_peak"),
        all_time_energy_usage_peak_date: date("all_time_energy_usage_peak_date"),
        all_time_load_peak: num("all_time_load_peak"),
        all_time_pv_power_peak: num("all_time_pv_power_peak"),
        all_time_pv_power_peak_date: date("all_time_pv_power_peak_date"),
        all_time_pv_yield_peak: num("all_time_pv_yield_peak"),
        all_time_pv_yield_peak_date: date("all_time_pv_yield_peak_date"),
        daily_pv_power_peak: num("daily_pv_power_peak"),
        daily_pv_power_peak_date: date("daily_pv_power_peak_date"),
        load_ratio,
        night_consume: num("night_consume"),
        pv_forecast_remain: num("pv_forecast_remain"),
        pv_forecast_today: num("pv_forecast_today"),
        load_energy_yesterday: num("load_energy_yesterday"),
        load_energy_total: num("load_energy_total"),
        day_consume: num("day_consume"),
        timestamp: now,
        holds: RequiredHolds {
            solar: solar_hold,
            grid_import: grid_import_hold,
            grid_export: grid_export_hold,
            load: load_hold,
        },
    };

    // Configured sensors with no usable reading: absent, invalid marker,
    // not a number, or a unit that does not fit. Sorted for display.
    let mut missing: Vec<String> = [
        (&entities.solar_production, solar_hold),
        (&entities.grid_import, grid_import_hold),
        (&entities.grid_export, grid_export_hold),
        (&entities.load_consumption, load_hold),
    ]
    .into_iter()
    .filter(|(_, hold)| !hold.is_live())
    .map(|(id, _)| id.clone())
    .chain(
        sensors
            .iter()
            .filter(|(key, id, _)| {
                id.is_some_and(|i| !i.trim().is_empty()) && values[key].is_none()
            })
            .filter_map(|(_, id, _)| id.map(str::to_string)),
    )
    .collect();
    missing.sort();
    missing.dedup();

    FetchOutcome { data, missing }
}

/// Home Assistant marker states meaning "no valid reading" (case-insensitive,
/// whitespace-trimmed). An entity reporting one of these is treated as
/// unavailable rather than parsed to a fake 0.0.
fn is_invalid_state(state: &str) -> bool {
    matches!(
        state.trim().to_ascii_lowercase().as_str(),
        "" | "unknown" | "unavailable" | "none" | "null"
    )
}

/// Delay before the next fetch: the configured interval while healthy, then
/// doubling per consecutive failure up to a 30s ceiling — a down Home
/// Assistant in realtime mode would otherwise be retried 10x/second forever.
fn backoff_delay(interval: Duration, consecutive_failures: u32) -> Duration {
    if consecutive_failures == 0 {
        return interval;
    }
    let interval_ms = interval.as_millis().min(u64::MAX as u128) as u64;
    let factor = 1u64
        .checked_shl(consecutive_failures.min(63))
        .unwrap_or(u64::MAX);
    // Never retry faster than the healthy cadence (R10).
    Duration::from_millis(interval_ms.saturating_mul(factor))
        .min(MAX_BACKOFF)
        .max(interval)
}

/// Decide whether the wall clock and the monotonic clock diverged enough
/// between two main-loop iterations to indicate a sleep/wake (or a large
/// manual clock change). `Instant`s pause during macOS sleep, so after a nap
/// the monotonic delta stays tiny while the wall delta covers the whole nap.
/// `wall_elapsed` is `Err(d)` when the wall clock moved backwards by `d`.
pub fn clock_jump_detected(
    monotonic_elapsed: Duration,
    wall_elapsed: Result<Duration, Duration>,
) -> bool {
    let divergence = match wall_elapsed {
        Ok(wall) => wall.abs_diff(monotonic_elapsed),
        // Wall clock went backwards: the total divergence is the backwards
        // step plus whatever monotonic time actually passed.
        Err(backwards) => backwards.saturating_add(monotonic_elapsed),
    };
    divergence > CLOCK_JUMP_THRESHOLD
}

/// Parse a date string from a Home Assistant entity state into a display string.
/// Returns empty string for invalid states: "unknown", "unavailable", "null", etc.
/// Attempts to parse common date formats and reformat consistently.
/// Offset-bearing datetimes are converted to `tz`; naive datetimes are treated
/// as wall-clock time and reformatted without shifting. Both render as
/// `%Y-%m-%d %H:%M`; date-only values as `%Y-%m-%d`.
/// If parsing fails, returns the raw (trimmed) string as-is.
fn parse_entity_date(state: &str, tz: Tz) -> String {
    let state = state.trim();
    // Filter out Home Assistant special states that indicate missing/invalid data
    let lower = state.to_lowercase();
    match lower.as_str() {
        "" | "unknown" | "unavailable" | "null" | "none" | "invalid date" | "invalid" => {
            return String::new()
        }
        _ => {}
    }

    // Try RFC 3339 first: covers fractional seconds and both offset styles,
    // including the "Z" suffix ("+07:00", "+00:00", "Z").
    if let Ok(dt) = DateTime::parse_from_rfc3339(state) {
        return dt.with_timezone(&tz).format("%Y-%m-%d %H:%M").to_string();
    }

    // Space-separated datetime with an explicit offset.
    if let Ok(dt) = DateTime::parse_from_str(state, "%Y-%m-%d %H:%M:%S%.f%:z") {
        return dt.with_timezone(&tz).format("%Y-%m-%d %H:%M").to_string();
    }

    // Naive datetimes (no offset) are wall-clock values in the sensor's own
    // frame — HA template sensors typically emit local time. Reformat without
    // shifting; assuming UTC here would displace them by the tz offset.
    if let Ok(ndt) = NaiveDateTime::parse_from_str(state, "%Y-%m-%dT%H:%M:%S%.f") {
        return ndt.format("%Y-%m-%d %H:%M").to_string();
    }
    if let Ok(ndt) = NaiveDateTime::parse_from_str(state, "%Y-%m-%d %H:%M:%S%.f") {
        return ndt.format("%Y-%m-%d %H:%M").to_string();
    }

    // Try date-only
    if let Ok(nd) = NaiveDate::parse_from_str(state, "%Y-%m-%d") {
        return nd.format("%Y-%m-%d").to_string();
    }

    // Fallback: return the raw string as-is
    state.to_string()
}

/// Collect every configured entity id: the four required sensors plus each
/// optional sensor that is `Some` in the config. Used to filter the
/// `/api/states` response down to only the entities the app displays.
fn configured_entity_ids(entities: &Entities) -> HashSet<String> {
    [
        entities.solar_production.as_str(),
        entities.grid_import.as_str(),
        entities.grid_export.as_str(),
        entities.load_consumption.as_str(),
    ]
    .into_iter()
    .chain(
        optional_sensors(entities)
            .into_iter()
            .filter_map(|(_, id, _)| id),
    )
    // An optional id set to "" means not configured, not a sensor that
    // is permanently missing (C2).
    .filter(|id| !id.trim().is_empty())
    .map(str::to_string)
    .collect()
}

/// Drop entries from the front of `items` whose timestamp is older than
/// `max_age` relative to `now`. Entries are assumed ordered oldest-first, so
/// this stops at the first still-fresh entry. O(k) in the number of expired
/// entries. `timestamp` extracts the `Instant` carried by each entry.
fn prune_expired<T, F: Fn(&T) -> Instant>(
    items: &mut VecDeque<T>,
    now: Instant,
    max_age: Duration,
    timestamp: F,
) {
    while let Some(front) = items.front() {
        if now.duration_since(timestamp(front)) > max_age {
            items.pop_front();
        } else {
            break;
        }
    }
}

/// Drop oldest entries until `items` holds at most `max`. Hard safety cap on
/// top of time-based pruning so history memory is bounded in all cases.
fn enforce_entry_cap<T>(items: &mut VecDeque<T>, max: usize) {
    while items.len() > max {
        items.pop_front();
    }
}

/// Synthetic fixtures shared by the state and UI tests. Every value is made
/// up; none comes from a real installation.
#[cfg(test)]
pub(crate) mod test_fixtures {
    use super::*;

    pub(crate) use crate::demo::{entity_id_for as id_for, BASE_STATES as STATES};

    /// A `/api/states` map for `config`, minus the keys in `skip`.
    pub(crate) fn states(config: &Config, skip: &[&str]) -> HashMap<String, EntityState> {
        STATES
            .iter()
            .filter(|(key, _)| !skip.contains(key))
            .map(|(key, state)| {
                let id = id_for(config, key);
                (
                    id.clone(),
                    EntityState {
                        entity_id: id,
                        state: (*state).to_string(),
                        attributes: Default::default(),
                    },
                )
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_unit(state: &str, unit: Option<&str>) -> HashMap<String, EntityState> {
        let mut m = HashMap::new();
        m.insert(
            "sensor.x".to_string(),
            EntityState {
                entity_id: "sensor.x".to_string(),
                state: state.to_string(),
                attributes: crate::homeassistant::Attributes {
                    unit_of_measurement: unit.map(str::to_string),
                },
            },
        );
        m
    }

    #[test]
    fn parse_number_accepts_only_finite_numbers() {
        assert_eq!(parse_number("42"), Some(42.0));
        assert_eq!(parse_number(" -1234.5 "), Some(-1234.5));
        for bad in ["", "unknown", "abc", "N/A", "NaN", "inf", "-inf"] {
            assert_eq!(parse_number(bad), None, "{bad}");
        }
    }

    // U2: units are converted at the boundary from unit_of_measurement.
    #[test]
    fn units_are_converted_to_w_and_kwh() {
        assert_eq!(to_base_unit(5.2, Some("kW"), Kind::Power), Some(5200.0));
        assert_eq!(to_base_unit(5200.0, Some("W"), Kind::Power), Some(5200.0));
        assert_eq!(to_base_unit(5200.0, None, Kind::Power), Some(5200.0));
        assert_eq!(to_base_unit(1500.0, Some("Wh"), Kind::Energy), Some(1.5));
        assert_eq!(to_base_unit(1.5, Some("MWh"), Kind::Energy), Some(1500.0));
        // An energy sensor mapped to a power key is not a power reading.
        assert_eq!(to_base_unit(12.0, Some("kWh"), Kind::Power), None);
        assert_eq!(to_base_unit(52.4, Some("V"), Kind::Number), Some(52.4));
    }

    // Z7: a configured sensor is usable only with a valid reading.
    #[test]
    fn reading_rejects_markers_garbage_and_wrong_units() {
        let r = |state: &str, unit: Option<&str>, kind| {
            reading(&state_with_unit(state, unit), Some("sensor.x"), kind).map(|v| match v {
                Value::Num(n) => Ok(n),
                Value::Text(t) => Err(t.to_string()),
            })
        };
        assert_eq!(r("5.2", Some("kW"), Kind::Power), Some(Ok(5200.0)));
        assert_eq!(r("unavailable", None, Kind::Power), None);
        assert_eq!(r("N/A", None, Kind::Number), None);
        assert_eq!(r("NaN", None, Kind::Energy), None);
        assert_eq!(r("3", Some("kWh"), Kind::Power), None);
        assert_eq!(
            r("Normal", None, Kind::Text),
            Some(Err("Normal".to_string()))
        );
        assert_eq!(
            reading(&state_with_unit("1", None), None, Kind::Number),
            None
        );
        assert_eq!(
            reading(&state_with_unit("1", None), Some(""), Kind::Number),
            None
        );
        assert_eq!(
            reading(&state_with_unit("1", None), Some("sensor.y"), Kind::Number),
            None
        );
    }

    #[test]
    fn snapshot_converts_kw_sensors_and_counts_bad_ones_missing() {
        let config = crate::config::example_config();
        let mut map = super::test_fixtures::states(&config, &[]);
        let solar = &config.home_assistant.entities.solar_production;
        let s = map.get_mut(solar).unwrap();
        s.state = "5.2".into();
        s.attributes.unit_of_measurement = Some("kW".into());
        let soc_id = config.home_assistant.entities.battery_soc.clone().unwrap();
        map.get_mut(&soc_id).unwrap().state = "N/A".into();
        let out = snapshot_from_states(&map, &config, None, Instant::now());
        assert_eq!(out.data.solar, 5200.0);
        assert!(!out.data.available.battery_soc);
        assert_eq!(out.missing, vec![soc_id]);
    }

    #[test]
    fn required_sensor_holds_then_expires() {
        let t0 = Instant::now();
        let limit = Duration::from_secs(60);
        let s = |n: u64| t0 + Duration::from_secs(n);
        assert_eq!(
            resolve_required(Some(5.0), None, s(0), limit),
            (5.0, Hold::Live)
        );
        // Goes missing: hold the value, anchored at the last fresh reading.
        let held = resolve_required(None, Some((5.0, Hold::Live, s(0))), s(5), limit);
        assert_eq!(held, (5.0, Hold::Held { since: s(0) }));
        let still = resolve_required(None, Some((5.0, held.1, s(5))), s(60), limit);
        assert_eq!(still, (5.0, Hold::Held { since: s(0) }));
        // Past the limit: no value instead of a stale one shown as current.
        let gone = resolve_required(None, Some((5.0, still.1, s(60))), s(61), limit);
        assert_eq!(gone, (0.0, Hold::Expired));
        assert_eq!(
            resolve_required(None, Some((0.0, Hold::Expired, s(61))), s(70), limit),
            (0.0, Hold::Expired)
        );
        // Never seen: expired, not a fake live 0.
        assert_eq!(
            resolve_required(None, None, s(0), limit),
            (0.0, Hold::Expired)
        );
        // Comes back.
        assert_eq!(
            resolve_required(Some(7.0), Some((0.0, Hold::Expired, s(70))), s(75), limit),
            (7.0, Hold::Live)
        );
    }

    #[test]
    fn hold_limit_is_three_intervals_but_at_least_a_minute() {
        assert_eq!(hold_limit(Duration::from_secs(5)), Duration::from_secs(60));
        assert_eq!(
            hold_limit(Duration::from_secs(60)),
            Duration::from_secs(180)
        );
    }

    // M2: a sensor missing from configured_entity_ids is filtered out of
    // every response and never counted as missing. Every id configured in
    // the example (which lists every sensor) must be requested.
    #[test]
    fn configured_entity_ids_covers_every_configured_sensor() {
        let config = crate::config::example_config();
        let raw: toml::Value = toml::from_str(include_str!("../config.toml.example")).unwrap();
        let example_ids: HashSet<String> = raw["home_assistant"]["entities"]
            .as_table()
            .unwrap()
            .values()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        assert_eq!(example_ids.len(), 44);
        assert_eq!(
            configured_entity_ids(&config.home_assistant.entities),
            example_ids
        );
        // The demo/test fixture key list must stay complete too.
        assert_eq!(super::test_fixtures::STATES.len(), 44);
    }

    /// Fake source: records the (paused) time of every request and fails
    /// while `fail` is set.
    struct FakeSource {
        calls: std::sync::Mutex<Vec<tokio::time::Instant>>,
        fail: bool,
        status: Option<u16>,
    }

    impl StateSource for FakeSource {
        fn get_all_states(
            &self,
            _wanted: &HashSet<String>,
        ) -> impl std::future::Future<Output = anyhow::Result<HashMap<String, EntityState>>> + Send
        {
            self.calls.lock().unwrap().push(tokio::time::Instant::now());
            let fail = self.fail;
            let status = self.status;
            async move {
                if let Some(code) = status {
                    return Err(HttpStatus(code).into());
                }
                if fail {
                    anyhow::bail!("source down");
                }
                Ok(HashMap::new())
            }
        }
    }

    /// Run the loop until `n` results arrive; return request gaps in seconds.
    async fn request_gaps(fail: bool, n: usize) -> Vec<u64> {
        let config = crate::config::example_config(); // 5 s interval
        let source = Arc::new(FakeSource {
            calls: std::sync::Mutex::new(Vec::new()),
            fail,
            status: None,
        });
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (res_tx, mut res_rx) = mpsc::channel(8);
        let task = tokio::spawn(run_fetch_loop(source.clone(), config, cmd_rx, res_tx));
        for _ in 0..n {
            let r = res_rx.recv().await.unwrap();
            assert_eq!(r.is_err(), fail);
        }
        drop(cmd_tx);
        drop(res_rx);
        task.await.unwrap();
        let calls = source.calls.lock().unwrap();
        calls.windows(2).map(|w| (w[1] - w[0]).as_secs()).collect()
    }

    struct PanickingSource;

    impl StateSource for PanickingSource {
        async fn get_all_states(
            &self,
            _wanted: &HashSet<String>,
        ) -> anyhow::Result<HashMap<String, EntityState>> {
            panic!("boom in source")
        }
    }

    #[tokio::test]
    async fn dead_fetch_task_is_reported_to_the_ui() {
        let config = crate::config::example_config();
        let (_cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (res_tx, _res_rx) = mpsc::channel(8);
        let stopped = spawn_fetch_loop(Arc::new(PanickingSource), config.clone(), cmd_rx, res_tx);
        let message = stopped.await.expect("watcher reports the dead task");
        assert!(message.contains("boom in source"), "{message}");

        let mut app = AppState::new(config, None);
        app.fetch_task_stopped(message);
        assert!(app.fetch_stopped);
        assert!(app.error.as_deref().unwrap().contains("Restart emon"));
    }

    #[test]
    fn classify_tells_auth_from_server_from_network() {
        let auth: anyhow::Error = HttpStatus(401).into();
        assert_eq!(
            classify(&auth.context("Failed to fetch")),
            FailureKind::Auth
        );
        assert_eq!(classify(&HttpStatus(403).into()), FailureKind::Auth);
        assert_eq!(classify(&HttpStatus(500).into()), FailureKind::Server);
        let bad_json = serde_json::from_str::<u8>("x").unwrap_err();
        assert_eq!(classify(&bad_json.into()), FailureKind::Data);
        assert_eq!(
            classify(&anyhow::anyhow!("connection refused")),
            FailureKind::Network
        );
    }

    // R5: a 401 is not retried on a timer; only a manual refresh retries.
    #[tokio::test(start_paused = true)]
    async fn auth_failure_stops_automatic_retries_until_refresh() {
        let config = crate::config::example_config();
        let source = Arc::new(FakeSource {
            calls: std::sync::Mutex::new(Vec::new()),
            fail: false,
            status: Some(401),
        });
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (res_tx, mut res_rx) = mpsc::channel(8);
        let task = tokio::spawn(run_fetch_loop(source.clone(), config, cmd_rx, res_tx));
        let first = res_rx.recv().await.unwrap().unwrap_err();
        assert_eq!(first.kind, FailureKind::Auth);
        assert!(
            first.message.contains("401 Unauthorized"),
            "{}",
            first.message
        );
        tokio::time::sleep(Duration::from_secs(600)).await;
        assert_eq!(source.calls.lock().unwrap().len(), 1, "no timed retry");
        cmd_tx.send(FetchCommand::Refresh).unwrap();
        assert!(res_rx.recv().await.unwrap().is_err());
        assert_eq!(
            source.calls.lock().unwrap().len(),
            2,
            "manual refresh retries"
        );
        drop(cmd_tx);
        drop(res_rx);
        task.await.unwrap();
    }

    #[test]
    fn backoff_never_shorter_than_the_interval() {
        assert_eq!(
            backoff_delay(Duration::from_secs(60), 1),
            Duration::from_secs(60)
        );
        assert_eq!(
            backoff_delay(Duration::from_secs(60), 9),
            Duration::from_secs(60)
        );
    }

    fn ok_source() -> Arc<FakeSource> {
        Arc::new(FakeSource {
            calls: std::sync::Mutex::new(Vec::new()),
            fail: false,
            status: None,
        })
    }

    // R6: a burst of refreshes costs one extra fetch, not one each.
    #[tokio::test(start_paused = true)]
    async fn refresh_burst_is_coalesced() {
        let source = ok_source();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (res_tx, mut res_rx) = mpsc::channel(8);
        let task = tokio::spawn(run_fetch_loop(
            source.clone(),
            crate::config::example_config(),
            cmd_rx,
            res_tx,
        ));
        res_rx.recv().await.unwrap().unwrap(); // initial fetch
        for _ in 0..10 {
            cmd_tx.send(FetchCommand::Refresh).unwrap();
        }
        res_rx.recv().await.unwrap().unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert_eq!(source.calls.lock().unwrap().len(), 2);
        drop(cmd_tx);
        drop(res_rx);
        task.await.unwrap();
    }

    // R7: resuming fetches at once; pausing does not move the timer.
    #[tokio::test(start_paused = true)]
    async fn resume_fetches_immediately() {
        let source = ok_source();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (res_tx, mut res_rx) = mpsc::channel(8);
        let task = tokio::spawn(run_fetch_loop(
            source.clone(),
            crate::config::example_config(),
            cmd_rx,
            res_tx,
        ));
        res_rx.recv().await.unwrap().unwrap();
        cmd_tx.send(FetchCommand::SetPaused(true)).unwrap();
        tokio::time::sleep(Duration::from_secs(60)).await;
        assert_eq!(
            source.calls.lock().unwrap().len(),
            1,
            "no fetch while paused"
        );
        let resumed_at = tokio::time::Instant::now();
        cmd_tx.send(FetchCommand::SetPaused(false)).unwrap();
        res_rx.recv().await.unwrap().unwrap();
        let calls = source.calls.lock().unwrap().clone();
        assert_eq!(calls.len(), 2);
        assert!(calls[1] - resumed_at < Duration::from_millis(10));
        drop(cmd_tx);
        drop(res_rx);
        task.await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn fetch_loop_polls_at_the_configured_interval() {
        assert_eq!(request_gaps(false, 4).await, [5, 5, 5]);
    }

    #[tokio::test(start_paused = true)]
    async fn fetch_loop_backs_off_on_failures_up_to_30s() {
        assert_eq!(request_gaps(true, 5).await, [10, 20, 30, 30]);
    }

    #[test]
    fn snapshot_maps_every_sensor_to_its_field() {
        use super::test_fixtures::{states, STATES};
        let config = crate::config::example_config();
        let now = Instant::now();
        let out = snapshot_from_states(&states(&config, &[]), &config, None, now);
        let d = &out.data;
        let tz = config.home_assistant.timezone();
        let n = |key: &str| -> f64 {
            STATES
                .iter()
                .find(|(k, _)| *k == key)
                .unwrap()
                .1
                .parse()
                .unwrap()
        };
        let date = |key: &str| -> String {
            parse_entity_date(STATES.iter().find(|(k, _)| *k == key).unwrap().1, tz)
        };
        assert!(out.missing.is_empty(), "missing: {:?}", out.missing);
        assert_eq!(d.timestamp, now);
        let pairs: &[(&str, f64)] = &[
            ("solar_production", d.solar),
            ("grid_import", d.grid_import),
            ("grid_export", d.grid_export),
            ("load_consumption", d.load),
            ("load_current", d.load_current),
            ("load_power_factor", d.load_power_factor),
            ("essential_power", d.essential_power),
            ("battery_power", d.battery_power),
            ("battery_voltage", d.battery_voltage),
            ("battery_soc", d.battery_soc),
            ("battery_temp", d.battery_temp),
            ("battery_current", d.battery_current),
            ("inverter_temp", d.inverter_temp),
            ("inverter_voltage", d.inverter_voltage),
            ("inverter_frequency", d.inverter_frequency),
            ("dc_transformer_temp", d.dc_transformer_temp),
            ("radiator_temp", d.radiator_temp),
            ("grid_voltage", d.grid_voltage),
            ("grid_ct_power", d.grid_ct_power),
            ("grid_power_factor", d.grid_power_factor),
            ("day_battery_charge", d.day_battery_charge),
            ("day_battery_discharge", d.day_battery_discharge),
            ("day_grid_import", d.day_grid_import),
            ("day_grid_export", d.day_grid_export),
            ("day_load_energy", d.day_load_energy),
            ("day_pv_energy", d.day_pv_energy),
            ("total_pv_generation", d.total_pv_generation),
            ("remaining_solar", d.remaining_solar),
            ("all_time_energy_usage_peak", d.all_time_energy_usage_peak),
            ("all_time_load_peak", d.all_time_load_peak),
            ("all_time_pv_power_peak", d.all_time_pv_power_peak),
            ("all_time_pv_yield_peak", d.all_time_pv_yield_peak),
            ("daily_pv_power_peak", d.daily_pv_power_peak),
            ("night_consume", d.night_consume),
            ("day_consume", d.day_consume),
            ("load_energy_yesterday", d.load_energy_yesterday),
            ("load_energy_total", d.load_energy_total),
            ("pv_forecast_remain", d.pv_forecast_remain),
            ("pv_forecast_today", d.pv_forecast_today),
        ];
        for (key, got) in pairs {
            assert_eq!(*got, n(key), "field for {key}");
        }
        assert_eq!(d.inverter_status, "Normal");
        for (key, got) in [
            (
                "all_time_energy_usage_peak_date",
                &d.all_time_energy_usage_peak_date,
            ),
            (
                "all_time_pv_power_peak_date",
                &d.all_time_pv_power_peak_date,
            ),
            (
                "all_time_pv_yield_peak_date",
                &d.all_time_pv_yield_peak_date,
            ),
            ("daily_pv_power_peak_date", &d.daily_pv_power_peak_date),
        ] {
            assert!(!got.is_empty(), "date for {key}");
            assert_eq!(*got, date(key), "date for {key}");
        }
        // 1800 W load against the example's 18 kW scale.
        assert!((d.load_ratio - 10.0).abs() < 1e-9);
    }

    #[test]
    fn snapshot_holds_required_and_flags_optional_when_missing() {
        use super::test_fixtures::states;
        let config = crate::config::example_config();
        let now = Instant::now();
        let first = snapshot_from_states(&states(&config, &[]), &config, None, now).data;
        let gone = states(&config, &["solar_production", "battery_soc"]);
        let out = snapshot_from_states(&gone, &config, Some(&first), now);
        assert_eq!(out.data.solar, 5200.0, "required sensor holds last value");
        assert_eq!(out.data.holds.solar, Hold::Held { since: now });
        assert!(!out.data.available.battery_soc, "optional sensor flagged");
        assert_eq!(out.missing.len(), 2);
    }

    #[test]
    fn parse_entity_date_invalid_states_yield_empty() {
        let tz = chrono_tz::UTC;
        for s in [
            "",
            "unknown",
            "unavailable",
            "null",
            "none",
            "invalid date",
            "invalid",
            "UNKNOWN", // case-insensitive
        ] {
            assert_eq!(parse_entity_date(s, tz), "", "state {s:?}");
        }
    }

    #[test]
    fn parse_entity_date_iso8601_with_offset_is_tz_converted() {
        // 2024-01-01T00:30:00+00:00 in UTC -> Bangkok (+07:00) = 07:30 same day.
        let tz: Tz = "Asia/Bangkok".parse().unwrap();
        assert_eq!(
            parse_entity_date("2024-01-01T00:30:00+00:00", tz),
            "2024-01-01 07:30"
        );
    }

    #[test]
    fn parse_entity_date_zulu_suffix_is_tz_converted() {
        // The "Z" offset style must behave the same as "+00:00".
        let tz: Tz = "Asia/Bangkok".parse().unwrap();
        assert_eq!(
            parse_entity_date("2024-01-01T00:30:00Z", tz),
            "2024-01-01 07:30"
        );
    }

    #[test]
    fn parse_entity_date_naive_is_not_shifted() {
        // Naive datetimes are wall-clock values (HA template sensors emit
        // local time) — they must be reformatted, never timezone-shifted.
        let tz: Tz = "Asia/Bangkok".parse().unwrap();
        assert_eq!(
            parse_entity_date("2024-01-01T13:05:00", tz),
            "2024-01-01 13:05"
        );
        assert_eq!(
            parse_entity_date("2024-01-01 13:05:00", tz),
            "2024-01-01 13:05"
        );
    }

    #[test]
    fn parse_entity_date_date_only() {
        let tz = chrono_tz::UTC;
        assert_eq!(parse_entity_date("2024-03-15", tz), "2024-03-15");
    }

    #[test]
    fn parse_entity_date_garbage_passthrough() {
        let tz = chrono_tz::UTC;
        // Unrecognized-but-not-special string is returned trimmed, as-is.
        assert_eq!(parse_entity_date("  not-a-date  ", tz), "not-a-date");
    }

    #[test]
    fn prune_expired_drops_only_old_front_entries() {
        let now = Instant::now();
        let max_age = Duration::from_secs(10);
        let mut items: VecDeque<Instant> = VecDeque::new();
        // Oldest-first: 30s old, 20s old, 5s old, now.
        items.push_back(now - Duration::from_secs(30));
        items.push_back(now - Duration::from_secs(20));
        items.push_back(now - Duration::from_secs(5));
        items.push_back(now);

        prune_expired(&mut items, now, max_age, |t| *t);

        // The two entries older than 10s are dropped; the 5s and now remain.
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], now - Duration::from_secs(5));
        assert_eq!(items[1], now);
    }

    #[test]
    fn prune_expired_empty_is_noop() {
        let now = Instant::now();
        let mut items: VecDeque<Instant> = VecDeque::new();
        prune_expired(&mut items, now, Duration::from_secs(1), |t| *t);
        assert!(items.is_empty());
    }

    #[test]
    fn enforce_entry_cap_drops_oldest() {
        let mut items: VecDeque<u32> = (0..10).collect();
        enforce_entry_cap(&mut items, 4);
        assert_eq!(items, VecDeque::from(vec![6, 7, 8, 9]));
        // Already at/under the cap: no-op.
        enforce_entry_cap(&mut items, 4);
        assert_eq!(items.len(), 4);
    }

    #[test]
    fn backoff_delay_healthy_uses_interval() {
        assert_eq!(
            backoff_delay(Duration::from_millis(100), 0),
            Duration::from_millis(100)
        );
        // Intervals above the failure ceiling are untouched while healthy.
        assert_eq!(
            backoff_delay(Duration::from_secs(60), 0),
            Duration::from_secs(60)
        );
    }

    #[test]
    fn backoff_delay_doubles_per_failure_and_caps_at_30s() {
        let interval = Duration::from_millis(100);
        assert_eq!(backoff_delay(interval, 1), Duration::from_millis(200));
        assert_eq!(backoff_delay(interval, 3), Duration::from_millis(800));
        // 100ms * 2^20 far exceeds the ceiling.
        assert_eq!(backoff_delay(interval, 20), Duration::from_secs(30));
        // 5s * 2^3 = 40s, capped to 30s.
        assert_eq!(
            backoff_delay(Duration::from_secs(5), 3),
            Duration::from_secs(30)
        );
    }

    #[test]
    fn backoff_delay_huge_failure_counts_do_not_overflow() {
        assert_eq!(
            backoff_delay(Duration::from_millis(100), u32::MAX),
            Duration::from_secs(30)
        );
        // Degenerate zero interval stays zero (0 * anything).
        assert_eq!(backoff_delay(Duration::ZERO, u32::MAX), Duration::ZERO);
    }

    #[test]
    fn clock_jump_not_detected_for_normal_frames() {
        // A 100ms frame with a few ms of scheduling skew.
        assert!(!clock_jump_detected(
            Duration::from_millis(100),
            Ok(Duration::from_millis(105))
        ));
        // Identical clocks.
        assert!(!clock_jump_detected(
            Duration::from_secs(1),
            Ok(Duration::from_secs(1))
        ));
        // Exactly at the threshold is not yet a jump (strictly greater).
        assert!(!clock_jump_detected(
            Duration::ZERO,
            Ok(Duration::from_secs(5))
        ));
    }

    #[test]
    fn clock_jump_detected_after_sleep_wake() {
        // Machine slept 2h: the Instant paused (~100ms passed) while the wall
        // clock advanced the full nap.
        assert!(clock_jump_detected(
            Duration::from_millis(100),
            Ok(Duration::from_secs(7200))
        ));
    }

    #[test]
    fn clock_jump_detected_when_wall_clock_moves_backwards() {
        // NTP/manual clock set 10 minutes into the past.
        assert!(clock_jump_detected(
            Duration::from_millis(100),
            Err(Duration::from_secs(600))
        ));
        // A sub-threshold backwards nudge is tolerated.
        assert!(!clock_jump_detected(
            Duration::from_millis(100),
            Err(Duration::from_secs(2))
        ));
    }

    #[test]
    fn invalid_state_markers_are_case_insensitive() {
        for s in [
            "",
            "  ",
            "unknown",
            "Unknown",
            "UNAVAILABLE",
            "none",
            "None",
            "null",
            "NULL",
        ] {
            assert!(is_invalid_state(s), "state {s:?}");
        }
        for s in ["0", "42.5", "-1", "on", "charging"] {
            assert!(!is_invalid_state(s), "state {s:?}");
        }
    }
}
