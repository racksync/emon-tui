use anyhow::{Context, Result};
use reqwest::header::{ACCEPT, AUTHORIZATION};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Deserialize)]
pub struct EntityState {
    pub entity_id: String,
    pub state: String,
    /// Only the unit is read; every other attribute is skipped.
    #[serde(default)]
    pub attributes: Attributes,
}

#[derive(Debug, Default, Deserialize)]
pub struct Attributes {
    #[serde(default)]
    pub unit_of_measurement: Option<String>,
}

pub struct HomeAssistant {
    url: String,
    token: String,
    client: reqwest::Client,
}

// Manual impl so a debug print can never leak the bearer token.
impl std::fmt::Debug for HomeAssistant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HomeAssistant")
            .field("url", &self.url)
            .field("token", &"<redacted>")
            .finish_non_exhaustive()
    }
}

impl HomeAssistant {
    pub fn new(url: String, token: String) -> Self {
        // A LAN Home Assistant never legitimately redirects; refusing them
        // also prevents the Authorization header from following a same-host
        // https -> http downgrade.
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();

        Self { url, token, client }
    }

    /// Fetch every entity state in a single request to `GET /api/states`,
    /// keeping only entries whose `entity_id` is in `wanted`.
    ///
    /// Returns a map keyed by `entity_id`. On transport or parse failure the
    /// error is propagated so the caller can surface it (e.g. the error popup).
    pub async fn get_all_states(
        &self,
        wanted: &HashSet<String>,
    ) -> Result<HashMap<String, EntityState>> {
        let url = format!("{}/api/states", self.url.trim_end_matches('/'));

        let response = self
            .client
            .get(&url)
            .header(AUTHORIZATION, format!("Bearer {}", self.token))
            .header(ACCEPT, "application/json")
            .send()
            .await
            .context("Failed to fetch entity states")?;

        if !response.status().is_success() {
            return Err(HttpStatus(response.status().as_u16()).into());
        }

        let states: Vec<EntityState> = response
            .json()
            .await
            .context("Failed to parse /api/states response")?;

        let map = states
            .into_iter()
            .filter(|s| wanted.contains(&s.entity_id))
            .map(|s| (s.entity_id.clone(), s))
            .collect();

        Ok(map)
    }
}

/// Non-success HTTP status from `/api/states`, kept typed so the fetch loop
/// can tell a bad token (401/403) from a server problem.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HttpStatus(pub u16);

impl std::fmt::Display for HttpStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let reason = reqwest::StatusCode::from_u16(self.0)
            .ok()
            .and_then(|s| s.canonical_reason())
            .unwrap_or("");
        write!(
            f,
            "Home Assistant API returned status {} {} for /api/states",
            self.0, reason
        )
    }
}

impl std::error::Error for HttpStatus {}

/// Where the fetch loop gets entity states from: Home Assistant in normal
/// runs, a synthetic generator in `--demo`, a fake in tests.
pub trait StateSource: Send + Sync + 'static {
    fn get_all_states(
        &self,
        wanted: &HashSet<String>,
    ) -> impl std::future::Future<Output = Result<HashMap<String, EntityState>>> + Send;
}

impl StateSource for HomeAssistant {
    fn get_all_states(
        &self,
        wanted: &HashSet<String>,
    ) -> impl std::future::Future<Output = Result<HashMap<String, EntityState>>> + Send {
        HomeAssistant::get_all_states(self, wanted)
    }
}
