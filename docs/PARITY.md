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
  conformance: 47/47 files ok, 163 tests passed, 0 failed
  compile-fail: 41/41 cases passed
  TOTAL: 204 passed, 0 failed

bash tests/run_native_tests.sh
  native sanitizer: address,undefined
  native conformance: 30 passed, 0 failed  (24 fixture files + 3 native_fail
  files x native/interp = 6 reject checks; plus 6 output-checked reruns that
  are not counted in the pass total)

CRIPS_SANITIZE=thread bash tests/run_native_tests.sh
  native sanitizer: thread
  native conformance: 30 passed, 0 failed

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
| S-expressions, quote/quasiquote sugar | `Macros`, `ReaderTests` | — | `Macros` (hygiene/quasiquote/gensym/shadowing) | `macros_demo` |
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
| Checked bounds, panic/assert, integer arithmetic | `Builtins`, `ArrayTests`, `UnsafeSurface` (unchecked) | `array_*` type/length checks | `ArrayNative`, `native_fail/ArrayBoundsRead`, `ArrayBoundsWrite`; exact arithmetic edge gaps remain in §2.3 | — (selfhost has bad type/arith diagnostics, not runtime panics) |
| Loops (`while`/`loop`/`for`), break/continue/return, for over iterators | `Loops`, `Iterators` | — | `Iterators`, `WorkStealing` | `loops_demo`, `loop_fixed_point_demo`, `unreachable_early_demo`; bad break/unreachable cases |
| Macros/hygiene/fuel/quasiquote/gensym | `Macros` | — | `Macros` (hygiene/quasiquote/gensym/shadowing in native) | `macros_demo` (subset; no gensym/text helpers) |
| Unsafe blocks/canes, raw pointers, manual alloc, unchecked ops, asm, intrinsics | `Unsafe`, `UnsafeSurface` | `unsafe_requires_block`, `unsafe_builtin_requires_block`, `asm_*` (constraints/matching/operands/places) | `UnsafeSurface`, `AsmOperands` (in/out/in-out/clobbers/places) | — (selfhost accepts unsafe syntax without gating per README) |
| Fixed-size `Array<T,N>` literals/indexing/views/cleanup | `ArrayTests` | `array_invalid_arity`, `array_invalid_length`, `array_infer_length`, `array_element_type_mismatch`, `array_length_mismatch`, `array_set_type_mismatch` | `ArrayNative`; `native_fail/ArrayBoundsRead`, `ArrayBoundsWrite` | — |
| Structured tasks `spawn`/`await`, Transfer/Share capture checks | `Tasks` (eager) | `task_non_transfer`, `task_non_share` | `AutoJoin`, `WorkStealing`, `ParallelIterators`, `ConcurrencyNet` | `shared_tasks_demo`, `task_pool_demo`, `auto_join_demo` |
| Task runtime: stackful coroutines, work stealing, blocking pool, auto-join | — (eager only) | — | `WorkStealing` (`CRIPS_WORKERS=1/2`), `AutoJoin`, `ConcurrencyNet`, `TextClosureLeak`? (no tasks), `AsyncIOCompletes` | `task_pool_demo`, `auto_join_demo` (selfhost own runtime) |
| Async file/TCP/UDP/DNS jobs, cancellation/timeouts, release/slot reuse | `AsyncIOTests` (file emulation; UDP/DNS/TCP rejected) | — | `AsyncIOCompletes` (`CRIPS_WORKERS`, `CRIPS_IO_WORKERS`), `AsyncCancelStress` (timeout/cancel FIFO/no-writer stress), `ConcurrencyExtended` | — |
| Concurrency: mutex/rwlock/atomics/ordering, condvar/barrier, channels, cancel token, TCP | `ConcurrencyInterp`, `ConcurrencyExtended` (emulated) | — | `ConcurrencyNet`, `ConcurrencyExtended` | — |
| Compiler-native smart pointers `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` | `SmartPointersTests` (lib wrappers) + `SmartPointerBuiltins` (compiler-native builtins: counts, weak expiry, clone independence, RefCell, Arena) | `smart_pointer_type_mismatch`, `smart_pointer_cell_type`, `smart_pointer_arena_type`, `smart_pointer_refcell_on_cell` | `GenericSmartPointers` (expanded compiler-native counts/weak/clone/arc), `SmartPointersNative` (lib wrappers); `native_fail/RefCellBorrowConflict` | — |
| Compiler-native `Map`/`Set`/`Deque` (bucketed + insertion-order) | `GenericCollections`, `HashCollections` (structural keys, collisions, order) | — | `GenericCollections`, `HashCollections` | — |
| `List`/`Box`/`Bytes`/`Text` operations and cleanup | `Builtins`, `DropCopy`, `StringsAllocator` | — | `LeakFree`, `TextClosureLeak`, `ScopeExact`, `Simd` | `closure_list_ops_demo` (List), `copy_ownership_demo` |
| SIMD 128-bit and 256-bit families/intrinsics | `SimdTests` (both widths) | `simd_*` (lanes/family/type/int ops) | `Simd` (128-bit and 256-bit families) | — |
| `lib/` standard library sets | `Stdlib`, `StdlibExtra`, `StdlibIter`, `StdlibJsonParse`, `StdlibUnicode`, `StdlibIo`, `StdlibNet`, `StdlibSql`, `StdlibCollectionsExtra`, `StdlibBitset`, `StdlibEncoding`, `StdlibGraph`, `StdlibHash`, `StdlibMatrix`, `StdlibQueue`, `ReaderTests`, `ConcurrencyInterp`, `ConcurrencyExtended`, `SmartPointersTests`, `AllocatorTests`, `AsyncIOTests`, `StringsAllocator`, `ParallelTests` | — | `AllocatorNative`, `SmartPointersNative`, `ConcurrencyNet`, `ConcurrencyExtended`, `ParallelIterators`, `AsyncIOCompletes` (subset of sets) | — (selfhost has its own prelude subset, no lib sets) |
| Interpreter/native parity for examples | `examples/*` manual/native verification noted in docs; not all in scripts | — | — | examples verified manually with selfhost per `selfhost/README.md` |

### 1.1 Compile-fail cases (`tests/compile_fail/`)

All 41 pass:

| Group / cases | Feature checked |
|---|---|
| `use_after_move_take`, `edit_immutable_var`, `edit_conflict_live_view`, `return_view_of_local`, `return_view_of_take_param` | Core move/edit/view-escape rules |
| `non_exhaustive_match`, `type_mismatch`, `unknown_name` | Match/type/name diagnostics |
| `task_non_transfer`, `task_non_share` | Spawn capture `Transfer`/`Share` |
| `unsafe_requires_block`, `unsafe_builtin_requires_block` | Unsafe context gating |
| `release_copy_conflict`, `copy_noncopy_field` | `Copy`/`Release` marker validation |
| `array_invalid_arity`, `array_invalid_length`, `array_infer_length`, `array_element_type_mismatch`, `array_length_mismatch`, `array_set_type_mismatch` | Fixed-size `Array<T,N>` type/length checks |
| `asm_bad_constraint`, `asm_bad_matching`, `asm_duplicate_output`, `asm_input_prefix`, `asm_non_scalar_operand`, `asm_output_immutable`, `asm_output_not_place`, `asm_requires_block`, `asm_unknown_clause`, `asm_unknown_operand` | Structured `asm` operand/clobber/place validation |
| `simd_constructor_lane_type`, `simd_family_mismatch`, `simd_fma_int`, `simd_lane_out_of_bounds`, `simd_lane_type`, `simd_sqrt_int`, `simd_wrong_lane_count` | SIMD family/lane/type checks |
| `smart_pointer_type_mismatch`, `smart_pointer_cell_type`, `smart_pointer_arena_type`, `smart_pointer_refcell_on_cell` | Compiler-native smart pointer builtin type checks |

### 1.2 Native fixtures (`tests/native/`, 24 files, 24 base checks + 6 output-checked reruns)

`AllocatorNative`, `AnyGeneric`, `ArrayNative`, `AsmOperands`,
`AsyncCancelStress`, `AsyncIOCompletes` (+worker/IO variants), `AutoJoin`,
`ConcurrencyExtended`, `ConcurrencyNet`, `CopyValue`, `DropRelease`,
`GenericCollections`, `GenericSmartPointers`, `HashCollections`, `Iterators`,
`LeakFree`, `Macros`, `ParallelIterators`, `ScopeExact`, `Simd`,
`SmartPointersNative`, `TextClosureLeak`, `UnsafeSurface`, `WorkStealing`
(+worker variants). `tests/native_fail/` adds `ArrayBoundsRead`,
`ArrayBoundsWrite`, and `RefCellBorrowConflict`, each checked in native and
interpreter rejection modes (6 checks); `run_native_tests.sh` reports
`30 passed, 0 failed` with ASan+UBSan default and TSan mode.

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

### 2.1 Feature notes and kept-open caveats

These features exist in this snapshot (do not regress them); remaining
limitations are called out:

1. **Fixed-size `Array<T, N>` is implemented.** `N` is a non-negative literal
   length; `(array ...)`, `array-new`, `array-filled`, `at`/`array-at`,
   `set-at!`/`array-set-at!`, `len`, equality/clone, iteration, view/edit
   params, bounds panics, and element cleanup are covered by `ArrayTests`,
   `ArrayNative`, the six `array_*` compile-fail cases, and
   `native_fail/ArrayBounds{Read,Write}`. Arrays remain fixed-size (no resize).
2. **`Map`/`Set` are bucketed hash tables with deterministic insertion-order
   traversal.** Structural `eq`/`hash` helpers cover scalar, text, bytes,
   choices, records, lists, ranges, floats, and SIMD keys; bucket chains grow at
   a load factor and maintain linked insertion order for `*-at`/removal/clear.
   `HashMap`/`HashSet`/`OrderedMap`/`OrderedSet` remain aliases of the same
   semantics; `HashCollections` and `GenericCollections` cover both surfaces.
3. **SIMD breadth now includes 128-bit and 256-bit families.**
   `F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` and
   `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32` plus listed intrinsics are covered
   by `SimdTests`/`Simd` and `simd_*` compile-fail cases; exotic
   target-specific intrinsics remain unexposed.
4. **`asm` supports structured operands/clobbers.** Literal templates may
   reference `%N`, with `(out "=r" place)`, `(in "r" value)`,
   `(in-out "+r" place)`, and `(clobber "cc")` clauses validated by the checker;
   `AsmOperands` and `asm_*` compile-fail cases cover native codegen, mutable
   field places, clobbers, and rejection paths. The interpreter models a scalar
   subset of instructions/constraints and rejects unsupported forms as
   native-only; constraints/clobbers remain caller obligations.
5. **Async cancellation is tightened and still library-level.** Async
   file/TCP/UDP operations use nonblocking cancellation/deadline-aware wait
   slices; DNS/hostname resolution uses an owned refcounted resolver pool so
   cancelled/timed-out helpers return without waiting for `getaddrinfo` and
   resolver requests are joined at shutdown. `AsyncCancelStress` exercises
   timeout/cancel loops, FIFO no-writer paths, DNS stress, and slot reuse.
   Language-level task cancellation propagation is still not implemented;
   interpreter async UDP/DNS/TCP stay native-only.
6. **Matmul benchmark caveat:** the committed benchmark report shows `matmul`
   ~2% behind Rust (faster than Blood); the geomean speed/size gates are
   documented in `benchmarks/REPORT.md` and are not re-run or claimed solved
   by this workstream.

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
`.crips-build/`, not committed; commands shown). Items 12-17, 20, and 22 remain
open defects/gaps; items 18, 19, and 21 were coverage gaps closed and verified
in this snapshot:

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
    `crips check`: `ok`; `crips run --sanitize` (default harness path):
    `heap-use-after-free` in `crips_tmp_detach`. Interpreter runs (Rust memory
    safe) but repeats the move/drop. Selfhost implements repeated-iteration loop move analysis and has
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
18. **Resolved coverage gap: native harness sanitizer instrumentation.**
    `compiler/src/main.rs` now accepts `--sanitize[=address|undefined|thread|
    none|...]` and `CRIPS_SANITIZE`, emitting `-fsanitize=...` plus
    `-fno-sanitize-recover=all -fno-omit-frame-pointer -g` through the normal
    `clang -flto -fuse-ld=lld` link path (keeping `-pthread`). The default
    `tests/run_native_tests.sh` runs with ASan+UBSan and sets ASan/UBSan
    abort/leak options; `CRIPS_SANITIZE=thread` runs TSan over the same suites
    (`30 passed, 0 failed` in both modes). TSan caught and the runtime fixed a
    blocking-pool job teardown race plus cross-worker task-core bookkeeping
    races (task state/count fields are now C11 atomics; see `docs/SAFETY.md`
    §3.4); the known
    loop-move UAF (finding 12) and `INT_MIN / -1` UBSan division-overflow probe
    are reproducible through `crips run --sanitize`. ASan warns about
    `makecontext/swapcontext` and TSan lacks fiber-switch annotations, so
    coroutine-stack races remain empirical.
19. **Resolved coverage gap: compiler-native smart pointer interpreter tests.**
    Added `tests/conformance/SmartPointerBuiltins.crips` (Rc/Arc/weak
    upgrade/downgrade/counts, Cell/RefCell/Arena, clone independence, expired
    weaks) and expanded `tests/native/GenericSmartPointers.crips` to mirror the
    same checks. This uncovered and fixed an interpreter `deep_clone` parity
    bug: cloning a compiler-native `Cell`/`RefCell`/`Arena` (and `Deque`)
    aliased the interior instead of making an independent copy; it now mirrors
    native clone semantics. It also uncovered and fixed native `arena-set!`
    codegen returning a void statement-expression when used as a value instead
    of the Bool the checker types; `GenericSmartPointers` now prints its
    true/false results. Added `smart_pointer_*` compile-fail checks and
    `native_fail/RefCellBorrowConflict` panic parity.
20. **`Error-From` is a checker hook only.** The checker allows `?` conversion
    when a contract named `Error-From` exists, but no standard `Error-From`
    contract/conversion call is implemented; backends only convert `Text` →
    `Problem`. Do not rely on custom `Error-From`.
21. **Resolved coverage gap: automated native macro fixture.** Added
    `tests/native/Macros.crips` + `.expected` covering expansion, template
    binder hygiene vs same-named user bindings, quasiquote splicing, `gensym`,
    and shadowing in native builds (matching interpreter `Macros.crips`).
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
bash tests/run_native_tests.sh                         # default ASan+UBSan
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh   # TSan mode
CRIPS_SANITIZE=none bash tests/run_native_tests.sh     # uninstrumented opt-out
bash selfhost/build.sh
bash selfhost/tests/run.sh
```

Targeted sanitizer recipe (uses the compiler flag path instead of manually
recompiling generated C; artifacts stay under ignored `.crips-build/`):

```sh
./compiler/target/release/crips build --sanitize tests/native/LeakFree.crips -o .crips-build/asan/LeakFree_asan
ASAN_OPTIONS=detect_leaks=1:abort_on_error=1 UBSAN_OPTIONS=halt_on_error=1:abort_on_error=1 .crips-build/asan/LeakFree_asan

# Or via environment:
CRIPS_SANITIZE=address,undefined ./compiler/target/release/crips run tests/native/LeakFree.crips
# TSan / invalid-spec checks:
./compiler/target/release/crips build --sanitize=thread tests/native/ConcurrencyNet.crips -o .crips-build/tsan/ConcurrencyNet
./compiler/target/release/crips build --sanitize=bogus tests/native/LeakFree.crips -o .crips-build/bad
```

For fresh benchmark numbers run `node benchmarks/measure_crips.mjs --runs 7`
(see `benchmarks/REPORT.md` for the committed snapshot, including the `matmul`
caveat); this documentation task did not rerun the benchmark suite.
