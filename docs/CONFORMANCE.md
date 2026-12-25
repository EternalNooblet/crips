# crips Conformance Tests

The conformance suite lives under `tests/`:

- `tests/conformance/*.crips` — positive `(test "name" body...)` forms run by
  `crips test` (interpreter).
- `tests/compile_fail/<case>/input.crips` + `expected.txt` — negative checks
  run by `crips check`; the check must fail and stderr must contain the first
  line of `expected.txt`.
- `tests/conformance/Helper.crips` and `tests/conformance/RegionHelper.crips` —
  helper sets imported by other conformance files (no tests of their own).
- `tests/native/*.crips` + `.expected` — native semantic fixtures run by
  `tests/run_native_tests.sh` (ASan+UBSan by default).
- `tests/native_fail/*.crips` + `.expected` — runtime/rejection fixtures run in
  both native and interpreter modes.

See `docs/SPEC.md` for language semantics, `docs/SAFETY.md` for the safety
argument, and `docs/PARITY.md` for the feature-to-test coverage matrix and
remaining-gap audit.

## Running

From the repository root:

```sh
./tests/run_tests.sh
bash tests/run_native_tests.sh                          # default ASan+UBSan
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh     # TSan mode
```

The test scripts pick `compiler/target/debug/crips` (or release if debug is
missing; override with `CRIPS_BIN=/path/to/crips`). If no binary exists the
suite builds the debug compiler with `cargo build`. `run_tests.sh` prints
per-area results and a `TOTAL` line, exiting non-zero if any conformance test
fails or any compile-fail expectation is not met. `run_native_tests.sh` defaults
`CRIPS_SANITIZE=address,undefined`; pass `CRIPS_SANITIZE=none` for an
uninstrumented local run, or `CRIPS_SANITIZE=thread` for TSan.

Current result (verified 2026-12-24, release seed compiler):

```
conformance: 51/51 files ok, 185 tests passed, 0 failed
compile-fail: 54/54 cases passed
TOTAL: 239 passed, 0 failed
```

Additional checks:

- `./tests/run_native_tests.sh` — `native sanitizer: address,undefined`;
  `native conformance: 53 passed, 0 failed`. That total is `29` native fixture
  files plus `12` `native_fail` cases run in both native and interpreter modes
  (`24` checks) = `53`. Six extra output-checked reruns are checked by the
  failure counter but not added to the pass total: `WorkStealing.crips` with
  `CRIPS_WORKERS=1/2`, `AsyncIOCompletes.crips` with `CRIPS_WORKERS=1/2` and
  with `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2`, and `AsyncCancelStress.crips` with
  `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1`.
- `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` —
  `native sanitizer: thread`; `native conformance: 53 passed, 0 failed`.
- `bash selfhost/build.sh` — fixed point (`build/cripsc2.c` = `build/cripsc3.c`
  byte-identical, ~30 s bench).
- `bash selfhost/tests/run.sh` — `23 run, 48 rejected, 0 failed`.

**Sanitizer note:** `compiler/src/main.rs` supports native `--sanitize`
(equivalent to `--sanitize=address,undefined`) and `--sanitize=SPEC`, plus the
`CRIPS_SANITIZE` environment variable (a CLI flag overrides the environment).
SPEC accepts comma-separated `address`/`asan`, `undefined`/`ubsan`,
`thread`/`tsan`, `leak`, or `off`/`none`/`0`, plus aliases such as `on`, `1`,
`asan`, `ubsan`, `tsan`; `thread` cannot be combined with `address`/`leak`.
Sanitized builds retain symbols/unwind info and add `-fno-omit-frame-pointer -g`;
when `undefined` is included, recovery is disabled (`-fno-sanitize-recover=all`).
`tests/run_native_tests.sh` defaults to ASan+UBSan (`ASAN_OPTIONS=detect_leaks=1:
abort_on_error=1`, `UBSAN_OPTIONS=halt_on_error=1:abort_on_error=1:
print_stacktrace=1`) and passes under both native and interpreter modes. The
cleanup fixtures are sanitizer-clean under the default run, and the TSan mode
runs the concurrency/worker/async cases cleanly. Evidence is empirical, not a
mechanized soundness proof.

## Positive coverage

| File | Tests | Coverage |
|---|---:|---|
| `AllocatorTests.crips` | 1 | `Allocator` contract with `BumpArena` implementation over arena primitives |
| `AnyGeneric.crips` | 3 | Dynamic dispatch of concrete + generic impls, edit-through-`any` writeback/frozen copy, first-class generic canes |
| `ArithmeticStatic.crips` | 3 | Checked arithmetic across integer widths, signed `MIN/-1` division/modulo behavior, IEEE-754 float division, lazy once-initialized `static`/`const` and shared handle identity |
| `ArrayTests.crips` | 7 | Fixed-size generic `Array<T,N>` literals/constructors (`array-new`/`array-filled`), length/indexing, view/edit params, `for`, clone/equality/nesting, text elements, unchecked ops, element cleanup/`Release` |
| `AsyncIOTests.crips` | 7 | `Async` file job starts/results, polling/await/error accessors, invalid handles, cancellation/timeouts, release/stale-handle and slot reuse (file emulation; UDP/DNS/TCP native-only) |
| `Basics.crips` | 6 | Records, field get/put, choices, exhaustive match, literal/or/guard/bool patterns, `take` param |
| `Builtins.crips` | 5 | Lists, `clone`/mutation, text helpers, formatting, `parse-int`/`parse-float`, bytes, numeric/bitwise ops |
| `Closures.crips` | 4 | Anonymous canes, named canes as values, higher-order canes, closures capturing outer bindings |
| `ConcurrencyExtended.crips` | 1 | Ordered atomics, condvars, barriers (`Concurrency` wrappers) |
| `ConcurrencyInterp.crips` | 4 | `Concurrency` mutex/rwlock/atomics/cancellation/channels in interpreter |
| `Contracts.crips` | 4 | Contracts, implementations, default method inheritance, overrides, generic cane `where` bounds |
| `DropCopy.crips` | 8 | `Release` order/fields/choices/`put!`/moves, `Copy` blueprint use-after-take, `Copy` view params, mutable-capture release cleanup |
| `GenericCollections.crips` | 3 | Compiler-native `Map`, `Set`, `Deque` operations |
| `Generics.crips` | 4 | Generic `Pair`, generic choice `Either`, generic canes, `Maybe`, inference/specialization |
| `HashCollections.crips` | 6 | Bucketed insertion-ordered `Map`/`Set` updates/removals/clear, aliases, structural/mixed key types, large keyspaces/resizing, clone/drop |
| `Helper.crips` | 0 | Imported helper set (exports cane, blueprint, const) |
| `Iterators.crips` | 3 | `Iterator` contract with `for` over custom iterators, break/continue, owned text yields |
| `LoopMoves.crips` | 11 | Repeated-iteration loop-move fixed point: reinit after move/before take, branch/match/continue/break/for/nested/condition paths, Copy values, diverging arms |
| `Loops.crips` | 5 | `while`, `continue`, `break`, value-returning `loop`, `for` over ranges/lists, pattern destructuring |
| `Macros.crips` | 5 | Basic expansion, template-internal binders, hygiene vs user variable of same name, quasiquote splicing, `gensym` |
| `Modules.crips` | 2 | Selective imports (cane, const, blueprint), set alias namespace, consts, `Helper` exports |
| `MutableClosures.crips` | 4 | Shared mutable `var` captures across outer scope/all closures, returned/nested closures, mutable fields/text, edit-helper calls, whole-variable `put!` |
| `Outcome.crips` | 6 | `Ok`/`Err`, `?` unwrap/propagation, `Text` -> `Problem` conversion, `with-context`, default error param |
| `ParallelTests.crips` | 1 | Task-parallel list reductions/maps/counts (`lib/Parallel.crips`) |
| `ReaderTests.crips` | 3 | In-language reader: `tokenize`, `parse-all`, `render` (`lib/Reader.crips`) |
| `RegionHelper.crips` | 0 | Imported helper set for cross-set view-return schemes |
| `RegionInference.crips` | 1 | Cross-set region schemes track contributing inputs |
| `SimdTests.crips` | 4 | SIMD constructors, arithmetic, lanes, reductions, fma/dot, 128-bit and 256-bit F32/F64/I32/I64/U8 families |
| `SmartPointerBuiltins.crips` | 4 | Compiler-native `Cell`/`RefCell`/`Rc`/`Arc`/`Weak`/`Arena` builtins, independent clone semantics, weak upgrade/liveness, borrow flags, `arena-set!` Bool return |
| `SmartPointersTests.crips` | 5 | `SmartPointers` library wrapper Cell/RefCell/Rc/Arc/Weak/Arena handles, weak upgrade/liveness, borrow/use-after-drop behavior |
| `StdlibBitset.crips` | 2 | `Bitset` bit operations over list words |
| `StdlibCollectionsExtra.crips` | 3 | `CollectionsExtra` sort/dedup/set/map/deque helpers |
| `Stdlib.crips` | 3 | `lib/Math.crips`, `lib/TextUtil.crips`, `lib/Json.crips` via `use` |
| `StdlibEncoding.crips` | 3 | `Encoding` base64/hex/URL percent encode/decode |
| `StdlibExtra.crips` | 6 | `Result`, `Csv`, `Path`, `Collections`, `Random`, `Http` sets |
| `StdlibGraph.crips` | 4 | `Graph` adjacency graph/BFS/DFS/topology helpers |
| `StdlibHash.crips` | 2 | `Hash` FNV/checksum hash-map helpers |
| `StdlibIo.crips` | 4 | `Io` line/file/Outcome helpers |
| `StdlibIter.crips` | 3 | `Iter` map/filter/fold/sum/zip/find/any/all/take/drop/flat-map |
| `StdlibJsonParse.crips` | 4 | `JsonParse` recursive parser/serializer/error handling |
| `StdlibMatrix.crips` | 4 | `Matrix` add/multiply/transpose/determinant helpers |
| `StdlibNet.crips` | 4 | `Net` URL/query/header helpers |
| `StdlibQueue.crips` | 3 | `Queue` FIFO/deque/stack helpers |
| `StdlibSql.crips` | 2 | `Sql` escaping/query builders |
| `StdlibUnicode.crips` | 3 | `Unicode` UTF-8/char helpers |
| `StringsAllocator.crips` | 2 | `Strings` helpers/builder, allocator-aware `BumpList` |
| `Tasks.crips` | 4 | `spawn` closure/named cane, `await`, transferable captures, multiple tasks (interpreter executes eagerly) |
| `TypedBindings.crips` | 2 | Typed `let`/`var` bindings, `text-concat-many`, `system`, `read-text!`/`write-text!` |
| `Unsafe.crips` | 1 | `unsafe` block and unsafe computation |
| `UnsafeSurface.crips` | 3 | Raw pointers/manual allocation, pointer address/arithmetic, unchecked ops, structured `asm` operand constraints/clobbers, intrinsics |
| `ViewClosureFields.crips` | 3 | Valid view-returning canes, stored view fields and field writes, closure view parameters/captures/fields, view lists |

Total: 51 conformance files (49 test-bearing + 2 helpers), 185 tests, plus 54
compile-fail cases (239 checks total). Examples are verified natively and via
interpreter where useful:

```sh
compiler/target/release/crips run examples/word_count.crips
compiler/target/release/crips run examples/macros.crips
compiler/target/release/crips run examples/stacks.crips
compiler/target/release/crips run --interp examples/shapes.crips
compiler/target/release/crips run --interp examples/stdlib_demo.crips
compiler/target/release/crips run --interp examples/tasks.crips
```

## Compile-fail coverage

| Case | Expected diagnostic substring |
|---|---|
| `array_element_type_mismatch` | array elements must have the same type |
| `array_infer_length` | cannot infer array length |
| `array_invalid_arity` | Array expects 2 type argument(s), got 1 |
| `array_invalid_length` | Array length must be a non-negative integer literal |
| `array_length_mismatch` | declared as (Array Int 4) but value has type (Array Int 3) |
| `array_set_type_mismatch` | set-at! value does not match array element type |
| `asm_bad_constraint` | asm out constraint 'r' must start with '=' |
| `asm_bad_matching` | asm input matching constraint '0' must refer to an output operand |
| `asm_duplicate_output` | asm output place 'x' appears more than once |
| `asm_input_prefix` | asm input constraint must not start with '+' |
| `asm_non_scalar_operand` | asm operands must have a scalar type, found Text |
| `asm_output_immutable` | asm output operand 'x' is not mutable |
| `asm_output_not_place` | asm output operand must be a mutable variable or field place |
| `asm_requires_block` | requires an unsafe block |
| `asm_unknown_clause` | unknown asm clause 'read'; expected in, out, in-out, or clobber |
| `asm_unknown_operand` | asm template references operand %2 but only 2 operand(s) are declared |
| `closure_return_view_alias` | cannot return a view of local `p` from a closure |
| `closure_return_view_of_local` | cannot return a view of local `t` from a closure |
| `closure_return_view_take_param` | closure cannot return a view of take parameter `t` |
| `copy_noncopy_field` | Copy blueprint 'Boxed' has a non-Copy field |
| `edit_conflict_live_view` | cannot be edited while `v` is still using a view of it |
| `edit_immutable_var` | is not mutable |
| `loop_move_break` | `t` was moved into `consume` and cannot be read here |
| `loop_move_condition` | `t` was moved into `consume-bool` and cannot be read here |
| `loop_move_continue` | `t` was moved into `consume` and cannot be read here |
| `loop_move_let` | `t` was moved and cannot be used again here |
| `loop_move_no_reinit` | `t` was moved into `consume` and cannot be read here |
| `non_exhaustive_match` | non-exhaustive match on Color |
| `release_copy_conflict` | type 'R' implements Release and cannot also be Copy |
| `return_view_of_local` | destroyed when this cane returns |
| `return_view_of_take_param` | was taken by value and is destroyed when this cane returns |
| `simd_constructor_lane_type` | F32x8 lane 8 expects F32, found Int |
| `simd_family_mismatch` | simd-add arguments must have the same SIMD vector type |
| `simd_fma_int` | simd-fma requires a floating-point SIMD vector |
| `simd_lane_out_of_bounds` | simd-lane index 8 out of bounds for F32x8 (8 lanes) |
| `simd_lane_type` | simd-set-lane value for F32x8 expects F32, found Int |
| `simd_sqrt_int` | simd-sqrt requires a floating-point SIMD vector |
| `simd_wrong_lane_count` | F32x8 expects 8 argument(s) |
| `smart_pointer_arena_type` | arena-push! value does not match arena element type |
| `smart_pointer_cell_type` | cell-set! value does not match element type |
| `smart_pointer_refcell_on_cell` | refcell-borrow-read! expects a RefCell |
| `smart_pointer_type_mismatch` | rc-get expects a Rc |
| `stored_view_choice_local` | cannot store a view of local `t` in field `val` |
| `stored_view_field_local` | cannot store a view of local `t` in field `val` |
| `stored_view_field_put_local` | cannot store a view of local `t` in field `val` |
| `stored_view_field_take_param` | stored view in field `val` cannot point into take parameter `p` |
| `task_mut_non_transfer` | cannot be moved into a spawned task because its type is not Transfer |
| `task_non_share` | is not Share and cannot be viewed from a spawned task |
| `task_non_transfer` | cannot be moved into a spawned task because its type is not Transfer |
| `type_mismatch` | operands have different types: Int and Text |
| `unknown_name` | unknown name 'missing' |
| `unsafe_builtin_requires_block` | requires an unsafe block |
| `unsafe_requires_block` | requires an unsafe block |
| `use_after_move_take` | was moved into `consume` and cannot be read here |

## Native semantic fixtures (`tests/run_native_tests.sh`)

| File | Coverage |
|---|---|
| `tests/native/AllocatorNative.crips` | `Allocator` contract and `BumpArena` arena primitives in native builds |
| `tests/native/AnyGeneric.crips` | Generic + concrete dynamic dispatch, edit-through-`any` writeback, immutable copy, first-class generic canes |
| `tests/native/ArithmeticStatic.crips` | Checked arithmetic across signed/unsigned widths, all-width `MIN/-1` division/modulo behavior, IEEE float division, lazy once-initialized `static`/`const` and shared handle identity |
| `tests/native/ArrayNative.crips` | Fixed-size generic `Array<T,N>` constructors, view/edit/for, clone/equality, text, cleanup/`Release`, formatting |
| `tests/native/AsmOperands.crips` | Structured inline asm `out`/`in`/`in-out`/`clobber` operand constraints on locals and record fields |
| `tests/native/AsyncCancelStress.crips` | Timeout/cancel stress on FIFO file reads/writes, no-peer FIFO unwinding, DNS cancellation/timeout stress, helper slot/table cleanup (`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1` rerun) |
| `tests/native/AsyncIOCompletes.crips` | Async text file read/write jobs, missing-file errors, concurrent file tasks, loopback async TCP echo, UDP loopback send/recv, DNS localhost/timeout, start/await timeout, cancellation, 1000-cycle job release/slot-reuse stress, concurrent file/TCP jobs with dynamic I/O pool growth, `CRIPS_WORKERS=1` helping; reruns with workers=1/2 and `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2` |
| `tests/native/AutoJoin.crips` | Structured task scope auto-joins un-awaited tasks; `await` still returns result |
| `tests/native/ConcurrencyExtended.crips` | Ordered atomics/fence, condvar timeout/notify, barrier with spawned task, async job release/table stats |
| `tests/native/ConcurrencyNet.crips` | Mutex primitives, concurrent atomic increments, int/text channels, cancellation token, loopback TCP echo |
| `tests/native/CopyValue.crips` | `Copy` blueprint value semantics across `take` and default view params |
| `tests/native/DropRelease.crips` | `Release` order across scopes, fields, choices, `take`, returns, `put!` |
| `tests/native/GenericCollections.crips` | Native `Map`/`Set`/`Deque` operations including text elements |
| `tests/native/GenericSmartPointers.crips` | Compiler-native `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` builtins including independent/shared clone semantics, weak counts/upgrade, arena-set bounds |
| `tests/native/HashCollections.crips` | Native bucketed insertion-ordered `Map`/`Set`, structural/mixed keys, resizing/large keyspaces, clone/drop cleanup |
| `tests/native/Iterators.crips` | Native `for` over custom `Iterator` with break/continue |
| `tests/native/LeakFree.crips` | List/List-of-List/Bytes/Box/record fields/Release cleanup (default ASan+UBSan clean) |
| `tests/native/LoopMovesNative.crips` | Accepted loop reinitialization paths, `Release`/copy/text cleanup, nested/break/continue loop-move fixed point |
| `tests/native/Macros.crips` | Native macro expansion, binder hygiene, quasiquote splicing, `gensym`, shadowing |
| `tests/native/MutableClosureLeak.crips` | Shared mutable capture cleanup: returned closure `Release` timing, loop-local captured cells, mutable Text accumulation/growth (default ASan+UBSan clean) |
| `tests/native/MutableClosures.crips` | Shared mutable outer `var` mutation/readback, multiple closures, returned counters/accumulators, nested captures, record-field edits, edit-helper calls, spawn shared cell, loop-local captures (default ASan+UBSan clean) |
| `tests/native/ParallelIterators.crips` | Native `Parallel` map/sum/count over lists |
| `tests/native/ScopeExact.crips` | Scope-exact `Release` and `Text`/closure cleanup output (default ASan+UBSan clean) |
| `tests/native/Simd.crips` | Native 128-bit and 256-bit SIMD families/constructors/arithmetic/lanes/reductions/fma/dot |
| `tests/native/SmartPointersNative.crips` | `SmartPointers` wrapper Cell/RefCell/Rc/Weak/Arena native primitives and parity |
| `tests/native/TextClosureLeak.crips` | Text allocation cleanup, closures capturing Text/List, nested format/concat, source guard preservation (default ASan+UBSan clean) |
| `tests/native/UnsafeSurface.crips` | Raw pointers, manual allocation, unchecked casts/indexing, `asm "nop"`, popcount/byte-swap |
| `tests/native/ViewClosureFields.crips` | Native valid view-returning canes, stored view fields and writes, closure view parameters/captures/fields, view lists |
| `tests/native/WorkStealing.crips` | Nested stackful work-stealing spawn/await/join with worker help (rerun with `CRIPS_WORKERS=1` and `2`) |

### `native_fail` cases (run in both native and interpreter modes)

| File | Expected diagnostic | Coverage |
|---|---|---|
| `ArithmeticAddOverflow.crips` | integer overflow | checked `+` overflow |
| `ArithmeticDivZero.crips` | integer division by zero | checked `/` zero |
| `ArithmeticIntMinDivNeg1.crips` | integer overflow | signed 64-bit `MIN / -1` |
| `ArithmeticIntMinDivNeg1Narrow.crips` | integer overflow | signed 8-bit `MIN / -1` |
| `ArithmeticModZero.crips` | integer modulo by zero | checked `%` zero |
| `ArithmeticMulOverflow.crips` | integer overflow | checked unsigned `*` overflow |
| `ArithmeticSubOverflow.crips` | integer overflow | checked `-` overflow |
| `ArithmeticUnaryOverflow.crips` | integer overflow | checked unary minus overflow |
| `ArrayBoundsRead.crips` | array index out of bounds | checked array read bounds |
| `ArrayBoundsWrite.crips` | array index out of bounds | checked array write bounds |
| `LoopMoveRejected.crips` | `t` was moved into `consume` and cannot be read here | loop-carried move rejection in both modes |
| `RefCellBorrowConflict.crips` | RefCell already borrowed | RefCell borrow conflict panic |

`tests/run_native_tests.sh` reports `native sanitizer: address,undefined` and
`53 passed, 0 failed` for the 29 fixture files plus the 12 `native_fail` cases
in both modes (24 checks), with output-checked reruns of
`WorkStealing.crips` (workers=1/2), `AsyncIOCompletes.crips` (workers=1/2, and
workers=1 with `CRIPS_IO_WORKERS=2`), and `AsyncCancelStress.crips` (workers=1,
I/O workers=1, DNS workers=1) checked separately. The TSan mode
(`CRIPS_SANITIZE=thread`) reports `native sanitizer: thread` and
`53 passed, 0 failed`.

## Known gaps / native caveats

- Dynamic dispatch (`(any Contract)`) and `spawn`/`await` work in native code
  for concrete and generic implementations. Edit-through-`any` writes back to
  direct mutable places; escaped handles clear their writeback origin and use
  copy semantics. Immutable origins receive a defensive copy.
- Structured task scopes auto-join un-awaited tasks at scope exit via cleanup;
  task handles share a runtime core so copies/await/auto-join observe one task.
  The interpreter executes tasks eagerly. Captured mutable `var`s use shared
  refcounted recursive-mutex cells in native code and shared-cell cleanup tokens
  in the interpreter; immutable `let` captures remain value clones in native.
  Capture discovery includes `put!`-only targets, and whole-binding `put!`
  re-arms cleanup guards.
- Deterministic `Release` lowering and List/Bytes/Box/Text/Array cleanup are
  emitted by the native backend and mirrored by the interpreter for observable
  `Release` effects. Owned `Text` values and temporary allocations are released
  at scope exit through territorial temp frames; closure environments and
  shared capture cells are reference counted. Loop-carried moves use a
  repeated-iteration fixed point, and closure-returned/stored views are
  validated with escape diagnostics and lowered/run consistently for valid
  patterns.
- `lib/Concurrency.crips` wraps runtime mutex/rwlock/atomic/cancellation/channel/
  TCP plus condition variables, barriers, and explicit atomic memory orderings;
  `lib/SmartPointers.crips` wraps Cell/RefCell/Rc/Arc/Arena runtime primitives;
  compiler-native generic `Array`/`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/
  `Map`/`Set`/`Deque` and 128/256-bit SIMD types are available directly;
  `lib/Allocator.crips` adds the `Allocator` contract, `BumpArena`, and
  allocator-aware `BumpList`; `lib/Async.crips` adds async file/TCP/UDP/DNS
  handles, slot-table statistics, and shrinking slot tables; `lib/Strings.crips`
  adds text builders/helpers and `lib/Parallel.crips` adds parallel list
  reductions.
- `Map`/`Set` are insertion-ordered bucketed hash tables with structural
  hash/equality; `Array<T,N>` is fixed-size generic with compile-time literal
  length; inline `asm` supports `out`/`in`/`in-out`/`clobber` clauses with
  `%N`/`%%` templates and constraint validation, and native extended-asm
  emission (the interpreter emulates common integer instructions and rejects
  other templates as native-only). Tasks run as stackful user-level coroutines
  on a work-stealing worker pool: `await` and async I/O waits suspend the
  coroutine rather than blocking the worker; synchronous blocking file/TCP calls
  run on a dedicated blocking pool. Async file/TCP/UDP helpers use
  cancellation-aware cooperative waits and unwind/release pool slots on
  cancel/deadline; DNS/hostname lookups use an owned joined resolver pool
  (`CRIPS_DNS_WORKERS` default 4, max 16) with abandoned requests reaped and
  workers joined at shutdown (no detached helpers). An OS `getaddrinfo` already
  in progress remains uninterruptible. The interpreter emulates async file jobs
  with deterministic cancellation/timeout/release behavior and rejects async
  UDP/DNS/TCP as native-only.
- `Copy` blueprints require all fields Copy and cannot also implement `Release`;
  `Release` must be infallible `((self (edit Self))) -> ()`.
- Native backend emits C11 + clang/LLVM. Self-hosting fixed point is verified
  for the documented selfhost subset (`selfhost/README.md`), not full seed
  surface parity; export visibility and some macro helpers remain limited there.
- Remaining limits (not defects fixed by this snapshot): language-level task
  cancellation propagation at `await` is not implemented (library APIs only);
  interpreter tasks are eager and async UDP/DNS/TCP are native-only; arbitrary
  `extern` is native-only beyond the runtime whitelist; aggregate pointer
  reads/writes are unsupported in the interpreter; custom `Error-From` is a
  checker hook only; orphan/local coherence and full generic-overlap checks are
  not enforced; contracts have no associated types; fields/cases have no
  visibility modifiers and constructors share a global namespace; macro hygiene
  is binder-only; `const`/`static` dynamic initializers are lazy runtime-once,
  not compile-time evaluated, with process-lifetime native storage/no exit drop;
  whole-program loading only (no `.cripi` files; import cycles loaded once); SIMD
  breadth is the listed 128/256-bit families; `Array` has no grow/shrink surface;
  `HashMap`/`OrderedMap` aliases share the bucketed implementation; `Allocator`
  is a contract/arena wrapper; shared mutable capture cells do not automatically
  lock interior mutation of enclosing collections; escaping dynamic-`any` handles
  fall back to copy semantics; and sanitizer/existing evidence is an engineering
  argument plus tests, not a complete mechanized formal soundness/1.0 proof.
