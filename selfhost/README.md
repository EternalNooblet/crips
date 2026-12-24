# crips self-hosted compiler

`selfhost/compiler.crips` is the crips compiler written in crips. It compiles a growing subset of crips to C11 and invokes clang. `selfhost/crips_rt.c` is its runtime include (UTF-8 text, checked values, type-erased lists, closures, formatting, threads/tasks, and file/process primitives).

## Bootstrap fixed point

```sh
bash selfhost/build.sh
```

This runs:

1. Rust seed (`compiler/target/release/crips`) compiles `selfhost/compiler.crips` → `build/cripsc1`.
2. `build/cripsc1 selfhost/compiler.crips build/cripsc2`
3. `build/cripsc2 selfhost/compiler.crips build/cripsc3`
4. Verifies `build/cripsc2.c` and `build/cripsc3.c` are byte-identical (stage2 = stage3 fixed point).
5. Benchmarks `build/cripsc2` compiling its own source.

Latest output (`bash selfhost/build.sh`):

```text
stage0: seed -> build/cripsc1
stage1: cripsc1 -> build/cripsc2
stage2: cripsc2 -> build/cripsc3
checking fixed point: build/cripsc2.c == build/cripsc3.c
benchmark: cripsc2 selfhost/compiler.crips -> build/bench
benchmark: 30099 ms (output: build/bench)
FIXED POINT OK: build/cripsc2.c and build/cripsc3.c are byte-identical
```

## Selfhost tests

```sh
bash selfhost/tests/run.sh
```

Runs twenty-four valid programs against expected output and checks that forty-eight invalid programs in `selfhost/tests/bad/` are rejected with diagnostics.

Latest output:

```text
ok loops_demo
ok records_choices_demo
ok import_demo
ok prelude_demo
ok generics_contracts_demo
ok generic_impl_demo
ok closures_demo
ok mutable_closures_demo
ok closure_lifecycle_demo
ok closure_list_ops_demo
ok record_closure_demo
ok shared_tasks_demo
ok task_pool_demo
ok auto_join_demo
ok path_move_demo
ok match_move_demo
ok loop_fixed_point_demo
ok unreachable_early_demo
ok nll_view_demo
ok view_origin_demo
ok closure_view_demo
ok copy_ownership_demo
ok macros_demo
ok ffi_demo
ok reject bad_type.crips
ok reject bad_name.crips
ok reject bad_call.crips
ok reject bad_arity.crips
ok reject bad_arith.crips
ok reject bad_match_bool.crips
ok reject bad_match_choice.crips
ok reject bad_field.crips
ok reject bad_break.crips
ok reject bad_type_name.crips
ok reject bad_generic.crips
ok reject bad_immutable.crips
ok reject bad_missing_contract.crips
ok reject bad_use_after_move.crips
ok reject bad_double_move.crips
ok reject bad_move_let.crips
ok reject bad_move_put.crips
ok reject bad_move_constructor.crips
ok reject bad_double_move_call.crips
ok reject bad_take_param_reuse.crips
ok reject bad_move_view_into_take.crips
ok reject bad_return_view_local.crips
ok reject bad_return_view_take.crips
ok reject bad_copy_noncopy_field.crips
ok reject bad_edit_conflict_live_view.crips
ok reject bad_put_conflict_live_view.crips
ok reject bad_path_move_branch.crips
ok reject bad_loop_move_no_reinit.crips
ok reject bad_loop_break_move.crips
ok reject bad_loop_continue_move.crips
ok reject bad_loop_read_move.crips
ok reject bad_loop_continue_carrier.crips
ok reject bad_loop_nested_carrier.crips
ok reject bad_unreachable_return.crips
ok reject bad_unreachable_break.crips
ok reject bad_unreachable_panic.crips
ok reject bad_unreachable_match_return.crips
ok reject bad_match_move_arm.crips
ok reject bad_match_guard_move.crips
ok reject bad_view_alias_return.crips
ok reject bad_view_expr_return.crips
ok reject bad_view_onward_alias.crips
ok reject bad_view_stored_field.crips
ok reject bad_view_conditional.crips
ok reject bad_view_closure_alias_return.crips
ok reject bad_view_helper_local_return.crips
ok reject bad_view_closure_stored_conflict.crips
ok reject bad_view_region_mismatch.crips
selfhost tests: 24 run, 48 rejected, 0 failed
```

Sanitized/worker checks:

```sh
SELFHOST_TSAN=1 bash selfhost/tests/run_sanitized.sh
```

Latest output:

```text
ok sanitized mutable_closures_demo (workers=1)
ok sanitized mutable_closures_demo (workers=2)
ok sanitized closure_lifecycle_demo (workers=1)
ok sanitized closure_lifecycle_demo (workers=2)
ok sanitized closure_list_ops_demo (workers=1)
ok sanitized closure_list_ops_demo (workers=2)
ok sanitized record_closure_demo (workers=1)
ok sanitized record_closure_demo (workers=2)
ok sanitized shared_tasks_demo (workers=1)
ok sanitized shared_tasks_demo (workers=2)
ok sanitized task_pool_demo (workers=1)
ok sanitized task_pool_demo (workers=2)
ok tsan shared_tasks_demo (workers=1)
ok tsan shared_tasks_demo (workers=2)
ok tsan task_pool_demo (workers=1)
ok tsan task_pool_demo (workers=2)
selfhost sanitized tests: ok
```

## Supported subset (stage1/2/3)

### Program structure, imports, prelude, and FFI
- Bare top-level declarations and `(set Name ...)` wrappers with multiple declarations.
- `(export ...)` clauses are parsed (export visibility is not enforced); `(use Set [selective names] [as Alias])` resolves `Set.crips` relative to the input file, `lib/` next to it, `lib/`, and the current directory. Nested imports are followed and repeated sets are skipped. Aliased references such as `H.add`, `H.Widget`, `H.base-value` are rewritten to unqualified names.
- Built-in prelude declarations are injected automatically: `Problem`, generic `Outcome T (E Problem)`, generic `Maybe T`, and `Ordering` (Less/Equal/Greater). `(use Prelude ...)` is accepted as a no-op.
- `(extern "c" name ((p T)...) -> R)` (ABI string optional) emits an `extern` C prototype and calls the C symbol; `(unsafe ...)` and `(unsafe-cane ...)` are accepted and compiled as normal expressions/definitions. Scalar Int/Float/Bool/Char parameters and returns are passed directly; Text parameters are converted with `crips_to_cstr` (`const char*`) and Text returns with `crips_str_from_cstr_opt`. Lists/blueprints are not supported across the extern boundary.
- Top-level `const` (typed or inferred), records/choices, contracts/implementations, and macros.

### Types, generics, and prelude error handling
- Scalars: `Int`, `Bool`, `Text`, `Char`, `Unit`, `Float`, plus `(List T)` for arbitrary supported element types using a generic runtime `CL_List`.
- Concrete blueprints and generic blueprints `(blueprint (Pair A B) ...)` with parameter defaults, instantiated on demand by compile-time monomorphization. Supports direct type params, `(List T)`, and generic blueprint applications such as `(Pair A B)`.
- Generic canes `(cane (identity T) ...)` / `(cane (make-pair A B) ...)`: monomorphized from call-argument type inference, including generic blueprint parameters; `(where ...)` clauses are accepted and skipped for dispatch. Return-type hints are not used for generic cane inference (type parameters must be inferable from arguments).
- Prelude: `Problem`, `Outcome` (`Ok`/`Err`), `Maybe` (`Some`/`None`), `Ordering`; constructors/patterns; `problem`/`with-context`; `is-ok`/`is-err`/`is-some`/`is-none`; `parse-int`; `(?)` unwrap/propagation with `Text -> Problem` conversion; `Outcome`-returning `main` handling.
- Parameter wrappers `(view T)`, `(take T)`, and `(edit T)`; list and edit parameters use pointer semantics. Typed and untyped `let`/`var`; typed empty `(list)` plus untyped empty-list inference from the enclosing expected return/typed-binding type (allows `examples/stacks.crips`).
- Closure type syntax `(Cane (T...) -> R)` with wrapped parameter types `(Cane ((view T) (edit U)) -> R)`; canonicalized and type-checked.

### Macros and quasiquote
- Top-level `(macro name (params...) body...)` and `syntax` alias; stripped before codegen.
- Token reader supports `'` (quote), `` ` `` (quasiquote), `,` (unquote), and `,@` (unquote-splicing); source forms can also use `(quote ...)`/`(quasiquote ...)`.
- Pure syntax evaluator over token-level values supports `quote`, `quasiquote`, `unquote`, `unquote-splicing`, `if`, `do`/`begin`, `let`, `list`, `cons`, `append`, `len`, integer `+ - * min max`, and `= != < <= > >=` comparisons.
- Hygiene: template-introduced binders from `let`/`var` are alpha-renamed per macro invocation (`name#mN`) without renaming unquoted call-site syntax.
- Compile-time fuel limit (`100000`) and expansion depth limit (`128`) with panics.
- Not supported in macros: `gensym`, text helpers, arbitrary list/atom predicates, nested quasiquote depth handling beyond basic cases, macro-local recursion, or full definition-site resolution for non-binder template symbols.

### Closures and first-class canes
- Anonymous lambda expressions `(cane ((x T)...) -> R body...)`, invoked directly or stored/passed/returned as values.
- Named canes as first-class values, e.g. `(let f add1)`; higher-order calls `(apply-one add1 5)` and `(apply-twice (cane ...) 1)`.
- Immutable captures (`let` values, parameters, list/blueprint values) are copied by snapshot into a heap environment struct (including nested closure captures and multiple captured fields).
- Outer mutable `var` bindings referenced inside a lambda or `spawn` are heap-boxed into shared cells; closures capture the cell with `crips_cell_retain`, so outer code and multiple closures share updates, including returned closures, closures stored in lists, nested closures, and spawned tasks.
- Closure ABI `crips_cl { void* fn; void* env; }`; closure types are checked for parameter count/types and return type. Closure environments are refcounted (`crips_cl_env_alloc` / `crips_cl_retain` / `crips_cl_release`) with generated `__ClEnvDrop` destructors.
- Generated cleanup guards release closure-typed locals and boxed-cell owners at C block/function exit (including loops and returns). Closure variable reads retain; function/closure call arguments are retained by the caller and released after the call; returning/copying closures transfers or retains references correctly. Captured cells and captured closure fields are retained by the environment and released by its destructor. Closure list `at`/`set-at!`/`clear!`/`clone`/`pop!` paths use reference-counted helpers.
- Shared cells use atomic refcounts and a recursive mutex: reads copy under the lock, whole-variable `put!` locks around RHS evaluation and assignment (so `put! count (+ count 1)` is an atomic read-modify-write), and cell release is atomic. Multiple spawned tasks incrementing the same captured `var` are race-free under ASan/UBSan and ThreadSanitizer.
- Blueprints and choices with closure (or nested drop-carrying blueprint) fields get generated `crips_drop_bp_*` destructors, `crips_clone_bp_*` copy helpers, and cleanup-guard types; local record/choice owners release their fields at scope exit, field `put!` drops the old value before replacement, boxed record cells use the blueprint destructor when released, and lambda/spawn captures clone/drop captured records and choices. `record_closure_demo` covers closure fields, choice payloads, nested blueprints, mutable shared captures, boxed records, replacement, and creation/destruction loops.
- Spawn environments are owned by their task: captured closures/cells/records are retained/cloned when the task is created, the thunk result is copied out, and the spawn-env destructor releases captures and frees the environment immediately after the task function returns (`task_pool_demo`, `auto_join_demo`, sanitized/TSan runs).
- Runtime allocations (including closure environments, cells, lists, tasks, and temporary text) are also tracked by an allocation registry; explicit releases unlink/free early, and `crips_runtime_cleanup` at `atexit` frees any remaining retired temporaries, so ASan leak detection passes. A few expression-temporary copies (for example match scrutinee copies and cloned boxed-object field reads) still rely on runtime-exit reclamation rather than a dedicated drop guard.
- `CRIPS_SANITIZE=1` compiles generated programs with ASan/UBSan and `CRIPS_SANITIZE=xthread` with TSan.
- Tasks run on a persistent work-stealing pool (`crips_rt.c`): `CRIPS_WORKERS` accepts 1..16 (default CPU count, capped at 16), each worker owns a deque guarded by its own mutex, the injector queue has its own mutex, workers take LIFO locally and steal FIFO from other workers plus the injector, and awaiting workers help execute queued tasks (including nested spawn/await under `CRIPS_WORKERS=1`). A global condition mutex is used only for idle wakeups, pending-task lifecycle notification, and shutdown drain. `await` joins via the task completion state, results are copied and their buffers freed, pending unawaited tasks are drained at runtime cleanup (structured auto-join), and workers are signaled/joined before the allocation registry is released. `task_pool_demo` stresses nested spawn/await and shared captures under workers=1/2 with ASan/UBSan and TSan.

### Statements, expressions, control flow, contracts, and tasks
- `if`, `do`/`block`, `while`, `loop` with `break`/`break value`/`continue`, `for` over `(range a b)` and lists (variable or record destructuring), expression `return`.
- List literals, records/choices construction, field `(get obj field)`, `(put! x value)`, `(put! obj field value)`.
- `match` with literals, `_`, variables, `(or ...)` literals, records, concrete and generic choice patterns, `(when guard)`, nested patterns; non-exhaustive Bool/choice matches and missing wildcards rejected.
- Contracts: concrete implementations and default methods; generic implementations over generic blueprint types (e.g. `(implement Show (Pair A B) ...)`) via generic cane monomorphization and receiver-family dispatch; generic helper canes with `(where (Contract T))`; compile-time check that implementations provide every non-default contract method.
- `(spawn (cane () -> T body...))` inline zero-parameter lambdas (immutable captures snapshotted/cloned; captured mutable `var`s shared by refcounted locked heap cell; task environment destructed at task completion) and `(await task)`; unawaited spawned tasks are joined before runtime cleanup exits.
- Builtins: `args`, arithmetic/comparisons/boolean/bitwise, `min/max/abs`, `len`/`text-len`, `empty?`, `at`, `set-at!`, `push!`, `pop!`, `clear!`, `clone`, `range`, text operations, `format` (`~a`), `char-code`, `text-from-char`, `int->text`, `float->text`, `to-i64/to-u8/to-f64`, `println`/`eprintln`, `assert`, `panic`, `read-text!`, `write-text!`, `system`, and prelude helpers.

### Ownership, Copy classification, and partial borrow checks
- Static `Copy` classification: scalars (`Int`, `Bool`, `Float`, `Char`), `Text`, `Unit`, `Never`, `Range`, closures/canes, and user blueprints that `(implement Copy T)` when every record/choice field is Copy. Lists, tasks, and plain blueprints are non-Copy. `implement Copy` field validation rejects non-Copy fields.
- Moves are tracked per function/local C name for non-Copy bindings: arguments to `take` parameters (functions and closures), `let`/`var` initialization from a non-Copy variable, `put!` values/field writes, constructors, and list literals mark the source moved. Reading/using a moved binding (including a second take into the same call) rejects with `use of moved value: <name>`; passing a `view`/`edit` parameter into a `take` parameter is rejected (`cannot move a view into take parameter`). Mutable `var` whole-variable `put!` can reinitialize its moved state.
- Path-sensitive `if`/`else`: branches compile from the same pre-branch move and edit state; after the `if`, state is merged from fallthrough branches only (`Never` branches from `return`/`panic`/`break`/`continue` are excluded). Mutually exclusive branch use is accepted, one-branch move followed by use is rejected (`bad_path_move_branch`), and move-then-reinitialize in both branches leaves the binding usable (`path_move_demo`, `match_move_demo`).
- `match` arms each start from the pre-match move/edit state; final states of all fallthrough arms are merged (including guarded arms conservatively, with `Never` arms such as panic/return excluded). Mutually exclusive arm moves and all-arm reinit are accepted (`match_move_demo`), while one-arm/guard moves used after or in another path reject (`bad_match_move_arm`, `bad_match_guard_move`).
- Loops (`while`, `loop`, `for` range/list) snapshot pre-loop state, record exit move/edit states at `break` and `continue` statements (including `break` values), and merge pre-loop, body-fallthrough, break, and continue states; a `loop` with no reachable break exits with only break-path state. Loop move analysis then runs a repeated-iteration fixed point over the loop header/body using an isolated analysis compilation: each iteration starts from the base state plus all previously discovered back-edge (fallthrough/continue) moved states, re-parsing the `while` condition and body until the carried moved set stops growing. Reads that would see a carried moved value reject as `use of moved value: <name>` (`bad_loop_read_move`, `bad_loop_continue_carrier`, `bad_loop_nested_carrier`); reinitializing before the next read (`reinit-read`) or before loop end (`reinit-end`) is accepted with `loop`/nested/`for` coverage (`loop_fixed_point_demo`, `path_move_demo`, `match_move_demo`).
- Termination and unreachable trailing code: termination is detected from expression/statement semantics (`return`, `break`, `continue`, `panic`, an `if` whose branches are both `Never`, and a `match` whose arms are all `Never`), propagated through `do`/`block` and function/lambda/spawn/loop bodies. Trailing statements or expressions after a terminator are rejected with the clean diagnostic `unreachable code after terminator` (`bad_unreachable_return`, `bad_unreachable_break`, `bad_unreachable_panic`, `bad_unreachable_match_return`); early-return branches whose other path remains reachable keep analyzing trailing code (`unreachable_early_demo`).
- Mutability checks: `put!` on immutable `let` (and immutable captured lets) is rejected; `var`, boxed mutable vars, and `edit` parameters remain mutable.
- View-origin analysis: canes declared `(view T)` register view-return metadata and, once a cane body is compiled, the exact returning parameter indices (`@viewretparams`) so later calls propagate only those argument origins (falling back to all arguments for forward/unknown calls). Local bindings propagate view roots through direct alias copies, onward `view-of`/view-return calls, nested view-return expressions, blueprint/choice constructors containing view arguments, and `(get box field)` from view-rooted containers only when the binding type can hold a view (blueprints, closures, lists); `(view T)` returns and `return` statements reject locals and `take` parameters through aliases and view expressions (`bad_view_alias_return`, `bad_view_expr_return`, `bad_return_view_take`); returning view/edit parameter origins is accepted (`view_origin_demo`).
- Closure view origins and stored closures: lambda literals record closure-return descriptors for final expressions (parameter-origin `P|idx`, captured outer-root `R|root`, and closure-local `L|name` markers) plus captured view-holding roots, and bindings inherit them. View-returning closures work when invoked directly, through aliases, through record fields (`ClosureHolder`), and through list elements (`closure_view_demo`); view-returning closure fields declared in blueprints also propagate `(view ...)` return metadata to calls; helper canes/aliases returning views propagate exact or fallback origins so locals/take params are rejected (`bad_view_helper_local_return`, `bad_view_closure_alias_return`, `bad_view_region_mismatch`). View-holding closures capture their view roots and participate in edit-conflict checks when called or read (`bad_view_closure_stored_conflict`); NLL last-use allows edits after the closure/view is no longer used (`closure_view_demo` nll/stored cases).
- NLL-style edit conflicts: edits (`put!` whole/field or passing a root to an `edit` parameter) mark path-local edited-root state instead of deciding from token text; alias binds are checked when actually used. `if`/`match`/loop path merging keeps edited state only on reachable paths, so using a view before its last use allows edits (`nll_view_demo`), an edit in one branch does not block a view use only in the other branch (`view_origin_demo` cond-nll), and field names/shadowed text no longer count as uses. A view use on a path after an edit rejects with `cannot edit <root> while view <alias> is live` (`bad_edit_conflict_live_view`, `bad_put_conflict_live_view`, `bad_view_onward_alias`, `bad_view_stored_field`, `bad_view_conditional`).
- Not implemented: exact region schemes/polymorphic lifetime parameters and cross-iteration view-edit fixed points in loops; closure origin descriptors generated from final expressions (explicit `return` statements in closures fall back to argument-origin propagation rather than a per-parameter closure descriptor); closure fields inside choice patterns/generic template fields; constant-true loop termination inference beyond expression-level `Never`; drop guards for every expression temporary/container element; and full `where` constraint solving.

### Basic diagnostics
- Unknown variable/function/type/field/constructor, generic inference failures, wrong function/constructor/closure/case/extern argument counts.
- Type mismatches in bindings, assignments, calls, returns, `if` branches, conditions, arithmetic/comparisons, list elements, closure calls, and generic unification.
- Duplicate blueprints/fields/cases, non-exhaustive Bool/choice matches, `break`/`continue` outside loops, `break value` outside `loop`.
- Missing contract methods and unknown contracts; `put!` on immutable `let` bindings (edit parameters and `var` bindings are mutable).
- Move diagnostics (`use of moved value`, double-move, move of view into `take`, match/loop/break path and repeated-iteration fixed-point moves), unreachable-code diagnostics, Copy blueprint field validation, alias/expression/closure/return-statement view escapes, and path-aware view/edit conflict diagnostics.
- Diagnostics are emitted by the compiler as `panic: <message>` with nonzero exit; invalid tests match the message text.

## CLI

```text
cripsc <input.crips> <output-binary>
```

Emits `<output>.c` and runs:

```text
clang -std=gnu11 -O2 -w -I selfhost -o <output> <output>.c -lm -pthread
```

With `CRIPS_SANITIZE=1` it compiles with `-O1 -g -fsanitize=address,undefined -fno-omit-frame-pointer -fno-sanitize-recover=all`; with `CRIPS_SANITIZE=xthread` it uses `-fsanitize=thread`. The generated runtime honors `CRIPS_WORKERS` (1..16, default CPU count) with a persistent work-stealing task pool, per-worker-mutex deques, joining-worker help, and worker shutdown at exit.

## Example evidence

All repository examples compile and run with `build/cripsc2`:

```text
examples/bank.crips       -> left 70
examples/ffi_abs.crips    -> abs(-42) = 42
                             abs(7) = 7
examples/hello.crips      -> hello crips 42
examples/macros.crips     -> macros ok
examples/shapes.crips     -> circle r=2 => area 12
                             rect 3 x 4 => area 12
examples/stacks.crips     -> count: 4
                             first: 4
                             word: gamma
examples/stdlib_demo.crips -> clamp=10 gcd=6
                              haha, done
                              a\"b\\c
examples/tasks.crips      -> t1=11 t2=42
examples/word_count.crips -> words: 4
```

## Not yet in the self-hosted compiler

Full region/borrow checking beyond the documented path-local move/edit model (exact region schemes/lifetimes, cross-iteration view-edit fixed points, loop move fixed point is a conservative may-analysis over repeated body compilation rather than full SSA/CFG blocks, closure origin descriptors from final expressions rather than every explicit `return` path, and closures stored in choices/generic template fields), drop guards for every expression temporary and container element (match scrutinees, boxed-record field reads, and nested blueprint lists still rely on runtime-exit cleanup for leftover clones), shared-cell blocking/fairness beyond mutex mutual exclusion, lock-free scheduler deques (deques are per-worker-mutex with a global condition/lifecycle mutex), macro operations beyond the documented pure evaluator subset and full macro hygiene for non-binder symbols, generic `implement` over container types like `List<T>` (blueprint families are supported; generic `Copy` soundness for non-Copy type arguments is not fully solved), generic cane inference relying only on expected return type, FFI struct/list marshalling, bytes/array/map/set/box types, and full `where` bound solving. Those remain in the Rust seed compiler; the self-hosted compiler is the bootstrap proof and the base for migrating the full front end.
