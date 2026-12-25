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
conformance: 47/47 files ok, 163 tests passed, 0 failed
compile-fail: 41/41 cases passed
TOTAL: 204 passed, 0 failed
```

Additional checks:

- `./tests/run_native_tests.sh` — defaults to `CRIPS_SANITIZE=address,undefined`
  (ASan+UBSan instrumentation via clang/lld, with `detect_leaks=1` and
  abort-on-error options). Reports `native conformance: 30 passed, 0 failed`:
  24 fixture files plus 3 `native_fail` files checked in native and interpreter
  rejection modes (6 checks). An additional 6 output-checked reruns are not
  counted in the `passed` total: `WorkStealing.crips` (`CRIPS_WORKERS=1/2`),
  `AsyncIOCompletes.crips` (`CRIPS_WORKERS=1/2` and
  `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2`), and `AsyncCancelStress.crips`
  (`CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1`).
- `CRIPS_SANITIZE=thread ./tests/run_native_tests.sh` — same suite with
  `-fsanitize=thread` (TSan); reports `30 passed, 0 failed` after the
  blocking-pool job teardown race fix. `CRIPS_SANITIZE=none` runs uninstrumented.
- `bash selfhost/build.sh` — fixed point (stage2 = stage3 byte-identical).
- `bash selfhost/tests/run.sh` — `23 run, 48 rejected, 0 failed`.

**Sanitizer note:** compiler support is `--sanitize[=SPEC]` and/or
`CRIPS_SANITIZE` (`1`/`asan`/`address,undefined`, `ubsan`/`undefined`,
`thread`/`tsan`, `none`/`0`; invalid or address+thread combinations are CLI
errors). Sanitizer builds keep `-flto -fuse-ld=lld -pthread`, add `-g
-fno-omit-frame-pointer -fno-sanitize-recover=all` for UBSan, and drop `-s` and
the unwind-table suppression for actionable reports. The harness filters only
ASan's benign `makecontext/swapcontext` support warning from output matching;
sanitizer aborts and leak reports still fail the run. ASan warns that
`makecontext`/`swapcontext` are not fully supported and TSan lacks fiber-switch
annotations for user-level coroutines, so concurrency results remain empirical
evidence. The known safe loop-move UAF and `INT_MIN / -1` UB are reproducible
with `crips run --sanitize` (see `docs/SAFETY.md` §6.1/§6.3); they remain open
defects, not covered as passing tests.

## Positive coverage

| File | Tests | Coverage |
|---|---:|---|
| `AllocatorTests.crips` | 1 | `Allocator` contract with `BumpArena` implementation over arena primitives |
| `AnyGeneric.crips` | 3 | Dynamic dispatch of concrete + generic impls, edit-through-`any` writeback/frozen copy, first-class generic canes |
| `ArrayTests.crips` | 7 | Fixed-size `Array<T,N>` literals/new/filled, indexing/writes, views/edits, iteration, clone/equality, text elements, cleanup, bounds |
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
| `HashCollections.crips` | 6 | Bucketed insertion-ordered `Map`/`Set`/aliases: update/remove ordering, structural keys (record/choice/list/bytes/float/range/set), collisions, large keyspace growth |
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
| `SimdTests.crips` | 4 | SIMD constructors, arithmetic, lanes, reductions, fma/dot, 128-bit and 256-bit families |
| `SmartPointerBuiltins.crips` | 4 | Compiler-native builtins directly: Rc/Arc/weak counts + expiry, `Rc`/`Arc` constructors, Cell/RefCell/Arena operations, clone independence |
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

Total: 47 conformance files (45 test-bearing + 2 helpers), 163 tests, plus 41
compile-fail cases (204 checks total). Examples are verified natively and via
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

All 41 cases under `tests/compile_fail/` pass (`crips check` fails and stderr
contains the expected diagnostic). Grouped coverage:

- Core move/edit/view: `use_after_move_take`, `edit_immutable_var`,
  `edit_conflict_live_view`, `return_view_of_local`,
  `return_view_of_take_param`.
- Match/type/name: `non_exhaustive_match`, `type_mismatch`, `unknown_name`.
- Task/unsafe/markers: `task_non_transfer`, `task_non_share`,
  `unsafe_requires_block`, `unsafe_builtin_requires_block`,
  `release_copy_conflict`, `copy_noncopy_field`.
- Array checks (6): `array_invalid_arity`, `array_invalid_length`,
  `array_infer_length`, `array_element_type_mismatch`,
  `array_length_mismatch`, `array_set_type_mismatch`.
- Structured `asm` checks (10): `asm_bad_constraint`, `asm_bad_matching`,
  `asm_duplicate_output`, `asm_input_prefix`, `asm_non_scalar_operand`,
  `asm_output_immutable`, `asm_output_not_place`, `asm_requires_block`,
  `asm_unknown_clause`, `asm_unknown_operand`.
- SIMD checks (7): `simd_constructor_lane_type`, `simd_family_mismatch`,
  `simd_fma_int`, `simd_lane_out_of_bounds`, `simd_lane_type`,
  `simd_sqrt_int`, `simd_wrong_lane_count`.
- Compiler-native smart pointer checks (4): `smart_pointer_type_mismatch`,
  `smart_pointer_cell_type`, `smart_pointer_arena_type`,
  `smart_pointer_refcell_on_cell`.

## Native semantic fixtures (`tests/run_native_tests.sh`)

| File | Coverage |
|---|---|
| `tests/native/AllocatorNative.crips` | `Allocator` contract and `BumpArena` arena primitives in native builds |
| `tests/native/AnyGeneric.crips` | Generic + concrete dynamic dispatch, edit-through-`any` writeback, immutable copy, first-class generic canes |
| `tests/native/ArrayNative.crips` | Fixed-size `Array<T,N>` literal/new/filled, mutations, views/edits, iteration, clone/equality, formatting, nested/text arrays, Release cleanup |
| `tests/native/AsmOperands.crips` | Structured `asm` out/in/in-out/clobber operands, mutable field places, immediate/register constraints |
| `tests/native/AsyncCancelStress.crips` | Async timeout/cancel FIFO stress loops, no-writer FIFO reads/writes, DNS cancel/timeout stress, slot reuse; rerun with `CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1` |
| `tests/native/AsyncIOCompletes.crips` | Async text file read/write jobs, missing-file errors, concurrent file tasks, loopback async TCP echo, UDP loopback send/recv, DNS localhost/timeout, start/await timeout, cancellation, 1000-cycle job release/slot-reuse stress, concurrent file/TCP jobs with dynamic I/O pool growth, `CRIPS_WORKERS=1` helping; rerun with workers=1/2 and `CRIPS_IO_WORKERS=2` |
| `tests/native/AutoJoin.crips` | Structured task scope auto-joins un-awaited tasks; `await` still returns result |
| `tests/native/ConcurrencyExtended.crips` | Ordered atomics/fence, condvar timeout/notify, barrier with spawned task, async job release/table stats |
| `tests/native/ConcurrencyNet.crips` | Mutex primitives, concurrent atomic increments, int/text channels, cancellation token, loopback TCP echo |
| `tests/native/CopyValue.crips` | `Copy` blueprint value semantics across `take` and default view params |
| `tests/native/DropRelease.crips` | `Release` order across scopes, fields, choices, `take`, returns, `put!` |
| `tests/native/GenericCollections.crips` | Native bucketed insertion-ordered `Map`/`Set`/`Deque` operations including text elements |
| `tests/native/GenericSmartPointers.crips` | Compiler-native `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena` builtins: counts, weak expiry/clone, Rc/Arc constructors/upgrade, clone independence, arena operations |
| `tests/native/HashCollections.crips` | Native bucketed `Map`/`Set` structural keys, string/list/bytes/float/choice/range keys, collision/order/removal/clone/nesting/512-entry growth |
| `tests/native/Iterators.crips` | Native `for` over custom `Iterator` with break/continue |
| `tests/native/LeakFree.crips` | List/List-of-List/Bytes/Box/record fields/Release cleanup (clean under default ASan+UBSan) |
| `tests/native/Macros.crips` | Native macro expansion/hygiene/quasiquote splicing/gensym/template-binder shadowing |
| `tests/native/ParallelIterators.crips` | Native `Parallel` map/sum/count over lists |
| `tests/native/ScopeExact.crips` | Scope-exact `Release` and `Text`/closure cleanup output (clean under default ASan+UBSan) |
| `tests/native/Simd.crips` | Native 128-bit and 256-bit SIMD families/constructors/arithmetic/lanes/reductions |
| `tests/native/SmartPointersNative.crips` | `SmartPointers` wrapper Cell/RefCell/Rc/Weak/Arena native primitives and parity |
| `tests/native/TextClosureLeak.crips` | Text allocation cleanup, closures capturing Text/List, nested format/concat, source guard preservation (clean under default ASan+UBSan) |
| `tests/native/UnsafeSurface.crips` | Raw pointers, manual allocation, unchecked casts/indexing, `asm "nop"`, popcount/byte-swap |
| `tests/native/WorkStealing.crips` | Nested stackful work-stealing spawn/await/join with worker help (rerun with `CRIPS_WORKERS=1` and `2`) |

`tests/run_native_tests.sh` reports `30 passed, 0 failed` for the 24 fixture
files plus 3 `native_fail` files checked in native and interpreter rejection
modes (`ArrayBoundsRead`, `ArrayBoundsWrite`, `RefCellBorrowConflict`), plus
output-checked reruns of `WorkStealing.crips` (workers=1/2),
`AsyncIOCompletes.crips` (workers=1/2, and workers=1 with
`CRIPS_IO_WORKERS=2`), and `AsyncCancelStress.crips` (workers/IO/DNS=1). The
default run is ASan+UBSan-instrumented; `CRIPS_SANITIZE=thread` runs TSan.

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
  `Set`/`Deque`, fixed-size `Array<T,N>`, structured `asm` operands, and
  128-/256-bit SIMD types are available directly; `lib/Allocator.crips` adds the
  `Allocator` contract, `BumpArena`, and allocator-aware `BumpList`;
  `lib/Async.crips` adds async file/TCP/UDP/DNS handles, slot-table statistics,
  and shrinking slot tables; `lib/Strings.crips` adds text builders/helpers and
  `lib/Parallel.crips` adds parallel list reductions.
- Tasks run as stackful user-level coroutines on a work-stealing worker pool:
  `await` and async I/O waits suspend the coroutine rather than blocking the
  worker; synchronous blocking file/TCP calls run on a dedicated blocking pool.
  Async file/TCP/UDP helpers use nonblocking cancellation/deadline-aware wait
  slices; DNS/hostname resolution uses an owned refcounted resolver pool. The
  interpreter emulates async file jobs with deterministic
  cancellation/timeout/release behavior and rejects async UDP/DNS/TCP as
  native-only.
- `Copy` blueprints require all fields Copy and cannot also implement `Release`;
  `Release` must be infallible `((self (edit Self))) -> ()`.
- Native backend emits C11 + clang/LLVM. Self-hosting fixed point is verified
  for the documented selfhost subset (`selfhost/README.md`), not full seed
  surface parity.

**Remaining audit caveats (open, not solved by this workstream):** the seed
borrow checker's missing loop-carried move fixed point (safe-code native
use-after-free reproducer, reproducible with `crips run --sanitize`),
closure/stored-view checker gaps, mutable closure capture parity, interpreter
binary overflow and native `INT_MIN / -1` gaps, float division-by-zero parity,
and `static` re-evaluation parity remain as recorded in
`docs/PARITY.md`/`docs/SAFETY.md`; the `matmul` benchmark caveat also remains.
Fixed by this snapshot's test/coverage work: default native fixtures are now
ASan+UBSan-instrumented with a TSan mode, compiler-native smart pointer
builtins have interpreter conformance + native parity coverage (including a
fixed interpreter clone-isolation bug), and macros have an automated native
fixture. Newer features (`Array<T,N>`, bucketed insertion-ordered `Map`/`Set`,
256-bit SIMD, structured `asm` operands/clobbers, tightened async cancellation)
are implemented and covered and must not be regressed.
