# Errors, panics, and Outcome conventions

Crips uses `Outcome` values for recoverable errors and `panic`/`assert` for
aborting failures. There are no exceptions and no unwinding.

## `panic` and `assert`

```
(panic message)
(assert condition)
```

- `(panic message)` takes one argument, converts it to `Text` using the same
  value-to-text rules as `format`/`println`, prints `panic: <message>\n` to
  stderr, and exits with status 1 (Linux behavior is tested; Windows runtime
  behavior is unverified). Its type is `Never`, so code after it is
  unreachable and rejected if it is in the same sequence/divergent branch.
- `(assert condition)` requires a `Bool`. If false, prints
  `assertion failed\n` to stderr and exits with status 1 (Linux behavior
  tested; Windows unverified). If true it returns `()`; it is always available
  in every build mode.
- Examples: `(assert (== count 2000))`, `(panic "stop")`.

## `Problem` and the `problem` builtin

Prelude defines:

```crips
(blueprint Problem
  (code Text)
  (message Text)
  (context (List Text)))
```

The compiler builtin:

```
(problem message arg ...)
```

- Requires at least a message argument. The first argument is converted to
  `Text` and becomes `Problem.message`; `Problem.code` is the literal
  `"problem"`; any extra arguments are converted to `Text` and placed in
  `Problem.context` in order.
- `(with-context problem-value text)` appends `text` to the problem's context
  list and returns the problem value.
- Builtin error paths that call `problem`-style construction (for example
  failed integer parsing or failed file reads in Outcome builtins) use
  `code` `"error"` and a descriptive message; `Problem` fields can be read
  with `(get p message)`, `(get p code)`, `(get p context)`.

```crips
(problem "insufficient" amount)
(with-context (problem "root" 7) "extra")
```

## `Outcome` and `?`

Prelude defines the generic choice:

```crips
(blueprint (Outcome T (E Problem))
  (case Ok (value T))
  (case Err (error E)))
```

That is, `Outcome` has type parameters `T` and `E` (default `Problem`), and
variants `Ok` (one value of type `T`) and `Err` (one error of type `E`).
Typical signatures are `(Outcome Int Problem)`, `(Outcome () Problem)`, or
`(Outcome Text)` (error type defaults to `Problem`).

Constructing and matching outcomes uses ordinary choice syntax:

```crips
(Ok n)
(Err (problem "empty"))
(match (parse-positive "12")
  ((Ok n) (println (format "ok=~a" n)))
  ((Err p) (println (format "err=~a" (get p message)))))
```

### The `?` form

```
(? expression)
```

- `expression` must have type `(Outcome T E)` — a choice blueprint named
  `Outcome` with `Ok`/`Err` single-field variants.
- If the value is `Ok v`, `(? expression)` evaluates to `v` of type `T`.
- If it is `Err e`, the enclosing function returns early with an `Err` result
  (same error type) or, when the enclosing function's error type is `Problem`
  and the outcome error type is `Text`, returns an `Err` containing a new
  `Problem` with code `"error"`, message `e`, and an empty context.
- The enclosing function itself must return an `Outcome` type; using `?` in a
  function or closure whose declared return type is not `Outcome` is a
  compile error ("? used in function that does not return Outcome").
- Other error-type conversions are rejected at compile time ("cannot convert
  error type in '?' expression"). The early return does not run any cleanup or
  unwinding; ownership checking treats the path as returned.
- Example (from `prelude_demo.crips`):

```crips
(cane parse-positive ((s (view Text))) -> (Outcome Int Problem)
  (if (empty? s)
      (Err (problem "empty"))
      (do
        (let n (? (parse-int s)))
        (if (> n 0)
            (Ok n)
            (Err (problem "not positive" (int->text n)))))))
```

## Runtime checks

The compiler emits runtime bounds/arithmetic checks only in **hardened build
mode**. The default build mode does not insert these guards. In hardened mode:

| Condition | Trap message / behavior |
| --- | --- |
| `at` index out of range for list/text (including slice indices and `set-at!`) | `panic: bounds check failed` |
| `Int`/`U64` `+`, `-`, `*` overflow/underflow, `abs(INT_MIN)` | `panic: arithmetic overflow/underflow` |
| division/modulo by zero and `INT_MIN / -1` | `panic: division by zero` / overflow |
| shift count `< 0` or `>= 64` | `panic: shift count out of range` |

- `unchecked-add`/`unchecked-mul` skip the overflow trap even in hardened mode;
  `Float` arithmetic has no overflow trap; `Float` division has no zero check.
- In default mode arithmetic wraps at machine width and bounds checks are not
  inserted; an out-of-range access or division by zero has undefined/unsafe
  machine behavior rather than a language panic.
- `assert` and explicit `panic` always abort as described above.
- `pop!` on an empty list returns zero in all modes; it does not trap or
  return a `Maybe`.
- `read-text!` panics with the read-failure message on failure; the
  Outcome-returning file builtins return `Err(Problem)` instead.
