# crips compiler architecture

The compiler is a Rust crate at `compiler/` (no external crates).

## Pipeline

```
source (.crips)
  → sexpr.rs      reader: S-expressions, spans, strings/bytes/chars, comments
  → expand.rs     hygienic pure macro expander (fuel-limited sandbox, alpha-renaming)
  → ast.rs        AST + type expressions + declaration parser
  → check.rs      sets/imports, local type inference, blueprints/choices, generics,
                  contracts, static + dynamic dispatch, exhaustiveness, `?`/Outcome,
                  unsafe context checks, transfer/share checks
  → borrow.rs     territories: moves, edit exclusivity, stored-view liveness,
                  view-escape/region-scheme inference, task capture rules
  → interp.rs     tree-walking interpreter (same typed AST/resolution tables)
  → codegen.rs    native lowering to C11 (compiled by clang/LLVM -O3 -flto)
  → runtime.c     tiny runtime: strings, bytes, checked arithmetic traps, threads
```

Supporting modules: `range.rs` (interval/overflow-elision analysis), `loader.rs` (set/import resolution and embedded Prelude), `tools.rs` (benchmark and binary profile tools).

## Language implementation highlights

- **Reader** supports signed/unsigned literals with suffixes, hex/bin/oct, floats, chars (`#\a`), UTF-8 text with escapes, byte strings, quote sugar for macros.
- **Macros** are compile-time pure functions over syntax with quotation/quasiquotation and automatic binder hygiene; fuel limit 100k steps and expansion depth 128.
- **Types** include records, choices, generic blueprints with defaults (`Outcome T (E Problem)`), parameter modes (`view`/`edit`/`take`), first-class cane types, `(any Contract)`, `(Task T)`, ranges, Lists, fixed-size `(Array T N)` with compile-time length arguments, Box, and primitive widths.
- **Inference** is unification-based per body; public signatures are explicit; numeric literals adapt to expected widths and overflow-range check.
- **Contracts** support concrete and generic implementations with `where` bounds, default methods, static monomorphized dispatch, bound-method dispatch inside generics, and dynamic dispatch via `(any Contract)` (interpreter and native tag-switch).
- **Exhaustiveness** checks choices, booleans, nested records/choices, or-patterns, and unreachable arms.
- **Ownership/territories** tracks moves (take params, constructors, returns, put! reinitialisation), exclusive edits, shared stored views with last-use (non-lexical) expiry, view-return dependencies and escape rejection, plus Transfer/Share capture validation for `spawn`.
- **Interpreter** shares the resolved side tables (`expr_ty`, `resolved`, `call_modes`, `call_impls`) so semantics match compiled code; used for `test` and `run --interp`.
- **Native backend** emits unboxed monomorphized C with checked arithmetic/division/bounds, match lowering, closures with env structs, generic cane/impl monomorphization, static and dynamic contract dispatch (concrete + generic impls, edit-through-`any` writeback), bytes/list/array/box helpers, deterministic `Release`/List/Array/Bytes/Box cleanup guards, and pthread-based spawn/await tasks with structured auto-join. clang/LLVM performs optimization, bounds-check elimination, inlining and vectorization.
- **Inline `asm`** is parsed and validated in the type/unsafe checker as structured operand clauses (`out`, `in`, `in-out`, `clobber`) with GCC/Clang constraint syntax and mutable-place/scalar-type checks; the native backend lowers it to extended `__asm__ volatile` with C-escaped templates, constraints, and clobber strings. The interpreter mirrors operand evaluation/writeback and emulates a small integer instruction subset for conformance tests.
- **Range analysis** (`range.rs`) computes intervals over mutable locals, loop guards, monotone counters and accumulators to elide provably-safe overflow checks; unproven operations retain checked semantics.
- **Optimizations** also include fused checked multiply-add and checked unsigned self-tail accumulator lowering.

## Self-hosted compiler

`selfhost/compiler.crips` compiles crips, including its own source, to a C11 fixed point. It supports sets/imports, consts, records/choices and pattern matching, loops, floats, generic runtime lists, prelude `Outcome`/`Maybe`/`Problem`/`Ordering` with `?`, generic blueprints/canes, contracts and generic implementations, macros/quasiquote, closures with refcounted environments/destructors and locked refcounted mutable captures, inline spawn/await on a work-stealing task pool, ownership/Copy/view-NLL checks, cleanup helpers and basic static checking. `bash selfhost/build.sh` verifies stage2 = stage3; `bash selfhost/tests/run.sh` verifies valid and rejected programs. Self-hosting is complete.

## Performance requirement

Beating Blood and Rust on speed and binary size is a hard requirement. `benchmarks/measure_crips.mjs` verifies checksums on five workloads and compares against Blood and Rust baselines; `crips bench` and `crips profile` measure individual programs and section sizes.

## Tests

- `tests/run_tests.sh` runs interpreter conformance tests and compile-fail cases.
- `tests/run_native_tests.sh` runs native semantic fixtures.
- `selfhost/build.sh` and `selfhost/tests/run.sh` verify the selfhost fixed point and tests.

## Known limitations / implementation notes

- Deterministic `Release` and container cleanup are emitted in native code and mirrored for observable interpreter `Release` effects. Owned `Text` values use refcounted allocation ownership and territorial temp frames for scope-exact temporary reclamation; closure environments are reference counted and released with the closure value. Hidden region schemes are solved to a fixed point across canes/impl methods and used to refine view dependency tracking.
- Dynamic dispatch through `(any Contract)` boxes concrete values at coercion; edit-through-`any` writes back for direct mutable places and clears writeback origin on returns/closure captures (escaped container handles fall back to copy semantics). Generic impls are dynamically dispatched by compile-time candidate enumeration.
- Structured task scopes auto-join un-awaited tasks and share a runtime task core; runtime uses a stackful work-stealing worker pool of user-level coroutines so `await`/async I/O waits suspend without blocking workers. Synchronous blocking syscalls run on a dedicated blocking pool. Async file/TCP/UDP/DNS jobs use generation-tagged refcounted handles with release/slot reuse, cancellation/timeout wrappers, and shrinking slot tables. File/TCP/UDP waits are cooperative nonblocking/poll operations with cancellation/deadline checks, and hostname lookups run as refcounted requests on an owned resolver pool (`CRIPS_DNS_WORKERS`, default 4, max 16); cancelled/timed-out lookups are abandoned, their results discarded, and resolver workers joined at shutdown, so neither scheduler workers nor detached helpers are left behind.
- Compiler-native generic containers (`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`/fixed-size `Array`) and SIMD 128-bit/256-bit vector types are lowered directly by the native backend and mirrored by the interpreter. SIMD uses clang vector types with 16-byte or 32-byte alignment (`vector_size(16/32)`); `simd-sqrt`/`simd-fma` are float-only. `Map`/`Set` use bucketed hash tables with structural hashing/equality matching `==`, power-of-two growth/rehash, chained buckets, and insertion-order links for deterministic key/value/at indexing and O(1) average lookup/update/removal; nodes, buckets, and owned keys/values are released on remove/clear/drop. `(Array T N)` monomorphizes to a fixed-length struct with `clone`/`eq`/display/cleanup helpers; reads and writes are bounds-checked and non-Copy elements are released in element order.
- `lib/Allocator.crips` provides the `Allocator` contract with `BumpArena` and allocator-aware `BumpList`; `lib/Strings.crips` adds text helpers/builders; `lib/Parallel.crips` adds task-parallel reductions.
- Self-hosting is complete: the crips-written compiler compiles crips and its own source to a verified fixed point.
