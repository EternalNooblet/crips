# crips User Guide

crips is a statically typed S-expression language with native compilation, ownership/borrow
checking, pattern matching, contracts, generics, hygienic compile-time macros, structured tasks,
and C FFI.

## Build and install

```sh
cd compiler
cargo build --release      # compiler/target/release/crips
cargo build                # compiler/target/debug/crips
```

Native execution (`crips run`, `crips build`) shells out to `clang` (plus `lld` and `-lm`);
`crips run --interp` and `crips test` use the interpreter and need no C toolchain. Sets are found
from the entry file's directory, `$CRIPS_HOME/lib`, the current project's `lib/`, and the repo
`lib/` (so `Math`, `TextUtil`, `Json` resolve when run from the repo root).

## CLI commands

| Command | Purpose |
|---|---|
| `crips check <file.crips\|dir>` | Parse, expand macros, type/contract check, ownership check |
| `crips test <file.crips\|dir>` | Run `(test "name" body...)` forms in the interpreter |
| `crips run [--interp] <file.crips\|dir> [args...]` | Run `main` natively or in the interpreter |
| `crips build <file.crips\|dir> [-o output] [--backend c\|llvm]` | Build a native executable (writes `crips.lock` for packages); `--backend llvm` uses the direct LLVM IR core-subset backend; optional `--emit-llvm-ir out.ll` exports LLVM IR |
| `crips fmt [--check] <files...>` | Canonical comment-preserving formatter (100 cols, 2-space, idempotent) |
| `crips repl` | Persistent declaration + expression REPL |
| `crips doc <file\|dir> [-o out.md]` | Generate API docs including hidden view-region schemes |
| `crips doc --check <doc.md>` / `--test <doc.md>` | Extract and compile-test fenced examples |
| `crips new <dir>` | Create a package (`crips.pkg`, `src/main.crips`, `tests/basic.crips`) |
| `crips bench <file> [--runs N]` | Native benchmark runner (median/mean/min ms) |
| `crips profile <file> [--runs N]` | Native timing + binary size/section profile |
| `crips publish <pkg-dir> [--registry DIR\|URL]` | Publish content-addressed package to a directory, file:// or http:// registry |
| `crips install <name[@version]> [--registry DIR\|URL]` | Install package and transitive dependencies into `.crips/vendor` |
| `crips add <name[@version]> [--registry DIR\|URL]` | Install a package and update `crips.pkg` |
| `crips search [query] [--registry DIR\|URL]` | Search registry metadata |
| `crips serve-registry [dir] [--port N] [--tls-cert cert.pem --tls-key key.pem] [--token TOKEN]` | Serve content-addressed registry over HTTP or HTTPS with optional bearer-token write auth (`CRIPS_SERVE_TOKEN` server env, `CRIPS_REGISTRY_TOKEN` client env) |
| `crips lsp` | Stdio LSP: diagnostics, formatting, hover, definition, references, rename, symbols, completion |
| `crips version` | Print compiler version |

Set resolution covers the entry directory, `$CRIPS_HOME/lib`, `./lib/`, and the repo `lib/`.
Packages are directories with a `crips.pkg` manifest; building writes a SHA-256 content `crips.lock`.

## Quick start

```scheme
(set Hello
  (export main)
  (cane main () -> ()
    (println (format "hello crips ~a" (+ 40 2)))))
```

Run with `compiler/target/release/crips run hello.crips` (or `run --interp`).

Examples in `examples/`: `hello.crips`, `bank.crips`, `word_count.crips`, `shapes.crips`,
`macros.crips`, `stacks.crips`, `ffi_abs.crips`, `stdlib_demo.crips`, and `tasks.crips` — all run
natively (`crips run`) and in the interpreter (`crips run --interp`).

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
`Problem` when the enclosing cane returns `(Outcome T Problem)`.

### Closures and first-class canes

```scheme
(let inc (cane ((x Int)) -> Int (+ x 1)))
(cane adder ((n Int)) -> (Cane (Int) -> Int)
  (cane ((x Int)) -> Int (+ x n)))
(cane apply ((f (view (Cane (Int) -> Int))) (x Int)) -> Int (f x))
```

Named canes are values too: `(let g add1)` then `(g 5)` or `(apply add1 5)`. Closures capture
outer bindings.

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
arithmetic/comparison, and `error`. Expansion is fuel-limited. Binders introduced by a template are
alpha-renamed, so a macro `let` cannot capture a user variable of the same name.

Named bindings can opt into `Copy` unless they implement `Release`:
`(implement Copy Point)` requires every field to be Copy; `(implement Release R (cane release ((self (edit R))) -> () ...))` lowers deterministic cleanup. `Copy` and `Release` are mutually exclusive.

### Ownership, `Copy`, and deterministic `Release`

- Owned bindings are released in reverse declaration order at scope/function exit; record and chosen-case fields release in declaration order.
- Replacement with `put!` evaluates the new value, releases the old value, then stores the new one.
- `take` parameters transfer ownership to the callee; returning or moving a local disables the source binding's cleanup.
- `Release` canes must have signature `((self (edit Self))) -> ()` and are infallible; `Copy` blueprints cannot contain non-Copy fields or implement `Release`.
- Native lowering also frees deterministic `List` backing arrays (recursively), `Bytes` buffers, and `Box` allocations; interpreter release calls mirror these observable cleanup orders. A runtime allocation registry tracks Text/temporary allocations and closure environments (with generated capture destructors) and reclaims them at runtime cleanup; captured owning values are cloned to avoid double drops.
- ASan/UBSan audit is clean with leak detection enabled; `LeakFree` and `TextClosureLeak` fixtures verify container/Release/Text/closure cleanup under leak detection.

### Tasks

```scheme
(let task (spawn (cane () -> Int 42)))
(let value (await task))
```

`spawn` takes a zero-argument cane and returns a `Task`; `await` obtains the result. Captures obey
`Transfer`/`Share`. Native tasks run on pthreads; the interpreter executes eagerly. Structured task
scopes auto-join every task spawned in the scope at scope exit (including returns/breaks), and copied
`Task` handles share one runtime task core.

### Unsafe and FFI

```scheme
(extern "c" labs ((x Int)) -> Int)

(cane safe-abs ((x Int)) -> Int
  (unsafe (labs x)))

(unsafe-cane raw-abs ((x Int)) -> Int
  (labs x))
```

Calling `extern` declarations or `unsafe-cane`s requires `unsafe` (or an `unsafe-cane` body).
Extern names must match a C symbol and avoid incompatible header declarations (`labs` matches
`stdlib.h` on 64-bit Linux; `abs` conflicts with `int abs(int)`).

## Standard library sets

- `Prelude`: `Outcome`, `Problem`, `Maybe`, `Ordering`, `Release`, `Copy`, `is-ok`, `is-err`, `is-some`, `is-none`.
- `Math` (`lib/Math.crips`): `clamp`, `square`, `min3`, `max3`, `gcd`.
- `TextUtil` (`lib/TextUtil.crips`): `repeat`, `join-with`.
- `Json` (`lib/Json.crips`): `escape`, `unescape`; `JsonParse`: JSON value choices + parser/serializer with `Outcome` errors.
- `Iter` (`lib/Iter.crips`): map/filter/fold/sum/zip/find/any/all/take/drop/flat-map helpers.
- `Unicode` (`lib/Unicode.crips`): UTF-8 codepoint helpers, ASCII transforms, reverse/char length.
- `Result` (`lib/Result.crips`): `unwrap-or`, `map-ok`, `map-err`.
- `Csv` (`lib/Csv.crips`): `split-line`, `split-lines`, `join`.
- `Path` (`lib/Path.crips`): `basename`, `dirname`, `join`.
- `Collections` (`lib/Collections.crips`) and `CollectionsExtra`: sums/max/contains/reverse, sort/dedup/set/map-entry/deque helpers.
- `Bitset`, `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`: bit operations, base64/hex/URL encoding, hashing/map helpers, graph traversals, matrix math, FIFO/deque/stack helpers.
- `Concurrency` (`lib/Concurrency.crips`): `MutexHandle`, `RwLockHandle`, `AtomicInt`, `CancellationToken`, `ChannelInt`, `ChannelText`, `TcpListener`, `TcpStream` with safe canes; native-backed by pthread/atomic/socket runtime primitives.
- `SmartPointers` (`lib/SmartPointers.crips`): `CellInt`, `RefCellInt`, `RcInt`, `ArcInt`, `WeakInt`, `ArenaInt` handles/canes backed by atomic refcount/weak/borrow/arena runtime primitives; interpreter emulates them.
- `Allocator` (`lib/Allocator.crips`): `Allocator` contract with `alloc-int`/`alloc-count`/`alloc-reset!` methods and a `BumpArena` implementation backed by `ArenaInt` primitives.
- `Async` (`lib/Async.crips`): `AsyncJob` handles for async text file read/write, TCP connect/accept/send/recv, UDP send/recv, and DNS resolution, with status/poll/await/error/result accessors, `job-release!` generation-safe slot reuse, per-job cancellation (`job-cancel!`/`job-await-timeout`), timeout start/await/convenience wrappers, and `*-async` wrappers; backed by a lazy I/O helper pool (`CRIPS_IO_WORKERS` 1–16, default 4, dynamic growth to 16) and worker-await helping. Interpreter emulates release/stale-handle and cancellable/timed file jobs; UDP/DNS/TCP are native-only.
- `Io` (`lib/Io.crips`): file/line/read-write helpers and Outcome wrappers.
- `Net` (`lib/Net.crips`): URL/query/HTTP header and request line parsing/building helpers.
- `Sql` (`lib/Sql.crips`): identifier/literal escaping and query builder helpers.
- `Random` (`lib/Random.crips`): `Rng`, `seed`, `next-u64`, `next-range` (LCG).
- `Http` (`lib/Http.crips`): `Request`, `request`, `build`, `status-code`, `reason`, `body`.
- `Reader` (`lib/Reader.crips`): in-language S-expression `tokenize`, `parse-all`, `render`, `Sexp`.

```scheme
(use Math (clamp gcd))
(use Csv (split-line join))
(use Path (basename dirname))
```

See `tests/conformance/Stdlib.crips`, `tests/conformance/StdlibExtra.crips`,
`tests/conformance/ReaderTests.crips`, and `examples/stdlib_demo.crips`.

## Native backend vs interpreter

- `crips test` always uses the interpreter. `crips run <file>` uses native compilation (generate C,
  compile with `clang`, execute); add `--interp` to use the interpreter.
- Native supports core canes, records/choices, exhaustive matching, generics (including first-class generic cane values), static and dynamic contract dispatch (`(any Contract)` over concrete and generic impls), closures, macros, loops, lists/bytes/text, deterministic `Release`/container cleanup, `unsafe`/`extern` FFI, and pthread-backed `spawn`/`await` tasks with structured auto-join.
- Native builtins include `text-split`, `parse-int`, `parse-float`, `read-file`, `write-file`.
- Dynamic dispatch through `(any Contract)` boxes concrete values; view-style and generic methods dispatch correctly, and edit-through-`any` writes back to the originating mutable place; handles returned from functions or captured by closures clear the writeback origin to stay safe. Immutable origins receive a defensive copy. Interpreter shared-value edits mirror the mutable-origin behavior.
- `crips test`/`--interp` runs tasks eagerly (semantics equivalent to auto-join); native uses threads and joins all spawned tasks when their scope exits.

## Tests

From the repository root run `./tests/run_tests.sh`. It runs all conformance sets via `crips test`,
then all compile-fail cases via `crips check` (must exit non-zero and include the substring in
`expected.txt`), prints per-area/total pass-fail counts, and exits non-zero on failure. See
`docs/CONFORMANCE.md` for coverage details. Set `CRIPS_BIN` to override the compiler binary.

Additional gates: `bash tests/run_native_tests.sh` (native semantics/leak-free/async fixtures), `bash tests/sanitize.sh`, `bash tests/direct_llvm_test.sh`, `bash tests/ub/run_ub_audit.sh`, `bash tests/fuzz/run_fuzz.sh`, `bash tests/fuzz/run_ffi_fuzz.sh`, `bash tests/learnability/run_learnability.sh`, `node tests/lsp_smoke.mjs`, `bash tests/registry_test.sh`, `bash tests/registry_http_test.sh`, `bash tests/registry_https_test.sh`, `bash selfhost/build.sh`, and `node benchmarks/measure_crips.mjs --runs 7`.

## Current limitations

- Deterministic `Release`/container cleanup covers owned locals, `take` parameters, returns, `put!`, records/choices, `List` backing storage/elements, `Bytes`, and `Box`. An allocation registry tracks Text/temporary allocations and closure environments (with generated capture destructors) and reclaims them at runtime cleanup; closure captures are cloned when owning values are copied, preventing double drops. There is no garbage collector and scope-exact destruction of every temporary remains a refinement.
- Concurrency primitives in `lib/Concurrency.crips` expose native-backed mutex, rwlock, atomics, cancellation tokens, blocking int/text channels and TCP listen/accept/connect/send/recv/close through safe wrappers; see `tests/native/ConcurrencyNet.crips`. These wrappers use `unsafe` FFI internally and are tested natively.
- Dynamic dispatch carries an optional writeback origin only for direct mutable places; a handle that escapes through containers/lists beyond return/closure clearing falls back to copy semantics. Generic dynamic dispatch enumerates concrete program types at compile time. Interpreter and native match for direct mutable/immutable origins and generic impls but not every escaped-container corner.
- Structured task auto-join, shared task cores, and a stackful work-stealing worker pool are implemented; mutex/rwlock/atomics/cancellation/channels/TCP/UDP primitives plus async file/TCP/UDP/DNS job handles with generation-safe release/slot reuse, per-job cancellation, timeouts, and configurable/dynamic I/O helper pool (`lib/Async.crips`) exist, while language-level suspend/resume syntax, mid-call interruption of blocking `getaddrinfo`/stdio calls, and slot-table shrinking remain future work.
- Package registry is content-addressed and supports directories, `file://`, `http://`, and `https://` (with built-in `crips serve-registry` HTTP/HTTPS server, verified HTTPS client using `CRIPS_CAFILE` for custom CAs, optional bearer-token write auth via `--token`/`CRIPS_SERVE_TOKEN` and `CRIPS_REGISTRY_TOKEN`, plus systemd/deployment guidance in `docs/REGISTRY_HOSTING.md`) and transitive dependencies, lockfile hashes, and vendoring; actual public hosted infrastructure remains operator-owned.
- Standard library coverage is broadened (`Prelude` + 17 sets + builtins) but native runtime support for smart-pointer/concurrency blueprint families (`Rc`/`Arc`/`Cell`/`RefCell`/`Mutex`/`RwLock`) and network sockets is not complete.
- Macros are pure, compile-time, and fuel-limited (no filesystem/network/clock/randomness).
- Default native backend emits C11 compiled by clang/LLVM (and can export LLVM IR with `crips build --emit-llvm-ir out.ll`); `crips build --backend llvm` provides a direct textual LLVM IR backend for the scalar/Text/Float/non-generic-blueprint/List/Outcome/closure core subset (including `format`, `int->text`, `float->text`, `text-concat`, `text-len`, `match` on Bool/Int/records/choices with nested patterns/guards/equality, `List<T>` at/set/push/pop/clone/equality and for-loops with bounds panics, `Outcome`/`Problem`/`?` with Text conversion, first-class closures/lambdas with heap capture envs and higher-order/stored/returned closures, `for` ranges, Char/Text operations, assertions, and `examples/hello.crips`), not yet the full language. Full-feature self-hosting remains on the Rust seed compiler plus the crips-written bootstrap compiler; advanced self-hosted passes are still expanding.
- Soundness documentation and a bounded executable model exist (`docs/SEMANTICS.md`, `tests/ub/model_check.mjs`), plus fuzz/UB/learnability fixtures; a mechanized proof and a human one-hour learnability run remain open.
