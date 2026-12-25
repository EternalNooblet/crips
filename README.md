# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms:

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region.

The toolchain implements the plan's safe core: hygienic compile-time macros, local type inference, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime ownership (`view` / `edit` / `take`) with closure-returned-view and aggregate/stored-view escape checking, scope-exact `Text`/temporary cleanup and deterministic `Release`/container cleanup, refcounted closure environments, cross-set hidden region inference, `Copy` blueprints, stackful coroutine tasks with scope auto-join and non-blocking `await`/async I/O suspension, blocking-syscall worker pool, concrete and generic dynamic dispatch, unsafe raw pointers/intrinsics/manual allocation, structured `asm` operands/clobbers, compiler-native generic smart pointers and collections (`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`, bucketed insertion-order `Map`/`Set`), fixed-size `Array<T,N>`, iterator contract with `for` over iterators, parallel iterators, condition variables/barriers, explicit atomic orderings, 128-bit/256-bit SIMD types/intrinsics, tightened async cancellation/helper ownership, and a native compiler.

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
`docs/PARITY.md` for test coverage and parity gaps. This is not a claim of
complete 1.0 soundness: the safety audit records open gaps (notably a seed
borrow-checker loop-carried move defect, interpreter/native arithmetic and
mutable-capture differences, and non-sanitized default native tests). The
closure-returned-view / aggregate-stored-view checker and lowering gap is fixed
with compile-fail and native/interpreter regression tests.

- Memory/ownership: `Text`, temporaries, and closure environments are released at territorial/block scope with refcounted closure environments, and hidden region schemes are solved across sets to a fixed point.
- Tasks: stackful tasks suspend and resume on `await` and async I/O; synchronous blocking calls use a dedicated blocking pool; async slots shrink when released. Language-level task cancellation propagation is not implemented; cancellation/timeouts are library APIs (`Async`, `Concurrency.CancellationToken`), and the interpreter executes tasks eagerly. Mutable closure captures are also inconsistent between seed backends (native snapshot vs interpreter shared env).
- Unsafe: raw pointers/arithmetic, unchecked arithmetic/casts/indexing, manual allocation, inline `asm` templates with structured operand/matching constraints and clobbers, and target intrinsics are exposed behind unsafe contexts.
- Standard library: compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`, insertion-ordered bucketed `Map`/`Set`/`HashMap`/`HashSet`/`OrderedMap`/`OrderedSet`, fixed-size `Array<T,N>` (literals/constructors/bounds/cleanup), `Deque`, `Iterator` contract with `for` over custom iterators, `Strings`, `Parallel`, allocator-aware `BumpList`, condition variables/barriers, explicit atomic orderings, and explicit 128-bit/256-bit SIMD types/intrinsics (`F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` plus `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32`).
- Inline `asm` supports structured `in`/`out`/`in-out` operands, matching constraints and `clobber` clauses (interpreter accepts only empty/`nop` templates); exotic target-specific SIMD/asm details, async helper-pool cancellation caveat (a cancelled/timed-out blocking helper may finish in the background), and the `matmul` benchmark caveat (~2% behind Rust in the committed report) remain documented limits for other workstreams.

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
