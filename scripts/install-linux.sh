#!/bin/sh
# Build QBuds and install it for the current user (no root needed):
#   ~/.local/bin/{qbuds,qbuds-gui}, the menu entry and the icon.
# Run again to update. `scripts/install-linux.sh --uninstall` removes everything it installed.
set -eu

cd "$(dirname "$0")/.."
BIN="${XDG_BIN_HOME:-$HOME/.local/bin}"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}"
APPS="$DATA/applications"
ICONS="$DATA/icons/hicolor/scalable/apps"
AUTOSTART="${XDG_CONFIG_HOME:-$HOME/.config}/autostart/io.github.qbuds.desktop"

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$BIN/qbuds" "$BIN/qbuds-gui" "$APPS/io.github.qbuds.desktop" "$ICONS/io.github.qbuds.svg" "$AUTOSTART"
    echo "QBuds removed."
    exit 0
fi

cargo build --release -p qbuds-cli -p qbuds-gui
install -Dm755 target/release/qbuds "$BIN/qbuds"
install -Dm755 target/release/qbuds-gui "$BIN/qbuds-gui"
install -Dm644 assets/icons/qbuds.svg "$ICONS/io.github.qbuds.svg"
install -Dm644 packaging/linux/io.github.qbuds.desktop "$APPS/io.github.qbuds.desktop"
command -v update-desktop-database >/dev/null && update-desktop-database -q "$APPS" || true
command -v gtk-update-icon-cache >/dev/null && gtk-update-icon-cache -qtf "$DATA/icons/hicolor" || true

echo "QBuds installed to $BIN. Make sure it is on your PATH."
