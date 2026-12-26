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
  → sexpr.rs      reader: S-expressions, spans, strings/bytes/chars, comments,
                  hygiene metadata (scopes + definition-site context)
  → expand.rs     hygienic pure macro expander (fuel-limited sandbox,
                  definition-site canonical free symbols, full binder renaming)
  → ast.rs        AST + type expressions + declaration parser (associated
                  projections, Task T, dynamic any bindings)
  → check.rs      sets/imports/re-exports, local type inference, visibility,
                  blueprint layout cycles, generics, contracts/associated types,
                  coherence, static + dynamic dispatch, exhaustiveness,
                  `?`/Error-From, unsafe context checks, transfer/share,
                  locks/guards, cancellation builtins
  → borrow.rs     place/loan/CFG worklist analysis: moves (no pass cap), edits,
                  NLL last-use, stored/closure/helper view validation, origin
                  dependencies and region-scheme fixed point, contract scheme
                  refinement, guard-view invalidation, task capture rules
  → const_eval.rs CTFE validation/evaluation, cross-set dependency cycles,
                  deterministic init order, static exit-drop metadata
  → interp.rs     tree-walking interpreter (same typed AST/resolution tables)
  → codegen.rs    native lowering to C11 (compiled by clang/LLVM -O3 -flto)
  → runtime.c     runtime: strings, bytes, checked arithmetic traps, threads,
                  cancellation tokens, cooperative locks/guards, async helpers,
                  smart pointers, maps/sets, sanitizer-friendly build
```

Supporting modules: `range.rs` (interval/overflow-elision analysis), `loader.rs`
(set/import resolution and embedded Prelude), `tools.rs` (benchmark and binary
profile tools).

### 1.1 Language implementation highlights

- **Reader:** signed/unsigned literals with suffixes, hex/bin/oct, floats, chars
  (`#\a`), UTF-8 text with escapes, byte strings, quote sugar for macros.
- **Macros:** compile-time pure functions over syntax with quotation/
  quasiquotation, definition-site hygiene contexts, and fuel limit 100k
  steps/depth 128. Free template identifiers resolve in the macro's defining
  set/import context (canonical hidden symbols for local/private/imported
  items, constructors, contract methods), unbound definition-site symbols fail,
  and typed/untyped let/var, nested sequences, closures, for/match patterns and
  guards are alpha-renamed.
- **Types:** records, choices, generic blueprints with defaults
  (`Outcome T (E Problem)`), parameter modes (`view`/`edit`/`take`), first-class
  cane types, `(any Contract Type* (associated Name Type)*)`, associated type
  projections, `(Task T)`, ranges, Lists, fixed-size generic `Array<T, N>`,
  Box, compiler-native smart pointers/containers (`Rc`/`Arc`/`Weak`/`Cell`/
  `RefCell`/`Mutex`/`RwLock`/lock guards/`Arena`/`Map`/`Set`/`Deque`),
  `CancellationToken`/`Cancelled`, 128/256-bit SIMD vectors, and primitive
  widths.
- **Inference:** unification-based per body; public signatures are explicit;
  numeric literals adapt to expected widths and overflow-range check.
- **Contracts:** contract associated types/projections, concrete/generic
  implementations with `where` bounds, inherited/default methods, orphan/local
  coherence, alpha-renamed generic-overlap coherence, ambiguity-aware method
  resolution and `Contract::method` qualification, static monomorphized
  dispatch, bound-method dispatch, and dynamic dispatch via `(any Contract ...)`
  with matched contract/associated arguments. Prelude declares `Release`,
  `Copy`, `Transfer`, `Share`, `Iterator T`, and `Error-From Target`.
- **Visibility/namespaces:** private fields/cases with defining-set privacy and
  hidden-case exhaustiveness; constructors/fields scoped per blueprint/set/
  import with expected-type resolution and `Blueprint::Case` qualification.
- **Exhaustiveness:** checks choices (including qualified nested constructor
  names), booleans, records/choices, or-patterns, and unreachable arms; hidden
  private cases require an external catch-all.
- **Ownership/territories:** place/path-aware moves (partial moves,
  reinitialization, whole-binding `put!`), worklist fixed points over loops/CFG
  with no pass cap, NLL last-use view expiry, edit exclusivity, stored/closure/
  helper view origin validation and escape rejection, monotone worklist region
  schemes across canes/impl methods with contract promise refinement and
  dynamic-any contract schemes, plus Transfer/Share capture validation for
  `spawn` (including `put!`-only captures). Guard-derived views are invalidated
  by `guard-release!`, guards cannot escape/capture, and awaiting while a guard
  is in scope is rejected unless released. The checker is an engineering
  dataflow formalization, not a mechanized proof.
- **Const/static:** `const_eval.rs` validates pure initializers (step/depth/
  size limits), rejects forbidden effects/handles/cycles, computes cross-set
  topological order, and CTFE-evaluates initializers for compile-time
  diagnostics. Both backends eagerly initialize in that order before `main`/
  tests (no lazy once) and drop statics in reverse order on orderly exit.
- **Interpreter:** shares the resolved side tables (`expr_ty`, `resolved`,
  `call_modes`, `call_impls`, `call_substs`, `try_conversions`) so semantics
  match compiled code; used for `test` and `run --interp`. Closures snapshot
  immutable free bindings and share captured mutable `var`s via refcounted cells
  with cleanup tokens so the final `Release` runs once. Static/const value
  containers deep-copy while preserving shared-handle identity; canceled
  await-checked results are released. Checked width-aware arithmetic, IEEE
  float division, Error-From conversions (selected with actual runtime
  substitutions), stored/closure views, mutable captures, `Array`/`Map`/`Set`/
  smart pointers/locks, 128/256-bit SIMD, and the emulated integer `asm` subset
  match native where in scope; tasks are eager and async UDP/DNS/TCP are
  native-only.
- **Native backend:** emits unboxed monomorphized C with checked width-aware
  arithmetic/division/bounds (including signed `MIN / -1` guards, `% MIN -1`
  returning 0, checked `abs`/shifts/conversions), IEEE-754 float division,
  match lowering, closures with reference-counted env structs and generated
  capture destructors (nested closure capture types resolved through
  substitutions), shared refcounted/recursive-mutex mutable capture cells,
  generic cane/impl monomorphization, fixed-size `Array<T,N>`, insertion-ordered
  bucketed `Map`/`Set` with structural hashing, structured inline `asm` with
  operand constraints/clobbers and `__asm__ volatile`, generic 128/256-bit SIMD
  lowering (float-only sqrt/fma), static and dynamic contract dispatch
  (associated types, concrete + generic impls, edit-through-`any` writeback),
  Error-From conversion calls, bytes/list/box helpers, deterministic
  `Release`/List/Bytes/Box/Array/container/Mutex/RwLock/guard cleanup guards,
  scope temp frames for `Text`, eager static init + reverse exit-drop
  functions, and spawn/await tasks on a stackful `ucontext` work-stealing
  worker pool with structured scope auto-join, cancellation tokens with
  parent-link propagation, a dedicated blocking-syscall pool, cooperative
  contended lock acquisition that yields tasks instead of blocking workers, and
  a lazy cancellation-aware async I/O helper pool plus an owned joined
  cancellable DNS resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16;
  abandoned requests reaped; no detached helpers; OS `getaddrinfo`
  uninterruptible). Literal primitive const/statics may be inlined; composite
  const/static initialization runs deterministically at startup. Native builds
  accept `--sanitize[=SPEC]` / `CRIPS_SANITIZE` (ASan+UBSan default for tests,
  TSan optional).
- **Range analysis:** computes intervals over mutable locals, loop guards,
  monotone counters and accumulators to elide provably-safe overflow checks;
  unproven operations retain checked semantics across all integer widths.
- **Optimizations:** fused checked multiply-add and checked unsigned self-tail
  accumulator lowering.

### 1.2 Crips-written compiler

`compiler/compiler.crips` is the primary crips-written native compiler. It
emits C11, embeds the runtime (`compiler/crips_rt.c` plus
`compiler/crips_rt_async.c`, located deterministically from the input path or
working directory), and invokes clang. `bash compiler/build.sh` runs the Rust
seed in `compiler-rust/` as stage0 only → stage1 → stage2 → stage3 bootstrap and
verifies stage2 = stage3 byte-identical; `compiler/tests/run.sh` covers valid
demos, 20 conformance fixtures, compiler-local rejects, and all compile-fail
diagnostics. `tests/run_selfhost_parity.sh` compares the self-hosted compiler
against the Rust seed across conformance, native, native-fail, compile-fail,
examples, and all `lib/` sets, though its library checks only import each set and
rejection checks match diagnostic substrings. `docs/SPEC.md` §16.4 records the
implemented behavior and current parity gaps: token-based checking with
large-function/program fallbacks, panic-string diagnostics without source spans,
partial CTFE/macro parity, no self-hosted interpreter, and runtime-exit
reclamation for some temporaries.

### 1.3 Performance requirement

Beating Blood and Rust on speed and binary size is a hard requirement.
`benchmarks/measure_crips.mjs` verifies checksums on five workloads and compares
against Blood and Rust baselines; `crips bench` and `crips profile` measure
individual programs and section sizes. The committed current-main snapshot in
`benchmarks/REPORT.md` records geomean speedups of 1.380× over Blood and 1.273×
over Rust, 12.53×/41.73× smaller binaries, and 6.88×/16.14× faster compile
times with all five workloads ahead of both baselines.

## 2. Trust model and scope

### 2.1 Components in the trusted computing base

1. **Rust seed front end** (`compiler-rust/src/{sexpr,expand,ast,check,borrow,ty,range,const_eval}.rs`)
   — assumed to implement the checks described in `docs/SPEC.md`; memory-safe as
   Rust code, but logically unverified. `const_eval.rs` uses the same Rust
   interpreter as CTFE under fuel/depth/value-size limits before codegen.
2. **Interpreter** (`compiler-rust/src/interp.rs`) — Rust memory-safe host; shares
   checker tables but has independent evaluation semantics (see `docs/SPEC.md`
   §17 item 2).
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
6. **Crips-written compiler and runtime** (`compiler/`) — primary native
   implementation with a broad port of the seed surface and a verified
   self-hosting fixed point (see `docs/SPEC.md` §16.4–§16.5). Full semantic/
   diagnostic/CTFE/macro/interpreter parity with the seed is not yet established.
   Its safety guarantees rest on its own token-based checks, runtime, tests,
   sanitizers, fixed point, and benchmark gates, not on the Rust seed.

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
- **P4 Bounds and type safety:** checked indexing/slicing; exhaustive matching
  (including qualified/private-case visibility); no implicit unsafe casts; no
  null values; nominal types and contract/associated/dynamic arguments are
  validated statically for dispatch.
- **P5 Arithmetic safety:** checked width-aware integer overflow, divide/modulo-
  by-zero, `MIN / -1` overflow, `MIN % -1 = 0`, `abs(MIN)` overflow, shift-count
  range and bit-level shift semantics, checked float→integer/char/bool
  conversions, IEEE-754 float division/rounding/min-max NaN rules in both
  backends.
- **P6 Data-race freedom:** cross-task captures/values satisfy Transfer/Share
  contract-based structural derivation (including explicit `unsafe-implement`
  obligations and `put!`-only captures); mutable cross-task access uses safe
  Mutex/RwLock guards/scoped APIs, synchronized standard abstractions, shared
  locked capture cells for whole-variable updates, or unsafe code with
  documented invariants. Task cancellation tokens propagate parent to
  descendants and async jobs observe owner tokens.
- **P7 Unsafe boundary:** unsafe operations are syntactically gated; safe code
  cannot directly perform raw pointer/unchecked operations, call unsafe canes,
  or execute unsafe C externs without an unsafe context. `unsafe-implement
  Transfer/Share` is restricted to local user blueprints and explicitly carries
  synchronization/transfer obligations. Safety then depends on caller
  obligations at that boundary.
- **P8 Macro integrity:** macro expansion terminates under fuel/depth limits,
  cannot perform I/O or access ambient state, and definition-site scope/context
  sets prevent both binder capture and free-identifier capture across sets/
  imports/locals; unbound definition-site identifiers fail.

Panics are an explicit failure mode: abort immediately, no unwinding, no
guaranteed cleanup. Leaks are memory-safe but not desired.

## 3. Enforcement architecture

### 3.1 Static checks

- **Type/contract checker (`check.rs`):** unification-based local inference;
  nominal blueprint/choice resolution + visibility; front-end layout cycle/
  infinite-size analysis; contract associated types/projections, orphan/local
  and generic-overlap coherence, accessibility/import-scoped ambiguity-aware
  method resolution + qualification; `Copy` field validation and `Copy`/
  `Release` conflict; `Release` signature validation; `Transfer`/`Share`
  structural classification + gated `unsafe-implement`; `Error-From` resolution
  and bounds; exhaustiveness/basic unreachable-arm check; `?`/Outcome checking;
  unsafe context depth; generic `where` bounds; dynamic `(any Contract ...)`
  contract/associated-argument matching and return-`Self` rejection;
  fixed-size `Array<T,N>` arity/length/type validation; compiler-native smart-
  pointer/collection/Mutex/RwLock/guard type checks; cancellation token/checked
  await typing; guard escape/closure/await restrictions; SIMD family/lane/
  domain checks (including compile-time constant lane bounds); structured
  inline `asm` template/operand/constraint/clobber validation.
- **Ownership/territory checker (`borrow.rs`):** place/path move tracking with
  partial moves/reinit and use-after-move rejection; budget-free worklist
  fixed points for loop/CFG carried move/edit/loan state; edit mutability/
  exclusivity and disjoint-path checks; NLL last-use view expiry; view-return
  escape and aggregate/stored view root checks for canes/impl methods/lambdas/
  closures; hidden region-scheme worklist inference for canes/impl methods
  (including inherited defaults), contract promise refinement, dynamic/bound
  contract calls using contract schemes; guard-derived view invalidation after
  `guard-release!`; spawn capture `Transfer`/`Share` validation including
  captures that appear only as `put!` targets. Whole-binding `put!` reinitializes/
  re-arms cleanup bookkeeping.
- **Compile-time evaluator (`const_eval.rs`):** validates allowed pure
  expressions/static handle constructors, rejects forbidden effects/handles/
  cycles with location-bearing diagnostics, builds cross-set dependency graph
  and deterministic topological order, evaluates with step/depth/value-size
  limits, and exposes init/static-drop order to backends.
- **Range analysis (`range.rs` in the seed; token-level interval/safe-op
  analyzer in `compiler/compiler.crips`):** proves some integer operations/loop
  guards cannot overflow so the native backend may elide checks; unproven
  operations stay checked by design. The self-hosted analyzer is conservative:
  functions with bodies over 3000 tokens, programs over 30000 flattened tokens,
  or unsupported forms skip elision entirely.

### 3.2 Runtime/backend enforcement

- Checked bounds in list/bytes/text/deque/map/set/arena/array/SIMD-lane
  accessors and `at`/`set-at!`/`pop!`; traps call `crips_panic` (print
  `panic: ...`, `abort()`).
- Width-aware checked arithmetic in both backends: native uses
  `__builtin_*_overflow`, zero checks, signed `MIN/-1` guards, checked `abs`,
  checked conversions, and bit-level width-masked shifts for all widths; the
  interpreter uses width-aware `i128` checked operations. Signed `% MIN -1`
  returns 0; signed `/ MIN -1` and `abs(MIN)` trap; float→int conversions trap
  on NaN/Infinity/out-of-range; integer narrowing/widening wraps/extends per
  spec; `to-char`/`to-bool` bounds-check; floats follow IEEE-754 in both
  backends.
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
- Eager `const`/`static` lowering: both backends compute deterministic
  `decl_eval_order` across sets and run initializers once before `main`/tests
  (CTFE validates purity/limits/cycles/traps at compile time); literal
  primitives may be inlined. Composite static storage is protected by generated
  `crips_statics_init`/`crips_statics_shutdown` hooks on every orderly exit
  (including error-Outcome exit) dropping values in reverse order before
  `crips_runtime_cleanup`; no lazy `pthread_once` path remains.
- Task runtime: task cores with mutex/condvar join, structured scope task-list
  cleanup joining un-awaited tasks, and a stackful `ucontext` work-stealing
  scheduler; each task owns a refcounted cancellation token linked to its
  parent, parent-link checks propagate cancellation without child traversal,
  and checked await releases discarded result values before returning
  `Err(Cancelled)`. Synchronous blocking syscalls are offloaded to a blocking
  pool; async jobs snapshot owner tokens and cooperative waits/helpers poll
  token cancellation and release slots promptly. File/TCP/UDP helpers use
  cooperative nonblocking/poll waits; DNS/hostname lookups use an owned joined
  resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16), abandoned requests are
  reaped, and resolver workers join at shutdown (no detached helpers). An OS
  `getaddrinfo` already running remains uninterruptible while its abandoned
  result is discarded.
- Synchronization runtime: compiler-native Mutex/RwLock values with generated
  guards and scoped closure APIs; contended lock acquisition from a task loops
  `trylock` + `crips_coro_sleep` to yield the worker instead of blocking it
  (non-task callers block normally); guard cleanup auto-releases on scope exit
  and explicit `guard-release!`; unsafe marker impls are restricted to local
  blueprints. Also pthread mutex/rwlock/condvar/barrier, C11 atomics
  (`_Atomic`/`atomic_*`, explicit memory order mappings), channels, async helper
  pool.
- Sanitizer tooling: compiler native `run`/`build` accept `--sanitize[=SPEC]`
  and `CRIPS_SANITIZE`; `tests/run_native_tests.sh` defaults to
  `address,undefined` (ASan+UBSan with leak detection), and
  `CRIPS_SANITIZE=thread` provides a TSan mode.

### 3.3 Borrow/region dataflow formal model

The seed borrow checker is an explicit place/loan/CFG dataflow analysis rather
than a lexical ad-hoc pass; this is an engineering formalization, not a
mechanized proof.

- **Places:** a place is `(root binding id, field path)`. Paths use statically
  known field projections; unknown indices/aliases collapse conservatively to
  the enclosing root/container. Moves and reinitializations are tracked per
  place path; `put!` reinitializes a path or whole root and re-arms cleanup
  bookkeeping. Two paths overlap iff one is a prefix of the other.
- **Loans:** a `view`/`edit` loan carries kind, root places/origins, and a
  liveness/last-use marker. Returned/stored views must point only into
  surviving `view`/`edit` parameters; origins propagate through constructors,
  fields, lists, closures, and calls. Lock-guard-derived views point at the
  guard binding root and become invalid roots after `guard-release!`.
- **Abstract state:** per program point the state is the finite combination of
  `(binding id, path) -> moved/initialized`, live loan bindings with origin
  sets, and branch/loop-merge states. Control flow (sequence, if, match, loops
  with break/continue/fallthrough, returns) is traversed by monotone transfer
  functions; joins use union of moved/loan-dependency state (conservative for
  read/write safety). Loop move/loan state is solved by a budget-free worklist
  until state equality; the state space is finite (finite bindings/paths) and
  transfer functions are monotone, so iteration stabilizes. Non-stabilization
  is reported as an internal compiler error rather than using an approximation.
- **NLL/last use:** a binding's loan ends at its last CFG use along paths;
  branch-local last-use markers are suspended for branch checks and merged at
  joins so a view live on one branch remains live after the join unless ended
  on all paths. Mutating/editing a dependency is allowed after the last use of
  all views depending on it.
- **Closures/helpers and region schemes:** closure values carry the origin set
  of captured view loans while the closure can be invoked/passed/stored.
  Named canes/impl methods (including inherited defaults) have finite schemes
  `Scheme: callee -> Set(param indices)` representing which input parameters a
  returned view/aggregate may depend on. Schemes start at the top element (all
  parameters) and shrink monotonically via a worklist until the equations reach
  a fixed point; every intermediate/result set is recorded to detect
  non-monotone or non-stabilizing solvers. Calls substitute actual argument
  origin sets for the callee's scheme; calls outside recorded schemes
  conservatively propagate all argument/closure origins.
- **Contract schemes:** a contract method declaration defines a promise from
  its signature: direct `view Self`/associated `Self::Item` returns depend only
  on the receiver input; other direct view returns depend on matching view/edit
  parameters (falling back to all parameters when no parameter matches); nested
  aggregate returns containing views conservatively depend on all parameters.
  Implementation schemes must be subsets of the promise; static calls refine
  via the concrete impl scheme, while `any`/bounded calls use the contract
  promise.
- **Soundness assumptions / boundaries:** the analysis assumes whole-program
  checking, no unsound unsafe code, and the checker's conservative collapse of
  unknown paths/aliases/higher-order calls. Because it over-approximates in
  those cases it may reject valid edge programs; under-approximation is not
  intended, but the correctness of the Rust implementation, unification/
  normalization, and monotone solver is trusted/empirically tested rather than
  machine-verified. Lock/reference runtime lowering relies on generated guards
  and cooperative blocking primitives (tested under sanitizers/TSan).

## 4. Property-by-property argument and safety limitations

### 4.1 P1/P2/P3 — Ownership, views, regions, cleanup

**Argument for the checked subset:**

- Place/path-aware moves are tracked for `take` calls, non-`Copy` initializations,
  constructor/list/box/field stores, partial field moves, returns, `put!`
  reinitialization, and moves into spawn. After a move the place is unusable
  until reinitialized; `put!` evaluates the new value, releases the old value,
  then stores the new value.
- Loop-carried move/loan state uses the CFG worklist fixed point over body
  fallthrough, `continue`, `break`, and `while`/`for` condition paths (no
  fixed pass cap; non-stabilization is an internal error). Unreinitialized
  moves are rejected; valid branch/loop reinitialization is accepted.
- Whole-binding `put!` re-arms the drop/cleanup guard; the interpreter clears
  the moved/dead marker on the binding. Drop guards are emitted per owning
  binding/parameter with an `alive` flag; moved sources disarm guards before
  transfers and callee `take` guards adopt values. Locals drop in reverse
  declaration order; record/choice fields drop in declaration order;
  containers recurse. Shared mutable capture cells release their stored value
  once on last release.
- Owned `Text` values carry allocation owner headers attached to thread-local
  temp frames; adoption detaches into a guard, escapes move ownership outward,
  and temp frames release unadopted temporaries at block/function exit. The
  interpreter mirrors observable `Release` effects after events/statements and
  drops with its own frame keyed by `Rc` identity.
- View returns from canes/impl methods are checked for surviving parameter
  origins and region schemes record contributing parameters. Schemes are solved
  by monotone worklist iteration (no pass cap) across canes/impl methods
  including inherited defaults; contract promises are refined by impls and used
  by dynamic/bounded dispatch.
- Closure-returned/aggregate/stored views are validated (no local/alias/take
  escapes), propagate roots through constructors/fields/`put!`/closures/lists,
  and lower consistently in both backends. NLL last-use and disjoint field
  paths allow valid reuse while rejecting overlapping edits/uses. Lock guards
  cannot escape/capture/await; guard-derived views are invalidated at release
  or escaping scope.
- Static values with drop helpers are dropped in reverse init order on orderly
  exit before the runtime allocation-registry safety net; panics abort without
  cleanup. Guard-owned locks auto-release on scope exit or explicit release.

**Limitations / assumptions:**

- **Conservative precision boundaries.** Unknown indices/aliases collapse to
  roots; aggregate/stored views and higher-order/closures without inferred
  schemes fall back to all-input origin propagation; contract aggregate view
  promises over-approximate. These may reject valid edge programs but do not
  intentionally ignore dependencies. The formal model is an engineering
  dataflow argument, not a mechanically verified lattice proof.
- **Panic cleanup.** C `cleanup` guards and interpreter drop frames do not run
  across abort/panic. P3 holds on normal/error-outcome exit, not abort paths.
- **Leak guarantees.** Runtime cleanup frees registered allocations at exit;
  raw `alloc` memory is not registered and must be freed by unsafe code. Some
  paths still benefit from `crips_runtime_cleanup` as a safety net (e.g.
  `LeakFree`).
- **Call-order assumption.** Programs must not rely on C's unspecified function
  argument evaluation order where observable; the interpreter evaluates
  left-to-right while generated C does not guarantee that order beyond source
  sequencing.

### 4.2 P4 — Types, exhaustiveness, bounds, dynamic dispatch

**Argument:**

- The checker rejects ill-typed bindings/calls/returns/matches; match
  exhaustiveness handles booleans, choices (qualified/nested names), records,
  and or-patterns, excludes guarded arms, and requires external catch-alls for
  hidden private cases. Front-end layout analysis rejects by-value infinite
  recursive blueprints with field-path diagnostics before codegen.
- Field/case visibility and constructor/field namespaces are enforced per
  canonical defining set/blueprint; private fields/cases reject external
  get/put/construct/pattern paths, and constructor resolution uses expected type
  + lexical imports with `Blueprint::Case` qualification.
- Contract associated types/projections normalize through concrete impls and
  generic bounds; impls are checked for missing/extra/duplicate bindings;
  orphan/local coherence requires the impl set to own the contract or outer type
  constructor; generic-overlap coherence alpha-renames and unifies impl heads
  (contract identity + contract args + receiver type) and rejects overlapping
  implementations. Method calls collect accessible contracts/bounds/impls and
  require a unique applicable candidate unless qualified as
  `Contract::method ...`.
- Dynamic coercion to `(any Contract Type* ...)` requires an impl matching
  receiver, contract type arguments, and associated bindings; Any-to-Any
  coercion requires matching contract identity/arguments. Dynamic dispatch uses
  generated tag switches over concrete program types with a defensive panic for
  missing cases; edit writeback is limited to direct mutable places and falls
  back safely to copies on escape.
- `Error-From` is an ordinary Prelude contract with `take` receiver; `?`
  resolves a unique conversion impl (or matching generic bound), records the
  impl/substitution, and both backends invoke it only on the `Err` path;
  success paths perform no conversion. Bound checking verifies receiver and
  target type arguments.
- `Copy` field validation and `Release` conflict/signature validation prevent
  marker contradictions. `Transfer`/`Share` marker contracts combine exhaustive
  structural classification with gated local `unsafe-implement`; guard and lock
  misuse (escape, copy, closure capture, await while held, use after release)
  is rejected.
- Fixed-size `Array<T,N>` enforces compile-time literal length/arity/element
  type and emits checked indexing with unsafe unchecked variants; map/set/
  smart-pointer operations enforce element/cell/refcell types; SIMD families,
  lane counts/types and constant lane bounds are checked at compile time with
  runtime bounds checks for dynamic indices.
- Compile-time `const`/`static` validation rejects forbidden effects, mutable
  state, non-whitelisted canes, handle creation in `const`, direct
  Mutex/RwLock static values, cycles, bad types, and traps; both backends run
  deterministic eager init/order and exit drops.

**Limitations:**

- Exhaustiveness does not include float/byte patterns (not in the language);
  unreachable-arm detection only catches arms after an unguarded catch-all, so
  redundant literal arms can go unreported (not unsoundness by itself because a
  runtime non-exhaustive fallback panic exists).
- Dynamic handles cannot dispatch methods returning `Self` and require all
  associated types fixed; escaped `any` handles clear writeback origins and use
  copy semantics; generic dynamic dispatch enumerates concrete program types.
- CTFE validates and evaluates with limits but native composite const/static
  values are initialized by deterministic startup code rather than embedded
  fully as static data; panics/aborts skip static exit drops; `const` cannot hold
  shared handles and direct `static` Mutex/RwLock values are rejected (wrapped
  values are supported).
- Borrow/checker over-approximations and contract aggregate-view all-input
  promises may reject valid edge programs; the checker remains an engineering
  dataflow formalization, not a mechanized proof.

### 4.3 P5 — Arithmetic safety

**Argument:**

- Native codegen emits `__builtin_*_overflow` checks for `+ - *` and unary
  minus, zero checks for `/` and `%`, and width-specific signed `MIN/-1` guards
  for every signed width: `/ MIN -1` traps via
  `crips_panic("integer overflow")`; `% MIN -1` returns 0 without C UB;
  `abs(MIN)` traps for all signed widths and floats follow IEEE; shifts check
  `0 <= count < width`, mask left-shift bits modulo 2^width, sign-extend signed
  right shift and use logical unsigned right shift; conversions wrap/truncate
  or trap on NaN/Inf/out-of-range per target; `to-char`/`to-bool` bounds-check;
  `min`/`max` preserve numeric types with defined NaN semantics.
- The interpreter computes width-aware `int_operand` values and checks
  `int_width_fits` after unary/binary operations, traps on div/mod zero,
  `MIN / -1`, `abs(MIN)`, bad shift counts/conversions, and returns 0 for signed
  `MIN % -1`; it matches native bit-level shifts, float rounding, min/max NaN
  and conversion rules across widths.
- Float division is IEEE-754 in both backends (`/ 1.0 0.0` → `inf`,
  `-1.0 / 0.0` → `-inf`, `0.0 / 0.0` → `NaN`); both evaluate `NaN != NaN`.
- Unsafe `unchecked-*` operations bypass checks and are gated by `unsafe`;
  checked operations have no C UB on edge inputs under UBSan.

**Limitations:**

- Range-analysis check elision is trusted as part of the compiler front end;
  unproven operations remain checked, and the self-hosted analyzer skips
  elision for large or unsupported functions as documented in §3.1. Unsafe
  `unchecked-*` remain caller-owned UB boundaries. All safe edge semantics are
  specified/tested by the arithmetic/native_fail suites.

### 4.4 P6 — Data-race freedom (`Transfer`/`Share`, tasks, syncing)

**Argument:**

- `spawn` capture checking inspects free variables of the spawned expression,
  including captures that only appear as `put!` targets: borrowed/`view`
  captures require the inner type to be `Share`; moved non-`Copy` captures
  require `Transfer`.
- `Transfer`/`Share` are Prelude marker contracts with exhaustive structural
  classification (scalars/Text/Bytes/Range/SIMD/token/records/choices,
  Task/Array/containers/Arc/Mutex/RwLock with the documented dependencies) and
  gated local `(unsafe-implement Transfer|Share Blueprint)` opt-ins; built-in/
  foreign marker impls and non-unsafe marker impls are rejected. `Rc`, `Weak`,
  `Cell`, `RefCell`, `RawPtr`, `Any`, `Cane`, guards, edits, tasks (for Share),
  and unbounded generic parameters are excluded. Bounds `(Transfer T)`/
  `(Share T)` are checked at call sites.
- Native task capture emits cloned/retained captures into closure environments;
  captured mutable `var`s share refcounted locked cells whose whole-variable
  reads/`put!` are synchronized across tasks (including `put! x (+ x 1)` under
  the recursive lock). Mutable cross-task state beyond those cells uses
  compiler-native `Mutex`/`RwLock` safe guards/scoped APIs or legacy
  `Concurrency` primitives backed by pthread locks/C11 atomics (`_Atomic`,
  explicit orderings, fences). Guard values are move-only, non-Copy/Transfer/
  Share, cannot escape/capture or be held across `await`, and their views are
  invalidated by `guard-release!`/scope exit. Runtime `crips_shared_i64` helpers
  use atomic refcounts with compare-exchange upgrade and panic on use-after-drop/
  double-drop.
- Cancellation: every task owns a refcounted token linked to its parent; cancel
  requests set an atomic flag and parent-chain checks propagate downward without
  child traversal; parent/child awaits propagate cancellation and async jobs
  snapshot an owner token observed by cooperative waits/helpers. Checked await
  releases discarded results; cancellation after join is harmless; child cancel
  never propagates upward.
- Structured scope tasks are joined at block exit in native code
  (`crips_tasklist_cleanup`), preventing a spawned task from outliving stack
  captures. Task result buffers are freed on `await`; task cores are
  reference-shared and joined at shutdown.
- Async helper ownership: file/TCP/UDP helpers use cooperative nonblocking/poll
  waits and observe task/owner cancellation, unwinding/releasing pool slots
  promptly on cancellation/deadline. DNS/hostname lookups run on an owned joined
  resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16); abandoned requests are
  reaped, resolver workers join at shutdown, no detached helpers remain. An
  in-progress OS `getaddrinfo` is uninterruptible; cancellation returns promptly
  and discards the stale result/request.
- Contended compiler-native lock acquisition from a task uses try-lock +
  scheduler sleep, yielding the worker instead of blocking it on a mutex held by
  another task; non-task callers block normally. Legacy raw wrapper locks use
  the same cooperative primitive.

**Assumptions and limitations:**

- Race-freedom relies on the **safety of the `lib/Concurrency.crips` /
  `lib/SmartPointers.crips` / `lib/Async.crips` wrappers, runtime C code, and
  user `unsafe-implement Transfer/Share` obligations**, which use `extern`/
  `unsafe`/marker opt-ins internally. The marker checks do not verify the
  implementation of those abstractions or user obligations.
- The eager interpreter does not exercise real races: spawn runs inline, channel
  receives panic rather than block, async file jobs are deterministic
  emulations, and UDP/DNS/TCP async is rejected. Concurrency claims therefore
  rest primarily on native fixtures (including worker-repetition and TSan).
- TSan mode runs the native suite cleanly but is empirical evidence, not a proof
  of race-freedom; TSan/loom-style exhaustive verification is not present.
- Shared mutable capture cells synchronize variable reads and whole-variable
  `put!`. Interior mutations of an enclosing collection value (for example
  `push!`/`set-at!` on a captured `List`, or field writes inside a record) are
  not automatically protected by the cell mutex when accessed concurrently from
  multiple tasks; use explicit synchronized standard types for concurrent
  interior mutation. The interpreter matches shared-cell observable semantics
  and cleanup timing, but its tasks remain eager.
- `Share` allows `Bytes`/`Text`; these are immutable through read-only views by
  the borrow rules (writes require mutable ownership/edit), so read-only
  sharing is intended race-free as long as borrow rules hold; borrow checker
  assumptions therefore also affect shared views.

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
- Syntax objects carry scope sets plus definition-site context (local
  declarations, imports/aliases/exports, visible constructors and contract
  methods). Quasiquote tags template syntax with a fresh introduction scope and
  the macro's definition context; template free identifiers are canonicalized to
  hidden defining-set/import symbols, while call-site arguments retain caller
  context. Unbound definition-site identifiers are compile errors even if the
  use site defines the spelling.
- Binder renaming covers typed/untyped `let`/`var`, nested `do`/`unsafe`
  sequences, anonymous cane/closure typed/moded params, `for` destructuring,
  `match` nested/or patterns/guards, and nested macro layers; `gensym` produces
  deterministic fresh names. Constructors/contract methods in templates are
  rewritten to qualified definition-context hidden forms.

**Limitations:**

- Macros generate arbitrary code still subject to normal type/ownership/unsafe
  checks after expansion; expansion happens before parsing/checking, and
  diagnostics point to preserved macro definition/use source locations.
- Definition-site context is collected syntactically from loaded sets before
  full type checking; ambiguous definition-site contract methods/constructors
  error conservatively, and dynamic-any type canonicalization relies on global
  contract identity rather than module-local transport.
- Fuel resets per macro invocation; total compile-time work is bounded per
  macro call rather than globally across a program; expansion depth limits
  recursive expansion.

## 5. Verifier/runtime invariants and assumptions

- **Whole-program invariant:** all sets are loaded and checked together; source
  import cycles are loaded once. Borrow/region fixed points use finite-state
  monotone worklists with no pass cap; non-stabilization is reported as an
  internal compiler error rather than falling back to an approximation.
- **Codegen invariant:** guards are scoped `__attribute__((cleanup))` locals
  whose lifetimes follow C block exit; `return`/`break` generation relies on C
  cleanup execution (including lock-guard release). `take` parameters adopt into
  callee guards; `put!` drops old values only after evaluating the new value
  (`__nv` built before drop/store; shared-cell assignment and RHS run under the
  cell recursive lock; whole-binding `put!` re-arms the guard `alive` flag).
  Text escape/adopt bookkeeping assumes temp frames nesting matches lexical
  scopes; branches that statically may allocate text emit temp frames. Shared
  capture cells release via cleanup guards/closure-environment destructors; the
  last release runs the value destructor once. `const`/`static` declarations
  follow `decl_eval_order`: `crips_statics_init` runs once before `main`, and
  `crips_statics_shutdown` drops statics in reverse order on every orderly exit
  (normal/error-outcome) before `crips_runtime_cleanup`; there is no lazy
  `pthread_once` storage. Nested closure captures resolve concrete types via
  substitution so env fields match captured locals.
- **Runtime invariant:** `crips_xmalloc` registry is mutex-protected and freed
  at `crips_runtime_cleanup`; scheduler/blocking/async helper and DNS resolver
  shutdown happens before registry free; task result buffers are freed once on
  await (or dropped once if discarded by canceled `await-checked`); task tokens
  are refcounted with atomic cancel flags/parent links and remain valid after
  join; cooperative lock acquisition yields tasks rather than blocking workers;
  generation tags prevent stale async handles from aliasing reused slots;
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
| Interpreter conformance + compile-fail | `bash tests/run_tests.sh` | `73/73` files ok, `253` tests passed, `0` failed; `129/129` compile-fail; `TOTAL: 382 passed, 0 failed` |
| Native semantic fixtures (default ASan+UBSan) | `bash tests/run_native_tests.sh` | `native sanitizer: address,undefined`; `native conformance: 127 passed, 0 failed` (`45` fixture files + `41` `native_fail` cases ×2 modes = `82` checks; `17` output-checked worker/stress reruns checked separately) |
| Native TSan mode | `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` | `native sanitizer: thread`; `native conformance: 127 passed, 0 failed` |
| Compiler bootstrap fixed point | `bash compiler/build.sh` | stage2 = stage3 byte-identical; fixed point OK (~30.1 s bench) |
| Compiler tests | `bash compiler/tests/run.sh` | `23 run, 20 conformance, 177 rejected, 0 failed` |
| Benchmarks | `node benchmarks/measure_crips.mjs --runs 7` | all five workloads beat Blood/Rust (geomean 1.380×/1.273×); `benchmarks/REPORT.md` and `benchmarks/out/` refreshed |

The extra output-checked reruns are `WorkStealing.crips`,
`AsyncIOCompletes.crips`, `CancellationNative.crips`, `CancellationAsync.crips`,
`MutexRwLockNative.crips`, and `MutexCoopNative.crips` with
`CRIPS_WORKERS=1/2`, `AsyncIOCompletes.crips` with
`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2`, `CancellationStress.crips` with
`CRIPS_WORKERS=1/2/4`, and `AsyncCancelStress.crips` with
`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1`.

How the evidence maps to claims:

- **Compile-fail cases** (`tests/compile_fail/`, 129 cases): cover syntax/type
  mismatches, unknown names/fields/cases, exhaustiveness/unreachable arms,
  orphan/overlap/duplicate impls, associated binding/projection/dynamic-any
  mismatches, contract visibility/ambiguity, private field/case access and
  constructor/qualification ambiguities, Error-From missing/wrong/ambiguous/
  bound-target/signature cases, Transfer/Share marker misuse/bounds, lock
  guard copy/escape/view-after-release/await/capture, cancellation/await misuse,
  macro definition-site unbound identifiers/constructors, const/static CTFE
  restrictions/cycles/types/traps/size/handles/static Mutex by value, infinite
  recursive layouts, Task annotation/await errors, borrow/region counterexamples,
  arithmetic/take-view/Copy/Release/Array/asm/SIMD/smart-pointer errors.
- **Interpreter conformance** (`tests/conformance/`, 73 files/253 tests): covers
  records/choices/visibility/namespaces, generics, contracts/associated types/
  coherence/ambiguity/Error-From/bounds, outcome/`?`, closures including shared
  mutable captures and returned-closure cleanup, loops, loop/borrow precision
  fixed points, builtins, `Array<T,N>`, bucketed `Map`/`Set`, macros/
  definition-site hygiene, modules/imports/re-exports/const/static cross-set
  order, eager tasks/token cancellation/checked await, unsafe and structured
  `asm` operands, Release/Copy observable order, dynamic dispatch/any contract
  args/edit-through-any, iterators, 128/256-bit SIMD, compiler-native smart
  pointers/locks/RwLock guards and library wrappers, stored/closure/helper
  views, smart-pointer/collections/allocator/strings/parallel APIs, async file
  emulation, arithmetic/conversions/static handles, stdlib sets, and cross-set
  regional inference. Helper files with no tests are loaded by importing files.
- **Native fixtures** (`tests/native/`, 45 files) run under ASan+UBSan by
  default: cover contracts/associated dynamic dispatch, deterministic `Release`
  order/drops/static exit drops, auto-join, Copy values, cleanup fixtures
  (`LeakFree`, `TextClosureLeak`, `ScopeExact`, `MutableClosureLeak`), mutable
  closure sharing, compiler-native Mutex/RwLock/guard cooperative contention,
  cancellation tokens/parent propagation/async-owner-token cancellation/stress,
  visibility across sets, recursive layouts/const-static handles, concurrency
  primitives/TCP, smart pointers/collections/allocator, `Array`, bucketed
  `Map`/`Set`, `asm` operands, work stealing, async file/TCP/UDP/DNS cancellation
  stress with release/slot reuse and worker/IO/DNS variants, iterators, parallel
  lists, SIMD, arithmetic/static eager initialization, loop moves, native macros,
  stored/closure views, borrowed contract-scheme views, and unsafe surface.
  `tests/native_fail/` adds 41 cases run in both native and interpreter modes
  (arithmetic overflow/zero/`MIN/-1`/`MIN% -1`/`MIN / -1`/abs/shift counts/
  float-to-int/char/bool conversions, array bounds, loop move rejection,
  RefCell borrow conflict, await-twice, static error-exit drop).
- **Compiler tests**: 23 valid/conformance runs plus 20 seed conformance files
  exercise loops, records/choices, imports, prelude, generics/contracts/defaults/
  generic impls, closures (including lifecycle/mutable cells/list ops/record
  fields/view origins), shared tasks/task pool/auto-join, path/match/loop-fixed-
  point moves, NLL/view origins, Copy/ownership, macros, unreachable code, and
  advanced type/checker conformance. All 129 `tests/compile_fail` cases plus 48
  compiler-local rejected programs cover rejections (177 total). Coverage is
  still partial for parity: only 20 of 73 conformance files run here, and the
  parity script checks all conformance files but only imports each library set
  and matches diagnostic substrings.
- **Sanitizer evidence:** every native fixture and `native_fail` run is
  instrumented with ASan+UBSan by default (`address,undefined`, leak detection,
  abort on error) and passes `127/0`; `CRIPS_SANITIZE=thread` runs the same suite
  under TSan and passes `127/0`. `LeakFree` still benefits from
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
- **`static`/`const` semantics fixed:** compile-time validation/CTFE with
  step/depth/size limits, cross-set dependency cycle diagnostics, deterministic
  topological init order, eager startup initialization (no lazy `pthread_once`),
  and reverse-order static exit drops on orderly/error exits in both backends.
- **Item-2 language/checker workstreams implemented:** L1 associated types/
  projections, dynamic existential bindings, deterministic accessible
  method resolution/qualification, orphan/local + generic-overlap coherence;
  L2 private fields/cases, hidden-case exhaustiveness, per-blueprint/set
  constructor/field resolution and `Blueprint::Case`; L3 Prelude `Error-From`
  contract with both-backend conversion lowering, generic/bounded conversion,
  success-path no-call, and receiver+target bound checking; L4 `Transfer`/
  `Share` Prelude contracts + gate `unsafe-implement` over exhaustive
  classification, safe compiler-native `Mutex`/`RwLock` guards/scoped APIs and
  cooperative task lock acquisition; L5 task tokens, parent-link propagation,
  `Cancelled`/`Error-From`, `await-checked` with discarded-result drops, async
  job owner-token cancellation; L6 place/loan CFG worklists with no pass caps,
  NLL, closure/helper/contract/dynamic schemes, guard-view invalidation and
  >64-chain stress; L7 definition-site macro hygiene for free symbols,
  constructors, contract methods and full typed/moded binder shapes; L8 CTFE/
  order/cycles/exit drops; L9 front-end layout cycles and `(Task T)`; L10
  `abs(MIN)`, shift count/bit semantics, checked conversions, min/max NaN and
  range-analysis coverage.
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
- **Benchmark gate refreshed:** current-main rerun with the self-hosted
  compiler verifies all five workloads beat Blood and Rust with identical
  checksums; geomean 1.380× vs Blood and 1.273× vs Rust, binaries 12.53×/41.73×
  smaller, compile 6.88×/16.14× faster (`fib` 20.54 ms, `sieve` 11.90 ms,
  `mandelbrot` 122.77 ms, `matmul` 22.68 ms, `text` 38.50 ms). Native clang
  flags now make `-fno-stack-protector` explicit after a measured sieve
  regression with the distro default stack-protector-strong, and align
  functions to 64 bytes with `-fno-plt` for the self-hosted build.

### 6.2 Remaining safety/verification gaps

The full current limitations are consolidated in `docs/SPEC.md` §17 and
`docs/plans/crips-language-plan.md`. Safety-relevant open items are: no
mechanized formal soundness/1.0 proof; conservative borrow/region-scheme
boundaries (unknown aliases/merge/higher-order fallbacks, aggregate contract
view promises); interpreter eager-task/async/extern/pointer/asm differences;
OS `getaddrinfo` uninterruptibility; shared mutable capture interior-mutation
caveat; CTFE composite values rerun at deterministic startup/native limits and
no static drops on panic; dynamic-dispatch escaped-handle copy fallback and
`Self`-return rejection; lock poisoning not modeled; crips-compiler guarantees
limited to its documented surface/tests with full seed parity still open
(§16.4–§16.5 of `SPEC.md`); TSan/loom-style exhaustive concurrency verification
absent; C argument evaluation order unspecified; raw `alloc` memory untracked;
panic cleanup not guaranteed; 256 KiB task stacks can overflow under deep task
recursion.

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
