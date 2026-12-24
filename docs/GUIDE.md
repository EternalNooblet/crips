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
| `crips build <file.crips\|dir> [-o output]` | Build a native executable (writes `crips.lock` for packages) |
| `crips fmt [--check] <files...>` | Canonical comment-preserving formatter (100 cols, 2-space, idempotent) |
| `crips repl` | Persistent declaration + expression REPL |
| `crips doc <file\|dir> [-o out.md]` | Generate API docs including hidden view-region schemes |
| `crips new <dir>` | Create a package (`crips.pkg`, `src/main.crips`, `tests/basic.crips`) |
| `crips bench <file> [--runs N]` | Native benchmark runner (median/mean/min ms) |
| `crips lsp` | Stdio LSP: diagnostics + whole-document formatting |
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

### Tasks

```scheme
(let task (spawn (cane () -> Int 42)))
(let value (await task))
```

`spawn` takes a zero-argument cane and returns a `Task`; `await` obtains the result. Captures obey
`Transfer`/`Share`. Tasks are interpreter-only today (eager execution there).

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

- `Prelude`: `Outcome`, `Problem`, `Maybe`, `Ordering`, `is-ok`, `is-err`, `is-some`, `is-none`.
- `Math` (`lib/Math.crips`): `clamp`, `square`, `min3`, `max3`, `gcd`.
- `TextUtil` (`lib/TextUtil.crips`): `repeat`, `join-with`.
- `Json` (`lib/Json.crips`): `escape`, `unescape`.
- `Result` (`lib/Result.crips`): `unwrap-or`, `map-ok`, `map-err`.
- `Csv` (`lib/Csv.crips`): `split-line`, `split-lines`, `join`.
- `Path` (`lib/Path.crips`): `basename`, `dirname`, `join`.
- `Collections` (`lib/Collections.crips`): `sum-ints`, `max-int`, `contains-int`, `reverse-ints`.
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
- Native supports core canes, records/choices, exhaustive matching, generics, static and dynamic
  contract dispatch (`(any Contract)`), closures, macros, loops, lists/bytes/text, `unsafe`/`extern`
  FFI, and pthread-backed `spawn`/`await` tasks (explicit await).
- Native builtins include `text-split`, `parse-int`, `parse-float`, `read-file`, `write-file`.
- Dynamic dispatch through `(any Contract)` boxes the concrete value on coercion; view-style methods
  work, while edit-through-`any` writes do not propagate back. Generic implementations are not
  dynamically dispatched (concrete impls are).
- `crips test`/`--interp` runs tasks eagerly; native uses threads. Scope exit does not auto-join
  un-awaited tasks yet.

## Tests

From the repository root run `./tests/run_tests.sh`. It runs all conformance sets via `crips test`,
then all compile-fail cases via `crips check` (must exit non-zero and include the substring in
`expected.txt`), prints per-area/total pass-fail counts, and exits non-zero on failure. See
`docs/CONFORMANCE.md` for coverage details. Set `CRIPS_BIN` to override the compiler binary.

## Current limitations

- No automatic deterministic drop freeing yet: `Release`/destructors and freeing heap allocations
  at scope exit are not emitted by the native backend. Leaking is safe per the plan; the OS reclaims
  memory at exit. There is no garbage collector. ASan audits with leak detection off report no
  memory-safety or UB errors (`tests/sanitize.sh`).
- Dynamic dispatch boxes a copy (edit-through-`any` writes do not write back); generic impls are not
  dynamically dispatched; structured task scope does not auto-join un-awaited tasks.
- Package manager locks content hashes for local sets; no remote registry/publishing.
- Standard library coverage is growing (`Prelude` + ten sets above + builtins); richer collections,
  iterators, networking, SQL/UI APIs from the plan are not implemented.
- Macros are pure, compile-time, and fuel-limited (no filesystem/network/clock/randomness).
- Native backend emits C11 compiled by clang/LLVM, not textual LLVM IR directly; full compiler is
  Rust while the reader/parser/renderer bootstrap is in crips (`lib/Reader.crips`).
- No formal mechanized soundness proof yet; the one-hour beginner gate is not formally tested.
