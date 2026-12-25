# crips User Guide

crips is a statically typed S-expression language with native compilation, ownership/borrow
checking, pattern matching, contracts, generics, hygienic compile-time macros, and structured tasks.

**Reference docs:** `docs/SPEC.md` (implemented language specification and
known limits), `docs/SAFETY.md` (safety case, assumptions, evidence, open
gaps), `docs/PARITY.md` (test coverage/parity matrix), and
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

Sanitizer builds can be requested with `--sanitize` (ASan+UBSan),
`--sanitize=thread` (TSan), `--sanitize=undefined` (UBSan), or
`--sanitize=none`, or by setting `CRIPS_SANITIZE` (`1`/`asan`/`address,undefined`,
`ubsan`/`undefined`, `thread`/`tsan`, `none`/`0`). Sanitizer flags go through
the normal `clang -flto -fuse-ld=lld -pthread` link path; invalid or incompatible
combinations (for example address+thread) are CLI errors.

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
  (const pi-approx Float 3.14))
```

A file contains one `(set Name ...)` form (or bare declarations for an implicit fully-exported
`Main`). Top-level forms are declarations. Set exports are explicit; non-exported items are private.
Whole-set `(use Helper)` gives qualified `Helper.name`; selective `(use Helper (x y))` imports
exported names directly.

### Literals and types

Integers (`42`, `-7`, `0xff`, suffixes `u8`/`u32`/`u64`/`i32`...), floats (`1.5`, `f32`), booleans,
text (`"hi"`, escapes `\n`, `\"`, `\u{...}`), chars (`#\a`, `#\newline`), bytes (`#b"raw"`), unit `()`.
Types: `Int` (i64), `Float` (f64), `Bool`, `Char`, `Text`, `Bytes`, `Unit`, `U8..U64`, `I8..I64`,
`F32`, `F64`, `USize`, `(List T)`, `(Box T)`, `(Outcome T E)` (default `E = Problem`), `(Maybe T)`,
`(Range T)`, `(view T)`, `(edit T)`, `(take T)`, `(Cane (T) -> R)`, `(any Contract)`.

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

`break`/`continue` only work inside loops. `for` accepts ranges and lists and may destructure.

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
outer bindings. In the seed implementation, native closures capture snapshots
of free variables while interpreter closures share environment cells, so
mutating an outer `var` from inside a closure is not portable/consistent yet;
closure-returned views and mutable captures are open parity gaps
(`docs/PARITY.md`). The selfhost compiler has its own shared-cell closure
implementation.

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
- `Release` canes must have signature `((self (edit Self))) -> ()` and are infallible; `Copy` blueprints cannot contain non-Copy fields or implement `Release`.
- Native lowering frees deterministic `List` backing arrays (recursively), `Bytes` buffers, and `Box` allocations; interpreter release calls mirror these observable cleanup orders. A runtime allocation registry tracks Text/temporary allocations and closure environments (with generated capture destructors) and reclaims them at runtime cleanup; captured owning values are cloned to avoid double drops.

### Tasks

```scheme
(let task (spawn (cane () -> Int 42)))
(let value (await task))
```

`spawn` takes a zero-argument cane and returns a `Task`; `await` obtains the result. Captures obey
`Transfer`/`Share`. Native tasks run as stackful coroutines on a work-stealing worker pool; `await`
and async I/O waits suspend the coroutine instead of blocking the worker thread. Synchronous
blocking file/network calls execute on a dedicated blocking pool. Structured task scopes auto-join
every task spawned in the scope at scope exit (including returns/breaks), and copied `Task` handles
share one runtime task core. The interpreter executes eagerly.

Language-level task cancellation propagation is not implemented: cancellation
is available through `Concurrency`'s `CancellationToken` and `Async` job
`job-cancel`/timeout APIs, observed explicitly by callers. Async file/DNS/TCP/
UDP helper cancellation/deadline returns to the caller without waiting for the
underlying helper blocking call to finish; see `docs/SPEC.md` §12.4 and
`docs/HANDOFF.md`.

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
`unchecked-at`, `unchecked-set-at!`, `unchecked-u8`/`i8`/... casts), structured `asm` templates
with `(out ...)`/`(in ...)`/`(in-out ...)`/`(clobber ...)` operands (checker-validated; interpreter
models a scalar subset), and target intrinsics (`popcount`, `clz`, `ctz`, `byte-swap`, `fence`).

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

- Compiler-native generic `Rc<T>`, `Arc<T>`, `Weak<T>`, `Cell<T>`, `RefCell<T>`, `Arena<T>`, and fixed-size `Array<T,N>`:
  `rc-new`, `arc-new`, `Rc`/`Arc`, `rc-clone`, `arc-clone`, `rc-get`, `arc-get`, `rc-strong-count`,
  `arc-strong-count`, `rc-downgrade`, `arc-downgrade`, `rc-upgrade`, `arc-upgrade`,
  `weak-strong-count`, `weak-weak-count`; `cell-new`/`cell-get`/`cell-set!`;
  `refcell-new`/`refcell-get`/`refcell-set!` plus borrow/release canes; `arena-new`,
  `arena-push!`, `arena-get`, `arena-set!`, `arena-len`, `arena-clear!`. `clone` of a
  `Cell`/`RefCell`/`Arena` makes an independent copy (matching native), while cloning
  `Rc`/`Arc`/`Weak` increments the shared/weak count. Fixed-size arrays use
  `(array ...)`, `array-new`, `array-filled`, `at`/`array-at`, `set-at!`/`array-set-at!`,
  `len`/`array-len`, iteration, and `array-is-empty?`.
- Bucketed insertion-order `Map`/`HashMap`/`OrderedMap` (`map-new`/`Map`, `map-put!`, `map-get`,
  `map-get-or`, `map-contains?`, `map-remove!`, `map-len`, `map-clear!`, `map-key-at`,
  `map-value-at`), `Set`/`HashSet`/`OrderedSet` (`set-new`/`Set`, `set-insert!`, `set-contains?`,
  `set-remove!`, `set-len`, `set-clear!`, `set-at`) and `Deque` (`deque-new`/`Deque`,
  `deque-push-front!`, `deque-push-back!`, `deque-pop-front`, `deque-pop-back`,
  `deque-peek-front`, `deque-peek-back`, `deque-len`, `deque-clear!`, `deque-at`,
  `deque-is-empty?`). Structural keys are hashed/compared; insertion order is preserved
  across update/removal/clear and aliases share the same bucketed semantics.
- `lib/Concurrency.crips` adds `CondVar` (`cond-new`, `cond-wait`, `cond-wait-timeout`,
  `cond-notify`, `cond-notify-all`), `Barrier` (`barrier-new`, `barrier-wait`), and explicit
  atomic orderings (`AtomicOrdering` cases `Relaxed`, `Acquire`, `Release`, `AcqRel`, `SeqCst`;
  `atomic-load-ordered`, `atomic-store-ordered!`, `atomic-add-ordered!`, `atomic-cas-ordered!`,
  `atomic-exchange-ordered!`, `atomic-fence`).
- SIMD types `F32x4`/`Vec4f`, `F64x2`/`Vec2d`, `I32x4`/`Vec4i`, `I64x2`, `U8x16` plus 256-bit
  `F32x8`, `F64x4`, `I32x8`, `I64x4`, `U8x32` with constructors, `splat-*`,
  `simd-add/sub/mul/div/neg/sqrt/abs/min/max/fma`, `simd-lane`, `simd-set-lane`,
  `simd-reduce-add`, `simd-dot`.
- Inline `asm` supports structured `(out "=r" place)`, `(in "r" value)`,
  `(in-out "+r" place)`, and `(clobber "cc")` clauses with checker validation; the
  interpreter models a subset of scalar instructions and rejects unsupported forms as
  native-only.
- `lib/Strings.crips` provides text join/split/replace/pad/chars helpers and `StringBuilder`;
  `lib/Parallel.crips` provides task-parallel list reductions/maps; `lib/Allocator.crips` adds
  allocator-aware `BumpList`.
- The library has 30 `.crips` files including `Prelude` (29 standard sets plus
  the prelude; add `Strings` and `Parallel` to the set list below). The only
  contracts declared in `lib/` today are `Release`, `Copy`, `Iterator`
  (`Prelude`) and `Allocator` (`lib/Allocator.crips`); broader trait contracts
  from the plan are not implemented.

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
- `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader`: file/line helpers, URL/HTTP helpers, SQL escaping/query builders, LCG random, HTTP request helpers, and in-language S-expression reader.

```scheme
(use Math (clamp gcd))
(use Csv (split-line join))
(use Path (basename dirname))
```

## Native backend vs interpreter

- `crips test` uses the interpreter. `crips run <file>` uses native compilation (generate C, compile with `clang`, execute); add `--interp` to use the interpreter.
- Native supports core canes, records/choices, exhaustive matching, generics, static and dynamic contract dispatch, closures, macros, loops, lists/bytes/text, deterministic `Release`/container cleanup, `unsafe`, and structured `spawn`/`await` tasks with auto-join.
- Native builtins include `text-split`, `parse-int`, `parse-float`, `read-file`, `write-file`.
- Dynamic dispatch through `(any Contract)` boxes concrete values; edit-through-`any` writes back to the originating mutable place; handles returned from functions or captured by closures clear the writeback origin to stay safe.
- `crips test`/`--interp` runs tasks eagerly; native uses stackful coroutines on a work-stealing pool and joins all spawned tasks when their scope exits.
- Known interpreter/native differences (`docs/PARITY.md`): interpreter tasks are
  eager; async UDP/DNS/TCP are native-only (file async is emulated); arbitrary
  `extern` canes are native-only (the interpreter emulates a runtime
  whitelist); aggregate pointer reads/writes are unsupported in the interpreter;
  mutable closure captures, `static` initialization identity, float division by
  zero, and integer overflow/`INT_MIN / -1` handling differ or have gaps. Native
  fixtures default to ASan+UBSan instrumentation (`CRIPS_SANITIZE=none` opts
  out), and `CRIPS_SANITIZE=thread` runs a TSan mode; ASan warns about
  `makecontext/swapcontext` and TSan lacks coroutine fiber annotations, so
  concurrency results remain empirical.

## Tests

From the repository root run `./tests/run_tests.sh`. It runs all conformance sets via `crips test`,
then all compile-fail cases via `crips check`, prints pass/fail counts, and exits non-zero on failure.
Current verified counts: `47` conformance files, `163` tests, `41` compile-fail
cases (`204 passed, 0 failed`). See `docs/CONFORMANCE.md` for coverage details
and `docs/PARITY.md` for the full matrix and parity-gap audit.

Additional checks: `bash tests/run_native_tests.sh` (`30 passed, 0 failed` for 24
native fixtures plus 3 `native_fail` files checked in native/interpreter modes;
6 extra output-checked reruns; ASan+UBSan by default),
`CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` (same suite under TSan),
`bash selfhost/build.sh` (fixed point), `bash selfhost/tests/run.sh` (`23`
valid, `48` rejected), and `node benchmarks/measure_crips.mjs --runs 7`.
Sanitizer evidence, caveats, and open defects are in `docs/SAFETY.md`.

## Current limitations

- Deterministic `Release`/container cleanup covers owned locals, `take` parameters, returns, `put!`, records/choices, `List`/`Box`/`Bytes`/`Text`, compiler-native containers, and refcounted closure environments. Scope temp frames release unadopted temporaries at territorial/block scope.
- **Open safety/checker gaps (see `docs/SAFETY.md` §6 and `docs/PARITY.md`):**
  the seed borrow checker does not run a repeated-iteration loop-move fixed
  point, so a `take` move in a loop without reinitialization passes `crips
  check` and can use-after-free/double-drop natively; closure-returned views and
  aggregate-stored views are only partially checked (native lowering may fail
  at clang for check-accepted patterns); mutable closure captures differ
  between seed backends; interpreter binary integer overflow is unchecked and
  native `/` lacks an `INT_MIN / -1` trap; `const`/`static` native accessors
  re-evaluate per use while the interpreter memoizes; custom `Error-From` is
  not implemented.
- Dynamic dispatch carries an optional writeback origin only for direct mutable places; a handle that escapes through containers/lists beyond return/closure clearing falls back to copy semantics. Generic dynamic dispatch enumerates concrete program types at compile time.
- Structured task auto-join, shared task cores, stackful coroutine suspend/resume, and a work-stealing worker pool are implemented. Async file/TCP/UDP/DNS job handles run over a lazy helper pool; file/TCP/UDP use nonblocking cancellation/deadline-aware slices and DNS uses an owned refcounted resolver pool; released async slot tables shrink. Language-level task cancellation propagation is not implemented (library tokens/Async cancel/timeouts only); the interpreter runs tasks eagerly and rejects async UDP/DNS/TCP as native-only.
- `Map`/`Set` are bucketed hash tables with structural hash/equality and deterministic insertion-order traversal; `HashMap`/`HashSet`/`OrderedMap`/`OrderedSet` are aliases of the same semantics. Fixed-size `Array<T,N>` is implemented (`N` is a literal length); SIMD covers the listed 128-bit and 256-bit families; structured `asm` operands/clobbers are validated (interpreter models a scalar subset and rejects other forms as native-only). `matmul` remains ~2% behind Rust in the committed benchmark report (documented caveat).
- Macros are pure, compile-time, and fuel-limited (no filesystem/network/clock/randomness); hygiene is binder hygiene, not full definition-site resolution. They are covered by interpreter conformance, selfhost `macros_demo`, and the automated native fixture `tests/native/Macros.crips`.
- Native backend emits C11 compiled by clang/LLVM. Self-hosting fixed point is verified for the documented selfhost subset (`selfhost/README.md`); it does not cover the full seed surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD.
- `tests/run_native_tests.sh` now runs ASan+UBSan instrumentation by default
  (`CRIPS_SANITIZE=thread` for TSan, `CRIPS_SANITIZE=none` to opt out); sanitizer
  evidence and the open loop-move/arithmetic probes are documented in
  `docs/SAFETY.md`.
