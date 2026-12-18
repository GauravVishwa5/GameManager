# Game Hub (Rust)

Lightweight Windows game launcher & GTX 1650 optimizer built with Rust (`eframe` / `egui`).

## Features
- **Auto-Discovery:** Scans `D:\Games`, `SteamLibrary`, `Roblox`, and custom folders.
- **1-Click GTX 1650 Enforcement:** Reads and writes `GpuPreference=2;` in Windows Graphics Preferences (`HKCU\Software\Microsoft\DirectX\UserGpuPreferences`) automatically on launch or per game.
- **Live Hardware Telemetry:** Displays live NVIDIA GPU temperature, power draw & limit (`W`), core clock, free RAM, and AC power status—and warns if Lenovo's `5 W / 300 MHz` EC lock triggers or free RAM drops below `3.5 GB`.
- **Playtime & Session Tracking:** Tracks launched processes (including child game processes like `RDR2.exe` and `bb-probe.exe`) and saves stats to `%APPDATA%\GameManager\library.json`.
- **Quick Tools:** Custom cover images, config/log quick-open, folder shortcuts, and Desktop `.lnk` creator.

## Build (Windows GNU Toolchain)
```powershell
cargo build --release
```
Output binary: `target\release\game_manager.exe`
