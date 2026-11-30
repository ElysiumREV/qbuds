#!/bin/sh
# Build QBuds-x86_64.AppImage: the desktop app, plus the `qbuds` command (`QBuds.AppImage cli …`).
#   scripts/build-appimage.sh [output dir, default: dist]
# Build on an old distribution (CI uses Ubuntu 22.04) so the glibc it needs is old too.
# Wayland, Vulkan and fontconfig are loaded from the system at run time, as they must be;
# only the small xkbcommon/xcb-xkb libraries are bundled.
set -eu

cd "$(dirname "$0")/.."
OUT="${1:-dist}"
APPDIR="$(mktemp -d)/QBuds.AppDir"
TOOL_VERSION=1.9.1

cargo build --release --locked -p qbuds-cli -p qbuds-gui

install -Dm755 target/release/qbuds-gui "$APPDIR/usr/bin/qbuds-gui"
install -Dm755 target/release/qbuds "$APPDIR/usr/bin/qbuds"
install -Dm644 assets/icons/qbuds.svg "$APPDIR/usr/share/icons/hicolor/scalable/apps/io.github.qbuds.svg"
install -Dm644 packaging/linux/io.github.qbuds.desktop "$APPDIR/usr/share/applications/io.github.qbuds.desktop"
cp assets/icons/qbuds.svg "$APPDIR/io.github.qbuds.svg"
cp packaging/linux/io.github.qbuds.desktop "$APPDIR/io.github.qbuds.desktop"

for lib in libxkbcommon.so.0 libxkbcommon-x11.so.0 libxcb-xkb.so.1; do
    path="$(ldconfig -p | awk -v l="$lib" '$1 == l && /x86-64/ { print $NF; exit }')"
    [ -n "$path" ] && install -Dm644 "$path" "$APPDIR/usr/lib/$lib"
done

cat > "$APPDIR/AppRun" <<'RUN'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
export LD_LIBRARY_PATH="$HERE/usr/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
if [ "${1:-}" = "cli" ]; then
    shift
    exec "$HERE/usr/bin/qbuds" "$@"
fi
exec "$HERE/usr/bin/qbuds-gui" "$@"
RUN
chmod 755 "$APPDIR/AppRun"

TOOL="target/appimagetool-$TOOL_VERSION"
if [ ! -x "$TOOL" ]; then
    curl -fsSL -o "$TOOL" \
        "https://github.com/AppImage/appimagetool/releases/download/$TOOL_VERSION/appimagetool-x86_64.AppImage"
    chmod 755 "$TOOL"
fi
mkdir -p "$OUT"
# Extract-and-run: works where FUSE is unavailable (CI containers).
APPIMAGE_EXTRACT_AND_RUN=1 ARCH=x86_64 "$TOOL" --no-appstream "$APPDIR" "$OUT/QBuds-x86_64.AppImage"
echo "Built $OUT/QBuds-x86_64.AppImage"
