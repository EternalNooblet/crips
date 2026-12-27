# Control flow and loops

All control-flow forms are expressions. Conditions/guards are strictly `Bool`.

## `if`

```crips
(if condition then-expr else-expr)
```

- Exactly three subforms: condition, then branch, else branch.
- `condition` must unify with `Bool`.
- The two branch types unify (a `Never` branch adopts the other branch's
  type). Both branches must be present; there is no one-armed `if`.
- Branches have their own scopes for bindings.

## `do`

```crips
(do form ...)
```

- Evaluates forms in order; result is the last form's value; `(do)` is `()`.
- Introduces a lexical scope.
- Code after a form whose type is `Never` (a `return`, `break`, `continue`,
  `panic`, or an `if`/`match` where every path diverges) is rejected as
  unreachable.

## `while`

```crips
(while condition body-form ...)
```

- Requires a condition and at least one body form. The condition is evaluated
  at each iteration and must be `Bool`.
- Body forms run as a sequence; result of `while` is `()`.
- `break` exits the loop; `continue` jumps to the condition check. The
  `while` loop result type is `()`, so a value supplied to `break` must be
  `()`; normally use bare `(break)`.
- The condition/body introduce a loop scope for bindings.

## `for`

```crips
(for element-pattern iterable body-form ...)
```

- Requires a pattern, iterable expression, and at least one body form.
- The iterable must be `(List T)` (or a `view`/`edit` of a list; it is
  dereferenced). Each element is matched against `element-pattern`, giving
  bindings for the body.
- Result is `()`; `break` and `continue` work as in `while`.
- **Current behavior**: if an element does not match the pattern, code
  generation jumps to the end of the loop (iteration stops early). Use a
  pattern that matches every element (e.g. a binding or a single-variant
  pattern) when iterating.
- Example with destructuring (from `loops_demo.crips`):

```crips
(for (Pair a b) pairs
  (put! psum (+ psum (+ a b))))
```

- `(range start end)` returns a `List Int` from `start` inclusive to `end`
  exclusive; `for` over `(range 0 5)` iterates `0..4`.

## `loop`

```crips
(loop body-form ...)
```

- Repeats its body indefinitely until a `break`.
- Body may be empty (an infinite loop), though at least one reachable `break`
  is normally needed for a useful result.
- Result type is determined by the expected type and the values supplied to
  `break`. `(break value)` exits and yields `value`; bare `(break)` yields
  `()`. All break values must unify with the loop result type.
- `continue` jumps back to the start of the loop body.

## `break` and `continue`

- `(break)` or `(break value)` only inside a loop; outside a loop it is a
  compile-time error.
- `(continue)` takes no value and only appears inside a loop.
- Both target the innermost enclosing loop lexically; there are no loop labels.
- A closure body starts a new control-flow boundary: `break`/`continue`
  inside a closure do not target a loop outside the closure, and `return`
  returns from the closure, not the enclosing function.
- `break` and `continue` have type `Never`, so unreachable code after them in
  a sequence is rejected.

## `return`

- `(return value)` returns from the enclosing named function or anonymous
  closure. The value must unify with that function/closure's declared return
  type.
- `(return)` with no value is allowed only when the return type is `()`.
- `return` inside a loop exits the whole function, not just the loop.
- `return` has type `Never`.

## Unreachable code and divergence

The ownership/flow pass treats `return`, `break`, `continue`, and `panic` as
divergent. Forms after a divergent form in a sequence are rejected
("unreachable code after return, break, or panic"). An `if` is normal only if
at least one branch can complete normally; a `match` is normal only if at least
one arm can complete normally. This affects both reachability errors and
move-state merging across branches; see
[Ownership and borrowing](ownership.md).

## Matching

`(match subject arm...)` is described in
[Pattern matching](pattern-matching.md).
