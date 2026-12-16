# Security Policy

## Supported versions

Security fixes target the latest released version in the `3.3.x` line. Older versions may not receive fixes.

## Reporting a vulnerability

Please do **not** open a public Issue with exploit details.

Use GitHub's private vulnerability reporting / Security Advisories for this repository if enabled. If private reporting is unavailable, contact the maintainer through the repository profile and provide only a brief summary, then coordinate on a private channel.

Helpful details:

- affected version and Windows build;
- reproduction steps or a minimal proof of concept;
- impact assessment;
- any suggested mitigation.

## Security model and design boundaries

- **No network activity**: the app does not make HTTP/DNS/socket connections and has no updater or telemetry.
- **No elevation**: the app does not request administrator privileges, install services/drivers, or modify machine-wide settings.
- **Local data only**: data is stored in `%LOCALAPPDATA%\PowerMonitor\power.sqlite3`.
- **User-scope startup entry only**: enabling auto-start writes a single `REG_SZ` value under `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`.
- **NVIDIA library loading**: NVML is loaded from `System32` only using `LOAD_LIBRARY_SEARCH_SYSTEM32`, never from the current working directory or `PATH`.
- **Win32/GDI calls**: text and paths passed to Win32 APIs are converted to null-terminated UTF-16; SQLite queries use bound parameters.

Out of scope:

- attackers who already have code execution or write access as the same Windows user;
- tampered copies of the executable or tampered local database;
- physical access to the machine;
- the unsigned release binary being flagged by SmartScreen.

## Release integrity

Release executables are currently **not code signed**. To reduce supply-chain risk:

- download only from the repository's GitHub Releases;
- compare the SHA-256 hash published in the release notes with the downloaded file;
- or build from source using the tagged commit.

The app does not auto-update. You are responsible for downloading newer releases.

## Dependency hygiene

The project aims to keep dependencies small and uses `Cargo.lock` for reproducible binary builds. If you spot an outdated dependency with a security advisory, please open an Issue or PR.
