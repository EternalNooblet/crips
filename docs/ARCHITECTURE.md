# crips compiler architecture

The compiler is a Rust crate at `compiler/` (no external crates). See
`docs/SPEC.md` for implemented language semantics, `docs/SAFETY.md` for the
engineering safety case and remaining limits, and `docs/PARITY.md` for test
coverage/parity.

## Pipeline

```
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

Supporting modules: `range.rs` (interval/overflow-elision analysis), `loader.rs` (set/import resolution and embedded Prelude), `tools.rs` (benchmark and binary profile tools).

## Language implementation highlights

- **Reader** supports signed/unsigned literals with suffixes, hex/bin/oct, floats, chars (`#\a`), UTF-8 text with escapes, byte strings, quote sugar for macros.
- **Macros** are compile-time pure functions over syntax with quotation/quasiquotation and automatic binder hygiene; fuel limit 100k steps and expansion depth 128. Hygiene is binder hygiene only (free template identifiers resolve at use sites).
- **Types** include records, choices, generic blueprints with defaults (`Outcome T (E Problem)`), parameter modes (`view`/`edit`/`take`), first-class cane types, `(any Contract)`, `(Task T)`, ranges, Lists, fixed-size generic `Array<T, N>`, Box, compiler-native smart pointers/containers (`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`), 128/256-bit SIMD vectors, and primitive widths.
- **Inference** is unification-based per body; public signatures are explicit; numeric literals adapt to expected widths and overflow-range check.
- **Contracts** support concrete and generic implementations with `where` bounds, default methods, static monomorphized dispatch, bound-method dispatch inside generics, and dynamic dispatch via `(any Contract)` (interpreter and native tag-switch). Contract associated types, orphan/local coherence, and full generic-overlap enforcement remain unimplemented.
- **Exhaustiveness** checks choices, booleans, nested records/choices, or-patterns, and unreachable arms.
- **Ownership/territories** tracks moves (take params, constructors, returns, `put!` reinitialisation, repeated-iteration loop fixed points through body/continue/break/condition paths), exclusive edits, shared stored views with last-use (non-lexical) expiry, stored/aggregate view root validation and closure view-return escape rejection, view-return dependencies and fixed-point region schemes, plus Transfer/Share capture validation for `spawn` (including `put!`-only captures). Whole-binding `put!` re-arms cleanup guards. The checker is an engineering approximation, not a mechanized lattice or formal soundness proof.
- **Interpreter** shares the resolved side tables (`expr_ty`, `resolved`, `call_modes`, `call_impls`) so semantics match compiled code; used for `test` and `run --interp`. Closures snapshot immutable free bindings and share captured mutable `var`s via refcounted cells with cleanup tokens so the final `Release` runs once. `static` reads deep-copy value containers while preserving shared handles. Checked width-aware arithmetic, IEEE float division, stored/closure views, mutable captures, `Array`/`Map`/`Set`/smart pointers, 128/256-bit SIMD, and the emulated integer `asm` subset match native where in scope; tasks are eager and async UDP/DNS/TCP are native-only.
- **Native backend** emits unboxed monomorphized C with checked width-aware arithmetic/division/bounds (including signed `MIN / -1` guards and `% MIN -1` returning 0), IEEE-754 float division, match lowering, closures with reference-counted env structs and generated capture destructors, shared refcounted/recursive-mutex mutable capture cells for captured outer `var`s, generic cane/impl monomorphization, fixed-size `Array<T,N>`, insertion-ordered bucketed `Map`/`Set` with structural hashing, structured inline `asm` with operand constraints/clobbers and `__asm__ volatile`, generic 128/256-bit SIMD lowering (float-only sqrt/fma), static and dynamic contract dispatch (concrete + generic impls, edit-through-`any` writeback), bytes/list/box helpers, deterministic `Release`/List/Bytes/Box/Array/container cleanup guards, scope temp frames for `Text`, and spawn/await tasks on a stackful `ucontext` work-stealing worker pool with structured scope auto-join, a dedicated blocking-syscall pool, and a lazy cancellation-aware async I/O helper pool plus an owned joined cancellable DNS resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16; abandoned requests reaped; no detached helpers; OS `getaddrinfo` uninterruptible). Clang/LLVM performs optimization, bounds-check elimination, inlining and vectorization. Non-literal `const`/`static` values use `pthread_once` process-lifetime storage (literal primitives may be inlined); native builds accept `--sanitize[=SPEC]` / `CRIPS_SANITIZE` (ASan+UBSan default for tests, TSan optional).
- **Range analysis** (`range.rs`) computes intervals over mutable locals, loop guards, monotone counters and accumulators to elide provably-safe overflow checks; unproven operations retain checked semantics across all integer widths.
- **Optimizations** also include fused checked multiply-add and checked unsigned self-tail accumulator lowering.

## Self-hosted compiler

`selfhost/compiler.crips` compiles crips (including its own source) to a C11 fixed point. It implements a documented subset: sets/imports, consts, records/choices and pattern matching, loops, floats, generic runtime lists, prelude `Outcome`/`Maybe`/`Problem`/`Ordering` with `?`, generic blueprints/canes, contracts and generic implementations, macros/quasiquote (without gensym/text helpers), closures with refcounted environments/destructors and locked refcounted mutable captures, inline spawn/await on a work-stealing task pool, ownership/Copy/view-NLL checks with repeated-iteration loop fixed points, cleanup helpers and basic static checking. `bash selfhost/build.sh` verifies stage2 = stage3; `bash selfhost/tests/run.sh` verifies valid and rejected programs. It does not cover the full seed surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD; export visibility is not enforced in selfhost and macro helpers are a subset (see `selfhost/README.md`).

## Performance requirement

Beating Blood and Rust on speed and binary size is a hard requirement. `benchmarks/measure_crips.mjs` verifies checksums on five workloads and compares against Blood and Rust baselines; `crips bench` and `crips profile` measure individual programs and section sizes. The committed current-main snapshot in `benchmarks/REPORT.md` records geomean speedups of 1.356× over Blood and 1.250× over Rust, 10.61×/35.33× smaller binaries, and 8.29×/19.46× faster compile times with all five workloads ahead of both baselines.

## Tests

- `tests/run_tests.sh` runs interpreter conformance tests (`51` files, `185`
  tests) and compile-fail cases (`54`): `TOTAL 239 passed, 0 failed`.
- `tests/run_native_tests.sh` runs native semantic fixtures (`29` files) and
  `12` `native_fail` cases in native and interpreter modes (`53 passed, 0 failed`
  total), plus 6 output-checked worker/pool reruns (not counted in the pass
  total). It defaults to `CRIPS_SANITIZE=address,undefined` with ASan/UBSan
  enabled, and supports `CRIPS_SANITIZE=thread` for TSan (`53 passed, 0 failed`).
- `selfhost/build.sh` and `selfhost/tests/run.sh` verify the selfhost fixed
  point and tests (`23` valid, `48` rejected, `0 failed`).
- Full feature/test parity matrix and remaining gaps: `docs/PARITY.md` and
  `docs/CONFORMANCE.md`.

## Known limitations / implementation notes

- Loading is whole-program: all imported sets and the embedded `Prelude` are
  read and checked together; there are no separate-compilation interface files
  (`.cripi`), source import cycles reuse already loaded sets rather than erroring,
  and there is no cross-unit PGO.
- Deterministic `Release` and container cleanup are emitted in native code and
  mirrored for observable interpreter `Release` effects. Owned `Text` values use
  owner-tracked temp frames for scope-exact temporary reclamation; closure
  environments and shared mutable capture cells are reference counted, with the
  last cell release running the value destructor once. Hidden region schemes are
  solved to a fixed point across canes/impl methods and used to refine view
  dependency tracking; closure/stored views are validated with diagnostics, and
  loop moves use a repeated-iteration fixed point.
- Remaining checker limits: borrow/view analysis is approximate (NLL/path/alias
  precision, last-use propagation through closures/helpers, fixed-point cap);
  custom `Error-From` is a checker hook only (only `Text`→`Problem` works);
  orphan/local coherence and full generic-overlap checks are not enforced;
  contracts have no associated types; fields/cases have no visibility modifiers
  and constructors share a global namespace; `const`/`static` dynamic
  initializers are lazy runtime-once with process-lifetime native storage, not
  compile-time evaluated.
- Shared mutable capture cells synchronize whole-variable reads/`put!` (including
  atomic `put! x (+ x 1)` under a recursive lock), but interior mutation of an
  enclosing collection concurrently from tasks is not automatically protected;
  use explicit synchronized standard types. Immutable captures remain native
  value snapshots. Language-level task cancellation propagation at `await` is
  not implemented (library APIs only); the interpreter executes tasks eagerly and
  rejects async UDP/DNS/TCP as native-only. OS `getaddrinfo` remains
  uninterruptible; resolver workers are owned and joined at shutdown with
  `CRIPS_DNS_WORKERS` default 4/max 16.
- Dynamic dispatch through `(any Contract)` boxes concrete values at coercion;
  edit-through-`any` writes back for direct mutable places and clears writeback
  origin on returns/closure captures (escaped container handles fall back to copy
  semantics). Generic impls are dynamically dispatched by compile-time candidate
  enumeration.
- Compiler-native generic containers (`Array<T,N>` fixed-size generic arrays,
  `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`, insertion-ordered bucketed
  `Map`/`Set`, `Deque`) and 128/256-bit SIMD vector types are lowered directly by
  the native backend and mirrored by the interpreter. `Cell`/`RefCell`/`Arena`/
  `Deque` clone independently while `Rc`/`Arc`/`Weak` clones retain the shared
  handle; `arena-set!` returns `Bool`. `Map`/`Set` use bucketed structural
  hashing with an insertion-order list; inline `asm` supports structured operand
  constraints/clobbers (`%N`, `%%`) and the interpreter emulates an integer
  subset (other templates native-only); SIMD covers only the listed 128/256-bit
  families with float-only sqrt/fma and compile-time lane checks where constant.
- `lib/Allocator.crips` provides the `Allocator` contract with `BumpArena` and
  `BumpList` (a contract/arena wrapper, not a general allocator ABI);
  `lib/Strings.crips` adds text helpers/builders; `lib/Parallel.crips` adds
  task-parallel reductions.
- Self-hosting fixed point is verified; selfhost implements a documented subset
  (`selfhost/README.md`) and its export visibility is not enforced.
- The safety case is engineering evidence plus tests/sanitizers, not a complete
  mechanized formal soundness/1.0 proof; sanitizer defaults are enabled in native
  tests and TSan mode is available, but that evidence is empirical.
