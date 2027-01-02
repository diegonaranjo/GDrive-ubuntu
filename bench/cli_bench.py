#!/usr/bin/env python3
"""End-to-end CLI benchmark: Rust gdrive-core vs Blood gdrivebld.

Runs each subcommand with the two binaries interleaved (so CPU frequency or
network drift hits both sides equally), measures wall time with
`time.perf_counter_ns` around the subprocess, and prints median/mean/p95/
min/max and a median speedup. Also compares stdout (JSON-equality for the
storage commands) so a speed difference can never come from a different
answer.

Usage:
    python3 bench/cli_bench.py [rust_bin] [blood_bin]
"""

import json
import statistics
import subprocess
import sys
import time

OLD = sys.argv[1] if len(sys.argv) > 1 else (
    "/media/diego/E/proyectos/GDrive/native/gdrive-core/target/release/gdrive-core"
)
NEW = sys.argv[2] if len(sys.argv) > 2 else (
    "/media/diego/E/proyectos/GDrive-bld/gdrivebld"
)


def run(binary, args):
    t0 = time.perf_counter_ns()
    p = subprocess.run([binary] + args, capture_output=True, text=True)
    t1 = time.perf_counter_ns()
    return (t1 - t0), p.returncode, p.stdout, p.stderr


def bench(args, n, warmup=2):
    for _ in range(warmup):
        run(OLD, args)
        run(NEW, args)
    old, new, outs = [], [], {}
    for i in range(n):
        if i % 2 == 0:
            to, rco, so, eo = run(OLD, args)
            tn, rcn, sn, en = run(NEW, args)
        else:
            tn, rcn, sn, en = run(NEW, args)
            to, rco, so, eo = run(OLD, args)
        old.append(to)
        new.append(tn)
        outs = {"old": (rco, so, eo), "new": (rcn, sn, en)}

    def fmt(xs):
        xs_s = sorted(xs)
        med = statistics.median(xs_s)
        mean = statistics.mean(xs_s)
        p95 = xs_s[min(len(xs_s) - 1, int(round(0.95 * len(xs_s) + 0.5)) - 1)]
        return (
            f"median={med/1e6:8.3f} ms  mean={mean/1e6:8.3f} ms  "
            f"p95={p95/1e6:8.3f} ms  min={xs_s[0]/1e6:8.3f} ms  "
            f"max={xs_s[-1]/1e6:8.3f} ms"
        )

    print(f"=== {args} (n={n})")
    print("  rust  :", fmt(old))
    print("  blood :", fmt(new))
    print(
        "  speedup(blood vs rust, median):",
        f"{statistics.median(old)/statistics.median(new):.3f}x",
    )
    ro, rn = outs["old"], outs["new"]
    print("  rust  exit=%d stdout_len=%d stderr=%r" % (ro[0], len(ro[1]), ro[2].strip()[:60]))
    print("  blood exit=%d stdout_len=%d stderr=%r" % (rn[0], len(rn[1]), rn[2].strip()[:60]))
    if args[0] in ("about", "storage") and ro[1] and rn[1]:
        try:
            print("  json_equal:", json.loads(ro[1]) == json.loads(rn[1]))
        except Exception as e:  # noqa: BLE001
            print("  json_equal: <parse error>", e)
    else:
        print("  stdout_equal:", ro[1] == rn[1])


bench(["version"], 200)
bench(["authorized"], 10, 1)
bench(["about"], 10, 1)
bench(["email"], 10, 1)
