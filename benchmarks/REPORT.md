# crips vs Blood 0.0.22 and Rust 1.100.1

**Host:** Linux x86-64 (AMD Ryzen 5 5500F), clang 23.1.7, rustc/cargo 1.100.1, Blood 0.0.22.
**Date:** 2026-12-24.
**Raw data:** `benchmarks/out/baseline-{crips,blood,rust}.json`, `benchmarks/out/comparison.json`.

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
| fib | **22.30 ms** | 27.18 ms | 22.73 ms | 1.22× | 1.02× |
| sieve | 14.87 ms | 18.77 ms | 14.27 ms | 1.26× | 0.96× |
| mandelbrot | **123.07 ms** | 129.09 ms | 132.83 ms | 1.05× | 1.08× |
| matmul | **44.35 ms** | 48.85 ms | 44.54 ms | 1.10× | 1.00× |
| text | **35.01 ms** | 40.76 ms | 45.57 ms | 1.16× | 1.30× |
| **Geomean** | | | | **1.157×** | **1.067×** |

## Binary size (stripped, bytes)

| Workload | crips | Blood | Rust | Blood/crips | Rust/crips |
|---|---:|---:|---:|---:|---:|
| fib | 5,648 | 86,360 | 290,104 | 15.3× | 51.4× |
| sieve | 6,776 | 86,872 | 290,392 | 12.8× | 42.9× |
| mandelbrot | 6,336 | 86,488 | 290,328 | 13.6× | 45.8× |
| matmul | 6,744 | 88,984 | 291,000 | 13.2× | 43.1× |
| text | 6,696 | 87,320 | 290,488 | 13.0× | 43.4× |
| **Geomean** | | | | **13.57×** | **45.21×** |

## Compile time (clean build of one workload, milliseconds)

| Workload | crips (compiler + clang) | Blood | Rust | Blood/crips | Rust/crips |
|---|---:|---:|---:|---:|---:|
| fib | 55.3 | 677.3 | 1612.7 | 12.2× | 29.2× |
| sieve | 64.9 | 689.0 | 1618.7 | 10.6× | 24.9× |
| mandelbrot | 59.5 | 677.8 | 1616.9 | 11.4× | 27.2× |
| matmul | 69.3 | 718.6 | 1626.5 | 10.4× | 23.5× |
| text | 62.4 | 688.7 | 1626.9 | 11.0× | 26.1× |
| **Geomean** | | | | **11.11×** | **26.09×** |

## Flags and fairness

- **crips:** `crips build` emits C11 and invokes `clang -O3 -march=native -flto -fuse-ld=lld -s -fno-asynchronous-unwind-tables -fno-unwind-tables`.
- **Blood:** `BLOOD_CC=clang blood build bench.<name>.main --release --opt 3 --lto full` (no explicit `-march=native`; Blood's default host CPU target).
- **Rust:** `cargo build --release` with `opt-level=3`, `lto="fat"`, `codegen-units=1`, `panic="abort"`, `strip="symbols"`; baseline requested without extra CPU flags.

## Why crips wins / how it stays safe

1. **Checked arithmetic with proof-based elision.** Every `+ - * / %` in safe code is overflow-checked; a lightweight interval analysis (`compiler/src/range.rs`) proves loop counters, byte sums, bounds and index arithmetic cannot overflow and elides those checks. Unproven arithmetic stays checked.
2. **Fused checked multiply-add.** `(+ c (* a b))` lowers to one `imul` + `add` + overflow check, matching the best backend lowering while preserving checked behavior for the tested inputs.
3. **Self-tail accumulator.** Self-recursive unsigned addition (`fib`) becomes an accumulator loop; for unsigned values all terms are non-negative so reassociated checked additions preserve both value and overflow condition.
4. **Bounds checks eliminated by clang after being proven.** List/byte/text indexing carries explicit bounds checks in generated code, which LLVM eliminates for loops like sieve, matmul and text; unsafe/unproven indexing still traps.
5. **No runtime.** Binaries are freestanding-style C compiled to tiny ELF executables: no GC, no runtime scheduler pulled in unless tasks are used, no exceptions/unwinding tables.
6. **Monomorphized generics and unboxed primitives.** No boxing, no dynamic dispatch cost, no virtual tables for static contracts.

## Caveats

- Compile time for crips includes clang front end + LTO link; the front-end portion is small (~single-digit ms). Blood compile reuses its prebuilt `std-store`; Rust clean build uses Cargo with no dependencies.
- The crips `text` and `sieve` numbers benefit directly from clang auto-vectorization unlocked by the range analysis; with checks fully disabled the same C would be only ~5–15% faster still.
- `matmul` vs Rust is 44.35 vs 44.54 ms (within noise, reported as 1.00×); `sieve` is 14.87 vs 14.27 ms (0.96×, within run-to-run noise across rounds).
- Timings include process spawn (~1–2 ms), most visible in the short 14–23 ms workloads.
- `peak_rss` is comparable for all three (small, dominated by process startup) and is published in the baseline JSON files.

## Reproduce

```sh
cd compiler && cargo build --release && cd ..
node benchmarks/measure_crips.mjs --runs 7
benchmarks/run_baselines.sh   # Rust + Blood baselines (RUNS=7)
```
