# AGENTS.md — MinePi Architecture & Editing Guide

## 1. Project Essence
**MinePi** is a lightweight Rust **CLI/TUI** for deploying, tuning, modding, and monitoring Minecraft servers on **Linux hosts, VPS instances, and single-board computers (SBCs)** (Raspberry Pi 3/4/5, Orange Pi, Rock Pi, x86_64, ARM64) over SSH — with no Docker or GUI required.

**Core Goals:**
- **Zero-friction UX:** Prism Launcher-inspired step-by-step wizard, integrated Modrinth/CurseForge browser, and direct `.zip` Prism modpack import.
- **Hardware-aware performance:** Auto-tunes JVM flags (adapted Aikar's G1GC), `server.properties`, Paper/Spigot/Bukkit configs, and optimization mods based on host RAM/CPU.
- **SSH resilience:** Minecraft servers run detached from the terminal and survive MinePi exit (`q`) and SSH disconnects.
- **Minimal footprint:** MinePi itself stays under ~25 MB RAM (~5.6 MB idle) and < 2% CPU.

---

## 2. Build, Verification & Workflow Rules
- **Language / MSRV:** Rust (`edition = "2021"`, MSRV `1.80+` — avoid stdlib methods introduced after 1.80 such as `is_multiple_of`).
- **All code, comments, logs, and UI strings must be in English.**
- **Before finishing any change, always run:**
  ```bash
  cargo fmt --check
  cargo clippy --all-targets -- -D warnings
  cargo test
  ```
  *(If developing on Windows with WSL2, run these inside WSL in the repo directory.)*
- **Git:** Commit and push to `origin/main` at the end of each completed change.

---

## 3. Codebase Map (Where to Edit)

```text
src/
├── main.rs                  # CLI args (clap), tracing file logger, panic hook, top-level TUI tests
├── app.rs                   # Central state machine (App, AppScreen, AppEvent) & keyboard handlers
├── config/mod.rs            # XDG paths (AppPaths) & config.toml (AppConfig, CurseForge key)
├── hardware/
│   ├── mod.rs               # Re-exports
│   ├── probe.rs             # Host profiler (CPU arch/cores, RAM/Swap, disk, /proc/device-tree/model, Java)
│   └── recommend.rs         # HardwareTier (Tier1Low/Tier2Mid/Tier3High), presets, Mojang version fetcher
├── helper/mod.rs            # itzg/mc-image-helper (Apache-2.0) download, cache & CLI execution
├── providers/
│   ├── mod.rs               # Unified ModProvider trait, dependency resolver & downloader
│   ├── modrinth.rs          # Modrinth API v2 client (requires MinePi User-Agent)
│   └── curseforge.rs        # CurseForge API v1 client (graceful fallback if API key is missing)
├── importer/
│   ├── mod.rs               # Re-exports
│   ├── prism.rs             # Prism Launcher .zip parser (instance.cfg, mmc-pack.json) & extractor
│   └── client_filter.rs     # 3-layer client-only mod filter (JAR metadata, Modrinth hash API, stoplist)
├── server/
│   ├── mod.rs               # ServerInstance, ServerStatus
│   ├── runner.rs            # Detached launch (systemd-run --user + linger / setsid), FIFO console I/O, stop
│   ├── state.rs             # Atomic state.json persistence & /proc/<pid> reconciliation
│   └── tune.rs              # Aikar G1GC flags, server.properties, paper/spigot/bukkit configs, start.sh
├── monitor/mod.rs           # sysinfo host/PID CPU & RSS, SoC temp, SLP online player ping (127.0.0.1)
├── zerotier/mod.rs          # zerotier-cli wrapper (join, leave, status, IPv4 discovery, installer)
└── ui/
    ├── mod.rs               # Adaptive ASCII/7-bit banners, spinners, checkmarks
    └── screens.rs           # All ratatui screen renderers, footer hints, modals, and toast popups
```

---

## 4. How Key Subsystems Work

### 4.1. TUI State Machine (`src/app.rs` & `src/ui/screens.rs`)
- **Event loop (`App::run`):** Driven by `tokio::sync::mpsc::UnboundedReceiver<AppEvent>`. Terminal key events, a 1-second `Tick` timer, and background task results all arrive as `AppEvent` variants.
- **Adding a new screen:**
  1. Add a variant to `AppScreen` in `src/app.rs`.
  2. Add its state struct on `App` (initialized in `App::new`).
  3. Dispatch its keys in `App::handle_key` (note: text-input modes and modals must be checked **before** the global `q`/`a`/`?` match!).
  4. Render it in `screens::render` and add footer hints in `screens::render_footer` in `src/ui/screens.rs`.
- **Adding a wizard review field:** Update `ReviewField` (`next`/`prev`), `WizardState`, `handle_review_edit_input`, `handle_wizard_review_keys`, `render_wizard_review`, `ServerTuneParams` (`src/server/tune.rs`), and `test_app_state_navigation` (`src/main.rs`).

### 4.2. Detached Server Lifecycle (`src/server/`)
- **Launch (`runner.rs`):** Checks `is_systemd_user_available()` + `ensure_user_linger()` (`loginctl enable-linger`) and launches a transient `systemd-run --user --collect` service; otherwise falls back to `setsid -f` with `trap '' HUP` and closed PTY descriptors (`</dev/null 2>/dev/null`) so servers survive SSH disconnects.
- **Console I/O:** `.minepi/console.in` (tailed into server stdin) and `.minepi/console.out` (tailed by `ServerConsole`).
- **State (`state.rs`):** Stored in `~/.local/share/minepi/state.json` via atomic write-and-rename. **Important:** When adding new fields to `ServerInstance`, always annotate them with `#[serde(default = "...")]` so existing `state.json` files remain compatible.

### 4.3. Monitoring & Player Count (`src/monitor/mod.rs`)
- `SystemMonitor::sample` collects host RAM/CPU, SoC temperature (`/sys/class/thermal/thermal_zone0/temp`), and per-PID RSS/CPU%.
- `App::spawn_monitor_sample` runs `sample` in `spawn_blocking`, then asynchronously queries `query_server_players(port)` (Minecraft Server List Ping on `127.0.0.1:<port>`, 400 ms timeout) for all `Running` servers.

### 4.4. Provisioning, Mods & ZeroTier
- **Server cores:** `itzg/mc-image-helper` (Apache-2.0) is cached in `~/.cache/minepi/tools/` and invoked via `src/helper/mod.rs`. Always preserve its attribution in `THIRD_PARTY_NOTICES.md`, `--version`, and `render_about`.
- **Version catalog:** `fetch_mojang_release_versions` in `src/hardware/recommend.rs` fetches Mojang's `version_manifest_v2.json` on startup, falling back to an offline catalog of 40 releases.
- **ZeroTier:** `src/zerotier/mod.rs` wraps `zerotier-cli` (with `sudo -n` fallback) and exposes `primary_ipv4()` on `App::zerotier.status` for Dashboard `Server Details` and `AppScreen::ZeroTier`.

---

## 5. Mandatory Coding Invariants
1. **Never block the UI thread:** All HTTP requests, archive operations, `mc-image-helper` runs, `sysinfo` sampling, and `zerotier-cli` calls must run in `tokio::spawn` / `spawn_blocking` and report back via `AppEvent`.
2. **Error handling:** Use `thiserror` in library modules and `anyhow` in `main.rs`/`app.rs`. **Never use `.unwrap()` or `.expect()` in non-test code** — surface errors cleanly via `self.show_toast(..., true)` or `AppEvent::ToastError`.
3. **Testability:** Keep external side effects (mod APIs, `/proc` inspection, JSON/CLI parsers) abstracted or pure so unit tests run offline without a Raspberry Pi, Java, or ZeroTier installed.
4. **Terminal safety:** Never print to `stdout`/`stderr` while the TUI is active; use `tracing` macros (writes to `~/.local/share/minepi/logs/minepi.log`).
