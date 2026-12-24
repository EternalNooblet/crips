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
conformance: 16/16 files ok, 60 tests passed, 0 failed
compile-fail: 11/11 cases passed
TOTAL: 71 passed, 0 failed
```

Additional checks: `./tests/sanitize.sh` (ASan + UBSan, leak detection disabled because leaks are safe) and `bash selfhost/build.sh` (self-hosted compiler stage2/stage3 fixed point, byte-identical C output).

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
| `tests/conformance/UnsafeFfi.crips` | 1 | `extern "c"` declaration, `unsafe-cane` and `unsafe` block checking (FFI call exercised natively in `examples/ffi_abs.crips`) |
| `tests/conformance/Stdlib.crips` | 3 | `lib/Math.crips`, `lib/TextUtil.crips`, `lib/Json.crips` via `use` |
| `tests/conformance/StdlibExtra.crips` | 6 | `Result`, `Csv`, `Path`, `Collections`, `Random`, `Http` sets |
| `tests/conformance/ReaderTests.crips` | 3 | In-language reader: `tokenize`, `parse-all`, `render` (`lib/Reader.crips`) |

Total: 58 tests across 15 test-bearing sets, plus the helper set `Helper.crips` (18 sets total).
Examples are verified natively (and via interpreter where useful):

```sh
compiler/target/debug/crips run examples/word_count.crips
compiler/target/debug/crips run examples/macros.crips
compiler/target/debug/crips run examples/stacks.crips
compiler/target/debug/crips run examples/ffi_abs.crips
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

## Known gaps / native caveats

- Dynamic dispatch (`(any Contract)`) and pthread `spawn`/`await` work in the native backend for
  concrete implementations; dynamic dispatch boxes a concrete value on coercion (view-style methods
  work; edit-through-Any does not write back). Generic impls are not dynamically dispatched.
- Structured task scope does not auto-join un-awaited tasks yet.
- No automatic deterministic drop/`Release` freeing exists yet; memory leaks are safe per plan.
  ASan/UBSan with leak detection disabled passes (`tests/sanitize.sh`).
- FFI externs use asm-aliased declarations so symbols like `abs` do not clash with libc headers;
  callers must still choose ABI-compatible types (e.g., `I32` for libc `abs`).
- Native backend emits C11 + clang/LLVM rather than textual LLVM IR; full compiler is Rust, reader
  bootstrap is in crips (`lib/Reader.crips`).
