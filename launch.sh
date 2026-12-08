#!/bin/bash
# GDrive - Launcher
# Starts the native Rust daemon (which also owns the system tray) and opens the
# native GTK4/libadwaita window (`gdrive-ui`).

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

DAEMON_BIN=""
for cand in \
    "$SCRIPT_DIR/native/gdrive-core/target/release/gdrive-daemon" \
    "$SCRIPT_DIR/native/gdrive-core/target/debug/gdrive-daemon" \
    "${HOME:-/nonexistent}/.local/bin/gdrive-daemon" \
    /usr/bin/gdrive-daemon
do
    if [ -x "$cand" ]; then
        DAEMON_BIN="$cand"
        break
    fi
done

if [ -x "$DAEMON_BIN" ] && ! busctl --user status com.gdrive.Client > /dev/null 2>&1; then
    if systemctl --user cat gdrive-daemon.service > /dev/null 2>&1; then
        systemctl --user start gdrive-daemon.service > /dev/null 2>&1 || true
    else
        "$DAEMON_BIN" >/dev/null 2>&1 &
    fi
fi

UI_BIN=""
for cand in \
    "$SCRIPT_DIR/native/gdrive-ui/target/release/gdrive-ui" \
    "$SCRIPT_DIR/native/gdrive-ui/target/debug/gdrive-ui" \
    "${HOME:-/nonexistent}/.local/bin/gdrive-ui" \
    /usr/bin/gdrive-ui
do
    if [ -x "$cand" ]; then
        UI_BIN="$cand"
        break
    fi
done

if ! busctl --user status com.gdrive.ClientUI > /dev/null 2>&1; then
    if [ -x "$UI_BIN" ]; then
        "$UI_BIN" "$@" &
    else
        echo "error: gdrive-ui binary not found (build native/gdrive-ui first)" >&2
        exit 1
    fi
else
    gapplication activate com.gdrive.ClientUI >/dev/null 2>&1 ||
        dbus-send --session --type=method_call \
            --dest=com.gdrive.ClientUI \
            /com/gdrive/ClientUI \
            org.freedesktop.Application.Activate >/dev/null 2>&1 || true
fi
