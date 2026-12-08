#!/bin/bash
#
# verify.sh — verifies a GDrive installation (pure Rust UI/daemon/tray + Nautilus).
#
set -uo pipefail

RED=$'\033[0;31m'
GREEN=$'\033[0;32m'
YELLOW=$'\033[1;33m'
NC=$'\033[0m'
REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

echo "=========================================="
echo "  Verifying GDrive Installation"
echo "=========================================="
echo

issues=0
check() {
    local name="$1"
    local command="$2"
    if eval "$command" &>/dev/null; then
        printf '%s[✓]%s %s\n' "$GREEN" "$NC" "$name"
        return 0
    fi
    printf '%s[✗]%s %s\n' "$RED" "$NC" "$name"
    issues=$((issues + 1))
    return 1
}
info() {
    local name="$1"
    local command="$2"
    if eval "$command" &>/dev/null; then
        printf '%s[✓]%s %s\n' "$GREEN" "$NC" "$name"
    else
        printf '%s[!]%s %s (not present)\n' "$YELLOW" "$NC" "$name"
    fi
}

# ── Dependencies ────────────────────────────────────────────────────────────
echo "Dependencies:"
LDCONFIG_CACHE="$(ldconfig -p 2>/dev/null || true)"
check "libgtk-4-1" "grep -q 'libgtk-4\.so\.1' <<<\"\$LDCONFIG_CACHE\""
check "libadwaita-1-0" "grep -q 'libadwaita-1\.so\.0' <<<\"\$LDCONFIG_CACHE\""
check "nautilus" "command -v nautilus"
check "python3-nautilus" "python3 -c \"import gi; gi.require_version('Nautilus','4.1')\""
check "rclone" "command -v rclone"
check "busctl" "command -v busctl"

# ── Install paths ───────────────────────────────────────────────────────────
echo
echo "Installation:"
packaged=0
user_install=0
[ -x /usr/bin/gdrive-ui ] && packaged=1
[ -x "$HOME/.local/bin/gdrive-daemon" ] && user_install=1
[ -x "$HOME/.local/bin/gdrive-ui" ] && user_install=1

if [ "$packaged" -eq 1 ]; then
    echo "  packaged (.deb):"
    check "  /usr/share/gdrive/theme/theme.css" "test -f /usr/share/gdrive/theme/theme.css"
    check "  /usr/bin/gdrive" "test -x /usr/bin/gdrive"
    check "  /usr/bin/gdrive-ui" "test -x /usr/bin/gdrive-ui"
    check "  /usr/bin/gdrive-daemon" "test -x /usr/bin/gdrive-daemon"
    check "  Nautilus extension" "test -f /usr/share/nautilus-python/extensions/goa_drive.py"
    check "  Google Drive menu entry" "test -f /usr/share/applications/gdrive-settings.desktop"
fi

if [ "$user_install" -eq 1 ]; then
    echo "  user install (setup.sh):"
    check "  ~/.local/bin/gdrive-daemon" "test -x $HOME/.local/bin/gdrive-daemon"
    check "  ~/.local/bin/gdrive-ui" "test -x $HOME/.local/bin/gdrive-ui"
    check "  Nautilus extension" "test -f $HOME/.local/share/nautilus-python/extensions/goa_drive.py"
    check "  icons (hicolor)" "test -f $HOME/.local/share/icons/hicolor/scalable/places/google-drive.svg"
    check "  icons (tray bundle)" "test -f $HOME/.local/share/gdrive/icons/google-drive.svg"
fi

if [ "$packaged" -eq 0 ] && [ "$user_install" -eq 0 ]; then
    clone=0
    [ -x "$REPO_DIR/native/gdrive-core/target/release/gdrive-daemon" ] && clone=1
    if [ "$clone" -eq 1 ]; then
        echo "  clone build (this repository):"
        check "  target/release/gdrive-daemon" \
            "test -x $REPO_DIR/native/gdrive-core/target/release/gdrive-daemon"
        check "  target/release/gdrive-ui" \
            "test -x $REPO_DIR/native/gdrive-ui/target/release/gdrive-ui"
    else
        echo "  no installation found"
        issues=$((issues + 1))
    fi
fi

# ── systemd user unit ───────────────────────────────────────────────────────
echo
echo "User service:"
check "gdrive-daemon.service enabled" "systemctl --user is-enabled gdrive-daemon.service"

if systemctl --user cat gdrive-daemon.service >/dev/null 2>&1; then
    partof="$(systemctl --user show gdrive-daemon.service -p PartOf --value)"
    if [ "$partof" = "graphical-session.target" ]; then
        printf '%s[✓]%s gdrive-daemon.service is PartOf=graphical-session.target\n' "$GREEN" "$NC"
    else
        printf '%s[✗]%s gdrive-daemon.service PartOf=%s (expected graphical-session.target)\n' \
            "$RED" "$NC" "${partof:-<empty>}"
        issues=$((issues + 1))
    fi
fi

if systemctl --user cat gdrive-tray.service >/dev/null 2>&1; then
    printf '%s[!]%s legacy gdrive-tray.service still exists (re-run ./setup.sh to remove)\n' "$YELLOW" "$NC"
fi

# ── Runtime ─────────────────────────────────────────────────────────────────
echo
echo "Runtime:"
check "daemon owns com.gdrive.Client" "busctl --user status com.gdrive.Client"
if [ -f "$HOME/.config/rclone/rclone.conf" ] && grep -q '^\[gdrive\]' "$HOME/.config/rclone/rclone.conf"; then
    printf '%s[✓]%s rclone remote gdrive configured\n' "$GREEN" "$NC"
else
    printf '%s[✗]%s rclone remote gdrive not configured (run: rclone config)\n' "$RED" "$NC"
    issues=$((issues + 1))
fi

# ── Retired root installer (informational) ──────────────────────────────────
echo
echo "Legacy root installer (informational, retired):"
info "  /usr/local/bin/gdrive-sync" "test -e /usr/local/bin/gdrive-sync"
info "  autostart entry" "test -e $HOME/.config/autostart/google-drive-sync.desktop"

# ── Result ──────────────────────────────────────────────────────────────────
echo
echo "=========================================="
if [ "$issues" -eq 0 ]; then
    printf '%sAll checks passed!%s\n' "$GREEN" "$NC"
    echo
    echo "Next steps if the account is not configured yet:"
    echo "  1. rclone config          (create the 'gdrive' remote)"
    echo "  2. ./setup.sh             (supervised daemon + integrated tray, as your user)"
    echo "  3. gdrive                 (or the Google Drive menu entry)"
else
    printf '%sFound %s issue(s)%s\n' "$YELLOW" "$issues" "$NC"
    echo
    echo "To fix a packaged install: sudo apt install -f && sudo dpkg -i build/google-drive-ubuntu-*.deb"
    echo "To fix a user install:     ./setup.sh"
fi
echo "=========================================="

[ "$issues" -eq 0 ]
