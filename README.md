# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms:

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region.

The toolchain implements the plan's safe core: hygienic compile-time macros, local type inference, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime ownership (`view` / `edit` / `take`), scope-exact `Text`/temporary cleanup and deterministic `Release`/container cleanup, refcounted closure environments and shared locked mutable-capture cells, fixed-point loop-move and cross-set hidden region inference, validated stored/closure views, `Copy` blueprints, stackful coroutine tasks with scope auto-join and non-blocking `await`/async I/O suspension, blocking-syscall and owned joined async helper pools, concrete and generic dynamic dispatch, unsafe raw pointers/intrinsics/manual allocation/structured inline asm, compiler-native fixed-size generic arrays and generic smart pointers/collections (`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`), iterator contract with `for` over iterators, parallel iterators, condition variables/barriers, explicit atomic orderings, 128/256-bit SIMD types/intrinsics, and a native compiler.

## Speed and size requirement

Beating Blood and Rust on speed and binary size is a hard requirement. Five identical workloads are benchmarked on the same host with verified checksums; the committed current-main rerun is in `benchmarks/REPORT.md` and `benchmarks/out/`:

| Workload | crips | Blood | Rust | crips binary | Blood / Rust binary |
|---|---:|---:|---:|---:|---:|
| fib(35) | **20.20 ms** | 27.18 ms | 22.73 ms | **7,080 B** | 86,360 B / 290,104 B |
| sieve 10M | **12.71 ms** | 18.77 ms | 14.27 ms | **8,304 B** | 86,872 B / 290,392 B |
| mandelbrot 1600×1200 | **122.63 ms** | 129.09 ms | 132.83 ms | **7,904 B** | 86,488 B / 290,328 B |
| matmul 512³ | **25.05 ms** | 48.85 ms | 44.54 ms | **9,576 B** | 88,984 B / 291,000 B |
| text 16 MB | **36.28 ms** | 40.76 ms | 45.57 ms | **8,440 B** | 87,320 B / 290,488 B |

Geomean: **1.356× faster than Blood**, **1.250× faster than Rust**; binaries **10.61× smaller than Blood**, **35.33× smaller than Rust**; compile **8.29× faster than Blood**, **19.46× faster than Rust** (72.5–94.9 ms). All five workloads beat both baselines with identical checksums, including `matmul`; the earlier matmul caveat is closed. Run `node benchmarks/measure_crips.mjs --runs 7` for a fresh measurement.

## Quick start

```sh
cd compiler && cargo build --release && cd ..
./compiler/target/release/crips run examples/hello.crips
./compiler/target/release/crips run examples/bank.crips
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

- `compiler/` — Rust seed compiler for the full language: reader, hygienic macro expander, type/contract checker, ownership checker, range optimizer, interpreter, native backend, and benchmark/profile tools.
- `selfhost/` — crips-written self-hosted compiler (`selfhost/compiler.crips`, runtime `selfhost/crips_rt.c`). It compiles crips, including its own source, to a verified stage2 = stage3 fixed point; it implements a documented subset, not the full seed surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD.
- `lib/` — standard library sets in crips (30 `.crips` files including `Prelude`: 29 sets plus the prelude).
- `examples/` — runnable programs (bank, macros, shapes, stacks, tasks, word count, stdlib demo).
- `tests/` — conformance tests, compile-fail cases, native semantic fixtures, and native_fail cases.
- `benchmarks/` — Blood, Rust and crips workloads, harness, raw results and report.
- `docs/` — `SPEC.md` (implemented language specification), `SAFETY.md`
  (engineering safety case, assumptions, evidence, remaining gaps), `PARITY.md`
  (feature/test matrix and parity audit), `CONFORMANCE.md`, `HANDOFF.md`,
  `GUIDE.md`, `ARCHITECTURE.md`, and the long-term language plan.

## Current status and nuances

Tracked v0.2 gaps are implemented and verified; see `docs/HANDOFF.md` for the
verified baseline, `docs/SPEC.md` for implemented semantics, `docs/SAFETY.md`
for the engineering safety case and remaining limitations, and `docs/PARITY.md`
for test coverage and parity gaps. This is not a complete mechanized
soundness/1.0 proof: the safety case is an engineering argument plus test and
sanitizer evidence, with the remaining approximations and limitations recorded
in those documents.

- Memory/ownership: fixed-point loop-carried move analysis rejects unreinitialized moves; whole-binding `put!` re-arms cleanup/drop guards; closure-returned and aggregate/stored views are validated and lowered consistently; `Text`, temporaries, closure environments, and shared mutable capture cells are released at scope boundaries with refcounted environments/cells and deterministic cleanup. Hidden region schemes are solved across sets to a fixed point. Immutable captures remain snapshots (value-cloned in native).
- Tasks: stackful tasks suspend and resume on `await` and async I/O; synchronous blocking calls use a dedicated blocking pool; async slots shrink when released. File/TCP/UDP async helpers use cancellation-aware cooperative nonblocking/poll waits and unwind/release pool slots; DNS/hostname lookups run on an owned joined resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16), abandoned requests are reaped, and resolver workers join at shutdown (no detached helpers). An OS `getaddrinfo` call already in progress remains uninterruptible while its abandoned result is discarded. Language-level task cancellation propagation at `await` is not implemented; cancellation/timeouts are library APIs (`Async`, `Concurrency.CancellationToken`), and the interpreter executes tasks eagerly and emulates only async file jobs (async UDP/DNS/TCP are native-only).
- Unsafe: raw pointers/arithmetic, unchecked arithmetic/casts/indexing, manual allocation, structured inline `asm` with `out`/`in`/`in-out`/`clobber` constraints and `%N`/`%%`, and target intrinsics are exposed behind unsafe contexts. The interpreter emulates an integer asm subset and rejects other exotic templates as native-only; arbitrary `extern` canes are native-only beyond the runtime whitelist, and aggregate pointer reads/writes are unsupported in the interpreter.
- Standard library: compiler-native fixed-size generic `Array<T, N>` (length is a compile-time literal; no grow/shrink surface), generic `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` (independent clone for `Cell`/`RefCell`/`Arena`/`Deque`, `arena-set!` returns `Bool`), insertion-ordered bucketed `Map`/`Set` with structural hashing (`HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` aliases share that implementation), `Deque`, `Iterator` contract with `for` over custom iterators, `Strings`, `Parallel`, allocator contract/arena wrapper (`Allocator` is not a general allocator ABI), condition variables/barriers, explicit atomic orderings, and explicit SIMD types/intrinsics (`F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` plus 256-bit `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32`; float-only `sqrt`/`fma`, compile-time lane checks where constant).
- Verified baseline: `bash tests/run_tests.sh` → 51/51 conformance files, 185 tests passed, 54/54 compile-fail, TOTAL 239 passed/0 failed; `bash tests/run_native_tests.sh` (default `address,undefined`) → 53 passed/0 failed (29 fixture files + 12 `native_fail` cases ×2 modes; 6 extra worker/pool reruns checked separately); `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` → 53 passed/0 failed; selfhost fixed point OK and 23 run/48 rejected/0 failed.
- Remaining limitations: no language-level task cancellation propagation; custom `Error-From` conversion remains a checker hook with no backend implementation (only `Text`→`Problem`); orphan/local coherence, full generic-overlap checks, associated types, per-field/case visibility, and per-field constructor namespaces are not enforced/implemented; macro hygiene is binder hygiene only (not full definition-site free-symbol resolution); `const`/`static` are lazy runtime-once values rather than compile-time evaluated, native storage has process lifetime with no deterministic exit drop, and initialization cycles should be avoided; whole-program loading only (no `.cripi` interface files; import cycles loaded once; no cross-unit PGO); selfhost is a documented subset (fixed point verified, export visibility not enforced, macro helpers subset); SIMD/asm breadth is the listed surface only; allocator is a contract/arena wrapper; no complete mechanized formal soundness/1.0 proof.

## Verification

```sh
bash tests/run_tests.sh              # conformance + compile-fail
bash tests/run_native_tests.sh       # native fixtures, default ASan+UBSan
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh   # TSan mode
bash selfhost/build.sh               # Rust seed -> stage1 -> stage2 -> stage3 fixed point
bash selfhost/tests/run.sh           # selfhost valid/reject tests
node benchmarks/measure_crips.mjs --runs 7
```

See `docs/CONFORMANCE.md` for the full test inventory and counts,
`docs/SAFETY.md` for the engineering safety case and sanitizer evidence, and
`docs/PARITY.md` for the feature/parity matrix and remaining limitations.
