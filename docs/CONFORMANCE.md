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
  `tests/run_native_tests.sh`.

See `docs/SPEC.md` for language semantics, `docs/SAFETY.md` for the safety
argument, and `docs/PARITY.md` for the feature-to-test coverage matrix and
parity-gap audit.

## Running

From the repository root:

```sh
./tests/run_tests.sh
```

The script picks `compiler/target/debug/crips` (or release if debug is
missing; override with `CRIPS_BIN=/path/to/crips`). If no binary exists it
builds the debug compiler with `cargo build`. It prints per-area results and a
`TOTAL` line, and exits non-zero if any conformance test fails or any
compile-fail expectation is not met.

Current result (verified 2026-12-24, release seed compiler):

```
conformance: 47/47 files ok, 162 tests passed, 0 failed
compile-fail: 37/37 cases passed
TOTAL: 199 passed, 0 failed
```

Additional checks:

- `./tests/run_native_tests.sh` — 24 native fixture files, 24 base checks passed,
  plus 10 `native_fail` files checked in both native and interpreter modes
  (`44 passed, 0 failed`). The script also output-checks 6 additional reruns:
  `WorkStealing.crips` (`CRIPS_WORKERS=1/2`), `AsyncIOCompletes.crips`
  (`CRIPS_WORKERS=1/2` and `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2`), and
  `AsyncCancelStress.crips` (`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1
  CRIPS_DNS_WORKERS=1`, timeout 30); these reruns are counted only in the
  failure counter by the script, not in the `passed` total.
- `bash selfhost/build.sh` — fixed point (stage2 = stage3 byte-identical).
- `bash selfhost/tests/run.sh` — `23 run, 48 rejected, 0 failed`.

**Sanitizer note:** `tests/run_native_tests.sh` exports
`ASAN_OPTIONS=detect_leaks=1:abort_on_error=1`, but the compiler's clang command
in `compiler/src/main.rs` does **not** pass `-fsanitize=address`. The automated
native run is therefore not ASan-instrumented; it checks observable fixture
output and cleanup behavior (and `crips_runtime_cleanup` frees registered
allocations at exit). Manual ASan+UBSan recompiles of generated C are documented
in `docs/SAFETY.md` and `docs/PARITY.md`; those manual runs verified clean for
`LeakFree`, `TextClosureLeak`, `ScopeExact`, `ArithmeticStatic`, and
`GenericSmartPointers`, and exposed a separate safe loop-move UAF counterexample.

## Positive coverage

| File | Tests | Coverage |
|---|---:|---|
| `AllocatorTests.crips` | 1 | `Allocator` contract with `BumpArena` implementation over arena primitives |
| `AnyGeneric.crips` | 3 | Dynamic dispatch of concrete + generic impls, edit-through-`any` writeback/frozen copy, first-class generic canes |
| `ArithmeticStatic.crips` | 3 | Checked arithmetic across widths/unary/div-rem, IEEE float division, `static`/`const` one-time init and shared `Cell`/`Rc` identity |
| `ArrayTests.crips` | 7 | Fixed-size `Array<T,N>` construction/indexing/mutation/iteration/clone/cleanup/unchecked access |
| `AsyncIOTests.crips` | 7 | `Async` file job starts/results, polling/await/error accessors, invalid handles, cancellation/timeouts, release/stale-handle and slot reuse (file emulation; UDP/DNS/TCP native-only) |
| `Basics.crips` | 6 | Records, field get/put, choices, exhaustive match, literal/or/guard/bool patterns, `take` param |
| `Builtins.crips` | 5 | Lists, `clone`/mutation, text helpers, formatting, `parse-int`/`parse-float`, bytes, numeric/bitwise ops |
| `Closures.crips` | 4 | Anonymous canes, named canes as values, higher-order canes, closures capturing outer bindings |
| `ConcurrencyExtended.crips` | 1 | Ordered atomics, condvars, barriers (`Concurrency` wrappers) |
| `ConcurrencyInterp.crips` | 4 | `Concurrency` mutex/rwlock/atomics/cancellation/channels in interpreter |
| `Contracts.crips` | 4 | Contracts, implementations, default method inheritance, overrides, generic cane `where` bounds |
| `DropCopy.crips` | 7 | `Release` order/fields/choices/`put!`/moves, `Copy` blueprint use-after-take, `Copy` view params |
| `GenericCollections.crips` | 3 | Compiler-native `Map`, `Set`, `Deque` operations |
| `Generics.crips` | 4 | Generic `Pair`, generic choice `Either`, generic canes, `Maybe`, inference/specialization |
| `HashCollections.crips` | 6 | Bucketed `Map`/`Set` insertion order, growth/collisions/removal, structural/hashable keys, aliases |
| `Helper.crips` | 0 | Imported helper set (exports cane, blueprint, const) |
| `Iterators.crips` | 3 | `Iterator` contract with `for` over custom iterators, break/continue, owned text yields |
| `Loops.crips` | 5 | `while`, `continue`, `break`, value-returning `loop`, `for` over ranges/lists, pattern destructuring |
| `Macros.crips` | 5 | Basic expansion, template-internal binders, hygiene vs user variable of same name, quasiquote splicing, `gensym` |
| `Modules.crips` | 2 | Selective imports (cane, const, blueprint), set alias namespace, consts, `Helper` exports |
| `Outcome.crips` | 6 | `Ok`/`Err`, `?` unwrap/propagation, `Text` -> `Problem` conversion, `with-context`, default error param |
| `ParallelTests.crips` | 1 | Task-parallel list reductions/maps/counts (`lib/Parallel.crips`) |
| `ReaderTests.crips` | 3 | In-language reader: `tokenize`, `parse-all`, `render` (`lib/Reader.crips`) |
| `RegionHelper.crips` | 0 | Imported helper set for cross-set view-return schemes |
| `RegionInference.crips` | 1 | Cross-set region schemes track contributing inputs |
| `SimdTests.crips` | 4 | SIMD constructors, arithmetic, lanes, reductions, fma/dot across listed 128-bit and 256-bit families |
| `SmartPointersTests.crips` | 5 | `SmartPointers` Cell/RefCell/Rc/Arc/Weak/Arena wrappers, weak upgrade/liveness, borrow/use-after-drop behavior |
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
| `UnsafeSurface.crips` | 3 | Raw pointers/manual allocation, pointer address/arithmetic, unchecked ops, `asm`, intrinsics |

Total: 47 conformance files (45 test-bearing + 2 helpers), 162 tests, plus 37
compile-fail cases (199 checks total). Examples are verified natively and via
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

All 37 cases pass:

| Case | Expected diagnostic substring |
|---|---|
| `use_after_move_take` | `was moved into \`consume\` and cannot be read here` |
| `edit_immutable_var` | `is not mutable` |
| `edit_conflict_live_view` | `cannot be edited while \`v\` is still using a view of it` |
| `return_view_of_local` | `destroyed when this cane returns` |
| `return_view_of_take_param` | `was taken by value and is destroyed when this cane returns` |
| `non_exhaustive_match` | `non-exhaustive match on Color` |
| `type_mismatch` | `operands have different types: Int and Text` |
| `unknown_name` | `unknown name 'missing'` |
| `task_non_transfer` | `cannot be moved into a spawned task because its type is not Transfer` |
| `task_non_share` | `is not Share and cannot be viewed from a spawned task` |
| `unsafe_requires_block` | `requires an unsafe block` |
| `unsafe_builtin_requires_block` | `requires an unsafe block` |
| `release_copy_conflict` | `implements Release and cannot also be Copy` |
| `copy_noncopy_field` | `has a non-Copy field` |
| `asm_bad_constraint` | `asm out constraint 'r' must start with '='` |
| `asm_bad_matching` | `asm input matching constraint '0' must refer to an output operand` |
| `asm_duplicate_output` | `asm output place 'x' appears more than once` |
| `asm_input_prefix` | `asm input constraint must not start with '+'` |
| `asm_non_scalar_operand` | `asm operands must have a scalar type, found Text` |
| `asm_output_immutable` | `asm output operand 'x' is not mutable` |
| `asm_output_not_place` | `asm output operand must be a mutable variable or field place` |
| `asm_requires_block` | `requires an unsafe block` |
| `asm_unknown_clause` | `unknown asm clause 'read'; expected in, out, in-out, or clobber` |
| `asm_unknown_operand` | `asm template references operand %2 but only 2 operand(s) are declared` |
| `array_element_type_mismatch` | `array elements must have the same type` |
| `array_infer_length` | `cannot infer array length` |
| `array_invalid_arity` | `Array expects 2 type argument(s), got 1` |
| `array_invalid_length` | `Array length must be a non-negative integer literal` |
| `array_length_mismatch` | `declared as (Array Int 4) but value has type (Array Int 3)` |
| `array_set_type_mismatch` | `set-at! value does not match array element type` |
| `simd_constructor_lane_type` | `F32x8 lane 8 expects F32, found Int` |
| `simd_family_mismatch` | `simd-add arguments must have the same SIMD vector type` |
| `simd_fma_int` | `simd-fma requires a floating-point SIMD vector` |
| `simd_lane_out_of_bounds` | `simd-lane index 8 out of bounds for F32x8 (8 lanes)` |
| `simd_lane_type` | `simd-set-lane value for F32x8 expects F32, found Int` |
| `simd_sqrt_int` | `simd-sqrt requires a floating-point SIMD vector` |
| `simd_wrong_lane_count` | `F32x8 expects 8 argument(s)` |

## Native semantic fixtures (`tests/run_native_tests.sh`)

| File | Coverage |
|---|---|
| `tests/native/AllocatorNative.crips` | `Allocator` contract and `BumpArena` arena primitives in native builds |
| `tests/native/AnyGeneric.crips` | Generic + concrete dynamic dispatch, edit-through-`any` writeback, immutable copy, first-class generic canes |
| `tests/native/ArithmeticStatic.crips` | Checked integer arithmetic across widths, `INT_MIN` div/rem, IEEE float division, `static`/`const` once-init/shared identity |
| `tests/native/ArrayNative.crips` | Fixed-size `Array<T,N>` construction/indexing/mutation/iteration/clone/nested/cleanup |
| `tests/native/AsmOperands.crips` | Structured inline `asm` with `out`/`in`/`in-out` constraints, field places, and `clobber "cc"` |
| `tests/native/AsyncCancelStress.crips` | FIFO/read/write cancellation/deadline unwinding, slot reuse, DNS abandon/join stress (rerun with workers/IO/DNS env) |
| `tests/native/AsyncIOCompletes.crips` | Async text file read/write jobs, missing-file errors, concurrent file tasks, loopback async TCP echo, UDP loopback send/recv, DNS localhost/timeout, start/await timeout, cancellation, 1000-cycle job release/slot-reuse stress, concurrent file/TCP jobs with dynamic I/O pool growth, `CRIPS_WORKERS=1` helping; rerun with workers=1/2 and `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2` |
| `tests/native/AutoJoin.crips` | Structured task scope auto-joins un-awaited tasks; `await` still returns result |
| `tests/native/ConcurrencyExtended.crips` | Ordered atomics/fence, condvar timeout/notify, barrier with spawned task, async job release/table stats |
| `tests/native/ConcurrencyNet.crips` | Mutex primitives, concurrent atomic increments, int/text channels, cancellation token, loopback TCP echo |
| `tests/native/CopyValue.crips` | `Copy` blueprint value semantics across `take` and default view params |
| `tests/native/DropRelease.crips` | `Release` order across scopes, fields, choices, `take`, returns, `put!` |
| `tests/native/GenericCollections.crips` | Native `Map`/`Set`/`Deque` operations including text elements |
| `tests/native/GenericSmartPointers.crips` | Compiler-native `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` builtins (manual ASan+UBSan clean) |
| `tests/native/HashCollections.crips` | Native bucketed `Map`/`Set` growth, collisions, removal/order, hashing, clone, nested keys |
| `tests/native/Iterators.crips` | Native `for` over custom `Iterator` with break/continue |
| `tests/native/LeakFree.crips` | List/List-of-List/Bytes/Box/record fields/Release cleanup (manual ASan+UBSan clean; default script runs non-instrumented) |
| `tests/native/ParallelIterators.crips` | Native `Parallel` map/sum/count over lists |
| `tests/native/ScopeExact.crips` | Scope-exact `Release` and `Text`/closure cleanup output (manual ASan+UBSan clean) |
| `tests/native/Simd.crips` | Native SIMD 128-bit and 256-bit families/constructors/arithmetic/lanes/reductions |
| `tests/native/SmartPointersNative.crips` | `SmartPointers` wrapper Cell/RefCell/Rc/Weak/Arena native primitives and parity |
| `tests/native/TextClosureLeak.crips` | Text allocation cleanup, closures capturing Text/List, nested format/concat, source guard preservation (manual ASan+UBSan clean) |
| `tests/native/UnsafeSurface.crips` | Raw pointers, manual allocation, unchecked casts/indexing, `asm "nop"`, popcount/byte-swap |
| `tests/native/WorkStealing.crips` | Nested stackful work-stealing spawn/await/join with worker help (rerun with `CRIPS_WORKERS=1` and `2`) |

`tests/native_fail/` has 10 fixture files checked in both native and interpreter
modes (expected panic substring in `.expected`): `ArrayBoundsRead`,
`ArrayBoundsWrite`, and `ArithmeticAddOverflow`, `ArithmeticSubOverflow`,
`ArithmeticMulOverflow`, `ArithmeticUnaryOverflow`, `ArithmeticIntMinDivNeg1`,
`ArithmeticIntMinDivNeg1Narrow`, `ArithmeticDivZero`, `ArithmeticModZero`.

`tests/run_native_tests.sh` reports `44 passed, 0 failed` (24 fixture files + 10
`native_fail` files in two modes), plus output-checked reruns of
`WorkStealing.crips` (`CRIPS_WORKERS=1/2`), `AsyncIOCompletes.crips`
(`CRIPS_WORKERS=1/2`, `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2`), and
`AsyncCancelStress.crips` (`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1
CRIPS_DNS_WORKERS=1`).

## Known gaps / native caveats

- Dynamic dispatch (`(any Contract)`) and `spawn`/`await` work in native code
  for concrete and generic implementations. Edit-through-`any` writes back to
  direct mutable places; escaped handles clear their writeback origin and use
  copy semantics. Immutable origins receive a defensive copy.
- Structured task scopes auto-join un-awaited tasks at scope exit via cleanup;
  task handles share a runtime core so copies/await/auto-join observe one task.
  The interpreter executes tasks eagerly.
- Deterministic `Release` lowering and List/Bytes/Box/Text cleanup are emitted
  by the native backend and mirrored by the interpreter for observable `Release`
  effects. Owned `Text` values and temporary allocations are released at scope
  exit through territorial temp frames; closure environments are reference
  counted.
- `lib/Concurrency.crips` wraps runtime mutex/rwlock/atomic/cancellation/channel/
  TCP plus condition variables, barriers, and explicit atomic memory orderings;
  `lib/SmartPointers.crips` wraps Cell/RefCell/Rc/Arc/Arena runtime primitives;
  compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/
  `Set`/`Deque` and SIMD types are available directly; `lib/Allocator.crips`
  adds the `Allocator` contract, `BumpArena`, and allocator-aware `BumpList`;
  `lib/Async.crips` adds async file/TCP/UDP/DNS handles, slot-table statistics,
  and shrinking slot tables; `lib/Strings.crips` adds text builders/helpers and
  `lib/Parallel.crips` adds parallel list reductions.
- Tasks run as stackful user-level coroutines on a work-stealing worker pool:
  `await` and async I/O waits suspend the coroutine rather than blocking the
  worker; synchronous blocking file/TCP calls run on a dedicated blocking pool.
  Async file/TCP/UDP helpers use cancellation-aware nonblocking poll loops and
  unwind/release slots promptly on cancel/deadline; DNS helpers abandon an owned
  refcounted resolver request (uninterruptible `getaddrinfo` worker joined at
  shutdown). The interpreter emulates async file jobs with deterministic
  cancellation/timeout/release behavior and rejects async UDP/DNS/TCP as
  native-only.
- `Copy` blueprints require all fields Copy and cannot also implement `Release`;
  `Release` must be infallible `((self (edit Self))) -> ()`.
- Compiler-native `Array<T,N>` is fixed-size (literal length) with checked
  `array`/`array-filled`/`array-new`/`len`/`at`/`set-at!`/iteration/clone/cleanup
  surface; `Map`/`Set` are bucketed hash tables preserving deterministic
  insertion order with `HashMap`/`HashSet`/`OrderedMap`/`OrderedSet` aliases;
  SIMD covers explicit 128-bit and 256-bit families; `asm` supports validated
  operand constraints/clobbers and `%N` operands (interpreter simulates a subset
  of integer instructions and rejects others as native-only).
- Native backend emits C11 + clang/LLVM. Self-hosting fixed point is verified
  for the documented selfhost subset (`selfhost/README.md`), not full seed
  surface parity.

**Audit caveats (remaining open, not solved by this documentation update):**
the `matmul` benchmark caveat and remaining feature limits (fixed-size literal
`Array` length, aliases sharing one bucketed `Map`/`Set` implementation, exotic
SIMD intrinsics, asm interpreter subset, async DNS resolver worker finishing
after abandoned request) are documented in `docs/HANDOFF.md`/`docs/PARITY.md`.
`docs/PARITY.md` also records remaining open gaps including the seed borrow
checker's missing loop-carried move fixed point (safe-code native use-after-free
reproducer), closure/stored-view checker gaps, mutable closure capture parity,
and the fact that the default native test script is not ASan-instrumented.
Checked arithmetic, float division, and `static`/`const` initialization parity
are fixed with committed conformance/native regressions (`ArithmeticStatic`,
`native_fail/Arithmetic*`); remaining arithmetic edges (`abs(INT_MIN)`, shifts/
bitwise) are noted in `docs/SAFETY.md` §3.3.
