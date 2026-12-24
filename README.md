# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms:

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region.

The toolchain implements the plan's safe core: hygienic compile-time macros, local type inference, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime ownership (`view` / `edit` / `take`), deterministic `Release`/container cleanup, `Copy` blueprints, structured tasks with scope auto-join, concrete and generic dynamic dispatch, unsafe blocks, and a native compiler.

## Speed and size requirement

Beating Blood and Rust on speed and binary size is a hard requirement.

Five identical workloads are benchmarked on the same host with verified checksums:

| Workload | crips | Blood | Rust | crips binary | Blood / Rust binary |
|---|---:|---:|---:|---:|---:|
| fib(35) | 24.3 ms | 27.2 ms | 22.7 ms | **6.4 KB** | 86 KB / 290 KB |
| sieve 10M | **14.7 ms** | 18.8 ms | 14.3 ms | **7.5 KB** | 87 KB / 290 KB |
| mandelbrot 1600×1200 | **123.8 ms** | 129.1 ms | 132.8 ms | **7.1 KB** | 86 KB / 290 KB |
| matmul 512³ | **46.5 ms** | 48.8 ms | 44.5 ms | **8.4 KB** | 89 KB / 291 KB |
| text 16 MB | **35.6 ms** | 40.8 ms | 45.6 ms | **7.6 KB** | 87 KB / 290 KB |

Geomean: **1.12× faster than Blood**, **1.04× faster than Rust**; binaries **11.8× smaller than Blood**, **39.2× smaller than Rust**. Raw results are in `benchmarks/REPORT.md` and `benchmarks/out/`.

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

## Current limitations (v0.2)

Remaining work is tracked in `docs/HANDOFF.md`.

- Memory/ownership: deterministic `Release`/List/Bytes/Box cleanup exists, but `Text`/temporary/closure allocations use exit-scoped tracked reclamation instead of scope-exact destruction; cross-set hidden region inference is incomplete.
- Tasks: stackful work-stealing pool and async file/TCP/UDP/DNS job handles exist; no language-level suspend/resume, no dedicated blocking pool, blocking `getaddrinfo`/stdio calls are not interruptible, and the async slot table does not shrink.
- Unsafe: `unsafe` blocks and unsafe canes exist; raw pointers, pointer arithmetic, unchecked intrinsics, manual allocation, and inline assembly are missing.
- Standard library: compiler-native generic smart-pointer families (`Box`/`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`), allocator-aware collections, hash/ordered `Map`/`Set`, deque, condition variables/barriers, explicit atomic orderings, parallel iterators and SIMD types remain incomplete.

## Verification

```sh
bash tests/run_tests.sh              # conformance + compile-fail
bash tests/run_native_tests.sh       # native semantic fixtures
bash selfhost/build.sh               # Rust seed -> stage1 -> stage2 -> stage3 fixed point
bash selfhost/tests/run.sh           # selfhost valid/reject tests
node benchmarks/measure_crips.mjs --runs 7
```
