# crips compiler architecture

The compiler is a Rust crate at `compiler/` (no external crates). See
`docs/SPEC.md` for implemented language semantics, `docs/SAFETY.md` for the
safety case and open gaps, and `docs/PARITY.md` for test coverage/parity.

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
                  closure/return view-escape checks, aggregate/stored-view
                  origin propagation, region-scheme inference, task captures
  → interp.rs     tree-walking interpreter (same typed AST/resolution tables)
  → codegen.rs    native lowering to C11 (compiled by clang/LLVM -O3 -flto)
  → runtime.c     tiny runtime: strings, bytes, checked arithmetic traps, threads
```

Supporting modules: `range.rs` (interval/overflow-elision analysis), `loader.rs` (set/import resolution and embedded Prelude), `tools.rs` (benchmark and binary profile tools).

## Language implementation highlights

- **Reader** supports signed/unsigned literals with suffixes, hex/bin/oct, floats, chars (`#\a`), UTF-8 text with escapes, byte strings, quote sugar for macros.
- **Macros** are compile-time pure functions over syntax with quotation/quasiquotation and automatic binder hygiene; fuel limit 100k steps and expansion depth 128.
- **Types** include records, choices, generic blueprints with defaults (`Outcome T (E Problem)`), parameter modes (`view`/`edit`/`take`), first-class cane types, `(any Contract)`, `(Task T)`, ranges, Lists, Box, and primitive widths.
- **Inference** is unification-based per body; public signatures are explicit; numeric literals adapt to expected widths and overflow-range check.
- **Contracts** support concrete and generic implementations with `where` bounds, default methods, static monomorphized dispatch, bound-method dispatch inside generics, and dynamic dispatch via `(any Contract)` (interpreter and native tag-switch).
- **Exhaustiveness** checks choices, booleans, nested records/choices, or-patterns, and unreachable arms.
- **Ownership/territories** tracks moves (take params, constructors, returns, put! reinitialisation), exclusive edits, shared stored views with last-use (non-lexical) expiry, view-return dependencies and escape rejection for named canes/impl methods/closures/explicit returns, aggregate/stored-view origin propagation through constructors, choices, `put!`, lists, arrays, boxes and closure fields, plus Transfer/Share capture validation for `spawn`. Invalid views of locals/`take` parameters/temporaries are conservatively rejected; valid stored views from `view`/`edit` parameters lower in native C (pointer fields with `get`/`put!` plumbing and ordered closure typedefs) and the interpreter.
- **Interpreter** shares the resolved side tables (`expr_ty`, `resolved`, `call_modes`, `call_impls`) so semantics match compiled code; used for `test` and `run --interp`.
- **Native backend** emits unboxed monomorphized C with checked arithmetic/division/bounds, match lowering, closures with reference-counted env structs and generated capture destructors, generic cane/impl monomorphization, static and dynamic contract dispatch (concrete + generic impls, edit-through-`any` writeback), bytes/list/box helpers, deterministic `Release`/List/Bytes/Box/container cleanup guards, scope temp frames for `Text`, and spawn/await tasks on a stackful `ucontext` work-stealing worker pool with structured scope auto-join, a dedicated blocking-syscall pool, and a lazy async I/O helper pool. clang/LLVM performs optimization, bounds-check elimination, inlining and vectorization. `const`/`static` lower to accessor functions rather than compile-time constants (see limits).
- **Range analysis** (`range.rs`) computes intervals over mutable locals, loop guards, monotone counters and accumulators to elide provably-safe overflow checks; unproven operations retain checked semantics (with documented arithmetic edge gaps such as native `INT_MIN / -1` and interpreter binary overflow—see `docs/SAFETY.md`).
- **Optimizations** also include fused checked multiply-add and checked unsigned self-tail accumulator lowering.

## Self-hosted compiler

`selfhost/compiler.crips` compiles crips (including its own source) to a C11 fixed point. It implements a documented subset: sets/imports, consts, records/choices and pattern matching, loops, floats, generic runtime lists, prelude `Outcome`/`Maybe`/`Problem`/`Ordering` with `?`, generic blueprints/canes, contracts and generic implementations, macros/quasiquote (without gensym/text helpers), closures with refcounted environments/destructors and locked refcounted mutable captures, inline spawn/await on a work-stealing task pool, ownership/Copy/view-NLL checks with repeated-iteration loop fixed points, cleanup helpers and basic static checking. `bash selfhost/build.sh` verifies stage2 = stage3; `bash selfhost/tests/run.sh` verifies valid and rejected programs. It does not cover the full seed surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD; export visibility is not enforced in selfhost (see `selfhost/README.md`).

## Performance requirement

Beating Blood and Rust on speed and binary size is a hard requirement. `benchmarks/measure_crips.mjs` verifies checksums on five workloads and compares against Blood and Rust baselines; `crips bench` and `crips profile` measure individual programs and section sizes.

## Tests

- `tests/run_tests.sh` runs interpreter conformance tests (`47` files,
  `162` tests) and compile-fail cases (`44`).
- `tests/run_native_tests.sh` runs native semantic fixtures (`24` files plus
  `2` `native_fail` fixtures and worker/async stress reruns; `28 passed`). It
  sets `ASAN_OPTIONS` but does not pass sanitizer flags to clang by default;
  see `docs/SAFETY.md` for manual ASan+UBSan runs.
- `selfhost/build.sh` and `selfhost/tests/run.sh` verify the selfhost fixed
  point and tests (`23` valid, `48` rejected).
- Full feature/test parity matrix and open gaps: `docs/PARITY.md` and
  `docs/CONFORMANCE.md`.

## Known limitations / implementation notes

- Loading is whole-program: all imported sets and the embedded `Prelude` are
  read and checked together; there are no separate-compilation interface files
  and source import cycles reuse already loaded sets rather than erroring.
- Deterministic `Release` and container cleanup are emitted in native code and mirrored for observable interpreter `Release` effects. Owned `Text` values use owner-tracked temp frames for scope-exact temporary reclamation; closure environments are reference counted and released with the closure value. Hidden region schemes are solved to a fixed point across canes/impl methods and used to refine view dependency tracking.
- **Open checker gaps:** seed `borrow.rs` analyzes loop bodies once without a
  repeated-iteration move fixed point, so a `take` move in a loop without
  reinitialization is accepted and can use-after-free/double-drop natively
  (confirmed with a local ASan probe; `docs/SAFETY.md` §6.1). Closure-returned
  views and aggregate/stored-view fields are checked and lowered consistently
  for valid view-parameter origins, with invalid local/`take`/temporary escapes
  rejected (`ViewClosureFields`, `closure_return_view_*`, `stored_view_*`).
  Mutable closure captures differ between interpreter and native. Arithmetic
  edge gaps: interpreter binary overflow is unchecked and native inline `/`
  misses `INT_MIN / -1`. `const`/`static` native accessors re-evaluate per use
  while the interpreter memoizes.
- Dynamic dispatch through `(any Contract)` boxes concrete values at coercion; edit-through-`any` writes back for direct mutable places and clears writeback origin on returns/closure captures (escaped container handles fall back to copy semantics). Generic impls are dynamically dispatched by compile-time candidate enumeration.
- Structured task scopes auto-join un-awaited tasks and share a runtime task core; runtime uses a stackful work-stealing worker pool of user-level coroutines so `await`/async I/O waits suspend without blocking workers. Synchronous blocking syscalls run on a dedicated blocking pool. Async file/TCP/UDP/DNS jobs use generation-tagged refcounted handles with release/slot reuse, tightened cancellation/helper ownership, timeout wrappers, and shrinking slot tables; cancellation/deadline returns promptly while the abandoned blocking helper may finish on the async helper pool. Language-level task cancellation propagation is not implemented (library APIs only). The interpreter executes tasks eagerly and rejects async UDP/DNS/TCP as native-only.
- Compiler-native generic containers (`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`) and SIMD vector types are lowered directly by the native backend and mirrored by the interpreter (with the noted test-coverage asymmetry for compiler-native smart pointers). `Map`/`Set` store entries in insertion order with bucketed hash lookup; fixed-size `Array<T,N>` supports literals/constructors/bounds/cleanup; `asm` supports structured operand/matching constraints and clobbers (interpreter accepts only empty/`nop`); SIMD covers the listed 128-bit and 256-bit families.
- `lib/Allocator.crips` provides the `Allocator` contract with `BumpArena` and `BumpList`; `lib/Strings.crips` adds text helpers/builders; `lib/Parallel.crips` adds task-parallel reductions.
- Self-hosting fixed point is verified; selfhost implements a documented subset (`selfhost/README.md`).
