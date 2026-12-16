# Privacy Policy / 隐私说明

Effective date: 2026-12-16

PowerMonitor is a local desktop utility. It does not operate any server or cloud service.

## What is stored

All application data stays on your computer:

- **SQLite database**: `%LOCALAPPDATA%\PowerMonitor\power.sqlite3`
  - minute-level power/energy aggregates;
  - 10-second detail samples;
  - daily/legacy energy totals;
  - user interface settings (start hidden, close-to-tray).
- **Legacy state import**: if an old `power_state.txt` exists next to the executable (or in the working directory), its daily `today_kwh` value is imported once into the local database. No legacy file is uploaded or transmitted.

## What is collected or transmitted

Nothing.

- No analytics or telemetry
- No crash reporting
- No usage statistics
- No account, email, or personal identifiers
- No update check or remote configuration
- No network requests from the application

The program does read local hardware/OS interfaces to display data: CPU usage, battery state, graphics adapter information, GPU utilization via Windows Performance Data Helper counters, and optional locally installed NVIDIA NVML telemetry.

## Windows registry

Only when you enable **"开机自动启动"** (Start with Windows), the app writes one value under the current user:

```text
HKCU\Software\Microsoft\Windows\CurrentVersion\Run
Name:  PowerMonitor
Value: "<path-to-executable>" --hidden
```

It requires no administrator rights and can be removed from the Settings page, the tray menu, or by deleting the value manually. Turning the switch off does not delete any other registry entries.

## Third parties

The application binary contains statically linked open-source libraries (including SQLite and Rust crates). None of them add telemetry or network functionality to this app. There are no third-party SDKs, ads, or analytics.

## Removing your data

1. Turn off auto-start in Settings (or remove the `PowerMonitor` Run entry).
2. Exit the application from the tray menu.
3. Delete the executable file.
4. Delete `%LOCALAPPDATA%\PowerMonitor` to remove all stored data.

## Contact

For privacy questions, open a GitHub Issue in this repository. For security-sensitive reports, follow [SECURITY.md](SECURITY.md).
