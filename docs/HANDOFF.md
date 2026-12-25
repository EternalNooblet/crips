# Fresh-session handoff

**Snapshot date:** 2026-12-24
**Repository:** `/home/papa/projects/crips`

## Status

The v0.2 language gaps tracked here are implemented across the Rust seed
compiler, interpreter, native backend, runtime, standard library, and tests. The
project is still **not** a complete 1.0 implementation of every long-term idea
in the plan, and the safety/parity audit records remaining open gaps (see
"Audit caveats" below). The former critical seed borrow-checker loop-carried
move defect is fixed with repeated-iteration move-state fixed-point analysis and
regression tests.

Documentation artifacts for this snapshot:

- `docs/SPEC.md` — what is implemented, with known limits marked.
- `docs/SAFETY.md` — engineering safety argument, assumptions, evidence, and
  known gaps/limitations.
- `docs/PARITY.md` — feature → interpreter/compile-fail/native/selfhost test
  coverage matrix and parity-gap audit.
- `docs/CONFORMANCE.md` — updated test inventory/counts and sanitizer note.
- `docs/ARCHITECTURE.md`, `docs/GUIDE.md`, `README.md`,
  `docs/plans/crips-language-plan.md` — updated to link the above and align
  claims with actual behaviour.

## Working rules

1. **Scope: only the crips language.**
2. Finish one change end-to-end in both the interpreter and native backend.
3. Keep the selfhost bootstrap fixed point (`bash selfhost/build.sh`, stage2 = stage3 byte-identical) and all crips tests passing.
4. Speed and binary size are hard requirements: crips must beat Blood and Rust.
5. Do not claim the language is complete beyond what is implemented and tested;
   do not claim open gaps below or in `docs/PARITY.md`/`docs/SAFETY.md` are fixed
   unless the fix and regression tests land.

## Verified baseline

Verified in this worktree on 2026-12-24 (release seed compiler built with
`cargo build --release --manifest-path compiler/Cargo.toml`):

- Conformance: `47/47` files ok, `170` tests, compile-fail `42/42`, total
  `212 passed, 0 failed`.
- Native fixtures: `30 passed, 0 failed` (24 fixture files base checks + 3
  `native_fail` files run in native and interpreter modes = 6 checks), plus 6
  output-checked reruns of `WorkStealing`/`AsyncIOCompletes`/`AsyncCancelStress`
  under alternate `CRIPS_WORKERS`/`CRIPS_IO_WORKERS`/`CRIPS_DNS_WORKERS`
  settings (the script does not count reruns in the passed total).
- Selfhost: fixed point OK (`build/cripsc2.c` = `build/cripsc3.c` byte-identical,
  benchmark ~32.2 s in this run); tests `23 run, 48 rejected`, `0 failed`.
- Manual ASan+UBSan builds of generated C for `LeakFree`, `TextClosureLeak`,
  `ScopeExact`, and `LoopMovesNative` passed cleanly with
  `ASAN_OPTIONS=detect_leaks=1:abort_on_error=1`. The default
  `tests/run_native_tests.sh` is **not** sanitizer-instrumented (it only sets
  `ASAN_OPTIONS`); see `docs/SAFETY.md`/`docs/PARITY.md`.
- Loop-move regressions: `tests/compile_fail/loop_move_*` fail `crips check`;
  `tests/native_fail/LoopMoveRejected.crips` fails `crips run` and
  `crips run --interp` before execution; `tests/native/LoopMovesNative.crips` is
  ASan-clean.
- Benchmarks: committed artifacts (`benchmarks/REPORT.md`,
  `benchmarks/out/*`, metadata says 7-run baseline inputs) record geomean
  `1.181x` faster than Blood 0.0.22 and `1.089x` faster than Rust 1.100.1;
  binaries `7.2–9.2 KB`; compile `75–97 ms`. `matmul` is ~2% behind Rust
  (faster than Blood) and remains the documented benchmark caveat; the harness
  was not rerun for this documentation pass (`node benchmarks/measure_crips.mjs
  --runs 7` reproduces/refreshes it).

Baseline commands:

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh
bash selfhost/build.sh
bash selfhost/tests/run.sh
node benchmarks/measure_crips.mjs --runs 7
```

## Implemented surface

- **Memory/ownership:** owned `Text` values carry allocation ownership; scope
  temp frames free temporary text at territorial/block scope; deterministic
  guards drop `Text`, `Cane` environments (refcounted closure environments),
  `List`/`Box`/`Bytes`/`Array`/bucketed `Map`/`Set`/`Deque`/`Arena`/`Cell`/
  `RefCell`, and `Release` blueprints. Whole-binding `put!` drops the old value
  only while its guard is alive and re-arms the guard for reinitialized/moved
  bindings. The seed borrow checker solves repeated-iteration loop move-state
  fixed points over condition/body/break/continue paths: loop moves without
  reinitialization on every path are rejected, while reinit-every-path and
  `Copy` loops are accepted. Cross-set hidden region schemes are solved to a
  fixed point across canes and impl methods and refine dependency tracking.
- **Task runtime:** stackful user-level coroutines on the work-stealing pool;
  `await` and async I/O await suspend tasks instead of blocking worker threads;
  a dedicated blocking pool handles synchronous file/TCP/stdio calls. Async
  file/TCP/UDP helpers use nonblocking I/O and cooperative cancellation/deadline
  polls that unwind and release pool slots; DNS `getaddrinfo` uses an owned
  refcounted resolver pool that discards abandoned results. The async handle
  table has generation-tagged refcounted handles, release/slot reuse, shrinking
  slot tables, and cancellation/timeout wrappers (`AsyncCancelStress.crips`
  covers worker/IO/DNS stress). Cancellation/timeouts are library-level APIs
  (`Async` jobs and `Concurrency.CancellationToken`); there is no language-level
  task cancellation propagation at `await`.
- **Unsafe surface:** `RawPtr`/`Ptr<T>` type, `ptr-null`/`from-int`/`to-int`/
  `add`/`sub`/`diff`/`eq?`/`read`/`write!`/`copy!`/`addr`/`cast`, manual
  `alloc`/`realloc`/`dealloc`, unchecked arithmetic/casts/indexing, structured
  `asm` with validated `in`/`out`/`in-out`/`clobber` operand constraints and
  template validation (native lowering plus interpreter-emulated integer
  subset), popcount/clz/ctz/byte-swap/fence intrinsics (all gated by unsafe
  context).
- **Standard library:** 30 `.crips` files including `Prelude` (29 standard sets;
  `Prelude`, `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`, `Unicode`,
  `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`, `Bitset`,
  `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Concurrency`, `Async`,
  `SmartPointers`, `Allocator`, `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader`,
  `Strings`, `Parallel`). Compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/
  `RefCell`/`Arena`, bucketed hash `Map`/`HashMap`/`OrderedMap` and
  `Set`/`HashSet`/`OrderedSet` preserving insertion order, `Deque`, fixed-length
  `Array<T,N>` with literal/constructor/indexing/cleanup support, `Iterator`
  contract with `for` over user iterators, condition variables/barriers,
  explicit atomic orderings (`Relaxed`, `Acquire`, `Release`, `AcqRel`,
  `SeqCst`), and SIMD types `F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` plus
  256-bit `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32` with constructors, splat,
  lane access/set, arithmetic, min/max, abs/neg/sqrt, fma, dot and horizontal
  reductions. Only contracts declared in `lib/` today are `Release`, `Copy`,
  `Iterator` (`Prelude`) and `Allocator` (`lib/Allocator.crips`).
- **Parity:** the interpreter mirrors native behavior for the language and
  standard-library surfaces covered by the conformance suite; known differences
  and missing coverage are listed in `docs/PARITY.md`.

## Remaining nuances (not tracked blockers; left open for other workstreams)

- `Array<T, N>` is fixed-length rather than dynamically resizable; `List`/
  `Deque` cover growable storage.
- `Map`/`Set` are bucketed hash tables preserving insertion order; the
  `HashMap`/`HashSet` aliases intentionally share insertion-ordered semantics.
- SIMD coverage is the explicit 128-bit and 256-bit families above; exotic
  target-specific intrinsics are not exposed.
- `asm` validates structured operand constraints/clobbers; the interpreter
  emulates a supported integer instruction subset and rejects other forms as
  native-only.
- Language-level task cancellation propagation is not implemented (library
  `CancellationToken`/`Async` only). Async file/TCP/UDP helpers cooperate with
  cancellation/deadline polls and unwind; DNS owned resolver requests whose
  helper is cancelled are discarded when `getaddrinfo` returns. Synchronous
  blocking syscalls use the dedicated blocking pool. Interpreter async
  UDP/DNS/TCP are native-only.
- `matmul` is ~2% behind Rust in the committed benchmark report and remains the
  documented benchmark caveat; the geomean gates pass in the committed snapshot.

## Audit caveats (open defects/gaps; NOT solved by this docs pass)

Full reproducers and severity are in `docs/SAFETY.md` §6 and `docs/PARITY.md`
§2. Summary:

1. **Closure-returned views and aggregate-stored views:** `crips check` accepts
   a closure returning `(view Text)` of a local and a record with a stored view
   field constructed from a local; native lowering fails in clang type checking
   while the interpreter returns a value. Seed `borrow.rs` does not run full
   escape/region checks on lambda bodies or aggregate-stored views.
2. **Mutable closure captures differ between seed backends:** native seed
   closures snapshot captures (mutation not visible outside), interpreter
   closures share environment cells (mutation visible); selfhost has locked
   shared cells. Do not rely on mutable captures in the seed implementation.
3. **Arithmetic parity/safety gaps:** interpreter binary `+ - * / %` does not
   overflow-check (`+ MAX 1` wraps in `--interp` but panics native); native
   inline `/` lacks `INT_MIN / -1` guard (C UB; runtime helper exists but is not
   called by codegen); native float `/` yields IEEE `inf` while interpreter
   panics on float division by zero. `docs/SPEC.md`/`docs/SAFETY.md` state the
   intended checked semantics plus these current exceptions.
4. **`static`/`const` lowering parity:** native accessors re-evaluate
   `const`/`static` initializers on each use, interpreter memoizes first use;
   avoid fresh mutable handles/side effects in `static`/`const`.
5. **Checker/language limitations:** custom `Error-From` is a checker hook with
   no conversion implementation (only `Text`→`Problem` works); orphan/local
   coherence and full generic-overlap checks are not enforced; macros have
   binder hygiene but not full free-symbol definition-site hygiene; `const`
   values are not compile-time evaluated.
6. **Test-coverage gaps:** default native test script is not ASan-instrumented
   (manual ASan+UBSan procedure documented); compiler-native smart pointer
   builtins have only native fixture coverage (no matching interpreter
   conformance test); macros have no automated native fixture; no TSan harness.
   Loop-move fixed-point coverage is present (`loop_move_*` compile-fail,
   `LoopMoves` conformance, `LoopMovesNative` native, `LoopMoveRejected`
   native_fail).
7. **Selfhost subset:** fixed point is verified, but selfhost does not cover
   full seed surface/stdlib/dynamic `(any)`/unsafe gating/async/concurrency/SIMD,
   and its README notes export visibility is not enforced there and macro
   helpers (`gensym`, text helpers) are missing.

## Notes that save time

- `progress.html` is gitignored and not part of committed history; do not rely on it.
- C compiler artifacts live under `.crips-build/` and `build/` (ignored).
- Selfhost tests live in `selfhost/tests/`; invalid cases are under `selfhost/tests/bad/` and expected outputs under `selfhost/tests/expected/`.
- Run `git status --short` before editing; keep generated temp files ignored.
- Do not commit ad-hoc probes in `.crips-build/`; use them only for local
  verification and reproduce commands in `docs/SAFETY.md`/`docs/PARITY.md`.
