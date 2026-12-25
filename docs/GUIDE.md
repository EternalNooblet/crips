# crips User Guide

crips is a statically typed S-expression language with native compilation, ownership/borrow
checking, pattern matching, contracts, generics, hygienic compile-time macros, and structured tasks.

**Reference docs:** `docs/SPEC.md` (implemented language specification and
known limits), `docs/SAFETY.md` (engineering safety case, assumptions, evidence,
remaining limitations), `docs/PARITY.md` (test coverage/parity matrix), and
`docs/CONFORMANCE.md` (test inventory).

## Build

```sh
cd compiler
cargo build --release      # compiler/target/release/crips
cargo build                # compiler/target/debug/crips
```

Native execution (`crips run`, `crips build`) uses `clang` (plus `lld` and `-lm`);
`crips run --interp` and `crips test` use the interpreter. Sets are found from the entry file's
directory, `$CRIPS_HOME/lib`, the current project's `lib/`, and the repo `lib/`.

## CLI commands

| Command | Purpose |
|---|---|
| `crips check <file.crips>` | Parse, expand macros, type/contract check, ownership check |
| `crips test <file.crips>` | Run `(test "name" body...)` forms in the interpreter |
| `crips run [--interp] [--sanitize[=SPEC]] <file.crips> [args...]` | Run `main` natively or in the interpreter |
| `crips build <file.crips> [-o output] [--sanitize[=SPEC]]` | Build a native executable |
| `crips bench <file> [--runs N]` | Native benchmark runner (median/mean/min ms) |
| `crips profile <file> [--runs N]` | Native timing + binary size/section profile |
| `crips version` | Print compiler version |

Native `run`/`build` support `--sanitize` (defaults to `address,undefined`) or
`--sanitize=SPEC`, or the `CRIPS_SANITIZE` environment variable (a flag overrides
the environment). SPEC accepts comma-separated `address`/`asan`,
`undefined`/`ubsan`, `thread`/`tsan`, `leak`, or `off`/`none`/`0` (plus aliases
such as `on`, `1`, `asan`, `ubsan`, `tsan`); `thread` cannot be combined with
`address`/`leak`. Sanitized builds keep symbols/unwind info and add
`-fno-omit-frame-pointer -g`; if `undefined` is enabled, recovery is disabled.

## Quick start

```scheme
(set Hello
  (export main)
  (cane main () -> ()
    (println (format "hello crips ~a" (+ 40 2)))))
```

Run with `compiler/target/release/crips run hello.crips` (or `run --interp`).

Examples in `examples/`: `hello.crips`, `bank.crips`, `word_count.crips`, `shapes.crips`,
`macros.crips`, `stacks.crips`, `stdlib_demo.crips`, and `tasks.crips`.

## Syntax cheat sheet

### Sets, exports, imports, constants

```scheme
(set App
  (export Widget add main)
  (use Helper (Widget add base-value))  ; selective import
  (use Helper as H)                     ; alias namespace: (H.add 1), H.Widget
  (const limit 10)
  (const pi-approx Float 3.14)
  (static cached Int (+ 40 2)))
```

A file contains one `(set Name ...)` form (or bare declarations for an implicit fully-exported
`Main`). Top-level forms are declarations. Set exports are explicit; non-exported items are private.
Whole-set `(use Helper)` gives qualified `Helper.name`; selective `(use Helper (x y))` imports
exported names directly.

`const` and `static` initializers are ordinary expressions, not restricted to
compile-time constants. Both are lazily initialized once on first use in both
backends. Native lowers non-literal values to `pthread_once`-guarded
process-lifetime storage and preserves shared handle identity across reads
(`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`); literal primitive `Int`/`Float`/`Bool`/
`Char`/`Unit` values may be inlined as constants. The interpreter memoizes the
first value and deep-copies value containers on reads while preserving shared
handles. Native static storage lives for the process and has no deterministic
exit-time drop; avoid initialization cycles and do not assume compile-time
evaluation.

### Literals and types

Integers (`42`, `-7`, `0xff`, suffixes `u8`/`u32`/`u64`/`i32`...), floats (`1.5`, `f32`), booleans,
text (`"hi"`, escapes `\n`, `\"`, `\u{...}`), chars (`#\a`, `#\newline`), bytes (`#b"raw"`), unit `()`.
Types: `Int` (i64), `Float` (f64), `Bool`, `Char`, `Text`, `Bytes`, `Unit`, `U8..U64`, `I8..I64`,
`F32`, `F64`, `USize`, `(List T)`, `(Box T)`, `(Outcome T E)` (default `E = Problem`), `(Maybe T)`,
`(Range T)`, `(RawPtr T)`/`(Ptr T)`, fixed-size `(Array T N)`, smart pointers/containers
(`Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`/`Map`/`Set`/`Deque`), SIMD families
(`F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` and 256-bit `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32`),
`(view T)`, `(edit T)`, `(take T)`, `(Cane (T) -> R)`, `(any Contract)`.

### Blueprints and patterns

```scheme
(blueprint Point (x Int) (y Int))
(blueprint Shape
  (case Circle (radius Float))
  (case Rect (width Float) (height Float)))
(blueprint (Pair A B) (first A) (second B))
```

Records use field clauses, choices use `case` clauses (never mix). Construct with `(Point 1 2)`,
`(Circle 2.0)`, `(Pair 1 "a")`; destructure with patterns `(Point x y)`, `(Circle r)`, `(Pair a b)`.
Patterns also support `_`, variables, literals, nested constructors, `(or p1 p2)`, and guards
`(pattern (when cond) body...)`. Matching must be exhaustive; unreachable arms are errors.

### Canes, modes, contracts, generics

```scheme
(cane open ((owner (take Text)) (amount Int)) -> Account
  (Account owner amount))

(cane (identity T) ((x (take T))) -> T x)

(contract Show
  (cane show ((self (view Self))) -> Text)
  (cane shout ((self (view Self))) -> Text "!"))  ; default method

(implement Show Point
  (cane show ((self (view Point))) -> Text
    (format "(~a,~a)" (get self x) (get self y))))

(cane (show-all T) ((xs (view (List T)))) -> Text
  (where (Show T))
  ...)
```

`(x T)` is a read-only view for the call (Copy scalars pass by value); `(x (edit T))` is exclusive
mutation of a mutable place; `(x (take T))` moves ownership. `where` bounds require contract
implementations at call sites; generics specialize at compile time. Implementations inherit
contract default methods when omitted.

### Bindings and control flow

```scheme
(let x 1)                    ; immutable
(var n 0)                    ; mutable
(put! n (+ n 1))             ; replace binding
(put! p x 10)                ; edit record field
(get p x)                    ; read field
(if cond a b)                ; Bool condition; branches same type
(do e1 e2)                   ; sequence, last value is result
(while cond body...)
(for x (range 0 10) body...)
(for (Pair a b) (list pair) body...)
(loop (if done (break value) ...))
(continue)
```

`break`/`continue` only work inside loops. `for` accepts ranges, lists, arrays, and custom
`Iterator` implementations and may destructure. Whole-binding `put!` re-initializes a moved
binding and re-arms its cleanup/drop guard.

### Outcome and `?`

```scheme
(cane withdraw ((a (edit Account)) (amount Int)) -> (Outcome Int)
  (if (>= (get a balance) amount)
      (do (put! a balance (- (get a balance) amount))
          (Ok (get a balance)))
      (Err (problem "insufficient" amount))))

(cane spend ((a (edit Account)) (amount Int)) -> (Outcome Text)
  (let left (? (withdraw a amount)))
  (Ok (format "left ~a" left)))
```

`Outcome T E` has `Ok`/`Err`, defaulting `E` to `Problem` (`code`, `message`, `context`).
`(problem "msg" extra...)` creates a `Problem`; `(with-context p "note")` adds context.
`(? expr)` unwraps `Ok` or returns `Err` from the enclosing cane; a `Text` error converts to
`Problem` when the enclosing cane returns `(Outcome T Problem)`. Custom error
conversions via a contract named `Error-From` are only a checker hook and are
not implemented in the backends yet (`docs/SPEC.md` §13.2).

### Closures and first-class canes

```scheme
(let inc (cane ((x Int)) -> Int (+ x 1)))
(cane adder ((n Int)) -> (Cane (Int) -> Int)
  (cane ((x Int)) -> Int (+ x n)))
(cane apply ((f (view (Cane (Int) -> Int))) (x Int)) -> Int (f x))
```

Named canes are values too: `(let g add1)` then `(g 5)` or `(apply add1 5)`. Closures capture
outer bindings. Outer mutable `var` bindings referenced by a closure are shared
through refcounted mutable cells: mutations through `put!` are visible to the
outer binding and to every other closure sharing the capture (including nested,
returned, and spawned closures), and native cells use a recursive mutex so
whole-variable `put!` updates are atomic across tasks. Shared cell cleanup drops
the final value once when the last closure/owner is gone. Immutable `let`
captures remain snapshots/cloned values in native code and are never promoted
to mutable cells. Closure-returned views and stored/aggregate views are
validated by the borrow checker: returning a view of a local or `take`
parameter from a closure and storing such a root in a blueprint field are
rejected with diagnostics, while valid view parameters, stored view fields,
closure-captured views, and view-returning closure fields lower and run
consistently in both backends (`ViewClosureFields`). The checker remains
approximate in some NLL/path/alias cases (`docs/SPEC.md` §11.3).

### Macros

```scheme
(macro twice (expr)
  `(do (let tmp ,expr) (+ tmp tmp)))
(macro make-list3 (a b c)
  (let xs (list a b c) `(list ,@xs)))
```

Quote/quasiquote sugar: `'x`, `` `x ``, `,x`, `,@xs`. Pure macro-evaluator helpers include
`quote`, `quasiquote`, `list`, `cons`, `car`/`cdr`, `append`, `len`, `empty?`, `symbol?`, `number?`,
`text?`, `atom?`, `to-text`, `from-text`, `concat`, `gensym`, `if`, `let`, `begin`/`do`, `and`/`or`/`not`,
arithmetic/comparison, and `error`. Expansion is fuel-limited (100,000 steps
per expansion, depth 128). Binders introduced by a template are
alpha-renamed, so a macro `let` cannot capture a user variable of the same name.
Hygiene is binder hygiene only: free identifiers introduced by a template keep
their spelling and resolve at the use site; typed template `let`/`var` forms
are not renamed by all sequence paths (`docs/SPEC.md` §10.2).

### Ownership, `Copy`, and deterministic `Release`

- Owned bindings are released in reverse declaration order at scope/function exit; record and chosen-case fields release in declaration order.
- Replacement with `put!` evaluates the new value, releases the old value, then stores the new one.
- `take` parameters transfer ownership to the callee; returning or moving a local disables the source binding's cleanup.
- Loop move analysis runs a repeated-iteration fixed point over body fallthrough, `continue`, `break`, and the loop condition: moving a non-`Copy` binding to `take` in a loop without reinitializing it is rejected (`LoopMoves`, compile-fail `loop_move_*`).
- Whole-binding `put!` re-arms the cleanup/drop guard after a move or replacement.
- `Release` canes must have signature `((self (edit Self))) -> ()` and are infallible; `Copy` blueprints cannot contain non-Copy fields or implement `Release`.
- Native lowering frees deterministic `List` backing arrays (recursively), `Bytes` buffers, `Array` storage (recursively), and `Box` allocations; interpreter release calls mirror these observable cleanup orders. A runtime allocation registry tracks Text/temporary allocations and closure environments (with generated capture destructors) and reclaims them at runtime cleanup; immutable captures are cloned to avoid double drops, while captured mutable `var`s use refcounted locked cells whose final release drops the stored value once.

### Tasks

```scheme
(let task (spawn (cane () -> Int 42)))
(let value (await task))
```

`spawn` takes a zero-argument cane and returns a `Task`; `await` obtains the result. Captures obey
`Transfer`/`Share` (including captures that only appear as `put!` targets). Native tasks run as
stackful coroutines on a work-stealing worker pool; `await` and async I/O waits suspend the
coroutine instead of blocking the worker thread. Synchronous blocking file/network calls execute
on a dedicated blocking pool. Structured task scopes auto-join every task spawned in the scope at
scope exit (including returns/breaks), and copied `Task` handles share one runtime task core.
The interpreter executes eagerly.

Language-level task cancellation propagation at `await` is not implemented:
cancellation is available through `Concurrency`'s `CancellationToken` and
`Async` job `job-cancel`/timeout APIs, observed explicitly by callers. Native
async file/TCP/UDP helpers use cancellation-aware cooperative nonblocking/poll
waits and unwind/release helper pool slots promptly on cancellation/deadline.
DNS/hostname lookups run on an owned joined resolver pool (`CRIPS_DNS_WORKERS`
default 4, max 16); abandoned requests are reaped, and resolver workers join at
shutdown (no detached helpers). An OS `getaddrinfo` already in progress remains
uninterruptible while its abandoned result is discarded. The interpreter
emulates async file jobs only; async UDP/DNS/TCP are native-only. See
`docs/SPEC.md` §12.4 and `docs/HANDOFF.md`.

### Arithmetic and floats

Integer `+ - * / %` and unary `-` are checked for width overflow in both
backends; division/modulo by zero trap with distinct diagnostics. For signed
`MIN / -1`, division traps `integer overflow` (all widths), while `% MIN -1`
returns `0` without undefined behaviour. Float division follows IEEE-754 in
both backends (`inf`, `-inf`, `NaN` rather than a zero-division trap).
Unsafe `unchecked-*` operations bypass these checks. See
`tests/conformance/ArithmeticStatic.crips` and the arithmetic `native_fail`
cases.

### Unsafe

```scheme
(unsafe-cane raw-add-one ((x Int)) -> Int
  (+ x 1))

(cane safe-add-one ((x Int)) -> Int
  (unsafe (raw-add-one x)))
```

Calling `unsafe-cane`s requires `unsafe` or an `unsafe-cane` body. The same unsafe context
exposes raw pointers `(RawPtr T)` / `(Ptr T)`, pointer operations (`ptr-null`, `ptr-from-int`,
`ptr-to-int`, `ptr-add`, `ptr-sub`, `ptr-offset`, `ptr-diff`, `ptr-eq?`, `ptr-read`,
`ptr-write!`, `ptr-copy!`, `ptr-addr`, `ptr-cast`), manual memory (`alloc`, `realloc`,
`dealloc`), unchecked arithmetic/casts/indexing (`unchecked-add/sub/mul/div/rem/neg`,
`unchecked-at`, `unchecked-set-at!`, `unchecked-u8`/`i8`/... casts), structured
inline `asm` with `(out "=r" place)`, `(in "r" expr)`, `(in-out "+r" place)`,
and `(clobber "cc")` clauses, and target intrinsics (`popcount`, `clz`, `ctz`,
`byte-swap`, `fence`). Templates reference operands with `%N` and literal `%`
with `%%`; constraints and output places are validated, and output operands
must be mutable scalar places. The interpreter emulates common integer asm
instructions (`mov`/`add`/`sub`/`imul`/`xor`/`and`/`or`/`shl`/`shr`/`inc`/`dec`/
`neg`/`nop`) over declared operands and rejects other instructions/templates as
native-only. Arbitrary `extern` canes are native-only beyond the interpreter's
runtime whitelist; aggregate pointer reads/writes are unsupported in the
interpreter.

### Iterator contract

`Prelude` declares `(Iterator T)` with `next ((self (edit Self))) -> (Maybe T)`. A blueprint
implementing `Iterator` can be consumed with `for`:

```scheme
(blueprint Countdown (n Int))
(implement Iterator Countdown
  (cane next ((self (edit Countdown))) -> (Maybe Int)
    (let n (get self n))
    (if (<= n 0) (None) (do (put! self n (- n 1)) (Some n)))))
```

### Smart pointers, collections, SIMD and concurrency additions

- Compiler-native generic `Rc<T>`, `Arc<T>`, `Weak<T>`, `Cell<T>`, `RefCell<T>`, `Arena<T>`:
  `rc-new`, `arc-new`, `rc-clone`, `arc-clone`, `rc-get`, `arc-get`, `rc-strong-count`,
  `arc-strong-count`, `rc-downgrade`, `arc-downgrade`, `rc-upgrade`, `arc-upgrade`,
  `weak-strong-count`, `weak-weak-count`; `cell-new`/`cell-get`/`cell-set!`;
  `refcell-new`/`refcell-get`/`refcell-set!` plus borrow/release canes; `arena-new`,
  `arena-push!`, `arena-get`, `arena-set!` (returns `Bool`: true in bounds, false
  out of bounds without writing), `arena-len`, `arena-clear!`. `clone` on
  `Rc`/`Arc`/`Weak` retains the shared handle and increments counts; `clone` on
  `Cell`/`RefCell`/`Arena` makes an independent copy (for `RefCell`, resetting
  borrow flags).
- Fixed-size generic `Array<T, N>`: `(array ...)` literal (infers
  length/element type), `(array-filled N value)`, `array-new` (`N value` or one
  value with length inferred from an annotated `(Array T N)` binding),
  `len`/`array-len`, `empty?`/`array-is-empty?`, `at`/`array-at`,
  `set-at!`/`array-set-at!`, `for` iteration, `clone`, structural equality,
  checked bounds (`unchecked-at`/`unchecked-set-at!` unsafe), and `Release`
  cleanup of elements; `N` is a compile-time non-negative integer literal and
  is part of the type, with no grow/shrink surface.
- Insertion-ordered bucketed hash `Map`/`HashMap`/`OrderedMap` (`map-new`/`Map`,
  `map-put!`, `map-get`, `map-get-or`, `map-contains?`, `map-remove!`, `map-len`,
  `map-clear!`, `map-key-at`, `map-value-at`), `Set`/`HashSet`/`OrderedSet`
  (`set-new`/`Set`, `set-insert!`, `set-contains?`, `set-remove!`, `set-len`,
  `set-clear!`, `set-at`) and `Deque` (`deque-new`/`Deque`,
  `deque-push-front!`, `deque-push-back!`, `deque-pop-front`, `deque-pop-back`,
  `deque-peek-front`, `deque-peek-back`, `deque-len`, `deque-clear!`, `deque-at`,
  `deque-is-empty?`). `Map`/`Set` hash structurally (records/choices/lists/bytes/
  floats/ranges/etc.) and preserve insertion order for positional access; the
  aliases share the same bucketed implementation.
- `lib/Concurrency.crips` adds `CondVar` (`cond-new`, `cond-wait`, `cond-wait-timeout`,
  `cond-notify`, `cond-notify-all`), `Barrier` (`barrier-new`, `barrier-wait`), and explicit
  atomic orderings (`AtomicOrdering` cases `Relaxed`, `Acquire`, `Release`, `AcqRel`, `SeqCst`;
  `atomic-load-ordered`, `atomic-store-ordered!`, `atomic-add-ordered!`, `atomic-cas-ordered!`,
  `atomic-exchange-ordered!`, `atomic-fence`).
- SIMD types `F32x4`/`Vec4f`, `F64x2`/`Vec2d`, `I32x4`/`Vec4i`, `I64x2`, `U8x16`
  plus 256-bit `F32x8`, `F64x4`, `I32x8`, `I64x4`, `U8x32` with constructors,
  `splat-*`, `simd-add/sub/mul/div/neg/sqrt/abs/min/max/fma`, `simd-lane`,
  `simd-set-lane`, `simd-reduce-add`, `simd-dot`. `simd-sqrt` and `simd-fma`
  accept only floating-point SIMD vectors; lane count/types and constant lane
  indices are checked at compile time, with runtime bounds checks for dynamic
  lane indices. Only these families/intrinsics are exposed.
- `lib/Strings.crips` provides text join/split/replace/pad/chars helpers and `StringBuilder`;
  `lib/Parallel.crips` provides task-parallel list reductions/maps; `lib/Allocator.crips` adds
  allocator-aware `BumpList`.
- The library has 30 `.crips` files including `Prelude` (29 standard sets plus
  the prelude; see the set list below). The only contracts declared in `lib/` today
  are `Release`, `Copy`, `Iterator` (`Prelude`) and `Allocator`
  (`lib/Allocator.crips`); broader trait contracts from the plan are not implemented.

## Standard library sets

- `Prelude`: `Outcome`, `Problem`, `Maybe`, `Ordering`, `Release`, `Copy`, `is-ok`, `is-err`, `is-some`, `is-none`.
- `Math`: `clamp`, `square`, `min3`, `max3`, `gcd`.
- `TextUtil`: `repeat`, `join-with`.
- `Json`: `escape`, `unescape`; `JsonParse`: JSON value choices + parser/serializer with `Outcome` errors.
- `Iter`: map/filter/fold/sum/zip/find/any/all/take/drop/flat-map helpers.
- `Unicode`: UTF-8 codepoint helpers, ASCII transforms, reverse/char length.
- `Result`: `unwrap-or`, `map-ok`, `map-err`.
- `Csv`: `split-line`, `split-lines`, `join`.
- `Path`: `basename`, `dirname`, `join`.
- `Collections` and `CollectionsExtra`: sums/max/contains/reverse, sort/dedup/set/map-entry/deque helpers.
- `Bitset`, `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`: bit operations, base64/hex/URL encoding, hashing/map helpers, graph traversals, matrix math, FIFO/deque/stack helpers.
- `Concurrency`: `MutexHandle`, `RwLockHandle`, `AtomicInt`, `CancellationToken`, `ChannelInt`, `ChannelText`, `TcpListener`, `TcpStream` safe wrappers.
- `SmartPointers`: `CellInt`, `RefCellInt`, `RcInt`, `ArcInt`, `WeakInt`, `ArenaInt` handles/canes.
- `Allocator`: `Allocator` contract with `alloc-int`/`alloc-count`/`alloc-reset!` methods and a `BumpArena` implementation.
- `Async`: `AsyncJob` handles for async file/TCP/UDP/DNS operations with status/poll/await/error/result accessors, generation-safe release/slot reuse, cancellation, timeouts, and wrappers.
- `Strings`: text join/split/replace/pad/chars helpers and `StringBuilder`.
- `Parallel`: task-parallel list map/sum/count helpers.
- `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader`: file/line helpers, URL/HTTP helpers, SQL escaping/query builders, LCG random, HTTP request helpers, and in-language S-expression reader.

```scheme
(use Math (clamp gcd))
(use Csv (split-line join))
(use Path (basename dirname))
```

## Native backend vs interpreter

- `crips test` uses the interpreter. `crips run <file>` uses native compilation (generate C, compile with `clang`, execute); add `--interp` to use the interpreter.
- Native supports core canes, records/choices, exhaustive matching, generics, static and dynamic contract dispatch, closures with shared locked mutable captures, macros, loops, lists/bytes/text/arrays, bucketed maps/sets, deterministic `Release`/container cleanup, checked arithmetic and IEEE float division, once-initialized statics/consts, `unsafe` including structured `asm`, and structured `spawn`/`await` tasks with auto-join.
- Native builtins include `text-split`, `parse-int`, `parse-float`, `read-file`, `write-file`.
- Dynamic dispatch through `(any Contract)` boxes concrete values; edit-through-`any` writes back to the originating mutable place; handles returned from functions or captured by closures clear the writeback origin to stay safe (escaped container handles fall back to copy semantics).
- `crips test`/`--interp` runs tasks eagerly; native uses stackful coroutines on a work-stealing pool and joins all spawned tasks when their scope exits.
- Interpreter and native now agree on checked width-aware integer arithmetic (including signed `MIN / -1` and `% MIN -1`), IEEE-754 float division, lazy once-initialized `const`/`static`, mutable closure capture sharing, validated closure/stored views, `Array`/`Map`/`Set`/smart-pointer clone semantics, and the emulated integer `asm` subset.
- Remaining interpreter/native differences (`docs/PARITY.md`): interpreter tasks are
  eager; async UDP/DNS/TCP are native-only (file async is emulated); arbitrary
  `extern` canes are native-only (the interpreter emulates a runtime
  whitelist); aggregate pointer reads/writes are unsupported in the interpreter;
  inline `asm` supports only the emulated integer instruction subset (other
  templates native-only); immutable captures remain snapshots in native code.
  OS `getaddrinfo` remains uninterruptible; DNS resolver workers are owned and
  joined at shutdown.

## Tests

From the repository root run `./tests/run_tests.sh`. It runs all conformance sets via `crips test`,
then all compile-fail cases via `crips check`, prints pass/fail counts, and exits non-zero on failure.
Current verified counts: `51` conformance files, `185` tests, `54` compile-fail
cases (`TOTAL 239 passed, 0 failed`). See `docs/CONFORMANCE.md` for full
inventory coverage details and `docs/PARITY.md` for the full matrix and
remaining-gap audit.

Additional checks: `bash tests/run_native_tests.sh` (default `CRIPS_SANITIZE=address,undefined`
→ `native sanitizer: address,undefined`, `53 passed, 0 failed`: `29` fixture
files plus `12` `native_fail` cases ×2 modes, plus 6 output-checked worker-mode
reruns not counted in the pass total), `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh`
(TSan `53 passed, 0 failed`), `bash selfhost/build.sh` (fixed point), `bash
selfhost/tests/run.sh` (`23` valid, `48` rejected), and
`node benchmarks/measure_crips.mjs --runs 7`. Full sanitizer evidence is in
`docs/SAFETY.md`.

## Current limitations

- Deterministic `Release`/container cleanup covers owned locals, `take` parameters, returns, `put!`, records/choices, `List`/`Box`/`Bytes`/`Text`, compiler-native containers, and refcounted closure environments. Scope temp frames release unadopted temporaries at territorial/block scope. Whole-binding `put!` re-arms cleanup/drop guards.
- Remaining safety/checker limitations (see `docs/SAFETY.md` §6 and
  `docs/PARITY.md` §2): loop-move and closure/stored-view defects from the
  earlier audit are fixed, but the borrow/view checker remains an engineering
  approximation (NLL/path/alias precision, last-use propagation through
  closures/helpers, 64-pass fixed-point cap) rather than a mechanized lattice or
  formal soundness proof; custom `Error-From` is not implemented; orphan/local
  coherence, full generic-overlap checks, associated types, per-field/case
  visibility, and per-field constructor namespaces are absent; macro hygiene is
  binder hygiene only (free template symbols resolve at use sites); `const`/
  `static` are lazy runtime-once values, not compile-time evaluated, with
  process-lifetime native storage and no deterministic exit drop (avoid cycles).
- `Transfer`/`Share` are built-in structural markers, not user-implementable
  contracts. Shared mutable capture cells synchronize whole-variable reads/`put!`
  but not concurrent interior mutation of an enclosing collection; use explicit
  synchronized types for that.
- Dynamic dispatch carries an optional writeback origin only for direct mutable places; a handle that escapes through returns/closures/containers falls back to copy semantics. Generic dynamic dispatch enumerates concrete program types at compile time.
- Structured task auto-join, shared task cores, stackful coroutine suspend/resume, and a work-stealing worker pool are implemented. Async file/TCP/UDP/DNS job handles run over a lazy helper pool with cancellation/deadlines and shrinking slot tables; file/TCP/UDP helpers use cancellation-aware cooperative waits and unwind/release slots, and DNS uses an owned joined resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16; abandoned requests reaped; workers joined; no detached helpers). Language-level task cancellation propagation at `await` is not implemented (library tokens/Async cancel/timeouts only); the interpreter runs tasks eagerly and rejects async UDP/DNS/TCP as native-only. A low-level OS `getaddrinfo` already running remains uninterruptible.
- `Array<T, N>` is a fixed-size generic array with compile-time literal length and no grow/shrink surface; `Map`/`Set` are insertion-ordered bucketed hash tables with structural hashing and the `HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` aliases share that implementation; SIMD covers only the listed 128-bit and 256-bit families (float-only `sqrt`/`fma`, compile-time lane checks where constant); inline `asm` supports structured operand constraints/clobbers (`%N`, `%%`) with the interpreter emulating common integer instructions and rejecting other templates as native-only; `Allocator` is a contract/arena wrapper, not a general allocator ABI; exotic target-specific SIMD/asm intrinsics are not exposed.
- Macros are pure, compile-time, and fuel-limited (no filesystem/network/clock/randomness); hygiene is binder hygiene, not full definition-site resolution.
- Whole-program loading/checking only: no separate-compilation `.cripi` interface files, import cycles are loaded once, no cross-unit PGO. Native backend emits C11 compiled by clang/LLVM. Self-hosting fixed point is verified for the documented selfhost subset (`selfhost/README.md`); export visibility is not enforced there and macro helpers are a subset; it does not cover the full seed surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD.
- Native tests run under ASan+UBSan by default (`tests/run_native_tests.sh`), and `CRIPS_SANITIZE=thread` runs the TSan mode; compiler CLI also accepts `--sanitize[=SPEC]`. Sanitizer evidence is empirical, not a complete formal soundness/1.0 proof.
- The benchmark `matmul` caveat is closed: all five committed current-main workloads beat Blood and Rust (`benchmarks/REPORT.md`).
