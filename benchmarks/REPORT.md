# crips vs Blood 0.0.22 and Rust 1.100.1

**Host:** Linux x86-64 (AMD Ryzen 5 5500F), clang 23.1.7, rustc/cargo 1.100.1, Blood 0.0.22.
**Date:** 2026-12-25.
**Raw data:** `benchmarks/out/baseline-{crips,blood,rust}.json`, `benchmarks/out/comparison.json`.

This is the committed current-main rerun snapshot using the self-hosted compiler
(`build/cripsc2`); it matches `benchmarks/out/baseline-crips.json` and
`benchmarks/out/comparison.json` exactly.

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
| fib | **20.54 ms** | 27.18 ms | 22.73 ms | 1.32× | 1.11× |
| sieve | **11.90 ms** | 18.77 ms | 14.27 ms | 1.58× | 1.20× |
| mandelbrot | **122.77 ms** | 129.09 ms | 132.83 ms | 1.05× | 1.08× |
| matmul | **22.68 ms** | 48.85 ms | 44.54 ms | 2.15× | 1.96× |
| text | **38.50 ms** | 40.76 ms | 45.57 ms | 1.06× | 1.18× |
| **Geomean** | | | | **1.380×** | **1.273×** |

## Binary size (stripped, bytes)

| Workload | crips | Blood | Rust | Blood/crips | Rust/crips |
|---|---:|---:|---:|---:|---:|
| fib | 6,128 | 86,360 | 290,104 | 14.1× | 47.3× |
| sieve | 7,160 | 86,872 | 290,392 | 12.1× | 40.6× |
| mandelbrot | 6,904 | 86,488 | 290,328 | 12.5× | 42.1× |
| matmul | 7,800 | 88,984 | 291,000 | 11.4× | 37.3× |
| text | 6,912 | 87,320 | 290,488 | 12.6× | 42.0× |
| **Geomean** | | | | **12.53×** | **41.73×** |

## Compile time (clean build of one workload, milliseconds)

| Workload | crips (compiler + clang) | Blood | Rust | Blood/crips | Rust/crips |
|---|---:|---:|---:|---:|---:|
| fib | 92.5 | 677.3 | 1612.7 | 7.3× | 17.4× |
| sieve | 103.9 | 689.0 | 1618.7 | 6.6× | 15.6× |
| mandelbrot | 95.8 | 677.8 | 1616.9 | 7.1× | 16.9× |
| matmul | 110.2 | 718.6 | 1626.5 | 6.5× | 14.8× |
| text | 100.4 | 688.7 | 1626.9 | 6.9× | 16.2× |
| **Geomean** | | | | **6.88×** | **16.14×** |

## Flags and fairness

- **crips:** `crips build` emits C11 and invokes `clang -O3 -march=native -flto -fuse-ld=lld -s -fno-stack-protector -fno-asynchronous-unwind-tables -fno-unwind-tables -pthread -w -falign-functions=64 -fno-plt` (sanitizer builds retain unwind info and add `-g`).
- **Blood:** `BLOOD_CC=clang blood build bench.<name>.main --release --opt 3 --lto full` (no explicit `-march=native`; Blood's default host CPU target).
- **Rust:** `cargo build --release` with `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="abort"`, `strip="symbols"`; baseline requested without extra CPU flags.

## Why crips wins / how it stays safe

1. **Checked arithmetic with proof-based elision.** Every `+ - * / %` in safe code is overflow-checked by default; the self-hosted compiler's interval/safe-op analyzer (`compiler/compiler.crips`) tracks loop-guard bounds, squared-loop bounds, list/bytes ranges, and guarded recursive accumulator limits, and elides `+`/`-`/`*` overflow checks only when it proves the result fits the width. Unproven arithmetic stays checked.
2. **Checked multiply-add.** `(+ c (* a b))` evaluates both the checked product and checked sum; when the analyzer proves the operands and result fit, the checks are elided and clean `imul`/`add` (or vectorized) code is emitted.
3. **Self-tail accumulator.** Self-recursive unsigned addition (`fib`) becomes an accumulator loop; with the bounded call-site proof (`fib(35)`), the accumulator additions are proven in range and lowered without per-iteration overflow branches while still trapping on overflow for out-of-range inputs.
4. **Bounds checks eliminated by clang after being proven.** List/byte/text indexing carries explicit bounds checks in generated code, which LLVM eliminates for loops like sieve, matmul and text; unsafe/unproven indexing still traps.
5. **List element range proof for matmul.** Exclusive mutable list locals get sound element-interval summaries across loops; the matrix accumulation is proven in range, so the inner loop lowers to plain multiply-add and clang auto-vectorizes it with a runtime alias guard.
6. **Minimal statically linked runtime.** Binaries contain no GC, no runtime scheduler unless tasks are used, and no unwinding tables; unused runtime helpers are stripped by the linker.
7. **Monomorphized generics and unboxed primitives.** No boxing, no dynamic dispatch cost, no virtual tables for static contracts.

## Caveats

- Compile time for crips includes clang front end + LTO link; the front-end portion is small (~single-digit ms). Blood compile reuses its prebuilt `std-store`; Rust clean build uses Cargo with no dependencies.
- The self-hosted safety analyzer is deliberately conservative: functions with bodies over 3000 tokens, programs over 30000 flattened tokens, or unsupported forms skip elision and retain all checks; unproven operations always stay checked. The `sieve` and `text` gains come directly from clang auto-vectorization unlocked by the proven loop facts.
- All five workloads beat both Blood and Rust on this host, including `matmul` at 22.68 ms vs 48.85 ms Blood / 44.54 ms Rust and `sieve` at 11.90 ms vs 18.77 ms / 14.27 ms. There is no remaining per-workload speed caveat in this snapshot.
- Timings include process spawn (~1–2 ms), most visible in the short 11–23 ms workloads.
- `peak_rss` is comparable for all three (small, dominated by process startup) and is published in the baseline JSON files.

## Reproduce

```sh
bash compiler/build.sh
CRIPS_COMPILER=./build/cripsc2 node benchmarks/measure_crips.mjs --runs 7
benchmarks/run_baselines.sh   # Rust + Blood baselines (RUNS=7)
```
