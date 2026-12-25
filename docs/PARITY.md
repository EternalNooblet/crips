# crips Parity and Test Coverage Matrix

**Snapshot:** 2026-12-24. This matrix maps language features to the four test
surfaces requested by the 1.0 plan:

1. **Interpreter tests** — `tests/conformance/*.crips` run by `crips test`
   (`bash tests/run_tests.sh`).
2. **Compile-fail tests** — `tests/compile_fail/<case>/input.crips` +
   `expected.txt` run by `crips check` (same script).
3. **Native fixtures** — `tests/native/*.crips` + `.expected` run by
   `crips run` under `bash tests/run_native_tests.sh`, including extra
   `CRIPS_WORKERS`/`CRIPS_IO_WORKERS` modes.
4. **Selfhost tests** — `selfhost/tests/run.sh` valid programs (`23`) and
   rejected programs (`selfhost/tests/bad/`, `48`), plus the fixed point
   `bash selfhost/build.sh`.

Baseline results in this worktree:

```
bash tests/run_tests.sh
  conformance: 47/47 files ok, 164 tests passed, 0 failed
  compile-fail: 38/38 cases passed
  TOTAL: 202 passed, 0 failed

bash tests/run_native_tests.sh
  native conformance: 29 passed, 0 failed  (25 fixture files plus 4
  native_fail native/interp checks; 6 output-checked worker-mode reruns are
  checked separately and not counted in the pass total)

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
| Closures, first-class canes, higher-order functions, captures | `Closures`, `MutableClosures`, `AnyGeneric`, `ParallelTests` | `task_mut_non_transfer` (spawn capture) | `AnyGeneric`, `MutableClosures`, `MutableClosureLeak`, `TextClosureLeak`, `ParallelIterators` | `closures_demo`, `closure_lifecycle_demo`, `closure_list_ops_demo`, `record_closure_demo`, `mutable_closures_demo`, `closure_view_demo` |
| `Outcome`, `Problem`, `?`, `Text`→`Problem`, `with-context` | `Outcome`, `Stdlib*` | — | `AsyncIOCompletes`, `AutoJoin` (Outcome use) | `prelude_demo` |
| `Copy` blueprints vs `Release`, drop order, `put!`, moves, returns | `DropCopy` (including mutable-capture cleanup) | `release_copy_conflict`, `copy_noncopy_field` | `DropRelease`, `CopyValue`, `LeakFree`, `ScopeExact`, `TextClosureLeak`, `MutableClosureLeak` | `copy_ownership_demo`, `closure_lifecycle_demo`, `record_closure_demo`; `bad_copy_noncopy_field` |
| Checked bounds, panic/assert, integer arithmetic | `Builtins`, `UnsafeSurface` (unchecked) | — | `UnsafeSurface` (unchecked); no dedicated panic/bounds/overflow fixture | — (selfhost has bad type/arith diagnostics, not runtime panics) |
| Loops (`while`/`loop`/`for`), break/continue/return, for over iterators | `Loops`, `Iterators` | — | `Iterators`, `WorkStealing` | `loops_demo`, `loop_fixed_point_demo`, `unreachable_early_demo`; bad break/unreachable cases |
| Macros/hygiene/fuel/quasiquote/gensym | `Macros` | — | — (manual `examples/macros.crips`, not in native fixture script) | `macros_demo` (subset; no gensym/text helpers) |
| Unsafe blocks/canes, raw pointers, manual alloc, unchecked ops, structured asm operands/clobbers, intrinsics | `Unsafe`, `UnsafeSurface` (incl. asm operand constraints) | `unsafe_requires_block`, `unsafe_builtin_requires_block`, `asm_*` (10 operand/constraint/gating cases) | `UnsafeSurface`, `AsmOperands` | — (selfhost accepts unsafe syntax without gating per README) |
| Structured tasks `spawn`/`await`, Transfer/Share capture checks | `Tasks` (eager) | `task_non_transfer`, `task_non_share`, `task_mut_non_transfer` | `AutoJoin`, `WorkStealing`, `ParallelIterators`, `ConcurrencyNet`, `MutableClosures` | `shared_tasks_demo`, `task_pool_demo`, `auto_join_demo` |
| Task runtime: stackful coroutines, work stealing, blocking pool, auto-join | — (eager only) | — | `WorkStealing` (`CRIPS_WORKERS=1/2`), `AutoJoin`, `ConcurrencyNet`, `AsyncIOCompletes`, `MutableClosures`, `MutableClosureLeak` | `task_pool_demo`, `auto_join_demo` (selfhost own runtime) |
| Async file/TCP/UDP/DNS jobs, cancellation/timeouts, release/slot reuse | `AsyncIOTests` (file emulation; UDP/DNS/TCP rejected) | — | `AsyncIOCompletes` (`CRIPS_WORKERS`, `CRIPS_IO_WORKERS`), `AsyncCancelStress` (`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1`), `ConcurrencyExtended` | — |
| Concurrency: mutex/rwlock/atomics/ordering, condvar/barrier, channels, cancel token, TCP | `ConcurrencyInterp`, `ConcurrencyExtended` (emulated) | — | `ConcurrencyNet`, `ConcurrencyExtended` | — |
| Compiler-native smart pointers `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` | `SmartPointersTests` exercises **lib wrappers**, not compiler-native builtins (see gaps) | — | `GenericSmartPointers` (compiler-native builtins in native) | — |
| Compiler-native bucketed `Map`/`Set`/`Deque` | `GenericCollections`, `HashCollections` | — | `GenericCollections`, `HashCollections` | — |
| Fixed-size generic `Array<T, N>` | `ArrayTests` | `array_element_type_mismatch`, `array_infer_length`, `array_invalid_arity`, `array_invalid_length`, `array_length_mismatch`, `array_set_type_mismatch` | `ArrayNative`; `native_fail/ArrayBoundsRead`, `ArrayBoundsWrite` | — |
| `List`/`Box`/`Bytes`/`Text` operations and cleanup | `Builtins`, `DropCopy`, `StringsAllocator`, `MutableClosures` | — | `LeakFree`, `TextClosureLeak`, `ScopeExact`, `Simd`, `MutableClosures`, `MutableClosureLeak` | `closure_list_ops_demo` (List), `copy_ownership_demo` |
| SIMD 128-bit and 256-bit families/intrinsics | `SimdTests` | `simd_*` (7 lane/family/type cases) | `Simd` | — |
| `lib/` standard library sets | `Stdlib`, `StdlibExtra`, `StdlibIter`, `StdlibJsonParse`, `StdlibUnicode`, `StdlibIo`, `StdlibNet`, `StdlibSql`, `StdlibCollectionsExtra`, `StdlibBitset`, `StdlibEncoding`, `StdlibGraph`, `StdlibHash`, `StdlibMatrix`, `StdlibQueue`, `ReaderTests`, `ConcurrencyInterp`, `ConcurrencyExtended`, `SmartPointersTests`, `AllocatorTests`, `AsyncIOTests`, `StringsAllocator`, `ParallelTests` | — | `AllocatorNative`, `SmartPointersNative`, `ConcurrencyNet`, `ConcurrencyExtended`, `ParallelIterators`, `AsyncIOCompletes` (subset of sets) | — (selfhost has its own prelude subset, no lib sets) |
| Interpreter/native parity for examples | `examples/*` manual/native verification noted in docs; not all in scripts | — | — | examples verified manually with selfhost per `selfhost/README.md` |

### 1.1 Compile-fail cases (`tests/compile_fail/`)

All 38 pass:

| Case(s) | Feature checked |
|---|---|
| `use_after_move_take` | take move invalidates source binding |
| `edit_immutable_var` | edit call needs mutable `var`/edit param |
| `edit_conflict_live_view` | edit conflicts with live stored view |
| `return_view_of_local`, `return_view_of_take_param` | view escape from local/take param |
| `non_exhaustive_match`, `type_mismatch`, `unknown_name` | match exhaustiveness, operator types, name resolution |
| `task_non_transfer`, `task_non_share`, `task_mut_non_transfer` | spawn moved/`put!` capture requires `Transfer`; view capture requires `Share` |
| `unsafe_requires_block`, `unsafe_builtin_requires_block` | unsafe syntax and unsafe builtins require unsafe context |
| `release_copy_conflict`, `copy_noncopy_field` | `Release`/`Copy` exclusivity and all-`Copy` fields |
| `array_element_type_mismatch`, `array_infer_length`, `array_invalid_arity`, `array_invalid_length`, `array_length_mismatch`, `array_set_type_mismatch` | fixed-size `Array<T,N>` arity, length literal, inferred/declared length, element/set type |
| `asm_bad_constraint`, `asm_bad_matching`, `asm_duplicate_output`, `asm_input_prefix`, `asm_non_scalar_operand`, `asm_output_immutable`, `asm_output_not_place`, `asm_requires_block`, `asm_unknown_clause`, `asm_unknown_operand` | asm operand constraints, matching, output places/mutability, scalar types, clause/operand validation, unsafe gating |
| `simd_constructor_lane_type`, `simd_family_mismatch`, `simd_fma_int`, `simd_lane_out_of_bounds`, `simd_lane_type`, `simd_sqrt_int`, `simd_wrong_lane_count` | SIMD constructor/lane types, family matching, fma/sqrt domain, lane bounds/count |

### 1.2 Native fixtures (`tests/native/`, 25 files, 29 base checks including `native_fail` + 6 output-checked reruns)

`AllocatorNative`, `AnyGeneric`, `ArrayNative`, `AsmOperands`, `AsyncCancelStress`
(+stress rerun), `AsyncIOCompletes` (+worker/IO variants), `AutoJoin`,
`ConcurrencyExtended`, `ConcurrencyNet`, `CopyValue`, `DropRelease`,
`GenericCollections`, `GenericSmartPointers`, `HashCollections`, `Iterators`,
`LeakFree`, `MutableClosureLeak`, `MutableClosures`, `ParallelIterators`,
`ScopeExact`, `Simd`, `SmartPointersNative`, `TextClosureLeak`, `UnsafeSurface`,
`WorkStealing` (+worker variants); plus `tests/native_fail/ArrayBoundsRead` and
`ArrayBoundsWrite` run in native and interpreter modes (4 checks).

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

### 2.1 Remaining documented gaps (not claimed solved)

These remain true in this snapshot; the earlier open gaps for `Array<T, N>`,
bucketed `Map`/`Set`, 256-bit SIMD, structured `asm` operand constraints,
tightened async helper cancellation, and mutable closure captures are
implemented and covered by tests as recorded in §1 and `docs/SAFETY.md` §6.5:

1. **Exotic target-specific SIMD/asm surface.** SIMD covers the explicit
   128-bit families (`F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16`) and 256-bit
   families (`F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32`) with the listed
   intrinsics; exotic target intrinsics are not exposed. Inline `asm` supports
   structured `out`/`in`/`in-out`/`clobber` clauses with checker validation and
   native extended-asm emission; the interpreter emulates the listed common
   integer instructions (`mov`/`add`/`sub`/`imul`/`xor`/`and`/`or`/`shl`/`shr`/
   `inc`/`dec`/`neg`/`nop`) and rejects other instructions as native-only.
2. **Async cancellation remains library-level.** `Async` jobs and
   `Concurrency.CancellationToken` expose explicit cancel/timeout APIs; there
   is no task cancellation token/propagation at `await`. Native file/TCP/UDP
   helpers use cancellation-aware cooperative nonblocking/poll waits and release
   pool slots promptly on cancel/deadline; DNS runs on an owned cancellable
   resolver pool where an abandoned `getaddrinfo` call may finish on its worker
   after its request/slot is abandoned. Synchronous blocking syscalls still use
   the dedicated blocking pool.
3. **Matmul benchmark caveat:** the committed benchmark report shows `matmul`
   ~2% behind Rust (faster than Blood); the geomean speed/size gates are
   documented in `benchmarks/REPORT.md` and are not re-run or claimed solved
   by this documentation work.

### 2.2 Native/interpreter parity differences visible in code/tests

4. **Interpreter tasks are eager.** `spawn` evaluates the closure immediately
   and `await` takes the stored result; the interpreter does not model stackful
   suspension, work stealing, blocking pools, auto-join of un-awaited tasks,
   concurrent channel blocking, or real races. Native fixtures
   (`AutoJoin`, `WorkStealing`, `ConcurrencyNet`, `AsyncIOCompletes`,
   `MutableClosures`) carry those claims, not `tests/conformance/Tasks.crips`.
5. **Async UDP/DNS/TCP are native-only** in the interpreter (documented in
   `docs/CONFORMANCE.md` and `lib/Async.crips`); interpreter `AsyncIOTests`
   emulates file jobs/cancel/timeout/release/slot tables deterministically.
   Channels in the interpreter panic instead of blocking when empty;
   condition/barrier behavior is emulated.
6. **Externs in the interpreter are a fixed runtime whitelist.** `extern` canes
   used by `lib/Concurrency.crips`, `lib/Async.crips`, `lib/SmartPointers.crips`
   are emulated for their listed primitives; arbitrary user `extern` calls are
   native-only (`call_runtime_extern` error).
7. **Pointer modeling differs.** The interpreter models pointers as integer
   addresses in a `HashMap` address space and supports scalar-sized accesses
   (`Int`/`Bool`/`Char`/`Float`/integer widths); aggregate pointer reads/writes
   panic as unsupported in the interpreter, whereas native `ptr-read`/
   `ptr-write!` emit C pointer dereferences for the pointee type.
8. **Native dynamic dispatch writeback fallback:** edit-through-`any` writes
   back only for direct mutable places; handles escaping through returns,
   closures, or containers clear the writeback origin and fall back to copy
   semantics. Generic impl dynamic dispatch enumerates concrete program types
   collected at compile time.
9. **Inline `asm` instruction coverage differs.** Native emits the checked
   extended-asm template to Clang; the interpreter emulates only the listed
   common integer instructions and rejects other instructions as native-only.
10. **Immutable closure captures are snapshot/cloned in native** (non-`Copy`
    values are cloned into the closure environment), while the interpreter
    shares binding cells and rejects `put!` on immutable `let` captures. Mutable
    `var` captures now use shared locked cells with matching observable
    behavior in both backends.

### 2.3 New parity/soundness findings from this audit

The following were verified with small local probes and remain known
defects/gaps until fixed:

11. **Loop-carried move checker gap (seed compiler, memory-safety severity).**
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

12. **Closure-returning-view checker/lowering gap.** A closure declared
    `(cane () -> (view Text) (do (let t (text-concat "he" "llo")) t))` passes
    `crips check`, fails native C compilation (incompatible return type), and
    returns a value in the interpreter. Seed `borrow.rs` does not run
    `check_view_escape` on lambda bodies. Stored-view fields constructed from
    locals show the same check-accepted/native-clang-error pattern. See
    `docs/SAFETY.md` §6.2.

13. **Integer arithmetic parity gaps.**
    - Interpreter binary `+ - * / %` uses `i128` then casts to `i64` without
      overflow checks: `(+ 9223372036854775807 1)` prints
      `-9223372036854775808` in `--interp`; native panics `integer overflow`.
    - Native inline `/` does not guard `INT_MIN / -1` (runtime has a checked
      helper, but codegen uses raw `/`): `(/ -9223372036854775808 -1)` produced
      garbage native output (C UB) while `--interp` wrapped; both violate the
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
    `TextClosureLeak`, `ScopeExact`, `MutableClosures`, and
    `MutableClosureLeak` passed cleanly, while the same manual build caught
    finding 11 above. `docs/CONFORMANCE.md` and `docs/SAFETY.md` were corrected
    to state this; adding optional sanitizer flags to the harness is a
    recommended next step.
17. **Compiler-native smart pointer builtins lack interpreter conformance
    coverage.** `tests/conformance/SmartPointersTests.crips` imports
    `lib/SmartPointers.crips` wrappers (`CellInt`, runtime handle externs), not
    the compiler-native `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` builtins.
    Native `GenericSmartPointers.crips` exercises compiler-native builtins;
    there is no matching interpreter conformance test for them. (`GenericCollections`/
    `HashCollections` and `SimdTests`/`Simd` have both surfaces.)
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

The same recipe was run for `TextClosureLeak`, `ScopeExact`,
`MutableClosures`, and `MutableClosureLeak` with `detect_leaks=1`.
For fresh benchmark numbers run `node benchmarks/measure_crips.mjs --runs 7`
(see `benchmarks/REPORT.md` for the committed snapshot, including the `matmul`
caveat); this documentation task did not rerun the benchmark suite.
