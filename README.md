# Game Hub v0.2.0

Lightweight, offline-first native **Windows Gaming Companion** built with **Rust** (`eframe` / `egui`) and bundled **SQLite** (`rusqlite`).

Zero accounts, zero cloud telemetry, zero Electron/Chromium, and zero extra DLL dependencies.

## What's New in v0.2.0
- **6-Section Responsive UI:** `Dashboard`, `Game Library`, `Performance`, `Statistics`, `Tools`, and `Settings`, with **Dark & Light themes**, keyboard shortcuts (`Ctrl+1..6`, `F5`), and compact/expanded game cards.
- **Game Library 2.0:** Auto-discovery for **Steam**, **Epic Games**, **GOG**, **Xbox (`XboxGames`)**, **Ubisoft Connect**, **Roblox**, and custom local folders; Favorites, Collections, sorting (`Name`, `Playtime`, `Last Played`), duplicate & missing `.exe` warnings, and JSON import/export.
- **Modular Hardware Monitoring:** Separate providers for **NVIDIA** (`nvidia-smi`), **AMD**, **Intel**, **CPU**, **RAM**, **Disks**, and **AC/Battery %**. Unavailable sensors display `N/A` honestly — never fabricated zeros.
- **Gaming Performance Profiles:** `Balanced`, `Performance`, `Battery Saver`, and `Custom` with current-vs-target summary, automatic previous-profile snapshot, **Undo Previous**, and **Restore Defaults**.
- **Smart Gaming Diagnostics:** Itemized **Health Score (`0–100`)** deductions (missing sensors never penalized), deduplicated warnings, bottleneck notes, disk space checks, game-specific fixes (`RDR2`, `Ghost of Tsushima`, `Bloodborne`, `Roblox`), and one-click **Copy for Antigravity** diagnostics export.
- **SQLite Session Statistics & Crash Recovery:** Tracks actual game processes (launcher-to-game transitions & multi-process), logs per-session GPU/CPU/RAM/power telemetry, shows daily/weekly/monthly playtime, and recovers incomplete sessions after unexpected shutdowns. *(FPS/frametime require an external PresentMon/RTSS capture hook and are not fabricated.)*
- **Tools Suite:**
  - **Config Manager:** Auto-detect configs, timestamped backups, named profiles, line-by-line diff, and safe restore (always backs up current file first).
  - **RAM Manager:** Lists top non-system apps with explicit user-clicked closing.
  - **Storage Analyzer:** Read-only background folder size scanner and drive bars.
  - **Crash History:** Reads Windows Application Event Log (`Event ID 1000 / 1002`) + abnormal process exits with troubleshooting tips.

## Existing Features Preserved
- Native PE `RT_GROUP_ICON` / `RT_ICON` game logo extraction with adaptive backdrops (including light-stone contrast for dark monochrome crests).
- Automatic High Performance GPU registry enforcement (`GpuPreference=2;`).
- Custom cover images, Explorer folder launcher, config quick-open, and Desktop `.lnk` creator.
- Custom minimalist Game Hub logo embedded in the `.exe`, window, header, shortcut, and installer.

## Known Limitations
- **Windows-only** (`x64`).
- **GPU temperature/power/clock:** Full sensor suite is available on NVIDIA GPUs via `nvidia-smi`. AMD/Intel adapters currently report adapter info and `N/A` for kernel-level sensors unless vendor SDKs are added.
- **CPU temperature:** Shown only when exposed by Windows user-mode sensors (`N/A` otherwise; no ring-0 kernel driver bundled).
- **Xbox/UWP apps:** Games locked behind protected `WindowsApps` ACLs cannot be read automatically.
- **FPS/frametime:** Not captured natively without a graphics-API Present hook.
- **Unsigned installer:** Windows SmartScreen may show *"Windows protected your PC"* — click **More info → Run anyway**.

## Build Instructions (Windows GNU Toolchain)
```powershell
# Check, test, and lint
cargo check
cargo test
cargo clippy

# Build release executable
cargo build --release

# Build release + Inno Setup installer (dist\GameHub-Setup-v0.2.0.exe)
powershell -NoProfile -ExecutionPolicy Bypass -File "installer\build_installer.ps1"
```

## CLI Flags
- `game_manager.exe --optimizer` — opens directly on the **Performance & Smart Diagnostics** page.
- `game_manager.exe --tab=library|performance|statistics|tools|settings` — opens a specific section.
