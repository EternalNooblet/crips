# Fresh-session handoff

**Snapshot date:** 2026-12-24
**Repository:** `/home/papa/projects/crips`

## Status

The v0.2 language gaps tracked here are implemented across the Rust seed
compiler, interpreter, native backend, runtime, standard library, and tests. The
project is still **not** a complete 1.0 implementation of every long-term idea
in the plan, and a safety/parity audit done alongside the 1.0 specification
found open defects that are **not** fixed here (see "Audit caveats" below).

Documentation artifacts for this snapshot:

- `docs/SPEC.md` — what is implemented, with known limits marked.
- `docs/SAFETY.md` — engineering safety argument, assumptions, evidence, and
  known counterexamples.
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

- Conformance: `47/47` files ok, `163` tests, compile-fail `41/41`, total
  `204 passed`, `0 failed`.
- Native fixtures: `30 passed, 0 failed` = 24 fixture files + 3 `native_fail`
  files checked in native/interpreter rejection modes (6 checks), plus 6
  output-checked reruns (`WorkStealing` workers 1/2, `AsyncIOCompletes` workers
  1/2 and workers=1 `CRIPS_IO_WORKERS=2`, `AsyncCancelStress` workers/IO/DNS=1;
  reruns are not counted in the pass total). The default suite is now
  **ASan+UBSan-instrumented** via the compiler's `--sanitize` / `CRIPS_SANITIZE`
  path; `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` runs the same
  suite under TSan and also reports `30 passed, 0 failed`.
- Selfhost: fixed point OK (`build/cripsc2.c` = `build/cripsc3.c` byte-identical,
  benchmark ~30 s, varying ~30–34 s across runs); tests `23 run, 48 rejected`,
  `0 failed`.
- Sanitizer probes: `crips run --sanitize` reproduces the open safe loop-move
  ASan `heap-use-after-free` in `crips_tmp_detach` and the open `INT_MIN / -1`
  UBSan division-overflow report; `LeakFree`, `TextClosureLeak`, `ScopeExact`
  and all other native fixtures pass cleanly under the default sanitizer run.
  TSan found and the runtime fixed a blocking-pool job teardown race and
  cross-worker task-core bookkeeping races (atomic task fields).
- Benchmarks: committed artifacts (`benchmarks/REPORT.md`,
  `benchmarks/out/*`, metadata says 7-run baseline inputs) record geomean
  `1.181x` faster than Blood 0.0.22 and `1.089x` faster than Rust 1.100.1;
  binaries `7.2–9.2 KB`; compile `75–97 ms`. `matmul` is ~2% behind Rust
  (faster than Blood) and remains the documented benchmark caveat; the harness
  was not rerun for this workstream (`node benchmarks/measure_crips.mjs
  --runs 7` reproduces/refreshes it).

Baseline commands:

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh                         # ASan+UBSan default
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh   # TSan mode
CRIPS_SANITIZE=none bash tests/run_native_tests.sh     # uninstrumented opt-out
bash selfhost/build.sh
bash selfhost/tests/run.sh
node benchmarks/measure_crips.mjs --runs 7
```

## Implemented surface

- **Memory/ownership:** owned `Text` values carry allocation ownership; scope
  temp frames free temporary text at territorial/block scope; deterministic
  guards drop `Text`, `Cane` environments (refcounted closure environments),
  `List`/`Box`/`Bytes`, `Map`/`Set`/`Deque`/`Arena`/`Cell`/`RefCell`, and
  `Release` blueprints. Cross-set hidden region schemes are solved to a fixed
  point across canes and impl methods and are used to refine dependency tracking.
  **Known checker gap:** the seed borrow checker does not run a repeated-
  iteration loop-move fixed point; see Audit caveats.
- **Task runtime:** stackful user-level coroutines on the work-stealing pool;
  `await` and async I/O await suspend tasks instead of blocking worker threads;
  a dedicated blocking pool handles synchronous file/TCP/stdio calls; async
  DNS/file/TCP/UDP jobs use a generation-tagged refcounted handle table with
  cancellation/deadline wrappers, release/slot reuse, and shrinking slot tables.
  Cancellation/timeouts are library-level APIs (`Async` jobs and
  `Concurrency.CancellationToken`); there is no language-level task cancellation
  propagation at `await`. Async file/TCP/UDP helpers use nonblocking
  cancellation/deadline-aware wait slices and DNS uses an owned refcounted
  resolver pool; `AsyncCancelStress` covers timeout/cancel/no-writer stress.
- **Unsafe surface:** `RawPtr`/`Ptr<T>` type, `ptr-null`/`from-int`/`to-int`/`add`/`sub`/`diff`/`eq?`/`read`/`write!`/`copy!`/`addr`/`cast`, manual `alloc`/`realloc`/`dealloc`, unchecked arithmetic/casts/indexing, structured `asm` templates with `(out ...)`, `(in ...)`, `(in-out ...)`, and `(clobber ...)` operands (checker-validated; interpreter models a scalar subset), popcount/clz/ctz/byte-swap/fence intrinsics (all gated by unsafe context).
- **Standard library:** 30 `.crips` files including `Prelude` (29 standard sets;
  `Prelude`, `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`, `Unicode`,
  `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`, `Bitset`,
  `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Concurrency`, `Async`,
  `SmartPointers`, `Allocator`, `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader`,
  `Strings`, `Parallel`). Compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/
  `RefCell`/`Arena`, fixed-size `Array<T,N>`, bucketed insertion-ordered
  `Map`/`HashMap`/`OrderedMap`, `Set`/`HashSet`/`OrderedSet`, `Deque`,
  `Iterator` contract with `for` over user iterators, condition
  variables/barriers, explicit atomic orderings (`Relaxed`, `Acquire`,
  `Release`, `AcqRel`, `SeqCst`), and SIMD types `F32x4`/`F64x2`/`I32x4`/
  `I64x2`/`U8x16` plus 256-bit `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32` with
  constructors, splat, lane access/set, arithmetic, min/max, abs/neg/sqrt, fma,
  dot and horizontal reductions. Only contracts declared in `lib/` today are
  `Release`, `Copy`, `Iterator` (`Prelude`) and `Allocator`
  (`lib/Allocator.crips`). Compiler-native smart pointer builtins now have
  interpreter conformance coverage in `SmartPointerBuiltins` plus expanded
  native coverage in `GenericSmartPointers`, and macros have the automated
  native fixture `Macros`.
- **Parity:** the interpreter mirrors native behavior for the language and
  standard-library surfaces covered by the conformance suite; known differences
  and missing coverage are listed in `docs/PARITY.md`.

## Remaining nuances (not tracked blockers; left open for other workstreams)

- Fixed-size `Array<T, N>` (literal length) is implemented with literals,
  `array-new`/`array-filled`, indexing/edits/views, iteration, clone/equality,
  and cleanup; it remains fixed-size by design (`List`/`Deque` for growable
  collections).
- `Map`/`Set` are bucketed hash tables with structural hash/equality helpers and
  deterministic insertion-order traversal; `HashMap`/`HashSet`/`OrderedMap`/
  `OrderedSet` remain aliases of the same semantics (not separate hash-only vs
  ordered implementations). Large-keyspace, collision, and order coverage is in
  `HashCollections`.
- SIMD coverage is the explicit 128-bit and 256-bit families listed above;
  exotic target-specific intrinsics are not exposed.
- `asm` supports structured operands/clobbers with checker validation; the
  interpreter models a scalar instruction subset and rejects unsupported forms
  as native-only. Constraint/clobber correctness remains caller obligations in
  unsafe code.
- Async file/TCP/UDP helpers use nonblocking cancellation/deadline-aware slices;
  DNS/hostname resolution uses an owned refcounted resolver pool whose
  `getaddrinfo` work cannot be interrupted once started but is refcounted,
  abandoned by cancelled/timed-out callers, and joined at shutdown. Scheduler
  workers are never blocked. Synchronous blocking syscalls still use the
  dedicated blocking pool. Language-level task cancellation propagation is not
  implemented, and interpreter async UDP/DNS/TCP are native-only.
- `matmul` is ~2% behind Rust in the committed benchmark report and remains the
  documented benchmark caveat; the geomean gates pass in the committed snapshot.

## Audit caveats (open defects/gaps; test-coverage gaps resolved below)

Full reproducers and severity are in `docs/SAFETY.md` §6 and `docs/PARITY.md`
§2.3. Summary:

1. **Seed borrow checker loop-carried move gap (memory safety):** a safe program
   moving a non-`Copy` binding into a `take` parameter in a loop without
   reinitialization passes `crips check`; native code then performs a heap
   use-after-free/double-drop (reproducible with `crips run --sanitize` on the
   probe in `docs/SAFETY.md` §6.1; confirmed by ASan). Selfhost implements the
   repeated-iteration fixed point and rejects such cases for its subset; seed
   `borrow.rs` needs the same fix plus compile-fail/native regression tests.
2. **Closure-returned views and aggregate-stored views:** `crips check` accepts
   a closure returning `(view Text)` of a local and a record with a stored view
   field constructed from a local; native lowering fails in clang type checking
   while the interpreter returns a value. Seed `borrow.rs` does not run full
   escape/region checks on lambda bodies or aggregate-stored views.
3. **Mutable closure captures differ between seed backends:** native seed
   closures snapshot captures (mutation not visible outside), interpreter
   closures share environment cells (mutation visible); selfhost has locked
   shared cells. Do not rely on mutable captures in the seed implementation.
4. **Arithmetic parity/safety gaps:** interpreter binary `+ - * / %` does not
   overflow-check (`+ MAX 1` wraps in `--interp` but panics native); native
   inline `/` lacks `INT_MIN / -1` guard (C UB; runtime helper exists but is not
   called by codegen); native float `/` yields IEEE `inf` while interpreter
   panics on float division by zero. `docs/SPEC.md`/`docs/SAFETY.md` state the
   intended checked semantics plus these current exceptions.
5. **`static`/`const` lowering parity:** native accessors re-evaluate
   `const`/`static` initializers on each use, interpreter memoizes first use;
   avoid fresh mutable handles/side effects in `static`/`const`.
6. **Checker/language limitations:** custom `Error-From` is a checker hook with
   no conversion implementation (only `Text`→`Problem` works); orphan/local
   coherence and full generic-overlap checks are not enforced; macros have
   binder hygiene but not full free-symbol definition-site hygiene; `const`
   values are not compile-time evaluated.
7. **Test coverage (updated, no longer a gap):** default
   `tests/run_native_tests.sh` runs ASan+UBSan instrumentation; a TSan mode is
   available via `CRIPS_SANITIZE=thread` (`30 passed, 0 failed` in both modes).
   Compiler-native smart pointer builtins have interpreter conformance +
   expanded native parity coverage (`SmartPointerBuiltins`,
   `GenericSmartPointers`); adding them uncovered and fixed an interpreter clone
   aliasing bug for `Cell`/`RefCell`/`Arena`/`Deque` and a native `arena-set!`
   value-return codegen bug. Macros now have an automated native fixture
   (`tests/native/Macros.crips`). TSan also caught and fixed cross-worker
   task-core bookkeeping races (atomic task fields). Sanitizer fiber caveats
   (`makecontext`/`swapcontext`; no TSan fiber annotations) remain, and
   sanitizer runs reproduce the open loop-move UAF and `INT_MIN / -1` UB.
8. **Selfhost subset:** fixed point is verified, but selfhost does not cover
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
