#!/bin/bash
#
# setup.sh — User installation for GDrive (pure Rust daemon + tray + GTK4 UI)
#
# Run after cloning the repository. NO sudo. It installs:
#   - Icons (google-drive + Lucide) into ~/.local/share/icons
#   - Native Rust binaries (gdrive-daemon + gdrive-ui + gdrive) into ~/.local/bin
#   - Nautilus extension into ~/.local/share/nautilus-python/extensions
#   - User systemd service gdrive-daemon.service (includes integrated SNI tray)
#   - Retires legacy gdrive-tray.service if present
#   - commit/push guards through core.hooksPath (tools/githooks)
#   - .desktop launcher for the applications menu
#
set -e

PROJECT_DIR="$(cd "$(dirname "$0")" && pwd)"

GREEN='\033[0;32m'
YELLOW='\033[1;33m'
NC='\033[0m'
log()  { echo -e "${GREEN}[✓]${NC} $1"; }
warn() { echo -e "${YELLOW}[!]${NC} $1"; }

# ── 1. Check dependencies ───────────────────────────────────────────────────
log "Checking runtime dependencies..."
command -v rclone >/dev/null 2>&1 \
    || warn "Missing rclone. Install from https://rclone.org/install/"
LDCONFIG_CACHE="$(ldconfig -p 2>/dev/null || true)"
grep -q 'libgtk-4\.so\.1' <<<"$LDCONFIG_CACHE" \
    || warn "Missing libgtk-4-1. Install: sudo apt install libgtk-4-1 libadwaita-1-0"
grep -q 'libadwaita-1\.so\.0' <<<"$LDCONFIG_CACHE" \
    || warn "Missing libadwaita-1-0. Install: sudo apt install libadwaita-1-0"

# ── 2. Icons ────────────────────────────────────────────────────────────────
ICONS_DIR="$HOME/.local/share/icons/hicolor/scalable"
log "Installing icons in $ICONS_DIR ..."
mkdir -p "$ICONS_DIR"/{actions,places,status,mimetypes,categories}

cp -f "$PROJECT_DIR/icons/google-drive.svg" "$ICONS_DIR/places/google-drive.svg"
cp -f "$PROJECT_DIR"/icons/gdrive-*.svg "$ICONS_DIR/status/" 2>/dev/null || true

if [ -d "$PROJECT_DIR/icons/lucide" ]; then
    find "$PROJECT_DIR/icons/lucide" -name '*.svg' -exec cp -f {} "$ICONS_DIR/actions/" \; 2>/dev/null || true
fi
gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" 2>/dev/null || true

# Stage a flat icon directory for tray IconThemePath resolution
GDRIVE_ICONS_DIR="$HOME/.local/share/gdrive/icons"
mkdir -p "$GDRIVE_ICONS_DIR"
cp -f "$PROJECT_DIR"/icons/*.svg "$GDRIVE_ICONS_DIR/" 2>/dev/null || true
log "Icons installed"

# ── 2b. Native Rust binaries (daemon + UI) ──────────────────────────────────
BIN_DIR="$HOME/.local/bin"
mkdir -p "$BIN_DIR"

log "Installing daemon (gdrive-daemon)..."
DAEMON_SRC=""
for cand in \
    "$PROJECT_DIR/native/gdrive-core/target/release/gdrive-daemon" \
    "$PROJECT_DIR/native/gdrive-core/target/debug/gdrive-daemon"
do
    [ -x "$cand" ] && DAEMON_SRC="$cand" && break
done
if [ -n "$DAEMON_SRC" ]; then
    cp -f "$DAEMON_SRC" "$BIN_DIR/gdrive-daemon"
    chmod +x "$BIN_DIR/gdrive-daemon"
    log "Daemon installed at $BIN_DIR/gdrive-daemon"
else
    warn "gdrive-daemon binary not found. Build it with:"
    warn "  cd native/gdrive-core && cargo build --release --locked"
fi

log "Installing GTK4 UI (gdrive-ui)..."
UI_SRC=""
for cand in \
    "$PROJECT_DIR/native/gdrive-ui/target/release/gdrive-ui" \
    "$PROJECT_DIR/native/gdrive-ui/target/debug/gdrive-ui"
do
    [ -x "$cand" ] && UI_SRC="$cand" && break
done
if [ -n "$UI_SRC" ]; then
    cp -f "$UI_SRC" "$BIN_DIR/gdrive-ui"
    chmod +x "$BIN_DIR/gdrive-ui"
    ln -sf gdrive-ui "$BIN_DIR/gdrive"
    log "UI installed at $BIN_DIR/gdrive-ui (and $BIN_DIR/gdrive)"
else
    warn "gdrive-ui binary not found. Build it with:"
    warn "  cd native/gdrive-ui && cargo build --release --locked"
fi

# ── 3. Nautilus extension ───────────────────────────────────────────────────
NAUT_EXT_DIR="$HOME/.local/share/nautilus-python/extensions"
if [ -d "$PROJECT_DIR/nautilus-extension" ]; then
    log "Installing Nautilus extension in $NAUT_EXT_DIR ..."
    mkdir -p "$NAUT_EXT_DIR"
    cp -f "$PROJECT_DIR/nautilus-extension/goa_drive.py" "$NAUT_EXT_DIR/"
fi

# ── 4. User systemd service (daemon with integrated tray) ───────────────────
SYSTEMD_DIR="$HOME/.config/systemd/user"
log "Installing systemd user service in $SYSTEMD_DIR ..."
mkdir -p "$SYSTEMD_DIR"

# Retire the legacy GTK3 tray service if an earlier setup installed it.
if systemctl --user list-unit-files gdrive-tray.service >/dev/null 2>&1 || [ -f "$SYSTEMD_DIR/gdrive-tray.service" ]; then
    systemctl --user disable --now gdrive-tray.service >/dev/null 2>&1 || true
    rm -f "$SYSTEMD_DIR/gdrive-tray.service"
    log "Retired legacy gdrive-tray.service (tray is now integrated in gdrive-daemon)"
fi

DAEMON_EXEC="$BIN_DIR/gdrive-daemon"
[ -x "$DAEMON_EXEC" ] || DAEMON_EXEC="$DAEMON_SRC"
if [ -n "$DAEMON_EXEC" ] && [ -x "$DAEMON_EXEC" ]; then
    cat > "$SYSTEMD_DIR/gdrive-daemon.service" <<EOF
[Unit]
Description=GDrive native daemon and tray (rclone sync engine)
After=graphical-session.target
PartOf=graphical-session.target

[Service]
ExecStart=$DAEMON_EXEC
Restart=on-failure
RestartSec=5

[Install]
WantedBy=graphical-session.target
EOF
    log "Installed gdrive-daemon.service (ExecStart=$DAEMON_EXEC)"
else
    warn "No daemon binary found: gdrive-daemon.service was not installed."
fi

systemctl --user daemon-reload
log "Enable it with: systemctl --user enable --now gdrive-daemon.service"

# ── 5. Git hooks: identity and secret guard ─────────────────────────────────
if git -C "$PROJECT_DIR" rev-parse --git-dir >/dev/null 2>&1; then
    log "Installing commit/push guards ..."
    "$PROJECT_DIR/tools/install-guard.sh" "$PROJECT_DIR"
else
    warn "Not a git clone: the commit/push guards were not installed."
fi

# ── 6. .desktop launcher ────────────────────────────────────────────────────
APPS_DIR="$HOME/.local/share/applications"
log "Installing launcher in $APPS_DIR ..."
mkdir -p "$APPS_DIR"
UI_LAUNCHER="$BIN_DIR/gdrive-ui"
[ -x "$UI_LAUNCHER" ] || UI_LAUNCHER="$PROJECT_DIR/launch.sh"
cat > "$APPS_DIR/gdrive.desktop" <<EOF
[Desktop Entry]
Version=1.0
Type=Application
Name=Google Drive
Comment=Google Drive desktop client
Comment[es]=Cliente de escritorio para Google Drive
Exec=$UI_LAUNCHER
Icon=google-drive
Terminal=false
Categories=Utility;FileTools;Network;
StartupNotify=true
StartupWMClass=com.gdrive.ClientUI
Keywords=Google;Drive;Cloud;Sync;
EOF
update-desktop-database "$APPS_DIR" 2>/dev/null || true

# ── 7. Configure rclone (interactive) ───────────────────────────────────────
if command -v rclone >/dev/null 2>&1; then
    if ! rclone listremotes 2>/dev/null | grep -qx "gdrive:"; then
        warn "rclone remote 'gdrive:' was not found."
        warn "To configure it run:  rclone config"
        warn "(Create a remote named 'gdrive', type 'drive', and authorize your account.)"
    else
        log "Remote 'gdrive:' already configured."
    fi
fi

echo
log "Setup complete."
echo
echo "  Default sync folder:  \$HOME/GoogleDrive"
echo "  Configuration:        ~/.config/gdrive/settings.json"
echo
echo "  Start the app now:    bash $PROJECT_DIR/launch.sh"
echo "  Start on login:       systemctl --user enable --now gdrive-daemon.service"
echo
