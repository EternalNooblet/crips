# crips Parity and Test Coverage Matrix

**Snapshot:** 2026-12-24. This matrix maps language features to the four test
surfaces requested by the 1.0 plan:

1. **Interpreter tests** — `tests/conformance/*.crips` run by `crips test`
   (`bash tests/run_tests.sh`).
2. **Compile-fail tests** — `tests/compile_fail/<case>/input.crips` +
   `expected.txt` run by `crips check` (same script).
3. **Native fixtures** — `tests/native/*.crips` + `.expected` run by
   `crips run` under `bash tests/run_native_tests.sh`, including extra
   `CRIPS_WORKERS`/`CRIPS_IO_WORKERS`/`CRIPS_DNS_WORKERS` modes and
   `tests/native_fail/` rejection cases.
4. **Selfhost tests** — `selfhost/tests/run.sh` valid programs (`23`) and
   rejected programs (`selfhost/tests/bad/`, `48`), plus the fixed point
   `bash selfhost/build.sh`.

Baseline results in this worktree:

```
bash tests/run_tests.sh
  conformance: 47/47 files ok, 170 tests passed, 0 failed
  compile-fail: 42/42 cases passed
  TOTAL: 212 passed, 0 failed

bash tests/run_native_tests.sh
  native conformance: 30 passed, 0 failed  (24 fixture files base checks +
  3 native_fail files run in native and interpreter modes = 6 checks; 6
  output-checked worker/IO/DNS reruns are checked but not counted in the pass
  total)

bash selfhost/build.sh
  FIXED POINT OK: build/cripsc2.c and build/cripsc3.c are byte-identical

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
| S-expressions, quote/quasiquote sugar | `Macros`, `ReaderTests` | — | indirect examples (not automated fixture) | `macros_demo` |
| Sets, exports, selective/aliased `use`, consts | `Modules`, `Helper`, `TypedBindings` | — | `AnyGeneric`, `AllocatorNative`, `ConcurrencyNet`, `ParallelIterators` (uses) | `import_demo`, `prelude_demo` (export visibility not enforced in selfhost) |
| Records, field get/put, choices, destructuring | `Basics`, `Generics`, `HashCollections` | `non_exhaustive_match`, `type_mismatch`, `unknown_name` | `DropRelease`, `CopyValue`, `AnyGeneric`, `HashCollections` | `records_choices_demo`, `match_move_demo` |
| Pattern matching, or-patterns, guards, exhaustiveness/unreachable | `Basics`, `StdlibJsonParse`, `Loops` | `non_exhaustive_match` | `AnyGeneric`, `Iterators` | `records_choices_demo`, `prelude_demo`; bad `bad_match_bool`, `bad_match_choice`, `bad_field` |
| Generic blueprints/canes/defaults & specialization | `Generics`, `Outcome` (default E), `AnyGeneric` | — | `AnyGeneric`, `GenericSmartPointers`, `GenericCollections` | `generics_contracts_demo`, `generic_impl_demo`; bad `bad_generic` |
| Contracts, default methods, `where` bounds, static/bound dispatch | `Contracts`, `Iterators`, `AllocatorTests` | — | `AnyGeneric`, `Iterators`, `SmartPointersNative` | `generics_contracts_demo`, `generic_impl_demo`; bad `bad_missing_contract` |
| Dynamic dispatch `(any Contract)`, edit writeback, generic impls | `AnyGeneric` | — | `AnyGeneric` | — |
| Canes, parameter modes `view`/`edit`/`take`, mutability, loops moves | `Basics`, `DropCopy`, `Iterators`, `RegionInference`, `LoopMoves` | `use_after_move_take`, `loop_move_no_reinit`, `loop_move_break`, `loop_move_continue`, `loop_move_let`, `loop_move_condition`, `edit_immutable_var`, `edit_conflict_live_view` | `CopyValue`, `DropRelease`, `ScopeExact`, `AnyGeneric`, `LoopMovesNative`, native_fail `LoopMoveRejected` | `path_move_demo`, `match_move_demo`, `loop_fixed_point_demo`, `nll_view_demo`, `copy_ownership_demo`, `view_origin_demo`; bad move/view cases |
| Cross-set view/region scheme inference | `RegionInference`, `RegionHelper` | `return_view_of_local`, `return_view_of_take_param` | — | `view_origin_demo`, `closure_view_demo`, `nll_view_demo`; bad view alias/expression/helper/region cases |
| Closures, first-class canes, higher-order functions, captures | `Closures`, `AnyGeneric`, `ParallelTests` | — | `AnyGeneric`, `TextClosureLeak`, `ParallelIterators` | `closures_demo`, `closure_lifecycle_demo`, `closure_list_ops_demo`, `record_closure_demo`, `mutable_closures_demo`, `closure_view_demo` |
| `Outcome`, `Problem`, `?`, `Text`→`Problem`, `with-context` | `Outcome`, `Stdlib*` | — | `AsyncIOCompletes`, `AutoJoin` (Outcome use) | `prelude_demo` |
| `Copy` blueprints vs `Release`, drop order, `put!`, moves, returns | `DropCopy` | `release_copy_conflict`, `copy_noncopy_field` | `DropRelease`, `CopyValue`, `LeakFree`, `ScopeExact`, `TextClosureLeak`, `LoopMovesNative` | `copy_ownership_demo`, `closure_lifecycle_demo`, `record_closure_demo`; `bad_copy_noncopy_field` |
| Checked bounds, panic/assert, integer arithmetic | `Builtins`, `ArrayTests`, `UnsafeSurface` (unchecked) | `array_*`, `simd_*` (type/lane validation) | `UnsafeSurface`; native_fail `ArrayBoundsRead`, `ArrayBoundsWrite`; no dedicated integer-overflow trap fixture | — (selfhost has bad type/arith diagnostics, not runtime panics) |
| Loops (`while`/`loop`/`for`), break/continue/return, for over iterators | `Loops`, `Iterators`, `LoopMoves` | `loop_move_no_reinit`, `loop_move_break`, `loop_move_continue`, `loop_move_let`, `loop_move_condition` | `Iterators`, `WorkStealing`, `LoopMovesNative`, native_fail `LoopMoveRejected` | `loops_demo`, `loop_fixed_point_demo`, `unreachable_early_demo`; bad loop/break/continue/unreachable cases |
| Fixed-length `Array<T, N>` | `ArrayTests` | `array_invalid_arity`, `array_invalid_length`, `array_element_type_mismatch`, `array_length_mismatch`, `array_set_type_mismatch`, `array_infer_length` | `ArrayNative`; native_fail `ArrayBoundsRead`, `ArrayBoundsWrite` | — |
| Bucketed hash `Map`/`Set` (insertion-ordered) and `Deque` | `GenericCollections`, `HashCollections` | — | `GenericCollections`, `HashCollections` | — |
| Macros/hygiene/fuel/quasiquote/gensym | `Macros` | — | — (manual `examples/macros.crips`, not in native fixture script) | `macros_demo` (subset; no gensym/text helpers) |
| Unsafe blocks/canes, raw pointers, manual alloc, unchecked ops, structured asm, intrinsics | `Unsafe`, `UnsafeSurface` | `unsafe_requires_block`, `unsafe_builtin_requires_block`, 10 `asm_*` cases | `UnsafeSurface`, `AsmOperands` | — (selfhost accepts unsafe syntax without gating per README) |
| Structured tasks `spawn`/`await`, Transfer/Share capture checks | `Tasks` (eager) | `task_non_transfer`, `task_non_share` | `AutoJoin`, `WorkStealing`, `ParallelIterators`, `ConcurrencyNet` | `shared_tasks_demo`, `task_pool_demo`, `auto_join_demo` |
| Task runtime: stackful coroutines, work stealing, blocking pool, auto-join | — (eager only) | — | `WorkStealing` (`CRIPS_WORKERS=1/2`), `AutoJoin`, `ConcurrencyNet`, `AsyncIOCompletes` | `task_pool_demo`, `auto_join_demo` (selfhost own runtime) |
| Async file/TCP/UDP/DNS jobs, cancellation/timeouts, release/slot reuse | `AsyncIOTests` (file emulation; UDP/DNS/TCP rejected) | — | `AsyncIOCompletes` (`CRIPS_WORKERS`, `CRIPS_IO_WORKERS`), `AsyncCancelStress` (`CRIPS_IO_WORKERS=1`, `CRIPS_DNS_WORKERS=1`), `ConcurrencyExtended` | — |
| Concurrency: mutex/rwlock/atomics/ordering, condvar/barrier, channels, cancel token, TCP | `ConcurrencyInterp`, `ConcurrencyExtended` (emulated) | — | `ConcurrencyNet`, `ConcurrencyExtended` | — |
| Compiler-native smart pointers `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` | `SmartPointersTests` exercises **lib wrappers**, not compiler-native builtins (see gaps) | — | `GenericSmartPointers` (compiler-native builtins in native) | — |
| SIMD 128-bit and 256-bit families/intrinsics | `SimdTests` | 7 `simd_*` cases | `Simd` | — |
| `List`/`Box`/`Bytes`/`Text` operations and cleanup | `Builtins`, `DropCopy`, `StringsAllocator` | — | `LeakFree`, `TextClosureLeak`, `ScopeExact`, `Simd`, `LoopMovesNative` | `closure_list_ops_demo` (List), `copy_ownership_demo` |
| `lib/` standard library sets | `Stdlib`, `StdlibExtra`, `StdlibIter`, `StdlibJsonParse`, `StdlibUnicode`, `StdlibIo`, `StdlibNet`, `StdlibSql`, `StdlibCollectionsExtra`, `StdlibBitset`, `StdlibEncoding`, `StdlibGraph`, `StdlibHash`, `StdlibMatrix`, `StdlibQueue`, `ReaderTests`, `ConcurrencyInterp`, `ConcurrencyExtended`, `SmartPointersTests`, `AllocatorTests`, `AsyncIOTests`, `StringsAllocator`, `ParallelTests` | — | `AllocatorNative`, `SmartPointersNative`, `ConcurrencyNet`, `ConcurrencyExtended`, `ParallelIterators`, `AsyncIOCompletes` (subset of sets) | — (selfhost has its own prelude subset, no lib sets) |
| Interpreter/native parity for examples | `examples/*` manual/native verification noted in docs; not all in scripts | — | — | examples verified manually with selfhost per `selfhost/README.md` |

### 1.1 Compile-fail cases (`tests/compile_fail/`)

All 42 pass (`crips check` fails; stderr contains the expected first line):

| Cases | Feature checked |
|---|---|
| `use_after_move_take` | take move invalidates source binding |
| `loop_move_no_reinit`, `loop_move_break`, `loop_move_continue`, `loop_move_let`, `loop_move_condition` | repeated-iteration loop move-state fixed point (no-reinit move in body/break/continue/condition/let) |
| `edit_immutable_var`, `edit_conflict_live_view` | edit needs mutable target; edit conflicts with live stored view |
| `return_view_of_local`, `return_view_of_take_param` | view escape from local / `take` param |
| `non_exhaustive_match`, `type_mismatch`, `unknown_name` | match exhaustiveness, operand types, name resolution |
| `task_non_transfer`, `task_non_share` | spawn moved capture requires `Transfer`; viewed capture requires `Share` |
| `unsafe_requires_block`, `unsafe_builtin_requires_block` | unsafe context gating |
| `release_copy_conflict`, `copy_noncopy_field` | `Release` and `Copy` mutually exclusive; `Copy` fields must be `Copy` |
| `array_invalid_arity`, `array_invalid_length`, `array_element_type_mismatch`, `array_length_mismatch`, `array_set_type_mismatch`, `array_infer_length` | fixed-length `Array` arity/length/type/annotation inference |
| `simd_wrong_lane_count`, `simd_constructor_lane_type`, `simd_family_mismatch`, `simd_lane_out_of_bounds`, `simd_lane_type`, `simd_sqrt_int`, `simd_fma_int` | SIMD constructor/lane/family/type validation |
| `asm_requires_block` | asm requires unsafe context |
| `asm_bad_constraint`, `asm_input_prefix`, `asm_unknown_clause`, `asm_unknown_operand`, `asm_bad_matching`, `asm_duplicate_output`, `asm_non_scalar_operand`, `asm_output_immutable`, `asm_output_not_place` | asm operand constraint/clause/template/place validation |

### 1.2 Native fixtures (`tests/native/`, 24 files)

`AllocatorNative`, `AnyGeneric`, `ArrayNative`, `AsmOperands`,
`AsyncCancelStress`, `AsyncIOCompletes`, `AutoJoin`, `ConcurrencyExtended`,
`ConcurrencyNet`, `CopyValue`, `DropRelease`, `GenericCollections`,
`GenericSmartPointers`, `HashCollections`, `Iterators`, `LeakFree`,
`LoopMovesNative`, `ParallelIterators`, `ScopeExact`, `Simd`,
`SmartPointersNative`, `TextClosureLeak`, `UnsafeSurface`, `WorkStealing`.

The harness reports `30 passed, 0 failed`: 24 base fixture checks plus 3
`tests/native_fail/` files (`ArrayBoundsRead`, `ArrayBoundsWrite`,
`LoopMoveRejected`) each rejected in native and interpreter modes. Six
additional output-checked reruns (not counted in the `passed` total) cover
`WorkStealing` (`CRIPS_WORKERS=1/2`), `AsyncIOCompletes` (`CRIPS_WORKERS=1/2`
and `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2`), and `AsyncCancelStress`
(`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1`).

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

## 2. Parity gaps and audit findings

### 2.1 Remaining open nuances / intentional limits

1. **Matmul benchmark caveat:** the committed benchmark report shows `matmul`
   ~2% behind Rust (faster than Blood); the geomean speed/size gates are
   documented in `benchmarks/REPORT.md` and are not re-run or claimed solved by
   this documentation work.
2. **Language-level task cancellation:** still absent; cancellation/timeouts
   are library APIs (`Async` cancel/timeout and `Concurrency.CancellationToken`)
   observed explicitly by callers. Native async file/TCP/UDP helpers now unwind
   cooperatively on cancel/deadline and release slots, and DNS lookups use an
   owned refcounted resolver pool that discards abandoned results (the
   underlying `getaddrinfo` call in the owned resolver pool may finish after a
   cancel/timeout, but its result is discarded and the pool is joined at
   shutdown).
3. **Exotic surface breadth:** target-specific SIMD intrinsics outside the
   listed 128-bit/256-bit families are not exposed; the interpreter emulates
   only a subset of `asm` statement forms (unsupported assembly is native-only);
   `Array<T,N>` is fixed-length and `Map`/`Set`/`HashMap`/`HashSet` aliases all
   preserve insertion order.
4. **Native/default sanitizer gap:** `tests/run_native_tests.sh` is not
   ASan-instrumented by default (manual ASan+UBSan runs are documented in
   `docs/SAFETY.md`).

### 2.2 Native/interpreter parity differences visible in code/tests

5. **Interpreter tasks are eager.** `spawn` evaluates the closure immediately
   and `await` takes the stored result; the interpreter does not model stackful
   suspension, work stealing, blocking pools, auto-join of un-awaited tasks,
   concurrent channel blocking, or real races. Native fixtures (`AutoJoin`,
   `WorkStealing`, `ConcurrencyNet`, `AsyncIOCompletes`, `AsyncCancelStress`)
   carry those claims, not `tests/conformance/Tasks.crips`.
6. **Async UDP/DNS/TCP are native-only** in the interpreter (documented in
   `docs/CONFORMANCE.md` and `lib/Async.crips`); interpreter `AsyncIOTests`
   emulates file jobs/cancel/timeout/release/slot tables deterministically.
   Channels in the interpreter panic instead of blocking when empty;
   condition/barrier behavior is emulated.
7. **Externs in the interpreter are a fixed runtime whitelist.** `extern` canes
   used by `lib/Concurrency.crips`, `lib/Async.crips`, `lib/SmartPointers.crips`
   are emulated for their listed primitives; arbitrary user `extern` calls are
   native-only (`call_runtime_extern` error).
8. **Pointer modeling differs.** The interpreter models pointers as integer
   addresses in a `HashMap` address space and supports scalar-sized accesses
   (`Int`/`Bool`/`Char`/`Float`/integer widths); aggregate pointer reads/writes
   panic as unsupported in the interpreter, whereas native `ptr-read`/
   `ptr-write!` emit C pointer dereferences for the pointee type.
9. **Native dynamic dispatch writeback fallback:** edit-through-`any` writes
   back only for direct mutable places; handles escaping through returns,
   closures, or containers clear the writeback origin and fall back to copy
   semantics. Generic impl dynamic dispatch enumerates concrete program types
   collected at compile time.
10. **`asm` interpreter subset:** native lowers the full validated template to
    inline assembly; the interpreter executes a supported integer
    instruction/operand subset (e.g. `mov`/`add`/`sub`/`nop`) and rejects other
    instructions as native-only.

### 2.3 Open audit findings and coverage asymmetries

The former audit finding for the seed loop-carried move gap is **resolved**:
`borrow.rs` now computes repeated-iteration move-state fixed points over
loop condition/body/break/continue paths, and regressions live in
`tests/compile_fail/loop_move_*`, `tests/conformance/LoopMoves.crips`,
`tests/native/LoopMovesNative.crips`, and
`tests/native_fail/LoopMoveRejected.crips`. Remaining findings:

11. **Closure-returning-view checker/lowering gap.** A closure declared
    `(cane () -> (view Text) (do (let t (text-concat "he" "llo")) t))` passes
    `crips check`, fails native C compilation (incompatible return type), and
    returns a value in the interpreter. Seed `borrow.rs` does not run
    `check_view_escape` on lambda bodies. Stored-view fields constructed from
    locals show the same check-accepted/native-clang-error pattern. See
    `docs/SAFETY.md` §6.2.
12. **Mutable closure captures differ between seed backends.** A closure
    `(put! x (+ x 1))` over an outer `var x` prints `1` in `--interp` (shared
    environment cell) and `0` in native (captured snapshot); borrow checking
    allows it. Selfhost implements refcounted/locked shared cells. Treat mutable
    captures in the seed implementation as unsupported until aligned.
13. **Integer arithmetic parity gaps.**
    - Interpreter binary `+ - * / %` uses `i128` then casts to `i64` without
      overflow checks: `(+ 9223372036854775807 1)` prints
      `-9223372036854775808` in `--interp`; native panics `integer overflow`.
    - Native inline `/` does not guard `INT_MIN / -1` (runtime has a checked
      helper, but codegen uses raw `/`): `(/ -9223372036854775808 -1)` produces
      garbage native output (C UB) while `--interp` wraps; both violate the
      specified checked-division trap.
14. **Float division-by-zero parity.** `(/ 1.0 0.0)` prints `inf` native and
    panics `float division by zero` in the interpreter.
15. **`static` initialization/evaluation parity.** `(static cell (Cell Int)
    (cell-new 0))` followed by `cell-set!`/`cell-get` prints `0` native
    (native accessor re-evaluates the initializer on each use) and `5` in
    `--interp` (memoized first use). Native does not provide one-time
    initialized global storage.
16. **Native test script is not ASan-instrumented.** `tests/run_native_tests.sh`
    sets `ASAN_OPTIONS`, but `compiler/src/main.rs` does not pass
    `-fsanitize=address` to clang. Manual ASan+UBSan builds of `LeakFree`,
    `TextClosureLeak`, `ScopeExact`, and `LoopMovesNative` passed cleanly.
    Adding optional sanitizer flags to the harness is a recommended next step.
17. **Compiler-native smart pointer builtins lack interpreter conformance
    coverage.** `tests/conformance/SmartPointersTests.crips` imports
    `lib/SmartPointers.crips` wrappers (`CellInt`, runtime handle externs), not
    the compiler-native `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` builtins.
    Native `GenericSmartPointers.crips` exercises compiler-native builtins;
    there is no matching interpreter conformance test for them.
    (`GenericCollections`, `HashCollections`, `ArrayTests`, `SimdTests`, and
    `LoopMoves` have both layers of coverage where applicable.)
18. **`Error-From` is a checker hook only.** The checker allows `?` conversion
    when a contract named `Error-From` exists, but no standard `Error-From`
    contract/conversion call is implemented; backends only convert `Text` →
    `Problem`. Do not rely on custom `Error-From`.
19. **Macros have no automated native fixture.** Macros are covered in
    interpreter conformance (`Macros.crips`) and selfhost (`macros_demo`), and
    `examples/macros.crips` is mentioned as manually verified, but there is no
    `tests/native/` macro fixture. Expansion happens before backend selection,
    so risk is lower than semantic backends, but coverage is asymmetric.
20. **Selfhost subset parity.** Selfhost tests cover core language and its own
    move/view/loop-fixed-point/closures/tasks/macros subset, but not `lib/`
    standard sets, dynamic `(any)` dispatch, unsafe gating, async/concurrency,
    SIMD, or compiler-native smart pointers/collections; its `README.md` also
    notes export visibility is not enforced and macro helpers (`gensym`, text
    helpers) are missing. Its fixed point is verified, not full seed parity.

---

## 3. Verification recipes

From the repository root (seed release binary built with
`cargo build --release --manifest-path compiler/Cargo.toml`; scripts use debug
if present, otherwise release):

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh
bash selfhost/build.sh
bash selfhost/tests/run.sh
```

Manual ASan/UBSan recipe used for the evidence above (build a fixture, then
recompile its generated C with sanitizer flags; generated files stay under
ignored `.crips-build/`):

```sh
./compiler/target/release/crips build tests/native/LeakFree.crips -o .crips-build/asan/LeakFree.out
clang -std=gnu11 -g -O1 -fsanitize=address,undefined -pthread -o .crips-build/asan/LeakFree_asan .crips-build/LeakFree.c -lm
ASAN_OPTIONS=detect_leaks=1:abort_on_error=1 .crips-build/asan/LeakFree_asan
```

The same recipe was applied to `TextClosureLeak`, `ScopeExact`, and
`LoopMovesNative` (clean with leak detection enabled). For fresh benchmark
numbers run `node benchmarks/measure_crips.mjs --runs 7` (see
`benchmarks/REPORT.md` for the committed snapshot, including the `matmul`
caveat); this documentation task did not rerun the benchmark suite.
