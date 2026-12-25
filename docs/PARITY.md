# crips Parity and Test Coverage Matrix

**Snapshot:** 2026-12-24. This matrix maps language features to the four test
surfaces requested by the 1.0 plan:

1. **Interpreter tests** — `tests/conformance/*.crips` run by `crips test`
   (`bash tests/run_tests.sh`).
2. **Compile-fail tests** — `tests/compile_fail/<case>/input.crips` +
   `expected.txt` run by `crips check` (same script).
3. **Native fixtures** — `tests/native/*.crips` + `.expected` and
   `tests/native_fail/*.crips` + `.expected` run by
   `bash tests/run_native_tests.sh`, including extra
   `CRIPS_WORKERS`/`CRIPS_IO_WORKERS`/`CRIPS_DNS_WORKERS` reruns. The default
   run uses `CRIPS_SANITIZE=address,undefined`.
4. **Selfhost tests** — `selfhost/tests/run.sh` valid programs (`23`) and
   rejected programs (`selfhost/tests/bad/`, `48`), plus the fixed point
   `bash selfhost/build.sh`.

Baseline results in this worktree:

```
bash tests/run_tests.sh
  conformance: 51/51 files ok, 185 tests passed, 0 failed
  compile-fail: 54/54 cases passed
  TOTAL: 239 passed, 0 failed

bash tests/run_native_tests.sh
  native sanitizer: address,undefined
  native conformance: 53 passed, 0 failed  (29 fixture files plus 12
  native_fail cases in both native and interpreter modes = 24 checks; 6
  output-checked worker/pool reruns are checked separately and not counted
  in the pass total)

CRIPS_SANITIZE=thread bash tests/run_native_tests.sh
  native sanitizer: thread
  native conformance: 53 passed, 0 failed

bash selfhost/build.sh
  FIXED POINT OK: build/cripsc2.c and build/cripsc3.c are byte-identical
  (benchmark ~30 s)

bash selfhost/tests/run.sh
  selfhost tests: 23 run, 48 rejected, 0 failed
```

---

## 1. Coverage matrix

Legend: ✓ = covered by that surface; — = no dedicated coverage (feature may be
indirectly exercised); **native/interp** names native fixtures or conformance
files; selfhost names refer to `selfhost/tests/`. Selfhost implements a
documented subset (see `selfhost/README.md`), so "—" does not always imply a
bug, only lack of coverage in that surface.

| Language feature | Interpreter tests | Compile-fail | Native fixtures | Selfhost tests |
|---|---|---|---|---|
| Lexer/reader, literals, spans | `ReaderTests`, `Basics`, `Builtins` | — | indirect via all fixtures | indirect via all demos (reader is exercised) |
| S-expressions, quote/quasiquote sugar | `Macros`, `ReaderTests` | — | `Macros` | `macros_demo` |
| Sets, exports, selective/aliased `use`, consts | `Modules`, `Helper`, `TypedBindings` | — | `AnyGeneric`, `AllocatorNative`, `ConcurrencyNet`, `ParallelIterators` (uses) | `import_demo`, `prelude_demo` (export visibility not enforced in selfhost) |
| Records, field get/put, choices, destructuring | `Basics`, `Generics`, `ViewClosureFields` | `non_exhaustive_match`, `type_mismatch`, `unknown_name` | `DropRelease`, `CopyValue`, `AnyGeneric`, `ViewClosureFields` | `records_choices_demo`, `match_move_demo` |
| Pattern matching, or-patterns, guards, exhaustiveness/unreachable | `Basics`, `StdlibJsonParse`, `Loops` | `non_exhaustive_match` | `AnyGeneric`, `Iterators` | `records_choices_demo`, `prelude_demo`; bad `bad_match_bool`, `bad_match_choice`, `bad_field` |
| Generic blueprints/canes/defaults & specialization | `Generics`, `Outcome` (default E), `AnyGeneric` | — | `AnyGeneric`, `GenericSmartPointers`, `GenericCollections` | `generics_contracts_demo`, `generic_impl_demo`; bad `bad_generic` |
| Contracts, default methods, `where` bounds, static/bound dispatch | `Contracts`, `Iterators`, `AllocatorTests` | — | `AnyGeneric`, `Iterators`, `SmartPointersNative` | `generics_contracts_demo`, `generic_impl_demo`; bad `bad_missing_contract` |
| Dynamic dispatch `(any Contract)`, edit writeback, generic impls | `AnyGeneric` | — | `AnyGeneric` | — |
| Canes, parameter modes `view`/`edit`/`take`, mutability | `Basics`, `DropCopy`, `Iterators`, `RegionInference`, `ViewClosureFields` | `use_after_move_take`, `edit_immutable_var`, `edit_conflict_live_view` | `CopyValue`, `DropRelease`, `ScopeExact`, `AnyGeneric`, `ViewClosureFields` | `path_move_demo`, `match_move_demo`, `nll_view_demo`, `copy_ownership_demo`, `view_origin_demo`; bad move/view cases |
| Cross-set view/region scheme inference | `RegionInference`, `RegionHelper` | `return_view_of_local`, `return_view_of_take_param` | — | `view_origin_demo`, `closure_view_demo`, `nll_view_demo`; bad view alias/expression/helper/region cases |
| Stored/aggregate view fields and closure-returned views | `ViewClosureFields` | `closure_return_view_alias`, `closure_return_view_of_local`, `closure_return_view_take_param`, `stored_view_choice_local`, `stored_view_field_local`, `stored_view_field_put_local`, `stored_view_field_take_param` | `ViewClosureFields` | `closure_view_demo`; bad `bad_view_*` cases |
| Closures, first-class canes, higher-order functions, captures | `Closures`, `MutableClosures`, `ViewClosureFields`, `AnyGeneric`, `ParallelTests` | `task_mut_non_transfer` (spawn capture), closure view cases | `AnyGeneric`, `MutableClosures`, `MutableClosureLeak`, `TextClosureLeak`, `ViewClosureFields`, `ParallelIterators` | `closures_demo`, `closure_lifecycle_demo`, `closure_list_ops_demo`, `record_closure_demo`, `mutable_closures_demo`, `closure_view_demo` |
| `Outcome`, `Problem`, `?`, `Text`→`Problem`, `with-context` | `Outcome`, `Stdlib*` | — | `AsyncIOCompletes`, `AutoJoin` (Outcome use) | `prelude_demo` |
| `Copy` blueprints vs `Release`, drop order, `put!`, moves, returns | `DropCopy` (including mutable-capture cleanup), `LoopMoves` | `release_copy_conflict`, `copy_noncopy_field` | `DropRelease`, `CopyValue`, `LeakFree`, `ScopeExact`, `TextClosureLeak`, `MutableClosureLeak`, `LoopMovesNative` | `copy_ownership_demo`, `closure_lifecycle_demo`, `record_closure_demo`; `bad_copy_noncopy_field` |
| Checked arithmetic (all widths), div/mod zero, `MIN/-1`, IEEE float division, panic/assert | `ArithmeticStatic`, `Builtins`, `UnsafeSurface` (unchecked) | — | `ArithmeticStatic`, `UnsafeSurface`; `native_fail/Arithmetic*` (8 cases) | — (selfhost has bad type/arith diagnostics, not runtime panics) |
| `const`/`static` lazy once initialization and shared handle identity | `ArithmeticStatic` | — | `ArithmeticStatic` | — |
| Loops (`while`/`loop`/`for`), break/continue/return, loop-move fixed point, for over iterators | `Loops`, `LoopMoves`, `Iterators` | `loop_move_break`, `loop_move_condition`, `loop_move_continue`, `loop_move_let`, `loop_move_no_reinit` | `Iterators`, `WorkStealing`, `LoopMovesNative`, `native_fail/LoopMoveRejected` | `loops_demo`, `loop_fixed_point_demo`, `unreachable_early_demo`; bad break/loop-move/unreachable cases |
| Macros/hygiene/fuel/quasiquote/gensym | `Macros` | — | `Macros` | `macros_demo` (subset; no gensym/text helpers) |
| Unsafe blocks/canes, raw pointers, manual alloc, unchecked ops, structured asm operands/clobbers (`%N`/`%%`), intrinsics | `Unsafe`, `UnsafeSurface` (incl. asm operand constraints) | `unsafe_requires_block`, `unsafe_builtin_requires_block`, `asm_*` (10 operand/constraint/gating cases) | `UnsafeSurface`, `AsmOperands` | — (selfhost accepts unsafe syntax without gating per README) |
| Compiler-native smart pointers `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`, clone semantics, `arena-set!` Bool | `SmartPointerBuiltins`, `SmartPointersTests` (lib wrappers) | `smart_pointer_arena_type`, `smart_pointer_cell_type`, `smart_pointer_refcell_on_cell`, `smart_pointer_type_mismatch` | `GenericSmartPointers`; `native_fail/RefCellBorrowConflict` | — |
| Compiler-native bucketed `Map`/`Set`/`Deque` with structural hashing/equality and insertion order | `GenericCollections`, `HashCollections` | — | `GenericCollections`, `HashCollections` | — |
| Fixed-size generic `Array<T, N>` (literal/filled/new, bounds, iteration, clone/equality, cleanup) | `ArrayTests` | `array_element_type_mismatch`, `array_infer_length`, `array_invalid_arity`, `array_invalid_length`, `array_length_mismatch`, `array_set_type_mismatch` | `ArrayNative`; `native_fail/ArrayBoundsRead`, `ArrayBoundsWrite` | — |
| `List`/`Box`/`Bytes`/`Text` operations and cleanup | `Builtins`, `DropCopy`, `StringsAllocator`, `MutableClosures` | — | `LeakFree`, `TextClosureLeak`, `ScopeExact`, `Simd`, `MutableClosures`, `MutableClosureLeak` | `closure_list_ops_demo` (List), `copy_ownership_demo` |
| SIMD 128-bit and 256-bit families/intrinsics (float-only sqrt/fma, lane checks) | `SimdTests` | `simd_*` (7 lane/family/type cases) | `Simd` | — |
| Structured tasks `spawn`/`await`, Transfer/Share capture checks, auto-join, work stealing | `Tasks` (eager) | `task_non_transfer`, `task_non_share`, `task_mut_non_transfer` | `AutoJoin`, `WorkStealing`, `ParallelIterators`, `ConcurrencyNet`, `MutableClosures` | `shared_tasks_demo`, `task_pool_demo`, `auto_join_demo` |
| Task runtime: stackful coroutines, work stealing, blocking pool, auto-join | — (eager only) | — | `WorkStealing` (`CRIPS_WORKERS=1/2`), `AutoJoin`, `ConcurrencyNet`, `AsyncIOCompletes`, `MutableClosures`, `MutableClosureLeak` | `task_pool_demo`, `auto_join_demo` (selfhost own runtime) |
| Async file/TCP/UDP/DNS jobs, cancellation/timeouts, release/slot reuse, owned resolver pool | `AsyncIOTests` (file emulation; UDP/DNS/TCP rejected) | — | `AsyncIOCompletes` (`CRIPS_WORKERS`, `CRIPS_IO_WORKERS`), `AsyncCancelStress` (`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1`), `ConcurrencyExtended` | — |
| Concurrency: mutex/rwlock/atomics/ordering, condvar/barrier, channels, cancel token, TCP | `ConcurrencyInterp`, `ConcurrencyExtended` (emulated) | — | `ConcurrencyNet`, `ConcurrencyExtended` | — |
| Sanitizers: default ASan+UBSan, optional TSan mode, `--sanitize`/`CRIPS_SANITIZE` | — (interpreter is host-safe Rust) | — | all 29 native fixtures + 12 `native_fail` (default `address,undefined`), TSan `53 passed` concurrency/async/worker runs | — |
| `lib/` standard library sets | `Stdlib`, `StdlibExtra`, `StdlibIter`, `StdlibJsonParse`, `StdlibUnicode`, `StdlibIo`, `StdlibNet`, `StdlibSql`, `StdlibCollectionsExtra`, `StdlibBitset`, `StdlibEncoding`, `StdlibGraph`, `StdlibHash`, `StdlibMatrix`, `StdlibQueue`, `ReaderTests`, `ConcurrencyInterp`, `ConcurrencyExtended`, `SmartPointersTests`, `AllocatorTests`, `AsyncIOTests`, `StringsAllocator`, `ParallelTests` | — | `AllocatorNative`, `SmartPointersNative`, `ConcurrencyNet`, `ConcurrencyExtended`, `ParallelIterators`, `AsyncIOCompletes` (subset of sets) | — (selfhost has its own prelude subset, no lib sets) |
| Interpreter/native parity for examples | `examples/*` manual/native verification noted in docs; not all in scripts | — | — | examples verified manually with selfhost per `selfhost/README.md` |

### 1.1 Compile-fail cases (`tests/compile_fail/`, 54 total)

All 54 pass. Exact expected diagnostic substrings are in `docs/CONFORMANCE.md`.

| Case(s) | Feature checked |
|---|---|
| `use_after_move_take` | take move invalidates source binding |
| `edit_immutable_var`, `edit_conflict_live_view` | edit mutability and conflict with live stored view |
| `return_view_of_local`, `return_view_of_take_param` | view escape from local/take param |
| `closure_return_view_alias`, `closure_return_view_of_local`, `closure_return_view_take_param` | closure view return of local/alias/take parameter |
| `stored_view_choice_local`, `stored_view_field_local`, `stored_view_field_put_local`, `stored_view_field_take_param` | stored view root validation in fields/choices/`put!`/take params |
| `non_exhaustive_match`, `type_mismatch`, `unknown_name` | match exhaustiveness, operator types, name resolution |
| `task_non_transfer`, `task_non_share`, `task_mut_non_transfer` | spawn moved/`put!` capture requires `Transfer`; view capture requires `Share` |
| `unsafe_requires_block`, `unsafe_builtin_requires_block` | unsafe syntax and unsafe builtins require unsafe context |
| `release_copy_conflict`, `copy_noncopy_field` | `Release`/`Copy` exclusivity and all-`Copy` fields |
| `array_element_type_mismatch`, `array_infer_length`, `array_invalid_arity`, `array_invalid_length`, `array_length_mismatch`, `array_set_type_mismatch` | fixed-size `Array<T,N>` arity, length literal, inferred/declared length, element/set type |
| `asm_bad_constraint`, `asm_bad_matching`, `asm_duplicate_output`, `asm_input_prefix`, `asm_non_scalar_operand`, `asm_output_immutable`, `asm_output_not_place`, `asm_requires_block`, `asm_unknown_clause`, `asm_unknown_operand` | asm operand constraints, matching, output places/mutability, scalar types, clause/operand validation, unsafe gating |
| `simd_constructor_lane_type`, `simd_family_mismatch`, `simd_fma_int`, `simd_lane_out_of_bounds`, `simd_lane_type`, `simd_sqrt_int`, `simd_wrong_lane_count` | SIMD constructor/lane types, family matching, float-only fma/sqrt, lane bounds/count |
| `smart_pointer_arena_type`, `smart_pointer_cell_type`, `smart_pointer_refcell_on_cell`, `smart_pointer_type_mismatch` | compiler-native smart pointer element/cell/refcell/type validation |
| `loop_move_break`, `loop_move_condition`, `loop_move_continue`, `loop_move_let`, `loop_move_no_reinit` | loop-carried move rejection across break/continue/condition/let/no-reinit paths |

### 1.2 Native fixtures (`tests/native/`, 29 files; `tests/native_fail/`, 12 cases)

**29 native fixture files:** `AllocatorNative`, `AnyGeneric`, `ArithmeticStatic`,
`ArrayNative`, `AsmOperands`, `AsyncCancelStress`, `AsyncIOCompletes`, `AutoJoin`,
`ConcurrencyExtended`, `ConcurrencyNet`, `CopyValue`, `DropRelease`,
`GenericCollections`, `GenericSmartPointers`, `HashCollections`, `Iterators`,
`LeakFree`, `LoopMovesNative`, `Macros`, `MutableClosureLeak`, `MutableClosures`,
`ParallelIterators`, `ScopeExact`, `Simd`, `SmartPointersNative`,
`TextClosureLeak`, `UnsafeSurface`, `ViewClosureFields`, `WorkStealing`.

**12 `native_fail` cases (each run in both native and interpreter modes = 24
checks):** `ArithmeticAddOverflow`, `ArithmeticDivZero`,
`ArithmeticIntMinDivNeg1`, `ArithmeticIntMinDivNeg1Narrow`, `ArithmeticModZero`,
`ArithmeticMulOverflow`, `ArithmeticSubOverflow`, `ArithmeticUnaryOverflow`,
`ArrayBoundsRead`, `ArrayBoundsWrite`, `LoopMoveRejected`,
`RefCellBorrowConflict`.

`tests/run_native_tests.sh` reports `native sanitizer: address,undefined`
(TSan mode reports `thread`) and `53 passed, 0 failed` (`29 + 24`); the 6
output-checked reruns of `WorkStealing` (workers=1/2), `AsyncIOCompletes`
(workers=1/2 and workers=1/IO_WORKERS=2), and `AsyncCancelStress` (workers=1,
I/O workers=1, DNS workers=1) are checked by the failure counter but not added
to the pass total.

### 1.3 Selfhost tests (`selfhost/tests/run.sh`)

- **Valid (23):** `loops_demo`, `records_choices_demo`, `import_demo`,
  `prelude_demo`, `generics_contracts_demo`, `generic_impl_demo`,
  `closures_demo`, `mutable_closures_demo`, `closure_lifecycle_demo`,
  `closure_list_ops_demo`, `record_closure_demo`, `shared_tasks_demo`,
  `task_pool_demo`, `auto_join_demo`, `path_move_demo`, `match_move_demo`,
  `loop_fixed_point_demo`, `unreachable_early_demo`, `nll_view_demo`,
  `view_origin_demo`, `closure_view_demo`, `copy_ownership_demo`, `macros_demo`.
- **Rejected (48):** types/names/arity/arith/fields/break/generic/immutable/
  missing-contract (13), moves across calls/let/put/constructor/take/matches/
  loops/breaks/continues/guards (20), Copy-field validation (1), view
  conflicts/NLL/aliases/returns/closures/regions/stored/conditional (13),
  unreachable after return/break/panic/match (4). Exact names are listed in
  `selfhost/tests/run.sh`.

---

## 2. Audit findings and remaining parity gaps

### 2.1 Fixed audit findings (verified in current main)

The earlier audit defects and feature/coverage gaps are fixed and now have
regression tests; they are no longer open issues:

1. **Loop-carried moves:** seed `borrow.rs` runs a repeated-iteration move-state
   fixed point over body fallthrough, `continue`, `break`, and `while`/`for`
   condition paths; unreinitialized takes are rejected (`LoopMoves`, compile-fail
   `loop_move_*`, `native/LoopMovesNative`, `native_fail/LoopMoveRejected`).
   Whole-binding `put!` re-arms drop/cleanup guards.
2. **Closure/stored views:** closure-returned and aggregate/stored views are
   validated; local and `take`-parameter escapes are rejected with diagnostics
   (`closure_return_view_*`, `stored_view_*`), and valid view parameters,
   stored view fields/`put!`, closure view parameters/captures/fields, and view
   lists run consistently (`ViewClosureFields` native and interpreter).
3. **Mutable closure captures:** shared refcounted locked cells in native and
   refcounted shared cells/cleanup tokens in the interpreter share mutations
   across outer scope, nested/returned/spawned closures, with capture discovery
   for `put!`-only captures and deterministic final release
   (`MutableClosures`, `MutableClosureLeak`, `DropCopy`, `task_mut_non_transfer`).
4. **Arithmetic parity/safety:** both backends check width overflow, div/mod
   zero, signed `MIN / -1` (all widths; `/` traps, `%` returns 0) without native
   UB, and IEEE-754 float division (`ArithmeticStatic` plus 8 arithmetic
   `native_fail` cases).
5. **`static`/`const` parity:** lazy first-use initialization exactly once in
   both backends; native uses `pthread_once` process-lifetime storage with shared
   handle identity preserved and literal primitive inlining; interpreter static
   reads deep-copy value containers while preserving shared handles
   (`ArithmeticStatic` native/interpreter).
6. **Async helper ownership/cancellation:** file/TCP/UDP helpers use cooperative
   nonblocking/poll cancellation and unwind/release pool slots; DNS/hostname
   lookups run on an owned joined resolver pool (`CRIPS_DNS_WORKERS` default 4,
   max 16), abandoned requests are reaped, resolver workers join at shutdown,
   and there are no detached helpers (`AsyncCancelStress`, `AsyncIOCompletes`,
   `ConcurrencyExtended`). OS `getaddrinfo` itself remains uninterruptible.
7. **Feature/coverage gaps closed:** fixed-size generic `Array<T,N>`
   (`ArrayTests`, `ArrayNative`, compile-fail `array_*`, `native_fail/ArrayBounds*`);
   insertion-ordered bucketed `Map`/`Set` with structural hashing (`HashCollections`,
   `GenericCollections`); 128/256-bit SIMD including float-only sqrt/fma and
   lane checks (`SimdTests`, `Simd`, compile-fail `simd_*`); structured inline
   `asm` `out`/`in`/`in-out`/`clobber` with `%N`/`%%` and validation
   (`UnsafeSurface`, `AsmOperands`, compile-fail `asm_*`); compiler-native smart
   pointer conformance, independent clone semantics, and `arena-set!` Bool
   (`SmartPointerBuiltins`, `GenericSmartPointers`, compile-fail
   `smart_pointer_*`, `native_fail/RefCellBorrowConflict`); automatic native
   macro fixture (`native/Macros`); default ASan+UBSan native tests and TSan
   mode; and the benchmark caveat closed (all five workloads beat Blood and Rust
   in the committed current-main snapshot).
8. **Sanitizer/test coverage:** `compiler/src/main.rs` supports
   `--sanitize[=SPEC]` / `CRIPS_SANITIZE`; `tests/run_native_tests.sh` defaults
   to `address,undefined` and passes `53/0`; `CRIPS_SANITIZE=thread` TSan mode
   passes `53/0`. These runs exposed and verified fixes for runtime
   teardown/task-core races and interpreter/native smart-pointer clone
   semantics.

### 2.2 Remaining documented limitations (not claimed fixed)

1. **Language-level task cancellation propagation at `await` is not
   implemented.** Only library `Async` job cancel/timeout and
   `Concurrency.CancellationToken` APIs exist; the interpreter executes tasks
   eagerly and emulates async file jobs only; async UDP/DNS/TCP are native-only.
   An in-progress OS `getaddrinfo` call remains uninterruptible even though its
   request is abandoned/discarded.
2. **Interpreter subset limits:** inline `asm` emulates only the listed integer
   instructions and rejects other templates as native-only; arbitrary `extern`
   canes are native-only beyond the runtime whitelist; aggregate pointer
   reads/writes are unsupported in the interpreter; immutable closure captures
   remain snapshots/value clones in native.
3. **Checker/coherence limits:** custom `Error-From` conversion remains a
   checker hook with no backend implementation (only `Text`→`Problem`);
   orphan/local coherence and full generic-overlap checks are not enforced;
   contracts have no associated types; no per-field/case visibility;
   constructors/cases share a global namespace.
4. **Borrow/view approximation and proof limits:** the seed borrow/view checker
   is an engineering approximation, not a mechanized lattice or complete
   soundness proof — NLL/path/alias precision and last-use propagation through
   closures/helpers are approximate, and fixed-point analysis is capped (64
   passes). The safety case is an engineering argument plus tests/sanitizers,
   not a mechanized formal soundness/1.0 proof.
5. **Macro limits:** hygiene is binder hygiene only, not full free-symbol
   definition-site resolution; macros are pure/fuel-limited and some complex
   template binding shapes are not renamed.
6. **`const`/`static` limits:** dynamic initializers are lazy runtime-once in
   both backends, not compile-time evaluated; native has process-lifetime
   storage with no deterministic exit drop; initialization cycles should be
   avoided. Literal primitive consts/statics may be inlined.
7. **Whole-program loading:** no separate-compilation interface files
   (`.cripi`), import cycles are loaded once rather than diagnosed, and no
   cross-unit PGO.
8. **Selfhost subset:** fixed point verified, but selfhost does not cover the
   full seed surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD;
   export visibility is not enforced there; macro helpers are a subset.
9. **Surface breadth/implementation limits:** SIMD is only the listed 128-bit
   and 256-bit families/intrinsics (no exotic target intrinsics); `Array<T,N>`
   length is a literal with no grow/shrink surface; `HashMap`/`OrderedMap`/
   `HashSet`/`OrderedSet` aliases share the bucketed implementation; allocator
   is a contract/arena wrapper, not a general allocator ABI.
10. **Concurrency limits:** shared mutable capture cells synchronize
    whole-variable reads/`put!` (atomic RHS under recursive lock) but do not
    automatically protect interior mutation of an enclosing collection; use
    explicit synchronized standard types. `Transfer`/`Share` are built-in
    derived markers, not user-implementable contracts.
11. **Dynamic dispatch limits:** escaped `(any Contract)` handles clear
    writeback origin and fall back to copy semantics; generic dynamic dispatch
    enumerates concrete program types at compile time.
12. **Sanitizer evidence is empirical:** default ASan+UBSan and optional TSan
    runs are verified on the current fixture suite, but they are evidence, not
    proof of absence of all races/leaks; `LeakFree` still has
    `crips_runtime_cleanup` as a safety net at process exit.

### 2.3 Interpreter/native parity differences visible in code/tests

1. **Interpreter tasks are eager.** `spawn` evaluates the closure immediately
   and `await` takes the stored result; the interpreter does not model stackful
   suspension, work stealing, blocking pools, auto-join of un-awaited tasks,
   concurrent channel blocking (empty channel receive panics), or real races.
   Native fixtures (`AutoJoin`, `WorkStealing`, `ConcurrencyNet`,
   `AsyncIOCompletes`, `MutableClosures`) carry those claims.
2. **Async UDP/DNS/TCP are native-only** in the interpreter (documented in
   `docs/CONFORMANCE.md` and `lib/Async.crips`); interpreter `AsyncIOTests`
   emulates file jobs/cancel/timeout/release/slot tables deterministically.
3. **Externs in the interpreter are a fixed runtime whitelist.** Externs used
   by `lib/Concurrency.crips`, `lib/Async.crips`, `lib/SmartPointers.crips` are
   emulated for their listed primitives; arbitrary user `extern` calls are
   native-only.
4. **Pointer modeling differs.** The interpreter models pointers as integer
   addresses in a `HashMap` address space and supports scalar-sized accesses;
   aggregate pointer reads/writes panic as unsupported, whereas native
   `ptr-read`/`ptr-write!` emit C pointer dereferences for the pointee type.
5. **Inline `asm` instruction coverage differs.** Native emits the checked
   extended-asm template to Clang; the interpreter emulates only the listed
   common integer instructions over declared operands (`%N`) and rejects other
   instructions/templates as native-only.
6. **Immutable closure captures are snapshot/cloned in native** (non-`Copy`
   values cloned into the closure environment), while the interpreter shares
   binding cells and rejects `put!` on immutable `let` captures. Mutable `var`
   captures use shared locked cells with matching observable behavior in both
   backends.
7. **Aligned surfaces:** checked arithmetic/overflow/MIN/-1/IEEE float division,
   once-initialized `static`/`const` sharing, `Array`/`Map`/`Set`/smart-pointer
   builtins and clone semantics, stored/closure views, loop-move rejection, and
   mutable captures now match observable behavior across both backends where in
   scope.

---

## 3. Verification recipes

From the repository root (seed release binary built with
`cargo build --release --manifest-path compiler/Cargo.toml`; scripts use debug
if present, otherwise release):

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh                            # address,undefined
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh       # TSan mode
bash selfhost/build.sh
bash selfhost/tests/run.sh
node benchmarks/measure_crips.mjs --runs 7
```

Sanitizer CLI examples (flag overrides `CRIPS_SANITIZE`):

```sh
compiler/target/release/crips build tests/native/LeakFree.crips \
  -o .crips-build/LeakFree_san --sanitize=address,undefined
ASAN_OPTIONS=detect_leaks=1:abort_on_error=1 .crips-build/LeakFree_san
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh
```

The default native test script runs every native fixture and `native_fail`
check under ASan+UBSan with leak detection, and the TSan mode runs the same
native suite under `thread`; both report `53 passed, 0 failed` in this snapshot.
The committed benchmark snapshot in `benchmarks/REPORT.md` and
`benchmarks/out/` records the current-main rerun where all five workloads beat
Blood and Rust with identical checksums (no open matmul caveat).
