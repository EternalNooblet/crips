# crips vs Blood 0.0.22 and Rust 1.100.1

**Host:** Linux x86-64 (AMD Ryzen 5 5500F), clang 23.1.7, rustc/cargo 1.100.1, Blood 0.0.22.
**Date:** 2026-12-24.
**Raw data:** `benchmarks/out/baseline-{crips,blood,rust}.json`, `benchmarks/out/comparison.json`.

This is the committed current-main rerun snapshot after the codegen fixes; it matches
`benchmarks/out/baseline-crips.json` and `benchmarks/out/comparison.json` exactly.

## Workloads (identical work, identical checksums)

| Workload | Work | Checksum |
|---|---|---|
| `fib` | recursive `fib(35)` in `u64` | 9227465 |
| `sieve` | sieve of Eratosthenes to 10,000,000 with `u8` flags | 664579 |
| `mandelbrot` | 1600×1200, 100 max iterations, `f64` | 58231414 |
| `matmul` | 512×512 `i64` matrix multiply, LCG inputs | 329107716048 |
| `text` | 16,000,000-byte LCG text, word count + byte sum | 1581327011706 |

Each language implementation is in `benchmarks/{crips,blood,rust}/`; all five checksums match exactly across the three toolchains.

## Results (median of 7 timed runs after 1 warmup; wall clock including spawn)

| Workload | crips | Blood | Rust | crips vs Blood | crips vs Rust |
|---|---:|---:|---:|---:|---:|
| fib | **20.20 ms** | 27.18 ms | 22.73 ms | 1.35× | 1.12× |
| sieve | **12.71 ms** | 18.77 ms | 14.27 ms | 1.48× | 1.12× |
| mandelbrot | **122.63 ms** | 129.09 ms | 132.83 ms | 1.05× | 1.08× |
| matmul | **25.05 ms** | 48.85 ms | 44.54 ms | 1.95× | 1.78× |
| text | **36.28 ms** | 40.76 ms | 45.57 ms | 1.12× | 1.26× |
| **Geomean** | | | | **1.356×** | **1.250×** |

## Binary size (stripped, bytes)

| Workload | crips | Blood | Rust | Blood/crips | Rust/crips |
|---|---:|---:|---:|---:|---:|
| fib | 7,080 | 86,360 | 290,104 | 12.2× | 41.0× |
| sieve | 8,304 | 86,872 | 290,392 | 10.5× | 35.0× |
| mandelbrot | 7,904 | 86,488 | 290,328 | 10.9× | 36.7× |
| matmul | 9,576 | 88,984 | 291,000 | 9.3× | 30.4× |
| text | 8,440 | 87,320 | 290,488 | 10.3× | 34.4× |
| **Geomean** | | | | **10.61×** | **35.33×** |

## Compile time (clean build of one workload, milliseconds)

| Workload | crips (compiler + clang) | Blood | Rust | Blood/crips | Rust/crips |
|---|---:|---:|---:|---:|---:|
| fib | 72.5 | 677.3 | 1612.7 | 9.3× | 22.2× |
| sieve | 85.3 | 689.0 | 1618.7 | 8.1× | 19.0× |
| mandelbrot | 79.9 | 677.8 | 1616.9 | 8.5× | 20.2× |
| matmul | 94.9 | 718.6 | 1626.5 | 7.6× | 17.1× |
| text | 85.3 | 688.7 | 1626.9 | 8.1× | 19.1× |
| **Geomean** | | | | **8.29×** | **19.46×** |

## Flags and fairness

- **crips:** `crips build` emits C11 and invokes `clang -O3 -march=native -flto -fuse-ld=lld -s -fno-asynchronous-unwind-tables -fno-unwind-tables`.
- **Blood:** `BLOOD_CC=clang blood build bench.<name>.main --release --opt 3 --lto full` (no explicit `-march=native`; Blood's default host CPU target).
- **Rust:** `cargo build --release` with `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="abort"`, `strip="symbols"`; baseline requested without extra CPU flags.

## Why crips wins / how it stays safe

1. **Checked arithmetic with proof-based elision.** Every `+ - * / %` in safe code is overflow-checked; an interprocedural interval analysis (`compiler-rust/src/range.rs`) propagates bounded call-site argument ranges, summarizes pure recursive returns, tracks loop-guard bounds and local list element ranges, and elides only checks it can prove unreachable. Unproven arithmetic stays checked.
2. **Checked multiply-add.** `(+ c (* a b))` evaluates both the checked product and checked sum; when range analysis proves the operands and result fit, the checks are elided and clean `imul`/`add` (or vectorized) code is emitted.
3. **Self-tail accumulator.** Self-recursive unsigned addition (`fib`) becomes an accumulator loop; with the bounded call-site proof (`fib(35)`), the accumulator additions are proven in range and lowered without per-iteration overflow branches while still trapping on overflow for out-of-range inputs.
4. **Bounds checks eliminated by clang after being proven.** List/byte/text indexing carries explicit bounds checks in generated code, which LLVM eliminates for loops like sieve, matmul and text; unsafe/unproven indexing still traps.
5. **List element range proof for matmul.** Exclusive mutable list locals get sound element-interval summaries across loops; the matrix accumulation is proven in range, so the inner loop lowers to plain multiply-add and clang auto-vectorizes it with a runtime alias guard.
6. **No runtime.** Binaries are freestanding-style C compiled to tiny ELF executables: no GC, no runtime scheduler pulled in unless tasks are used, no exceptions/unwinding tables.
7. **Monomorphized generics and unboxed primitives.** No boxing, no dynamic dispatch cost, no virtual tables for static contracts.

## Caveats

- Compile time for crips includes clang front end + LTO link; the front-end portion is small (~single-digit ms). Blood compile reuses its prebuilt `std-store`; Rust clean build uses Cargo with no dependencies.
- The crips `text` and `sieve` numbers benefit directly from clang auto-vectorization unlocked by the range analysis; with checks fully disabled the same C would be only ~5–15% faster still.
- All five workloads beat both Blood and Rust on this host, including `matmul` at 25.05 ms vs 48.85 ms Blood / 44.54 ms Rust and `fib` at 20.20 ms vs 27.18 ms / 22.73 ms. The earlier per-workload `matmul` caveat is closed; there is no remaining per-workload speed caveat in this snapshot.
- Timings include process spawn (~1–2 ms), most visible in the short 12–23 ms workloads.
- `peak_rss` is comparable for all three (small, dominated by process startup) and is published in the baseline JSON files.

## Reproduce

```sh
cd compiler && cargo build --release && cd ..
node benchmarks/measure_crips.mjs --runs 7
benchmarks/run_baselines.sh   # Rust + Blood baselines (RUNS=7)
```
