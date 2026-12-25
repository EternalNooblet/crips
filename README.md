# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms:

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region.

The toolchain implements the plan's safe core: hygienic compile-time macros, local type inference, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime ownership (`view` / `edit` / `take`), scope-exact `Text`/temporary cleanup and deterministic `Release`/container cleanup, refcounted closure environments, cross-set hidden region inference, `Copy` blueprints, stackful coroutine tasks with scope auto-join and non-blocking `await`/async I/O suspension, blocking-syscall worker pool, concrete and generic dynamic dispatch, unsafe raw pointers/intrinsics/manual allocation, compiler-native generic smart pointers and collections (`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`), iterator contract with `for` over iterators, parallel iterators, condition variables/barriers, explicit atomic orderings, SIMD types/intrinsics, and a native compiler.

## Speed and size requirement

Beating Blood and Rust on speed and binary size is a hard requirement.

Five identical workloads are benchmarked on the same host with verified checksums:

| Workload | crips | Blood | Rust | crips binary | Blood / Rust binary |
|---|---:|---:|---:|---:|---:|
| fib(35) | 22.1 ms | 27.2 ms | 22.7 ms | **7.1 KB** | 84 KB / 283 KB |
| sieve 10M | **13.0 ms** | 18.8 ms | 14.3 ms | **8.1 KB** | 85 KB / 284 KB |
| mandelbrot 1600×1200 | **122.7 ms** | 129.1 ms | 132.8 ms | **7.7 KB** | 84 KB / 284 KB |
| matmul 512³ | 45.5 ms | 48.8 ms | 44.5 ms | **9.0 KB** | 87 KB / 284 KB |
| text 16 MB | **35.7 ms** | 40.8 ms | 45.6 ms | **8.2 KB** | 85 KB / 284 KB |

Geomean: **1.18× faster than Blood**, **1.09× faster than Rust**; binaries **10.65× smaller than Blood**, **35.47× smaller than Rust**. Raw results are in `benchmarks/REPORT.md` and `benchmarks/out/` (committed snapshot; `matmul` is ~2% behind Rust and is the documented caveat). The benchmark harness was not rerun for the documentation update; run `node benchmarks/measure_crips.mjs --runs 7` for fresh numbers.

## Quick start

```sh
cd compiler && cargo build --release && cd ..
./compiler/target/release/crips run examples/hello.crips
./compiler/target/release/crips run examples/bank.crips
bash tests/run_tests.sh
```

```scheme
(set Hello
  (export main)
  (cane main () -> ()
    (println (format "hello crisps ~a" (+ 40 2)))))
```

## Commands

| Command | Purpose |
|---|---|
| `crips check <file.crips>` | Type, contract, exhaustiveness and ownership/territory checks |
| `crips build <file.crips> [-o out]` | Compile to a native binary |
| `crips run [--interp] <file.crips> [args...]` | Build and run natively, or interpret |
| `crips test <file.crips>` | Run `(test "name" ...)` forms in the interpreter |
| `crips bench <file.crips> [--runs N]` | Native benchmark runner |
| `crips profile <file.crips> [--runs N]` | Timing and binary size/section profile |

## Repository layout

- `compiler/` — Rust seed compiler for the full language: reader, hygienic macro expander, type/contract checker, ownership checker, range optimizer, interpreter, native backend, and benchmark/profile tools.
- `selfhost/` — crips-written self-hosted compiler (`selfhost/compiler.crips`, runtime `selfhost/crips_rt.c`). It compiles crips, including its own source, to a verified stage2 = stage3 fixed point.
- `lib/` — standard library sets in crips (30 `.crips` files including `Prelude`: 29 sets plus the prelude).
- `examples/` — runnable programs (bank, macros, shapes, stacks, tasks, word count, stdlib demo).
- `tests/` — conformance tests, compile-fail cases, native semantic fixtures.
- `benchmarks/` — Blood, Rust and crips workloads, harness, raw results and report.
- `docs/` — `SPEC.md` (implemented language specification), `SAFETY.md`
  (safety case, assumptions, evidence, open gaps), `PARITY.md` (feature/test
  matrix and parity audit), `CONFORMANCE.md`, `HANDOFF.md`, `GUIDE.md`,
  `ARCHITECTURE.md`, and the long-term language plan.

## Current status and nuances

Tracked v0.2 gaps are implemented; see `docs/HANDOFF.md` for the verified
baseline, `docs/SPEC.md` for what is actually specified/implemented,
`docs/SAFETY.md` for the engineering safety case and open defects, and
`docs/PARITY.md` for test coverage and parity gaps. Checked arithmetic/float
division and `static`/`const` first-use initialization parity are implemented
with regressions (`ArithmeticStatic` fixtures and `native_fail/Arithmetic*`
trap cases). This is not a claim of complete 1.0 soundness: the safety audit
records remaining open gaps (notably a seed borrow-checker loop-carried move
defect, closure/stored-view checker gaps, mutable-capture differences, and
non-sanitized default native tests).

- Memory/ownership: `Text`, temporaries, and closure environments are released at territorial/block scope with refcounted closure environments, and hidden region schemes are solved across sets to a fixed point.
- Tasks: stackful tasks suspend and resume on `await` and async I/O; synchronous blocking calls use a dedicated blocking pool; async slots shrink when released. File/TCP/UDP async helpers poll nonblockingly and unwind promptly on cancel/deadline; DNS helpers abandon an owned refcounted resolver request (uninterruptible `getaddrinfo` worker joined at shutdown). Language-level task cancellation propagation is not implemented; cancellation/timeouts are library APIs (`Async`, `Concurrency.CancellationToken`), and the interpreter executes tasks eagerly. Mutable closure captures are also inconsistent between seed backends (native snapshot vs interpreter shared env).
- Unsafe: raw pointers/arithmetic, unchecked arithmetic/casts/indexing, manual allocation, inline `asm` templates with structured `in`/`out`/`in-out` operand constraints and `clobber` clauses, and target intrinsics are exposed behind unsafe contexts (interpreter simulates a subset of integer asm instructions and rejects others as native-only).
- Standard library: compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`, bucketed insertion-order `Map`/`Set` (`HashMap`/`HashSet`/`OrderedMap`/`OrderedSet` aliases share the implementation), `Deque`, fixed-size `Array<T,N>` (`array`/`array-filled`/`array-new`, checked operations and element cleanup), `Iterator` contract with `for` over custom iterators, `Strings`, `Parallel`, allocator-aware `BumpList`, condition variables/barriers, explicit atomic orderings, and explicit SIMD 128-bit (`F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16`) and 256-bit (`F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32`) types/intrinsics.
- Remaining limits: `Array<T,N>` is fixed-size with a literal length (no grow/shrink surface); `HashMap`/`OrderedMap` aliases share one bucketed implementation; SIMD covers the explicit 128/256-bit families (exotic target intrinsics are not exposed); interpreter asm covers a subset of integer instructions; the async DNS resolver worker may finish after an abandoned request (joined at shutdown); and `matmul` remains the documented benchmark caveat (~2% behind Rust in the committed report). These limits are left open for other workstreams.

## Verification

```sh
bash tests/run_tests.sh              # conformance + compile-fail
bash tests/run_native_tests.sh       # native semantic fixtures (not ASan-instrumented by default; see docs/SAFETY.md)
bash selfhost/build.sh               # Rust seed -> stage1 -> stage2 -> stage3 fixed point
bash selfhost/tests/run.sh           # selfhost valid/reject tests
node benchmarks/measure_crips.mjs --runs 7
```

See `docs/CONFORMANCE.md` for the current verified counts and
`docs/SAFETY.md` for the manual ASan+UBSan procedure and results.
