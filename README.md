# GDrive — Desktop Client for Ubuntu

A native Google Drive desktop client for Ubuntu and other GNOME-based Linux distributions.
Built in **Rust** with a native **GTK4/libadwaita** desktop window (`gdrive-ui`), an integrated **StatusNotifierItem** system tray inside `gdrive-daemon`, and `rclone` for synchronization.

[![CI](https://github.com/diegonaranjo/GDrive-ubuntu/actions/workflows/ci.yml/badge.svg)](https://github.com/diegonaranjo/GDrive-ubuntu/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/License-MIT-yellow.svg)](LICENSE)

---

## Why this exists

Ubuntu has no first-party Google Drive client, and GNOME Online Accounts
dropped Drive file support in 3.58. The usual workaround is `rclone` on the
command line, which is capable but not something a desktop user will configure
by hand, or `rclone bisync`, which is genuinely bidirectional but has a state
directory and a set of flags that are easy to get wrong in ways that silently
lose data.

GDrive wraps that engine in a normal desktop app: a tray icon, a window with
status, account, folders and logs, and a sync engine that applies the flags
correctly by default.

## What you can do with it

This is MIT-licensed on purpose. Use it, fork it, sell a supported build of it,
ship it inside a distro, or rewrite it in another language. There is no
contribution agreement, no CLA, and no requirement to ask first.

The one thing we ask, because it is the reason the project exists: if you fix a
bug or add a feature that makes it better for everyone, a pull request is
welcome, and issues describing what does not work for you are just as valuable.
If you take it in a different direction, that is equally fine — a fork that
serves a community we did not think of is still a win.

Read `CHANGELOG.md` and `AGENTS.md` before contributing: the architecture notes
record *why* the engine is shaped the way it is, including the failure modes
that a naive `rclone bisync` wrapper hits.

## What it does not do

- It is not affiliated with, or sponsored by, Google. You authenticate with your
  own rclone remote, and GDrive never sees or stores your Google credentials.
- Native Google Docs, Sheets and Slides cannot be edited offline and round-tripped
  back in place. `bisync` downloads them in an Office format; treat those as
  exports rather than working copies.
- It does not implement Drive's "on-demand / online-only" storage. The engine is
  `rclone bisync`; a `rclone mount` backend would be a welcome contribution.

---

## Screenshots

| Status | Settings |
|--------|----------|
| ![Status](docs/images/screenshot-status.png) | ![Settings](docs/images/screenshot-settings.png) |

Captured against a synthetic demo tree, not a live account: the app was run with
`GDRIVE_REMOTE` and `HOME` pointed at a temporary sandbox, so the numbers,
folder names and account details in these images are not real.


- **Native Rust GTK4/libadwaita UI (`gdrive-ui`)** with a sidebar and six pages
- **Google Drive visual identity** — official palette, animated status badges with halo, gradient progress bars
- **Integrated native system tray** (`ksni` StatusNotifierItem inside `gdrive-daemon`, zero GTK3/Python overhead)
- **Bidirectional multi-pair synchronization** via `rclone bisync` (primary folder + additional folder pairs with automatic sibling subpath exclusion and `--drive-stop-on-upload-limit`)
- **Selective sync** per remote folder
- **Full configuration** — bandwidth limits, transfer threads, exclusion patterns, proxy, cache, ES/EN i18n
- **Toasts, confirmation dialogs, keyboard shortcuts** (Ctrl+S, Ctrl+R, Ctrl+,, F5)
- **Desktop notifications** when a sync finishes
- **Logging system** with rotation and ZIP export
- **Nautilus extension** with a contextual menu
- **Fully portable** — no hardcoded paths, runs from any user folder

## Requirements

- Ubuntu 24.04 LTS+ (or any distro shipping GNOME and GTK 4.10+ / libadwaita 1.4+)
- `rclone`
- Internet connection

### Runtime Dependencies

```bash
sudo apt install \
    libgtk-4-1 libadwaita-1-0 \
    python3-nautilus gir1.2-nautilus-4.1 \
    rclone
```

### Build Dependencies (when compiling from source)

```bash
sudo apt install libgtk-4-dev libadwaita-1-dev
```

---

## Install

Three install paths are supported, and they own different things. The package is
system-wide because it ships a compiled binary; the systemd **user** units
cannot be package-owned (`~/.config/systemd/user` belongs to the user), so
`setup.sh` stays the only thing that writes them.

| What | `.deb` (system-wide) | `./setup.sh` (per user) | AppImage (portable) |
| ---- | -------------------- | ----------------------- | -------------------- |
| App, daemon, theme | `/usr/bin/gdrive`, `/usr/bin/gdrive-ui`, `/usr/bin/gdrive-daemon`, `/usr/share/gdrive/` | binaries copied to `~/.local/bin/` | `$APPDIR/usr/bin/gdrive-{daemon,ui,launch}`, `$APPDIR/usr/share/gdrive/` |
| Nautilus extension | `/usr/share/nautilus-python/extensions` | `~/.local/share/nautilus-python/extensions` | **not included** |
| systemd user unit | **not installed by the package** | `~/.config/systemd/user/gdrive-daemon.service` | **not included** |
| `rclone` | dependency | dependency | external requirement |

### Option A — the package

```bash
make build                               # compiles daemon + UI and stages the .deb
sudo apt install ./build/google-drive-ubuntu-*.deb   # apt resolves the dependencies
./verify.sh                              # asserts the packaged layout
./setup.sh                               # optional: supervised daemon + tray unit, as your user
```

`make check-deb` (or `tools/check-deb.sh`) builds the package and asserts its
contents: both ELF binaries, entry points, assets, icons, desktop entries,
no placeholder left in `Exec`, and no retired Python/GOA dependencies in `Depends`.

### Option B — from the clone

```bash
# 1. Clone
git clone https://github.com/diegonaranjo/GDrive-ubuntu.git ~/GDrive
cd ~/GDrive

# 2. Build both Rust binaries
( cd native/gdrive-core && cargo build --release --locked )
( cd native/gdrive-ui && cargo build --release --locked )

# 3. Install binaries, icons, .desktop launcher, systemd service, and Nautilus extension
./setup.sh

# 4. Configure rclone (first time only)
rclone config
#   → n (new remote)
#   → name: gdrive
#   → type:  drive
#   → follow the OAuth wizard in the browser

# 5. Launch the app
bash ~/GDrive/launch.sh
```

Optional — start the sync engine and integrated tray icon at login:

```bash
systemctl --user enable --now gdrive-daemon.service
```

`gdrive-daemon.service` supervises the Rust engine and integrated tray
(`Restart=on-failure`), so a crashed sync engine comes back on its own and
`rclone` children stay inside the unit's cgroup. When the unit is installed,
`launch.sh` and `gdrive-ui` start the engine through it instead of spawning an
unsupervised copy of the binary.

Verify the wiring:

```bash
# Unit enabled and wanted by the graphical session (not default.target)
systemctl --user is-enabled gdrive-daemon.service
ls ~/.config/systemd/user/graphical-session.target.wants/ | grep gdrive

# Stops with the session instead of outliving it
systemctl --user show gdrive-daemon.service -p Id -p PartOf

# The engine is really supervised: kill it hard and watch systemd bring it back
systemctl --user kill -s KILL gdrive-daemon.service; sleep 8
systemctl --user show gdrive-daemon.service -p ActiveState -p MainPID -p NRestarts
busctl --user call com.gdrive.Client /com/gdrive/Client com.gdrive.Daemon1 GetStatus
```

Expected: `enabled`, symlink in `graphical-session.target.wants/`,
`PartOf=graphical-session.target`, then `ActiveState=active` with
`NRestarts=1` and a fresh `MainPID` after the kill.

> `setup.sh` runs **without sudo** and only touches your `~/.local`, `~/.config`, and the user-scoped systemd services. No root privileges required.

### Option C — the AppImage

```bash
make appimage          # or: ./build-appimage.sh
./build/google-drive-ubuntu-2.1.0-x86_64.AppImage
```

The AppImage is a portable bundle: it contains `gdrive-daemon`, `gdrive-ui`,
the theme, icons, desktop entry, `launch.sh` and the GTK4/libadwaita runtime
(dependencies deployed by linuxdeploy's GTK plugin). The `AppRun` entry point
starts the daemon and then the UI from `$APPDIR/usr/bin`.

- **`rclone` is still required on the host** (it is an external runtime
dependency, not bundled). Install it and configure the `gdrive:` remote as
usual (`rclone config`).
- The AppImage does **not** include the Nautilus extension or the user systemd
unit generated by `setup.sh`, because neither fits a portable bundle. Use the
`.deb` or `./setup.sh` if you want those integrations.
- `make check-appimage` (or `tools/check-appimage.sh`) builds the AppImage and
asserts the AppDir contents, bundled GTK/libadwaita libraries, the APPDir-aware
launcher, and the absence of Nautilus/systemd/rclone. `make smoke-appimage`
(or `tools/smoke-appimage.sh`) starts it under Xvfb + D-Bus and asserts that
both `com.gdrive.Client` (daemon) and `com.gdrive.ClientUI` (UI) own their bus
names.
- The build is reproducible on Ubuntu 24.04 LTS (the minimum supported release,
which is also the CI runner); linuxdeploy and appimagetool are pinned in
`build-appimage.sh` and cached under `build/appimage-tools/`.

---

## Configuration

Everything is stored in `~/.config/gdrive/settings.json`. The app populates defaults automatically.

| Option                  | Default         | Description                                           |
| ----------------------- | --------------- | ----------------------------------------------------- |
| `sync_dir`              | `~/GoogleDrive` | Local sync folder                                     |
| `sync_interval`         | `manual`        | Frequency (`manual`, `5min`, `15min`, `30min`, `1hr`) |
| `bandwidth_limit`       | `""`            | rclone limit (`1M`, `500k`, …)                        |
| `notifications_enabled` | `true`          | Desktop notifications                                 |
| `logging_enabled`       | `true`          | Persist logs                                          |

The sync folder and the rclone remote can be changed from the UI (the **Sync** page). The default remote is `gdrive:` (override it with the `GDRIVE_REMOTE` environment variable).

---

## Usage

### Main window (six pages)

| Page         | Purpose                                              |
| ------------ | ---------------------------------------------------- |
| **Status**   | Current state, sync now, pause (with animated badge) |
| **Account**  | Email, storage usage, account management             |
| **Sync**     | Folder, mode, interval, bandwidth, threads           |
| **Folders**  | Pick which remote folders to sync                    |
| **Settings** | General, network, cache, encryption, logs, About     |
| **Activity** | Activity log with search                             |

### Keyboard shortcuts

| Shortcut | Action          |
| -------- | --------------- |
| `Ctrl+S` | Sync now        |
| `Ctrl+R` | Pause / Resume  |
| `Ctrl+,` | Go to Settings  |
| `F5`     | Refresh account |
| `Ctrl+Q` | Quit            |

### Tray icon

Click the Google Drive icon in the system tray to open the iconified menu: sync, pause, open local folder, open in browser, manage account.

---

## Useful commands

```bash
# Run the native UI directly
./native/gdrive-ui/target/release/gdrive-ui

# Restart the sync engine and integrated tray
systemctl --user restart gdrive-daemon.service

# Tail the logs
tail -f ~/.config/gdrive/debug.log

# Manual sync from the terminal (same policy as the app: newest file wins)
rclone bisync gdrive:/ ~/GoogleDrive --conflict-resolve newer --resilient

# First baseline only, when you accept local and remote becoming identical
rclone bisync gdrive:/ ~/GoogleDrive --resync --resync-mode newer
```

> Plain `--resync` means `--resync-mode path1`, i.e. **the remote wins** and
> newer local files are replaced. Keep `--resync-mode newer` with it, or leave
> the flag out and let `bisync` resolve by mtime.

---

## Troubleshooting

### The tray icon does not appear

```bash
systemctl --user status gdrive-daemon.service
systemctl --user restart gdrive-daemon.service
```

### The app opens a dialog asking to configure rclone

This means rclone does not have the `gdrive:` remote yet. Run:

```bash
rclone config
```

and create a remote named `gdrive` (type `drive`).

### rclone authentication errors

```bash
rclone config delete gdrive
rclone config
```

### Nautilus does not show the extension

```bash
nautilus -q  # Restart Nautilus
```

### The app does not start

Verify GTK4 and libadwaita libraries are installed and check the binary link table:

```bash
ldd ~/.local/bin/gdrive-ui | grep "not found" || echo "OK"
```

---

## Performance & Transfer Speeds

Sustained transfer speeds to Google Drive depend entirely on Google API rate limits and connection overheads rather than this client application.

### Why Google Chrome / Drive Web Uploader feels faster
If you upload files through Google Chrome or the Google Drive website, you might notice higher transfer speeds compared to this app (or any `rclone`-based utility). This happens due to technical constraints:
- **HTTP/3 (QUIC) & Internal APIs**: Google's official web client uses proprietary multiplexed HTTP/3 APIs optimized specifically for Google's infrastructure.
- **Developer API Quotas**: Third-party tools like `rclone` connect using the public **Google Drive API v3**, which is subject to strict query-per-second (QPS) throttling (typically capped at 10–20 queries per second for the default global client credentials).
- **Metadata Indexing Overhead**: To keep your files safe from collisions and accidental deletions, `rclone bisync` computes hash signatures and compares local vs. remote metadata before syncing. Chrome just pushes the data without checking for bidirectional sync conflicts.

### How to maximize your sync speed
If you want to significantly increase the transfer and listing speeds in this client, you can:

1. **Configure your own Google Client ID & Client Secret (Highly Recommended)**:
   By default, `rclone` uses shared credentials, which share the global API pool with other users. Creating your own client ID gives you a dedicated API bandwidth channel.
   - Go to the [Google Cloud Console](https://console.cloud.google.com/).
   - Create a project, enable the **Google Drive API**, and create an **OAuth Client ID** (Desktop Application).
   - Run `rclone config` in your terminal, edit your `gdrive` remote, and insert your custom Client ID and Secret.
2. **Increase Transfer Threads**:
   By default, the application is configured to use **8 concurrent transfer threads** (configurable in the *Sync* page). For connection speeds above 100 Mbps, this helps saturate the link when syncing many small files (like PDFs or text documents), offsetting the per-file latency.
3. **Be Patient with the First Baseline**:
   The first sync ever performed is always the slowest because the entire remote and local file catalogs must be listed, hashed, and indexed. Once the initial database is built, subsequent automatic syncs are nearly instant (taking only seconds) as they only verify the delta changes.

---

## Project structure

```
GDrive/
├── launch.sh                # Launcher (daemon + native GTK4 UI)
├── setup.sh                 # User install (binaries, icons, .desktop, systemd, Nautilus)
├── install.sh               # Retired root installer (kept in the tree, not shipped in the .deb)
├── build-deb.sh             # Builds the .deb: gdrive-daemon, gdrive-ui, icons, desktop entries
├── build-appimage.sh       # Builds the portable .AppImage (AppDir + linuxdeploy GTK plugin + appimagetool)
├── appimage/AppRun          # AppImage entry point: daemon + UI from $APPDIR/usr/bin
├── tools/check-deb.sh       # Asserts the built .deb actually contains runnable ELF binaries
├── tools/check-appimage.sh  # Asserts the built .AppImage layout and bundled runtime
├── DEBIAN/                  # control, postinst, postrm
├── verify.sh                # Verifies the installation (packaged or per-user)
├── Makefile                 # Commands: build, check-deb, appimage, check-appimage, install, verify, uninstall
├── native/
│   ├── gdrive-core/         # Rust core + daemon + integrated ksni tray (gdrive-daemon)
│   └── gdrive-ui/           # Native Rust GTK4/libadwaita window (gdrive-ui / gdrive)
├── .github/workflows/ci.yml # CI: guard + Rust core + Rust UI + Nautilus + .deb + AppImage
├── theme/theme.css          # CSS with Google identity (animations, gradients)
├── icons/                   # google-drive.svg + Lucide symbolic theme
├── desktop-files/           # .desktop templates
└── nautilus-extension/      # Python extension for Nautilus + unit tests
```

---

## Versioning

- **Version**: 2.1.0
- **Compatibility**: Ubuntu 24.04 LTS+
- **License**: see the [LICENSE](LICENSE) file

---

## Architecture

The entire client is native **Rust**:

- **`native/gdrive-core/` (`gdrive-daemon`)** — owns sync (`rclone bisync` with multi-pair support, automatic sibling subpath exclusion, and `--drive-stop-on-upload-limit`), `inotify` watcher, config, rotating logs, ES/EN i18n, the D-Bus service (`com.gdrive.Client`), and the integrated `ksni` StatusNotifierItem tray icon.
- **`native/gdrive-ui/` (`gdrive-ui` / `gdrive`)** — native GTK4/libadwaita six-page window talking to `gdrive-daemon` over D-Bus via GIO.
- **`nautilus-extension/`** — standalone `nautilus-python` contextual menu extension.

See [`native/gdrive-core/README.md`](native/gdrive-core/README.md) for the daemon API, the D-Bus interfaces and signals.

---

## Development

### Native core & daemon (Rust)

```bash
cd native/gdrive-core
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

### Native GTK4 UI (Rust)

```bash
cd native/gdrive-ui
cargo fmt --all -- --check
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --locked
cargo build --release --locked
```

Both crates follow [Apollo's Rust best practices](https://github.com/apollographql/rust-best-practices):
`thiserror` for typed errors, `#![deny(missing_docs)]`, `#![forbid(unsafe_code)]`, and Clippy lints configured in `Cargo.toml`.

### CI

GitHub Actions (`.github/workflows/ci.yml`) runs on every push and PR: an
identity & secret guard over the pushed commits (`tools/secret-scan.sh`), Rust
`fmt` + `clippy -D warnings` + tests + release build for both `gdrive-core` and
`gdrive-ui`, Nautilus extension tests, `.deb` package verification, and
AppImage build + content verification.

### Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full development setup, coding
conventions, commit-message style and pull-request checklist.

Community standards live in [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md), and
security reports follow [SECURITY.md](SECURITY.md) rather than the issue
tracker.

---

## License

MIT, see [LICENSE](LICENSE). Copyright (c) 2026 diegonaranjo. It says what it
means: use it, change it, distribute it, keep the notice.
