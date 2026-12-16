<div align="center">
  <img src="docs/assets/app-icon.png" width="96" alt="PowerMonitor icon" />
  <h1>PowerMonitor</h1>
  <p><strong>A native, lightweight, local-first power monitor and energy history tool for Windows</strong></p>
  <p>
    <a href="https://github.com/JunGuZ/power-monitor/actions/workflows/ci.yml"><img src="https://github.com/JunGuZ/power-monitor/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
    <img src="https://img.shields.io/badge/Windows-10%20%7C%2011-2B67DB?logo=windows&logoColor=white" alt="Windows 10 / 11" />
    <img src="https://img.shields.io/badge/Rust-2021-orange?logo=rust&logoColor=white" alt="Rust 2021" />
    <img src="https://img.shields.io/badge/Storage-SQLite-003B57?logo=sqlite&logoColor=white" alt="SQLite" />
    <img src="https://img.shields.io/badge/License-MIT-22A06B" alt="MIT License" />
  </p>
  <p><a href="README.md">中文</a> · English · <a href="docs/FAQ.md">FAQ (Chinese)</a> · <a href="CONTRIBUTING.md">Contributing</a></p>
</div>

![PowerMonitor social preview](docs/assets/social-preview.png)

PowerMonitor is a native Windows desktop app written in Rust and Win32. No Electron, no account, no cloud. Readings, daily energy, and history curves are stored locally in SQLite.

The goal is to **show what Windows actually reports** without pretending uncertain values are measurements: on battery it uses the battery discharge rate reported by Windows; on AC or desktops it uses a tunable estimation model and labels it as an estimate. GPU power or temperature that the driver does not expose is shown as `—`.

> Screenshots use demo data. Actual readings depend on your hardware, drivers, and workload.

## Highlights

- **Live dashboard**: estimated/measured total power, today's energy, CPU utilization, per-adapter GPU load/power/temperature, and a smooth 10-minute power chart.
- **Multi-adapter GPU support**: DXGI enumeration excludes software/virtual adapters; load comes from Windows PDH GPU Engine counters matched by adapter LUID; NVIDIA power/temperature uses NVML with multi-device LUID/UUID matching.
- **Local SQLite history**: minute-level daily energy buckets plus persistent 10-second detail samples for zoomable history.
- **Date rollover**: local-day accounting splits energy at midnight; sleep, shutdown, and time when the app is not running are not backfilled.
- **Argus-style history exploration**: open a day, drag-select a time range on the chart, click "Zoom to selection", repeat down to a 10-minute window. Hover shows a guide line plus time and power values. Reset returns to the full day.
- **Tray & autostart**: close-to-tray mode, auto-start on login via the current-user `HKCU\...\Run` key (no admin required), optional hidden startup.
- **Small and native**: a single release executable (~2 MB) using GDI/GDI+ with no browser runtime.
- **Privacy-first**: no network requests, no telemetry, no update checker, no accounts.

## Screenshots

| Live dashboard | Selecting a range | Hover readout |
| --- | --- | --- |
| ![Live](docs/assets/live-dashboard.png) | ![Selection](docs/assets/history-selection.png) | ![Hover](docs/assets/history-hover.png) |

![Zoomed to 10 minutes](docs/assets/history-zoom10.png)

![Settings](docs/assets/settings.png)

## Quick start

1. Download the latest `PowerMonitor-vX.Y.Z.exe` from [Releases](https://github.com/JunGuZ/power-monitor/releases/latest).
2. Run it on Windows 10/11 x64. It can live in any folder.
3. Open **Settings** (or right-click the tray icon) to toggle auto-start, hidden startup, or close-to-tray behavior.

> Release binaries are currently unsigned, so Windows SmartScreen may warn about an unknown publisher. Verify the SHA-256 from the Release notes or build from source.

## Measurement notes and limitations

PowerMonitor is a local monitoring tool, not a calibrated wall meter.

| Metric | Source | Notes |
| --- | --- | --- |
| Total power on battery | Windows battery discharge rate | Battery-side reading, not wall-plug input |
| Total power on AC / desktop | Estimation model | Base + CPU load + GPU reading/estimate; clearly labeled in the UI |
| CPU utilization | `GetSystemTimes` | Windows system time counters |
| CPU temperature | Not implemented yet | Not displayed |
| GPU enumeration | DXGI | Software and virtual display adapters are excluded |
| GPU load | PDH `GPU Engine` counters | Process values summed per engine, busiest engine reported per adapter |
| GPU power | NVIDIA NVML | Shown as `—` when unavailable; currently NVIDIA only |
| GPU temperature | NVML / adapter performance data when exposed | `—` if the driver does not provide it |
| Daily energy | Power integrated over actual elapsed time | Only while the app is running |

Other limitations:

- No kernel driver or Windows service; sampling only runs while the app is running.
- No per-process power attribution.
- New 10-second detail history starts with v3.3.0. Older minute-level history falls back to minute averages; legacy 2.x daily totals have no intraday curve.
- Day-to-day hardware verification is currently focused on a Windows 11 laptop with AMD integrated graphics. Reports for Intel, NVIDIA, and dual-GPU machines are welcome.
- UI is currently Simplified Chinese only.

Optional estimation model environment variables:

| Variable | Default (laptop / desktop) | Meaning |
| --- | --- | --- |
| `POWER_MONITOR_BASE_W` | `12` / `45` | Platform base power (W) |
| `POWER_MONITOR_CPU_LOAD_W` | `38` / `95` | Additional CPU power at full load (W) |
| `POWER_MONITOR_GPU_LOAD_W` | `35` / `120` | Fallback full-load GPU estimate when power is unavailable (W) |
| `POWER_MONITOR_FORM_FACTOR` | Auto | Override with `laptop` or `desktop` |

## Data and privacy

- Database: `%LOCALAPPDATA%\PowerMonitor\power.sqlite3`
- No network access, telemetry, accounts, or cloud sync.
- Only if you enable auto-start, the app writes `"<exe path>" --hidden` to `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` under the value name `PowerMonitor`.
- Uninstall: turn off auto-start, exit from the tray, delete the executable and `%LOCALAPPDATA%\PowerMonitor`.
- See [PRIVACY.md](PRIVACY.md) and [SECURITY.md](SECURITY.md).

## Build from source

Requirements:

- Windows 10/11 x64
- Rust stable (edition 2021)
- A C compiler for bundled SQLite:
  - Recommended: MSVC toolchain with Visual Studio Build Tools (Desktop development with C++), which also provides `rc.exe`;
  - Or MinGW-w64 GNU toolchain with `gcc` and `windres`;
  - Or Zig as the C/resource compiler by setting `POWER_MONITOR_ZIG` to `zig.exe`.

```powershell
git clone https://github.com/JunGuZ/power-monitor.git
cd power-monitor

cargo test
cargo build --release
```

The binary is written to `target\release\power_monitor.exe` (rename it to `PowerMonitor.exe` if you like).

If your GNU environment lacks `windres` on `PATH`:

```powershell
$env:POWER_MONITOR_ZIG = "C:\tools\zig\zig.exe"
cargo build --release
```

`build.rs` embeds `src/power-monitor.ico`: it uses `rc.exe` on MSVC, `windres` on GNU, or `POWER_MONITOR_ZIG` / `POWER_MONITOR_RESINATOR` when provided.

## Project layout

```text
src/
  main.rs          Win32 window, owner-drawn UI, interaction, settings page
  sensors.rs       CPU / GPU / battery sampling and estimation model
  storage.rs       SQLite minute/detail archives and history queries
  autostart.rs     HKCU Run entry management
  power-monitor.*  App icon assets and Win32 resource script
build.rs           Compiles and embeds the icon resource
docs/              Architecture, FAQ, release notes, screenshots, promotion kit
.github/           Issue and PR templates
```

## Testing

```powershell
cargo test
```

Unit tests cover cross-minute/day energy accounting, skipping sleep gaps, SQLite merge/flush and detail fallback, settings persistence, GPU engine aggregation, NVML UUID parsing, and registry value round-trips. The interactive UI (drag selection, 10-minute zoom limit, hover readout, reset, tray, switches) was verified manually on a real window before release. Cross-hardware reports are encouraged.

## Roadmap

Ideas, not commitments:

- Native power/temperature telemetry for more GPU vendors (AMD / Intel)
- CPU temperature and package power via an optional backend
- Electricity price and cost estimates
- History export (CSV / JSON) and retention controls
- English UI and additional translations
- Compatibility reports across more laptops and dual-GPU desktops

## Contributing

Issues, hardware compatibility reports, documentation fixes, and pull requests are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md), [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md), and [SECURITY.md](SECURITY.md) first.

## License

[MIT](LICENSE) © 2026 JunGuZ
