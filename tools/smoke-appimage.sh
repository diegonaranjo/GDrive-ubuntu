#!/bin/bash
#
# smoke-appimage.sh — runtime smoke test for a built GDrive AppImage.
#
# Starts the AppImage inside an isolated Xvfb + D-Bus session with an isolated
# config/home, waits for the daemon (com.gdrive.Client) and the UI
# (com.gdrive.ClientUI) to own their bus names, then stops the whole process
# group.
#
# Requires: xvfb-run (xvfb), dbus-daemon (dbus), busctl (systemd), rclone.
#
# Usage: tools/smoke-appimage.sh [path/to/package.AppImage]
#
set -uo pipefail

REPO_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_DIR" || exit 1

ARCH="$(dpkg --print-architecture)"
case "$ARCH" in
    amd64) APPIMAGE_ARCH="x86_64" ;;
    arm64) APPIMAGE_ARCH="aarch64" ;;
    *) APPIMAGE_ARCH="$(uname -m)" ;;
esac

APPIMAGE="${1:-}"
if [ -z "$APPIMAGE" ]; then
    VERSION="$(grep '^Version:' DEBIAN/control | cut -d' ' -f2)"
    APPIMAGE="build/google-drive-ubuntu-$VERSION-$APPIMAGE_ARCH.AppImage"
fi
if [ ! -f "$APPIMAGE" ]; then
    echo "error: AppImage not found: $APPIMAGE" >&2
    exit 1
fi
APPIMAGE="$(cd "$(dirname "$APPIMAGE")" && pwd)/$(basename "$APPIMAGE")"

for tool in xvfb-run dbus-daemon busctl setsid; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "error: required test tool not found: $tool" >&2
        exit 2
    fi
done
if ! command -v rclone >/dev/null 2>&1; then
    echo "warning: rclone not found; the AppImage requires it at runtime" >&2
fi

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/home" "$WORK/config" "$WORK/runtime"
chmod 700 "$WORK/runtime"

export WORK APPIMAGE
export HOME="$WORK/home"
export XDG_RUNTIME_DIR="$WORK/runtime"
export GDRIVE_CONFIG_DIR="$WORK/config"
# Ubuntu 24.04+ does not ship libfuse2; the runtime's extract-and-run mode
# works everywhere and still exercises the AppImage payload. Set
# GDRIVE_SMOKE_USE_FUSE=1 on a machine with FUSE + libfuse2 to test a real
# mount instead.
if [ "${GDRIVE_SMOKE_USE_FUSE:-0}" = "1" ]; then
    unset APPIMAGE_EXTRACT_AND_RUN
else
    export APPIMAGE_EXTRACT_AND_RUN=1
fi

echo "Running AppImage smoke test: $APPIMAGE"
xvfb-run -a bash -c '
  set -u
  dbus-daemon --session --address="unix:path=$XDG_RUNTIME_DIR/bus" --fork \
      --print-pid > "$WORK/dbus.pid"
  export DBUS_SESSION_BUS_ADDRESS="unix:path=$XDG_RUNTIME_DIR/bus"

  setsid "$APPIMAGE" >"$WORK/appimage.log" 2>&1 &
  app_pid=$!

  daemon_ok=0
  ui_ok=0
  for _ in $(seq 1 200); do
    busctl --user status com.gdrive.Client >/dev/null 2>&1 && daemon_ok=1
    busctl --user status com.gdrive.ClientUI >/dev/null 2>&1 && ui_ok=1
    if [ "$daemon_ok" -eq 1 ] && [ "$ui_ok" -eq 1 ]; then
      break
    fi
    if ! kill -0 "$app_pid" 2>/dev/null; then
      break
    fi
    sleep 0.1
  done

  echo "daemon_owned=$daemon_ok ui_owned=$ui_ok"
  pgrep -a -x gdrive-daemon || true
  pgrep -a -x gdrive-ui || true

  kill -TERM -- "-$app_pid" 2>/dev/null || true
  wait "$app_pid" 2>/dev/null || true
  sleep 0.3
  kill "$(cat "$WORK/dbus.pid")" 2>/dev/null || true

  [ "$daemon_ok" -eq 1 ] && [ "$ui_ok" -eq 1 ]
'
status=$?
if [ "$status" -ne 0 ]; then
    echo "--- AppImage output ---" >&2
    cat "$WORK/appimage.log" >&2 || true
fi
exit "$status"
