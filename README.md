# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms:

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region.

The crips-written compiler (`compiler/`) is the primary native compiler: it has broad language/checker/runtime/stdlib/concurrency/async/SIMD coverage and reaches a verified byte-identical stage2 = stage3 fixed point. Full seed parity is not yet established (checker/diagnostic equivalence, CTFE, macro coverage/hygiene, interpreter support, and parity-test breadth remain open; see `docs/plans/crips-language-plan.md`). The Rust seed compiler (`compiler-rust/`) remains the stage0 bootstrap, interpreter, and parity oracle. The language includes hygienic compile-time macros, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime `view`/`edit`/`take` modes, deterministic cleanup, closures with mutable capture cells, structured stackful tasks with a work-stealing runtime, unsafe raw pointers/intrinsics/inline asm, compiler-native arrays/smart pointers/collections/SIMD, and 29 standard-library sets plus `Prelude`.

## Speed and size requirement

Beating Blood and Rust on speed and binary size is a hard requirement. Five identical workloads are benchmarked on the same host with verified checksums; the committed current-main rerun is in `benchmarks/REPORT.md` and `benchmarks/out/`:

| Workload | crips | Blood | Rust | crips binary | Blood / Rust binary |
|---|---:|---:|---:|---:|---:|
| fib(35) | **20.54 ms** | 27.18 ms | 22.73 ms | **6,128 B** | 86,360 B / 290,104 B |
| sieve 10M | **11.90 ms** | 18.77 ms | 14.27 ms | **7,160 B** | 86,872 B / 290,392 B |
| mandelbrot 1600×1200 | **122.77 ms** | 129.09 ms | 132.83 ms | **6,904 B** | 86,488 B / 290,328 B |
| matmul 512³ | **22.68 ms** | 48.85 ms | 44.54 ms | **7,800 B** | 88,984 B / 291,000 B |
| text 16 MB | **38.50 ms** | 40.76 ms | 45.57 ms | **6,912 B** | 87,320 B / 290,488 B |

Geomean: **1.380× faster than Blood**, **1.273× faster than Rust**; binaries **12.53× smaller than Blood**, **41.73× smaller than Rust**; compile **6.88× faster than Blood**, **16.14× faster than Rust** (92.5–110.2 ms). All five workloads beat both baselines with identical checksums, including `matmul` and `sieve`. Run `node benchmarks/measure_crips.mjs --runs 7` for a fresh measurement.

## Quick start

```sh
bash compiler/build.sh            # seed -> cripsc1 -> cripsc2 -> cripsc3 fixed point
./build/cripsc2 run examples/hello.crips
./build/cripsc2 run examples/bank.crips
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
| `crips test <file.crips>` | Run `(test "name" ...)` forms via the native test harness (`build/cripsc2 test`) |
| `crips bench <file.crips> [--runs N]` | Native benchmark runner |
| `crips profile <file.crips> [--runs N]` | Timing and binary size/section profile |

Native `run`/`build` accept `--sanitize` (equivalent to `--sanitize=address,undefined`) or `--sanitize=SPEC` with SPEC tokens `address`/`asan`, `undefined`/`ubsan`, `thread`/`tsan`, `leak`, or `off`/`none`/`0`; `CRIPS_SANITIZE` sets the default and a flag overrides it. `thread` cannot be combined with `address`/`leak`. `tests/run_native_tests.sh` defaults to `CRIPS_SANITIZE=address,undefined` and supports `CRIPS_SANITIZE=thread` (TSan) or `CRIPS_SANITIZE=none`.

## Repository layout

- `compiler/` — primary crips-written compiler (`compiler/compiler.crips`) and runtime (`compiler/crips_rt.c`, `compiler/crips_rt_async.c`), bootstrap script (`compiler/build.sh`), and compiler tests (`compiler/tests/`). It compiles crips, including its own source, to a verified stage2 = stage3 fixed point with broad seed-surface coverage and embeds the runtime into generated C; full parity remains open in the language plan.
- `compiler-rust/` — Rust bootstrap seed/oracle and interpreter: reader, hygienic macro expander, type/contract checker, ownership checker, range optimizer, interpreter, native backend, and benchmark/profile tools; stage0 and parity/interpreter reference.
- `lib/` — standard library sets in crips (30 `.crips` files including `Prelude`: 29 sets plus the prelude).
- `examples/` — runnable programs (bank, macros, shapes, stacks, tasks, word count, stdlib demo).
- `tests/` — conformance tests, compile-fail cases, native semantic fixtures, and native_fail cases.
- `benchmarks/` — Blood, Rust and crips workloads, harness, raw results and report.
- `website/` — project website (`index.html`, `styles.css`, `app.js`, and `assets/`).
- `docs/` — documentation:
  - `docs/SPEC.md` — implemented language specification, CLI, standard library, and self-hosted compiler surface/limits.
  - `docs/ARCHITECTURE.md` — compiler/runtime internals, trust model, safety argument, assumptions, and verification evidence.
  - `docs/plans/crips-language-plan.md` — long-term language plan, current status, verified baseline, remaining work, and definition of done.
  - `benchmarks/README.md`, `benchmarks/REPORT.md` — benchmark harness and current results.

## Verification

```sh
bash tests/run_tests.sh              # conformance + compile-fail (selfhost when built)
CRIPS_BIN=./build/cripsc2 bash tests/run_native_tests.sh       # native fixtures, default ASan+UBSan
CRIPS_BIN=./build/cripsc2 CRIPS_SANITIZE=thread bash tests/run_native_tests.sh   # TSan mode
bash compiler/build.sh               # Rust seed stage0 -> stage1 -> stage2 == stage3 fixed point
bash compiler/tests/run.sh           # demos, seed-surface conformance, compile-fail rejections
CRIPS_PARITY_SKIP_BUILD=1 bash tests/run_selfhost_parity.sh      # full Rust-vs-selfhost parity
node benchmarks/measure_crips.mjs --runs 7                     # selfhost benchmark hard gate
```

The implemented self-hosted compiler behavior, broad surface, and current parity
limits are documented in `docs/SPEC.md` §16.4–§16.5 and the language plan;
implementation and safety evidence are in `docs/ARCHITECTURE.md`. The Rust seed
remains stage0, the interpreter, and the parity oracle. Test scripts prefer
`build/cripsc2` when present; set `CRIPS_BIN=./compiler-rust/target/release/crips`
to exercise the seed interpreter and native parity paths explicitly.
