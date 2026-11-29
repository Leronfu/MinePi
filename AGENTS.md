# AGENTS.md — Context and Development Guidelines for MinePi

## 1. Project Overview
**MinePi** is a TUI/CLI utility written in Rust designed for rapid deployment, configuration, and monitoring of Minecraft servers on Linux, with a primary focus on single-board computers (SBCs: Raspberry Pi 3/4/5, Orange Pi, Rock Pi, etc.).

**Key Focus:**
- **Minimal Setup Time:** UX inspired by [Prism Launcher](https://github.com/prismlauncher/PrismLauncher) — step-by-step server creation wizard, integrated mod search, and direct `.zip` modpack import from Prism Launcher.
- **Maximum Performance on Low-End Hardware:** Automated selection of optimal Minecraft version, core (Paper/Purpur/Fabric + optimization mods), JVM flags, and `server.properties` parameters tailored to the specific SBC.
- **SSH-First Operation:** Full terminal user interface (TUI) with arrow key navigation, completely independent of mouse and desktop graphical environments.

---

## 2. Technology Stack (Rust)
- **Language:** Rust (edition `2021` or `2024`, MSRV `1.80+`).
- **TUI:** `ratatui` + `crossterm` (SSH support, proper terminal restoration on panic).
- **Async & Networking:** `tokio` (full), `reqwest` (rustls-tls — essential for hassle-free ARM cross-compilation without system OpenSSL).
- **System Monitoring:** `sysinfo` (host CPU/RAM and specific server PIDs), direct `/proc` inspection where needed.
- **Serialization & Configs:** `serde`, `serde_json`, `toml`.
- **Archives & Hashing:** `zip`, `sha1`/`sha2` (for mod hash verification via Modrinth API).
- **CLI Arguments & Logs:** `clap` (derive), `tracing` + `tracing-appender` (logs written to a file, never to `stdout`/`stderr` while TUI is active).
- **Target Architectures:** `aarch64-unknown-linux-gnu` (priority), `armv7-unknown-linux-gnueabihf`, `x86_64-unknown-linux-gnu`.

---

## 3. Project Architecture
```text
minepi/
├── Cargo.toml
├── LICENSE                    # MinePi project license
├── THIRD_PARTY_NOTICES.md     # Third-party notices and licenses (including itzg/mc-image-helper)
├── src/
│   ├── main.rs                # Entry point, panic hook, TUI / subcommand launcher
│   ├── app.rs                 # Central TUI state machine and event loop
│   ├── config/                # Global MinePi configuration and paths (~/.local/share/minepi)
│   ├── hardware/              # Hardware profiler (CPU, ARM/x86, RAM, disk, Java) and recommendation engine
│   ├── helper/                # Integration with itzg/mc-image-helper (download, invocation, parsing)
│   ├── providers/             # Modrinth API v2 and CurseForge API v1 clients (unified ModProvider trait)
│   ├── importer/              # Prism Launcher .zip modpack parser + client mod filtering
│   ├── server/                # Server lifecycle, JVM flags generator, and server.properties
│   ├── monitor/               # Background metrics collector (RAM, CPU%, running/stopped status) and state persistence
│   ├── zerotier/              # ZeroTier virtual LAN integration (join, leave, status, IP discovery)
│   └── ui/                    # Ratatui widgets, wizard screens, ASCII MinePi banners
```

---

## 4. Mandatory Technical Requirements and Constraints

### 4.1. Integration with `itzg/mc-image-helper` and Copyright Compliance
- [`itzg/mc-image-helper`](https://github.com/itzg/mc-image-helper) (distributed under the **Apache License 2.0**) is used for downloading server jars, loaders, and modpacks.
- **License compliance rules:**
  1. Preserve original `LICENSE` files and copyright notices (Geoff Bourne / `itzg`) in `THIRD_PARTY_NOTICES.md` and distribution packages.
  2. Do not misrepresent `mc-image-helper` code or binaries as our own; explicitly state usage of `itzg/mc-image-helper (Apache-2.0)` in the "About" screen and `--version`.
  3. Download the release archive of `mc-image-helper` from GitHub Releases into the local cache (`~/.cache/minepi/tools/mc-image-helper`) and execute it via the host JVM (`java -jar ...` or `bin/mc-image-helper` script).

### 4.2. Server State and SSH Disconnect Resilience
- Minecraft servers **must not terminate** upon exiting MinePi or when an SSH session disconnects.
- Execution must run in a detached process: preferably via `systemd-run --user` (with automatic user lingering check via `loginctl enable-linger`) or `setsid` with SIGHUP traps + named pipes/tail for console input and reading `latest.log`.
- State of all created servers is persisted in `~/.local/share/minepi/state.json` (ID, name, path, version, loader, PID, port, allocated RAM, status).
- On startup, MinePi reconciles saved PIDs against live OS processes (`/proc/<pid>/cmdline` containing `java` and server path/label) to accurately restore `Running` / `Stopped` state across host restarts.

### 4.3. Resource Monitoring
- The main dashboard and server details card must display live metrics (updated every 1–2 seconds to prevent SBC CPU spikes):
  - Server status (`RUNNING` / `STOPPED` / `STARTING`).
  - RAM consumption of the specific server process (RSS in MB/GB and % of allocated `-Xmx`).
  - CPU usage of the server process (%).
  - Host summary (free RAM, CPU temperature from `/sys/class/thermal/thermal_zone0/temp` when present).
  - Online player count queried via lightweight Server List Ping (`Players: X / Y`).

### 4.4. SBC Performance Optimization
- The MinePi process itself must consume minimal resources (< 25 MB RAM, < 2% CPU at idle).
- Automatically apply performance profiles when creating a server:
  - **JVM Flags:** Adapted Aikar's Flags for G1GC (leaving at least 512 MB–1 GB RAM for the OS, never allocating 100% RAM; disabling `AlwaysPreTouch` when memory is scarce; taking ARM64 architecture into account).
  - **World Configuration:** Optimal `view-distance` (6–8 for RPi 4, 8–10 for RPi 5), `simulation-distance` (4–6), `network-compression-threshold=256`.
  - **Automatic Optimization Mod Recommendations:** For Fabric — Lithium, FerriteCore, Krypton, ModernFix; for Paper/Purpur — pre-tuned `paper-world-defaults.yml` and `bukkit.yml`.

### 4.5. Importing from Prism Launcher (`.zip`)
- Parse `instance.cfg` and `mmc-pack.json` (extracting Minecraft version and loader UID: `net.fabricmc.fabric-loader`, `net.minecraftforge`, `net.neoforged`, `org.quiltmc.quilt-loader`).
- **Critical:** Prism Launcher modpacks are client-side. Before copying `mods/` to the server, client-only mods (Sodium, Iris, OptiFine, ModMenu, etc.) must be filtered using three methods:
  1. Inspecting `.jar` metadata (`fabric.mod.json` -> `"environment": "client"`, `META-INF/mods.toml` -> `clientSideOnly=true`).
  2. Checking SHA-1/SHA-512 file hashes via the Modrinth Version File API (`server_side == "unsupported"`).
  3. Local stop-list of known client-side mods + manual confirmation toggle in TUI.

### 4.6. Mod APIs
- **Modrinth API v2:** Must supply unique `User-Agent: MinePi/<version> (https://github.com/Leronfu/MinePi)`. Filter search by `facets` (MC version, loader, `server_side:required` or `optional`).
- **CurseForge API v1:** Read API key from `CURSEFORGE_API_KEY` environment variable or config file; if unset, do not crash — gracefully inform the user in the UI and keep Modrinth active.

### 4.7. UI/UX and ASCII Logo
- Display the volumetric `MinePi` ASCII logo in the header (width ≤ 50 chars to fit standard 80×24 SSH terminals):
```text
███╗   ███╗██╗███╗   ██╗███████╗██████╗ ██╗
████╗ ████║██║████╗  ██║██╔════╝██╔══██╗██║
██╔████╔██║██║██╔██╗ ██║█████╗  ██████╔╝██║
██║╚██╔╝██║██║██║╚██╗██║██╔══╝  ██╔═══╝ ██║
██║ ╚═╝ ██║██║██║ ╚████║███████╗██║     ██║
╚═╝     ╚═╝╚═╝╚═╝  ╚═══╝╚══════╝╚═╝     ╚═╝
```
- Provide `--ascii-safe` flag (or auto-detect non-UTF8 locale) for 7-bit ASCII fallback.
- Strictly keyboard navigation: `↑/↓/←/→` (plus `hjkl`), `Enter` (select/confirm), `Esc` (back/cancel), `Tab` (switch panel/tab), `/` (search/input), `q` (quit while keeping running servers alive).

---

## 5. Coding Guidelines for AI Agent
1. **No blocking calls on the UI thread:** All network requests, downloads, and `mc-image-helper` executions run in `tokio::spawn` with progress forwarded to the TUI via `tokio::sync::mpsc`.
2. **Error Handling:** Use `thiserror` in internal modules and `anyhow` at the top level; avoid `.unwrap()` and `.expect()` in production code (only allowed in tests). All runtime errors must display user-friendly notifications (toast/modal) without breaking terminal raw mode.
3. **Testability:** Abstract external dependencies (Modrinth/CurseForge APIs, `mc-image-helper`, `/proc` inspection) behind traits to allow comprehensive unit testing without network or physical Raspberry Pi hardware.
4. **Verification before completing tasks:** Always run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`.
5. **Git Push:** Push to git at the end of each change.
6. **Comments & Code:** All text and comments in the codebase must be written in English.
