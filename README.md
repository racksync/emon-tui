<div align="center">

  <!-- Logo/Icon -->
  <h1>EMON TUI</h1>

  <!-- Badges -->
  [![Homebrew](https://img.shields.io/badge/dynamic/json?color=brightgreen&label=homebrew&prefix=v&query=%24.emon_tui.version&url=https%3A%2F%2Fraw.githubusercontent.com%2Fracksync%2Fhomebrew-emon-tui%2Fmain%2Femon-tui.json)](https://github.com/racksync/homebrew-emon-tui)
  [![CI](https://github.com/racksync/emon-tui/actions/workflows/rust.yml/badge.svg)](https://github.com/racksync/emon-tui/actions/workflows/rust.yml)
  [![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](https://opensource.org/licenses/MIT)

  <!-- Tagline -->
  Home Assistant Real-time energy monitoring in your terminal

  [Features](#features) • [Install](#installation) • [Config](#configuration) • [Usage](#usage)

  <img src="emon-tui.png" width="1000" alt="emon-tui screenshot">

</div>

---

## Features

- **Real-time power monitoring** from Home Assistant entities
- **Visual gauges** with dynamic gradients for Solar, Load, and Battery
- **Line charts** showing power history with Braille markers
- **Animated status** indicator with live updates
- **Battery monitoring** - SOC, voltage, current, temperature
- **Temperature warnings** with dynamic color coding
- **Grid monitoring** - voltage, frequency, power factor
- **Daily energy tracking** - charge, discharge, import, export
- **Trend indicators** (Rising, Falling, Stable)
- **Configurable update interval** (realtime ~100ms or any interval in seconds)
- **macOS native** - Intel and Apple Silicon

---

## Installation

### Homebrew (macOS)

```bash
brew tap racksync/homebrew-emon-tui
brew install emon-tui
```

### Build from source

```bash
git clone https://github.com/racksync/emon-tui.git
cd emon-tui
cargo build --release
```

The binary will be at `target/release/emon`.

---

## Configuration

On first run, **emon** creates `~/.emon/config.toml`. Edit it with your Home Assistant details:

### Basic Setup

```toml
[home_assistant]
url = "http://homeassistant.local:8123"
token = "your_long_lived_access_token_here"

# System Settings
max_solar_power = 18000.0          # Max solar in Watts (for gauge scaling)
battery_float_voltage = 54.0       # Battery float voltage threshold
battery_capacity_kwh = 15.36       # Battery capacity in kWh
history_duration = "120s"          # History duration (s/m/h)
timezone = "Asia/Bangkok"          # Display timezone
max_daily_energy = 100.0           # Max daily energy for charts
fetch_interval_seconds = 5         # Update interval (0 = realtime)
```

`fetch_interval_seconds` accepts any positive number of seconds; `0` enables realtime mode (~100ms). Note that realtime mode polls the full `/api/states` endpoint about 10 times per second, which can be heavy on large Home Assistant instances.

### Sensor Entities

```toml
[home_assistant.entities]
# Core Power Sensors (Required)
solar_production = "sensor.solar_production"
grid_import = "sensor.grid_import"
grid_export = "sensor.grid_export"
load_consumption = "sensor.load_consumption"

# Optional: Battery, Inverter, Grid, Daily Energy, Statistics...
# See config.toml.example for all 44 sensors
```

### Getting your Home Assistant Token

1. Open Home Assistant → User profile (bottom left)
2. Scroll to "Long-Lived Access Tokens"
3. Click "Create Token" → Name it "emon"
4. Copy token to `config.toml`

---

## Usage

```bash
# Run
emon

# Show version
emon -v

# Custom config
emon -c /path/to/config.toml

# Try the UI with synthetic data (no Home Assistant, config or token needed)
emon --demo

# Help
emon -h
```

**Controls:**

| Key | Action |
|-----|--------|
| `q` / `Esc` / `Ctrl+C` | Quit |
| `Space` / `p` | Pause / resume polling |
| `r` | Manual refresh (works while paused) |
| `?` | Toggle help overlay |
| Any key | Dismiss error popup |

**Terminal size:** emon refuses to draw below 60×25 (so a default 80×24 terminal is too small). About 120×45 shows everything; at 120×40 the Summary & Statistics card shows 10 of 12 rows and ends with `+N more rows`.

**Units:** power sensors may report W, kW or MW and energy sensors Wh, kWh or MWh (from the sensor's `unit_of_measurement`); emon converts them. A sensor whose unit does not fit its key (for example a kWh sensor under a power key), or whose state is not a number, shows `N/A` and is counted as unavailable.

**Status indicators:**
- `(held)` next to a solar, load or grid value: that required sensor is missing right now and its last good reading is shown. After `max(3 × fetch interval, 60 s)` it is replaced by `N/A`.
- `N/A`: the sensor is configured but missing, reporting `unknown`/`unavailable`, not a number, or in a unit that does not fit.
- `--`: no data has arrived yet.

**Only what you configure is shown:** an optional sensor whose key is removed from the config (or set to `""`) is hidden, not shown as `N/A`. A card with nothing configured is hidden too (for example no battery sensors means no BATTERY card, no SOC gauge and no battery line in the chart), and the tables shrink so the chart gets the room. The 4 required sensors are always shown. If you copied the whole example config, delete the lines for sensors you do not have, or they will show `N/A`.

---

## Supported Sensors (44)

### Core Power (required)
- Solar production • Grid import/export • Load consumption

### Battery
- Power • Voltage • SOC • Temperature • Current

### Inverter
- Temperature • Voltage • Status • Frequency

### Grid
- Voltage • CT power • Power factor

### Daily Energy
- Battery charge/discharge • Grid import/export • Load • PV

### Statistics
- All-time peaks • Daily peaks • PV forecast • Consumption totals

---

## Color Coding

**Battery SOC** uses a continuous rainbow gradient — red at 0% shifting through orange, yellow, green, and cyan to blue at 100%.

| Metric | Green | Yellow | Red |
|--------|-------|--------|-----|
| **Voltage** | ≥220V (White) | 210-220V | <210V |
| **Temperature** | <35°C (White) | ≥35°C | - |
| **Current** | <80A (White) | 80-100A | ≥100A |

---

## Troubleshooting

**No data showing?**
- Verify entity IDs match Home Assistant exactly
- Check sensors return numeric values (Watts)
- Press any key to dismiss error popup

**Connection issues?**
- Verify Home Assistant URL is accessible
- Ensure Home Assistant is running
- Network errors are retried automatically with backoff up to 30 s

**Config error at startup?**
- emon rejects keys it does not know (usually a typo), empty required entity ids, and URLs with a user name, password, query or fragment. The message names the key and the file.

**AUTHENTICATION FAILED?**
- The token was rejected (HTTP 401/403). Create a new long-lived token, put it in the config, then press `r`. emon does not retry a rejected token on its own.

**Terminal left in a strange state?**
- emon restores the terminal on quit, on errors and on SIGTERM/SIGHUP/SIGINT. If a terminal is ever left broken, type `reset` and press Enter.

**History chart empty?**
- Increase `history_duration` in config
- History is in-memory only (not persistent)

---

## Development

```bash
# Build
cargo build

# Run tests
cargo test

# Run clippy
cargo clippy

# Format code
cargo fmt
```

### Dependencies

- **ratatui** - TUI framework
- **tokio** - Async runtime
- **reqwest** - HTTP client
- **serde** - Serialization
- **chrono** - Date/time handling

---

## About RACKSYNC

<div align="center">

**ALL ABOUT AUTOMATION**

[![Website](https://img.shields.io/badge/website-racksync.com-blue)](https://www.racksync.com)
[![GitHub](https://img.shields.io/badge/github-racksync-black)](https://github.com/racksync)

</div>

**RACKSYNC CO., LTD.** is a technology company based in Thailand specializing in:

- **Home Automation** - Smart home solutions with Home Assistant
- **DevOps Solutions** - CI/CD, monitoring, and infrastructure
- **Cloud Infrastructure** - Docker, Kubernetes, and cloud services
- **System Integration** - End-to-end automation solutions

### Our Projects

| Project | Description | Stars |
|---------|-------------|-------|
| [hass-addons-suite](https://github.com/racksync/hass-addons-suite) | Home Assistant Add-ons |
| [hass-addons-cloudflared-tunnel](https://github.com/racksync/hass-addons-cloudflared-tunnel) | Cloudflare Tunnel Add-on |
| [hass-addons-multipoint-zigbee](https://github.com/racksync/hass-addons-multipoint-zigbee) | Zigbee2MQTT Coordinator |
| [emon-tui](https://github.com/racksync/emon-tui) | Energy Monitoring TUI |

**30 repositories** • **71 stars** • [View all projects](https://github.com/racksync?tab=repositories)

---

## License

MIT © [RACKSYNC CO., LTD.](https://github.com/racksync)

---

<div align="center">

  **Star us on GitHub — it helps!**

</div>
