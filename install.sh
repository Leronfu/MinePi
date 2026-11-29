#!/usr/bin/env bash
set -euo pipefail

REPO="Leronfu/MinePi"
INSTALL_DIR="${MINEPI_INSTALL_DIR:-/usr/local/bin}"
FROM_SOURCE=false
AUTO_YES=false

for arg in "$@"; do
    case "$arg" in
        --from-source)
            FROM_SOURCE=true
            ;;
        -y|--yes)
            AUTO_YES=true
            ;;
        -h|--help)
            echo "Usage: install.sh [--from-source] [-y|--yes]"
            echo "  --from-source   Build MinePi from source using Cargo"
            echo "  -y, --yes       Automatically confirm installing missing dependencies"
            exit 0
            ;;
    esac
done

echo "=== MinePi Installer ==="

OS="$(uname -s)"
if [ "$OS" != "Linux" ]; then
    echo "Error: MinePi targets Linux (including Raspberry Pi OS, Debian, Ubuntu, WSL2). Detected: $OS"
    exit 1
fi

ARCH="$(uname -m)"
case "$ARCH" in
    x86_64|amd64)
        TARGET="x86_64-unknown-linux-gnu"
        ;;
    aarch64|arm64)
        TARGET="aarch64-unknown-linux-gnu"
        ;;
    armv7l|armv7)
        TARGET="armv7-unknown-linux-gnueabihf"
        ;;
    *)
        echo "Error: Unsupported architecture '$ARCH'. Supported: x86_64, aarch64, armv7l."
        exit 1
        ;;
esac

echo "Detected platform: Linux ($TARGET)"

ask_consent() {
    local prompt="$1"
    if [ "$AUTO_YES" = true ]; then
        return 0
    fi
    local reply=""
    if [ -t 0 ]; then
        read -r -p "$prompt [y/N]: " reply || true
    elif [ -r /dev/tty ]; then
        read -r -p "$prompt [y/N]: " reply < /dev/tty || true
    else
        return 1
    fi
    case "$reply" in
        [yY]|[yY][eE][sS]) return 0 ;;
        *) return 1 ;;
    esac
}

run_privileged() {
    if [ "$(id -u)" -eq 0 ]; then
        "$@"
    else
        sudo "$@"
    fi
}

install_system_packages() {
    local pkgs=("$@")
    if [ ${#pkgs[@]} -eq 0 ]; then
        return 0
    fi

    if command -v apt-get >/dev/null 2>&1; then
        run_privileged apt-get update
        run_privileged apt-get install -y "${pkgs[@]}"
    elif command -v dnf >/dev/null 2>&1; then
        run_privileged dnf install -y "${pkgs[@]}"
    elif command -v yum >/dev/null 2>&1; then
        run_privileged yum install -y "${pkgs[@]}"
    elif command -v pacman >/dev/null 2>&1; then
        run_privileged pacman -Sy --noconfirm "${pkgs[@]}"
    elif command -v zypper >/dev/null 2>&1; then
        run_privileged zypper install -y "${pkgs[@]}"
    elif command -v apk >/dev/null 2>&1; then
        run_privileged apk add --no-cache "${pkgs[@]}"
    else
        echo "Error: Unsupported package manager. Please install manually: ${pkgs[*]}"
        return 1
    fi
}

java_package_name() {
    if command -v apt-get >/dev/null 2>&1; then
        if apt-cache show openjdk-21-jre-headless >/dev/null 2>&1; then
            echo "openjdk-21-jre-headless"
        else
            echo "openjdk-17-jre-headless"
        fi
    elif command -v dnf >/dev/null 2>&1 || command -v yum >/dev/null 2>&1; then
        echo "java-21-openjdk-headless"
    elif command -v pacman >/dev/null 2>&1; then
        echo "jre21-openjdk-headless"
    elif command -v zypper >/dev/null 2>&1; then
        echo "java-21-openjdk-headless"
    elif command -v apk >/dev/null 2>&1; then
        echo "openjdk21-jre-headless"
    else
        echo "openjdk-21-jre-headless"
    fi
}

# 1. Check missing system packages
MISSING_PKGS=()

if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
    MISSING_PKGS+=("curl")
fi
if ! command -v tar >/dev/null 2>&1; then
    MISSING_PKGS+=("tar")
fi
if ! command -v java >/dev/null 2>&1; then
    MISSING_PKGS+=("$(java_package_name)")
fi

if [ "$FROM_SOURCE" = true ]; then
    if ! command -v git >/dev/null 2>&1; then
        MISSING_PKGS+=("git")
    fi
    if ! command -v cc >/dev/null 2>&1 && ! command -v gcc >/dev/null 2>&1; then
        if command -v apt-get >/dev/null 2>&1; then
            MISSING_PKGS+=("build-essential")
        else
            MISSING_PKGS+=("gcc")
        fi
    fi
    if ! command -v pkg-config >/dev/null 2>&1; then
        if command -v pacman >/dev/null 2>&1; then
            MISSING_PKGS+=("pkgconf")
        else
            MISSING_PKGS+=("pkg-config")
        fi
    fi
fi

if [ ${#MISSING_PKGS[@]} -gt 0 ]; then
    echo "Missing system packages detected: ${MISSING_PKGS[*]}"
    if ask_consent "Install missing system packages now?"; then
        install_system_packages "${MISSING_PKGS[@]}"
    else
        echo "Skipping automatic package installation."
        if [ "$FROM_SOURCE" = true ] && { ! command -v cc >/dev/null 2>&1 && ! command -v gcc >/dev/null 2>&1; }; then
            echo "Error: A C compiler (gcc/build-essential) is required to build from source."
            exit 1
        fi
    fi
fi

# 2. Check Rust/Cargo when building from source
if [ "$FROM_SOURCE" = true ]; then
    if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
        # shellcheck disable=SC1091
        source "$HOME/.cargo/env"
    fi

    if ! command -v cargo >/dev/null 2>&1; then
        echo "Rust toolchain (cargo/rustc) is not installed."
        if ask_consent "Install Rust toolchain automatically via rustup?"; then
            if ! command -v curl >/dev/null 2>&1; then
                echo "Error: curl is required to install rustup."
                exit 1
            fi
            curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y
            # shellcheck disable=SC1091
            source "$HOME/.cargo/env"
        else
            echo "Error: cargo is required for --from-source installation."
            echo "Install Rust manually: curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y"
            exit 1
        fi
    fi

    echo "Building MinePi from source..."
    cargo build --release --target "$TARGET"
    BIN_SRC="target/$TARGET/release/minepi"
else
    ASSET_URL="https://github.com/${REPO}/releases/latest/download/minepi-${TARGET}.tar.gz"
    TMP_DIR="$(mktemp -d)"
    trap 'rm -rf "$TMP_DIR"' EXIT

    echo "Downloading $ASSET_URL..."
    if command -v curl >/dev/null 2>&1; then
        curl -fL "$ASSET_URL" -o "$TMP_DIR/minepi.tar.gz"
    elif command -v wget >/dev/null 2>&1; then
        wget -qO "$TMP_DIR/minepi.tar.gz" "$ASSET_URL"
    else
        echo "Error: neither curl nor wget is installed."
        exit 1
    fi

    tar -xzf "$TMP_DIR/minepi.tar.gz" -C "$TMP_DIR"
    BIN_SRC="$TMP_DIR/minepi"
fi

chmod +x "$BIN_SRC"

if [ ! -w "$INSTALL_DIR" ]; then
    echo "Installing minepi to $INSTALL_DIR (using sudo)..."
    run_privileged mkdir -p "$INSTALL_DIR"
    run_privileged install -m 0755 "$BIN_SRC" "$INSTALL_DIR/minepi"
else
    echo "Installing minepi to $INSTALL_DIR..."
    mkdir -p "$INSTALL_DIR"
    install -m 0755 "$BIN_SRC" "$INSTALL_DIR/minepi"
fi

hash -r 2>/dev/null || true

if command -v minepi >/dev/null 2>&1; then
    echo "Success! Installed: $(minepi --version)"
    echo "Run 'minepi' in your terminal to start."
else
    echo "Installed to $INSTALL_DIR/minepi."
    echo "If 'minepi' is not found, add $INSTALL_DIR to PATH:"
    echo "  export PATH=\"$INSTALL_DIR:\$PATH\""
fi
