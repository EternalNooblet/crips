# crips compiler architecture and safety case

This document covers the compiler/runtime internals, trust model, safety
argument, assumptions, and verification evidence for the current crips snapshot.
`docs/SPEC.md` is the authoritative description of implemented language
behaviour and its limits; `docs/plans/crips-language-plan.md` records current
status, remaining work, and the long-term design baseline.

**Safety status:** this is an engineering safety argument, not a mechanized
soundness proof. It states what the compiler and runtime actually check, which
assumptions the argument relies on, which properties are exercised by tests and
sanitizers, and which known approximations remain.

## 1. Compiler pipeline

The seed compiler is a Rust crate at `compiler-rust/` (no external crates):

```text
source (.crips)
  → sexpr.rs      reader: S-expressions, spans, strings/bytes/chars, comments
  → expand.rs     hygienic pure macro expander (fuel-limited sandbox, alpha-renaming)
  → ast.rs        AST + type expressions + declaration parser
  → check.rs      sets/imports, local type inference, blueprints/choices, generics,
                  contracts, static + dynamic dispatch, exhaustiveness, `?`/Outcome,
                  unsafe context checks, transfer/share checks
  → borrow.rs     territories: moves (including repeated-iteration loop fixed point),
                  edit exclusivity, stored/closure view validation, view-escape and
                  cross-set region-scheme inference, task capture rules
  → interp.rs     tree-walking interpreter (same typed AST/resolution tables)
  → codegen.rs    native lowering to C11 (compiled by clang/LLVM -O3 -flto)
  → runtime.c     runtime: strings, bytes, checked arithmetic traps, threads,
                  async helpers, smart pointers, maps/sets, sanitizer-friendly build
```

Supporting modules: `range.rs` (interval/overflow-elision analysis), `loader.rs`
(set/import resolution and embedded Prelude), `tools.rs` (benchmark and binary
profile tools).

### 1.1 Language implementation highlights

- **Reader:** signed/unsigned literals with suffixes, hex/bin/oct, floats, chars
  (`#\a`), UTF-8 text with escapes, byte strings, quote sugar for macros.
- **Macros:** compile-time pure functions over syntax with quotation/
  quasiquotation and automatic binder hygiene; fuel limit 100k steps and
  expansion depth 128. Hygiene is binder hygiene only (free template identifiers
  resolve at use sites).
- **Types:** records, choices, generic blueprints with defaults
  (`Outcome T (E Problem)`), parameter modes (`view`/`edit`/`take`), first-class
  cane types, `(any Contract)`, `(Task T)`, ranges, Lists, fixed-size generic
  `Array<T, N>`, Box, compiler-native smart pointers/containers
  (`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`), 128/256-bit
  SIMD vectors, and primitive widths.
- **Inference:** unification-based per body; public signatures are explicit;
  numeric literals adapt to expected widths and overflow-range check.
- **Contracts:** concrete and generic implementations with `where` bounds,
  default methods, static monomorphized dispatch, bound-method dispatch inside
  generics, and dynamic dispatch via `(any Contract)` (interpreter and native
  tag-switch). Contract associated types, orphan/local coherence, and full
  generic-overlap enforcement remain unimplemented.
- **Exhaustiveness:** checks choices, booleans, nested records/choices,
  or-patterns, and unreachable arms.
- **Ownership/territories:** tracks moves (take params, constructors, returns,
  `put!` reinitialisation, repeated-iteration loop fixed points through
  body/continue/break/condition paths), exclusive edits, shared stored views with
  last-use (non-lexical) expiry, stored/aggregate view root validation and
  closure view-return escape rejection, view-return dependencies and fixed-point
  region schemes, plus Transfer/Share capture validation for `spawn` (including
  `put!`-only captures). Whole-binding `put!` re-arms cleanup guards. The checker
  is an engineering approximation, not a mechanized lattice or formal soundness
  proof.
- **Interpreter:** shares the resolved side tables (`expr_ty`, `resolved`,
  `call_modes`, `call_impls`) so semantics match compiled code; used for `test`
  and `run --interp`. Closures snapshot immutable free bindings and share
  captured mutable `var`s via refcounted cells with cleanup tokens so the final
  `Release` runs once. `static` reads deep-copy value containers while
  preserving shared handles. Checked width-aware arithmetic, IEEE float
  division, stored/closure views, mutable captures, `Array`/`Map`/`Set`/smart
  pointers, 128/256-bit SIMD, and the emulated integer `asm` subset match native
  where in scope; tasks are eager and async UDP/DNS/TCP are native-only.
- **Native backend:** emits unboxed monomorphized C with checked width-aware
  arithmetic/division/bounds (including signed `MIN / -1` guards and
  `% MIN -1` returning 0), IEEE-754 float division, match lowering, closures
  with reference-counted env structs and generated capture destructors, shared
  refcounted/recursive-mutex mutable capture cells for captured outer `var`s,
  generic cane/impl monomorphization, fixed-size `Array<T,N>`, insertion-ordered
  bucketed `Map`/`Set` with structural hashing, structured inline `asm` with
  operand constraints/clobbers and `__asm__ volatile`, generic 128/256-bit SIMD
  lowering (float-only sqrt/fma), static and dynamic contract dispatch (concrete
  + generic impls, edit-through-`any` writeback), bytes/list/box helpers,
  deterministic `Release`/List/Bytes/Box/Array/container cleanup guards, scope
  temp frames for `Text`, and spawn/await tasks on a stackful `ucontext`
  work-stealing worker pool with structured scope auto-join, a dedicated
  blocking-syscall pool, and a lazy cancellation-aware async I/O helper pool plus
  an owned joined cancellable DNS resolver pool (`CRIPS_DNS_WORKERS` default 4,
  max 16; abandoned requests reaped; no detached helpers; OS `getaddrinfo`
  uninterruptible). Clang/LLVM performs optimization, bounds-check elimination,
  inlining and vectorization. Non-literal `const`/`static` values use
  `pthread_once` process-lifetime storage (literal primitives may be inlined);
  native builds accept `--sanitize[=SPEC]` / `CRIPS_SANITIZE` (ASan+UBSan
  default for tests, TSan optional).
- **Range analysis:** computes intervals over mutable locals, loop guards,
  monotone counters and accumulators to elide provably-safe overflow checks;
  unproven operations retain checked semantics across all integer widths.
- **Optimizations:** fused checked multiply-add and checked unsigned self-tail
  accumulator lowering.

### 1.2 Crips-written compiler

`compiler/compiler.crips` is the crips-written compiler (the target
self-hosted compiler). It emits C11 and invokes clang, using
`compiler/crips_rt.c` as its runtime include. `bash compiler/build.sh` runs the
Rust seed in `compiler-rust/` → stage1 → stage2 → stage3 bootstrap and verifies
stage2 = stage3 byte-identical; `bash compiler/tests/run.sh` checks 23 valid
programs and 48 rejected programs. The supported subset, bootstrap details,
runtime caveats, and known gaps are specified in `docs/SPEC.md` §16.4.

### 1.3 Performance requirement

Beating Blood and Rust on speed and binary size is a hard requirement.
`benchmarks/measure_crips.mjs` verifies checksums on five workloads and compares
against Blood and Rust baselines; `crips bench` and `crips profile` measure
individual programs and section sizes. The committed current-main snapshot in
`benchmarks/REPORT.md` records geomean speedups of 1.356× over Blood and 1.250×
over Rust, 10.61×/35.33× smaller binaries, and 8.29×/19.46× faster compile
times with all five workloads ahead of both baselines.

## 2. Trust model and scope

### 2.1 Components in the trusted computing base

1. **Rust seed front end** (`compiler-rust/src/{sexpr,expand,ast,check,borrow,ty,range}.rs`)
   — assumed to implement the checks described in `docs/SPEC.md`; memory-safe as
   Rust code, but logically unverified.
2. **Interpreter** (`compiler-rust/src/interp.rs`) — Rust memory-safe host; shares
   checker tables but has independent evaluation semantics (see `docs/SPEC.md`
   §17 items 7 and 10).
3. **Native backend and runtime** (`compiler-rust/src/codegen.rs`,
   `compiler-rust/src/runtime.c`) — emits C11 and links a hand-written C runtime.
   This code is trusted for memory safety, checked arithmetic, cleanup guards,
   task scheduling, async helpers, and synchronization. It is not formally
   verified; it relies on C/LLVM semantics while the compiler emits code intended
   to avoid C undefined behaviour.
4. **clang/LLVM and system libraries** — trusted toolchain/libc/pthreads.
5. **Standard library sets** (`lib/*.crips`) — trusted wrappers around `extern`
   C runtime primitives. Safe wrappers are expected to uphold their contracts;
   their unsafe bodies are the documented unsafe boundary.
6. **Crips-written compiler** (`compiler/`) — independent implementation of a
   documented subset (see `docs/SPEC.md` §16.4); its guarantees are limited to
   its documented checks/tests and are not assumed for programs relying on the
   full seed surface.

### 2.2 Safety properties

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
  division in both backends.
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

## 3. Enforcement architecture

### 3.1 Static checks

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
  stay checked by design.

### 3.2 Runtime/backend enforcement

- Checked bounds in list/bytes/text/deque/map/set/arena/array/SIMD-lane
  accessors and `at`/`set-at!`/`pop!`; traps call `crips_panic` (print
  `panic: ...`, `abort()`).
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

## 4. Property-by-property argument and safety limitations

### 4.1 P1/P2/P3 — Ownership, views, regions, cleanup

**Argument for the checked subset:**

- `take` parameters, non-`Copy` binding moves, constructor/list/box moves,
  `put!` reinitialization, returns, and moves into spawn are tracked per
  binding. After a move the binding is unusable until `put!` reinitializes it;
  `put!` evaluates the new value, releases the old value, then stores the new
  one.
- Loop move analysis runs a repeated-iteration fixed point: carried moves merge
  from body fallthrough, `continue`, `break`, and `while`/`for` condition paths
  into the loop-head state until stable (64-pass cap). Unreinitialized takes
  that would read/move on a later iteration are rejected; reinitialization before
  use and across branches/loops is accepted.
- Whole-binding `put!` re-arms the drop/cleanup guard after move or replacement;
  the interpreter clears the moved/dead marker on the binding.
- Drop guards are emitted per owning binding/parameter with an `alive` flag.
  `moved_mark_stmt` clears the source guard before a transfer; callee `take`
  parameter guards adopt the value. Locals drop in reverse declaration order;
  record/choice fields drop in declaration order; `List`/`Box`/containers
  recurse. Shared mutable capture cells release their stored value once when
  the last owner/closure cell reference drops.
- Owned `Text` values carry an allocation owner header attached to a thread-local
  temp frame. Adoption detaches from the temp frame into a guard; escapes on
  return move ownership outward; temp frames release unadopted temporaries at
  block/function exit. The interpreter mirrors observable `Release` effects with
  its own drop frames keyed by `Rc` identity to avoid duplicate release.
- View returns from named canes and impl methods are checked for escape roots
  (only `view`/`edit` input parameters may be returned, not locals or `take`
  parameters), and region schemes record contributing parameter indices. The
  whole-program fixed point (up to 64 passes) propagates schemes across sets and
  refines caller result-origin tracking.
- Closure-returned views and aggregate/stored views are validated: a closure
  returning a view of a local/alias/`take` parameter is rejected, and storing a
  view of a local/`take` parameter in a blueprint field/choice or through field
  `put!` is rejected. Valid view parameters, stored view fields/`put!`, closure
  view parameters/captures/fields, and view lists lower and run consistently in
  both backends. Region/view-origin tracking propagates through fields,
  constructors, closures, and lists.
- Edits are rejected when a live stored view depends on the same root; last-use
  analysis expires views in a body (NLL-style).

**Limitations / assumptions:**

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

### 4.2 P4 — Types, exhaustiveness, bounds, dynamic dispatch

**Argument:**

- The checker rejects ill-typed bindings/calls/returns/matches; match
  exhaustiveness is checked for booleans, choices, records, and nested/union
  patterns, with guarded arms excluded from coverage (conservative).
- Bounds checks are emitted for safe `at`/`set-at!`/`pop!` and runtime helpers
  check list/bytes/text/slice/arena/deque/map/set/array/SIMD-lane indices. The
  interpreter performs corresponding checks and raises `Trap::Panic`.
- Dynamic dispatch uses tag switches generated over concrete program types; a
  missing match panics ("no matching implementation for dynamic dispatch").
  Coercion to `(any Contract)` requires an implementation; edit writeback is
  limited to direct mutable places and cleared when a handle escapes, which is
  memory-safe (copy fallback).
- `Copy` field validation and `Release` conflict/signature validation prevent
  the two marker abstractions from contradicting deterministic cleanup.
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
  method; only `Text` → `Problem` is implemented in `?`.
- `const`/`static` initializers are ordinary expressions initialized lazily once
  on first use in both backends (not compile-time evaluated). Native storage has
  process lifetime and no deterministic exit drop; avoid initialization cycles
  or relying on compile-time evaluation.

### 4.3 P5 — Arithmetic safety

**Argument:**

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
- Unsafe `unchecked-*` operations bypass checks and are gated by `unsafe`.

**Limitations:**

- `abs` on signed `MIN`, shifts by out-of-range counts, and other C signed
  overflow edge cases are not comprehensively specified/tested; treat only the
  documented checked operations as covered.
- Range-analysis check elision is trusted as part of the compiler front end;
  unproven operations remain checked.

### 4.4 P6 — Data-race freedom (`Transfer`/`Share`, tasks, syncing)

**Argument:**

- `spawn` capture checking inspects free variables of the spawned expression,
  including captures that only appear as `put!` targets: borrowed/`view`
  captures require the inner type to be `Share`; moved non-`Copy` captures
  require `Transfer`.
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
  with compare-exchange upgrade and runtime panics for use-after-drop/double-drop.
- Structured scope tasks are joined at block exit in native code
  (`crips_tasklist_cleanup`), preventing a spawned task from outliving stack
  captures. Task result buffers are freed on `await`; task cores are
  reference-shared and joined at shutdown.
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
- TSan mode runs the native suite cleanly but is empirical evidence, not a proof
  of race-freedom; TSan/loom-style exhaustive verification is not present.
- Shared mutable capture cells synchronize variable reads and whole-variable
  `put!`. Interior mutations of an enclosing collection value (for example
  `push!`/`set-at!` on a captured `List`, or field writes inside a record) are
  not automatically protected by the cell mutex when accessed concurrently from
  multiple tasks; use explicit synchronized standard types for concurrent
  interior mutation. The interpreter matches the native shared-cell observable
  semantics and cleanup timing for mutable captures, but its tasks remain eager.
- `Share` allows `Bytes` and `Text`; these are immutable through read-only views
  by the borrow rules (writes require mutable ownership/edit), so read-only
  sharing is intended to be race-free as long as borrow rules hold. Borrow
  checker approximations therefore also affect the assumptions behind shared
  views.

### 4.5 P7 — Unsafe boundary

**Argument:**

- `unsafe` blocks and `unsafe-cane` bodies increment an unsafe-depth counter;
  unsafe builtins (`ptr-*`, `alloc`/`realloc`/`dealloc`, `unchecked-*`, `asm`,
  target intrinsics) and calls to unsafe canes/externs error when depth is zero.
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
  interpreter. Pointer tests are primarily native-backed.

**Limitations:** Correctness of standard-library safe wrappers is trusted and
review is limited to this snapshot's tests. C ABI/type mapping in generated
`extern` declarations is trusted to clang; declaring an extern with a wrong
signature can cause UB from safe callers if the wrapper does not uphold its
contract. Arbitrary `extern` canes are native-only beyond the interpreter's
runtime whitelist. Exotic target-specific SIMD/asm intrinsics outside the
documented surface are not exposed.

### 4.6 P8 — Macro hygiene and compile-time sandbox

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

## 5. Verifier/runtime invariants and assumptions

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
- **Explicit assumptions:** the checked source is the whole program (no
  separately compiled interface can inject unchecked declarations/stale region
  schemes); the C runtime and stdlib unsafe wrappers respect their documented
  contracts; programmers obey unsafe obligations and avoid relying on
  unspecified C argument evaluation order; programs avoid known gap areas;
  target platform provides the assumed sizes/primitives; sanitizer/test evidence
  is empirical and Rust/LLVM/C trust bases are assumed bug-free. No complete
  mechanized formal soundness/1.0 proof is claimed.

## 6. Verification evidence

Verified in this worktree on 2026-12-24 (release seed compiler built with
`cargo build --release --manifest-path compiler-rust/Cargo.toml`):

| Suite / check | Command | Result |
|---|---|---|
| Interpreter conformance + compile-fail | `bash tests/run_tests.sh` | `51/51` files ok, `185` tests passed, `0` failed; `54/54` compile-fail; `TOTAL: 239 passed, 0 failed` |
| Native semantic fixtures (default ASan+UBSan) | `bash tests/run_native_tests.sh` | `native sanitizer: address,undefined`; `native conformance: 53 passed, 0 failed` (`29` fixture files + `12` `native_fail` cases ×2 modes = `24` checks; `6` output-checked `WorkStealing`/`AsyncIOCompletes`/`AsyncCancelStress` reruns checked separately) |
| Native TSan mode | `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` | `native sanitizer: thread`; `native conformance: 53 passed, 0 failed` |
| Compiler bootstrap fixed point | `bash compiler/build.sh` | stage2 = stage3 byte-identical; fixed point OK (~30 s bench) |
| Compiler tests | `bash compiler/tests/run.sh` | `23 run, 48 rejected, 0 failed` |
| Benchmarks | `node benchmarks/measure_crips.mjs --runs 7` | all five workloads beat Blood/Rust; `benchmarks/REPORT.md` |

The extra output-checked reruns are `WorkStealing.crips` with
`CRIPS_WORKERS=1/2`, `AsyncIOCompletes.crips` with `CRIPS_WORKERS=1/2` and with
`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2`, and `AsyncCancelStress.crips` with
`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1`.

How the evidence maps to claims:

- **Compile-fail cases** (`tests/compile_fail/`, 54 cases): cover use-after-move,
  edit immutability/exclusivity, view escape from local/take, closure view
  returns, stored/aggregate views, loop-carried moves, non-exhaustive match,
  type mismatch, unknown name, task non-Transfer/non-Share including `put!`-only
  mutable captures, unsafe gating, `Copy`/`Release` conflicts, `Array<T,N>`
  arity/length/type errors, `asm` operand/constraint/clobber errors, `SIMD`
  lane/family/type/domain errors, and compiler-native smart-pointer element/type
  errors.
- **Interpreter conformance** (`tests/conformance/`, 51 files/185 tests):
  covers records/choices, generics, contracts/defaults/bounds, Outcome/`?`,
  closures including shared mutable captures and returned-closure cleanup,
  loops, loop-move fixed point, builtins, `Array<T,N>`, bucketed `Map`/`Set`,
  macros/hygiene, modules/imports/consts, eager tasks, unsafe and structured
  `asm` operands, Release/Copy observable order, dynamic dispatch/generic impls,
  iterators, 128/256-bit SIMD, compiler-native smart pointers and library
  wrappers, stored/closure views, smart-pointer/collections/allocator/strings/
  parallel APIs, async file emulation, arithmetic/static, stdlib sets, and
  cross-set region inference.
- **Native fixtures** (`tests/native/`, 29 files) run under ASan+UBSan by
  default: cover dynamic dispatch/writeback, deterministic `Release` order,
  auto-join, Copy values, cleanup fixtures (`LeakFree`, `TextClosureLeak`,
  `ScopeExact`, `MutableClosureLeak`), mutable closure sharing, concurrency
  primitives/TCP, smart pointers/collections/allocator, `Array`, bucketed
  `Map`/`Set`, `asm` operands, work stealing, async file/TCP/UDP/DNS cancellation
  stress with release/slot reuse and worker/IO/DNS variants, iterators, parallel
  lists, SIMD, arithmetic/static once initialization, loop moves, native macros,
  stored/closure views, and unsafe surface. `tests/native_fail/` adds 12 cases
  run in both native and interpreter modes (arithmetic overflow/zero/MIN/-1,
  array bounds, loop move rejection, RefCell borrow conflict).
- **Compiler tests**: 23 valid programs exercise loops, records/choices,
  imports, prelude, generics/contracts/defaults/generic impls, closures
  (including lifecycle/mutable cells/list ops/record fields/view origins),
  shared tasks/task pool/auto-join, path/match/loop-fixed-point moves, NLL/view
  origins, Copy/ownership, macros, unreachable code; 48 rejected programs cover
  type/name/arity/field/break/generic/immutable/missing-contract, move
  path/arm/guard/loop/break/continue/take-view, view escapes/aliases/regions/
  stored/conditional conflicts, unreachable code, and Copy validation.
- **Sanitizer evidence:** every native fixture and `native_fail` run is
  instrumented with ASan+UBSan by default (`address,undefined`, leak detection,
  abort on error) and passes `53/0`; `CRIPS_SANITIZE=thread` runs the same suite
  under TSan and passes `53/0`. `LeakFree` still benefits from
  `crips_runtime_cleanup` at exit, so it is not a standalone proof of zero leaks.
  Sanitizer evidence is empirical, not a mechanized proof.
- **Earlier counterexample now refused:** the previous safe loop-move reproducer
  is rejected by `crips check` (`loop_move_no_reinit`, `LoopMoveRejected`), and
  valid reinitialization patterns are exercised in `LoopMoves`/
  `LoopMovesNative`. Closure-returning-view and stored-view local probes from the
  previous audit are rejected by the corresponding `closure_return_view_*` and
  `stored_view_*` compile-fail cases.

### 6.1 Fixed audit findings (regression-covered, no longer open)

- **Loop-carried move defect fixed:** `borrow.rs` carries moved state around
  loop backedges (body fallthrough, `continue`, `break`, `while`/`for`
  condition) to a fixed point and rejects unreinitialized `take` moves;
  whole-binding `put!` re-arms cleanup/drop guards.
- **Closure-returned/stored views fixed:** lambda view-return escape checks and
  aggregate/stored view root validation reject local/`take`-param escapes and
  valid view parameters/fields/closure returns lower/run consistently.
- **Arithmetic parity/safety fixed:** interpreter width-aware overflow/div/mod
  checks, signed `MIN/-1` handling across all widths without native UB, and
  IEEE-754 float division in both backends.
- **`static`/`const` lowering fixed:** lazy first-use initialization once in both
  backends; native `pthread_once` process-lifetime storage with shared handle
  identity; literal primitive inlining; interpreter deep-copies value containers
  while preserving shared handles.
- **Mutable closure captures fixed:** shared refcounted locked cells in native
  and shared cells/cleanup tokens in interpreter; mutations visible across
  outer/nested/returned/spawned closures, deterministic final release, capture
  discovery for `put!`-only captures and spawn Transfer/Share checks.
- **Async helper ownership/cancellation fixed:** cooperative nonblocking/poll
  file/TCP/UDP helpers with prompt unwinding/slot release; owned joined DNS
  resolver pool, abandoned requests reaped, resolver workers joined at shutdown,
  no detached helpers. OS `getaddrinfo` itself remains uninterruptible.
- **Feature/coverage gaps fixed:** fixed-size generic `Array<T,N>`,
  insertion-ordered bucketed `Map`/`Set` (and aliases) with structural
  hashing/equality and cleanup/leak coverage, 256-bit SIMD families with
  float-only sqrt/fma and compile-time lane checks where constant, structured
  inline `asm` clauses with `%N`/`%%` and validation (interpreter integer subset;
  other templates native-only), compiler-native smart-pointer conformance/clone
  semantics plus compile-fail and `RefCellBorrowConflict` native-fail, native
  `Macros` fixture, default ASan+UBSan native tests + TSan mode, and fixed
  runtime teardown/task-core races.
- **Benchmark caveat closed:** current-main rerun verified all five workloads
  beat Blood and Rust with identical checksums.

### 6.2 Remaining safety/verification gaps

The full current limitations and planned work are consolidated in
`docs/plans/crips-language-plan.md` and `docs/SPEC.md` §17. Safety-relevant open
items include: borrow/view checker approximations and fixed-point cap; no
mechanized formal soundness/1.0 proof; custom `Error-From` unimplemented;
coherence/orphan rules and associated types missing; macro free-symbol hygiene
missing; language-level task cancellation propagation absent; interpreter
eager/async/extern/pointer/asm differences; OS `getaddrinfo` uninterruptibility;
shared mutable capture interior-mutation caveat; crips-compiler guarantees
limited to its subset; TSan/loom-style exhaustive concurrency verification absent;
dynamic-dispatch escaped-handle copy fallback; `abs` on signed `MIN` and
out-of-range shift semantics not comprehensively specified/tested; C argument
evaluation order unspecified; panic cleanup not guaranteed; raw `alloc` memory
not tracked; 256 KiB task stacks can overflow under deep task recursion.

## 7. Documentation maintenance

When changing the compiler, runtime, or tests:

1. Keep the default ASan+UBSan native test suite and `CRIPS_SANITIZE=thread`
   TSan mode passing when changing runtime, task/async, or ownership code; add
   targeted fixtures for any new concurrency or cleanup path.
2. Update `docs/SPEC.md` for implemented language/CLI/crips-compiler behaviour and
   limits, this document for architecture/safety/evidence changes, and
   `docs/plans/crips-language-plan.md` for status/remaining work.
3. Keep sanitizer/benchmark claims tied to committed artifacts and reproducible
   commands; never quote stale numbers or claim a caveat is fixed without a
   fresh verified run.
4. Keep this safety case honest: engineering argument plus tests and sanitizer
   evidence is not a mechanized soundness proof; record remaining approximations
   and assumptions instead of claiming complete 1.0 soundness.
