#!/usr/bin/env bash
set -euo pipefail

INSTALL_DIR="${MINEPI_INSTALL_DIR:-/usr/local/bin}"
BIN_PATH="$INSTALL_DIR/minepi"
PURGE=false

for arg in "$@"; do
    case "$arg" in
        --purge)
            PURGE=true
            ;;
        -h|--help)
            echo "Usage: uninstall.sh [--purge]"
            echo "  --purge   Also delete all MinePi servers, logs, cache, and config (~/.local/share/minepi, ~/.cache/minepi, ~/.config/minepi)"
            exit 0
            ;;
    esac
done

echo "=== MinePi Uninstaller ==="

# 1. Remove .deb package if installed via dpkg/apt
if command -v dpkg >/dev/null 2>&1 && dpkg -s minepi >/dev/null 2>&1; then
    echo "Removing minepi .deb package..."
    if [ "$PURGE" = true ]; then
        sudo apt-get purge -y minepi || sudo dpkg --purge minepi
    else
        sudo apt-get remove -y minepi || sudo dpkg -r minepi
    fi
fi

# 2. Remove binary installed via install.sh or manual copy
if [ -f "$BIN_PATH" ]; then
    echo "Removing binary $BIN_PATH..."
    if [ -w "$INSTALL_DIR" ]; then
        rm -f "$BIN_PATH"
    else
        sudo rm -f "$BIN_PATH"
    fi
fi

# Also check ~/.local/bin/minepi just in case
LOCAL_BIN="$HOME/.local/bin/minepi"
if [ -f "$LOCAL_BIN" ]; then
    echo "Removing binary $LOCAL_BIN..."
    rm -f "$LOCAL_BIN"
fi

# 3. Optionally remove data, cache, and config directories
DATA_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/minepi"
CACHE_DIR="${XDG_CACHE_HOME:-$HOME/.cache}/minepi"
CONFIG_DIR="${XDG_CONFIG_HOME:-$HOME/.config}/minepi"

if [ "$PURGE" = true ]; then
    echo "Purging MinePi data, cache, and config directories..."
    rm -rf "$DATA_DIR" "$CACHE_DIR" "$CONFIG_DIR"
    echo "All MinePi files and servers removed."
else
    echo "MinePi binary removed. Your servers and configs were kept:"
    echo "  Data/Servers: $DATA_DIR"
    echo "  Cache:        $CACHE_DIR"
    echo "  Config:       $CONFIG_DIR"
    echo "To remove everything including servers, run with --purge."
fi

hash -r 2>/dev/null || true
echo "Done!"
