# Fresh-session handoff

**Snapshot date:** 2026-12-24
**Repository:** `/home/papa/projects/crips` (worktree: this docs reconciliation branch)

## Status

The v0.2 language gaps tracked here are implemented and verified across the
Rust seed compiler, interpreter, native backend, runtime, standard library, and
tests. The earlier audit defects (loop-carried moves, closure/stored views,
arithmetic parity, static/const initialization, mutable captures, async helper
ownership, and missing sanitizer/new-feature coverage) are fixed and covered by
regression tests. The project is still **not** a complete mechanized formal
soundness/1.0 proof; remaining honest limitations are listed below and in
`docs/SPEC.md` §17, `docs/SAFETY.md` §6, and `docs/PARITY.md` §2.

Documentation artifacts for this snapshot:

- `docs/SPEC.md` — implemented language specification, with remaining limits marked.
- `docs/SAFETY.md` — engineering safety argument, assumptions, evidence, fixed
  audit findings, and remaining limitations/counterexamples.
- `docs/PARITY.md` — feature → interpreter/compile-fail/native/selfhost coverage
  matrix, gap audit, and verification recipes.
- `docs/CONFORMANCE.md` — complete test inventory/counts and sanitizer notes.
- `docs/ARCHITECTURE.md`, `docs/GUIDE.md`, `README.md`,
  `docs/plans/crips-language-plan.md` — aligned with the above and actual behaviour.
- `benchmarks/REPORT.md` and `benchmarks/out/{baseline-crips,comparison}.json` —
  current-main benchmark snapshot (all five workloads beat Blood and Rust).

## Working rules

1. **Scope: only the crips language.**
2. Finish one change end-to-end in both the interpreter and native backend.
3. Keep the selfhost bootstrap fixed point (`bash selfhost/build.sh`, stage2 = stage3 byte-identical) and all crips tests passing.
4. Speed and binary size are hard requirements: crips must beat Blood and Rust.
5. Do not claim the language is complete beyond what is implemented and tested;
   do not claim remaining gaps below or in `docs/PARITY.md`/`docs/SAFETY.md` are
   fixed unless a fix and regression tests land.

## Verified baseline

Verified in this worktree on 2026-12-24 (release seed compiler built with
`cargo build --release --manifest-path compiler/Cargo.toml`):

- Conformance: `51/51` files ok, `185` tests passed, `0` failed; compile-fail
  `54/54` cases passed; `TOTAL: 239 passed, 0 failed`.
- Native fixtures: `native sanitizer: address,undefined`; `native conformance:
  53 passed, 0 failed` (`29` fixture files plus `12` `native_fail` cases run in
  both native and interpreter modes = `24` checks; the `6` extra
  worker/pool reruns of `WorkStealing`/`AsyncIOCompletes`/`AsyncCancelStress`
  are output-checked and counted by the failure counter, not the pass total).
- Native TSan mode: `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` →
  `native sanitizer: thread`; `native conformance: 53 passed, 0 failed`.
- Selfhost: fixed point OK (`build/cripsc2.c` = `build/cripsc3.c` byte-identical,
  benchmark ~30 s in this run); tests `23 run, 48 rejected`, `0 failed`.
- Benchmarks (current-main rerun committed in `benchmarks/out/`):
  `fib` 20.20 ms / 7,080 B, `sieve` 12.71 ms / 8,304 B, `mandelbrot`
  122.63 ms / 7,904 B, `matmul` 25.05 ms / 9,576 B, `text` 36.28 ms / 8,440 B.
  Geomean `1.356×` faster than Blood 0.0.22 and `1.250×` faster than Rust
  1.100.1; binaries `10.61×` / `35.33×` smaller; compile `8.29×` / `19.46×`
  faster (crips compile `72.5–94.9 ms`). All five workloads beat both baselines
  with identical checksums; the earlier `matmul` caveat is closed.

Baseline commands:

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh          # default CRIPS_SANITIZE=address,undefined
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh   # TSan mode
bash selfhost/build.sh
bash selfhost/tests/run.sh
node benchmarks/measure_crips.mjs --runs 7
```

## Implemented surface

- **Memory/ownership:** owned `Text` values carry allocation ownership; scope
  temp frames free temporary text at territorial/block scope; deterministic
  guards drop `Text`, `Cane` environments (refcounted closure environments),
  `List`/`Box`/`Bytes`, `Array`, `Map`/`Set`/`Deque`/`Arena`/`Cell`/`RefCell`,
  and `Release` blueprints. Captured outer mutable `var`s use refcounted shared
  capture cells with recursive mutex locking in native code (atomic `put!` RHS
  updates) and refcounted shared-cell cleanup tokens in the interpreter;
  immutable `let` captures remain cloned snapshots in native code. Multiple,
  nested, returned, and spawned closures share mutations and release the final
  cell value exactly once (`MutableClosures`, `MutableClosureLeak`).
  Cross-set hidden region schemes are solved to a fixed point across canes and
  impl methods and are used to refine dependency tracking. The seed borrow
  checker runs a repeated-iteration loop-move fixed point over body fallthrough,
  `continue`, `break`, and `while`/`for` condition paths; whole-binding `put!`
  re-arms cleanup/drop guards; closure-returned and aggregate/stored views are
  validated (invalid local/take-param escapes rejected) and valid view
  parameters/fields/closure returns lower and run consistently.
- **Task runtime:** stackful user-level coroutines on the work-stealing pool;
  `await` and async I/O await suspend tasks instead of blocking worker threads;
  a dedicated blocking pool handles synchronous file/TCP/stdio calls; async
  DNS/file/TCP/UDP jobs use a generation-tagged refcounted handle table with
  cancellation/deadline wrappers, release/slot reuse, and shrinking slot tables.
  File/TCP/UDP helpers use cancellation-aware cooperative nonblocking/poll waits
  and unwind/release pool slots on cancel/deadline; DNS/hostname lookups run on
  an owned joined resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16),
  abandoned requests are reaped, and resolver workers join at shutdown (no
  detached helpers). An OS `getaddrinfo` already in progress remains
  uninterruptible while its abandoned result is discarded. Cancellation/timeouts
  are library-level APIs (`Async` jobs and `Concurrency.CancellationToken`);
  there is no language-level task cancellation propagation at `await`.
- **Unsafe surface:** `RawPtr`/`Ptr<T>` type, `ptr-null`/`from-int`/`to-int`/
  `add`/`sub`/`diff`/`eq?`/`read`/`write!`/`copy!`/`addr`/`cast`, manual
  `alloc`/`realloc`/`dealloc`, unchecked arithmetic/casts/indexing, structured
  `asm` operand clauses (`out`/`in`/`in-out`/`clobber`) with `%N` operands and
  `%%` literal escaping, constraint/place validation and interpreter emulation
  of common integer instructions (other templates native-only),
  popcount/clz/ctz/byte-swap/fence intrinsics (all gated by unsafe context).
- **Standard library:** 30 `.crips` files including `Prelude` (29 standard sets;
  `Prelude`, `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`, `Unicode`,
  `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`, `Bitset`,
  `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Concurrency`, `Async`,
  `SmartPointers`, `Allocator`, `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader`,
  `Strings`, `Parallel`). Compiler-native fixed-size generic `Array<T, N>` with
  literal/filled/new creation, bounds-checked indexing, iteration, clone/equality,
  cleanup, and compile-fail coverage; generic
  `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`
  (`Cell`/`RefCell`/`Arena`/`Deque` clone independently, `Rc`/`Arc`/`Weak`
  clone shared handles, `arena-set!` returns `Bool`),
  `Map`/`HashMap`/`OrderedMap`, `Set`/`HashSet`/`OrderedSet` (insertion-ordered
  bucketed hash tables with structural hashing/equality), `Deque`, `Iterator`
  contract with `for` over user iterators, condition variables/barriers,
  explicit atomic orderings (`Relaxed`, `Acquire`, `Release`, `AcqRel`,
  `SeqCst`), and SIMD types `F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` plus
  256-bit `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32` with constructors, splat,
  lane access/set, arithmetic, min/max, abs/neg, float-only sqrt/fma, dot and
  horizontal reductions (constant lane checks at compile time). `const`/`static`
  are lazily initialized once in both backends (native `pthread_once`
  process-lifetime storage; literal primitive consts/statics may be inlined;
  interpreter static reads deep-copy value containers while preserving shared
  handles). Sanitizer flags are supported (`--sanitize[=SPEC]` /
  `CRIPS_SANITIZE`) and the default native test script runs ASan+UBSan.
- **Parity:** the interpreter mirrors native behavior for the language and
  standard-library surfaces covered by the conformance suite; known differences
  and remaining gaps are listed in `docs/PARITY.md`.

## Remaining limitations (not claimed fixed)

- Language-level task cancellation propagation at `await` is not implemented
  (library `CancellationToken`/`Async` job cancellation only); interpreter tasks
  are eager and emulate async file jobs only; async UDP/DNS/TCP are native-only;
  OS `getaddrinfo` itself remains uninterruptible.
- Interpreter inline `asm` emulates an integer subset only; other templates are
  native-only; arbitrary `extern` canes are native-only beyond the runtime
  whitelist; aggregate pointer reads/writes are unsupported in the interpreter.
- Custom `Error-From` conversion remains a checker hook with no backend
  implementation (only `Text`→`Problem`); orphan/local coherence and full
  generic-overlap checks are not enforced; contracts have no associated types;
  no per-field/case visibility; constructors/cases share a global namespace.
- Macro hygiene is binder hygiene only, not full free-symbol definition-site
  resolution; macros remain pure and fuel-limited.
- `const`/`static` initializers are lazy runtime-once, not compile-time
  evaluated; native storage has process lifetime and no deterministic exit drop;
  avoid initialization cycles.
- Whole-program loading/checking only, no separate-compilation interface files
  (`.cripi`), import cycles are loaded once rather than diagnosed, and there is
  no cross-unit PGO.
- Selfhost is a documented subset: fixed point verified, but no full seed
  surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD; export
  visibility is not enforced in selfhost; macro helpers are a subset.
- SIMD breadth is the listed 128/256-bit families only (no exotic target
  intrinsics); allocator is a contract/arena wrapper, not a general allocator
  ABI; `Array<T, N>` length is a literal with no grow/shrink surface;
  `HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` aliases share the bucketed
  implementation.
- The safety case is an engineering argument plus tests/sanitizers, not a
  complete mechanized soundness/1.0 proof: the borrow/view checker remains an
  approximation (NLL/path/alias precision, fixed-point cap), shared mutable
  capture cells synchronize whole-variable reads/`put!` but not interior
  mutations of an enclosing collection, escaped dynamic-`any` handles fall back
  to copy semantics, and selfhost guarantees are limited to its tests/subset.

## Fixed audit findings (regression-covered)

The earlier open audit sections are resolved in current main and covered by
tests: seed loop-carried move fixed point (`LoopMoves`, compile-fail
`loop_move_*`, `native/LoopMovesNative`, `native_fail/LoopMoveRejected`),
closure/stored-view escape validation and lowering (`ViewClosureFields`,
compile-fail `closure_return_*`/`stored_view_*`), arithmetic parity and safety
(`ArithmeticStatic`, native fixture, 8 arithmetic `native_fail` cases),
`static`/`const` once initialization and shared handle identity
(`ArithmeticStatic` native/interpreter), mutable closure capture sharing and
cleanup (`MutableClosures`, `MutableClosureLeak`), tightened async helper
ownership/cancellation (file/TCP/UDP cooperative waits, owned joined DNS
resolver pool), fixed-size `Array<T,N>` (`ArrayTests`, `ArrayNative`,
`native_fail/ArrayBounds*`, compile-fail `array_*`), insertion-ordered bucketed
`Map`/`Set` (`HashCollections`, `GenericCollections` native/interpreter),
256-bit SIMD and float-only sqrt/fma (`SimdTests`, `Simd`, compile-fail
`simd_*`), structured `asm` constraints/clobbers (`AsmOperands`, `UnsafeSurface`,
compile-fail `asm_*`), compiler-native smart pointer conformance/clone semantics
and `arena-set!` (`SmartPointerBuiltins`, `GenericSmartPointers`, compile-fail
`smart_pointer_*`, `native_fail/RefCellBorrowConflict`), native macros fixture
(`native/Macros`), default ASan+UBSan instrumentation and TSan mode, and the
closed benchmark caveat (all five workloads beat both baselines).

## Notes that save time

- `progress.html` is gitignored and not part of committed history; do not rely on it.
- C compiler artifacts live under `.crips-build/` and `build/` (ignored).
- Selfhost tests live in `selfhost/tests/`; invalid cases are under `selfhost/tests/bad/` and expected outputs under `selfhost/tests/expected/`.
- Run `git status --short` before editing; keep generated temp files ignored.
- Do not commit ad-hoc probes in `.crips-build/`; use them only for local
  verification and reproduce commands in `docs/SAFETY.md`/`docs/PARITY.md`.
- Native tests run sanitizer-instrumented by default now; use
  `CRIPS_SANITIZE=none` only for an intentionally uninstrumented local run, and
  `CRIPS_SANITIZE=thread` for the TSan suite.
