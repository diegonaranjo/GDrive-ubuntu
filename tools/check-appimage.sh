#!/bin/bash
#
# check-appimage.sh — verifies that the built .AppImage is a portable GDrive
# bundle: Rust daemon + GTK4 UI, AppDir-compatible launcher, theme, icons,
# desktop entry, bundled GTK/libadwaita, and none of the non-portable pieces
# (Nautilus extension, systemd user unit, rclone).
#
# Usage: tools/check-appimage.sh [path/to/package.AppImage]
#   Without an argument it builds the AppImage first.
#
set -uo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PACKAGE_NAME="google-drive-ubuntu"
cd "$REPO_DIR" || exit 1

red()   { printf '\033[0;31m[✗]\033[0m %s\n' "$1"; }
green() { printf '\033[0;32m[✓]\033[0m %s\n' "$1"; }

ARCH="$(dpkg --print-architecture)"
case "$ARCH" in
    amd64) APPIMAGE_ARCH="x86_64" ;;
    arm64) APPIMAGE_ARCH="aarch64" ;;
    *) APPIMAGE_ARCH="$(uname -m)" ;;
esac

APPIMAGE="${1:-}"
if [ -z "$APPIMAGE" ]; then
    if ! ./build-appimage.sh >/dev/null 2>&1; then
        red "build-appimage.sh failed; run it directly to see why"
        exit 1
    fi
    VERSION="$(grep '^Version:' DEBIAN/control | cut -d' ' -f2)"
    APPIMAGE="build/$PACKAGE_NAME-$VERSION-$APPIMAGE_ARCH.AppImage"
fi

if [ ! -f "$APPIMAGE" ]; then
    red "AppImage not found: $APPIMAGE"
    exit 1
fi
APPIMAGE="$(cd "$(dirname "$APPIMAGE")" && pwd)/$(basename "$APPIMAGE")"

ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT

if ! ( cd "$ROOT" && "$APPIMAGE" --appimage-extract >/dev/null 2>&1 ); then
    red "could not extract $APPIMAGE"
    exit 1
fi
FS="$ROOT/squashfs-root"

failures=0
fail() { red "$1"; failures=$((failures + 1)); }
pass() { green "$1"; }

echo "Checking $APPIMAGE"
echo

# ── 1. AppDir root / runtime ────────────────────────────────────────────────
echo "AppDir root:"
if [ -x "$FS/AppRun" ]; then
    pass "AppRun executable"
else
    fail "AppRun missing or not executable"
fi
if [ -f "$FS/AppRun.wrapped" ] && grep -q 'APPDIR' "$FS/AppRun.wrapped"; then
    pass "custom AppRun uses APPDIR"
else
    fail "custom AppRun (AppRun.wrapped) missing or not APPDIR-aware"
fi
if [ -f "$FS/apprun-hooks/linuxdeploy-plugin-gtk.sh" ]; then
    pass "linuxdeploy GTK plugin hook installed"
else
    fail "apprun-hooks/linuxdeploy-plugin-gtk.sh missing"
fi
desktop_count=$(find "$FS" -maxdepth 1 -name '*.desktop' \( -type f -o -type l \) | wc -l)
if [ "$desktop_count" -eq 1 ]; then
    pass "exactly one root desktop entry"
else
    fail "expected 1 root desktop entry, found $desktop_count"
fi
root_desktop="$(find "$FS" -maxdepth 1 -name '*.desktop' \( -type f -o -type l \) | head -n1)"
if [ -n "$root_desktop" ] && [ -f "$root_desktop" ]; then
    if grep -q '^Exec=gdrive-launch$' "$root_desktop"; then
        pass "desktop Exec=gdrive-launch"
    else
        fail "desktop Exec is not gdrive-launch: $(grep '^Exec=' "$root_desktop" || true)"
    fi
    if grep -q '^Icon=google-drive$' "$root_desktop"; then
        pass "desktop Icon=google-drive"
    else
        fail "desktop Icon is not google-drive"
    fi
    if command -v desktop-file-validate >/dev/null 2>&1; then
        if desktop-file-validate "$root_desktop" 2>"$ROOT/desktop.err"; then
            pass "desktop-file-validate passes"
        else
            fail "desktop-file-validate failed: $(cat "$ROOT/desktop.err")"
        fi
    fi
else
    fail "root desktop entry does not resolve"
fi
if [ -e "$FS/google-drive.png" ]; then
    if file -L "$FS/google-drive.png" | grep -q 'PNG image'; then
        pass "root icon google-drive.png is a PNG image"
    else
        fail "root icon google-drive.png is not a PNG image"
    fi
else
    fail "root icon google-drive.png missing"
fi

# ── 2. Binaries and launcher ────────────────────────────────────────────────
echo
echo "Binaries and launcher:"
for bin in usr/bin/gdrive-daemon usr/bin/gdrive-ui usr/bin/gdrive-launch; do
    if [ -x "$FS/$bin" ]; then
        pass "/$bin executable"
    else
        fail "/$bin missing or not executable"
    fi
done
for bin in usr/bin/gdrive-daemon usr/bin/gdrive-ui; do
    if [ -x "$FS/$bin" ] && file -L "$FS/$bin" | grep -q 'ELF'; then
        pass "/$bin is a compiled ELF binary"
    else
        fail "/$bin is not an ELF binary"
    fi
done
if [ -e "$FS/usr/bin/gdrive" ] && file -L "$FS/usr/bin/gdrive" | grep -q 'ELF'; then
    pass "/usr/bin/gdrive resolves to a compiled ELF binary"
else
    fail "/usr/bin/gdrive does not resolve to an ELF binary"
fi
if [ -f "$FS/usr/bin/gdrive-launch" ] && grep -q 'APPDIR' "$FS/usr/bin/gdrive-launch"; then
    pass "gdrive-launch resolves APPDIR binaries"
else
    fail "gdrive-launch does not reference APPDIR"
fi

# ── 3. Assets ───────────────────────────────────────────────────────────────
echo
echo "Assets:"
for path in \
    usr/share/gdrive/theme/theme.css \
    usr/share/gdrive/icons/google-drive.svg \
    usr/share/gdrive/icons/gdrive-status-symbolic.svg \
    usr/share/gdrive/icons/gdrive-syncing-frame-8.svg \
    usr/share/icons/hicolor/scalable/places/google-drive.svg \
    usr/share/icons/hicolor/scalable/status/gdrive-status-symbolic.svg \
    usr/share/applications/gdrive-settings.desktop
do
    if [ -f "$FS/$path" ]; then
        pass "/$path"
    else
        fail "missing /$path"
    fi
done
if [ -d "$FS/usr/share/icons/hicolor/scalable/actions" ]; then
    count=$(find "$FS/usr/share/icons/hicolor/scalable/actions" -name '*.svg' | wc -l)
    if [ "$count" -gt 0 ]; then
        pass "$count Lucide symbolic icons staged"
    else
        fail "no Lucide symbolic icons staged"
    fi
else
    fail "usr/share/icons/hicolor/scalable/actions missing"
fi

# ── 4. Bundled GTK/libadwaita runtime ───────────────────────────────────────
echo
echo "Bundled runtime:"
for lib in 'libgtk-4.so*' 'libadwaita-1.so*' 'libglib-2.0.so*' 'libgio-2.0.so*' \
           'libfribidi.so*' 'libharfbuzz.so*' 'libfontconfig.so*' 'libwayland-client.so*'; do
    if find "$FS/usr/lib" -name "$lib" 2>/dev/null | grep -q .; then
        pass "bundled $lib"
    else
        fail "missing bundled $lib under usr/lib"
    fi
done

# ── 5. Explicit non-goals (portable bundle hygiene) ─────────────────────────
echo
echo "Portable bundle hygiene:"
if [ -e "$FS/usr/share/nautilus-python" ] || find "$FS" -name 'goa_drive.py' | grep -q .; then
    fail "Nautilus extension must not be bundled in the AppImage"
else
    pass "no Nautilus extension bundled"
fi
if find "$FS" -name 'gdrive-daemon.service' | grep -q .; then
    fail "systemd user unit must not be bundled in the AppImage"
else
    pass "no systemd user unit bundled"
fi
if [ -e "$FS/usr/bin/rclone" ]; then
    fail "rclone must remain an external runtime requirement, not bundled"
else
    pass "rclone is not bundled (external requirement)"
fi
if grep -rq 'RUTA_DEL_PROYECTO\|@GDRIVE_LAUNCHER@' "$FS" 2>/dev/null; then
    fail "unresolved placeholder reached the AppImage"
else
    pass "no unresolved placeholders"
fi

echo
if [ "$failures" -eq 0 ]; then
    echo "All checks passed: $APPIMAGE"
    exit 0
fi
echo "$failures check(s) failed"
exit 1
