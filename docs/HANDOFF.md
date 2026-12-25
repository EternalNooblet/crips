# Fresh-session handoff

**Snapshot date:** 2026-12-24
**Repository:** `/home/papa/projects/crips`

## Status

The v0.2 language gaps tracked here are implemented across the Rust seed
compiler, interpreter, native backend, runtime, standard library, and tests. The
project is still **not** a complete 1.0 implementation of every long-term idea
in the plan, and a safety/parity audit done alongside the 1.0 specification
found open defects that remain listed in "Audit caveats" below. The audited
checked-arithmetic and `static`/`const` initialization parity gaps have since
been fixed with conformance/native regressions.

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

- Conformance: `47/47` files ok, `162` tests, compile-fail `37/37`, total
  `199 passed`, `0 failed`.
- Native fixtures: `44` checks passed across `24` fixture files and `10`
  `native_fail` files run in both native/interpreter modes, plus `6`
  output-checked reruns of `WorkStealing.crips`, `AsyncIOCompletes.crips` under
  alternate `CRIPS_WORKERS`/`CRIPS_IO_WORKERS` settings, and
  `AsyncCancelStress.crips` (the script does not count reruns in the base `44
  passed, 0 failed`).
- Selfhost: fixed point OK (`build/cripsc2.c` = `build/cripsc3.c` byte-identical,
  benchmark ~30.5 s in this run); tests `23 run, 48 rejected`, `0 failed`.
- Manual ASan+UBSan builds of generated C for `LeakFree`, `TextClosureLeak`,
  `ScopeExact`, `ArithmeticStatic`, `GenericSmartPointers` passed cleanly with
  `ASAN_OPTIONS=detect_leaks=1`. The default `tests/run_native_tests.sh` is
  **not** sanitizer-instrumented (it only sets `ASAN_OPTIONS`); see
  `docs/SAFETY.md`/`docs/PARITY.md`.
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
  File/TCP/UDP helpers poll nonblockingly and unwind promptly on cancel/deadline;
  DNS helpers abandon an owned refcounted resolver request so they return
  promptly while the uninterruptible `getaddrinfo` worker finishes or is joined
  at shutdown. Cancellation/timeouts are library-level APIs (`Async` jobs and
  `Concurrency.CancellationToken`); there is no language-level task cancellation
  propagation at `await`.
- **Unsafe surface:** `RawPtr`/`Ptr<T>` type, `ptr-null`/`from-int`/`to-int`/`add`/`sub`/`diff`/`eq?`/`read`/`write!`/`copy!`/`addr`/`cast`, manual `alloc`/`realloc`/`dealloc`, unchecked arithmetic/casts/indexing, structured inline `asm` templates with `in`/`out`/`in-out` operand constraints and `clobber` clauses, popcount/clz/ctz/byte-swap/fence intrinsics (all gated by unsafe context). The interpreter simulates a subset of integer asm instructions and rejects others as native-only.
- **Arithmetic/static:** checked `+ - * / %` and unary `-` across all fixed integer widths in both interpreter and native (overflow/zero traps including `INT_MIN / -1`; `INT_MIN % -1` = 0), IEEE-754 float division in both, and once-only lazy `const`/`static` initialization with matching shared-handle identity (native `pthread_once` static storage, process-lifetime text/temp parking, refcounted `Cell`/`RefCell`).
- **Standard library:** 30 `.crips` files including `Prelude` (29 standard sets;
  `Prelude`, `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`, `Unicode`,
  `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`, `Bitset`,
  `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Concurrency`, `Async`,
  `SmartPointers`, `Allocator`, `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader`,
  `Strings`, `Parallel`). Compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/
  `RefCell`/`Arena`, `Map`/`HashMap`/`OrderedMap`, `Set`/`HashSet`/`OrderedSet`
  (bucketed hash tables preserving deterministic insertion order; aliases share
  the implementation), `Deque`, fixed-size `Array<T,N>`, `Iterator` contract
  with `for` over user iterators, condition variables/barriers, explicit atomic
  orderings (`Relaxed`, `Acquire`, `Release`, `AcqRel`, `SeqCst`), and SIMD
  128-bit types `F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` plus 256-bit types
  `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32` with constructors, splat, lane
  access/set, arithmetic, min/max, abs/neg/sqrt, fma, dot and horizontal
  reductions. Only contracts declared in `lib/` today are `Release`, `Copy`,
  `Iterator` (`Prelude`) and `Allocator` (`lib/Allocator.crips`).
- **Parity:** the interpreter mirrors native behavior for the language and
  standard-library surfaces covered by the conformance suite, including checked
  arithmetic, float division, and `const`/`static` first-use initialization;
  known remaining differences and missing coverage are listed in
  `docs/PARITY.md`.

## Remaining nuances (not tracked blockers; left open for other workstreams)

- `Array<T, N>` is fixed-size with a literal length `N` and working
  constructors/operations (`array`, `array-filled`, `array-new`, `len`/`at`/
  `set-at!`, iteration, clone/equality, cleanup); it has no grow/shrink surface
  (use `List`/`Deque`).
- `Map`/`Set` use bucketed hash tables with deterministic insertion-order links;
  `HashMap`/`HashSet`/`OrderedMap`/`OrderedSet` aliases share that implementation
  and semantics (no separate ordered-tree variant).
- SIMD coverage includes the explicit 128-bit and 256-bit families above;
  exotic target-specific intrinsics are not exposed.
- `asm` templates accept structured operand constraints (`in`/`out`/`in-out`)
  and `clobber` clauses with `%N` template operands; the interpreter simulates
  a subset of integer instructions and rejects unsupported assembly as
  native-only.
- Async file/TCP/UDP helpers poll nonblockingly and unwind promptly on
  cancel/deadline, releasing slots; DNS helpers abandon an owned refcounted
  resolver request so cancellation/deadline returns promptly while the
  uninterruptible `getaddrinfo` worker may finish later (joined at shutdown).
  Scheduler workers are never blocked; synchronous blocking syscalls run on the
  dedicated blocking pool. Interpreter async UDP/DNS/TCP are native-only.
- `matmul` is ~2% behind Rust in the committed benchmark report and remains the
  documented benchmark caveat; the geomean gates pass in the committed snapshot.

## Resolved audit gaps (fixed with regressions)

- **Checked arithmetic parity/safety:** interpreter binary `+ - * / %` and
  unary `-` now width-aware overflow/zero check and trap with native's messages;
  native `/` and `%` guard signed `MIN / -1` for all integer widths (no C UB;
  `/` traps `"integer overflow"`, `%` returns 0); float division is IEEE-754 in
  both backends. Tests: `tests/conformance/ArithmeticStatic.crips`,
  `tests/native/ArithmeticStatic.crips` (+`.expected`), and eight
  `tests/native_fail/Arithmetic*.crips` cases run in native+interp modes.
- **`static`/`const` lowering parity:** both backends lazily initialize once on
  first use; native uses `pthread_once` static storage with process-lifetime
  text/temp parking and reference-counted `Cell`/`RefCell` handles; side-effect
  and shared-identity tests are in `ArithmeticStatic`.
- **Other feature updates reflected in docs:** fixed-size `Array<T,N>` surface,
  bucketed insertion-order `Map`/`Set` with `Hash`/`Ordered` aliases,
  128-bit+256-bit explicit SIMD families, structured `asm` operand
  constraints/clobbers (subset interpreter simulator), and tightened async
  cancellation (file/TCP/UDP poll loops unwind promptly; DNS owned resolver
  requests abandoned and joined at shutdown).

## Audit caveats (remaining open defects/gaps; NOT solved by this docs pass)

Full reproducers and severity are in `docs/SAFETY.md` §6 and `docs/PARITY.md`
§2.3. Summary:

1. **Seed borrow checker loop-carried move gap (memory safety):** a safe program
   moving a non-`Copy` binding into a `take` parameter in a loop without
   reinitialization passes `crips check`; native code then performs a heap
   use-after-free/double-drop (confirmed by manual ASan build on a local probe;
   reproducer in `docs/SAFETY.md` §6.1). Selfhost implements the repeated-
   iteration fixed point and rejects such cases for its subset; seed `borrow.rs`
   needs the same fix plus compile-fail/native regression tests.
2. **Closure-returned views and aggregate-stored views:** `crips check` accepts
   a closure returning `(view Text)` of a local and a record with a stored view
   field constructed from a local; native lowering fails in clang type checking
   while the interpreter returns a value. Seed `borrow.rs` does not run full
   escape/region checks on lambda bodies or aggregate-stored views.
3. **Mutable closure captures differ between seed backends:** native seed
   closures snapshot captures (mutation not visible outside), interpreter
   closures share environment cells (mutation visible); selfhost has locked
   shared cells. Do not rely on mutable captures in the seed implementation.
4. **Arithmetic/static edge caveats:** checked `+ - * / %` and unary `-` and
   `const`/`static` first-use init now match; remaining arithmetic edges
   (`abs(INT_MIN)`, shifts/bitwise C signed edges) are not comprehensively
   specified/tested, and `const`/`static` initializers are not compile-time
   folded/restricted and static storage is not deterministically dropped.
5. **Checker/language limitations:** custom `Error-From` is a checker hook with
   no conversion implementation (only `Text`→`Problem` works); orphan/local
   coherence and full generic-overlap checks are not enforced; macros have
   binder hygiene but not full free-symbol definition-site hygiene.
6. **Test-coverage gaps:** default native test script is not ASan-instrumented
   (manual ASan+UBSan procedure documented); compiler-native smart pointer
   builtins have only native fixture coverage (no matching interpreter
   conformance test); macros have no automated native fixture; no TSan harness.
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
