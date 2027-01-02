# gdrivebld — Blood-language port of gdrive-core

A Blood-language port of **gdrive-core**, the sync engine core of the GDrive
Ubuntu client (v2.1.0). The pure-Rust original lives in the `GDrive` project
(`native/gdrive-core/`); this package ports its headless core: configuration,
logging, rclone subprocess wrappers, multi-pair bisync orchestration, and the
`gdrive-core` CLI contract.

## Modules

| Module | Ports (Rust source) | What it does |
| --- | --- | --- |
| `constants` | `constants.rs` | App id/name/version, remote + dir defaults (`GDRIVE_REMOTE`, cache/bisync dirs) |
| `error` | `error.rs` | Typed `GdriveError` + `error_display`/`error_message` (i18n-aware) |
| `i18n` | `i18n.rs` | EN/ES catalogs, `t`/`t_args`/`t_kv` lookup with fallback |
| `config` | `config.rs` | `settings.json` load/save with per-key defaults (`GDRIVE_CONFIG_DIR` honored) |
| `logging` | `logging.rs` | `debug.log`/`activity.log` with rotation, levels, size caps |
| `rclone_parsers` | pure parsing half of `rclone.rs` | `lsd` output, stats/speed parsing, log classifiers, OAuth callback extractor |
| `rclone` | subprocess wrappers of `rclone.rs` | `rclone_about`/`rclone_is_authorized`/`rclone_user_email`/`rclone_lsd`/`rclone_sign_out` |
| `sync` | `sync.rs` | Multi-pair `rclone bisync` engine with sibling exclusion, pause, wall budget |
| `main` | `main.rs` | The `gdrive-core` CLI: `about`/`storage`, `authorized`, `email`, `version` |

## Intentionally NOT ported

- **GTK4/libadwaita UI** (`gdrive-ui`) — Blood's `ui` package is GPU/Vulkan-based;
  a separate effort, not a port of the GTK4 window.
- **D-Bus daemon + ksni tray** (`daemon.rs`, `tray.rs`) — no Blood equivalents
  wired; the Rust daemon exposes `com.gdrive.Client` over D-Bus and a
  StatusNotifierItem tray.
- **inotify watcher** (`watcher.rs`, `notify` crate) — Blood std has no
  fs-events service.
- **Interactive OAuth sign-in** — the browser-based `rclone authorize` flow.
- **AppImage/.deb packaging** — build/packaging scripts stay with the Rust tree.

The CLI in `main.blood` covers gdrive-core's headless contract exactly.

## Documented Blood adaptations

- **Captured output instead of streaming**: `SyncEvent` lists replace the Rust
  `on_line` callback — `rclone` stdout is captured, not piped live.
- **Wall budget**: a 14400 s budget replaces the Rust 900 s idle-timeout logic.
- **`append_line`** implemented as read + `write_atomic` (no append-mode file API).
- **JSON-with-defaults config loading** via `std.json.Cursor` over the raw file.
- **`u32`/`i32` → `u64`/`i64`**: Blood's integer widths are 64-bit.

## Build / test / run

```bash
blood check          # typecheck
blood test           # 95 tests
blood build          # -> ./gdrivebld
./gdrivebld <about|authorized|email|version>
```

Environment variables: `GDRIVE_CONFIG_DIR` (config dir), `GDRIVE_REMOTE`
(default remote, default `gdrive:`), `HOME`.

## Parity note

Behavior contracts are mirrored from `native/gdrive-core/tests/`
(`core.rs`, `multi_pair.rs`, `runtime_i18n.rs`); the CLI contract from
`native/gdrive-core/src/main.rs`.