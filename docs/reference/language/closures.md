# Closures

## Syntax

Anonymous closures use `cane` with no name:

```crips
(cane ((param Type) ...) -> ReturnType
  body-form ...)
```

Examples from the test suite:

```crips
(let inc (cane ((x Int)) -> Int (+ x 1)))
(let const (cane () -> Int 42))
(cane ((x (view Point))) -> (view Point) x)
(cane () -> Int
  (do
    (put! n (+ n 1))
    n))
```

- The parameter list and `-> ReturnType` are mandatory; the body follows.
- A closure is an ordinary expression and may appear anywhere an expression is
  allowed: `let`/`var` initializers, call arguments, returns, list/record/choice
  fields, `spawn`, nested inside another closure, etc.
- Closure parameter modes and defaulting follow the same rules as named
  functions (see [Functions](functions.md)): explicit `(view T)`/`(edit T)`/
  `(take T)` wrappers, otherwise Copy by value and non-Copy as a `view` borrow.
- A closure body is an implicit sequence; multiple forms sequence, last is
  result. Zero body forms require unit return type.
- `where` is not allowed inside a closure ("where not allowed in closure").
- `return` inside a closure returns from that closure, and loops inside a
  closure are independent of loops outside it.

## Closure type

The type of a closure/function value is:

```
(Cane (T1 T2 ...) -> R)
```

- `(Cane () -> R)` is a zero-argument closure type.
- Parameter types may include borrow types where the closure actually takes
  them, for example `(Cane ((view Point)) -> (view Point))`. For Copy
  parameters such as `Int`, an explicit `(view Int)` in a definition collapses
  to the value type `Int` in the closure type. Tested forms include
  `(Cane (Int) -> Int)`, `(Cane () -> (view Point))`, and
  `(Cane ((view Point)) -> (view Point))`.
- `Cane` values are Copy (the closure handle contains a code pointer and
  captured-cell pointers).
- Calling a closure binding: `(f arg ...)`. Calling an arbitrary closure
  expression in head position: `((get holder f) arg)` or `((cane ...) arg)`.
  Arity and argument types are checked; view/edit arguments are coerced the
  same way as function calls.
- A named function referenced as a value also has `Cane` type
  (`(let f add1)`); see [Functions](functions.md). Generic function values
  require an expected `Cane` type.

## Captures and lifetime of cells

Closures capture lexically visible outer variables on demand:

- When a variable is captured, it lives in a shared heap **cell** (one cell per
  binding occurrence). The closure stores pointers to those cells, so it
  captures by shared reference, not by value.
- A captured `var` can be mutated by the closure and the mutation is visible
  to the enclosing scope and to other closures sharing that binding:

```crips
(var count 0)
(let next (cane () -> Int
  (do
    (put! count (+ count 1))
    count)))
(next)   ; 1
(next)   ; 2
count    ; 2
```

- Captured `let` bindings are read-only through the same rules as other
  closures (`put!` on a `let` still fails).
- A closure that returns a closure (e.g. `make-adder`, `make-counter`) keeps
  its captured cells alive after the outer function returns.
- Each execution of a captured `let`/`var` binding initializes a fresh cell for
  that binding occurrence, so separate calls/iterations produce independent
  cells for closures created there. Multiple closures created over the same
  binding instance share its cell.
- Nested closures propagate captures outward; captures of closures stored in
  records, choices, lists, or tasks remain shared through those containers.
- Captured variables are not synchronized for concurrent tasks; see
  [Tasks and cancellation](concurrency.md).

## Views, edits, and escaping closures

Closure capture participates in the ownership and borrow checker:

- If a closure captures a `view`/`edit` or a value carrying borrow origins, the
  closure value carries those origins. Mutating the underlying place while the
  closure (or a container holding it) is still live is rejected just like a
  live view alias.
- A closure may return a view derived from a view parameter captured from an
  enclosing function; the returned view's origin is propagated to the caller
  (through closure return summaries).
- A closure cannot return a view derived from a local variable or from a
  captured non-view owner; returning such a view from the closure is rejected
  ("view escapes its region").
- Stored closures that capture a view parameter can be passed around and
  called as long as the borrow origin rules are respected; the bad test
  `bad_view_closure_stored_conflict.crips` shows the conflict rejection.

See [Ownership and borrowing](ownership.md) for the complete borrow/escape
rules.
