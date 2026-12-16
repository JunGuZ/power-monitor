# Architecture

PowerMonitor is intentionally a small native Windows application: Rust for logic and Win32 APIs for UI, sensors, storage, and startup integration. There is no web view, runtime framework, background service, or network layer.

## High-level flow

```text
Windows APIs / drivers
  ├─ GetSystemTimes ─────────────── CPU usage
  ├─ CallNtPowerInformation / GetSystemPowerStatus ── battery / AC state
  ├─ DXGI + PDH GPU Engine ─────── graphics adapters + utilization
  ├─ NVML (if present) ─────────── NVIDIA power / temperature
  └─ D3DKMT adapter perf data ──── temperature where exposed
                │
                ▼
           SensorHub::sample()  (once per second)
                │
        SensorSnapshot { total_w, gpu_w, gpus, ... }
                │
                ├─► App UI (GDI/GDI+ paint, live dashboard)
                │
                └─► EnergyState::record()
                          ├─ pending minute buckets
                          ├─ pending 10-second detail buckets
                          └─ pending rolling 10-minute trend buckets
                                      │
                             flush() every 10 s / on exit
                                      ▼
                       SQLite: power.sqlite3 (WAL)
```

## Source layout

| File | Responsibility |
| --- | --- |
| `src/main.rs` | Win32 window class, single-instance mutex, tray icon/menu, owner-drawn controls, GDI/GDI+ painting, mouse/keyboard interactions, settings page, history list/detail UI, application state and refresh loop. |
| `src/sensors.rs` | CPU sampler, DXGI adapter enumeration, PDH GPU Engine query, NVML reader, D3DKMT temperature fallback, battery state reader, estimation model. |
| `src/storage.rs` | SQLite connection and schema, energy integration, rollback of sleep gaps, date splitting, minute/detail persistence, trend and daily queries, settings persistence, legacy import. |
| `src/autostart.rs` | Current-user Run key read/write/delete under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. |
| `build.rs` | Compiles `src/power-monitor.rc` / ICO into a resource object for the linker. |
| `src/power-monitor.svg` | Vector source for the app icon; `power-monitor.ico` contains multiple sizes. |

## Sampling and energy accounting

### Sensor snapshot

`SensorHub::sample()` runs on the UI timer every 1000 ms:

- CPU usage is the delta of `GetSystemTimes` idle/kernel/user counters.
- Battery state is read via `CallNtPowerInformation(SystemBatteryState)` and `GetSystemPowerStatus`.
- DXGI enumerates hardware adapters, excluding software/remote adapters and indirect/software display devices.
- Windows PDH `\GPU Engine(*)\Utilization Percentage` values are parsed with adapter LUID and engine identity. Process values are summed per `(adapter, physical engine)` and the busiest engine is reported per adapter rather than summing unrelated engines.
- NVIDIA adapters are matched to NVML handles using UUID↔LUID mapping where available; power/temperature are read only for matched devices.
- Temperature may also be read from per-adapter performance data when the driver exposes it.

The total power calculation has two modes:

1. **Battery discharge telemetry available**: use the Windows-reported battery discharge rate as total power (battery-side measurement).
2. **Otherwise**: estimated total = CPU/platform model + GPU telemetry (when available) or GPU model estimate for adapters lacking power telemetry.

The UI always labels which mode is in use. Estimation coefficients can be overridden with environment variables; see README.

### Time integration

`EnergyState::record(start, end, elapsed, watts, gpu_w, battery)`:

- Rejects elapsed values outside `0..=5 s` and intervals where wall-clock time and monotonic elapsed time diverge by more than 0.5 s (sleep/hibernate/clock jumps).
- Splits the interval across minute boundaries, local-day boundaries, 10-second detail buckets, and the rolling trend slot.
- Splits at local midnight by binary search on the exact timestamp, ensuring energy belongs to the local date on each side.

The app **does not** count time when it is not running, during sleep, or during clock anomalies.

## SQLite schema

File: `%LOCALAPPDATA%\PowerMonitor\power.sqlite3` (WAL mode)

| Table | Key | Contents |
| --- | --- | --- |
| `minute_samples` | `(minute, day)` | seconds, watt-seconds, battery watt-seconds, GPU seconds/watt-seconds, peak watts. Used for daily totals and minute-resolution fallback charts. |
| `detail_samples` | `(day, offset)` | 10-second buckets keyed by local seconds-of-day offset. Persistent detailed history added in v3.3.0. |
| `trend_samples` | `slot` | Rolling last-10-minute 10-second data for the live chart; older rows are pruned as time advances. |
| `legacy_daily` | `day` | Imported daily kWh from v2 `power_state.txt`. |
| `settings` | `key` | User preferences (`start_hidden`, `close_to_tray`). |

Indices: `minute_samples_day` / `minute_by_day` on `day`; `detail_samples` primary key `(day, offset)` covers range queries by day and offset.

### Chart fallback

`EnergyState::day_series(day, start_min, end_min, detailed)`:

- For windows up to 120 minutes it requests 10-second slots. Stored `detail_samples` fill the buckets; pending memory buckets are merged before flush; minutes without any detail rows fall back to copying the minute average into each 10-second slot.
- For wider windows it returns one point per minute from `minute_samples` plus pending buckets.
- Missing periods remain `None` so the renderer breaks the curve instead of interpolating across gaps.

## UI architecture

`main.rs` paints into an off-screen compatible bitmap and blits it to the window double-buffered. Fonts and colors are DPI-scaled.

Custom owner-drawn buttons are used for tabs, filters, pagination, toggles, and zoom callout. Switches and smooth charts use GDI+ anti-aliasing where useful; text uses GDI with Microsoft YaHei UI.

### History interaction state

- `detail_view: (start_min, end_min)` — visible time window within the day, default `(0, 1440)`.
- `detail_selection: Option<(start_min, end_min)>` — current brush selection.
- Drag handling: `WM_LBUTTONDOWN` on chart captures the mouse and records origin; `WM_MOUSEMOVE` updates selection once movement reaches 3 px; `WM_LBUTTONUP` releases capture and normalizes selections smaller than 10 minutes by expanding around their midpoint.
- `ZOOM_SEL` floating button appears only when the normalized selection is valid and smaller than the current view. Clicking sets `detail_view` to that range; zooming is blocked once the view is 10 minutes wide.
- `detail_hover` stores an index into the current series and renders a vertical guide, white-filled value markers, and a floating tooltip; `TrackMouseEvent(TME_LEAVE)` clears it when leaving the plot area.
- `RESET_VIEW` is shown only when zoomed and restores `(0, 1440)`.

### Why this approach

- No external UI toolkit keeps the release binary small and avoids WebView2/Electron prerequisites on user machines.
- Native Win32 APIs give direct access to battery, performance counters, DXGI, and registry.
- SQLite with prepared statements gives durable local history and atomic flush behavior.

## Startup entry

When enabled, `autostart.rs` writes:

```text
HKCU\Software\Microsoft\Windows\CurrentVersion\Run
PowerMonitor = "\"<exe path>\" --hidden"
```

Reading also checks that the stored command matches the current executable, so moving/renaming the app causes the switch to report off and re-enabling updates the path. No admin rights, service, or scheduled task is used.

## Testing and verification

- `cargo test` covers storage integration boundaries, bucket merging/fallback, settings round-trip, GPU engine aggregation, UUID parsing, and registry read/write against an isolated test registry key.
- UI behavior (drag selection, zoom limit, hover/labels, layout at minimum window size, tray hide/restore, settings persistence and hidden startup) was verified with a real window using scripted Win32 messages and captured screenshots before release.
- Hardware coverage is currently verified mainly on an AMD integrated-graphics Windows 11 laptop; other GPUs need community reports.
