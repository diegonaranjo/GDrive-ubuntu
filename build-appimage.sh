#!/bin/bash
#
# build-appimage.sh — builds the portable Linux AppImage.
#
# Compiles both Rust binaries (gdrive-daemon + gdrive-ui), stages an AppDir with
# the theme, icons, desktop entry, launch.sh and an AppRun that starts the daemon
# and then the UI from $APPDIR/usr/bin, then uses linuxdeploy with its GTK
# plugin to bundle GTK4/libadwaita and its runtime dependencies, and finally
# appimagetool to produce the .AppImage.
#
# rclone is NOT bundled: it remains an external runtime requirement, like the
# Rust binaries.
#
# Usage: ./build-appimage.sh [output-directory]
#   Without an argument the artifact is written to build/.
#
set -euo pipefail

PACKAGE_NAME="google-drive-ubuntu"
# DEBIAN/control is the single source of truth for the version.
VERSION="$(grep '^Version:' DEBIAN/control | cut -d' ' -f2)"
ARCH="$(dpkg --print-architecture)"
case "$ARCH" in
    amd64) APPIMAGE_ARCH="x86_64" ;;
    arm64) APPIMAGE_ARCH="aarch64" ;;
    *)
        echo "error: unsupported architecture for the AppImage: $ARCH" >&2
        exit 1
        ;;
esac

LINUXDEPLOY_VERSION="1-alpha-20251107-1"
APPIMAGETOOL_VERSION="1.9.1"
GTK_PLUGIN_COMMIT="87d45fbe85bfcb31d885c4c66baba34b26443997"

OUTPUT_DIR="${1:-build}"
BUILD_DIR="build"
TOOLS_DIR="$BUILD_DIR/appimage-tools"
APPDIR="$BUILD_DIR/$PACKAGE_NAME.AppDir"
OUTPUT="$OUTPUT_DIR/$PACKAGE_NAME-$VERSION-$APPIMAGE_ARCH.AppImage"

LINUXDEPLOY="$TOOLS_DIR/linuxdeploy-$APPIMAGE_ARCH.AppImage"
APPIMAGETOOL="$TOOLS_DIR/appimagetool-$APPIMAGE_ARCH.AppImage"
GTK_PLUGIN="$TOOLS_DIR/linuxdeploy-plugin-gtk.sh"

DAEMON_BIN="native/gdrive-core/target/release/gdrive-daemon"
UI_BIN="native/gdrive-ui/target/release/gdrive-ui"

# Run the downloaded AppImage tools without FUSE (Ubuntu 24.04+ does not ship
# libfuse2 by default).
export APPIMAGE_EXTRACT_AND_RUN=1
export DEPLOY_GTK_VERSION=4

echo "Building $PACKAGE_NAME v$VERSION AppImage ($APPIMAGE_ARCH)..."

# ── 1. Native Rust binaries (daemon + UI) ──────────────────────────────────
echo "Building gdrive-daemon (cargo build --release --locked)..."
( cd native/gdrive-core && cargo build --release --locked )
if [ ! -x "$DAEMON_BIN" ]; then
    echo "error: $DAEMON_BIN not found after the build" >&2
    exit 1
fi

echo "Building gdrive-ui (cargo build --release --locked)..."
( cd native/gdrive-ui && cargo build --release --locked )
if [ ! -x "$UI_BIN" ]; then
    echo "error: $UI_BIN not found after the build" >&2
    exit 1
fi

# ── 2. Build tools (pinned versions, cached under build/) ───────────────────
mkdir -p "$TOOLS_DIR" "$OUTPUT_DIR"

download() {
    local url="$1"
    local dest="$2"
    if [ -s "$dest" ]; then
        return 0
    fi
    echo "Downloading $(basename "$dest")..."
    curl -fSL --retry 3 -o "$dest.part" "$url"
    mv "$dest.part" "$dest"
}

download \
    "https://github.com/linuxdeploy/linuxdeploy/releases/download/$LINUXDEPLOY_VERSION/linuxdeploy-$APPIMAGE_ARCH.AppImage" \
    "$LINUXDEPLOY"
download \
    "https://github.com/AppImage/appimagetool/releases/download/$APPIMAGETOOL_VERSION/appimagetool-$APPIMAGE_ARCH.AppImage" \
    "$APPIMAGETOOL"
download \
    "https://raw.githubusercontent.com/linuxdeploy/linuxdeploy-plugin-gtk/$GTK_PLUGIN_COMMIT/linuxdeploy-plugin-gtk.sh" \
    "$GTK_PLUGIN"
chmod +x "$LINUXDEPLOY" "$APPIMAGETOOL" "$GTK_PLUGIN"

if ! command -v rsvg-convert >/dev/null 2>&1; then
    echo "error: rsvg-convert not found (install librsvg2-bin)" >&2
    exit 1
fi

# linuxdeploy's excludelist assumes these are present on the base system. A
# clean Ubuntu minimal install has none of them, and GTK4/Pango/librsvg need
# them, so deploy them explicitly.
resolve_library() {
    local name="$1"
    local path
    path="$(ldconfig -p | awk -v lib="$name" '$1 == lib { print $NF; exit }')"
    if [ -z "$path" ]; then
        echo "error: required host library not found: $name" >&2
        exit 1
    fi
    printf '%s' "$path"
}

EXTRA_LIBRARIES=(
    "$(resolve_library libfribidi.so.0)"
    "$(resolve_library libharfbuzz.so.0)"
    "$(resolve_library libfontconfig.so.1)"
    "$(resolve_library libwayland-client.so.0)"
)

# ── 3. Stage the AppDir ────────────────────────────────────────────────────
echo "Staging AppDir..."
rm -rf "$APPDIR"
mkdir -p \
    "$APPDIR/usr/bin" \
    "$APPDIR/usr/share/gdrive/theme" \
    "$APPDIR/usr/share/gdrive/icons" \
    "$APPDIR/usr/share/icons/hicolor/scalable/places" \
    "$APPDIR/usr/share/icons/hicolor/scalable/status" \
    "$APPDIR/usr/share/icons/hicolor/scalable/actions"

# Theme and flat icon bundle (used by the native UI and the ksni tray).
cp theme/theme.css "$APPDIR/usr/share/gdrive/theme/theme.css"
cp icons/*.svg "$APPDIR/usr/share/gdrive/icons/"

# Hicolor theme (window icon + Lucide symbolic icons).
cp icons/google-drive.svg \
   "$APPDIR/usr/share/icons/hicolor/scalable/places/google-drive.svg"
cp icons/gdrive-*.svg \
   "$APPDIR/usr/share/icons/hicolor/scalable/status/" 2>/dev/null || true
if [ -d icons/lucide ]; then
    find icons/lucide -name '*.svg' \
        -exec cp -f {} "$APPDIR/usr/share/icons/hicolor/scalable/actions/" \;
fi

# Launcher (also copied into the AppDir so AppRun uses the same logic as the
# clone/.deb installations and resolves $APPDIR/usr/bin).
cp launch.sh "$APPDIR/usr/bin/gdrive-launch"
chmod 0755 "$APPDIR/usr/bin/gdrive-launch"

# Desktop entry and root icon for AppImage (generated outside the AppDir so
# linuxdeploy deploys them as root files).
DESKTOP_FILE="$BUILD_DIR/gdrive-settings.desktop"
sed -e 's|@GDRIVE_LAUNCHER@|gdrive-launch|g' -e '/^#/d' \
    desktop-files/gdrive-settings.desktop > "$DESKTOP_FILE"

ROOT_ICON="$BUILD_DIR/google-drive.png"
rsvg-convert -w 256 -h 256 icons/google-drive.svg -o "$ROOT_ICON"

# ── 4. linuxdeploy + GTK plugin + appimagetool ─────────────────────────────
echo "Running linuxdeploy (GTK 4 plugin)..."
"$LINUXDEPLOY" \
    --appdir "$APPDIR" \
    --executable "$DAEMON_BIN" \
    --executable "$UI_BIN" \
    --desktop-file "$DESKTOP_FILE" \
    --icon-file "$ROOT_ICON" \
    --icon-filename google-drive \
    --custom-apprun appimage/AppRun \
    --library "${EXTRA_LIBRARIES[0]}" \
    --library "${EXTRA_LIBRARIES[1]}" \
    --library "${EXTRA_LIBRARIES[2]}" \
    --library "${EXTRA_LIBRARIES[3]}" \
    --plugin gtk

# Keep the standard `/usr/bin/gdrive` alias inside the AppDir, like the .deb.
ln -sf gdrive-ui "$APPDIR/usr/bin/gdrive"

echo "Running appimagetool..."
ARCH="$APPIMAGE_ARCH" "$APPIMAGETOOL" "$APPDIR" "$OUTPUT"

echo ""
echo "AppImage built: $OUTPUT"
echo "Verify it with: tools/check-appimage.sh $OUTPUT"
echo ""
echo "Runtime requirements:"
echo "  - rclone (external, same as the .deb)"
echo "  - The AppImage bundles GTK4/libadwaita and the rest of the runtime."
