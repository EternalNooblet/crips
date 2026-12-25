# crips Safety Case

**Status:** engineering safety argument for the current crips implementation
snapshot, not a mechanized soundness proof. It states what the compiler and
runtime actually check, which assumptions the argument relies on, which
properties are exercised by the test suites and sanitizer runs, which earlier
audit findings are now fixed and regression-tested, and which known gaps remain.
See `docs/SPEC.md` for language semantics and `docs/PARITY.md` for the
feature-by-feature test matrix.

> **Bottom line:** The safe language surface (ownership/moves, views/edits,
> bounds/type checks, deterministic cleanup, Transfer/Share gates, unsafe
> gating, macro sandbox) is designed and implemented as a Rust-style safety
> model. The earlier audit counterexamples (notably safe loop-carried moves,
> closure/stored-view escapes, arithmetic gaps, `static` re-evaluation, detached
> async helpers, mutable-capture divergence, and non-sanitized native tests)
> are fixed and covered by regressions. This is still **not a complete
> mechanized formal soundness or 1.0 proof**: the borrow/view checker remains an
> engineering approximation with documented limits, and sanitizer/test evidence
> is empirical. Treat the implementation as a strong engineering baseline with
> remaining known limitations recorded in §6, not as a formally verified or
> fully sound compiler.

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
   guards, task scheduling, async helpers, and synchronization. It is not
   formally verified; it relies on C/LLVM semantics while the compiler emits
   code intended to avoid C undefined behaviour.
4. **clang/LLVM and system libraries** — trusted toolchain/libc/pthreads.
5. **Standard library sets** (`lib/*.crips`) — trusted wrappers around `extern`
   C runtime primitives. Safe wrappers are expected to uphold their contracts;
   their unsafe bodies are the documented unsafe boundary.
6. **Self-hosted compiler** (`selfhost/`) — independent implementation of a
   documented subset; its guarantees are limited to its documented checks/tests
   and are not assumed for programs relying on the full seed surface.

### 1.2 Safety properties

For **safe code** (no `unsafe` block, `unsafe-cane`, or unsafe builtin), the
intended guarantees are:

- **P1 Memory safety:** no use-after-free, dangling view/reference, double free,
  invalid read/write, or uninitialized read.
- **P2 Lifetime/view discipline:** views/edits stay valid for their checked live
  range; edits exclude conflicting reads/edits/moves; returned views point only
  into surviving inputs (including closure-returned and stored views).
- **P3 Cleanup:** owned values and `Release` implementations are released
  deterministically in the documented order (including moves/returns/`put!` and
  whole-binding `put!` re-arming).
- **P4 Bounds and type safety:** checked indexing/slicing; exhaustive matching;
  no implicit unsafe casts; no null values; nominal types and contract tags
  check dynamically dispatched values.
- **P5 Arithmetic safety:** checked width-aware integer overflow and
  divide/modulo-by-zero (including signed `MIN/-1` without UB); IEEE-754 float
  division in both backends (§3.3).
- **P6 Data-race freedom:** cross-task captures/values satisfy `Transfer`/`Share`
  derivations (including `put!`-only captures); mutable cross-task access uses
  synchronized standard abstractions, shared locked capture cells for
  whole-variable updates, or unsafe code with documented invariants.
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
  return-`Self` rejection; fixed-size `Array<T,N>` arity/length/type validation;
  compiler-native smart-pointer/collection type checks; SIMD family/lane/domain
  checks (including compile-time constant lane bounds); structured inline `asm`
  template/operand/constraint/clobber validation.
- **Ownership/territory checker (`borrow.rs`):** take-move marking and
  use-after-move rejection; repeated-iteration loop-move fixed point over body
  fallthrough/`continue`/`break` and `while`/`for` condition paths; edit
  mutability/exclusivity checks; stored-view live conflicts with last-use expiry
  (NLL approximation); view-return escape checks for named canes/impl
  methods/returns, lambda/closure view returns, and aggregate/stored view roots;
  hidden region scheme (`view_deps`) fixed-point inference across canes and impl
  methods; spawn capture `Transfer`/`Share` validation including captures that
  appear only as `put!` targets. Whole-binding `put!` reinitializes/re-arms
  cleanup bookkeeping.
- **Range analysis (`range.rs`):** proves some integer operations/loop guards
  cannot overflow so the native backend may elide checks; unproven operations
  stay checked by design (§3.3).

### 2.2 Runtime/backend enforcement

- Checked bounds in list/bytes/text/deque/map/set/arena/array/SIMD-lane
  accessors and `at`/`set-at!`/`pop!`; traps call `crips_panic` (print
  `panic: ...`, `abort()`). Compile-time and native_fail tests exercise normal
  and rejection paths.
- Width-aware checked arithmetic in both backends: native uses
  `__builtin_*_overflow`, zero checks, and signed `MIN/-1` guards for all
  widths; the interpreter uses width-aware `i128` checked operations. Signed
  `% MIN -1` returns 0 without UB; signed `/ MIN -1` traps; float division is
  IEEE-754 in both backends.
- Deterministic drop guards (`__attribute__((cleanup(...)))`) for owning locals,
  `take` parameters, records/choices, `List`/`Box`/`Bytes`/`Text`, compiler
  containers, closure environments, and `Release` types; move marking sets a
  guard's `.alive = 0` so moved sources are not dropped again. Whole-binding
  `put!` sets `.alive = 1` after replacing/reinitializing; field `put!` drops the
  old value after evaluating the new one.
- Scope temp frames (`crips_tmp_push/pop`, `crips_text_adopt/escape`) track owned
  `Text` allocation headers and reclaim unadopted temporaries at block/function
  exit; overflow to caller on return is handled by `crips_text_escape_val`.
- Reference-counted closure environments (`crips_env_alloc/retain/release`)
  with generated destructors for owning captures; captured outer mutable `var`
  bindings are heap-boxed into shared capture cells (`crips_cell_alloc`,
  atomic refcount + recursive mutex) captured with `crips_cell_retain` and
  released by closure environments/local cleanup guards. Reads and whole-
  variable `put!` lock the cell, and `put!` evaluates its RHS under the
  recursive lock so `put! n (+ n 1)` is atomic across tasks. The interpreter
  models the same shared cells with refcounted cleanup tokens that queue the
  final value release when the last closure/owner goes away. Runtime allocation
  registry tracks `crips_xmalloc` allocations and frees leftovers in
  `crips_runtime_cleanup` at process exit (safety net, not deterministic drop
  semantics).
- `static`/`const` native lowering uses `pthread_once` process-lifetime storage
  with shared handle identity preserved (literal primitive consts/statics may be
  inlined); interpreter memoizes first use and deep-copies value containers
  while preserving shared handles. This gives one-time lazy initialization, not
  compile-time evaluation or deterministic process-exit drop.
- Task runtime: task cores with mutex/condvar join, structured scope task-list
  cleanup joining un-awaited tasks, and a stackful `ucontext` work-stealing
  scheduler; synchronous blocking syscalls offloaded to a blocking pool;
  async job table with generation-tagged handles and reference counts.
  File/TCP/UDP helpers use cancellation-aware cooperative nonblocking/poll waits;
  DNS/hostname lookups use an owned joined resolver pool (`CRIPS_DNS_WORKERS`
  default 4, max 16), abandoned requests are reaped, and resolver workers join
  at shutdown (no detached helpers). An OS `getaddrinfo` already running remains
  uninterruptible while its abandoned result is discarded.
- Synchronization runtime: pthread mutex/rwlock/condvar/barrier, C11 atomics
  (`_Atomic`/`atomic_*`, explicit memory order mappings), channels, async helper
  pool.
- Sanitizer tooling: compiler native `run`/`build` accept `--sanitize[=SPEC]`
  and `CRIPS_SANITIZE`; `tests/run_native_tests.sh` defaults to
  `address,undefined` (ASan+UBSan with leak detection), and
  `CRIPS_SANITIZE=thread` provides a TSan mode.

---

## 3. Property-by-property argument

### 3.1 P1/P2/P3 — Ownership, views, regions, cleanup

**Argument for the checked subset:**

- `take` parameters, non-`Copy` binding moves, constructor/list/box moves,
  `put!` reinitialization, returns, and moves into spawn are tracked per
  binding. After a move the binding is unusable until `put!` reinitializes it;
  `put!` evaluates the new value, releases the old value, then stores the new
  one.
- Loop move analysis runs a repeated-iteration fixed point: carried moves merge
  from body fallthrough, `continue`, `break`, and `while`/`for` condition paths
  into the loop-head state until stable (64-pass cap). Unreinitialized takes
  that would read/move on a later iteration are rejected (`LoopMoves` and
  compile-fail `loop_move_*`; `native_fail/LoopMoveRejected`), while
  reinitialization before use and across branches/loops is accepted
  (`LoopMovesNative`).
- Whole-binding `put!` re-arms the drop/cleanup guard after move or replacement;
  the interpreter clears the moved/dead marker on the binding.
- Drop guards are emitted per owning binding/parameter with an `alive` flag.
  `moved_mark_stmt` clears the source guard before a transfer; callee `take`
  parameter guards adopt the value. Locals drop in reverse declaration order;
  record/choice fields drop in declaration order; `List`/`Box`/containers
  recurse. Shared mutable capture cells release their stored value once when
  the last owner/closure cell reference drops; `MutableClosureLeak` covers
  captured `Release` values, loop-local captured cells, returned closures, and
  mutable Text captures. `tests/conformance/DropCopy.crips`,
  `tests/native/DropRelease.crips`, `tests/native/LeakFree.crips`,
  `ScopeExact.crips`, `TextClosureLeak.crips`, `MutableClosures.crips`, and
  `MutableClosureLeak.crips` exercise cleanup.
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
- Closure-returned views and aggregate/stored views are validated: a closure
  returning a view of a local/alias/`take` parameter is rejected
  (`closure_return_view_alias`, `closure_return_view_of_local`,
  `closure_return_view_take_param`), and storing a view of a local/`take`
  parameter in a blueprint field/choice or through field `put!` is rejected
  (`stored_view_choice_local`, `stored_view_field_local`,
  `stored_view_field_put_local`, `stored_view_field_take_param`). Valid view
  parameters, stored view fields/`put!`, closure view parameters/captures/fields,
  and view lists lower and run consistently in both backends
  (`ViewClosureFields` conformance and native fixture). Region/view-origin
  tracking propagates through fields, constructors, closures, and lists.
- Edits are rejected when a live stored view depends on the same root; last-use
  analysis expires views in a body (NLL-style). `DropCopy.crips` and the
  compile-fail tests (`edit_conflict_live_view`, `edit_immutable_var`,
  `use_after_move_take`, `return_view_of_local`, `return_view_of_take_param`)
  cover the main paths.

**Limitations / approximations (do not overclaim):**

- **Approximate NLL / path / alias handling.** Last-use expiry is per-body-form
  and path merging for moves/edits/views is approximate; aliasing through
  contract calls outside recorded region schemes or complex helper chains may
  over- or under-approximate origins. The loop-move and closure/stored-view
  defects from the earlier audit are fixed with regressions, but the checker is
  still an engineering implementation, not a mechanically verified region
  calculus.
- **Fixed-point cap.** Hidden region schemes and loop move sets run to a fixed
  point with a 64-pass cap; if the cap is hit the last approximation is used
  (intended conservative, but not formally proven).
- **Panic cleanup.** Cleanup guards rely on C `cleanup` attributes that do not
  run across `abort()`. The interpreter explicitly skips drop frames on panic.
  Therefore P3 holds for normal control flow, not process-abort paths.
- **Leak guarantees.** Runtime cleanup frees registered allocations at exit;
  raw `alloc` memory is not registered and must be freed by unsafe code. Some
  interpreter/native paths may rely on runtime cleanup (the `LeakFree` fixture
  still has `crips_runtime_cleanup` as a safety net at process exit).
- **Call-order assumption.** Programs must not rely on C's unspecified function
  argument evaluation order where observable; the interpreter evaluates
  left-to-right while generated C does not guarantee that order beyond source
  sequencing.

### 3.2 P4 — Types, exhaustiveness, bounds, dynamic dispatch

**Argument:**

- The checker rejects ill-typed bindings/calls/returns/matches; match
  exhaustiveness is checked for booleans, choices, records, and nested/union
  patterns, with guarded arms excluded from coverage (conservative).
- Bounds checks are emitted for safe `at`/`set-at!`/`pop!` and runtime helpers
  check list/bytes/text/slice/arena/deque/map/set/array/SIMD-lane indices. The
  interpreter performs corresponding checks and raises `Trap::Panic`.
  `tests/conformance/Builtins.crips`, `ArrayTests.crips`,
  `GenericCollections.crips`, `HashCollections.crips`, `SmartPointerBuiltins.crips`,
  `SimdTests.crips`, and native/native_fail fixtures exercise normal and panic
  paths (`ArrayBoundsRead`, `ArrayBoundsWrite`, `RefCellBorrowConflict`,
  arithmetic traps).
- Dynamic dispatch uses tag switches generated over concrete program types;
  a missing match panics ("no matching implementation for dynamic dispatch").
  Coercion to `(any Contract)` requires an implementation; edit writeback is
  limited to direct mutable places and cleared when a handle escapes, which is
  memory-safe (copy fallback) and tested by `AnyGeneric.crips` and
  `tests/native/AnyGeneric.crips`.
- `Copy` field validation and `Release` conflict/signature validation prevent
  the two marker abstractions from contradicting deterministic cleanup
  (`copy_noncopy_field`, `release_copy_conflict` compile-fail tests).
- Fixed-size `Array<T,N>` enforces compile-time literal length/arity/element
  type and emits checked indexing with unsafe unchecked variants; map/set/
  smart-pointer operations enforce element/cell/refcell types; SIMD families,
  lane counts/types and constant lane bounds are checked at compile time with
  runtime bounds checks for dynamic indices.

**Limitations:**

- Exhaustiveness does not include float/byte patterns (not in the language);
  unreachable-arm detection only catches arms after an unguarded catch-all, so
  redundant literal arms can go unreported (not unsoundness by itself because a
  runtime non-exhaustive fallback panic exists).
- Contract coherence is incomplete: duplicate exact keys are rejected, but the
  orphan/local rule and full generic-overlap coherence are not enforced; method
  names are resolved by searching contracts in a fixed order. A confused set of
  overlapping implementations could produce wrong dispatch or a compile error,
  and should be treated as outside the current checked fragment. Contracts have
  no associated types; fields/cases have no visibility modifiers and
  constructors/cases share a global namespace.
- Custom `Error-From`: the checker accepts an `Error-From` implementation if a
  user declares such a contract, but the backends do not call a conversion
  method; only `Text` → `Problem` is implemented in `?`. Avoid defining a
  custom `Error-From` contract in the seed compiler until this is completed.
- `const`/`static` initializers are ordinary expressions initialized lazily once
  on first use in both backends (not compile-time evaluated). Native storage has
  process lifetime and no deterministic exit drop; avoid initialization cycles
  or relying on compile-time evaluation.

### 3.3 P5 — Arithmetic safety

**Intended guarantee:** integer `+ - * / %`, unary `-`, comparisons, and
division/modulo by zero trap on overflow/zero; floats are IEEE-754 without
integer-overflow traps. `range.rs` may elide checks only when it proves safety;
otherwise checked operations remain.

**What is implemented:**

- Native codegen emits `__builtin_*_overflow` checks for `+ - *` and unary
  minus, zero checks for `/` and `%`, and width-specific signed `MIN/-1` guards
  for every signed width: `/ MIN -1` traps via
  `crips_panic("integer overflow")`; `% MIN -1` returns 0 without C UB.
  `runtime.c` checked helpers also guard `INT64_MIN / -1`.
- The interpreter computes width-aware `int_operand` values and checks
  `int_width_fits` after unary/binary operations, traps on div/mod zero, traps
  on signed `MIN / -1`, and returns 0 for signed `MIN % -1`. It handles
  `i8`/`i16`/`i32`/`i64`/`isize`/unsigned widths as well as `Int`.
- Float division is IEEE-754 in both backends (`/ 1.0 0.0` → `inf`,
  `-1.0 / 0.0` → `-inf`, `0.0 / 0.0` → `NaN`); both evaluate `NaN != NaN`.
- Unsafe `unchecked-*` operations bypass checks and are gated by `unsafe`
  (§3.5).
- Regression evidence: `tests/conformance/ArithmeticStatic.crips`,
  `tests/native/ArithmeticStatic.crips`, and native_fail cases
  `ArithmeticAddOverflow`, `ArithmeticSubOverflow`, `ArithmeticMulOverflow`,
  `ArithmeticUnaryOverflow`, `ArithmeticDivZero`, `ArithmeticModZero`,
  `ArithmeticIntMinDivNeg1`, `ArithmeticIntMinDivNeg1Narrow` (all run in native
  and interpreter modes).

**Limitations:**

- `abs` on signed `MIN`, shifts by out-of-range counts, and other C signed
  overflow edge cases are not comprehensively specified/tested; treat only the
  documented checked operations as covered.
- Range-analysis check elision is trusted as part of the compiler front end;
  unproven operations remain checked.

### 3.4 P6 — Data-race freedom (`Transfer`/`Share`, tasks, syncing)

**Argument:**

- `spawn` capture checking inspects free variables of the spawned expression,
  including captures that only appear as `put!` targets: borrowed/`view`
  captures require the inner type to be `Share`; moved non-`Copy` captures
  require `Transfer`. Violations are compile-time errors (`task_non_share`,
  `task_non_transfer`, `task_mut_non_transfer` in `tests/compile_fail/`).
- Auto-derived classifications exclude `Rc`, `Weak`, `RefCell`, `Cell`,
  `RawPtr`, `Edit`, `Any`, `Cane` and generic parameters from `Transfer`, and
  exclude mutable containers/smart pointers/raw pointers/edits/`Task` from
  `Share`. `Arc<T>` requires `T: Transfer + Share`; `Mutex<T>`/`RwLock<T>`
  require transferable payloads for transfer, not share; `Bytes`/`Text`/SIMD/
  scalars are shareable as read-only values.
- Native task capture emits cloned/retained captures into closure environments;
  captured mutable `var`s share refcounted locked cells whose whole-variable
  reads/`put!` are synchronized across tasks (including `put! x (+ x 1)` under
  the recursive lock). Mutable cross-task state beyond those cells is expected
  to use `Concurrency` primitives backed by pthread locks/C11 atomics
  (`_Atomic`, explicit orderings, fences) or the compiler-native `Arc`/atomic
  helper functions. The runtime `crips_shared_i64` helpers use atomic refcounts
  with compare-exchange upgrade and runtime panics for use-after-drop/double-drop
  (`SmartPointersNative.crips`, `ConcurrencyNet.crips`,
  `ConcurrencyExtended.crips`, `WorkStealing.crips`, `AsyncIOCompletes.crips`).
- Structured scope tasks are joined at block exit in native code
  (`crips_tasklist_cleanup`), preventing a spawned task from outliving stack
  captures. Task result buffers are freed on `await`; task cores are
  reference-shared and joined at shutdown; earlier runtime teardown/task-core
  races were fixed and verified under ASan+UBSan and TSan.
- Async helper ownership is tightened: file/TCP/UDP helpers use
  cancellation-aware cooperative nonblocking/poll waits and unwind/release their
  pool slots promptly on cancellation/deadline. DNS/hostname lookups run on an
  owned joined resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16);
  abandoned requests are reaped, resolver workers join at shutdown, and there
  are no detached helpers. An in-progress OS `getaddrinfo` is uninterruptible;
  cancellation returns promptly and discards the stale result/request.
  Cancellation remains a library-level API (`Async` jobs and
  `Concurrency.CancellationToken`); there is no cancellation propagation at
  `await`.

**Assumptions and limitations:**

- Race-freedom relies on the **safety of the `lib/Concurrency.crips` /
  `lib/SmartPointers.crips` / `lib/Async.crips` wrappers and runtime C code**,
  which use `extern`/`unsafe` internally. The marker checks do not verify the
  implementation of those abstractions.
- `Transfer`/`Share` are built-in structural classifications, not
  user-extensible contracts in this snapshot; a new shared abstraction must go
  through the runtime library or be added to the trusted unsafe boundary.
- The eager interpreter does not exercise real races: spawn runs inline, channel
  receives panic rather than block, async file jobs are deterministic
  emulations, and UDP/DNS/TCP async is rejected. Concurrency claims therefore
  rest primarily on native fixtures.
- TSan mode (`CRIPS_SANITIZE=thread bash tests/run_native_tests.sh`) now runs
  the native suite cleanly (`53 passed, 0 failed`) and is empirical evidence,
  not a proof of race-freedom; TSan/loom-style exhaustive verification is not
  present.
- Shared mutable capture cells synchronize variable reads and whole-variable
  `put!` (including atomic `put! x (+ x 1)` under the recursive lock). Interior
  mutations of an enclosing collection value (for example `push!`/`set-at!` on
  a captured `List`, or field writes inside a record) are not automatically
  protected by the cell mutex when accessed concurrently from multiple tasks;
  use explicit synchronized standard types for concurrent interior mutation.
  The interpreter matches the native shared-cell observable semantics and
  cleanup timing for mutable captures, but its tasks remain eager.
- `Share` allows `Bytes` and `Text`; these are immutable through read-only views
  by the borrow rules (writes require mutable ownership/edit), so read-only
  sharing is intended to be race-free as long as borrow rules hold. Borrow
  checker approximations therefore also affect the assumptions behind shared
  views.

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
  races through raw pointers, valid `asm` text/clobber/constraint semantics
  (constraints and operand places are syntactically checked), and
  `unchecked-at`/`unchecked-set-at!` bounds. None of these are dynamically
  checked.
- `asm` is a structured statement with `(out ...)`/`(in ...)`/`(in-out ...)`
  operand clauses and `(clobber "...")` names; the checker validates constraint
  shape (`out` `=`, `in-out` `+`, input no output prefix/`&`, matching
  constraints refer to outputs, no duplicate output places), `%N` operand
  references and `%%` literal escaping, scalar operand types, output
  mutability/addressable places, and clobbers. Native emits Clang/GCC extended
  asm (`__asm__ volatile`). The interpreter emulates common integer
  `mov`/`add`/`sub`/`imul`/`xor`/`and`/`or`/`shl`/`shr`/`inc`/`dec`/`neg`/`nop`
  instructions over the declared operands and rejects other
  instructions/templates as native-only.
- Manual `alloc`/`dealloc` use raw `malloc`/`free` in native code (not the
  runtime registry) and a modeled address space in the interpreter; leaks/double
  frees are possible only under unsafe code. The interpreter's pointer model
  emits bounds/size errors or zero-fill on some out-of-range reads and supports
  scalar-sized accesses; aggregate pointer reads/writes are unsupported in the
  interpreter. Pointer tests are primarily native-backed (`UnsafeSurface.crips`,
  `tests/native/UnsafeSurface.crips`, `AsmOperands.crips`).

**Limitations:** Correctness of standard-library safe wrappers is trusted and
review is limited to this snapshot's tests. C ABI/type mapping in generated
`extern` declarations is trusted to clang; declaring an extern with a wrong
signature can cause UB from safe callers if the wrapper does not uphold its
contract. Arbitrary `extern` canes are native-only beyond the interpreter's
runtime whitelist. Exotic target-specific SIMD/asm intrinsics outside the
documented surface are not exposed.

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
- `tests/conformance/Macros.crips`, `tests/native/Macros.crips`, and
  `examples/macros.crips` exercise basic expansion, template-internal binders
  vs a user variable of the same name, quasiquote splicing, and `gensym`.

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

- **Whole-program invariant:** all sets are loaded and checked together; source
  import cycles are loaded once; the borrow checker's fixed points (region
  schemes and loop move sets) use up to 64 passes. If a fixed point does not
  stabilize within the cap, the final pass uses the last approximation; this
  convergence cap is an implementation assumption (over-approximation is
  intended to remain conservative, but it is not formally proven).
- **Codegen invariant:** guards are scoped `__attribute__((cleanup))` locals
  whose lifetimes follow C block exit; `return`/`break` generation must rely on
  C cleanup execution. `take` parameters are adopted into callee guards;
  `put!` drops old values only after evaluating the new value (in native code,
  for ordinary bindings `__nv` is built before the drop/store, and for shared
  cells the assignment/drop runs under the cell lock; `put!` RHS evaluation on
  a cell also runs under its recursive lock; whole-binding `put!` re-arms the
  guard `alive` flag). Text escape/adopt bookkeeping assumes temp frames nesting
  matches lexical scopes; branches that statically may allocate text emit temp
  frames. Shared capture cells are released by cleanup guards and
  closure-environment destructors; the last release runs the generated value
  destructor once. Non-literal `static`/`const` storage is initialized under
  `pthread_once` and persists for process lifetime.
- **Runtime invariant:** `crips_xmalloc` registry is mutex-protected and freed
  at `crips_runtime_cleanup`; scheduler/blocking/async helper and DNS resolver
  shutdown happens before registry free; task result buffers are freed once on
  await; generation tags prevent stale async handles from aliasing reused slots;
  abandoned DNS requests are reaped and resolver workers are joined; runtime
  panics abort immediately. Sanitizer builds retain symbols/unwind info and add
  `-fno-omit-frame-pointer -g` (undefined sanitizer disables recovery).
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
| Interpreter conformance + compile-fail | `bash tests/run_tests.sh` | `51/51` files ok, `185` tests passed, `0` failed; `54/54` compile-fail; `TOTAL: 239 passed, 0 failed` |
| Native semantic fixtures (default ASan+UBSan) | `bash tests/run_native_tests.sh` | `native sanitizer: address,undefined`; `native conformance: 53 passed, 0 failed` (`29` fixture files + `12` `native_fail` cases ×2 modes = `24` checks; `6` output-checked `WorkStealing`/`AsyncIOCompletes`/`AsyncCancelStress` reruns checked separately; see `docs/CONFORMANCE.md`) |
| Native TSan mode | `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` | `native sanitizer: thread`; `native conformance: 53 passed, 0 failed` |
| Selfhost fixed point | `bash selfhost/build.sh` | stage2 = stage3 byte-identical; fixed point OK (~30 s bench) |
| Selfhost tests | `bash selfhost/tests/run.sh` | `23 run, 48 rejected, 0 failed` |

How the evidence maps to claims:

- **Compile-fail cases** (`tests/compile_fail/`, 54 cases): cover use-after-move
  (`use_after_move_take`), edit immutability/exclusivity
  (`edit_immutable_var`, `edit_conflict_live_view`), view escape from local/take
  (`return_view_of_local`, `return_view_of_take_param`), closure view returns
  (`closure_return_view_alias`, `closure_return_view_of_local`,
  `closure_return_view_take_param`), stored/aggregate views
  (`stored_view_choice_local`, `stored_view_field_local`,
  `stored_view_field_put_local`, `stored_view_field_take_param`), loop-carried
  moves (`loop_move_break`, `loop_move_condition`, `loop_move_continue`,
  `loop_move_let`, `loop_move_no_reinit`), non-exhaustive match, type mismatch,
  unknown name, task non-Transfer/non-Share including `put!`-only mutable
  captures (`task_mut_non_transfer`), unsafe gating (cane, builtin, and `asm`),
  `Copy`/`Release` conflicts, `Array<T,N>` arity/length/type errors, `asm`
  operand/constraint/clobber errors, `SIMD` lane/family/type/domain errors, and
  compiler-native smart-pointer element/type errors. This covers the checker's
  main rejection paths.
- **Interpreter conformance** (`tests/conformance/`, 51 files/185 tests):
  covers records/choices, generics, contracts/defaults/bounds, Outcome/`?`,
  closures including shared mutable captures and returned-closure cleanup, loops,
  loop-move fixed point (`LoopMoves`), builtins, `Array<T,N>` (`ArrayTests`),
  bucketed `Map`/`Set` (`HashCollections`), macros/hygiene, modules/imports/
  consts, eager tasks, unsafe and structured `asm` operands, Release/Copy
  observable order, dynamic dispatch/generic impls, iterators, 128/256-bit
  SIMD (`SimdTests`), compiler-native smart pointers (`SmartPointerBuiltins`) and
  library wrappers (`SmartPointersTests`), stored/closure views
  (`ViewClosureFields`), smart-pointer/collections/allocator/strings/parallel
  APIs, async file emulation, arithmetic/static (`ArithmeticStatic`), stdlib
  sets, and cross-set region inference.
- **Native fixtures** (`tests/native/`, 29 files) run under ASan+UBSan by
  default: cover dynamic dispatch/writeback, deterministic `Release` order,
  auto-join, Copy values, cleanup fixtures (`LeakFree`, `TextClosureLeak`,
  `ScopeExact`, `MutableClosureLeak`), mutable closure sharing
  (`MutableClosures`), concurrency primitives/TCP, smart pointers/collections/
  allocator, `Array`, bucketed `Map`/`Set`, `asm` operands, work stealing
  (`CRIPS_WORKERS=1/2`), async file/TCP/UDP/DNS cancellation stress with
  release/slot reuse and `CRIPS_WORKERS`/`CRIPS_IO_WORKERS`/`CRIPS_DNS_WORKERS`
  variants, iterators, parallel lists, SIMD, arithmetic/static once
  initialization, loop moves, native macros, stored/closure views, and unsafe
  surface. `tests/native_fail/` adds 12 cases run in both native and interpreter
  modes (arithmetic overflow/zero/MIN/-1, array bounds, loop move rejection,
  RefCell borrow conflict); the full inventory is in `docs/CONFORMANCE.md`.
- **Selfhost tests**: 23 valid programs exercise loops, records/choices,
  imports, prelude, generics/contracts/defaults/generic impls, closures
  (including lifecycle/mutable cells/list ops/record fields/view origins),
  shared tasks/task pool/auto-join, path/match/loop-fixed-point moves, NLL/view
  origins, Copy/ownership, macros, unreachable code; 48 rejected programs cover
  type/name/arity/field/break/generic/immutable/missing-contract, move
  path/arm/guard/loop/break/continue/take-view, view escapes/aliases/regions/
  stored/conditional conflicts, unreachable code, and Copy validation.
- **Sanitizer evidence:** `tests/run_native_tests.sh` now instruments every
  native fixture and `native_fail` run with ASan+UBSan by default
  (`address,undefined`, leak detection, abort on error) and passes `53/0`;
  `CRIPS_SANITIZE=thread` runs the same suite under TSan and passes `53/0`.
  The compiler also accepts `--sanitize[=SPEC]` / `CRIPS_SANITIZE` for
  individual builds/runs (`off`/`none` for uninstrumented runs). The
  observable cleanup fixtures and leak tests pass cleanly under the default
  sanitizers; `LeakFree` still benefits from `crips_runtime_cleanup` at exit, so
  it is not a standalone proof of zero leaks. Sanitizer evidence is empirical,
  not a mechanized proof.
- **Earlier counterexample now refused:** the previous safe loop-move
  reproducer (moving a non-`Copy` binding into a `take` parameter inside a loop
  without reinitialization) is rejected by `crips check` (`loop_move_no_reinit`,
  `LoopMoveRejected`), and valid reinitialization patterns are exercised in
  `LoopMoves`/`LoopMovesNative`. Closure-returning-view and stored-view local
  probes from the previous audit are rejected by the corresponding
  `closure_return_view_*` and `stored_view_*` compile-fail cases.
- **Not covered / remaining limits (visible):** no mechanized formal
  soundness/1.0 proof; borrow/view checker approximations (NLL/path/alias,
  last-use propagation, fixed-point cap); custom `Error-From`; orphan/local
  coherence, full generic overlap, associated types, per-field/case visibility,
  global constructor namespace; macro free-symbol definition-site hygiene;
  language-level task cancellation propagation; interpreter eager/async/
  extern/pointer/asm subset differences; OS `getaddrinfo` uninterruptibility;
  shared mutable capture interior-mutation caveat; selfhost behavior outside
  its documented subset; exotic target-specific SIMD/asm instructions beyond
  the documented families/emulated subset; TSan/loom-style exhaustive
  concurrency verification; dynamic-dispatch escaped-handle copy fallback.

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
4. Programs avoid the remaining known unsupported/gap areas in §6 (especially
   custom `Error-From`, macro free-symbol hygiene, task cancellation
   propagation assumptions, OS `getaddrinfo` uninterruptibility, shared-cell
   interior mutation, escaped dynamic-`any` writeback, and selfhost features
   outside its subset).
5. The target platform provides the assumed sizes (64-bit `USize`/`ISize`),
   pthreads/ucontext, C11 atomics, and enough task stack (256 KiB per task).
6. Sanitizer/test evidence is empirical; Rust/LLVM/C trust bases are assumed
   bug-free for the purpose of this argument. No complete mechanized formal
   soundness/1.0 proof is claimed.

---

## 6. Fixed audit findings and remaining gaps

### 6.1 Fixed audit findings (regression-covered, no longer open)

- **Loop-carried move defect fixed:** seed `borrow.rs` carries moved state
  around loop backedges (body fallthrough, `continue`, `break`, `while`/`for`
  condition) to a fixed point and rejects unreinitialized `take` moves
  (`LoopMoves` conformance, `loop_move_*` compile-fail, `LoopMovesNative`,
  `LoopMoveRejected`). Safe-code native UAF/double-drop from the previous audit
  reproducer is no longer accepted. Whole-binding `put!` re-arms cleanup/drop
  guards.
- **Closure-returned/stored views fixed:** lambda view-return escape checks and
  aggregate/stored view root validation reject local/`take`-param escapes
  (`closure_return_view_*`, `stored_view_*`) and valid view parameters/fields/
  closure returns lower/run consistently (`ViewClosureFields` conformance and
  native fixture).
- **Arithmetic parity/safety fixed:** interpreter width-aware overflow/div/mod
  checks, signed `MIN/-1` handling across all widths without native UB, and
  IEEE-754 float division in both backends are tested by `ArithmeticStatic` and
  eight `native_fail` arithmetic cases.
- **`static`/`const` lowering fixed:** lazy first-use initialization once in
  both backends; native `pthread_once` process-lifetime storage with shared
  handle identity; literal primitive inlining; interpreter deep-copies value
  containers while preserving shared handles (`ArithmeticStatic`).
- **Mutable closure captures fixed:** shared refcounted locked cells in native
  and shared cells/cleanup tokens in interpreter; mutations visible across
  outer/nested/returned/spawned closures, deterministic final release, capture
  discovery for `put!`-only captures and spawn Transfer/Share checks
  (`MutableClosures`, `MutableClosureLeak`, `DropCopy`, `task_mut_non_transfer`).
- **Async helper ownership/cancellation fixed:** cooperative nonblocking/poll
  file/TCP/UDP helpers with prompt unwinding/slot release; owned joined DNS
  resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16), abandoned requests
  reaped, resolver workers joined at shutdown, no detached helpers
  (`AsyncCancelStress`, `AsyncIOCompletes`, `ConcurrencyExtended`). OS
  `getaddrinfo` itself remains uninterruptible.
- **Feature/coverage gaps fixed:** fixed-size generic `Array<T,N>`,
  insertion-ordered bucketed `Map`/`Set` (and aliases) with structural
  hashing/equality and cleanup/leak coverage, 256-bit SIMD families with
  float-only sqrt/fma and compile-time lane checks where constant, structured
  inline `asm` `out`/`in`/`in-out`/`clobber` with `%N`/`%%` and validation
  (interpreter integer subset; other templates native-only), compiler-native
  smart-pointer conformance/clone semantics (`Cell`/`RefCell`/`Arena`/`Deque`
  independent clones; `arena-set!` returns `Bool`) plus 4 compile-fail cases and
  `RefCellBorrowConflict` native-fail, native `Macros` fixture, default
  ASan+UBSan native tests + TSan mode, and fixed runtime teardown/task-core
  races.
- **Benchmark caveat closed:** current-main rerun verified all five workloads
  beat Blood and Rust with identical checksums (geomean 1.356×/1.250×,
  binaries 10.61×/35.33× smaller, compile 8.29×/19.46× faster; `matmul`
  25.05 ms vs 48.85/44.54 ms). See `benchmarks/REPORT.md`.

### 6.2 Remaining limitations (not claimed fixed)

- **Task cancellation propagation:** library-level `Async` job cancel/timeout
  and `Concurrency.CancellationToken` only; no language task cancellation token
  or propagation at `await`; interpreter tasks are eager and emulate async file
  jobs only; async UDP/DNS/TCP are native-only; OS `getaddrinfo` in progress is
  uninterruptible.
- **Interpreter subset:** inline `asm` integer subset only (other templates
  native-only); arbitrary `extern` canes native-only beyond the runtime
  whitelist; aggregate pointer reads/writes unsupported in the interpreter;
  immutable closure captures remain snapshots/value clones in native.
- **Checker/coherence:** custom `Error-From` remains a checker hook (only
  `Text`→`Problem`); orphan/local coherence and full generic-overlap checks are
  not enforced; contracts have no associated types; no per-field/case
  visibility; constructors/cases share one global namespace; macro hygiene is
  binder hygiene only.
- **Borrow/view approximation:** NLL/path/alias precision and last-use
  propagation through closures/helpers are approximate; fixed-point cap (64
  passes); not a mechanized lattice or complete formal soundness/1.0 proof.
- **`const`/`static`:** lazy runtime-once initializers, not compile-time
  evaluated; native storage is process-lifetime with no deterministic exit drop;
  avoid initialization cycles.
- **Whole-program loading:** no `.cripi` interface files, import cycles loaded
  once rather than diagnosed, no cross-unit PGO.
- **Selfhost subset:** fixed point verified, but no full seed
  surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD; export
  visibility not enforced; macro helpers subset.
- **Surface breadth:** SIMD only listed 128/256-bit families/intrinsics (no
  exotic target intrinsics); `Array<T,N>` literal length with no grow/shrink
  surface; `HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` aliases share the
  bucketed implementation; allocator is a contract/arena wrapper, not a general
  allocator ABI.
- **Concurrency/interior mutation:** shared mutable capture cells synchronize
  whole-variable reads/`put!` but not concurrent interior mutation of an
  enclosing collection; `Transfer`/`Share` are built-in derived markers, not
  user-implementable contracts; TSan/ASan evidence is empirical, not proof.
- **Dynamic dispatch:** escaped `(any Contract)` handles clear writeback origin
  and fall back to copy semantics; generic dynamic dispatch enumerates concrete
  program types at compile time.
- **Safety-case status:** engineering argument plus tests/sanitizer evidence;
  no complete mechanized formal soundness/1.0 proof.

---

## 7. Revision guidance

When fixing the remaining gaps above, update this document and add regression
evidence:

1. Keep the default ASan+UBSan native test suite and `CRIPS_SANITIZE=thread`
   TSan mode passing when changing runtime, task/async, or ownership code; add
   targeted fixtures for any new concurrency or cleanup path.
2. Add checker/compile-fail/native regression tests for any fix to borrow/view
   approximations, custom `Error-From`, coherence/orphan rules, or task
   cancellation propagation, and update `docs/SPEC.md`, `docs/PARITY.md`, and
   `docs/CONFORMANCE.md` with the new behaviour/counts.
3. Keep sanitizer/benchmark claims tied to committed artifacts and reproducible
   commands; never quote stale numbers or claim a caveat is fixed without a
   fresh verified run.
4. Keep this safety case honest: an engineering argument plus tests and
   sanitizer evidence is not a mechanized soundness proof; record remaining
   approximations and assumptions instead of claiming complete 1.0 soundness.
