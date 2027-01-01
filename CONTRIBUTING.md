# Contributing to GDrive

Thank you for your interest in contributing! GDrive is a Google Drive desktop
client for Ubuntu built in Rust with a native GTK4/libadwaita UI (`gdrive-ui`),
an integrated `ksni` StatusNotifierItem tray inside `gdrive-daemon`, and a
`nautilus-python` extension. This guide helps you set up a development
environment and explains the conventions we follow.

## Code of Conduct

Be kind, be respectful, and assume good intentions. Keep discussions focused
on the project. Harassment, discrimination, or unprofessional behavior is not
tolerated.

## Getting started

### Prerequisites

- Ubuntu 24.04 LTS+ (or any distro shipping GNOME and GTK 4.10+ / libadwaita 1.4+)
- `libgtk-4-dev` and `libadwaita-1-dev` (to compile `native/gdrive-ui`)
- `rclone` ([install](https://rclone.org/install/))
- A stable Rust toolchain with `rustfmt` and `clippy` (see below)

### Clone and install

```bash
git clone https://github.com/diegonaranjo/GDrive-ubuntu.git ~/GDrive
cd ~/GDrive
./setup.sh          # user-scoped install (icons, .desktop, tray service, daemon)
```

`setup.sh` runs **without sudo** and only touches `~/.local`, `~/.config` and a
user-scoped systemd service.

### Rust toolchain

The native core lives in [`native/gdrive-core/`](native/gdrive-core/). It is
pinned to the `stable` channel with the `rustfmt` and `clippy` components via
[`rust-toolchain.toml`](native/gdrive-core/rust-toolchain.toml). Install it with:

```bash
rustup default stable
```

`rustup` will automatically select the pinned toolchain whenever you work
inside `native/gdrive-core/`.

## Project layout

```
native/gdrive-core/      # Rust core: config, sync (rclone bisync), logging, i18n, D-Bus daemon + ksni tray
native/gdrive-ui/        # Rust GTK4/libadwaita desktop window (6 pages)
nautilus-extension/      # Standalone Python Nautilus context-menu extension + tests
launch.sh                # launches daemon + native UI
setup.sh                 # user-scoped install
build-deb.sh             # builds the .deb package
build-appimage.sh       # builds the portable .AppImage
```

### Architecture at a glance

The entire desktop client is written in Rust (`gdrive-daemon` for sync, watcher,
logging, D-Bus service, and `ksni` tray; `gdrive-ui` for the GTK4/libadwaita
window communicating over D-Bus via GIO). `rclone` remains the transfer engine
orchestrated by the daemon.

## Development workflow

### Rust core & UI

```bash
for crate in native/gdrive-core native/gdrive-ui; do
    (cd "$crate" && \
        cargo fmt --all -- --check && \
        cargo clippy --all-targets --all-features --locked -- -D warnings && \
        cargo test --locked && \
        cargo build --release --locked)
done
```

For local UI testing, launch with `bash launch.sh` (it ensures the native daemon
and tray are running and opens `gdrive-ui`).

## Coding conventions

### Rust (Apollo GraphQL best practices)

We follow [Apollo's Rust Best Practices
Handbook](https://github.com/apollographql/rust-best-practices). In brief:

- **Typed errors** via `thiserror` (see `native/gdrive-core/src/error.rs`); no
  `Result<T, String>`.
- **No `unwrap`/`expect` in production code.** `Mutex::lock().unwrap()` is
  tolerated for poisoning recovery (documented).
- **Document all public items** — both crates enforce `#![deny(missing_docs)]` and
  `#![forbid(unsafe_code)]`.
- **Import order** `std` → external → crate (enforced manually; `rustfmt`'s
  unstable import grouping is intentionally not used).
- **Lints** are configured in `Cargo.toml` under `[lints]` and checked by CI.

### Language

Dialogue with the maintainer is in Spanish, but **all committed documentation
(README, CONTRIBUTING, code comments, commit messages) is written in English.**

## Commit messages

Keep commits small, focused and atomic. Use a clear imperative subject line,
optionally with a scope:

```
fix(sync): derive bisync prefix from sync_dir instead of hardcoding it
tests(core): add run_with_callback progress contract
```

`tools/githooks/commit-msg` refuses a subject that already exists in the last 60
commits, so a message copied from an earlier commit cannot silently describe the
wrong change. Amending only the message is fine; an intentional repeat (a revert
or re-land) needs `--no-verify`.

### Commit identity and the guard

A pushed commit is effectively permanent. Rewriting refs on GitHub does not
remove the objects: they keep answering over the API and the tarball endpoint
until the whole repository is deleted, which is the only "undo" and costs the
history. So the project refuses personal or client identities *before* a push.

`setup.sh` calls `tools/install-guard.sh`, which sets
`core.hooksPath = tools/githooks`, and `tools/secret-scan.sh` then runs on every
commit and every push. The installer also pins a noreply identity **for that
clone** when the clone would otherwise inherit a personal one (repo-local only —
it never edits your global config). It refuses:

- a signing identity listed in `.git/git-guard.deny` — untracked, seeded from
  your global `user.email` when that is not a noreply address;
- in the maintainer's clone (`gitguard.strict-identity=true`), any identity that
  is not `<name>@users.noreply.github.com`;
- secret shapes in the diff: private-key headers, `ghp_` / `github_pat_` /
  `AKIA` / `xox*` tokens, non-empty `access_token` / `refresh_token` /
  `client_secret`, `Authorization: Bearer|Basic`, and `user:pass@host` URLs;
- absolute paths that belong to the machine running the check (derived at run
  time from `$HOME` and `$USER`, so the rule never stores anyone's identity);
- file names that must not be tracked: `.env`, `*.pem`, `*.key`, `*.p12`,
  `id_rsa*`, `rclone.conf`, `credentials*`, `.netrc`, keyrings.

A test that needs a credential-shaped string builds it at run time (see
`tools/guard-battery.sh`): a literal fixture would be published with the
repository, and would also trip the scanner on its own test file. After changing
`tools/secret-scan.sh`, run `tools/guard-battery.sh` — 13 cases, each asserting
the exit code it expects, including the ones that must fail.

Give the clone an explicit identity (`./setup.sh` or `tools/install-guard.sh`
does this for you):

```bash
git config user.email "you@users.noreply.github.com"
```

and make every future clone of that path inherit it, which is the part that
actually prevents the mistake from coming back:

```ini
; ~/.gitconfig
[includeIf "gitdir:~/repos/GDrive/"]
  [user]
    email = you@users.noreply.github.com
```

Ordinary contributor identities are not refused, only noted; allow one
explicitly by adding it to `.git/git-guard.local`. `git push --no-verify`
skips the local hooks, but the CI guard still scans the pushed diff — and what
gets through is still yours to explain, because it cannot be taken back.

## Testing

- Rust: `cargo test --locked` in both `native/gdrive-core/` and `native/gdrive-ui/`.
  Add a test for every bug fix and new public API. Name tests descriptively
  (e.g. `run_with_callback_receives_progress`).
- Nautilus extension: `python3 -m unittest discover -s nautilus-extension -v`.

## Continuous Integration

GitHub Actions (`.github/workflows/ci.yml`) runs on every push and pull
request:

- Identity & secret guard: `tools/secret-scan.sh range` over the pushed commits.
- Rust (`gdrive-core` and `gdrive-ui`): `cargo fmt --check`,
  `cargo clippy --all-targets --all-features --locked -- -D warnings`,
  `cargo test --locked`, `cargo build --release --locked`.
- Nautilus extension: syntax compilation and label unit tests.
- Package: builds and verifies the `.deb` via `tools/check-deb.sh`.
- AppImage: builds the portable AppImage on `ubuntu-24.04`, verifies it via
  `tools/check-appimage.sh`, and smoke-tests it under Xvfb + D-Bus via
  `tools/smoke-appimage.sh`.

## Reporting issues

When opening an issue, include:

1. OS and desktop environment (e.g. Ubuntu 24.04, GNOME 46).
2. Steps to reproduce.
3. Expected vs. actual behavior.
4. Any relevant log output from `~/.config/gdrive/debug.log`.

## Pull request checklist

- [ ] `cargo fmt --all -- --check` passes (core + UI)
- [ ] `cargo clippy --all-targets --all-features --locked -- -D warnings` passes (core + UI)
- [ ] `cargo test --locked` passes (core + UI)
- [ ] Nautilus extension tests pass
- [ ] Public API is documented (`#![deny(missing_docs)]`)
- [ ] New behavior is covered by tests
- [ ] Documentation is in English