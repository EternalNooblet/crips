# crips Safety Case

**Status:** engineering safety argument for the crips 1.0 implementation
snapshot, not a mechanized soundness proof. It states what the compiler and
runtime actually check, which assumptions the argument relies on, which
properties are exercised by the test suites and sanitizer/manual checks, and
which known gaps remain. See `docs/SPEC.md` for language semantics and
`docs/PARITY.md` for the feature-by-feature test matrix.

> **Bottom line:** The safe language surface (ownership/moves, views/edits,
  bounds/type checks, deterministic cleanup, Transfer/Share gates, unsafe
  gating, macro sandbox) is designed and largely implemented as a Rust-style
  safety model. A previous safe-code loop-move counterexample (native
  use-after-free) is fixed in the seed borrow checker with repeated-iteration
  move-state fixed-point analysis and regression tests (§6.1). The
  implementation is **not yet a complete soundness guarantee**: remaining
  checker/interpreter/native gaps are documented in §6. Treat it as a strong
  engineering baseline with open soundness work, not as a formally verified or
  fully sound compiler.

---

## 1. Trust model and scope

### 1.1 Components in the trusted computing base

1. **Rust seed front end** (`compiler/src/{sexpr,expand,ast,check,borrow,ty,range}.rs`)
   — assumed to implement the checks described in `docs/SPEC.md`; memory-safe
   as Rust code, but logically unverified.
2. **Interpreter** (`compiler/src/interp.rs`) — Rust memory-safe host; shares
   checker tables but has independent evaluation semantics (see `docs/PARITY.md`).
3. **Native backend and runtime** (`compiler/src/codegen.rs`,
   `compiler/src/runtime.c`) — emits C11 and links a hand-written C runtime.
   This code is **trusted** for memory safety, checked arithmetic, cleanup
   guards, task scheduling, and synchronization. It is not formally verified;
   it relies on C/LLVM semantics while the compiler emits code intended to avoid
   C undefined behaviour.
4. **clang/LLVM and system libraries** — trusted toolchain/libc/pthreads.
5. **Standard library sets** (`lib/*.crips`) — trusted wrappers around `extern`
   C runtime primitives. Safe wrappers are expected to uphold their contracts;
   their unsafe bodies are the documented unsafe boundary.
6. **Self-hosted compiler** (`selfhost/`) — independent implementation of a
   subset; its guarantees are limited to its documented checks/tests and are
   not assumed for programs relying on the full seed surface.

### 1.2 Safety properties

For **safe code** (no `unsafe` block, `unsafe-cane`, or unsafe builtin), the
intended guarantees are:

- **P1 Memory safety:** no use-after-free, dangling view/reference, double free,
  invalid read/write, or uninitialized read.
- **P2 Lifetime/view discipline:** views/edits stay valid for their checked live
  range; edits exclude conflicting reads/edits/moves; returned views point only
  into surviving inputs.
- **P3 Cleanup:** owned values and `Release` implementations are released
  deterministically in the documented order (including moves/returns/`put!`).
- **P4 Bounds and type safety:** checked indexing/slicing; exhaustive matching;
  no implicit unsafe casts; no null values; nominal types and contract tags
  check dynamically dispatched values.
- **P5 Arithmetic safety:** checked integer overflow and divide/modulo-by-zero
  (with the explicit current exceptions in §5).
- **P6 Data-race freedom:** cross-task captures/values satisfy `Transfer`/`Share`
  derivations; mutable cross-task access uses synchronized standard abstractions
  or unsafe code with documented invariants.
- **P7 Unsafe boundary:** unsafe operations are syntactically gated; safe code
  cannot directly perform raw pointer/unchecked operations, call unsafe canes,
  or execute unsafe C externs without an unsafe context. Safety then depends on
  caller obligations at that boundary.
- **P8 Macro integrity:** macro expansion terminates under fuel/depth limits,
  cannot perform I/O or access ambient state, and binder hygiene prevents
  template binders from capturing user bindings.

Panics are an explicit failure mode: abort immediately, no unwinding, no
guaranteed cleanup. Leaks are memory-safe but not desired.

---

## 2. Enforcement architecture (how the properties are checked)

### 2.1 Static checks

- **Type/contract checker (`check.rs`):** unification-based local inference;
  nominal blueprint/choice resolution; contract implementation completeness and
  default methods; `Copy` field validation and `Copy`/`Release` conflict;
  `Release` signature validation; `Transfer`/`Share` structural derivation;
  exhaustiveness and basic unreachable-arm check; `?`/Outcome checking; unsafe
  context depth; generic `where` bounds; dynamic `(any Contract)` coercion and
  return-`Self` rejection.
- **Ownership/territory checker (`borrow.rs`):** take-move marking and
  use-after-move rejection; repeated-iteration loop move-state fixed point over
  body fallthrough, continue, break, and condition paths; edit
  mutability/exclusivity checks; stored-view live conflicts with last-use
  expiry (NLL approximation); view-return escape checks for named canes/impl
  methods/returns; hidden region scheme (`view_deps`) fixed-point inference
  across canes and impl methods; spawn capture `Transfer`/`Share` validation.
- **Range analysis (`range.rs`):** proves some integer operations/loop guards
  cannot overflow so the native backend may elide checks; unproven operations
  stay checked by design (see §5 for runtime arithmetic gaps).

### 2.2 Runtime/backend enforcement

- Checked bounds in list/bytes/text/deque/map/set/arena/array/SIMD-lane accessors and
  `at`/`set-at!`/`pop!`; traps call `crips_panic` (print `panic: ...`, `abort()`).
- Deterministic drop guards (`__attribute__((cleanup(...)))`) for owning locals,
  `take` parameters, records/choices, `List`/`Box`/`Bytes`/`Text`, compiler
  containers, closure environments, and `Release` types; move marking sets a
  guard's `.alive = 0` so moved sources are not dropped again, and whole-binding
  `put!` replacement drops the old value only while alive then re-arms the
  guard for reinitialized bindings.
- Scope temp frames (`crips_tmp_push/pop`, `crips_text_adopt/escape`) track owned
  `Text` allocation headers and reclaim unadopted temporaries at block/function
  exit; overflow to caller on return is handled by `crips_text_escape_val`.
- Reference-counted closure environments (`crips_env_alloc/retain/release`)
  with generated destructors for owning captures; runtime allocation registry
  tracks `crips_xmalloc` allocations and frees leftovers in
  `crips_runtime_cleanup` at process exit (safety net, not deterministic drop
  semantics).
- Task runtime: task cores with mutex/condvar join, structured scope task-list
  cleanup joining un-awaited tasks, and a stackful `ucontext` work-stealing
  scheduler; synchronous blocking syscalls offloaded to a blocking pool; async
  file/TCP/UDP helpers use nonblocking I/O and cooperative cancellation/deadline
  polls that unwind and release slots, while DNS `getaddrinfo` runs in an owned
  refcounted resolver pool that discards abandoned results; async job table with
  generation-tagged handles and reference counts; async helper cancellation is
  stress-tested in `tests/native/AsyncCancelStress.crips`.
- Synchronization runtime: pthread mutex/rwlock/condvar/barrier, C11 atomics
  (`_Atomic`/`atomic_*`, explicit memory order mappings), channels, async helper
  pool.

---

## 3. Property-by-property argument

### 3.1 P1/P2/P3 — Ownership, views, regions, cleanup

**Argument for the checked subset:**

- `take` parameters, non-`Copy` binding moves, constructor/list/box moves,
  `put!` reinitialization, returns, and moves into spawn are tracked per
  binding. After a move the binding is unusable until `put!` reinitializes it;
  `put!` evaluates the new value, releases the old value, then stores the new
  one.
- Loop move analysis iterates each loop body to a fixed point over the carried
  move state: body fallthrough and `continue` paths feed the next iteration
  head, `break` paths feed the after-loop state, and `while` conditions are
  checked under the current head state. Moving a non-`Copy` binding in a loop
  without reinitialization on every path is rejected, while `put!`
  reinitialization on every path and `Copy` values remain accepted
  (`tests/compile_fail/loop_move_*`, `tests/conformance/LoopMoves.crips`,
  `tests/native/LoopMovesNative.crips`, `tests/native_fail/LoopMoveRejected.crips`).
- Drop guards are emitted per owning binding/parameter with an `alive` flag.
  `moved_mark_stmt` clears the source guard before a transfer; callee `take`
  parameter guards adopt the value; whole-binding `put!` only drops a live old
  value and re-arms the guard after assignment. Locals drop in reverse
  declaration order; record/choice fields drop in declaration order;
  `List`/`Box`/containers recurse. This is the mechanism behind
  `tests/conformance/DropCopy.crips` and `tests/native/DropRelease.crips`,
  `tests/native/LeakFree.crips`, `ScopeExact.crips`, and `TextClosureLeak.crips`.
- Owned `Text` values carry an allocation owner header attached to a thread-local
  temp frame. Adoption detaches from the temp frame into a guard; escapes on
  return move ownership outward; temp frames release unadopted temporaries at
  block/function exit. The interpreter mirrors observable `Release` effects with
  its own drop frames keyed by `Rc` identity to avoid duplicate release.
- View returns from named canes and impl methods are checked for escape roots
  (only `view`/`edit` input parameters may be returned, not locals or `take`
  parameters), and region schemes record contributing parameter indices. The
  whole-program fixed point (up to 64 passes) propagates schemes across sets and
  refines caller result-origin tracking; `tests/conformance/RegionInference.crips`
  and `RegionHelper.crips` exercise cross-set precision.
- Edits are rejected when a live stored view depends on the same root; last-use
  analysis expires views in a body (NLL-style). `DropCopy.crips` and the
  compile-fail tests (`edit_conflict_live_view`, `edit_immutable_var`,
  `use_after_move_take`, `return_view_of_local`, `return_view_of_take_param`)
  cover the main paths.

**Limitations / counterexamples (do not overclaim):**

- **Closure bodies / stored views.** The borrow pass checks closure bodies in a
  child scope but does not run the full view-escape/region analysis for
  closure-returned views or record fields containing views; aggregate
  construction does not propagate view roots in all cases. A closure returning
  `(view Text)` of a local is accepted by `crips check` (native build then fails
  in clang type checking; interpreter returns the value). Recorded as a gap in
  §6.2; do not treat stored views as sound in the seed compiler yet.
- **Approximate NLL / path handling.** Last-use expiry is per-body-form and
  path merging for moves/edits is conservative but incomplete; loop fixed-point
  analysis uses a monotone union over carried paths (up to 64 passes), so it is
  conservative across mutually exclusive paths and does not track per-path
  reinitialization precision beyond the branch/merge rules. Aliasing through
  contract calls outside recorded region schemes may over- or
  under-approximate origins.
- **Panic cleanup.** Cleanup guards rely on C `cleanup` attributes that do not
  run across `abort()`. The interpreter explicitly skips drop frames on panic.
  Therefore P3 holds for normal control flow, not process-abort paths.
- **Leak guarantees.** Runtime cleanup frees registered allocations at exit;
  raw `alloc` memory is not registered and must be freed by unsafe code. Some
  interpreter/native paths may rely on runtime cleanup (see §6.4).

### 3.2 P4 — Types, exhaustiveness, bounds, dynamic dispatch

**Argument:**

- The checker rejects ill-typed bindings/calls/returns/matches; match
  exhaustiveness is checked for booleans, choices, records, and nested/union
  patterns, with guarded arms excluded from coverage (conservative).
- Bounds checks are emitted for safe `at`/`set-at!`/`pop!` and runtime helpers
  check list/bytes/text/slice/arena/deque/map/set/array/SIMD-lane indices. The
  interpreter performs corresponding checks and raises `Trap::Panic`.
  `tests/conformance/Builtins.crips`, `ArrayTests.crips`,
  `GenericCollections.crips`, `HashCollections.crips`, `SimdTests.crips`, and
  native fixtures exercise normal and panic paths (including `native_fail`
  array bounds checks).
- Dynamic dispatch uses tag switches generated over concrete program types;
  a missing match panics ("no matching implementation for dynamic dispatch").
  Coercion to `(any Contract)` requires an implementation; edit writeback is
  limited to direct mutable places and cleared when a handle escapes, which is
  memory-safe (copy fallback) and tested by `AnyGeneric.crips` and
  `tests/native/AnyGeneric.crips`.
- `Copy` field validation and `Release` conflict/signature validation prevent
  the two marker abstractions from contradicting deterministic cleanup
  (`copy_noncopy_field`, `release_copy_conflict` compile-fail tests).

**Limitations:**

- Exhaustiveness does not include float/byte patterns (not in the language);
  unreachable-arm detection only catches arms after an unguarded catch-all, so
  redundant literal arms can go unreported (not unsoundness by itself because a
  runtime non-exhaustive fallback panic exists).
- Contract coherence is incomplete: duplicate exact keys are rejected, but the
  orphan/local rule and full generic-overlap coherence are not enforced; method
  names are resolved by searching contracts in a fixed order. A confused set of
  overlapping implementations could produce wrong dispatch or a compile error,
  and should be treated as outside the current checked fragment.
- Custom `Error-From`: the checker accepts an `Error-From` implementation if a
  user declares such a contract, but the backends do not call a conversion
  method; only `Text` → `Problem` is implemented in `?`. Avoid defining a
  custom `Error-From` contract in the seed compiler until this is completed.
- `const`/`static` native lowering emits accessor functions evaluated per use
  while the interpreter memoizes; fresh mutable handles in `static` differ
  between backends and must not be relied on.

### 3.3 P5 — Arithmetic safety

**Intended guarantee:** integer `+ - * / %`, unary `-`, comparisons, and
division/modulo by zero trap on overflow/zero; floats are IEEE-754 without
integer-overflow traps. `range.rs` may elide checks only when it proves safety;
otherwise checked operations remain.

**What is implemented:**

- Native codegen emits `__builtin_*_overflow` checks for `+ - *` and unary
  minus, zero checks for `/` and `%`, and traps via `crips_panic("integer
  overflow")` / `"integer division by zero"` / `"integer modulo by zero"`.
  `runtime.c` contains checked helper functions with `INT64_MIN / -1` handling;
  the interpreter's `int_result` checks its `i128` result against the integer
  width for unary minus and the many arithmetic paths, but see the gap below.
- Unsafe `unchecked-*` operations bypass checks and are gated by `unsafe`
  (§3.6).

**Limitations (verified in this audit):**

- **Interpreter binary arithmetic overflow is not checked.** `interp.rs`
  `apply_builtin` computes binary `+ - * / %` in `i128` and casts to `i64`
  without calling `int_result`; e.g. `+ 9223372036854775807 1` prints
  `-9223372036854775808` in `--interp` while native panics with integer
  overflow. This is a memory-safety-neutral but specification/parity gap and
  means the interpreter is not a reliable oracle for checked arithmetic.
- **Native `INT_MIN / -1` is not guarded in the inline division lowering**,
  despite the runtime helper guarding it. A probe `(let min -9223372036854775808)
  (/ min -1)` produced garbage in native instead of panicking (C signed
  division overflow is undefined behaviour). This is a real UB gap in native
  arithmetic safety and should be fixed by branching to a checked helper for
  `/`/`%` (or emitting an explicit `INT_MIN && -1` guard).
- **Float division parity:** native emits C `/` (IEEE result `inf` for
  `1.0 / 0.0`); the interpreter traps "float division by zero". Programs
  relying on infinity/NaN must be aware of the interpreter difference.
- `abs` on `INT_MIN`, shifts by out-of-range counts, and other C signed
  overflow edge cases are not comprehensively specified/tested; treat only the
  documented checked operations as covered.

### 3.4 P6 — Data-race freedom (`Transfer`/`Share`, tasks, syncing)

**Argument:**

- `spawn` capture checking inspects free variables of the spawned expression:
  borrowed/`view` captures require the inner type to be `Share`; moved
  non-`Copy` captures require `Transfer`. Violations are compile-time errors
  (`task_non_share`, `task_non_transfer` in `tests/compile_fail/`).
- Auto-derived classifications exclude `Rc`, `Weak`, `RefCell`, `Cell`,
  `RawPtr`, `Edit`, `Any`, `Cane` and generic parameters from `Transfer`, and
  exclude mutable containers/smart pointers/raw pointers/edits/`Task` from
  `Share`. `Arc<T>` requires `T: Transfer + Share`; `Mutex<T>`/`RwLock<T>`
  require transferable payloads for transfer, not share; `Bytes`/`Text`/SIMD/
  scalars are shareable as read-only values.
- Native task capture emits cloned/retained captures into closure environments;
  mutable cross-task state is expected to use `Concurrency` primitives backed
  by pthread locks/C11 atomics (`_Atomic`, explicit orderings, fences) or the
  compiler-native `Arc`/atomic helper functions. The runtime `crips_shared_i64`
  helpers use atomic refcounts with compare-exchange upgrade and runtime
  panics for use-after-drop/double-drop (`SmartPointersNative.crips`,
  `ConcurrencyNet.crips`, `ConcurrencyExtended.crips`, `WorkStealing.crips`,
  `AsyncIOCompletes.crips`, `AsyncCancelStress.crips`).
- Structured scope tasks are joined at block exit in native code
  (`crips_tasklist_cleanup`), preventing a spawned task from outliving stack
  captures. Task result buffers are freed on `await`; task cores are
  reference-shared and joined at shutdown.

**Assumptions and limitations:**

- Race-freedom relies on the **safety of the `lib/Concurrency.crips` /
  `lib/SmartPointers.crips` / `lib/Async.crips` wrappers and runtime C code**,
  which use `extern`/`unsafe` internally. The marker checks do not verify the
  implementation of those abstractions.
- `Transfer`/`Share` are built-in structural classifications, not user-extensible
  contracts in this snapshot; a new shared abstraction must go through the
  runtime library or be added to the trusted unsafe boundary.
- The eager interpreter does not exercise real races: spawn runs inline, channel
  receives panic rather than block, async file jobs are deterministic
  emulations, and UDP/DNS/TCP async is rejected. Concurrency claims therefore
  rest primarily on native fixtures, not interpreter tests.
- There is no checked-in ThreadSanitizer harness; `selfhost/README.md`'s
  TSan/ASan/UBSan race-freedom statement is not independently reproduced by the
  repository test scripts in this audit. The C runtime uses locks/atomics by
  construction and tests cover concurrent counters, channels, TCP, barriers, and
  task pools, but that is evidence, not proof.
- Mutable closure capture semantics differ between interpreter and native, and
  the seed backend does not implement the selfhost's locked shared-cell
  treatment for arbitrary captured `var`s; avoid relying on mutable captures in
  concurrent code in the seed implementation.
- `Share` allows `Bytes` and `Text`; these are immutable through read-only views
  by the borrow rules (writes require mutable ownership/edit), so read-only
  sharing is intended to be race-free as long as borrow rules hold. The
  closure/stored-view checker gaps in §3.1 therefore also affect the
  assumptions behind shared views.

### 3.5 P7 — Unsafe boundary

**Argument:**

- `unsafe` blocks and `unsafe-cane` bodies increment an unsafe-depth counter;
  unsafe builtins (`ptr-*`, `alloc`/`realloc`/`dealloc`, `unchecked-*`, `asm`,
  target intrinsics) and calls to unsafe canes/externs error when depth is zero
  (`unsafe_requires_block`, `unsafe_builtin_requires_block` compile-fail tests).
- Extern canes are explicitly declared with C ABI signatures and marked unsafe;
  library wrappers call them only inside `unsafe` and expose safe canes.
- Unsafe operations are documented as having caller obligations: pointer
  validity/alignment/bounds/provenance, no double free/dangling use, no data
  races through raw pointers, valid `asm` templates/operand constraints/clobber
  names and operand types, and `unchecked-at`/`unchecked-set-at!` bounds. None
  of these are dynamically checked.
- `asm` supports structured `(in "constraint" expr)`, `(out "constraint" place)`,
  `(in-out "constraint" place)`, and `(clobber "name" ...)` clauses, validates
  template operand references and constraint prefixes/output places/matching
  constraints, and lowers to native inline assembly. The interpreter emulates a
  supported instruction/constraint subset (e.g. integer `mov`/`add`/`sub`/`nop`
  forms plus operand read/writeback) and rejects unsupported assembly as
  native-only.
- Manual `alloc`/`dealloc` use raw `malloc`/`free` in native code (not the
  runtime registry) and a modeled address space in the interpreter; leaks/double
  frees are possible only under unsafe code. The interpreter's pointer model
  (`mem` map with bounds/size checks and zero-fill for out-of-range reads in
  some paths) is not a bit-exact native memory model; pointer tests are
  primarily native-backed (`UnsafeSurface.crips`, `tests/native/UnsafeSurface.crips`).

**Limitations:** Correctness of standard-library safe wrappers is trusted and
review is limited to this snapshot's tests. C ABI/type mapping in generated
`extern` declarations is trusted to clang; declaring an extern with a wrong
signature can cause UB from safe callers if the wrapper does not uphold its
contract. `ptr-addr`/pointer operations on non-scalar aggregate pointee types
have limited interpreter support.

### 3.6 P8 — Macro hygiene and compile-time sandbox

**Argument:**

- The macro expander is pure and sandboxed: a restricted syntax evaluator with
  no filesystem/network/clock/random APIs; fuel limit 100,000 steps per
  expansion and max depth 128; unknown operations error and cannot execute
  runtime code.
- Quasiquote tags template syntax with a per-expansion mark; binder forms
  (`let`/`var`, `do`/`unsafe` sequences, `cane` parameters, `for`/`match`
  patterns) alpha-rename marked binders to fresh `name#N` symbols and rewrite
  marked references, so a macro-introduced binder cannot capture call-site user
  variables. `gensym` produces explicit unique symbols.
- `tests/conformance/Macros.crips` and `examples/macros.crips` exercise basic
  expansion, template-internal binders vs a user variable of the same name,
  quasiquote splicing, and `gensym`.

**Limitations:**

- Hygiene is **binder** hygiene, not full definition-site hygiene: free
  identifiers introduced by a template keep their spelling and resolve in the
  expansion context, so a macro expanding to `(foo ...)` can be affected by a
  user `foo` at the use site. Typed `let`/`var` forms and more complex template
  binding shapes are not alpha-renamed by all sequence paths. Do not treat the
  macro system as a proof-grade hygienic macro expander.
- Macros run over syntax and can generate arbitrary code that is still subject
  to the normal type/ownership/unsafe checks after expansion; expansion happens
  before parsing/checking, so diagnostics refer to expanded source locations
  (source spans are preserved where possible).
- Fuel is reset per macro invocation, so total compile-time work is bounded per
  macro call rather than globally across a program; expansion depth limits
  recursive expansion.

### 3.7 Verifier/runtime invariants and assumptions

- **Whole-program invariant:** all sets are loaded and checked together; the
  borrow checker's region-scheme and loop move-state fixed points each use up to
  64 passes. If a fixed point does not stabilize within the cap, the last
  approximation is used; for moves this is a union over carried paths. This
  convergence cap is an implementation assumption (over-approximation is
  intended to remain conservative for dependencies/moves, but it is not formally
  proven).
- **Codegen invariant:** guards are scoped `__attribute__((cleanup))` locals
  whose lifetimes follow C block exit; `return`/`break` generation must rely on
  C cleanup execution. `take` parameters are adopted into callee guards;
  `put!` drops old values only after evaluating the new value and only while
  the old guard is alive, then re-arms the guard for the new value (in native
  code, `__nv` is built before the conditional drop/store). Text escape/adopt
  bookkeeping assumes temp-frame nesting matches lexical scopes; branches that
  statically may allocate text emit temp frames.
- **Runtime invariant:** `crips_xmalloc` registry is mutex-protected and
  freed at `crips_runtime_cleanup`; scheduler/blocking/async shutdown happens
  before registry free; task result buffers are freed once on await; generation
  tags prevent stale async handles from aliasing reused slots; runtime panics
  abort immediately.
- **Toolchain assumptions:** C11/`ucontext` pthreads on Linux, clang/LLVM
  semantics, host `USize`/`ISize` 64-bit, `-march=native` supported (with
  fallback without it), 256 KiB task stacks (deep recursion/large stack frames
  in tasks can overflow; normal recursive functions use the process stack).

---

## 4. Evidence: what the tests exercise

Baseline verified in this worktree on 2026-12-24 (release seed compiler built
with `cargo build --release --manifest-path compiler/Cargo.toml`):

| Suite / check | Command | Result |
|---|---|---|
| Interpreter conformance + compile-fail | `bash tests/run_tests.sh` | `47/47` files ok, `170` tests passed; `42/42` compile-fail; `212 passed, 0 failed` |
| Native semantic fixtures | `bash tests/run_native_tests.sh` | `30 passed, 0 failed` (24 fixture files base checks + 3 native_fail files in native and interpreter modes = 6 checks, plus 6 output-checked worker/IO/DNS reruns not counted in the passed total; see `docs/CONFORMANCE.md`) |
| Selfhost fixed point | `bash selfhost/build.sh` | stage2 = stage3 byte-identical; fixed point OK |
| Selfhost tests | `bash selfhost/tests/run.sh` | `23 run, 48 rejected, 0 failed` |
| Manual ASan+UBSan fixtures | generated C compiled with `-fsanitize=address,undefined`, `ASAN_OPTIONS=detect_leaks=1` | `LeakFree`, `TextClosureLeak`, `ScopeExact`, `LoopMovesNative`: pass/clean |
| Loop-move regressions | `tests/compile_fail/loop_move_*`, `tests/native_fail/LoopMoveRejected.crips` | rejected by `crips check` and by `crips run`/`run --interp` before execution; no native build/run |

How the evidence maps to claims:

- **Compile-fail cases** (`tests/compile_fail/`): 42 cases cover use-after-move
  (`use_after_move_take`, five `loop_move_*` loop reinitialization/break/
  continue/condition/let cases), edit immutability and live-view conflicts, view
  escape from local/take, non-exhaustive match, type/name mismatches, task
  non-Transfer/non-Share, unsafe gating (cane/builtin/asm), `Copy`/`Release`
  conflicts, `Array` length/type checks, `SIMD` family/lane/type checks, and
  `asm` constraint/operand validation.
- **Interpreter conformance** (`tests/conformance/`): covers records/choices,
  generics, contracts/defaults/bounds, Outcome/`?`, closures, loops, loop
  reinitialization/Copy/break/continue/condition paths (`LoopMoves.crips`),
  builtins, macros/hygiene, modules/imports/consts, eager tasks, unsafe
  pointers/intrinsics/asm operands, Release/Copy observable order, dynamic
  dispatch/generic impls, iterators, `Array` (`ArrayTests.crips`), bucketed
  ordered `Map`/`Set` (`HashCollections.crips`), SIMD 128/256-bit,
  smart-pointer/collections/allocator/strings/parallel APIs, async file
  emulation, stdlib sets, and cross-set region inference.
- **Native fixtures**: cover dynamic dispatch/writeback, deterministic
  `Release` order, auto-join, Copy values, loop reinitialization/cleanup
  (`LoopMovesNative.crips`; manual ASan+UBSan clean), cleanup fixtures
  (`LeakFree`, `TextClosureLeak`, `ScopeExact`; manual ASan+UBSan clean),
  concurrency primitives/TCP, smart pointers/collections/allocator, bucketed
  ordered `Map`/`Set` (`HashCollections.crips`), work stealing
  (`CRIPS_WORKERS=1/2`), async file/TCP/UDP/DNS with cancellation/release/slot
  reuse, helper unwind under `CRIPS_IO_WORKERS=1`, and `CRIPS_WORKERS`/
  `CRIPS_IO_WORKERS`/`CRIPS_DNS_WORKERS` variants (`AsyncCancelStress.crips`),
  iterators, parallel lists, SIMD 128/256-bit (`Simd.crips`), `Array`
  (`ArrayNative.crips`), structured `asm` operands (`AsmOperands.crips`), and
  unsafe surface.
- **Selfhost tests**: 23 valid programs exercise loops, records/choices,
  imports, prelude, generics/contracts/defaults/generic impls, closures
  (including lifecycle/mutable cells/list ops/record fields/view origins),
  shared tasks/task pool/auto-join, path/match/loop-fixed-point moves, NLL/view
  origins, Copy/ownership, macros, unreachable code; 48 rejected programs cover
  type/name/arity/field/break/generic/immutable/missing-contract, move
  path/arm/guard/loop/break/continue/take-view, view escapes/aliases/regions/
  stored/conditional conflicts, unreachable code, and Copy validation.
- **ASan caveat:** `tests/run_native_tests.sh` exports `ASAN_OPTIONS=...` but
  the compiler's default clang flags do **not** pass `-fsanitize=address`.
  Therefore the automated native run is not ASan-instrumented; it exercises
  observable cleanup output and the runtime registry. The manual ASan+UBSan
  builds in §4 were performed by compiling the generated `.c` with
  `-fsanitize=address,undefined` and are the source for the clean results
  above. `LeakFree`'s cleanup also benefits from `crips_runtime_cleanup`, so it
  is not a standalone proof of zero leaks.
- **Not covered by tests (visible gaps):** closure-returned views, stored views
  in blueprint fields, `INT_MIN / -1`, interpreter binary overflow,
  `static` initialization identity, custom `Error-From`, exotic target-specific
  SIMD intrinsics / unsupported assembly instruction forms, TSan/loom-style
  concurrency verification, and selfhost behavior outside its documented
  subset.

---

## 5. Explicit assumptions

1. The crips source being checked is the whole program; no separately compiled
   set/interface can inject unchecked declarations or stale region schemes.
2. The C runtime and standard-library unsafe wrappers are trusted to respect
   their documented contracts; `extern` declarations match C symbols/types.
3. Programmers obey the unsafe contract obligations in `unsafe` code and do not
   rely on unspecified C evaluation order of function arguments (the
   interpreter evaluates left-to-right; C native output does not guarantee
   order).
4. Programs avoid the known unsupported/gap areas in §6 (especially
   closure/stored views, custom `Error-From`, `static` mutable handles) until
   fixed.
5. The target platform provides the assumed sizes (64-bit `USize`/`ISize`),
   pthreads/ucontext, C11 atomics, and enough task stack (256 KiB per task).
6. Sanitizer/test evidence is empirical; Rust/LLVM/C trust bases are assumed
   bug-free for the purpose of this argument.

---

## 6. Known gaps, counterexamples, and remediation

### 6.1 Loop-carried moves (fixed; regression coverage)

A previous audit found that `borrow.rs` checked a loop body once from the
pre-loop state, so a safe program moving a non-`Copy` binding into a `take`
parameter inside a loop without reinitialization passed `crips check` and could
use-after-free/double-drop in native code. The reproducer shape was:

```scheme
(set AuditLoopMove
  (export main)
  (cane consume ((t (take Text))) -> ()
    ())
  (cane main () -> ()
    (var i 0)
    (let t (text-concat "a" "b"))
    (while (< i 2)
      (consume t)
      (put! i (+ i 1)))))
```

**Status: fixed.** The seed borrow checker now computes a repeated-iteration
move-state fixed point for `while`/`loop`/`for`: body fallthrough and
`continue` paths are merged into the next iteration head until stable (up to 64
passes), `break` exits feed the after-loop state, and `while` conditions are
re-evaluated under the carried head state. Moving a non-`Copy` binding in a loop
without `put!` reinitialization on every path is rejected with the usual
use-after-move diagnostic; reinitialization on every path and `Copy` values
remain accepted. Native whole-binding `put!` also drops the old value only when
the guard is alive and re-arms the guard after assigning the new value, so
loop-reinitialized owning values (`Text`, `Release` types, containers) clean up
correctly.

**Regression evidence:** compile-fail cases `tests/compile_fail/loop_move_no_reinit`
(the reproducer above), `loop_move_break`, `loop_move_continue`, `loop_move_let`,
and `loop_move_condition`; positive interpreter tests
`tests/conformance/LoopMoves.crips`; native fixture
`tests/native/LoopMovesNative.crips` (manual ASan+UBSan clean); and
`tests/native_fail/LoopMoveRejected.crips` proving `crips run` and
`run --interp` reject before compilation/execution.

### 6.2 Closure-returned views and stored views (checker/lowering gap)

- `crips check` accepts a closure whose return type is `(view Text)` and whose
  body returns a local `Text`; native codegen emits an incompatible C thunk and
  clang fails the build; the interpreter returns the value. The borrow checker's
  `Lambda` case does not perform `check_view_escape`.
- A record with a stored `(view Text)` field constructed from a local variable
  is accepted; native lowering fails at C type initialization for the tested
  pattern; the interpreter returns a copied value. Region/escape tracking for
  aggregate-stored views is incomplete.
- **Remediation:** run escape/region checks on lambda bodies and propagate
  stored-view dependencies through constructor/list/field operations; add
  compile-fail tests and native/interp fixtures. Document these as unsupported
  until fixed.

### 6.3 Arithmetic gaps (see §3.3)

- Interpreter binary `+ - * / %` lacks overflow checks; native `/` misses
  `INT_MIN / -1`; float division differs. Fix interpreter arithmetic to use
  checked width-aware `int_result`-style checks, route native `/`/`%` through
  checked helpers (including `INT_MIN/-1`), and align float/zero semantics or
  document them uniformly.

### 6.4 `const`/`static` lowering parity

Native accessor functions re-evaluate `const`/`static` expressions on each use
while the interpreter memoizes the first result. A `static` holding a fresh
mutable `Cell`/`Rc` therefore gets per-use identity in native code. Fix by
emitting initialized static storage or a one-time initialization path (and
define allowed constant expressions); until then avoid side-effecting
constants/statics.

### 6.5 Mutable closure captures parity

Native seed closures capture variables by cloning into an environment and treat
captured bindings as immutable snapshots; the interpreter closures share
environment cells, so `put!` inside a closure mutates the outer variable in the
interpreter but not in native output. The selfhost compiler has a different,
more complete shared-cell implementation with locking. Fix the seed backend or
explicitly reject mutable captures in the seed until parity; the SPEC marks
them unsupported.

### 6.6 Other limitations

- `Error-From` checker hook without conversion/contract implementation.
- Incomplete coherence/orphan checks and global contract-method name resolution.
- ASan not enabled in `tests/run_native_tests.sh`; default runs rely on
  observable cleanup output and the runtime registry (manual ASan+UBSan runs
  are documented above).
- Selfhost limitations/claims not fully revalidated here (subset surface;
  `selfhost/README.md` notes export visibility not enforced for its compiler).
- Language-level task cancellation propagation is still absent (library
  `CancellationToken` and `Async` cancel/timeout only); async file/TCP/UDP
  helpers now unwind cooperatively on cancel/deadline and DNS abandoned requests
  are discarded by the owned resolver pool, with stress coverage in
  `tests/native/AsyncCancelStress.crips`.
- `matmul` remains ~2% behind Rust in the committed benchmark report (see
  `benchmarks/REPORT.md`). Exotic target-specific SIMD intrinsics and
  unsupported assembly instruction forms remain outside the tested surface.
  `Array<T,N>`, bucketed ordered `Map`/`Set`, 256-bit SIMD families, and
  structured `asm` operands are implemented and tested in this worktree; see
  `docs/PARITY.md`/`docs/CONFORMANCE.md`.

---

## 7. Revision guidance

When fixing the gaps above, update this document and add regression evidence:

1. Loop move fixed-point coverage is in `tests/compile_fail/loop_move_*`,
   `tests/conformance/LoopMoves.crips`, `tests/native/LoopMovesNative.crips`,
   and `tests/native_fail/LoopMoveRejected.crips`; keep these passing.
2. Enable optional sanitizer flags in the native test harness (e.g.
   `CRIPS_ASAN=1` adding `-fsanitize=address,undefined`) so the documented ASan
   claims are reproducible by one command.
3. Add arithmetic edge-case tests (native + interpreter) for overflow,
   `INT_MIN/-1`, division/modulo by zero, and float zero division; document the
   chosen float semantics.
4. Add closure/stored-view compile-fail tests and selfhost/seed parity tests.
5. Keep this safety case honest: an engineering argument plus tests and
   sanitizer evidence is not a mechanized soundness proof.
