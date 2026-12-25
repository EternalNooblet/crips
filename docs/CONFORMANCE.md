# crips Conformance Tests

The conformance suite lives under `tests/`:

- `tests/conformance/*.crips` — positive `(test "name" body...)` forms run by
  `crips test` (interpreter).
- `tests/compile_fail/<case>/input.crips` + `expected.txt` — negative checks
  run by `crips check`; the check must fail and stderr must contain the first
  line of `expected.txt`.
- `tests/conformance/Helper.crips` — helper set imported by `Modules.crips`
  (no tests of its own).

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

Current result:

```
conformance: 46/46 files ok, 159 tests passed, 0 failed
compile-fail: 37/37 cases passed
TOTAL: 196 passed, 0 failed
```

Additional checks: `./tests/run_native_tests.sh` (all native fixtures including `ArrayNative.crips`, `LeakFree.crips`, `TextClosureLeak.crips`, `ScopeExact.crips`, `ConcurrencyNet.crips`, `ConcurrencyExtended.crips`, `SmartPointersNative.crips`, `GenericSmartPointers.crips`, `GenericCollections.crips`, `HashCollections.crips`, `AllocatorNative.crips`, `WorkStealing.crips`, `AsyncIOCompletes.crips`, `AsyncCancelStress.crips`, `Iterators.crips`, `ParallelIterators.crips`, `Simd.crips`, `UnsafeSurface.crips`, `AsmOperands.crips`, plus `tests/native_fail/` runtime bounds-rejection checks), and `bash selfhost/build.sh` / `bash selfhost/tests/run.sh`.

New conformance coverage includes `ArrayTests.crips`, `UnsafeSurface.crips`, `RegionInference.crips` (cross-set `RegionHelper`), `GenericCollections.crips`, `HashCollections.crips`, `ConcurrencyExtended.crips`, `Iterators.crips`, `StringsAllocator.crips`, `ParallelTests.crips`, and `SimdTests.crips` (128-bit and 256-bit SIMD constructors, arithmetic, lanes, reductions, and float-only ops).

## Positive coverage

| File | Tests | Coverage |
|---|---:|---|
| `tests/conformance/Basics.crips` | 6 | Records, field get/put, choices, exhaustive match, literal/or/guard/bool patterns, `take` param |
| `tests/conformance/Generics.crips` | 4 | Generic `Pair`, generic choice `Either`, generic canes, `Maybe`, inference/specialization |
| `tests/conformance/Contracts.crips` | 4 | Contracts, implementations, default method inheritance, overrides, generic cane `where` bounds |
| `tests/conformance/Outcome.crips` | 6 | `Ok`/`Err`, `?` unwrap/propagation, `Text` -> `Problem` conversion, `with-context`, default error param |
| `tests/conformance/Closures.crips` | 4 | Anonymous canes, named canes as values, higher-order canes, closures capturing outer bindings |
| `tests/conformance/Loops.crips` | 5 | `while`, `continue`, `break`, value-returning `loop`, `for` over ranges/lists, pattern destructuring |
| `tests/conformance/Builtins.crips` | 5 | Lists, `clone`/mutation, text helpers, formatting, `parse-int`/`parse-float`, bytes, numeric/bitwise ops |
| `tests/conformance/Macros.crips` | 5 | Basic expansion, template-internal binders, hygiene vs user variable of same name, quasiquote splicing, `gensym` |
| `tests/conformance/Modules.crips` | 2 | Selective imports (cane, const, blueprint), set alias namespace, consts, `Helper` set exports |
| `tests/conformance/Tasks.crips` | 4 | `spawn` closure/named cane, `await`, transferable captures, multiple tasks |
| `tests/conformance/Unsafe.crips` | 1 | `unsafe` block and unsafe computation |
| `tests/conformance/Stdlib.crips` | 3 | `lib/Math.crips`, `lib/TextUtil.crips`, `lib/Json.crips` via `use` |
| `tests/conformance/StdlibExtra.crips` | 6 | `Result`, `Csv`, `Path`, `Collections`, `Random`, `Http` sets |
| `tests/conformance/ReaderTests.crips` | 3 | In-language reader: `tokenize`, `parse-all`, `render` (`lib/Reader.crips`) |
| `tests/conformance/DropCopy.crips` | 7 | `Release` order/fields/choices/`put!`/moves, `Copy` blueprint use-after-take, `Copy` view params |
| `tests/conformance/AnyGeneric.crips` | 3 | Dynamic dispatch of concrete + generic impls, edit-through-`any` writeback/frozen copy, first-class generic canes |
| `tests/conformance/StdlibIter.crips` | 3 | `Iter` map/filter/fold/sum/zip/find/any/all/take/drop/flat-map |
| `tests/conformance/StdlibJsonParse.crips` | 4 | `JsonParse` recursive parser/serializer/error handling |
| `tests/conformance/StdlibUnicode.crips` | 3 | `Unicode` UTF-8/char helpers |
| `tests/conformance/StdlibIo.crips` | 4 | `Io` line/file/Outcome helpers |
| `tests/conformance/StdlibNet.crips` | 4 | `Net` URL/query/header helpers |
| `tests/conformance/StdlibSql.crips` | 2 | `Sql` escaping/query builders |
| `tests/conformance/StdlibCollectionsExtra.crips` | 3 | `CollectionsExtra` sort/dedup/set/map/deque helpers |
| `tests/conformance/StdlibBitset.crips` | 2 | `Bitset` bit operations over list words |
| `tests/conformance/StdlibEncoding.crips` | 3 | `Encoding` base64/hex/URL percent encode/decode |
| `tests/conformance/StdlibGraph.crips` | 4 | `Graph` adjacency graph/BFS/DFS/topology helpers |
| `tests/conformance/StdlibHash.crips` | 2 | `Hash` FNV/checksum hash-map helpers |
| `tests/conformance/StdlibMatrix.crips` | 4 | `Matrix` add/multiply/transpose/determinant helpers |
| `tests/conformance/StdlibQueue.crips` | 3 | `Queue` FIFO/deque/stack helpers |
| `tests/conformance/ConcurrencyInterp.crips` | 4 | `Concurrency` mutex/rwlock/atomics/cancellation/channels in interpreter |
| `tests/conformance/SmartPointersTests.crips` | 5 | `SmartPointers` Cell/RefCell/Rc/Arc/Weak/Arena primitives, weak upgrade/liveness, borrow/use-after-drop behavior |
| `tests/conformance/AllocatorTests.crips` | 1 | `Allocator` contract with `BumpArena` implementation over arena primitives |
| `tests/conformance/AsyncIOTests.crips` | 7 | `Async` file job starts/results, polling/await/error accessors, invalid handles, cancellation/timeouts, wall-clock deadline expiration, job release/stale-handle and slot reuse |
| `tests/conformance/HashCollections.crips` | 6 | Bucketed `Map`/`Set` insertion order, updates/removals/clear, structural key hashing/equality, and large keyspaces with collisions/growth |
| `tests/conformance/ArrayTests.crips` | 7 | Fixed-size `Array<T,N>` literals/filled/new creation, length/indexing aliases, writes, edits, iteration, clone/equality/nesting, text/unchecked access, deterministic element Release |

Total: 46 conformance files (159 tests) plus 37 compile-fail cases.
Negative cases cover `release_copy_conflict`, `copy_noncopy_field`, SIMD family/lane/type misuse, fixed-size `Array` arity/length/type misuse, and inline `asm` constraint/operand misuse (unsafe gating, malformed constraints, immutable/non-place outputs, non-scalar operands, duplicate outputs, bad matching constraints, out-of-range placeholders, unknown clauses).
Examples are verified natively (and via interpreter where useful):

```sh
compiler/target/debug/crips run examples/word_count.crips
compiler/target/debug/crips run examples/macros.crips
compiler/target/debug/crips run examples/stacks.crips
compiler/target/debug/crips run --interp examples/shapes.crips
compiler/target/debug/crips run --interp examples/stdlib_demo.crips
compiler/target/debug/crips run --interp examples/tasks.crips
```

## Compile-fail coverage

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
| `release_copy_conflict` | `implements Release and cannot also be Copy` |
| `copy_noncopy_field` | `has a non-Copy field` |
| `unsafe_builtin_requires_block` | `requires an unsafe block` |
| `simd_wrong_lane_count` | `F32x8 expects 8 argument(s)` |
| `simd_constructor_lane_type` | `F32x8 lane 8 expects F32, found Int` |
| `simd_family_mismatch` | `simd-add arguments must have the same SIMD vector type` |
| `simd_lane_type` | `simd-set-lane value for F32x8 expects F32, found Int` |
| `simd_lane_out_of_bounds` | `simd-lane index 8 out of bounds for F32x8 (8 lanes)` |
| `simd_sqrt_int` | `simd-sqrt requires a floating-point SIMD vector` |
| `simd_fma_int` | `simd-fma requires a floating-point SIMD vector` |
| `asm_requires_block` | `requires an unsafe block` |
| `asm_bad_constraint` | `asm out constraint 'r' must start with '='` |
| `asm_input_prefix` | `asm input constraint must not start with '+'` |
| `asm_output_immutable` | `asm output operand 'x' is not mutable` |
| `asm_output_not_place` | `asm output operand must be a mutable variable or field place` |
| `asm_unknown_operand` | `asm template references operand %2 but only 2 operand(s) are declared` |
| `asm_non_scalar_operand` | `asm operands must have a scalar type, found Text` |
| `asm_duplicate_output` | `asm output place 'x' appears more than once` |
| `asm_bad_matching` | `asm input matching constraint '0' must refer to an output operand` |
| `asm_unknown_clause` | `unknown asm clause 'read'; expected in, out, in-out, or clobber` |
| `array_invalid_arity` | `Array expects 2 type argument(s), got 1` |
| `array_invalid_length` | `Array length must be a non-negative integer literal` |
| `array_length_mismatch` | `declared as (Array Int 4) but value has type (Array Int 3)` |
| `array_element_type_mismatch` | `array elements must have the same type` |
| `array_set_type_mismatch` | `set-at! value does not match array element type` |
| `array_infer_length` | `cannot infer array length` |

## Native semantic fixtures (`tests/run_native_tests.sh`)

| File | Coverage |
|---|---|
| `tests/native/AnyGeneric.crips` | Generic + concrete dynamic dispatch, edit-through-`any` writeback, immutable copy, first-class generic canes |
| `tests/native/DropRelease.crips` | `Release` order across scopes, fields, choices, `take`, returns, `put!` |
| `tests/native/AutoJoin.crips` | Structured task scope auto-joins un-awaited tasks; `await` still returns result |
| `tests/native/CopyValue.crips` | `Copy` blueprint value semantics across `take` and default view params |
| `tests/native/LeakFree.crips` | List/List-of-List/Bytes/Box/record fields/Release/Map/Set cleanup under ASan with leak detection enabled |
| `tests/native/HashCollections.crips` | Native bucketed Map/Set ordering, structural/list/bytes/choice/range keys, large keyspace collisions/removals, clone, nested maps, and clear cleanup |
| `tests/native/TextClosureLeak.crips` | Text allocation cleanup, closures capturing Text/List, nested format/concat, source guard preservation |
| `tests/native/ConcurrencyNet.crips` | Mutex/rwlock primitives, concurrent atomic increments, int/text channels, cancellation token, loopback TCP echo |
| `tests/native/SmartPointersNative.crips` | Cell/RefCell/Rc/Arena native primitives and interpreter/native parity |
| `tests/native/AllocatorNative.crips` | `Allocator` contract and `BumpArena` arena primitives in native builds |
| `tests/native/WorkStealing.crips` | Nested stackful work-stealing spawn/await/join with worker help (checked with `CRIPS_WORKERS=1/2`) |
| `tests/native/AsyncIOCompletes.crips` | Async text file read/write jobs, missing-file errors, concurrent file tasks, loopback async TCP echo, UDP loopback send/recv, DNS localhost/timeout, start/await timeout, cancellation, 1000-cycle job release/slot-reuse stress, 6 concurrent file/TCP jobs with dynamic I/O pool growth, and `CRIPS_WORKERS=1` helping (checked workers=1/2 and `CRIPS_IO_WORKERS=1/2/6/8`) |
| `tests/native/AsmOperands.crips` | Inline `asm` input/output/read-write payload constraints, multi-instruction templates, record-field operands, and clobbers |
| `tests/native/ArrayNative.crips` | Fixed-size `Array<T,N>` literal/filled/new creation, view/edit parameters, bounds-checked read/write aliases, iteration, zero-length arrays, nested arrays, Text elements, clone/equality/formatting, and deterministic `Release` cleanup |
| `tests/native_fail/ArrayBoundsRead.crips`, `ArrayBoundsWrite.crips` | Bounds-checked array read and write rejections in native and interpreter (`array index out of bounds`) |
| `tests/native/AsyncCancelStress.crips` | Repeated FIFO read cancellation (100 cycles) and deadline timeouts (40 cycles) with cancelled/timed-out jobs released, single-helper probe proving helper unwind, blocking no-writer FIFO read/write cancel/timeout cycles, DNS cancel/timeout stress against the owned resolver pool, slot-table cleanup, and cleanup of the FIFO writer; also run with `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1` under a 30s bound |

## Known gaps / native caveats

- Dynamic dispatch (`(any Contract)`) and pthread `spawn`/`await` work in the native backend for
  concrete and generic implementations. Edit-through-`any` writes back to direct mutable places;
  escaped handles clear their writeback origin and use copy semantics. Immutable origins receive a
  defensive copy.
- Structured task scopes auto-join un-awaited tasks at scope exit via cleanup; task handles share a
  runtime core so copies/await/auto-join observe one task.
- Deterministic `Release` lowering and List/Array/Bytes/Box/Text cleanup are emitted by the native backend
  and mirrored by the interpreter for observable `Release` effects. Owned `Text` values and temporary
  allocations are released at scope exit through territorial temp frames; closure environments are
  reference counted.
- `lib/Concurrency.crips` wraps runtime mutex/rwlock/atomic/cancellation/channel/TCP plus condition
  variables, barriers, and explicit atomic memory orderings; `lib/SmartPointers.crips` wraps
  Cell/RefCell/Rc/Arc/Arena runtime primitives; compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/
  `RefCell`/`Arena`/`Map`/`Set`/`Deque`/fixed-size `Array` and SIMD types (128-bit and 256-bit families) are available directly; `lib/Allocator.crips`
  adds the `Allocator` contract, `BumpArena`, and allocator-aware `BumpList`; `lib/Async.crips` adds
  async file/TCP/UDP/DNS handles, job slot table statistics, and shrinking slot tables; `lib/Strings.crips`
  adds text builders/helpers and `lib/Parallel.crips` adds parallel iterator reductions.
- Tasks run as stackful user-level coroutines on a stackful work-stealing worker pool: `await` and
  async I/O waits suspend the coroutine rather than blocking the worker; synchronous blocking
  file/TCP calls run on a dedicated blocking pool. Async file/TCP/UDP helpers use cooperative
  nonblocking/poll waits, and hostname resolution (DNS, async connect, async UDP send) runs on an
  owned resolver pool (`CRIPS_DNS_WORKERS`, default 4, max 16); cancelled/timed-out lookups are
  abandoned and reaped, resolver workers are joined at shutdown, and no helper threads are detached.
  `tests/native/WorkStealing.crips`, `AsyncIOCompletes.crips`, `AsyncCancelStress.crips`, and
  `ConcurrencyExtended.crips` verify threads, atomics, channels, loopback TCP/UDP, nested
  spawn/await/join, async file/TCP/UDP/DNS completions, generation-tagged release/slot reuse,
  cancellation/timeouts, helper unwind and resolver cleanup, dynamic pool growth, blocking-pool
  execution and coroutine suspension. The interpreter emulates async file jobs with deterministic
  cancellation/timeout/release behavior plus wall-clock deadline expiration and rejects async
  UDP/DNS/TCP as native-only.
- `Copy` blueprints require all fields Copy and cannot also implement `Release`; `Release` must be
  infallible `((self (edit Self))) -> ()`.
- Native backend emits C11 + clang/LLVM. Self-hosting is complete:
  the crips-written compiler (`selfhost/`) compiles crips and its own source to a fixed point.
