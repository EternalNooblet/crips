# Crips benchmark baselines

Fair, single-file, stdlib-only baseline workloads for comparing Crips against
Blood 0.0.22 and Rust 1.100.1. Both languages implement identical arithmetic
and loops, read sizes from constants in the source, and print one deterministic
checksum line.

## Layout

- `rust/<name>.rs` + `rust/Cargo.toml`: five separate Cargo binaries (`fib`,
  `sieve`, `mandelbrot`, `matmul`, `text`) in one package.
- `blood/<name>.blood` + `blood/package.blood`: one Blood package named `bench`;
  each file has namespace `bench.<name>` and entry `bench.<name>.main`.
- `run_baselines.sh`: builds both baselines, verifies identical checksums,
  times with 1 warmup + 7 timed runs (alternating Rust/Blood order), and writes
  `out/baseline-rust.json`, `out/baseline-blood.json`, `out/baseline-meta.json`.
- `target/`: all build artifacts and binaries (kept inside `benchmarks/`).

## Workloads

| Workload | Work | Checksum |
|---|---|---|
| `fib` | Recursive `fib(35)` in `u64` (no memoization) | `9227465` |
| `sieve` | Sieve of Eratosthenes up to `10,000,000` using `Vec<u8>` flags | `664579` |
| `mandelbrot` | `1600x1200`, `100` max iterations, pure `f64`, sum of escape iteration counts | `58231414` |
| `matmul` | `512x512` `i64` matrix multiply, flattened `Vec<i64>`, inputs 0..99 from a fixed LCG, checksum is sum of result entries | `329107716048` |
| `text` | Generate `16,000,000` bytes from a fixed LCG (1/9 spaces, else `a`..`z`), count words + sum bytes, checksum `words * 1000003 + sum` | `1581327011706` |

## Build and run commands

Requirements on this host: `clang 23` (`BLOOD_CC=clang`), Blood at
`.bar/blood-toolchain/bin/blood`, `cargo` 1.100.1, `rustc` 1.100.1, Python 3
(used by the harness only for timing/RSS/JSON). `BLOOD_CPU` is not needed on
this Linux x86_64 host; `BLOOD_CC=clang` is required.

Rust release profile (`rust/Cargo.toml`): `opt-level=3`, `lto="fat"`,
`codegen-units=1`, `panic="abort"`, `strip="symbols"`.

```sh
cd benchmarks/rust
CARGO_TARGET_DIR=../target/rust cargo build --release --offline --bin fib
# run: ../target/rust/release/fib
```

Blood build (same per workload, replacing `fib` with `sieve`, `mandelbrot`,
`matmul`, or `text`):

```sh
cd benchmarks/blood
BLOOD_CC=clang ../../.bar/blood-toolchain/bin/blood build bench.fib.main \
  --release --opt 3 --lto full -o ../target/blood/fib
# run: ../target/blood/fib
```

`benchmarks/blood/package.blood` is simply `Package { name: "bench" }`; no
dependencies or workspace are needed. Blood creates `benchmarks/blood/.blood`
automatically.

Full harness (clean-build compile timing per workload, checksum verification,
warmup, timed runs, JSON output):

```sh
benchmarks/run_baselines.sh          # RUNS defaults to 7; minimum is 5
RUNS=5 benchmarks/run_baselines.sh
```

The crips workload harness defaults to the self-hosted compiler
`build/cripsc2` when present (override with `CRIPS_COMPILER=...`) and enforces
the hard gate that every workload is faster and smaller than both baselines
with identical checksums:

```sh
node benchmarks/measure_crips.mjs --runs 7
CRIPS_COMPILER=./build/cripsc2 node benchmarks/measure_crips.mjs --runs 7
```

The harness removes `benchmarks/target/rust` before each Rust build and removes
`benchmarks/blood/.blood` plus the output binary before each Blood build.
Artifacts are copied/kept under `benchmarks/target/rust-bin/<name>` and
`benchmarks/target/blood/<name>`.

## Measured baselines

Host: Linux x86_64, kernel `7.3.9-1-cachyos`. Compilers: Blood
`0.0.22 (#22a8a91f, store vintage #97d9c993)`, Rust `rustc 1.100.1
(20ddd0171 2026-11-25)`, clang `23.1.7`. 7 timed runs after 1 warmup; numbers
from the checked-in `out/baseline-*.json` files (generated 2026-12-24 UTC).

| Workload | Lang | Median ms | Peak RSS KiB | Binary bytes | Compile ms | Checksum |
|---|---|---:|---:|---:|---:|---:|
| fib | Rust | 22.728 | 11680 | 290104 | 1612.7 | 9227465 |
| fib | Blood | 27.180 | 11680 | 86360 | 677.3 | 9227465 |
| sieve | Rust | 14.271 | 12104 | 290392 | 1618.7 | 664579 |
| sieve | Blood | 18.767 | 11856 | 86872 | 689.0 | 664579 |
| mandelbrot | Rust | 132.825 | 11680 | 290328 | 1616.9 | 58231414 |
| mandelbrot | Blood | 129.089 | 11680 | 86488 | 677.8 | 58231414 |
| matmul | Rust | 44.536 | 11680 | 291000 | 1626.5 | 329107716048 |
| matmul | Blood | 48.847 | 11848 | 88984 | 718.6 | 329107716048 |
| text | Rust | 45.568 | 17964 | 290488 | 1626.9 | 1581327011706 |
| text | Blood | 40.757 | 17684 | 87320 | 688.7 | 1581327011706 |

All Blood/Rust checksums match exactly. Per-workload medians, raw run lists, peak
RSS, binary sizes, and compile times are in `out/baseline-{rust,blood}.json`;
exact commands/versions/env are in `out/baseline-meta.json`.

## Caveats

- Blood release builds keep overflow checks by default; the requested Rust
  release profile does not enable `overflow-checks`. These workloads do not
  overflow (`fib`, `sieve`, `mandelbrot`, `matmul`, `text` are all in range),
  but the extra checks can cost time in Blood loops.
- Timings measure process wall clock including spawn/exec overhead; the
  smallest workloads (`sieve`, `fib`, `matmul` at ~14-49 ms) include a small
  fixed spawn cost. `mandelbrot` (~130 ms) is the least spawn-sensitive.
- Rust compile times are cold clean builds (single binary, no dependencies).
  Blood compile times delete the project `.blood` store but reuse the
  toolchain's precompiled `std-store`; Blood does not expose `codegen-units`.
- Binaries are ELF x86-64 dynamically linked, stripped (`strip="symbols"` for
  Rust; Blood emits stripped binaries); binary sizes are observed on-disk bytes.
