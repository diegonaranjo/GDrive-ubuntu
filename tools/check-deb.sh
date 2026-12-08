#!/bin/bash
#
# check-deb.sh — verifies that the built .deb contains a runnable pure-Rust
# desktop client (gdrive-daemon + gdrive-ui) and Nautilus extension.
#
# Usage: tools/check-deb.sh [path/to/package.deb]
#   Without an argument it builds the package first.
#
set -uo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PACKAGE_NAME="google-drive-ubuntu"
cd "$REPO_DIR" || exit 1

red()   { printf '\033[0;31m[✗]\033[0m %s\n' "$1"; }
green() { printf '\033[0;32m[✓]\033[0m %s\n' "$1"; }

DEB="${1:-}"
if [ -z "$DEB" ]; then
    if ! ./build-deb.sh >/dev/null 2>&1; then
        red "build-deb.sh failed; run it directly to see why"
        exit 1
    fi
    VERSION="$(grep '^Version:' DEBIAN/control | cut -d' ' -f2)"
    DEB="build/$PACKAGE_NAME-$VERSION.deb"
fi

if [ ! -f "$DEB" ]; then
    red "package not found: $DEB"
    exit 1
fi

ROOT="$(mktemp -d)"
trap 'rm -rf "$ROOT"' EXIT
dpkg-deb -x "$DEB" "$ROOT/fs" || { red "dpkg-deb -x failed on $DEB"; exit 1; }
dpkg-deb -e "$DEB" "$ROOT/meta" || { red "dpkg-deb -e failed on $DEB"; exit 1; }

failures=0
fail() { red "$1"; failures=$((failures + 1)); }
pass() { green "$1"; }

echo "Checking $DEB"
echo

# ── 1. Assets & absence of retired Python UI/tray ───────────────────────────
echo "Application payload:"
for path in \
    usr/share/gdrive/theme/theme.css \
    usr/share/gdrive/icons/google-drive.svg
do
    [ -f "$ROOT/fs/$path" ] || fail "missing /$path"
done
for retired in \
    usr/share/gdrive/gdrive-app.py \
    usr/share/gdrive/gdrive-tray.py \
    usr/share/gdrive/gdrive
do
    [ ! -e "$ROOT/fs/$retired" ] || fail "retired Python legacy /$retired still staged"
done
[ "$failures" -eq 0 ] && pass "native assets staged cleanly (no legacy Python UI)"

# ── 2. Binaries and entry points ────────────────────────────────────────────
echo
echo "Entry points:"
[ -e "$ROOT/fs/usr/bin/gdrive" ] || fail "/usr/bin/gdrive missing"
[ -x "$ROOT/fs/usr/bin/gdrive-ui" ] || fail "/usr/bin/gdrive-ui missing or not executable"
[ -x "$ROOT/fs/usr/bin/gdrive-daemon" ] || fail "/usr/bin/gdrive-daemon missing or not executable"

for bin in usr/bin/gdrive-daemon usr/bin/gdrive-ui; do
    if [ -x "$ROOT/fs/$bin" ]; then
        if file -L "$ROOT/fs/$bin" | grep -q 'ELF'; then
            pass "/$bin is a compiled ELF binary"
        else
            fail "/$bin is not an ELF binary"
        fi
    fi
done

if [ -L "$ROOT/fs/usr/bin/gdrive" ] || [ -x "$ROOT/fs/usr/bin/gdrive" ]; then
    if file -L "$ROOT/fs/usr/bin/gdrive" | grep -q 'ELF'; then
        pass "/usr/bin/gdrive resolves to a compiled ELF binary"
    else
        fail "/usr/bin/gdrive does not resolve to an ELF binary"
    fi
fi

# ── 3. Nautilus extension, icons, desktop entries, docs ─────────────────────
echo
echo "Integration and documentation:"
for path in \
    usr/share/nautilus-python/extensions/goa_drive.py \
    usr/share/applications/gdrive-settings.desktop \
    usr/share/applications/google-drive.desktop \
    usr/share/applications/google-docs.desktop \
    usr/share/applications/google-sheets.desktop \
    usr/share/applications/google-slides.desktop \
    usr/share/icons/hicolor/scalable/places/google-drive.svg \
    usr/share/icons/hicolor/scalable/status/gdrive-status-symbolic.svg \
    usr/share/doc/google-drive-ubuntu/README.md \
    usr/share/doc/google-drive-ubuntu/copyright
do
    [ -f "$ROOT/fs/$path" ] || fail "missing /$path"
done
if [ -d "$ROOT/fs/usr/share/icons/hicolor/scalable/actions" ]; then
    count=$(find "$ROOT/fs/usr/share/icons/hicolor/scalable/actions" -name '*.svg' | wc -l)
    [ "$count" -gt 0 ] || fail "no Lucide symbolic icons staged"
fi

# ── 4. Placeholders and retired dependencies ────────────────────────────────
echo
echo "Package hygiene:"
if grep -rn 'RUTA_DEL_PROYECTO' "$ROOT/fs" >/dev/null 2>&1; then
    fail "RUTA_DEL_PROYECTO reached the package (desktop Exec not substituted)"
    grep -rn 'RUTA_DEL_PROYECTO' "$ROOT/fs" | head -3 | sed 's/^/    /'
else
    pass "no RUTA_DEL_PROYECTO placeholder"
fi

if grep -rIn '@[A-Z_]\+@' "$ROOT/fs" >/dev/null 2>&1; then
    fail "unresolved @PLACEHOLDER@ token reached the package"
    grep -rIn '@[A-Z_]\+@' "$ROOT/fs" | head -3 | sed 's/^/    /'
else
    pass "no unresolved @PLACEHOLDER@ token"
fi

for retired in gnome-online-accounts gir1.2-goa-1.0 gir1.2-ayatanaappindicator3-0.1 python3-gi gir1.2-gtk-4.0 gir1.2-adw-1; do
    if grep -q "$retired" "$ROOT/meta/control"; then
        fail "DEBIAN/control still depends on retired $retired"
    fi
done

if grep -rq '__pycache__' <(find "$ROOT/fs" -name '__pycache__'); then
    fail "__pycache__ staged into the package"
else
    pass "no __pycache__ staged"
fi

if [ -d "$ROOT/fs/usr/local/bin" ]; then
    fail "package still installs into /usr/local/bin"
fi

# ── 5. Architecture ─────────────────────────────────────────────────────────
echo
echo "Metadata:"
pkg_arch="$(grep '^Architecture:' "$ROOT/meta/control" | awk '{print $2}')"
host_arch="$(dpkg --print-architecture)"
if [ "$pkg_arch" = "$host_arch" ]; then
    pass "Architecture: $pkg_arch (matches the host)"
elif [ "$pkg_arch" = "all" ]; then
    fail "Architecture: all, but the package ships compiled binaries"
else
    fail "Architecture: $pkg_arch does not match the host ($host_arch)"
fi

exec_line="$(grep '^Exec=' "$ROOT/fs/usr/share/applications/gdrive-settings.desktop" | cut -d= -f2-)"
exec_path="$(printf '%s' "$exec_line" | awk '{print $1}')"
if [ -n "$exec_path" ] && [ -e "$ROOT/fs$exec_path" ]; then
    pass "desktop Exec resolves inside the package: $exec_line"
else
    fail "desktop Exec does not resolve inside the package: '$exec_line'"
fi

if [ -f "$ROOT/meta/postinst" ] && [ -f "$ROOT/meta/postrm" ]; then
    pass "maintainer scripts present"
else
    fail "DEBIAN/postinst or DEBIAN/postrm missing"
fi

echo
if [ "$failures" -eq 0 ]; then
    echo "All checks passed: $DEB"
    exit 0
fi
echo "$failures check(s) failed"
exit 1
