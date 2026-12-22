# Changelog

All notable changes to PowerMonitor are documented here. The format loosely follows [Keep a Changelog](https://keepachangelog.com/) and the project uses semantic-style version numbers.

## [3.4.0] - 2026-12-22

### Added

- **Daily energy bar chart** in History list view with stacked Battery vs. Estimated/Other segments, hover tooltips, and click-to-open day detail.
- **Window & selection stats pill** in History detail (average, min, peak, GPU avg, ~kWh) plus a dashed horizontal average reference line.
- **Live 10-minute chart hover tooltip** with vertical guide line, markers, and local timestamp.
- **Pricing & estimation model settings** (unit electricity price, form factor selector, base/CPU/GPU full-load watts) persisted in SQLite with UI > env var > default priority; displays estimated cost across Live, History list, and History detail.
- **CPU% & GPU°C overlays** in History detail 10-second view with secondary right-side `0–100` axis, plus extended `detail_samples` columns (`battery_ws`, `peak_w`, `cpu_pct`, `gpu_temp_c`) with automatic forward migration.
- **Data retention & export**: database file size readout, configurable 10-second detail pruning (daily totals kept), and UTF-8 CSV (with Excel BOM) / JSON daily summary exports into `exports\`.
- **Light / Dark / System theme** support including native Windows dark titlebar (loaded dynamically from `dwmapi.dll`).
- **Bilingual UI (Simplified Chinese / English)** with instant switching.
- **Dynamic numeric wattage tray icon** (color-coded for battery/AC/high power/paused) and enriched tray menu (summary, view shortcuts, pause/resume sampling).
- **Always-on-top draggable mini floating bar** showing live W, CPU%, and GPU temperature.
- Mouse-wheel zoom centered at cursor, double-click to reset view, `Esc` step-back, and `WM_SETCURSOR` hand/cross cursors.

### Changed

- Compact unified top header bar (title, tabs, and live source badge on one row); removed trailing `·` on active tabs in favor of solid pill highlights.
- Moved "放大到所选" (Zoom to selection) button out of the chart plot area into the toolbar row so it no longer obscures curve peaks.
- Hides the GPU power legend automatically when no GPU power telemetry exists.
- Improved curve clipping (`GdipSetClipRect`), Bézier control clamping, gradient `WrapModeTileFlipXY` (prevents hairline seams), finer nice-number Y-axis ticks (4 dashed intervals), and evenly spaced X-axis ticks when zoomed.
- Unified inline `kWh` unit on Today Energy card, right-aligned numeric columns in History table, added CPU progress bar and GPU temperature semantic coloring.
- Split Settings into two sub-tabs ("常规与外观" / "模型与数据") so all controls fit cleanly down to the minimum `710×650` window size.

### Performance

- Skips SQLite queries and `InvalidateRect` while hidden to tray or minimized; avoids redundant full-day queries on unchanged past days.
- Caches GDI fonts by DPI in `FontCache`, caches environment overrides, and reuses `AdapterHandle` instances across samples.

## [3.3.0] - 2026-12-16

### Added

- Argus-style history chart interaction:
  - drag horizontally on a day chart to select a time range;
  - floating "放大到所选" (Zoom to selection) callout;
  - repeated zoom down to a minimum 10-minute window;
  - "重置视图" (Reset view) appears when zoomed;
  - hover guide line with time and total/GPU power tooltip.
- Persistent 10-second detail samples (`detail_samples` table) for historical days.
- Automatic fallback to minute aggregates when detailed samples are not available for a period/day.
- Dynamic time axis labels based on the current zoomed range.

### Changed

- Removed fixed 24h / 12h / 1h / 10m range buttons from the history detail page.
- Chart rendering generalized to precomputed X coordinates so both live and historical views share the same smooth-area renderer.
- Reset view is hidden on the full-day view instead of shown disabled.
- Detail queries use the day index; the schema adds a `(day, offset)` primary key for detail rows.

## [3.2.1] - 2026-12-15

### Changed

- Replaced the large filled "已开启 / 已关闭" setting buttons with custom sliding switches:
  - blue track and right-aligned white thumb when on;
  - soft grey track and left-aligned thumb when off;
  - status label moved beside the switch;
  - soft focus outline instead of the legacy dotted focus rectangle.

## [3.2.0] - 2026-12-14

### Added

- Clickable history rows with a "查看 ›" affordance.
- Per-day detail page with summary, chart, hover/back controls and legacy-day notice.
- Daily detail chart with smooth area rendering.
- Index on minute samples by day for faster historical queries.

### Changed

- Improved duration formatting (omits zero minutes).

## [3.1.0] - 2026-12-14

### Added

- Settings page with:
  - auto-start on login (current-user registry Run key, no admin);
  - start hidden in tray;
  - keep running in tray when closing the window;
  - open local data directory.
- Tray quick toggles and "设置" entry.
- `settings` SQLite table for UI preferences.
- `--hidden` startup flow used by auto-start.

## [3.0.2] - 2026-12-14

### Added

- 10-minute live power trend with 10-second buckets.
- GDI+ anti-aliased smooth curves, gradient area fill, latest-point marker, and gap-aware segments.

### Changed

- Replaced 1-minute/20-minute live chart with 10-minute rolling detail view.
- Added dedicated `trend_samples` table.

## [3.0.1] - 2026-12-14

### Added

- Custom application icon (blue tile with lightning bolt and teal power curve), embedded into the executable resource.
- Window title bar and tray use the embedded icon.
- SVG source and multi-size ICO assets.

### Changed

- Build script compiles the icon resource on MSVC/GNU toolchains, with Zig/resinator overrides.

## [3.0.0] - 2026-12-14

### Added

- Native light dashboard UI replacing the original dark fixed-size window.
- Multi-adapter DXGI enumeration and per-GPU readings.
- PDH GPU Engine utilization aggregation matched by adapter LUID.
- NVML multi-device lookup and UUID/LUID matching where available.
- SQLite storage (`%LOCALAPPDATA%\PowerMonitor\power.sqlite3`) replacing `power_state.txt`.
- Minute-level daily accounting, midnight split, sleep-gap rejection, battery-measured vs. estimated labels.
- History view with 7-day / 30-day period navigation and pagination.
- DPI-aware window layout and keyboard tab navigation.

### Changed

- Battery discharge power is treated as battery-side measurement; AC/desktop power is explicitly labeled as model estimate.
- Per-adapter unavailable readings display `—` instead of `0`.

### Migration

- Legacy `power_state.txt` daily energy is imported into `legacy_daily` when present.

## [2.0.0] - 2026-12-13

Baseline native Rust/Win32 prototype:

- GPU power and temperature for the first NVIDIA adapter via NVML.
- Battery discharge power fallback / CPU-load estimate.
- 20-minute history and daily energy persisted in `power_state.txt`.
- Dark GDI dashboard and tray icon.
