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
- **CLI `sync` extension**: the Rust CLI has no `sync` (its daemon owns the
  schedule). This port has no daemon, so `gdrive-core sync` runs `run_all` once
  — same `settings.json`, same rclone config, same logs, updating
  `last_sync`/`last_sync_ok` like the daemon does. Exit 0 only when every pair
  succeeded.

## Build / test / run

```bash
blood check          # typecheck
blood test           # 95 tests
blood build --release --opt 3 -o gdrivebld   # -> ./gdrivebld
./gdrivebld <about|authorized|email|version|sync>
```

Environment variables: `GDRIVE_CONFIG_DIR` (config dir), `GDRIVE_REMOTE`
(default remote, default `gdrive:`), `HOME`.

The built binary can be installed as `~/.local/bin/gdrive-core`; it reads the
same `~/.config/gdrive/settings.json` and rclone config as the Rust app, so no
configuration change is needed.

## Benchmarks

Two harnesses measure the same operations with the same inputs: `bench.blood`
(run with `blood bench --samples 15`) and `bench/rust_bench.rs` (a small
Cargo binary depending on `native/gdrive-core`, run with `--release`).
Medians of 3 runs × 15 samples, on an AMD Ryzen 7 7700 (Linux x86-64,
Blood 0.0.30, rclone v1.74.3). Full methodology, per-run raw medians and
raw outputs live in [`bench/README.md`](bench/README.md) and `bench/results/`:

### CPU microbenchmarks (ns per operation)

| Operation | Rust `gdrive-core` | Blood `gdrivebld` | Blood vs Rust |
| --- | ---: | ---: | ---: |
| `parse_stats` (Transferred: label) | 79.24 | 69.61 | 1.14× faster |
| `parse_stats` (`--stats-one-line`) | 186.73 | 159.0 | 1.17× faster |
| `parse_speed` | 173.54 | 153.5 | 1.13× faster |
| `parse_lsd_output` (20 folders) | 1087.95 | 1517.6 | 1.39× slower |
| classifiers (`Copied`/`ERROR`/`needs --resync`) | 31.35 | 35.46 | 1.13× slower |
| `extract_oauth_url` | 177.92 | 41.80 | 4.26× faster |
| `bisync_prefix_for` | 101.74 | 88.87 | 1.14× faster |
| `normalize_remote_path` | 47.17 | 57.62 | 1.22× slower |
| `sibling_excludes` | 84.75 | 171.2 | 2.02× slower |
| `conflict_resolution` | 1.76 | 0.19 | 9.3× faster |
| `bwlimit_arg` | 90.89 | 150.3 | 1.65× slower |
| `selective_includes` (mirror mode) | 2.34 | 70.37 | 30× slower |

Notes: the two config-taking Blood functions (`bwlimit_arg`,
`selective_includes`) take `Config` by value, so the measured cost includes a
copy of the whole config (~60-70 ns, visible as the gap); the Rust
`SyncEngine` methods borrow `&self`, and `selective_includes` in mirror mode
short-circuits to an empty vector without touching the folder list. All these
operations are in the tens-to-thousands of nanoseconds range while the real
sync spends minutes in `rclone`.

### CLI end-to-end (process spawn included)

| Command | Runs | Rust median | Blood median | Max RSS (Rust / Blood) |
| --- | ---: | ---: | ---: | ---: |
| `version` | 200 | 0.607 ms | 0.472 ms | 2884 KB / 2212 KB |
| `authorized` | 10 | 602.490 ms | 556.568 ms | ~61 MB / ~62 MB (rclone child) |
| `about` | 10 | 552.055 ms | 533.834 ms | ~61 MB / ~62 MB (rclone child) |
| `email` | 10 | 402.064 ms | 335.333 ms | ~62 MB / ~61 MB (rclone child) |

`authorized`/`about`/`email` are dominated by the `rclone` subprocesses (2, 1
and 2 calls respectively); both binaries invoke the same rclone commands, so
the small differences are run-to-run noise (each command saw occasional 9–10 s
network outliers on both sides). `about` JSON is semantically identical
(`json_equal: true`); Blood preserves rclone's key order while Rust's
`serde_json::Value` sorts keys alphabetically.

### Binary size

| Binary | Bytes |
| --- | ---: |
| Rust `gdrive-core` (release, stripped) | 562,040 |
| Blood `gdrivebld` (`--release --opt 3`, `BLOOD_CPU=native`) | 641,440 (+14.1%) |

### Real sync run

One full incremental sync of the real pair (`gdrive:` ↔ `/NAS/googledrive`, ~54k
files, same `settings.json`):

| Engine | Wall | Result |
| --- | ---: | --- |
| Rust daemon (last run before the port) | 517 s (22:49:21 → 22:57:58) | `Sincronización completada`, 0 B transferred |
| Blood `gdrive-core sync` | 491.6 s (23:09:04 → 23:17:16), user 46.8 s, sys 5.7 s | `Sincronización completada`, exit 0, 0 B transferred |

Both runs are dominated by rclone/network I/O and are single samples, so the
delta is not a performance claim: the point is that the Blood run is
functionally identical (same logs, same `last_sync` update, same exit 0).

## Parity note

Behavior contracts are mirrored from `native/gdrive-core/tests/`
(`core.rs`, `multi_pair.rs`, `runtime_i18n.rs`); the CLI contract from
`native/gdrive-core/src/main.rs`.