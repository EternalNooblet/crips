# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms:

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region.

The Rust seed compiler (`compiler-rust/`) provides a type/contract checker, ownership/territory checker, tree-walking interpreter, and native C11/LLVM backend. The language includes hygienic compile-time macros, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime `view`/`edit`/`take` modes, deterministic cleanup, closures with mutable capture cells, structured stackful tasks with a work-stealing runtime, unsafe raw pointers/intrinsics/inline asm, compiler-native arrays/smart pointers/collections/SIMD, and 29 standard-library sets plus `Prelude`. The crips-written compiler (`compiler/`) is the target compiler and reaches a verified stage2 = stage3 fixed point for its documented subset.

## Speed and size requirement

Beating Blood and Rust on speed and binary size is a hard requirement. Five identical workloads are benchmarked on the same host with verified checksums; the committed current-main rerun is in `benchmarks/REPORT.md` and `benchmarks/out/`:

| Workload | crips | Blood | Rust | crips binary | Blood / Rust binary |
|---|---:|---:|---:|---:|---:|
| fib(35) | **21.50 ms** | 27.18 ms | 22.73 ms | **6,960 B** | 86,360 B / 290,104 B |
| sieve 10M | **11.67 ms** | 18.77 ms | 14.27 ms | **8,184 B** | 86,872 B / 290,392 B |
| mandelbrot 1600×1200 | **122.80 ms** | 129.09 ms | 132.83 ms | **7,816 B** | 86,488 B / 290,328 B |
| matmul 512³ | **25.52 ms** | 48.85 ms | 44.54 ms | **9,456 B** | 88,984 B / 291,000 B |
| text 16 MB | **35.27 ms** | 40.76 ms | 45.57 ms | **8,352 B** | 87,320 B / 290,488 B |

Geomean: **1.364× faster than Blood**, **1.258× faster than Rust**; binaries **10.75× smaller than Blood**, **35.80× smaller than Rust**; compile **7.74× faster than Blood**, **18.16× faster than Rust** (80.6–101.4 ms). All five workloads beat both baselines with identical checksums, including `matmul` and `sieve`. Run `node benchmarks/measure_crips.mjs --runs 7` for a fresh measurement.

## Quick start

```sh
cd compiler && cargo build --release && cd ..
./compiler-rust/target/release/crips run examples/hello.crips
./compiler-rust/target/release/crips run examples/bank.crips
bash tests/run_tests.sh
bash tests/run_native_tests.sh   # default ASan+UBSan; CRIPS_SANITIZE=thread for TSan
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
| `crips build <file.crips> [-o out] [--sanitize[=SPEC]]` | Compile to a native binary (optional sanitizer) |
| `crips run [--interp] [--sanitize[=SPEC]] <file.crips> [args...]` | Build and run natively, or interpret |
| `crips test <file.crips>` | Run `(test "name" ...)` forms in the interpreter |
| `crips bench <file.crips> [--runs N]` | Native benchmark runner |
| `crips profile <file.crips> [--runs N]` | Timing and binary size/section profile |

Native `run`/`build` accept `--sanitize` (equivalent to `--sanitize=address,undefined`) or `--sanitize=SPEC` with SPEC tokens `address`/`asan`, `undefined`/`ubsan`, `thread`/`tsan`, `leak`, or `off`/`none`/`0`; `CRIPS_SANITIZE` sets the default and a flag overrides it. `thread` cannot be combined with `address`/`leak`. `tests/run_native_tests.sh` defaults to `CRIPS_SANITIZE=address,undefined` and supports `CRIPS_SANITIZE=thread` (TSan) or `CRIPS_SANITIZE=none`.

## Repository layout

- `compiler/` — crips-written compiler (`compiler/compiler.crips`) and runtime (`compiler/crips_rt.c`), bootstrap script (`compiler/build.sh`), and compiler tests (`compiler/tests/`). It compiles crips, including its own source, to a verified stage2 = stage3 fixed point for its documented subset and is the target self-hosted compiler.
- `compiler-rust/` — Rust seed compiler: reader, hygienic macro expander, type/contract checker, ownership checker, range optimizer, interpreter, native backend, and benchmark/profile tools; used as the bootstrap seed and current full-surface compiler.
- `lib/` — standard library sets in crips (30 `.crips` files including `Prelude`: 29 sets plus the prelude).
- `examples/` — runnable programs (bank, macros, shapes, stacks, tasks, word count, stdlib demo).
- `tests/` — conformance tests, compile-fail cases, native semantic fixtures, and native_fail cases.
- `benchmarks/` — Blood, Rust and crips workloads, harness, raw results and report.
- `website/` — project website (`index.html`, `styles.css`, `app.js`, and `assets/`).
- `docs/` — documentation:
  - `docs/SPEC.md` — implemented language specification, CLI, standard library, and crips compiler subset.
  - `docs/ARCHITECTURE.md` — compiler/runtime internals, trust model, safety argument, assumptions, and verification evidence.
  - `docs/plans/crips-language-plan.md` — long-term language plan, current status, verified baseline, remaining work, and definition of done.
  - `benchmarks/README.md`, `benchmarks/REPORT.md` — benchmark harness and current results.

## Verification

```sh
bash tests/run_tests.sh              # conformance + compile-fail
bash tests/run_native_tests.sh       # native fixtures, default ASan+UBSan
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh   # TSan mode
bash compiler/build.sh              # Rust seed -> stage1 -> stage2 -> stage3 fixed point
bash compiler/tests/run.sh          # compiler valid/reject tests
node benchmarks/measure_crips.mjs --runs 7
```

The current verified counts, limitations, and remaining work are kept in `docs/plans/crips-language-plan.md`; implementation and safety evidence are in `docs/ARCHITECTURE.md`.
