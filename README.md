# MinePi

**MinePi** is a fast, lightweight **Minecraft server manager, installer, and live monitoring TUI/CLI** written in Rust for **Linux servers, VPS instances, home servers, mini-PCs, and single-board computers** (Raspberry Pi 3/4/5, Orange Pi, Rock Pi, x86_64, and ARM64).

Designed for headless SSH administration with zero Docker or GUI overhead, MinePi lets you deploy, tune, mod, and monitor **Paper, Purpur, Fabric, Quilt, NeoForge, Forge, and Vanilla** Minecraft servers in minutes.

```text
███╗   ███╗██╗███╗   ██╗███████╗██████╗ ██╗
████╗ ████║██║████╗  ██║██╔════╝██╔══██╗██║
██╔████╔██║██║██╔██╗ ██║█████╗  ██████╔╝██║
██║╚██╔╝██║██║██║╚██╗██║██╔══╝  ██╔═══╝ ██║
██║ ╚═╝ ██║██║██║ ╚████║███████╗██║     ██║
╚═╝     ╚═╝╚═╝╚═╝  ╚═══╝╚══════╝╚═╝     ╚═╝
```

---

## Screenshots

| Dashboard & Live Monitoring | Host Hardware Profiler |
| :---: | :---: |
| ![MinePi Dashboard](images/mainscreeen.png) | ![Host Hardware Analysis](images/firststartscreen.png) |
| *Live server status, RAM/CPU usage, player count, and host SoC temperature* | *Automatic board, CPU, RAM, storage, and Java runtime detection* |

| Version & Preset Wizard | Server Configuration & Tuning |
| :---: | :---: |
| ![Select Minecraft Version](images/minedownloadscreen.png) | ![Review and Install](images/mineconfigscreen.png) |
| *Hardware-tailored presets or full Mojang release catalog* | *Direct tuning for Port, RAM, Max Players, View & Simulation Distance* |

---

## Why MinePi?

- **Universal Linux & SBC Support:** Works out of the box on **Ubuntu, Debian, Raspberry Pi OS, Armbian, Arch, WSL2**, and any x86_64 or ARM64 (`aarch64` / `armv7l`) Linux host.
- **No Docker Required:** Runs native Java server processes with minimal overhead (~5.6 MB idle RAM).
- **SSH-First TUI:** Full keyboard-driven terminal interface (`↑/↓/←/→`, `hjkl`, `Tab`, `Enter`, `Space`, `/`, `Esc`, `q`) with adaptive header for 80×24 SSH windows and `--ascii-safe` mode.
- **Hardware Profiler & Smart Presets:** Detects CPU architecture, cores, RAM/Swap, storage type, and installed Java runtimes (Java 8/17/21) to recommend optimal presets or let you pick from **all official Minecraft release versions** (synced from Mojang).
- **Automatic Performance Tuning:** Generates **Aikar's G1GC** JVM flags (automatically disabling `AlwaysPreTouch` on low-RAM hosts) and tuned `server.properties`, `bukkit.yml`, `spigot.yml`, and `paper-world-defaults.yml`. Customizable **port, RAM (`-Xmx`), `max-players`, `view-distance`, and `simulation-distance`** via arrows or direct numeric input.
- **All Major Server Cores:** Automated server jar and loader provisioning powered by [`itzg/mc-image-helper`](https://github.com/itzg/mc-image-helper) (Apache-2.0) for **Paper, Purpur, Fabric, Quilt, NeoForge, Forge, and Vanilla**.
- **Built-in Mod & Plugin Browser:** Search and install mods/plugins from **Modrinth API v2** and **CurseForge API v1** with recursive dependency resolution and a one-key Optimization Pack (`Lithium`, `FerriteCore`, `Krypton`, `ModernFix`, `C2ME`).
- **Prism Launcher Modpack Importer (`.zip`):** Converts client modpacks into ready-to-run servers with 3-layer client-only mod filtering (JAR metadata inspection, Modrinth SHA-1/SHA-512 hash lookup, built-in stoplist).
- **ZeroTier Virtual LAN Integration (`[z]`):** Join/leave ZeroTier networks directly inside the app and view your ready-to-share `<ZeroTier-IP>:<port>` address on the dashboard — no router port forwarding required.
- **SSH-Resilient Background Execution & Live Monitoring:** Servers run detached via `systemd-run --user` (with automatic `loginctl enable-linger` when available) or `SIGHUP`-immune `setsid`, survive SSH disconnects and MinePi exits, and report live **RAM, CPU%, SoC temperature, and online player count (`Players: X / Y`)** alongside an interactive server console.

---

## Step-by-Step Installation Guide

The instructions below work on **Ubuntu, Debian, Raspberry Pi OS, and WSL2**. Copy and run each command in order in your terminal.

### Option 1: Build & Install from Source (Recommended)

#### Step 1. Install Java and Required System Tools
Minecraft servers require Java, and building MinePi requires `git`, `curl`, and a C compiler:

```bash
sudo apt update
sudo apt install -y curl git build-essential pkg-config openjdk-21-jre-headless
```

> If `openjdk-21-jre-headless` is unavailable on an older OS release, install `openjdk-17-jre-headless`.

#### Step 2. Install Rust
If Rust is not installed yet:

```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
source "$HOME/.cargo/env"
```

Verify the installation:

```bash
rustc --version
cargo --version
```

#### Step 3. Clone MinePi and Install Globally

```bash
git clone https://github.com/Leronfu/MinePi.git
cd MinePi
chmod +x install.sh
./install.sh --from-source
```

The installer detects your CPU architecture (`x86_64`, `aarch64`, or `armv7l`), checks for missing dependencies (Java, `build-essential`, `pkg-config`, Rust/Cargo) and offers to install them upon confirmation (pass `-y` / `--yes` to auto-confirm), compiles MinePi in release mode, sets executable permissions (`chmod +x`), and installs it to `/usr/local/bin/minepi`.

#### Manual Binary Installation

```bash
cargo build --release
chmod +x target/release/minepi
sudo cp target/release/minepi /usr/local/bin/minepi
```

---

### Option 2: Install via `.deb` Package (Debian / Ubuntu / Raspberry Pi OS)

```bash
sudo dpkg -i minepi_0.1.0-1_*.deb
sudo apt-get install -f -y
```

---

### Option 3: One-Command Release Installer

*(Available when release tarballs are published on GitHub Releases)*:

```bash
curl -fsSL https://raw.githubusercontent.com/Leronfu/MinePi/main/install.sh | bash
```

---

## Uninstalling MinePi

### Keep Servers & Worlds (Remove Binary Only)

```bash
curl -fsSL https://raw.githubusercontent.com/Leronfu/MinePi/main/uninstall.sh | bash
```

### Complete Uninstall (Remove Binary, Servers, Cache & Config)

```bash
curl -fsSL https://raw.githubusercontent.com/Leronfu/MinePi/main/uninstall.sh | bash -s -- --purge
```

Or from a local clone:

```bash
chmod +x uninstall.sh
./uninstall.sh           # or ./uninstall.sh --purge
```

---

## Launching MinePi

After installation, launch MinePi from any directory:

```bash
minepi
```

Useful CLI flags:

```bash
minepi --version      # Show installed version
minepi --help         # Show CLI help
minepi --ascii-safe   # Force 7-bit ASCII symbols (for non-UTF8 SSH clients)
```

### Data & Config Paths
- **Servers & state:** `~/.local/share/minepi/servers/` and `~/.local/share/minepi/state.json`
- **Logs:** `~/.local/share/minepi/logs/minepi.log`
- **Tool cache (`mc-image-helper`):** `~/.cache/minepi/tools/`
- **Config (e.g. CurseForge API key):** `~/.config/minepi/config.toml`

---

## TUI Controls (Keyboard-Driven)

| Key | Action |
| :--- | :--- |
| `↑` / `↓` / `←` / `→` or `hjkl` | Navigate lists and adjust values (`Port`, `RAM`, `Max Players`, `View/Sim Distance`) |
| `Enter` | Select / open console / edit field numerically / confirm |
| `Tab` | Switch tabs (`Recommended` / `All Versions`, `Modrinth` / `CurseForge`) |
| `Space` | Toggle checkboxes (mods, EULA, Prism import filter) |
| `/` | Search mods, enter `.zip` path, or enter ZeroTier Network ID |
| `o` | Add recommended SBC optimization pack (mod browser) |
| `n` | Create new server (setup wizard) |
| `i` | Import Prism Launcher `.zip` modpack |
| `s` | Start / stop selected server |
| `c` | Open interactive server console |
| `m` | Manage mods/plugins for selected server |
| `d` / `Delete` | Delete stopped server (with confirmation) |
| `z` | Open ZeroTier network manager |
| `Esc` | Go back (exits console to dashboard **without stopping the server**) |
| `q` or `Ctrl+C` | Quit MinePi (running servers remain alive in the background) |

---

## Hardware Profiles & Tiers

| Tier | Typical Hardware | RAM | Recommended MC & Loaders | View / Sim Distance |
| :--- | :--- | :--- | :--- | :--- |
| **Tier 1** | Raspberry Pi 3B+ / Zero 2W / 1 GB VPS | ≤ 1 GB | Paper 1.12.2 / 1.16.5 | `5` / `4` |
| **Tier 2** | Raspberry Pi 4 (2–4 GB) / 2–4 GB VPS | 2–4 GB | Purpur 1.20.4 / 1.21.4, Fabric + Performance Pack | `7–8` / `5` |
| **Tier 3** | Raspberry Pi 5 (8 GB) / Mini-PC / x86_64 Server | 8+ GB | Purpur, Fabric, NeoForge, Forge 1.21.x | `8–10` / `6` |

---

## Measured Footprint (x86_64 Linux, OpenJDK 21)

- **MinePi idle RSS:** `5.6 MB` (`5772 kB`), stripped release binary: `5.1 MB` (`x86_64`) / `4.5 MB` (`aarch64`).
- **End-to-end Paper 1.21.4 provisioning + world generation + boot:** `82.6 s`.

---

## Licenses & Attribution

- **MinePi** is licensed under the [MIT License](LICENSE).
- Uses [`itzg/mc-image-helper`](https://github.com/itzg/mc-image-helper) by Geoff Bourne (`itzg`), licensed under the [Apache License 2.0](https://www.apache.org/licenses/LICENSE-2.0). See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

## Keywords

`minecraft server manager` · `linux minecraft server` · `minecraft server tui` · `minecraft server cli` · `headless minecraft server` · `vps minecraft server` · `ubuntu minecraft server` · `debian minecraft server` · `raspberry pi minecraft server` · `arm64 minecraft server` · `paper server installer` · `purpur server` · `fabric server` · `neoforge forge server` · `modrinth cli` · `curseforge server` · `prism launcher server importer` · `zerotier minecraft server` · `aikar flags` · `rust minecraft`
