# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms:

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region.

The toolchain implements the plan's safe core: hygienic compile-time macros, local type inference, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime ownership (`view` / `edit` / `take`), scope-exact `Text`/temporary cleanup and deterministic `Release`/container cleanup, refcounted closure environments, cross-set hidden region inference, `Copy` blueprints, stackful coroutine tasks with scope auto-join and non-blocking `await`/async I/O suspension, blocking-syscall worker pool, concrete and generic dynamic dispatch, unsafe raw pointers/intrinsics/manual allocation/inline `asm` with operand constraints, compiler-native generic smart pointers and collections (`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`/fixed-size `Array`), iterator contract with `for` over iterators, parallel iterators, condition variables/barriers, explicit atomic orderings, SIMD types/intrinsics, and a native compiler.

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

Geomean: **1.18× faster than Blood**, **1.09× faster than Rust**; binaries **10.65× smaller than Blood**, **35.47× smaller than Rust**. Raw results are in `benchmarks/REPORT.md` and `benchmarks/out/`. `matmul` is ~2% behind Rust on the latest 3-run refresh and is the documented caveat.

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
- `lib/` — standard library sets in crips (28 sets including `Prelude`).
- `examples/` — runnable programs (bank, macros, shapes, stacks, tasks, word count, stdlib demo).
- `tests/` — conformance tests, compile-fail cases, native semantic fixtures.
- `benchmarks/` — Blood, Rust and crips workloads, harness, raw results and report.
- `docs/` — language plan, handoff, guide, architecture, conformance notes.

## Current status and nuances

Tracked v0.2 gaps are implemented; see `docs/HANDOFF.md` for the verified baseline and implementation notes.

- Memory/ownership: `Text`, temporaries, and closure environments are released at territorial/block scope with refcounted closure environments, and hidden region schemes are solved across sets to a fixed point.
- Tasks: stackful tasks suspend and resume on `await` and async I/O; synchronous blocking calls use a dedicated blocking pool; async file/TCP/UDP waits are cooperative nonblocking/poll operations with cancellation/deadline checks, hostname lookups run on an owned, joined resolver pool (no detached helpers), and async slots shrink when released.
- Unsafe: raw pointers/arithmetic, unchecked arithmetic/casts/indexing, manual allocation, inline `asm` templates with structured `out`/`in`/`in-out` operand constraints and clobbers (GCC/Clang constraint syntax), and target intrinsics are exposed behind unsafe contexts.
- Standard library: compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`, fixed-size `Array<T, N>` (literal/filled creation, bounds-checked indexing, iteration, cloning, deterministic element cleanup), insertion-order `Map`/`Set` backed by bucketed hash tables with structural hashing/equality matching `==`, `Deque`, `Iterator` contract with `for` over custom iterators, `Strings`, `Parallel`, allocator-aware `BumpList`, condition variables/barriers, explicit atomic orderings, and explicit SIMD types/intrinsics (128-bit `F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` and 256-bit `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32`).

## Verification

```sh
bash tests/run_tests.sh              # conformance + compile-fail
bash tests/run_native_tests.sh       # native semantic fixtures
bash selfhost/build.sh               # Rust seed -> stage1 -> stage2 -> stage3 fixed point
bash selfhost/tests/run.sh           # selfhost valid/reject tests
node benchmarks/measure_crips.mjs --runs 7
```
