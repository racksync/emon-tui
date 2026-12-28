//! `--demo`: synthetic data for trying the UI without Home Assistant, a
//! config file or a token. Nothing here touches the network or the disk.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use anyhow::Result;

use crate::config::Config;
use crate::homeassistant::{EntityState, StateSource};

/// (entity key, synthetic state) for all 44 sensors. Made-up values, unique
/// per sensor, shared with the tests so a swapped mapping is visible.
pub(crate) const BASE_STATES: &[(&str, &str)] = &[
    ("solar_production", "5200"),
    ("grid_import", "300"),
    ("grid_export", "150"),
    ("load_consumption", "1800"),
    ("load_current", "7.5"),
    ("load_power_factor", "0.93"),
    ("essential_power", "950"),
    ("battery_power", "2100"),
    ("battery_voltage", "52.4"),
    ("battery_soc", "64"),
    ("battery_temp", "31.5"),
    ("battery_current", "40.2"),
    ("inverter_temp", "38.5"),
    ("inverter_voltage", "230.5"),
    ("inverter_status", "Normal"),
    ("inverter_frequency", "50.01"),
    ("dc_transformer_temp", "33.5"),
    ("radiator_temp", "36.5"),
    ("grid_voltage", "229.5"),
    ("grid_ct_power", "410"),
    ("grid_power_factor", "0.98"),
    ("day_battery_charge", "8.25"),
    ("day_battery_discharge", "6.75"),
    ("day_grid_import", "1.5"),
    ("day_grid_export", "2.25"),
    ("day_load_energy", "12.5"),
    ("day_pv_energy", "18.75"),
    ("total_pv_generation", "1234.5"),
    ("remaining_solar", "3.5"),
    ("all_time_energy_usage_peak", "45.5"),
    (
        "all_time_energy_usage_peak_date",
        "2026-06-15T11:30:00+07:00",
    ),
    ("all_time_load_peak", "9800"),
    ("all_time_pv_power_peak", "17600"),
    ("all_time_pv_power_peak_date", "2026-04-02T12:10:00+07:00"),
    ("all_time_pv_yield_peak", "72.5"),
    ("all_time_pv_yield_peak_date", "2026-04-02"),
    ("daily_pv_power_peak", "13200"),
    ("daily_pv_power_peak_date", "2026-01-14T11:05:00+07:00"),
    ("night_consume", "4.5"),
    ("day_consume", "8"),
    ("load_energy_yesterday", "14.25"),
    ("load_energy_total", "2345.5"),
    ("pv_forecast_remain", "6.5"),
    ("pv_forecast_today", "21.5"),
];

/// Entity id configured for `key` in `config`.
pub(crate) fn entity_id_for(config: &Config, key: &str) -> String {
    let e = &config.home_assistant.entities;
    let required = |v: &String| Some(v.clone());
    let id = match key {
        "solar_production" => required(&e.solar_production),
        "grid_import" => required(&e.grid_import),
        "grid_export" => required(&e.grid_export),
        "load_consumption" => required(&e.load_consumption),
        "load_current" => e.load_current.clone(),
        "load_power_factor" => e.load_power_factor.clone(),
        "essential_power" => e.essential_power.clone(),
        "battery_power" => e.battery_power.clone(),
        "battery_voltage" => e.battery_voltage.clone(),
        "battery_soc" => e.battery_soc.clone(),
        "battery_temp" => e.battery_temp.clone(),
        "battery_current" => e.battery_current.clone(),
        "inverter_temp" => e.inverter_temp.clone(),
        "inverter_voltage" => e.inverter_voltage.clone(),
        "inverter_status" => e.inverter_status.clone(),
        "inverter_frequency" => e.inverter_frequency.clone(),
        "dc_transformer_temp" => e.dc_transformer_temp.clone(),
        "radiator_temp" => e.radiator_temp.clone(),
        "grid_voltage" => e.grid_voltage.clone(),
        "grid_ct_power" => e.grid_ct_power.clone(),
        "grid_power_factor" => e.grid_power_factor.clone(),
        "day_battery_charge" => e.day_battery_charge.clone(),
        "day_battery_discharge" => e.day_battery_discharge.clone(),
        "day_grid_import" => e.day_grid_import.clone(),
        "day_grid_export" => e.day_grid_export.clone(),
        "day_load_energy" => e.day_load_energy.clone(),
        "day_pv_energy" => e.day_pv_energy.clone(),
        "total_pv_generation" => e.total_pv_generation.clone(),
        "remaining_solar" => e.remaining_solar.clone(),
        "all_time_energy_usage_peak" => e.all_time_energy_usage_peak.clone(),
        "all_time_energy_usage_peak_date" => e.all_time_energy_usage_peak_date.clone(),
        "all_time_load_peak" => e.all_time_load_peak.clone(),
        "all_time_pv_power_peak" => e.all_time_pv_power_peak.clone(),
        "all_time_pv_power_peak_date" => e.all_time_pv_power_peak_date.clone(),
        "all_time_pv_yield_peak" => e.all_time_pv_yield_peak.clone(),
        "all_time_pv_yield_peak_date" => e.all_time_pv_yield_peak_date.clone(),
        "daily_pv_power_peak" => e.daily_pv_power_peak.clone(),
        "daily_pv_power_peak_date" => e.daily_pv_power_peak_date.clone(),
        "night_consume" => e.night_consume.clone(),
        "day_consume" => e.day_consume.clone(),
        "load_energy_yesterday" => e.load_energy_yesterday.clone(),
        "load_energy_total" => e.load_energy_total.clone(),
        "pv_forecast_remain" => e.pv_forecast_remain.clone(),
        "pv_forecast_today" => e.pv_forecast_today.clone(),
        other => panic!("unknown sensor key {other}"),
    };
    id.unwrap_or_else(|| panic!("example config has no id for {key}"))
}

/// Generates a plausible, slowly changing state map from `BASE_STATES`.
pub struct DemoSource {
    config: Config,
    start: Instant,
}

impl DemoSource {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            start: Instant::now(),
        }
    }

    /// State map at `t` seconds after start. Pure, so it is testable.
    fn states_at(&self, t: f64, wanted: &HashSet<String>) -> HashMap<String, EntityState> {
        let solar = 5200.0 + 800.0 * (t / 30.0).sin();
        let load = 1800.0 + 300.0 * (t / 7.0).sin();
        let (import, export) = (300.0, 150.0);
        let battery = solar + import - load - export;
        let soc = 64.0 + 2.0 * (t / 120.0).sin();
        BASE_STATES
            .iter()
            .map(|(key, base)| {
                let state = match *key {
                    "solar_production" => format!("{solar:.0}"),
                    "load_consumption" => format!("{load:.0}"),
                    "battery_power" => format!("{battery:.0}"),
                    "battery_soc" => format!("{soc:.1}"),
                    _ => (*base).to_string(),
                };
                (entity_id_for(&self.config, key), state)
            })
            .filter(|(id, _)| wanted.contains(id))
            .map(|(id, state)| {
                (
                    id.clone(),
                    EntityState {
                        entity_id: id,
                        state,
                        attributes: Default::default(),
                    },
                )
            })
            .collect()
    }
}

impl StateSource for DemoSource {
    fn get_all_states(
        &self,
        wanted: &HashSet<String>,
    ) -> impl std::future::Future<Output = Result<HashMap<String, EntityState>>> + Send {
        let states = self.states_at(self.start.elapsed().as_secs_f64(), wanted);
        async move { Ok(states) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_covers_every_configured_sensor_with_numbers() {
        let config = crate::config::demo_config();
        let wanted: HashSet<String> = BASE_STATES
            .iter()
            .map(|(k, _)| entity_id_for(&config, k))
            .collect();
        let demo = DemoSource::new(config);
        for t in [0.0, 13.0, 600.0] {
            let states = demo.states_at(t, &wanted);
            assert_eq!(states.len(), 44);
            let solar = &states[&demo.config.home_assistant.entities.solar_production];
            assert!(solar.state.parse::<f64>().unwrap() > 0.0);
        }
    }
}
