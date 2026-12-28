# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project Overview

emon-tui is a Rust terminal UI application that displays real-time energy monitoring data from Home Assistant. It polls Home Assistant's REST API for sensor entity states (solar, battery, grid, load, inverter) and renders them as gauges, charts, and tables using ratatui.

## Build & Development Commands

```bash
cargo build                # Debug build
cargo build --release      # Release build (binary: target/release/emon)
cargo run --release        # Build and run
cargo test                 # Run all tests
cargo test parse_entity_date   # Run tests matching a name substring
EMON_BLESS=1 cargo test golden # Regenerate golden frames after an intended UI change (review the diff)
cargo run -- --demo            # Run with synthetic data, no Home Assistant needed
cargo test state::tests        # Run one module's test suite
cargo clippy --all-targets --all-features -- -D warnings  # Lint (CI enforced, zero warnings)
cargo fmt --all -- --check # Format check
cargo fmt                  # Auto-format
```

The binary name is `emon` (not `emon-tui`), configured in Cargo.toml `[[bin]]`. CLI args are parsed with clap: `-c`/`--config` for custom config path, `--demo` for synthetic data (built-in config, never reads or creates `~/.emon`; conflicts with `-c`), `-h`/`--help`, `-v`/`--version` (clap's version string comes from `env!("CARGO_PKG_VERSION")`, so Cargo.toml is the single source of truth).

Unit tests live in `#[cfg(test)]` modules: `src/state.rs` (parsing, snapshot mapping of all 44 sensors, required-sensor hold, pruning, backoff, clock jump, fetch-loop cadence and auth handling with paused tokio time and a fake `StateSource`, dead-task reporting), `src/config.rs` (durations, validation, default template), `src/ui.rs` (golden text frames in `tests/golden/`, cell-color checks, popup text, `time_axis`, a no-panic size sweep) and `src/demo.rs`. There is no lib target, so everything is tested from inside `src/`. All fixture values are synthetic (`src/demo.rs::BASE_STATES`); never put real site data in tests or goldens. The Makefile is a thin cargo wrapper (its `install` target installs `target/release/emon`).

## Architecture

Two concurrent halves connected by channels: a **UI loop** (main thread) that never awaits the network, and a **background fetch task** (`tokio::spawn`) that owns the HTTP client and does all polling.

- **`main.rs`** — Startup: `config.validate()` fails to stderr before the terminal is touched (skipped for `--demo`). A `TerminalGuard` owns raw mode + alternate screen and restores them on drop (normal quit, `?` errors, SIGTERM/SIGHUP/SIGINT via a flag checked each frame). The panic hook restores the terminal only for panics on the main (UI) thread. Spawns the fetch loop through `state::spawn_fetch_loop` with an `Arc<HomeAssistant>` (or `demo::DemoSource`) and a `Config` clone; the returned oneshot reports if the task dies, which the UI shows as an error. Two channels: an **unbounded** command channel (UI → task: `FetchCommand::Refresh` / `SetPaused`, so a keypress never blocks or drops) and a **bounded(8)** result channel (task → UI: `Result<FetchOutcome, FetchFailure>`, drained non-blockingly with `try_recv` every frame). The UI loop redraws at 100ms and only ever touches `AppState` — quit latency stays under 100ms even while HA is unreachable mid-timeout. Each iteration runs the **sleep/wake guard**: it compares wall-clock vs monotonic elapsed and calls `app.handle_clock_jump()` on divergence (>5s) to drop stale history and sends `FetchCommand::ClockJump` so the task forgets held values and fetches at once. Keybindings: `q`/`Esc`/`Ctrl+C` quit, `space`/`p` pause/resume (sends `SetPaused`), `r` force one immediate fetch even while paused (sends `Refresh`), `?` help overlay. The help overlay is modal — the next key press only closes it and is consumed. An unacknowledged error popup swallows the first non-quit key (sets `error_acknowledged`); quit keys still quit.
- **`config.rs`** — Deserializes `~/.emon/config.toml` (TOML), creating a default on first run from `config.toml.example` (`include_str!`, so the example is the single template) written atomically (temp file + rename) with mode 0600 in a 0700 dir; an existing world/group-readable config is tightened to 0600 on load. `Config::normalize()` trims `url`/`token`/`timezone`/`history_duration` so runtime uses exactly what `validate()` checked. `validate()` checks: http(s) `url`; non-empty `token` that isn't the template placeholder; `history_duration`/`history_seconds` parseable, non-zero, ≤ 48h; `fetch_interval_seconds` ≤ 24h; `max_solar_power` finite/positive/≤ 1MW; `max_daily_energy`/`battery_capacity_kwh`/`battery_float_voltage` finite/positive; valid IANA `timezone`; required entity ids non-empty; the URL is parsed (http/https, host, no user:password, no query/fragment). `load_config_at` returns `Loaded::{Config, CreatedDefault}`: a missing default path is created and main prints next steps and exits 0, while a missing `-c` path is an error that creates nothing. Keys not in `config.toml.example` (plus deprecated `history_seconds`) are rejected by `unknown_keys`. Validation errors get the real file path appended in main. Accessors centralize defaults: `fetch_interval_ms()`, `timezone() -> Tz`, `max_solar_watts()`. Only 4 entities are required (`solar_production`, `grid_import`, `grid_export`, `load_consumption`); all others are `Option<String>`.
- **`homeassistant.rs`** — Thin reqwest client, Bearer auth, 5s timeout, redirects disabled (`Policy::none()`, so a downgrade redirect can't leak the token), manual `Debug` impl redacting the token. Implements the `StateSource` trait (also implemented by `demo::DemoSource` and test fakes). A non-success status is returned as a typed `HttpStatus`. `get_all_states(&self, wanted: &HashSet<String>)` calls `GET /api/states` once and returns a `HashMap<String, EntityState>` filtered to the configured ids. `EntityState` deserializes `entity_id`, `state` and only `attributes.unit_of_measurement` (all other attributes are skipped).
- **`state.rs`** — `run_fetch_loop` is the async task: `tokio::select!` over the command channel and a backoff-scheduled sleep; first fetch is immediate, then every `fetch_interval_ms()`, backing off `min(interval * 2^failures, 30s)` on consecutive failures; after an `Auth` failure (401/403) timed retries stop until a manual `Refresh`. Failures are `FetchFailure { kind: FailureKind, message }` (`classify` walks the anyhow chain: Auth/Server/Data/Network). `fetch_power_data` only does the HTTP call; the pure `snapshot_from_states(states, config, prev, now)` builds the snapshot. `optional_sensors(entities)` is the one list of the 40 optional sensors with their `Kind` (Power→W, Energy→kWh, Number, Text); `reading(states, id, kind)` returns a usable value only for a valid, finite number in a unit that fits the kind (converted by `to_base_unit`), and that list drives availability, values, `configured_entity_ids` and the missing count. The four required sensors carry a `Hold` (Live / Held since the last fresh reading / Expired after `hold_limit` = max(3×interval, 60s)). The apply half `AppState::apply(result)` pushes to history, prunes by elapsed monotonic time (`Instant`), enforces `MAX_HISTORY_ENTRIES` (50k) cap, and updates `last_fetch`/`last_update`/`error`/`consecutive_failures`/`missing_entities`. `EntityAvailability::from_states` computes availability per fetch (configured AND present AND state not an invalid marker); `EntityAvailability` has no pre-first-fetch value; before the first fetch there is no snapshot. `PowerData` is the per-fetch snapshot (carries a `timestamp: Instant`).
- **`demo.rs`** — `DemoSource`: slowly varying synthetic states built from `BASE_STATES` (also the test fixtures) and `entity_id_for` (key → configured id).
- **`ui.rs`** — `render(frame, &AppState)` calls `render_at(frame, app, now_mono, now_wall)`, a pure function of its inputs (no clock reads inside), which is what the golden tests drive. Layout: header, 3 gauges (solar/load/SOC), combined table grid, downsampled power history chart, footer; minimum 60x25 terminal (smaller renders a clamped notice). Layout gives the tables up to 26 rows while the chart keeps 10, so about 120x45 shows everything; the summary card ends with `+N more rows` when cut. The chart x axis is time (seconds before the newest sample) and lines break at gaps (`chart_segments`); the y axis uses `y_axis` (1/2/5 steps); trends use a dead band (`trend_label`). Shared helpers: `mod theme` (palette consts + style fns), `fmt_opt`/`REDACTED` (the `"******"` redaction), `kv_row`/`card`/`gauge` factories. The header shows a staleness indicator from `last_update` (LIVE ≤ 1.5× interval, SYNC ≤ 3×, STALE otherwise), a PAUSED marker, and a `⚠ N sensor(s) unavailable` warning driven by `missing_entities`.

## Key Design Decisions

- The UI loop never blocks on I/O; all fetching is in the background task, so input and redraw stay responsive during outages. Error contract: a failure sends `Err(FetchFailure)` → `app.error` + `app.error_kind` → popup whose title and next step follow the kind (no "retrying" text when nothing will retry) (dismissable via `error_acknowledged`, which hides the popup but keeps the header error state until a fetch succeeds).
- **Missing/invalid entities are honest**: a configured id absent from the response, or reporting `unknown`/`unavailable`/etc., is not available → renders `"******"` (optional sensors) or shows the previous value marked `(held)` for a bounded time, then `"******"` (the 4 required sensors), never a fake live `0.0`. Before the first fetch values show `--`; warning colors apply only to real readings; chart series leave gaps for unavailable/held samples. `missing_entities` (computed by `unavailable_entities`: configured ids that are absent OR present-but-invalid, covering required and optional alike) surfaces the count in the header, so a required sensor silently held at last-known-good is not masked by a LIVE badge.
- History is a `VecDeque<PowerData>` pruned by elapsed monotonic time against `history_duration` (`prune_expired`), then hard-capped at 50k entries. The chart downsamples by iterating history directly (no per-frame `Vec` clones) to ~2× the chart width.
- The UI is fully stateless — `render()` takes an immutable reference to `AppState` and builds the entire frame each tick.
- Date fields from HA are parsed through multiple format attempts (RFC 3339 including "Z", offset-bearing, naive, date-only). Offset-bearing timestamps convert to the configured timezone; naive timestamps are wall-clock and never shifted. Invalid HA states are filtered to empty strings; non-finite numeric states ("NaN", "inf") parse to 0.0. Gauge ratios are clamped `0.0..=1.0` (ratatui asserts this).
- Pure logic lives in free functions with unit tests (`parse_entity_value`, `parse_entity_date`, `prune_expired`, `clock_jump_detected`, `backoff_delay` in `state.rs`; `parse_duration` + validation in `config.rs`). Keep new parsing/decision logic in this style so it is testable without HTTP or a terminal.
- macOS-only build targets (x86_64-apple-darwin, aarch64-apple-darwin) in CI.

## Adding a New Sensor Entity

1. **`config.rs`** — Add `Option<String>` field to `Entities`
   Also add the key to `config.toml.example` (the first-run template).
2. **`state.rs`** — Add `(key, e.key.as_deref(), Kind)` to `optional_sensors` (this also adds it to the fetch filter and the missing count), the field to `EntityAvailability` (`ok["key"]` in `from_states`) and to `PowerData` (`num("key")` / `date("key")` in `snapshot_from_states`). A key typo panics in every test.
3. **`demo.rs`** — Add a synthetic value to `BASE_STATES` and a match arm to `entity_id_for`.
4. **`ui.rs`** — Add display in the appropriate section, gating visibility on `available.X` (use `fmt_opt` for redaction).

## CI & Releases

`rust.yml` runs on push/PR to main: test, clippy (warnings = errors), format check, cross-compile builds for both macOS architectures, and a `cargo audit` job; all cargo invocations use `--locked`, third-party actions are pinned to commit SHAs, and top-level permissions are read-only.

Pushing a `v*.*.*` tag triggers `release.yml`: a `check` job (tests + clippy + a tag-vs-`Cargo.toml` version-consistency assertion) gates the build, which strips both macOS binaries and uploads tarballs plus `checksums.txt` and creates a GitHub release. Prerelease is detected by regex `(alpha|beta|rc|b[0-9])` against the tag. Shell steps route `github.ref_name`/matrix values through `env:` (no direct interpolation).

The version string lives only in `Cargo.toml` (clap reads `CARGO_PKG_VERSION`); the release workflow asserts the pushed tag matches it.

The Homebrew tap is the `homebrew-emon-tui` git submodule (github.com/racksync/homebrew-emon-tui) containing the Formula; the README homebrew badge reads `emon-tui.json` from the tap repo's main branch, so the tap must be updated when releasing.
