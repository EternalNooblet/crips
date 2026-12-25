# crips Parity and Test Coverage Matrix

**Snapshot:** 2026-12-24. This matrix maps language features to the four test
surfaces requested by the 1.0 plan:

1. **Interpreter tests** — `tests/conformance/*.crips` run by `crips test`
   (`bash tests/run_tests.sh`).
2. **Compile-fail tests** — `tests/compile_fail/<case>/input.crips` +
   `expected.txt` run by `crips check` (same script).
3. **Native fixtures** — `tests/native/*.crips` + `.expected` run by
   `crips run` under `bash tests/run_native_tests.sh`, including extra
   `CRIPS_WORKERS`/`CRIPS_IO_WORKERS` modes, plus `tests/native_fail/` panic
   cases run in both native and interpreter modes.
4. **Selfhost tests** — `selfhost/tests/run.sh` valid programs (`23`) and
   rejected programs (`selfhost/tests/bad/`, `48`), plus the fixed point
   `bash selfhost/build.sh`.

Baseline results in this worktree:

```
bash tests/run_tests.sh
  conformance: 47/47 files ok, 162 tests passed, 0 failed
  compile-fail: 37/37 cases passed
  TOTAL: 199 passed, 0 failed

bash tests/run_native_tests.sh
  native conformance: 44 passed, 0 failed  (24 fixture files plus 10
  native_fail files checked in both native and interpreter modes; the script
  also output-checks 6 worker-mode reruns and does not count reruns in the pass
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
| Records, field get/put, choices, destructuring | `Basics`, `Generics` | `non_exhaustive_match`, `type_mismatch`, `unknown_name` | `DropRelease`, `CopyValue`, `AnyGeneric` | `records_choices_demo`, `match_move_demo` |
| Pattern matching, or-patterns, guards, exhaustiveness/unreachable | `Basics`, `StdlibJsonParse`, `Loops` | `non_exhaustive_match` | `AnyGeneric`, `Iterators` | `records_choices_demo`, `prelude_demo`; bad `bad_match_bool`, `bad_match_choice`, `bad_field` |
| Generic blueprints/canes/defaults & specialization | `Generics`, `Outcome` (default E), `AnyGeneric` | — | `AnyGeneric`, `GenericSmartPointers`, `GenericCollections` | `generics_contracts_demo`, `generic_impl_demo`; bad `bad_generic` |
| Contracts, default methods, `where` bounds, static/bound dispatch | `Contracts`, `Iterators`, `AllocatorTests` | — | `AnyGeneric`, `Iterators`, `SmartPointersNative` | `generics_contracts_demo`, `generic_impl_demo`; bad `bad_missing_contract` |
| Dynamic dispatch `(any Contract)`, edit writeback, generic impls | `AnyGeneric` | — | `AnyGeneric` | — |
| Canes, parameter modes `view`/`edit`/`take`, mutability | `Basics`, `DropCopy`, `Iterators`, `RegionInference` | `use_after_move_take`, `edit_immutable_var`, `edit_conflict_live_view` | `CopyValue`, `DropRelease`, `ScopeExact`, `AnyGeneric` | `path_move_demo`, `match_move_demo`, `nll_view_demo`, `copy_ownership_demo`, `view_origin_demo`; bad move/view cases (14 move/view rejects) |
| Cross-set view/region scheme inference | `RegionInference`, `RegionHelper` | `return_view_of_local`, `return_view_of_take_param` | — | `view_origin_demo`, `closure_view_demo`, `nll_view_demo`; bad view alias/expression/helper/region cases |
| Closures, first-class canes, higher-order functions, captures | `Closures`, `AnyGeneric`, `ParallelTests` | — | `AnyGeneric`, `TextClosureLeak`, `ParallelIterators` | `closures_demo`, `closure_lifecycle_demo`, `closure_list_ops_demo`, `record_closure_demo`, `mutable_closures_demo`, `closure_view_demo` |
| `Outcome`, `Problem`, `?`, `Text`→`Problem`, `with-context` | `Outcome`, `Stdlib*` | — | `AsyncIOCompletes`, `AutoJoin` (Outcome use) | `prelude_demo` |
| `Copy` blueprints vs `Release`, drop order, `put!`, moves, returns | `DropCopy` | `release_copy_conflict`, `copy_noncopy_field` | `DropRelease`, `CopyValue`, `LeakFree`, `ScopeExact`, `TextClosureLeak` | `copy_ownership_demo`, `closure_lifecycle_demo`, `record_closure_demo`; `bad_copy_noncopy_field` |
| Checked bounds, panic/assert, integer arithmetic, traps | `Builtins`, `ArithmeticStatic`, `UnsafeSurface` (unchecked) | — | `ArithmeticStatic`; `native_fail/Arithmetic*` (both modes), `ArrayBounds*` | — (selfhost has bad type/arith diagnostics, not runtime panics) |
| `static`/`const` one-time init and identity | `ArithmeticStatic`, `Modules`, `Helper` | — | `ArithmeticStatic` | `import_demo`, `prelude_demo` (consts) |
| Loops (`while`/`loop`/`for`), break/continue/return, for over iterators | `Loops`, `Iterators` | — | `Iterators`, `WorkStealing` | `loops_demo`, `loop_fixed_point_demo`, `unreachable_early_demo`; bad break/unreachable cases |
| Macros/hygiene/fuel/quasiquote/gensym | `Macros` | — | — (manual `examples/macros.crips`, not in native fixture script) | `macros_demo` (subset; no gensym/text helpers) |
| Unsafe blocks/canes, raw pointers, manual alloc, unchecked ops, asm, intrinsics | `Unsafe`, `UnsafeSurface` | `unsafe_requires_block`, `unsafe_builtin_requires_block` | `UnsafeSurface` | — (selfhost accepts unsafe syntax without gating per README) |
| Structured tasks `spawn`/`await`, Transfer/Share capture checks | `Tasks` (eager) | `task_non_transfer`, `task_non_share` | `AutoJoin`, `WorkStealing`, `ParallelIterators`, `ConcurrencyNet` | `shared_tasks_demo`, `task_pool_demo`, `auto_join_demo` |
| Task runtime: stackful coroutines, work stealing, blocking pool, auto-join | — (eager only) | — | `WorkStealing` (`CRIPS_WORKERS=1/2`), `AutoJoin`, `ConcurrencyNet`, `TextClosureLeak`? (no tasks), `AsyncIOCompletes` | `task_pool_demo`, `auto_join_demo` (selfhost own runtime) |
| Async file/TCP/UDP/DNS jobs, cancellation/timeouts, release/slot reuse | `AsyncIOTests` (file emulation; UDP/DNS/TCP rejected) | — | `AsyncIOCompletes` (`CRIPS_WORKERS`, `CRIPS_IO_WORKERS`), `ConcurrencyExtended` | — |
| Concurrency: mutex/rwlock/atomics/ordering, condvar/barrier, channels, cancel token, TCP | `ConcurrencyInterp`, `ConcurrencyExtended` (emulated) | — | `ConcurrencyNet`, `ConcurrencyExtended` | — |
| Compiler-native smart pointers `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` | `SmartPointersTests` exercises **lib wrappers**, not compiler-native builtins (see gaps) | — | `GenericSmartPointers` (compiler-native builtins in native) | — |
| Compiler-native `Map`/`Set`/`Deque` (bucketed hash maps/sets) | `GenericCollections`, `HashCollections` | — | `GenericCollections`, `HashCollections` | — |
| `List`/`Box`/`Bytes`/`Text` operations and cleanup | `Builtins`, `DropCopy`, `StringsAllocator` | — | `LeakFree`, `TextClosureLeak`, `ScopeExact`, `Simd` | `closure_list_ops_demo` (List), `copy_ownership_demo` |
| `Array<T,N>` fixed-size arrays | `ArrayTests` | `array_*` compile-fail cases | `ArrayNative`; `native_fail/ArrayBounds*` | — |
| SIMD 128-bit and 256-bit families/intrinsics | `SimdTests` | `simd_*` compile-fail cases | `Simd` | — |
| Inline `asm` operand constraints/clobbers | `UnsafeSurface` (basic), `AsmOperands` native | `asm_*` compile-fail cases | `AsmOperands` | — |
| `lib/` standard library sets | `Stdlib`, `StdlibExtra`, `StdlibIter`, `StdlibJsonParse`, `StdlibUnicode`, `StdlibIo`, `StdlibNet`, `StdlibSql`, `StdlibCollectionsExtra`, `StdlibBitset`, `StdlibEncoding`, `StdlibGraph`, `StdlibHash`, `StdlibMatrix`, `StdlibQueue`, `ReaderTests`, `ConcurrencyInterp`, `ConcurrencyExtended`, `SmartPointersTests`, `AllocatorTests`, `AsyncIOTests`, `StringsAllocator`, `ParallelTests` | — | `AllocatorNative`, `SmartPointersNative`, `ConcurrencyNet`, `ConcurrencyExtended`, `ParallelIterators`, `AsyncIOCompletes` (subset of sets) | — (selfhost has its own prelude subset, no lib sets) |
| Interpreter/native parity for examples | `examples/*` manual/native verification noted in docs; not all in scripts | — | — | examples verified manually with selfhost per `selfhost/README.md` |

### 1.1 Compile-fail cases (`tests/compile_fail/`)

All 37 pass:

| Group | Cases |
|---|---|
| Ownership/views/types/tasks | `use_after_move_take`, `edit_immutable_var`, `edit_conflict_live_view`, `return_view_of_local`, `return_view_of_take_param`, `non_exhaustive_match`, `type_mismatch`, `unknown_name`, `task_non_transfer`, `task_non_share`, `release_copy_conflict`, `copy_noncopy_field` |
| Unsafe gating | `unsafe_requires_block`, `unsafe_builtin_requires_block`, `asm_requires_block` |
| Array checks | `array_element_type_mismatch`, `array_infer_length`, `array_invalid_arity`, `array_invalid_length`, `array_length_mismatch`, `array_set_type_mismatch` |
| SIMD checks | `simd_constructor_lane_type`, `simd_family_mismatch`, `simd_fma_int`, `simd_lane_out_of_bounds`, `simd_lane_type`, `simd_sqrt_int`, `simd_wrong_lane_count` |
| Asm checks | `asm_bad_constraint`, `asm_bad_matching`, `asm_duplicate_output`, `asm_input_prefix`, `asm_non_scalar_operand`, `asm_output_immutable`, `asm_output_not_place`, `asm_unknown_clause`, `asm_unknown_operand` |

### 1.2 Native fixtures (`tests/native/`, 24 files, 24 base checks; plus 10 `native_fail` files checked in both modes)

`AllocatorNative`, `AnyGeneric`, `ArithmeticStatic`, `ArrayNative`,
`AsmOperands`, `AsyncCancelStress`, `AsyncIOCompletes` (+worker/IO variants),
`AutoJoin`, `ConcurrencyExtended`, `ConcurrencyNet`, `CopyValue`, `DropRelease`,
`GenericCollections`, `GenericSmartPointers`, `HashCollections`, `Iterators`,
`LeakFree`, `ParallelIterators`, `ScopeExact`, `Simd`,
`SmartPointersNative`, `TextClosureLeak`, `UnsafeSurface`, `WorkStealing`
(+worker variants). `native_fail/` has `ArrayBoundsRead`, `ArrayBoundsWrite`,
and eight `Arithmetic*` trap cases (`Add/Sub/Mul/UnaryOverflow`,
`IntMinDivNeg1`, `IntMinDivNeg1Narrow`, `DivZero`, `ModZero`).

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

## 2. Obvious parity gaps and audit findings

### 2.1 Remaining feature limits (kept open, not claimed solved)

These are assigned to other workstreams and remain true in this snapshot:

1. **`Array<T, N>` is fixed-size and literal-length only.** `(Array T N)` and
   the array surface (`array`, `array-filled`, `array-new`, `len`/`at`/
   `set-at!`, etc.) are implemented, but `N` must be a non-negative integer
   literal and there is no grow/shrink surface; use `List`/`Deque` for dynamic
   containers.
2. **`Map`/`Set` aliases share one bucketed implementation.** `Map`/`Set` use
   bucketed hash tables with deterministic insertion-order links;
   `HashMap`/`HashSet`/`OrderedMap`/`OrderedSet` share that implementation and
   semantics (no separate ordered-tree variant).
3. **SIMD breadth** covers the explicit 128-bit families
   `F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` and 256-bit families
   `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32` with listed intrinsics; exotic
   target-specific intrinsics are not exposed.
4. **`asm` remains an unsafe surface with a subset interpreter.** Structured
   `(in ...)`/`(out ...)`/`(in-out ...)` constraints, clobbers, and `%N`
   operands are validated/lowered; the interpreter simulates a subset of
   integer instructions (`mov`/`add`/`sub`/`imul`/`xor`/`and`/`or`/`shl`/
   `shr`/`inc`/`dec`/`neg`/`nop`) and rejects other assembly as native-only.
5. **Async helper-pool caveat:** file/TCP/UDP async helpers use
   cancellation-aware nonblocking poll loops and unwind promptly on
   cancel/deadline, releasing slots; DNS helpers use an owned refcounted
   resolver pool and abandon the request on cancel/deadline, but the
   uninterruptible `getaddrinfo` worker may finish later (joined at shutdown).
   Scheduler workers are never blocked by helpers; synchronous blocking syscalls
   use the dedicated blocking pool.
6. **Matmul benchmark caveat:** the committed benchmark report shows `matmul`
   ~2% behind Rust (faster than Blood); the geomean speed/size gates are
   documented in `benchmarks/REPORT.md` and are not re-run or claimed solved
   by this documentation work.

### 2.2 Native/interpreter parity differences visible in code/tests

7. **Interpreter tasks are eager.** `spawn` evaluates the closure immediately
   and `await` takes the stored result; the interpreter does not model stackful
   suspension, work stealing, blocking pools, auto-join of un-awaited tasks,
   concurrent channel blocking, or real races. Native fixtures
   (`AutoJoin`, `WorkStealing`, `ConcurrencyNet`, `AsyncIOCompletes`) carry
   those claims, not `tests/conformance/Tasks.crips`.
8. **Async UDP/DNS/TCP are native-only** in the interpreter (documented in
   `docs/CONFORMANCE.md` and `lib/Async.crips`); interpreter `AsyncIOTests`
   emulates file jobs/cancel/timeout/release/slot tables deterministically.
   Channels in the interpreter panic instead of blocking when empty;
   condition/barrier behavior is emulated.
9. **Externs in the interpreter are a fixed runtime whitelist.** `extern` canes
   used by `lib/Concurrency.crips`, `lib/Async.crips`, `lib/SmartPointers.crips`
   are emulated for their listed primitives; arbitrary user `extern` calls are
   native-only (`call_runtime_extern` error).
10. **Pointer modeling differs.** The interpreter models pointers as integer
    addresses in a `HashMap` address space and supports scalar-sized accesses
    (`Int`/`Bool`/`Char`/`Float`/integer widths); aggregate pointer reads/writes
    panic as unsupported in the interpreter, whereas native `ptr-read`/
    `ptr-write!` emit C pointer dereferences for the pointee type.
11. **Native dynamic dispatch writeback fallback:** edit-through-`any` writes
    back only for direct mutable places; handles escaping through returns,
    closures, or containers clear the writeback origin and fall back to copy
    semantics. Generic impl dynamic dispatch enumerates concrete program types
    collected at compile time.

### 2.3 New parity/soundness findings from this audit

The following were verified with small local probes (files under ignored
`.crips-build/`, not committed; commands shown). Findings 15–17 have since been
fixed with committed regressions; findings 12–14 and 18–22 remain open gaps:

12. **Loop-carried move checker gap (seed compiler, memory-safety severity).**
    `crips check` accepts moving a non-`Copy` binding to a `take` parameter in a
    loop without reinitialization. Native code then performs a real
    use-after-free/double-drop:
    ```scheme
    (set AuditLoopMove (export main)
      (cane consume ((t (take Text))) -> ())
      (cane main () -> ()
        (var i 0)
        (let t (text-concat "a" "b"))
        (while (< i 2) (consume t) (put! i (+ i 1)))))
    ```
    `crips check`: `ok`; manual ASan build: `heap-use-after-free` in
    `crips_tmp_detach`. Interpreter runs (Rust memory safe) but repeats the
    move/drop. Selfhost implements repeated-iteration loop move analysis and has
    `loop_fixed_point_demo` + bad loop-move tests; the seed compiler's
    `borrow.rs` does not. See `docs/SAFETY.md` §6.1.

13. **Closure-returning-view checker/lowering gap.** A closure declared
    `(cane () -> (view Text) (do (let t (text-concat "he" "llo")) t))` passes
    `crips check`, fails native C compilation (incompatible return type), and
    returns a value in the interpreter. Seed `borrow.rs` does not run
    `check_view_escape` on lambda bodies. Stored-view fields constructed from
    locals show the same check-accepted/native-clang-error pattern. See
    `docs/SAFETY.md` §6.2.

14. **Mutable closure captures differ between seed backends.** A closure
    `(put! x (+ x 1))` over an outer `var x` prints `1` in `--interp` (shared
    environment cell) and `0` in native (captured snapshot); borrow checking
    allows it. Selfhost implements refcounted/locked shared cells. Treat mutable
    captures in the seed implementation as unsupported until aligned.

15. **Integer arithmetic parity — fixed.** Both backends now checked
    `+ - * / %` and unary `-` across fixed widths with aligned trap messages,
    including division/modulo by zero and signed `INT_MIN / -1` (`/` traps
    `"integer overflow"`; `%` yields `0`). Covered by
    `tests/conformance/ArithmeticStatic.crips`, `tests/native/ArithmeticStatic.crips`,
    and `tests/native_fail/Arithmetic*.crips` (both native and interp modes).
    Remaining `abs(INT_MIN)`/shift/bitwise edge cases are documented in
    `docs/SAFETY.md` §3.3.
16. **Float division-by-zero parity — fixed.** Both backends use IEEE-754
    float division (`1.0 / 0.0` -> infinity, `0.0 / 0.0` -> NaN) without
    trapping; covered in `ArithmeticStatic` conformance/native fixtures.
17. **`static`/`const` initialization parity — fixed.** Both backends lazily
    initialize once on first use and copy/clone returned values consistently;
    native uses `pthread_once` static storage with reference-counted
    `Cell`/`RefCell` handles and process-lifetime parked text allocations.
    Side-effect-once and shared-handle identity are covered in
    `ArithmeticStatic`; static storage still has no compile-time constant
    folding/restriction and is not deterministically dropped at exit.
18. **Native test script is not ASan-instrumented.** `tests/run_native_tests.sh`
    sets `ASAN_OPTIONS`, but `compiler/src/main.rs` does not pass
    `-fsanitize=address` to clang. Manual ASan+UBSan builds of `LeakFree`,
    `TextClosureLeak`, `ScopeExact`, `ArithmeticStatic`, and
    `GenericSmartPointers` passed cleanly, while the same manual build caught
    finding 12 above. `docs/CONFORMANCE.md` and `docs/SAFETY.md` were corrected
    to state this; adding optional sanitizer flags to the harness is a
    recommended next step.
19. **Compiler-native smart pointer builtins lack interpreter conformance
    coverage.** `tests/conformance/SmartPointersTests.crips` imports
    `lib/SmartPointers.crips` wrappers (`CellInt`, runtime handle externs), not
    the compiler-native `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` builtins.
    Native `GenericSmartPointers.crips` exercises compiler-native builtins;
    there is no matching interpreter conformance test for them. (`GenericCollections`
    has both conformance and native coverage; `SimdTests`/`Simd` has both.)
20. **`Error-From` is a checker hook only.** The checker allows `?` conversion
    when a contract named `Error-From` exists, but no standard `Error-From`
    contract/conversion call is implemented; backends only convert `Text` →
    `Problem`. Do not rely on custom `Error-From`.
21. **Macros have no automated native fixture.** Macros are covered in
    interpreter conformance (`Macros.crips`) and selfhost (`macros_demo`), and
    `examples/macros.crips` is mentioned as manually verified, but there is no
    `tests/native/` macro fixture. Expansion happens before backend selection,
    so risk is lower than semantic backends, but coverage is asymmetric.
22. **Selfhost subset parity.** Selfhost tests cover core language and its own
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

For fresh benchmark numbers run `node benchmarks/measure_crips.mjs --runs 7`
(see `benchmarks/REPORT.md` for the committed snapshot, including the `matmul`
caveat); this documentation task did not rerun the benchmark suite.
