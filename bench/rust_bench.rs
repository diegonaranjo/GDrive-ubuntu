// Rust counterpart of gdrive-bld/bench.blood.
//
// Runs the equivalent functions of native/gdrive-core with the same inputs
// and iteration methodology, and prints median/p95 ns per iteration.
//
// Build and run (offline registry may need one online fetch the first time):
//   cargo build --release && ./target/release/gdrive-rs-bench

use std::hint::black_box;
use std::path::Path;
use std::time::Instant;

use gdrive_core::config::Config;
use gdrive_core::rclone::{
    extract_oauth_url, is_error_line, is_file_action_line, needs_resync, parse_lsd_output,
    parse_speed, parse_stats,
};
use gdrive_core::sync::{normalize_remote_path, sibling_excludes, SyncEngine};

const LSD_FIXTURE: &str = "           0 2026-12-08 11:16:36        -1 Digitar\n0 2026-08-03 16:04:11        -1 Google AI Studio\n0 2026-12-08 11:44:56        -1 Imagenes\n0 2026-08-03 16:04:11        -1 Musica\n0 2026-08-03 16:04:11        -1 Documentos\n0 2026-08-03 16:04:11        -1 Proyectos\n0 2026-08-03 16:04:11        -1 Fotos 2024\n0 2026-08-03 16:04:11        -1 Videos\n0 2026-08-03 16:04:11        -1 Backups\n0 2026-08-03 16:04:11        -1 Descargas\n0 2026-08-03 16:04:11        -1 Libros\n0 2026-08-03 16:04:11        -1 Trabajo\n0 2026-08-03 16:04:11        -1 Personal\n0 2026-08-03 16:04:11        -1 Shared with me\n0 2026-08-03 16:04:11        -1 Archivo 2023\n0 2026-08-03 16:04:11        -1 Archivo 2024\n0 2026-08-03 16:04:11        -1 Archivo 2025\n0 2026-08-03 16:04:11        -1 Temp\n0 2026-08-03 16:04:11        -1 Notas\n0 2026-08-03 16:04:11        -1 Varios\n";

fn bench_config() -> Config {
    let mut cfg = Config {
        sync_dir: "/NAS/googledrive".into(),
        sync_interval: "15min".into(),
        bandwidth_limit: "1M".into(),
        upload_limit: "500k".into(),
        selected_folders: vec!["Digitar".into(), "Musica".into(), "Imagenes".into()],
        excluded_patterns: vec![
            "*.tmp".into(),
            "*.swp".into(),
            ".DS_Store".into(),
            "Thumbs.db".into(),
            "~$*".into(),
            "**/node_modules/**".into(),
            "**/venv/**".into(),
            "**/.venv/**".into(),
            "**/__pycache__/**".into(),
            "**/target/**".into(),
        ],
        sync_mode: "mirror".into(),
        conflict_action: "newer".into(),
        ..Config::default()
    };
    cfg.skip_hidden = true;
    cfg
}

fn median(mut xs: Vec<f64>) -> (f64, f64) {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = xs.len();
    let p95_idx = ((n as f64) * 0.95).ceil() as usize;
    let p95 = xs[p95_idx.min(n) - 1];
    (xs[n / 2], p95)
}

fn bench<F: FnMut() -> u64>(name: &str, iters: u64, samples: usize, results: &mut Vec<(String, f64, f64)>, mut f: F) {
    // Warmup.
    let mut acc: u64 = 0;
    for _ in 0..iters.min(20_000) {
        acc = acc.wrapping_add(black_box(f()));
    }
    black_box(acc);
    let mut times: Vec<f64> = Vec::with_capacity(samples);
    for _ in 0..samples {
        let mut acc: u64 = 0;
        let start = Instant::now();
        for _ in 0..iters {
            acc = acc.wrapping_add(black_box(f()));
        }
        let elapsed = start.elapsed().as_nanos() as f64;
        black_box(acc);
        times.push(elapsed / iters as f64);
    }
    let (med, p95) = median(times);
    results.push((name.to_string(), med, p95));
}

fn main() {
    let samples: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(7);
    let iters: u64 = std::env::args()
        .nth(2)
        .and_then(|s| s.parse().ok())
        .unwrap_or(200_000);

    let cfg = bench_config();
    let engine = SyncEngine::new(cfg);
    let all_remotes: Vec<String> = vec!["gdrive:".into(), "gdrive:Photos".into(), "gdrive:Music".into()];

    let mut results: Vec<(String, f64, f64)> = Vec::new();

    bench("bench_parse_stats_label", iters, samples, &mut results, || {
        let r = parse_stats("2026-07-06 12:00:01 INFO : Transferred: 123 / 456, 25%");
        match r {
            Some((a, b)) => a.wrapping_add(b),
            None => 0,
        }
    });
    bench("bench_parse_stats_one_line", iters, samples, &mut results, || {
        let r = parse_stats("2026-09-30 22:05:21 INFO  :   512 MiB / 2 GiB, 25%, 12.3 MiB/s, ETA 10s");
        match r {
            Some((a, b)) => a.wrapping_add(b),
            None => 0,
        }
    });
    bench("bench_parse_speed", iters, samples, &mut results, || match parse_speed(
        "2026-09-30 22:05:21 INFO  :   512 MiB / 2 GiB, 25%, 12.3 MiB/s, ETA 10s",
    ) {
        Some(s) => s.len() as u64,
        None => 0,
    });
    bench("bench_parse_lsd_output", iters.min(50_000), samples, &mut results, || {
        parse_lsd_output(LSD_FIXTURE).len() as u64
    });
    bench("bench_classifiers", iters, samples, &mut results, || {
        let mut acc = 0u64;
        if is_file_action_line("2026-12-08 11:45:20 INFO  : photo.jpg: Copied (new)") {
            acc += 1;
        }
        if is_error_line("2026-12-08 11:45:23 ERROR : photo.jpg: Failed to copy") {
            acc += 1;
        }
        if needs_resync("Bisync aborted. Must run --resync to recover.") {
            acc += 1;
        }
        acc
    });
    bench("bench_extract_oauth_url", iters, samples, &mut results, || {
        match extract_oauth_url(
            "2026-12-08 12:00:00 NOTICE: Please go to http://127.0.0.1:53682/auth?state=abc123xyz",
        ) {
            Some(u) => u.len() as u64,
            None => 0,
        }
    });
    bench("bench_bisync_prefix", iters, samples, &mut results, || {
        SyncEngine::bisync_prefix_for("gdrive:", Path::new("/NAS/googledrive")).len() as u64
    });
    bench("bench_normalize_remote_path", iters, samples, &mut results, || {
        normalize_remote_path("gdrive:", "Photos/2024").len() as u64
    });
    bench("bench_sibling_excludes", iters, samples, &mut results, || {
        sibling_excludes("gdrive:", &all_remotes).len() as u64
    });
    bench("bench_conflict_resolution", iters, samples, &mut results, || {
        engine.conflict_resolution().len() as u64
    });
    bench("bench_bwlimit_arg", iters.min(50_000), samples, &mut results, || {
        match engine.bwlimit_arg() {
            Some(v) => v.len() as u64,
            None => 1,
        }
    });
    bench("bench_selective_includes", iters.min(50_000), samples, &mut results, || {
        engine.selective_includes().len() as u64
    });

    println!("{:<40} {:>14} {:>14}", "name", "median ns/iter", "p95 ns/iter");
    println!("{}", "-".repeat(70));
    for (name, med, p95) in results {
        println!("{:<40} {:>14.2} {:>14.2}", name, med, p95);
    }
}
