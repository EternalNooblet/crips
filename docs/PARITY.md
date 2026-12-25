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
  conformance: 47/47 files ok, 162 tests passed, 0 failed
  compile-fail: 44/44 cases passed
  TOTAL: 206 passed, 0 failed

bash tests/run_native_tests.sh
  native conformance: 28 passed, 0 failed  (24 fixture files, 2 native_fail
  fixtures checked in native+interpreter modes, plus output-checked worker/async
  stress reruns; the script does not count reruns in the pass total)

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
| Canes, parameter modes `view`/`edit`/`take`, mutability | `Basics`, `DropCopy`, `Iterators`, `RegionInference`, `ViewClosureFields` | `use_after_move_take`, `edit_immutable_var`, `edit_conflict_live_view`, `closure_return_view_*`, `stored_view_*` | `CopyValue`, `DropRelease`, `ScopeExact`, `AnyGeneric`, `ViewClosureFields` | `path_move_demo`, `match_move_demo`, `nll_view_demo`, `copy_ownership_demo`, `view_origin_demo`; bad move/view cases (14 move/view rejects) |
| Cross-set view/region scheme inference | `RegionInference`, `RegionHelper`, `ViewClosureFields` | `return_view_of_local`, `return_view_of_take_param`, `closure_return_view_*`, `stored_view_*` | `ViewClosureFields` | `view_origin_demo`, `closure_view_demo`, `nll_view_demo`; bad view alias/expression/helper/region cases |
| Closures, first-class canes, higher-order functions, captures | `Closures`, `AnyGeneric`, `ParallelTests`, `ViewClosureFields` | `closure_return_view_of_local`, `closure_return_view_alias`, `closure_return_view_take_param` | `AnyGeneric`, `TextClosureLeak`, `ParallelIterators`, `ViewClosureFields` | `closures_demo`, `closure_lifecycle_demo`, `closure_list_ops_demo`, `record_closure_demo`, `mutable_closures_demo`, `closure_view_demo` |
| `Outcome`, `Problem`, `?`, `Text`→`Problem`, `with-context` | `Outcome`, `Stdlib*` | — | `AsyncIOCompletes`, `AutoJoin` (Outcome use) | `prelude_demo` |
| `Copy` blueprints vs `Release`, drop order, `put!`, moves, returns | `DropCopy` | `release_copy_conflict`, `copy_noncopy_field` | `DropRelease`, `CopyValue`, `LeakFree`, `ScopeExact`, `TextClosureLeak` | `copy_ownership_demo`, `closure_lifecycle_demo`, `record_closure_demo`; `bad_copy_noncopy_field` |
| Checked bounds, panic/assert, integer arithmetic | `Builtins`, `ArrayTests`, `UnsafeSurface` (unchecked) | `array_*`, `asm_*` | `ArrayNative`, `native_fail/ArrayBoundsRead`, `native_fail/ArrayBoundsWrite`, `UnsafeSurface` (unchecked); no dedicated arithmetic overflow fixture | — (selfhost has bad type/arith diagnostics, not runtime panics) |
| Loops (`while`/`loop`/`for`), break/continue/return, for over iterators | `Loops`, `Iterators` | — | `Iterators`, `WorkStealing` | `loops_demo`, `loop_fixed_point_demo`, `unreachable_early_demo`; bad break/unreachable cases |
| Macros/hygiene/fuel/quasiquote/gensym | `Macros` | — | — (manual `examples/macros.crips`, not in native fixture script) | `macros_demo` (subset; no gensym/text helpers) |
| Unsafe blocks/canes, raw pointers, manual alloc, unchecked ops, asm, intrinsics | `Unsafe`, `UnsafeSurface` | `unsafe_requires_block`, `unsafe_builtin_requires_block`, `asm_*` (10 cases) | `UnsafeSurface`, `AsmOperands` | — (selfhost accepts unsafe syntax without gating per README) |
| Structured tasks `spawn`/`await`, Transfer/Share capture checks | `Tasks` (eager) | `task_non_transfer`, `task_non_share` | `AutoJoin`, `WorkStealing`, `ParallelIterators`, `ConcurrencyNet` | `shared_tasks_demo`, `task_pool_demo`, `auto_join_demo` |
| Task runtime: stackful coroutines, work stealing, blocking pool, auto-join | — (eager only) | — | `WorkStealing` (`CRIPS_WORKERS=1/2`), `AutoJoin`, `ConcurrencyNet`, `TextClosureLeak`? (no tasks), `AsyncIOCompletes` | `task_pool_demo`, `auto_join_demo` (selfhost own runtime) |
| Async file/TCP/UDP/DNS jobs, cancellation/timeouts, release/slot reuse | `AsyncIOTests` (file emulation; UDP/DNS/TCP rejected) | — | `AsyncIOCompletes` (`CRIPS_WORKERS`, `CRIPS_IO_WORKERS`), `ConcurrencyExtended` | — |
| Concurrency: mutex/rwlock/atomics/ordering, condvar/barrier, channels, cancel token, TCP | `ConcurrencyInterp`, `ConcurrencyExtended` (emulated) | — | `ConcurrencyNet`, `ConcurrencyExtended` | — |
| Compiler-native smart pointers `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` | `SmartPointersTests` exercises **lib wrappers**, not compiler-native builtins (see gaps) | — | `GenericSmartPointers` (compiler-native builtins in native) | — |
| Compiler-native `Map`/`Set`/`Deque` (bucketed insertion-order Map/Set) | `GenericCollections`, `HashCollections` | — | `GenericCollections`, `HashCollections` | — |
| `List`/`Box`/`Bytes`/`Text` operations and cleanup | `Builtins`, `DropCopy`, `StringsAllocator`, `ArrayTests` | — | `LeakFree`, `TextClosureLeak`, `ScopeExact`, `Simd`, `ArrayNative` | `closure_list_ops_demo` (List), `copy_ownership_demo` |
| Fixed-size `Array<T, N>` (literal/filled/new, bounds, cleanup) | `ArrayTests` | `array_*` (6 cases) | `ArrayNative`, `native_fail/ArrayBoundsRead`, `native_fail/ArrayBoundsWrite` | — |
| SIMD 128-bit and 256-bit families/intrinsics | `SimdTests` | `simd_*` (7 cases) | `Simd` | — |
| `lib/` standard library sets | `Stdlib`, `StdlibExtra`, `StdlibIter`, `StdlibJsonParse`, `StdlibUnicode`, `StdlibIo`, `StdlibNet`, `StdlibSql`, `StdlibCollectionsExtra`, `StdlibBitset`, `StdlibEncoding`, `StdlibGraph`, `StdlibHash`, `StdlibMatrix`, `StdlibQueue`, `ReaderTests`, `ConcurrencyInterp`, `ConcurrencyExtended`, `SmartPointersTests`, `AllocatorTests`, `AsyncIOTests`, `StringsAllocator`, `ParallelTests` | — | `AllocatorNative`, `SmartPointersNative`, `ConcurrencyNet`, `ConcurrencyExtended`, `ParallelIterators`, `AsyncIOCompletes` (subset of sets) | — (selfhost has its own prelude subset, no lib sets) |
| Interpreter/native parity for examples | `examples/*` manual/native verification noted in docs; not all in scripts | — | — | examples verified manually with selfhost per `selfhost/README.md` |

### 1.1 Compile-fail cases (`tests/compile_fail/`)

All 44 pass:

| Case | Feature checked |
|---|---|
| `use_after_move_take` | take move invalidates source binding |
| `edit_immutable_var` | edit call needs mutable `var`/edit param |
| `edit_conflict_live_view` | edit conflicts with live stored view |
| `return_view_of_local` | view escape from local |
| `return_view_of_take_param` | view escape from `take` param |
| `closure_return_view_of_local` | closure return view escape from local (`do` body) |
| `closure_return_view_alias` | closure return view escape through captured alias/local |
| `closure_return_view_take_param` | closure return view escape from `take` param |
| `stored_view_field_local` | stored view field constructed from local |
| `stored_view_field_put_local` | `put!` stored view field from local |
| `stored_view_field_take_param` | stored view field from `take` param |
| `stored_view_choice_local` | choice case stored view field from local |
| `non_exhaustive_match` | match exhaustiveness |
| `type_mismatch` | operator operand types |
| `unknown_name` | name resolution |
| `task_non_transfer` | spawn moved capture requires `Transfer` |
| `task_non_share` | spawn view capture requires `Share` |
| `unsafe_requires_block` | unsafe cane requires unsafe context |
| `unsafe_builtin_requires_block` | unsafe builtin requires unsafe context |
| `release_copy_conflict` | `Release` and `Copy` mutually exclusive |
| `copy_noncopy_field` | `Copy` blueprint fields must all be `Copy` |
| `array_*` (6 cases) | array element/length/arity/set type and inference checks |
| `asm_*` (10 cases) | asm constraint/operand/clobber/unsafe gating checks |
| `simd_*` (7 cases) | SIMD family/lane/type/intrinsic checks |

### 1.2 Native fixtures (`tests/native/`, 24 files, 24 base checks + 2 `native_fail` files + 6 reruns)

`AllocatorNative`, `AnyGeneric`, `ArrayNative`, `AsmOperands`,
`AsyncCancelStress`, `AsyncIOCompletes`, `AutoJoin`, `ConcurrencyExtended`,
`ConcurrencyNet`, `CopyValue`, `DropRelease`, `GenericCollections`,
`GenericSmartPointers`, `HashCollections`, `Iterators`, `LeakFree`,
`ParallelIterators`, `ScopeExact`, `Simd`, `SmartPointersNative`,
`TextClosureLeak`, `UnsafeSurface`, `ViewClosureFields`, `WorkStealing`
(+worker/IO/stress reruns). `tests/native_fail/ArrayBoundsRead.crips` and
`ArrayBoundsWrite.crips` are checked in native and interpreter modes.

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

### 2.1 Intentional limits and remaining caveats

These features are now implemented in this worktree and are **not** open gaps:
`Array<T, N>` fixed-size arrays (length type argument, literals, `array-filled`,
`array-new`, bounds checks and cleanup), insertion-ordered **bucketed** `Map`/
`Set` (`HashMap`/`HashSet`/`OrderedMap`/`OrderedSet` aliases), explicit 128-bit
and 256-bit SIMD families/intrinsics, structured `asm` operands/matching
constraints/clobbers, and tightened async cancellation/helper ownership. Still
open/known caveats in this snapshot:

1. **Async helper-pool caveat:** async file/TCP/UDP/DNS jobs execute their
   blocking calls on the async helper pool; cancellation/deadline returns
   promptly without waiting for the underlying blocking helper, and scheduler
   workers are never blocked by those helpers. Synchronous blocking syscalls
   use the dedicated blocking pool.
2. **Matmul benchmark caveat:** the committed benchmark report shows `matmul`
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
`.crips-build/`, not committed; commands shown). Open findings remain known
defects/gaps until fixed; the closure/stored-view finding (item 13) is resolved
here with compile-fail and native/interpreter regression tests:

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

13. **Closure-returning-view and stored-view checker/lowering gap (resolved in
    this worktree).** The former reproducers — a closure declared
    `(cane () -> (view Text) (do (let t (text-concat "he" "llo")) t))` and a
    record with a stored `(view Text)` field constructed from a local — are now
    rejected by `crips check` with clear escape diagnostics. Lambda bodies,
    explicit returns, constructors/choices, `put!` field writes, lists, arrays,
    boxes and closure fields propagate view origins; valid views of `view`/`edit`
    parameters remain accepted and have native/interpreter parity coverage in
    `ViewClosureFields`. Regression tests:
    `tests/compile_fail/closure_return_view_*` and `stored_view_*`; see
    `docs/SAFETY.md` §6.2.

14. **Mutable closure captures differ between seed backends.** A closure
    `(put! x (+ x 1))` over an outer `var x` prints `1` in `--interp` (shared
    environment cell) and `0` in native (captured snapshot); borrow checking
    allows it. Selfhost implements refcounted/locked shared cells. Treat mutable
    captures in the seed implementation as unsupported until aligned.

15. **Integer arithmetic parity gaps.**
    - Interpreter binary `+ - * / %` uses `i128` then casts to `i64` without
      overflow checks: `(+ 9223372036854775807 1)` prints
      `-9223372036854775808` in `--interp`; native panics `integer overflow`.
    - Native inline `/` does not guard `INT_MIN / -1` (runtime has a checked
      helper, but codegen uses raw `/`): `(/ -9223372036854775808 -1)` produced
      garbage native output (C UB) while `--interp` wrapped; both violate the
      specified checked-division trap.
16. **Float division-by-zero parity.** `(/ 1.0 0.0)` prints `inf` native and
    panics `float division by zero` in the interpreter.
17. **`static` initialization/evaluation parity.** `(static cell (Cell Int)
    (cell-new 0))` followed by `cell-set!`/`cell-get` prints `0` native
    (native accessor re-evaluates the initializer on each use) and `5` in
    `--interp` (memoized first use). Native does not provide one-time
    initialized global storage.
18. **Native test script is not ASan-instrumented.** `tests/run_native_tests.sh`
    sets `ASAN_OPTIONS`, but `compiler/src/main.rs` does not pass
    `-fsanitize=address` to clang. Manual ASan+UBSan builds of `LeakFree`,
    `TextClosureLeak`, and `ScopeExact` passed cleanly, while the same manual
    build caught finding 12 above. `docs/CONFORMANCE.md` and `docs/SAFETY.md`
    were corrected to state this; adding optional sanitizer flags to the
    harness is a recommended next step.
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
