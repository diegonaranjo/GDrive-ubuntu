#!/bin/bash
#
# build-deb.sh — builds the installable .deb package.
#
# Ships the native Rust GTK4/libadwaita window (`gdrive-ui` / `gdrive`), the
# native Rust daemon with integrated StatusNotifierItem tray (`gdrive-daemon`),
# the Nautilus extension, the theme, icons, and desktop entries.
#
# System-wide, not per-user: the package cannot own ~/.config/systemd/user.
# `setup.sh` stays the only path that generates the user unit.
#
set -euo pipefail

PACKAGE_NAME="google-drive-ubuntu"
# DEBIAN/control is the single source of truth for the version.
VERSION="$(grep '^Version:' DEBIAN/control | cut -d' ' -f2)"
ARCH="$(dpkg --print-architecture)"

BUILD_DIR="build"
DEB_DIR="$BUILD_DIR/$PACKAGE_NAME"
APP_DIR="$DEB_DIR/usr/share/gdrive"
DAEMON_BIN="native/gdrive-core/target/release/gdrive-daemon"
UI_BIN="native/gdrive-ui/target/release/gdrive-ui"

echo "Building $PACKAGE_NAME v$VERSION ($ARCH)..."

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

# ── 2. Staging tree ────────────────────────────────────────────────────────
rm -rf "$BUILD_DIR"
mkdir -p "$DEB_DIR/DEBIAN" \
         "$APP_DIR" \
         "$DEB_DIR/usr/bin" \
         "$DEB_DIR/usr/share/applications" \
         "$DEB_DIR/usr/share/nautilus-python/extensions" \
         "$DEB_DIR/usr/share/doc/$PACKAGE_NAME" \
         "$DEB_DIR/usr/share/icons/hicolor/scalable/places" \
         "$DEB_DIR/usr/share/icons/hicolor/scalable/status" \
         "$DEB_DIR/usr/share/icons/hicolor/scalable/actions"

# ── 3. Assets (theme + icons) ──────────────────────────────────────────────
cp -a theme "$APP_DIR/"
cp -a icons "$APP_DIR/"

# ── 4. Entry points ────────────────────────────────────────────────────────
cp "$DAEMON_BIN" "$DEB_DIR/usr/bin/gdrive-daemon"
chmod 0755 "$DEB_DIR/usr/bin/gdrive-daemon"

cp "$UI_BIN" "$DEB_DIR/usr/bin/gdrive-ui"
chmod 0755 "$DEB_DIR/usr/bin/gdrive-ui"
ln -s gdrive-ui "$DEB_DIR/usr/bin/gdrive"

# ── 5. Icons, desktop entries, Nautilus extension ──────────────────────────
cp icons/google-drive.svg \
   "$DEB_DIR/usr/share/icons/hicolor/scalable/places/google-drive.svg"
cp icons/gdrive-*.svg \
   "$DEB_DIR/usr/share/icons/hicolor/scalable/status/" 2>/dev/null || true
if [ -d icons/lucide ]; then
    find icons/lucide -name '*.svg' \
        -exec cp -f {} "$DEB_DIR/usr/share/icons/hicolor/scalable/actions/" \;
fi

for f in desktop-files/*.desktop; do
    sed -e 's|@GDRIVE_LAUNCHER@|/usr/bin/gdrive|g' -e '/^#/d' "$f" \
        > "$DEB_DIR/usr/share/applications/$(basename "$f")"
done

cp nautilus-extension/goa_drive.py \
   "$DEB_DIR/usr/share/nautilus-python/extensions/goa_drive.py"

# ── 6. Documentation ───────────────────────────────────────────────────────
cp README.md "$DEB_DIR/usr/share/doc/$PACKAGE_NAME/README.md"
cp LICENSE "$DEB_DIR/usr/share/doc/$PACKAGE_NAME/copyright"
gzip -9 -n -c CHANGELOG.md > "$DEB_DIR/usr/share/doc/$PACKAGE_NAME/changelog.gz"

# ── 7. Control files ───────────────────────────────────────────────────────
sed "s|^Architecture:.*|Architecture: $ARCH|" DEBIAN/control \
    > "$DEB_DIR/DEBIAN/control"
cp DEBIAN/postinst DEBIAN/postrm "$DEB_DIR/DEBIAN/"
chmod 0755 "$DEB_DIR/DEBIAN/postinst" "$DEB_DIR/DEBIAN/postrm"

# ── 8. Build ───────────────────────────────────────────────────────────────
dpkg-deb --root-owner-group --build "$DEB_DIR" "$BUILD_DIR/$PACKAGE_NAME-$VERSION.deb"

echo ""
echo "Package built: $BUILD_DIR/$PACKAGE_NAME-$VERSION.deb"
echo "Verify it with: tools/check-deb.sh"
echo ""
echo "To install:"
echo "  sudo dpkg -i $BUILD_DIR/$PACKAGE_NAME-$VERSION.deb"
echo "  sudo apt-get install -f  # Fix any missing dependencies"
echo ""
echo "The systemd user unit is not created by the package. For the supervised"
echo "daemon (and integrated tray), run ./setup.sh from your clone as your user."
