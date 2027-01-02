# Benchmark details — Rust `gdrive-core` vs Blood `gdrivebld`

This directory holds the two harnesses, the raw outputs and the methodology
used to compare the Rust original (`/media/diego/E/proyectos/GDrive/native/gdrive-core`,
v2.1.0) with the Blood port (`GDrive-bld`, v2.1.0).

## Environment

| Item | Value |
| --- | --- |
| Machine | `diegosn79pc` (`uname -a`: `Linux diegosn79pc 7.0.0-56-generic #56-Ubuntu SMP PREEMPT_DYNAMIC Mon Dec 7 15:38:14 UTC 2026 x86_64 GNU/Linux`) |
| CPU | AMD Ryzen 7 7700 8-Core Processor, 16 logical CPUs visible, max 5.39 GHz, scaling factor 85%, flags include `avx2 avx512f bmi1 bmi2 fma popcnt sse4_2` |
| Blood compiler | `blood 0.0.30 (#b47e811c, store vintage #0a10e4f8)` |
| Blood build flags | `BLOOD_CPU=native blood build --release --opt 3 -o gdrivebld` |
| Rust toolchain | `rustc 1.93.1 (01f6ddf75 2026-02-11)`, `cargo 1.93.1` |
| Rust build | `cargo build --release --locked` in `native/gdrive-core` (release profile: `opt-level = 2`, `strip = true`) |
| rclone | `rclone v1.74.3` |
| Date of runs | 2027-01-01, local time zone `-03` |

Nota: los benchmarks Blood y Rust se corrieron **secuencialmente** (la primera
corrida paralela se descartó: la contención entre ambos procesos contaminaba
las medianas). Los logs crudos de las tres corridas válidas de cada lado están
en `bench/results/`.

## 1. CPU microbenchmarks (ns per operation)

### What is measured

Each operation is the same one in both languages, with the same input string
and the same 20-folder `rclone lsd` fixture (`LSD_FIXTURE`, shared verbatim
between `bench.blood` and `bench/rust_bench.rs`):

| Benchmark | Core function | Input |
| --- | --- | --- |
| `bench_parse_stats_label` | `parse_stats` | `2026-07-06 12:00:01 INFO : Transferred: 123 / 456, 25%` |
| `bench_parse_stats_one_line` | `parse_stats` | `2026-09-30 22:05:21 INFO  :   512 MiB / 2 GiB, 25%, 12.3 MiB/s, ETA 10s` |
| `bench_parse_speed` | `parse_speed` | same one-line stats string |
| `bench_parse_lsd_output` | `parse_lsd_output` | 20 folder lines (names with spaces, e.g. `Google AI Studio`) |
| `bench_classifiers` | `is_file_action_line` + `is_error_line` + `needs_resync` | one representative line each |
| `bench_extract_oauth_url` | `extract_oauth_url` | `2026-12-08 12:00:00 NOTICE: Please go to http://127.0.0.1:53682/auth?state=abc123xyz` |
| `bench_bisync_prefix` | `bisync_prefix_for` | `("gdrive:", "/NAS/googledrive")` |
| `bench_normalize_remote_path` | `normalize_remote_path` | `("gdrive:", "Photos/2024")` |
| `bench_sibling_excludes` | `sibling_excludes` | `"gdrive:"` with `["gdrive:", "gdrive:Photos", "gdrive:Music"]` |
| `bench_conflict_resolution` | `conflict_resolution` | `"newer"` |
| `bench_bwlimit_arg` | `bwlimit_arg` | config with `bandwidth_limit="1M"`, `upload_limit="500k"` (strictest = `500k`) |
| `bench_selective_includes` | `selective_includes` | config with `sync_mode="mirror"`, folders `["Digitar","Musica","Imagenes"]` (mirror short-circuits) |

### Methodology

- **Blood**: `bench.blood` defines one `pub fn bench_*(mut b: std.perf.Bencher) -> u64`
  per operation. `blood bench --samples 15` runs each with Blood's own
  auto-calibrated iteration count, warmup and measurement, and prints median
  ns/iter and p95 ns/iter per benchmark plus peak RSS (2.1 MiB for the whole
  bench process). The command was executed **3 times**; each full run took
  2.51–2.59 s (wall time of the whole `blood bench --samples 15` invocation,
  measured by the shell wrapper whose line `blood_run_N wall=...` is appended at
  the end of the raw files in `bench/results/`).
- **Rust**: `bench/rust_bench.rs` links against `native/gdrive-core` and runs
  the equivalent public functions. Invoked as
  `/tmp/gdrive-rs-bench-target/release/gdrive-rs-bench 15 200000`: 15 samples ×
  200,000 iterations per sample (50,000 for `parse_lsd_output`, `bwlimit_arg`
  and `selective_includes`), a warmup pass of `min(iterations, 20_000)` calls,
  and `std::time::Instant` around each sample; it prints median and p95 ns/iter.
  Executed **3 times**.
- **Aggregation**: per benchmark, the value reported in the summary is the
  median of the 3 run medians. Every per-run median is in the raw files and in
  the tables below.
- `blood bench` runs with `-O3` (its own output footer says `bench: 12
  benchmarks (-O3)`).

### Blood per-run medians (raw: `bench/results/blood_microbench_run{1,2,3}.txt`)

| benchmark | run 1 ns | run 2 ns | run 3 ns | median of run medians |
|---|---:|---:|---:|---:|
| `bench_parse_stats_label` | 69.61 | 71.24 | 69.15 | 69.61 |
| `bench_parse_stats_one_line` | 160.70 | 156.20 | 159.00 | 159.00 |
| `bench_parse_speed` | 154.70 | 151.70 | 153.50 | 153.50 |
| `bench_parse_lsd_output` | 1487.20 | 1522.40 | 1517.60 | 1517.60 |
| `bench_classifiers` | 35.90 | 35.36 | 35.46 | 35.46 |
| `bench_extract_oauth_url` | 41.68 | 41.80 | 41.85 | 41.80 |
| `bench_bisync_prefix` | 96.57 | 88.84 | 88.87 | 88.87 |
| `bench_normalize_remote_path` | 56.23 | 63.47 | 57.62 | 57.62 |
| `bench_sibling_excludes` | 163.60 | 173.10 | 171.20 | 171.20 |
| `bench_conflict_resolution` | 0.19 | 0.19 | 0.19 | 0.19 |
| `bench_bwlimit_arg` | 148.90 | 150.30 | 153.60 | 150.30 |
| `bench_selective_includes` | 72.81 | 69.98 | 70.37 | 70.37 |

### Rust per-run medians (raw: `bench/results/rust_microbench_run{1,2,3}.txt`)

| benchmark | run 1 ns | run 2 ns | run 3 ns | median of run medians |
|---|---:|---:|---:|---:|
| `bench_parse_stats_label` | 79.25 | 79.24 | 78.81 | 79.24 |
| `bench_parse_stats_one_line` | 186.73 | 164.49 | 188.46 | 186.73 |
| `bench_parse_speed` | 173.54 | 149.92 | 175.03 | 173.54 |
| `bench_parse_lsd_output` | 1097.41 | 1085.45 | 1087.95 | 1087.95 |
| `bench_classifiers` | 31.43 | 31.15 | 31.35 | 31.35 |
| `bench_extract_oauth_url` | 177.92 | 177.64 | 178.43 | 177.92 |
| `bench_bisync_prefix` | 101.30 | 101.74 | 101.96 | 101.74 |
| `bench_normalize_remote_path` | 47.17 | 47.04 | 47.25 | 47.17 |
| `bench_sibling_excludes` | 83.30 | 84.75 | 85.17 | 84.75 |
| `bench_conflict_resolution` | 1.76 | 1.76 | 1.76 | 1.76 |
| `bench_bwlimit_arg` | 90.89 | 90.75 | 91.36 | 90.89 |
| `bench_selective_includes` | 2.34 | 2.32 | 2.34 | 2.34 |

### Summary

| benchmark | Rust median ns | Blood median ns | Rust/Blood | Blood vs Rust |
|---|---:|---:|---:|---|
| `bench_parse_stats_label` | 79.24 | 69.61 | 1.14x | Blood 1.14x faster |
| `bench_parse_stats_one_line` | 186.73 | 159.00 | 1.17x | Blood 1.17x faster |
| `bench_parse_speed` | 173.54 | 153.50 | 1.13x | Blood 1.13x faster |
| `bench_parse_lsd_output` | 1087.95 | 1517.60 | 0.72x | Blood 1.39x slower |
| `bench_classifiers` | 31.35 | 35.46 | 0.88x | Blood 1.13x slower |
| `bench_extract_oauth_url` | 177.92 | 41.80 | 4.26x | Blood 4.26x faster |
| `bench_bisync_prefix` | 101.74 | 88.87 | 1.14x | Blood 1.14x faster |
| `bench_normalize_remote_path` | 47.17 | 57.62 | 0.82x | Blood 1.22x slower |
| `bench_sibling_excludes` | 84.75 | 171.20 | 0.50x | Blood 2.02x slower |
| `bench_conflict_resolution` | 1.76 | 0.19 | 9.26x | Blood 9.26x faster |
| `bench_bwlimit_arg` | 90.89 | 150.30 | 0.60x | Blood 1.65x slower |
| `bench_selective_includes` | 2.34 | 70.37 | 0.03x | Blood 30.07x slower |

### How to read the microbenchmarks

- **All values are nanosecond scale.** A full real sync spends minutes in
  `rclone`; these differences are invisible end to end (see section 4).
- **Different cost model for config-taking functions.** The Blood port uses
  free functions that take `Config` by value (`bwlimit_arg(cfg)`,
  `selective_includes(cfg)`, ...), so each call copies the whole config
  (~60–70 ns). The Rust `SyncEngine` methods borrow `&self`. This explains
  `bench_bwlimit_arg` (Blood 150.30 ns vs Rust 90.89 ns) and almost all of
  `bench_selective_includes`: in mirror mode Rust returns an empty `Vec`
  immediately (2.34 ns), while Blood copies the config before the same
  short-circuit (70.37 ns).
- **Blood is faster on small string classification/extraction**
  (`extract_oauth_url` 4.26×, `conflict_resolution` 9.26×, the stats/speed
  parsers ~1.13–1.17×). Blood's `str` is inline/borrowed (small string
  optimization) and pattern matching on `str` is cheap.
- **Blood is slower where the Rust API returns owned collections with fewer
  allocations or does less cloning**: `parse_lsd_output` (1.39× slower),
  `sibling_excludes` (2.02× slower), `normalize_remote_path` (1.22× slower),
  classifiers (1.13× slower).
- p95 values and the full raw lines (including peak RSS 2.1 MiB) are in the
  raw files.

## 2. CLI end-to-end (process spawn included)

Harness: `bench/cli_bench.py`. For each subcommand it runs a warmup (2 runs,
1 for the rclone-calling commands), then `n` iterations running the Rust and
Blood binaries **interleaved** (alternating order per iteration),
timing each process with `time.perf_counter_ns()` around `subprocess.run`.
The script also asserts stdout equality (or JSON equality for `about`) and
prints exit codes and stderr.

Raw output: `bench/results/cli_bench.txt`.

| Command | n | Rust median | Blood median | Speedup (median) | Max RSS Rust / Blood |
| --- | ---: | ---: | ---: | ---: | ---: |
| `version` | 200 | 0.607 ms | 0.472 ms | 1.287× | 2884 KB / 2212 KB |
| `authorized` | 10 | 602.490 ms | 556.568 ms | 1.083× | 60476 KB / 61532 KB |
| `about` | 10 | 552.055 ms | 533.834 ms | 1.034× | 61328 KB / 60612 KB |
| `email` | 10 | 402.064 ms | 335.333 ms | 1.199× | 62612 KB / 61004 KB |

Full statistics from the saved run (`bench/results/cli_bench.txt`):
`version` Rust median 0.607 ms / p95 0.739 ms / min 0.528 ms / max 0.884 ms,
Blood median 0.472 ms / p95 0.584 ms / min 0.410 ms / max 0.719 ms;
`authorized` Rust 602.490 ms (p95 752.528), Blood 556.568 ms (p95 584.351);
`about` Rust 552.055 ms (mean 2550.146, p95 11019.216), Blood 533.834 ms
(mean 1508.402, p95 10004.481); `email` Rust 402.064 ms (mean 522.246, p95
1603.604), Blood 335.333 ms (mean 334.199, p95 345.803). A previous CLI run
under heavier system load measured ~1.8 ms medians for `version` on both
binaries; the relative ordering was the same.

Notes:
- `version` measures pure process startup + print: Blood is ~29% faster
  in the saved run (0.472 vs 0.607 ms median; ~7% in a noisier earlier run)
  and its startup RSS is ~23% smaller (2212 vs 2884 KB).
- `authorized` runs `rclone listremotes` + `rclone about`, `about` runs
  `rclone about`, `email` runs `rclone config show` + `rclone backend user`.
  Both binaries invoke the same rclone commands, so these numbers are
  dominated by the rclone subprocesses (and network); the 5–20% differences
  are run-to-run noise, not a performance claim. Both sides showed occasional
  9–10 s network outliers in `about`.
- `about` JSON is semantically identical (`json_equal: true`); the only
  difference is key ordering: Blood pretty-prints rclone's JSON preserving its
  order, Rust's `serde_json::Value` sorts keys alphabetically.
- Max RSS measured with `/usr/bin/time -f "%M" <binary> <cmd>`
  (KiB; raw in `bench/results/sizes_rss.txt`). For the rclone-calling
  commands the value is the rclone child's footprint (~61 MB), not the
  client's.

## 3. Binary size

Measured with `stat -c %s <file>`:

| Binary | Bytes | Notes |
| --- | ---: | --- |
| Rust `native/gdrive-core/target/release/gdrive-core` | 562,040 | release profile, `strip = true` |
| Blood `GDrive-bld/gdrivebld` | 641,440 | `BLOOD_CPU=native blood build --release --opt 3` |

Blood's binary is 79,400 bytes larger (+14.1%). (The Rust **daemon** binary
`gdrive-daemon` is 5,831,576 bytes and `gdrive-ui` is 1,643,144 bytes, but
they are not comparable: the Blood port does not include the daemon/tray/UI.)

## 4. Real sync run

The Blood binary was run with the real user configuration
(`~/.config/gdrive/settings.json`: `sync_dir=/NAS/googledrive`,
`sync_mode=mirror`, `sync_interval=15min`, default remote `gdrive:`,
~54k files) and the real rclone config:

```bash
$ ~/.local/bin/gdrive-core sync
Sincronización completada
$ echo $?
0
```

Raw timing (`bench/results/sync_run.txt`):

```text
Sincronización completada
real=491,586 user=46,765 sys=5,687
EXIT=0
DONE
```

| Engine | Interval (activity.log) | Wall | Result |
| --- | --- | ---: | --- |
| Rust daemon (last run before the port) | `22:49:21` → `22:57:58` | 517 s | `Sincronización completada`, `0 B / 0 B` |
| Blood `gdrive-core sync` | `23:09:04` → `23:17:16` | 491.6 s | `Sincronización completada`, exit 0, `0 B / 0 B` |

Both runs are rclone/network dominated and there is a single sample per side,
so the wall-time delta (491.6 s vs 517 s) is **not** a performance claim.
What it proves is functional transparency: the Blood run wrote the same
`debug.log` / `activity.log` entries and updated
`last_sync = "01/01/2027 23:17"` and `last_sync_ok = true` in
`settings.json`, exactly like the daemon.

## 5. Reproduce everything

```bash
export PATH="$HOME/.blood/bin:$PATH"
cd /media/diego/E/proyectos/GDrive-bld

# Correctness gates
blood check
blood test                      # 95 tests

# Blood binary (native CPU)
BLOOD_CPU=native blood build --release --opt 3 -o gdrivebld

# Blood microbenchmarks (run 3 times, record output)
for i in 1 2 3; do blood bench --samples 15 > /tmp/blood_bench_run$i.txt; done

# Rust microbenchmarks (Rust original is the sibling checkout ../GDrive)
cd bench
CARGO_TARGET_DIR=/tmp/gdrive-rs-bench-target cargo build --release
for i in 1 2 3; do /tmp/gdrive-rs-bench-target/release/gdrive-rs-bench 15 200000 > /tmp/rust_bench_run$i.txt; done
cd ..

# CLI end-to-end
python3 bench/cli_bench.py

# Binary size / startup RSS
stat -c %s ../GDrive/native/gdrive-core/target/release/gdrive-core gdrivebld
/usr/bin/time -f "%M" gdrivebld version

# Real sync (uses ~/.config/gdrive/settings.json and ~/.config/rclone/rclone.conf)
TIMEFORMAT="real=%R user=%U sys=%S"; time gdrive-core sync; echo "EXIT=$?"
```

Notes:
- `bench/rust_bench.rs` depends on the sibling Rust checkout via
  `path = "../../GDrive/native/gdrive-core"`; the first Cargo build may need
  network access to fetch the crate index.
- `blood bench` runs every public `bench_*` function in the package (defined in
  `bench.blood` at the package root).
- To read the raw files committed with the results, see `bench/results/`.
