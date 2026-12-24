#!/usr/bin/env bash
# Build and measure the Rust and Blood baseline benchmarks.
# All build artifacts and output live under benchmarks/.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
RUN_COUNT="${RUNS:-7}"

exec python3 - "$SCRIPT_DIR" "$REPO_ROOT" "$RUN_COUNT" <<'PY'
import datetime
import json
import os
import platform
import shutil
import statistics
import subprocess
import sys
import time
from pathlib import Path

BENCH = Path(sys.argv[1]).resolve()
REPO = Path(sys.argv[2]).resolve()
RUNS = int(sys.argv[3])
WARMUP = 1
WORKLOADS = ["fib", "sieve", "mandelbrot", "matmul", "text"]

OUT = BENCH / "out"
TARGET = BENCH / "target"
TMP = TARGET / "tmp"
BLOOD_BIN_DIR = TARGET / "blood"
RUST_BIN_DIR = TARGET / "rust-bin"
RUST_TARGET = TARGET / "rust"

for d in (OUT, TARGET, TMP, BLOOD_BIN_DIR, RUST_BIN_DIR):
    d.mkdir(parents=True, exist_ok=True)


def die(msg):
    print(f"run_baselines: {msg}", file=sys.stderr)
    sys.exit(1)


if RUNS < 5:
    die("RUNS must be at least 5 (median over >=5 timed runs after 1 warmup)")


def which_or(paths, name):
    env = os.environ.get(name.upper())
    if env:
        return env
    found = shutil.which(name)
    if found:
        return found
    for p in paths:
        if os.access(p, os.X_OK):
            return p
    die(f"required tool not found: {name}")


cargo = which_or([os.path.expanduser("~/.cargo/bin/cargo")], "cargo")
cargo_dir = str(Path(cargo).resolve().parent)
rustc = which_or([os.path.join(cargo_dir, "rustc"), os.path.expanduser("~/.cargo/bin/rustc")], "rustc")
blood = os.environ.get("BLOOD") or str(REPO / ".bar" / "blood-toolchain" / "bin" / "blood")
if not os.access(blood, os.X_OK):
    die(f"blood compiler not executable: {blood}")
clang = which_or(["/usr/bin/clang", "/usr/local/bin/clang"], "BLOOD_CC")
clang_path = shutil.which(clang) or clang

base_env = os.environ.copy()
base_env["TMPDIR"] = str(TMP)
# Keep compiler tools reachable even when the harness is started with a minimal PATH.
base_env["PATH"] = cargo_dir + os.pathsep + base_env.get("PATH", "")


def run_capture(cmd, cwd=None, env=None):
    p = subprocess.run(cmd, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    if p.returncode != 0:
        die(f"command failed ({p.returncode}): {' '.join(cmd)}\n{p.stdout}\n{p.stderr}")
    return p.stdout.strip()


rust_version = run_capture([rustc, "--version"], env=base_env)
cargo_version = run_capture([cargo, "--version"], env=base_env)
blood_version = run_capture([blood, "--version"], env=base_env)
clang_version = run_capture([clang_path, "--version"], env=base_env).splitlines()[0]

rust_env = base_env.copy()
rust_env["CARGO_TARGET_DIR"] = str(RUST_TARGET)
blood_env = base_env.copy()
blood_env["BLOOD_CC"] = "clang"

results = {"rust": {}, "blood": {}}


def build_rust(w):
    if RUST_TARGET.exists():
        shutil.rmtree(RUST_TARGET)
    cmd = [cargo, "build", "--release", "--offline", "--bin", w]
    t0 = time.perf_counter_ns()
    p = subprocess.run(cmd, cwd=BENCH / "rust", env=rust_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    elapsed_ms = (time.perf_counter_ns() - t0) / 1e6
    if p.returncode != 0:
        die(f"rust build failed for {w}\n{p.stdout}\n{p.stderr}")
    built = RUST_TARGET / "release" / w
    if not built.is_file():
        die(f"rust binary missing after build: {built}")
    dst = RUST_BIN_DIR / w
    shutil.copy2(built, dst)
    return dst, elapsed_ms


def build_blood(w):
    store = BENCH / "blood" / ".blood"
    if store.exists():
        shutil.rmtree(store)
    dst = BLOOD_BIN_DIR / w
    if dst.exists():
        dst.unlink()
    cmd = [blood, "build", f"bench.{w}.main", "--release", "--opt", "3", "--lto", "full", "-o", str(dst)]
    t0 = time.perf_counter_ns()
    p = subprocess.run(cmd, cwd=BENCH / "blood", env=blood_env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    elapsed_ms = (time.perf_counter_ns() - t0) / 1e6
    if p.returncode != 0:
        die(f"blood build failed for {w}\n{p.stdout}\n{p.stderr}")
    if not dst.is_file():
        die(f"blood binary missing after build: {dst}")
    return dst, elapsed_ms


def run_once(path):
    """Run a binary once; return (wall_ms, stdout_bytes, peak_rss_kb)."""
    r_fd, w_fd = os.pipe()
    t0 = time.perf_counter_ns()
    pid = os.fork()
    if pid == 0:
        try:
            os.close(r_fd)
            os.dup2(w_fd, 1)
            if w_fd != 1:
                os.close(w_fd)
            os.execv(str(path), [str(path)])
        except BaseException:
            os._exit(127)
    os.close(w_fd)
    _, status, ru = os.wait4(pid, 0)
    t1 = time.perf_counter_ns()
    chunks = []
    while True:
        chunk = os.read(r_fd, 4096)
        if not chunk:
            break
        chunks.append(chunk)
    os.close(r_fd)
    if not os.WIFEXITED(status) or os.WEXITSTATUS(status) != 0:
        die(f"binary failed: {path} status={status}")
    return (t1 - t0) / 1e6, b"".join(chunks), int(ru.ru_maxrss)


bins = {"rust": {}, "blood": {}}
compile_ms = {"rust": {}, "blood": {}}
binary_bytes = {"rust": {}, "blood": {}}

for w in WORKLOADS:
    print(f"building rust/{w}", file=sys.stderr)
    p, ms = build_rust(w)
    bins["rust"][w] = p
    compile_ms["rust"][w] = ms
    binary_bytes["rust"][w] = p.stat().st_size
    print(f"building blood/{w}", file=sys.stderr)
    p, ms = build_blood(w)
    bins["blood"][w] = p
    compile_ms["blood"][w] = ms
    binary_bytes["blood"][w] = p.stat().st_size

# Verify deterministic checksum parity first.
checksums = {}
for w in WORKLOADS:
    outs = {}
    for lang in ("rust", "blood"):
        rc = subprocess.run([str(bins[lang][w])], stdout=subprocess.PIPE, stderr=subprocess.PIPE, timeout=300)
        if rc.returncode != 0:
            die(f"{lang}/{w} exited {rc.returncode}: {rc.stderr.decode(errors='replace')}")
        outs[lang] = rc.stdout
    if outs["rust"] != outs["blood"]:
        die(f"checksum mismatch for {w}: rust={outs['rust']!r} blood={outs['blood']!r}")
    text = outs["rust"].decode("utf-8")
    if not text.endswith("\n") or text.count("\n") != 1 or not text.strip():
        die(f"unexpected output shape for {w}: {text!r}")
    checksums[w] = text.strip()
    print(f"checksum {w}: {checksums[w]}", file=sys.stderr)

# Warm up once per binary (timed separately? no), then take RUNS interleaved measurements.
for w in WORKLOADS:
    for lang in ("rust", "blood"):
        out = run_once(bins[lang][w])
        if out[1] != (checksums[w] + "\n").encode():
            die(f"warmup output mismatch {lang}/{w}")

raw_ms = {"rust": {w: [] for w in WORKLOADS}, "blood": {w: [] for w in WORKLOADS}}
peak_rss = {"rust": {w: 0 for w in WORKLOADS}, "blood": {w: 0 for w in WORKLOADS}}

for i in range(RUNS):
    order = ("rust", "blood") if i % 2 == 0 else ("blood", "rust")
    for w in WORKLOADS:
        for lang in order:
            print(f"run {i + 1}/{RUNS} {lang}/{w}", file=sys.stderr)
            ms, out, rss = run_once(bins[lang][w])
            if out != (checksums[w] + "\n").encode():
                die(f"timed output mismatch {lang}/{w}")
            raw_ms[lang][w].append(ms)
            if rss > peak_rss[lang][w]:
                peak_rss[lang][w] = rss

for lang in ("rust", "blood"):
    for w in WORKLOADS:
        runs = raw_ms[lang][w]
        results[lang][w] = {
            "checksum": checksums[w],
            "median_ms": round(statistics.median(runs), 3),
            "min_ms": round(min(runs), 3),
            "max_ms": round(max(runs), 3),
            "runs_ms": [round(x, 3) for x in runs],
            "peak_rss_kb": peak_rss[lang][w],
            "peak_rss_mib": round(peak_rss[lang][w] / 1024.0, 3),
            "binary_bytes": binary_bytes[lang][w],
            "compile_ms": round(compile_ms[lang][w], 1),
        }


def write_json(path, data):
    tmp_path = path.with_suffix(path.suffix + ".writing")
    with open(tmp_path, "w", encoding="utf-8") as f:
        json.dump(data, f, indent=2)
        f.write("\n")
    os.replace(tmp_path, path)


for lang in ("rust", "blood"):
    doc = {
        "schema": 1,
        "language": lang,
        "compiler": rust_version if lang == "rust" else blood_version,
        "runs": RUNS,
        "warmup": WARMUP,
        "workloads": results[lang],
    }
    write_json(OUT / f"baseline-{lang}.json", doc)

meta = {
    "schema": 1,
    "generated_at": datetime.datetime.now(datetime.timezone.utc).isoformat().replace("+00:00", "Z"),
    "host": {
        "os": platform.system(),
        "kernel": platform.release(),
        "arch": platform.machine(),
    },
    "runs": RUNS,
    "warmup": WARMUP,
    "workloads": WORKLOADS,
    "compilers": {
        "rust": {
            "rustc": rust_version,
            "cargo": cargo_version,
            "clang": clang_version,
        },
        "blood": {
            "blood": blood_version,
            "clang": clang_version,
        },
    },
    "paths": {
        "cargo": cargo,
        "rustc": rustc,
        "blood": blood,
        "clang": clang_path,
    },
    "build": {
        "rust": {
            "cwd": "benchmarks/rust",
            "env": {
                "CARGO_TARGET_DIR": "benchmarks/target/rust",
                "TMPDIR": "benchmarks/target/tmp",
            },
            "clean_before_each": "remove benchmarks/target/rust",
            "command_template": "cargo build --release --offline --bin <workload>",
            "profile": {
                "opt-level": 3,
                "lto": "fat",
                "codegen-units": 1,
                "panic": "abort",
                "strip": "symbols",
            },
            "artifact": "benchmarks/target/rust-bin/<workload>",
        },
        "blood": {
            "cwd": "benchmarks/blood",
            "env": {
                "BLOOD_CC": "clang",
                "TMPDIR": "benchmarks/target/tmp",
            },
            "clean_before_each": "remove benchmarks/blood/.blood and benchmarks/target/blood/<workload>",
            "command_template": "BLOOD_CC=clang .bar/blood-toolchain/bin/blood build bench.<workload>.main --release --opt 3 --lto full -o benchmarks/target/blood/<workload>",
            "flags": ["--release", "--opt 3", "--lto full"],
            "artifact": "benchmarks/target/blood/<workload>",
        },
        "packages": "benchmarks/blood/package.blood (name \"bench\"), one namespace per file",
    },
    "measurement": {
        "timing": "fork/exec + wait4 wall clock around each process; includes process spawn and stdout pipe read after wait4",
        "peak_rss": "ru_maxrss from wait4 (KiB), max across timed runs",
        "binary_bytes": "size of stripped ELF binary on disk",
        "compile_ms": "wall clock of clean build command per workload",
        "order": "alternating rust/blood and blood/rust across run indices; 1 untimed warmup per binary",
    },
    "caveats": [
        "Blood release builds keep overflow checks by default; Rust's requested release profile does not enable overflow-checks. Values do not overflow in these workloads.",
        "Timings include process startup overhead (small for these workloads).",
        "Rust compile times are cold clean builds; Blood compile times delete .blood store but reuse the toolchain's precompiled std-store.",
    ],
}
write_json(OUT / "baseline-meta.json", meta)

print("wrote baseline-rust.json, baseline-blood.json, baseline-meta.json", file=sys.stderr)
PY
