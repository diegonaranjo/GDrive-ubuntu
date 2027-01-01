#!/bin/bash
# GDrive - Launcher
# Starts the native Rust daemon (which also owns the system tray) and opens the
# native GTK4/libadwaita window (`gdrive-ui`).
#
# Works from a source clone, a `.deb`/per-user install, and an AppImage AppDir
# (`$APPDIR/usr/bin`). Inside an AppImage the UI runs in the foreground and the
# launcher stays alive while the daemon it started owns the D-Bus name, so the
# AppImage stays mounted for as long as the daemon (tray + sync) runs.

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"

IS_APPIMAGE=0
if [ -n "${APPDIR:-}" ] && [ -d "$APPDIR/usr/bin" ]; then
    IS_APPIMAGE=1
fi

# Standard AppDir binary directory, when shipped inside one.
APP_BIN_DIR=""
for cand_dir in \
    "${APPDIR:+$APPDIR/usr/bin}" \
    "$SCRIPT_DIR/usr/bin" \
    "$SCRIPT_DIR" \
    "$SCRIPT_DIR/../usr/bin"
do
    if [ -n "$cand_dir" ] && { [ -x "$cand_dir/gdrive-daemon" ] || [ -x "$cand_dir/gdrive-ui" ]; }; then
        APP_BIN_DIR="$cand_dir"
        break
    fi
done

DAEMON_BIN=""
for cand in \
    "${APP_BIN_DIR:+$APP_BIN_DIR/gdrive-daemon}" \
    "$SCRIPT_DIR/native/gdrive-core/target/release/gdrive-daemon" \
    "$SCRIPT_DIR/native/gdrive-core/target/debug/gdrive-daemon" \
    "${HOME:-/nonexistent}/.local/bin/gdrive-daemon" \
    /usr/bin/gdrive-daemon
do
    if [ -n "$cand" ] && [ -x "$cand" ]; then
        DAEMON_BIN="$cand"
        break
    fi
done

UI_BIN=""
for cand in \
    "${APP_BIN_DIR:+$APP_BIN_DIR/gdrive-ui}" \
    "$SCRIPT_DIR/native/gdrive-ui/target/release/gdrive-ui" \
    "$SCRIPT_DIR/native/gdrive-ui/target/debug/gdrive-ui" \
    "${HOME:-/nonexistent}/.local/bin/gdrive-ui" \
    /usr/bin/gdrive-ui
do
    if [ -n "$cand" ] && [ -x "$cand" ]; then
        UI_BIN="$cand"
        break
    fi
done

daemon_running() {
    busctl --user status com.gdrive.Client > /dev/null 2>&1
}

ui_running() {
    busctl --user status com.gdrive.ClientUI > /dev/null 2>&1
}

DAEMON_PID=""
if [ -x "$DAEMON_BIN" ] && ! daemon_running; then
    if [ "$IS_APPIMAGE" -eq 0 ] && systemctl --user cat gdrive-daemon.service > /dev/null 2>&1; then
        systemctl --user start gdrive-daemon.service > /dev/null 2>&1 || true
    else
        "$DAEMON_BIN" >/dev/null 2>&1 &
        DAEMON_PID=$!
        # Wait for the service name so the UI can connect immediately.
        for _ in $(seq 1 50); do
            daemon_running && break
            sleep 0.1
        done
    fi
fi

stop_started_daemon() {
    if [ -n "$DAEMON_PID" ] && kill -0 "$DAEMON_PID" 2>/dev/null; then
        kill "$DAEMON_PID" 2>/dev/null || true
    fi
}
trap stop_started_daemon INT TERM

wait_for_started_daemon() {
    if [ -n "$DAEMON_PID" ]; then
        wait "$DAEMON_PID" 2>/dev/null || true
    fi
}

if ! ui_running; then
    if [ -x "$UI_BIN" ]; then
        if [ "$IS_APPIMAGE" -eq 1 ]; then
            "$UI_BIN" "$@"
            ui_status=$?
            if [ "$ui_status" -ne 0 ]; then
                stop_started_daemon
            else
                wait_for_started_daemon
            fi
            exit "$ui_status"
        else
            "$UI_BIN" "$@" &
        fi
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
    if [ "$IS_APPIMAGE" -eq 1 ]; then
        wait_for_started_daemon
    fi
fi
