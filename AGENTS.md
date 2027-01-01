# AGENTS.md — Technical Guide for Contributors and AI Agents

Reference for anyone working on this codebase: architecture, conventions,
and operational notes. See also [CONTRIBUTING.md](CONTRIBUTING.md) for the
development workflow and contribution process.

---

## Project

**GDrive** — a Google Drive desktop client for Ubuntu. Pure-Rust GTK4/libadwaita
window (`gdrive-ui`) + Rust sync engine with integrated `ksni` StatusNotifierItem
tray (`gdrive-daemon`) + `rclone` synchronization.

- **App ID**: `com.gdrive.Client` (daemon) / `com.gdrive.ClientUI` (window)
- **Config**: `~/.config/gdrive/settings.json`
- **Sync target** (default): `~/GoogleDrive`

---

## Architecture

```
launch.sh              # launches gdrive-daemon + gdrive-ui
install.sh             # retired root installer (kept in tree, not packaged)
build-deb.sh           # builds the .deb: gdrive-daemon, gdrive-ui, icons, desktop entries
build-appimage.sh     # builds the portable .AppImage (AppDir + linuxdeploy GTK plugin + appimagetool)
appimage/AppRun         # AppImage entry point: daemon + UI from $APPDIR/usr/bin
tools/check-deb.sh     # asserts the built .deb contains runnable Rust ELF binaries
tools/check-appimage.sh # asserts the built .AppImage layout and bundled runtime
tools/smoke-appimage.sh # runs the AppImage under Xvfb + D-Bus and asserts daemon + UI
verify.sh              # verifies the installation (packaged or per-user)
Makefile               # build / check-deb / appimage / check-appimage / smoke-appimage / install / verify / uninstall targets
native/gdrive-core/    # native Rust core: config, sync (rclone bisync multi-pair), logging, i18n, D-Bus daemon + ksni tray
native/gdrive-ui/      # native Rust GTK4/libadwaita window (6 pages, GIO D-Bus client)
DEBIAN/                # control (version 2.0.0 + arch placeholder), postinst, postrm
nautilus-extension/    # standalone Python Nautilus extension (context menu) + unit tests
icons/                 # google-drive.svg + Lucide theme
desktop-files/         # .desktop launchers (`@GDRIVE_LAUNCHER@` resolved by build-deb.sh)
```

### Install paths

Two supported paths, with different owners. Do not mix them in one machine
without knowing which file wins:

| What | `.deb` (system-wide) | `./setup.sh` (per user) |
| ---- | -------------------- | ----------------------- |
| Theme & icons | `/usr/share/gdrive/`, `/usr/share/icons/hicolor/` | `~/.local/share/icons/hicolor/` |
| Entry points | `/usr/bin/gdrive`, `/usr/bin/gdrive-ui`, `/usr/bin/gdrive-daemon` | `~/.local/bin/gdrive`, `~/.local/bin/gdrive-ui`, `~/.local/bin/gdrive-daemon` |
| Nautilus extension | `/usr/share/nautilus-python/extensions/` | `~/.local/share/nautilus-python/extensions/` |
| systemd user unit | **never** (a postinst runs as root and cannot write `~/.config/systemd/user` for the real user) | `~/.config/systemd/user/gdrive-daemon.service` |

- `DEBIAN/control` carries `Architecture: any` as a placeholder; `build-deb.sh`
  substitutes `dpkg --print-architecture`.
- `Depends` lists native GTK4/libadwaita runtime libs (`libgtk-4-1`,
  `libadwaita-1-0`), `rclone`, and `python3-nautilus` for the Nautilus
  extension. Legacy Python UI/tray packages (`python3-gi`,
  `gir1.2-ayatanaappindicator3-0.1`, `gnome-online-accounts`) were removed.
- `tools/check-deb.sh` asserts the `.deb` contains both ELF binaries, resolved
  desktop entries, zero placeholders, zero retired dependencies, and zero
  legacy Python UI files.
- `install.sh` is the retired root installer. It stays in the tree but is not
  shipped in the package, and `make install` installs the `.deb`.
- **AppImage** (`build-appimage.sh`, `appimage/AppRun`, `tools/check-appimage.sh`):
  portable bundle built with linuxdeploy + its GTK plugin + appimagetool. It
  stages both Rust binaries, the theme, icons, desktop entry and `launch.sh`
  as `usr/bin/gdrive-launch`; `AppRun` invokes the launcher, which resolves
  `$APPDIR/usr/bin/gdrive-daemon` and `$APPDIR/usr/bin/gdrive-ui`, starts the
  daemon first, then the UI, and stays alive while the daemon it started runs
  (so the AppImage stays mounted for the tray and sync). GTK4/libadwaita are
  bundled; `rclone` remains an external runtime requirement. The Nautilus
  extension and the `setup.sh` systemd user unit are intentionally excluded.
  Minimum supported release is Ubuntu 24.04 LTS (the build also runs in CI on
  `ubuntu-24.04`). The native UI resolves theme/icons from the AppDir layout
  (`usr/share/gdrive/theme/theme.css`, `usr/share/gdrive/icons`); the tray
  looks for `usr/share/gdrive/icons` relative to `usr/bin` as well as the
  installed `/usr/share/gdrive/icons`.

### Architecture decisions

- **Integrated tray in `gdrive-daemon`**: `ksni` speaks `StatusNotifierItem`
  directly over D-Bus (`org.kde.StatusNotifierWatcher`) without GTK3 or Python,
  eliminating the separate `gdrive-tray.service` process (~55 MB RSS saved).
- **Single supervised service**: `gdrive-daemon.service` supervises the engine
  and tray (`Restart=on-failure`, `PartOf=graphical-session.target`).
- **Multi-pair bisync & sibling exclusion**: `Config.sync_pairs` allows
  additional bidirectional `(local_path, remote_path)` pairs alongside `sync_dir`.
  `SyncEngine` automatically adds `--exclude /<subpath>/**` to parent pairs and
  passes `--drive-stop-on-upload-limit` so Google Drive's 750 GB/day upload
  limit stops cleanly without breaking independent pairs.
- **Logging**: `log_write()` with rotation, levels (error/info/debug/trace),
  export to zip. Stamps use local time (`chrono::Local`). Both `debug.log` and
  `activity.log` rotate at `log_max_size_mb`, and activity entries flatten to
  one 400-char line.
- **Config dir override**: `GDRIVE_CONFIG_DIR` is honored by both `gdrive-core`
  and `gdrive-ui`, so UI, daemon, and tests can run against isolated state.
- **Native Rust UI (`gdrive-ui`)**: talks to `gdrive-daemon` over D-Bus
  (`com.gdrive.Client`, path `/com/gdrive/Client`). Closing the window exits the
  GTK4 process to free UI RAM while `gdrive-daemon` keeps syncing and running
  the tray.

---

## Rules

### Rust (`native/gdrive-core/` and `native/gdrive-ui/`)

Apply the [Apollo GraphQL Rust Best
Practices](https://github.com/apollographql/rust-best-practices):

1. **Typed errors** with `thiserror`; never `Result<T, String>`.
2. **No `unwrap`/`expect` in production code.** `Mutex::lock().unwrap()` is
   tolerated for poisoning recovery (documented rationale).
3. **Document every public item** (`#![deny(missing_docs)]`, `#![forbid(unsafe_code)]`;
   `daemon` allows `missing_docs` for zbus's `#[interface]` macro).
4. **Import order** `std` → external → crate (enforced manually; rustfmt's
   unstable import grouping is intentionally not used).
5. **Lints** in `Cargo.toml` `[lints]`; CI runs
   `cargo clippy --all-targets --all-features --locked -- -D warnings`.

---

## Icons

We use **Lucide** symbolic SVG icons, installed to
`~/.local/share/icons/hicolor/scalable/`.

### Sidebar icons

| Page           | Icon               |
|----------------|--------------------|
| Status         | `info-symbolic`    |
| Account        | `user-symbolic`    |
| Synchronization| `refresh-symbolic` |
| Folders        | `folder-symbolic`  |
| Settings       | `settings-symbolic`|
| Activity       | `clock-pause-symbolic` |

### Status icons (main page)

Custom SVGs using Google Drive colors:

| State      | Icon                            |
|------------|---------------------------------|
| Idle/Ready | `gdrive-status-symbolic` (green + check) |
| Syncing    | `gdrive-syncing-symbolic` (blue + arrows) |
| Paused     | `gdrive-paused-symbolic` (yellow + pause) |
| Error      | `gdrive-error-symbolic` (red + X) |

### Action icons

| Use           | Icon                   |
|---------------|------------------------|
| Log files     | `file-text-symbolic`   |
| Open folder   | `folder-open-symbolic` |
| Web browser   | `globe-symbolic`       |
| Documentation | `help-circle-symbolic` |
| Errors        | `alert-circle-symbolic`|

### Adding an icon

1. Verify it exists:
   `python3 -c "import gi; gi.require_version('Gtk','4.0'); from gi.repository import Gtk,Gdk; t=Gtk.IconTheme.get_for_display(Gdk.Display.get_default()); print(t.has_icon('<name>-symbolic'))"`
2. If missing, download from
   `https://raw.githubusercontent.com/lucide-icons/lucide/main/icons/<NAME>.svg`
3. Copy to `~/.local/share/icons/hicolor/scalable/<CONTEXT>/`
4. Run `gtk-update-icon-cache -f -t ~/.local/share/icons/hicolor`
5. **Do not use the `ui/` folder** — GTK4 does not search there for symbolic
   icons.

---

## App pages (`native/gdrive-ui/src/`)

1. **Status** (`status.rs`) — sync status, last sync, files synced, errors, speed, sync/pause buttons
2. **Account** (`account.rs`) — email, storage bar (`rclone about`)
3. **Synchronization** (`sync_settings.rs`) — primary folder, additional bidirectional pairs, mode, interval, bandwidth, threads
4. **Folders** (`selective.rs`) — selective sync via `rclone lsd`
5. **Settings** (`settings.rs`) — general, language, network, cache, encryption, logs, about
6. **Activity** (`activity.rs`) — activity log (128 KB tail reader)

### Sidebar

- Horizontal box with sidebar (170px, `hexpand=False`) + separator + content
- `SidebarButton` widgets (`widgets.rs`) with the `.sidebar-item` CSS class and `.status-dot`
- Direct navigation via `content_box`

---

## Configuration (`~/.config/gdrive/settings.json`)

~30 options; see `defaults()` in `native/gdrive-ui/src/config.rs` and `Config::default()` in `native/gdrive-core/src/config.rs`. Key options:

- `sync_dir`: primary local sync folder (default `~/GoogleDrive`)
- `sync_pairs`: array of `{ local_path, remote_path, enabled }` extra pairs
- `sync_interval`: `manual`, `5min`, `15min`, `30min`, `1hr`
- `sync_mode`: `mirror`, `selective`
- `paused`: boolean
- `bandwidth_limit`: empty string = no limit
- `logging_enabled`, `log_level`, `log_rotate`, `log_max_size_mb`, `log_max_files`

---

## systemd service

```bash
# Sync engine + integrated SNI tray (Rust daemon)
systemctl --user status gdrive-daemon.service
systemctl --user restart gdrive-daemon.service
systemctl --user enable gdrive-daemon.service
```

`setup.sh` generates `gdrive-daemon.service` under `~/.config/systemd/user/`
(and retires any legacy `gdrive-tray.service`). `gdrive-daemon.service`
supervises the engine and integrated tray (`Restart=on-failure`,
`PartOf=graphical-session.target`), so `rclone` children stay in the unit's
cgroup and a crash restarts cleanly. When the unit exists, `launch.sh` and
`gdrive-ui` start the engine through systemd instead of spawning an unsupervised
copy; a duplicate copy exits **0** cleanly when another owner already holds
`com.gdrive.Client`.

### Verifying the service

```bash
systemctl --user is-enabled gdrive-daemon.service
ls ~/.config/systemd/user/graphical-session.target.wants/ | grep gdrive
ls ~/.config/systemd/user/default.target.wants/ | grep gdrive   # must print nothing
systemctl --user show gdrive-daemon.service -p Id -p PartOf
systemctl --user kill -s KILL gdrive-daemon.service; sleep 8
systemctl --user show gdrive-daemon.service -p ActiveState -p MainPID -p NRestarts
```

Both units belong to `graphical-session.target` (`WantedBy`) and are stopped
with it (`PartOf`). A tray unit wanted by `default.target` and missing `PartOf`
survives session teardown until the display connection dies under it; GTK then
exits 1, and `Restart=on-failure` relaunches a copy that dies again within a
few hundred milliseconds (`journalctl --user | grep gdrive-tray` shows the
`status=1/FAILURE` pair). After a real logout, the check is:

```bash
journalctl --user -b -1 -u gdrive-tray.service | tail -5
```

Expect `Stopping…` → `Deactivated`/`Succeeded`, not `Main process exited …
status=1/FAILURE` followed by a restart.

To measure `PartOf` without ending your own session (stopping
`graphical-session.target` takes the desktop down with it), use a scratch
target and two dummy units — one with `PartOf=`, one without — and stop the
target. Measured here: the `PartOf` unit ends `inactive/dead Result=success
NRestarts=0`, the one without it stays `active/running`. Delete the probe units
and `systemctl --user daemon-reload` afterwards.

---

## Publication guard

Pushed commits cannot be taken back: after a ref rewrite GitHub still serves
the old objects by SHA (commit API and tarball) until the repository itself is
deleted. This project therefore blocks identities and secrets locally, before
the push.

- `tools/secret-scan.sh` is the single implementation, run as `staged` by
  `tools/githooks/pre-commit`, as `range <A..B>` by `tools/githooks/pre-push`
  and by the CI `guard` job. `tools/install-guard.sh` (called by `setup.sh`)
  sets `core.hooksPath`, adds `git-guard.*` to `.git/info/exclude`, refuses the
  machine's global identity in this clone and pins a noreply `user.email`
  repo-locally when the clone would inherit a personal one. It never edits the
  global git config.
- `tools/githooks/commit-msg` refuses a subject line that already exists in the
  last 60 commits, because a heredoc message pasted from an earlier commit
  silently describes the wrong change (this happened twice in one session). A
  message-only amend is allowed, detected by comparing the staged tree with
  HEAD's tree.
- Identity policy is asymmetric on purpose so contributors are not blocked:
  `.git/git-guard.deny` (untracked, seeded from the machine's global
  `user.email`) refuses that address; `git config gitguard.strict-identity true`
  (set by `setup.sh` when the clone already signs noreply) requires
  `@users.noreply.github.com` for every commit; anything else only prints a note.
  `.git/git-guard.local` allows additional addresses.
- Content rules are derived at run time (`$HOME`, `$USER`, `id -un`) and the
  patterns are generic, so the guard never writes a personal identifier into
  the repository. After any change to the scanner run `tools/guard-battery.sh`:
  13 cases, each declaring its expected exit code, including the ones that must
  fail. Two real regressions it catches, both introduced while writing this:
  `scan_stream` on the right of a pipeline (subshell, so findings printed while
  the script exited 0) and a dedupe `continue` that silently dropped
  `/media/<user>` from the list. Detection without a failing exit code is
  worthless, and a green-only instrument proves nothing.

## Known issues

- **Nautilus crash from dual-loading libpython3.14**: having a custom Python in
  `/usr/local/lib/` together with the system one in `/usr/lib/` causes
  `free(): invalid pointer`. Fix: move the custom libs.
- **GNOME Online Accounts has no Google Drive**: on Ubuntu 24.04+, GOA 3.58
  dropped file support. Use rclone.
- **`rclone authorize` does not auto-update the config**: the token must be
  copied manually into `~/.config/rclone/rclone.conf`.

---

## Useful commands

```bash
# Run the native UI
./native/gdrive-ui/target/release/gdrive-ui

# Build the package and assert its contents
make build && make check-deb        # or: tools/check-deb.sh build/*.deb

# Build and check the portable AppImage
make appimage && make check-appimage  # or: tools/check-appimage.sh build/*.AppImage
make smoke-appimage                 # or: tools/smoke-appimage.sh build/*.AppImage (needs Xvfb + D-Bus + rclone)

# Verify the installation (packaged .deb or the per-user setup.sh one)
./verify.sh

# Restart the sync engine & integrated tray
systemctl --user restart gdrive-daemon.service

# Watch logs
tail -f ~/.config/gdrive/debug.log

# Manual sync (newest file wins; plain --resync would let the remote win)
rclone bisync gdrive:/ ~/GoogleDrive --conflict-resolve newer --resilient
```