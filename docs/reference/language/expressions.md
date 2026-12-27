# Expressions and bindings

Crips expressions are lists whose first element selects a form, call,
constructor, or builtin. Symbols resolve in this order when evaluated as a
value: `true`/`false`, local variable/parameter, module constant, function
value; otherwise the name is unknown. In call position the elaborator checks
special forms first, then local closures, compiler builtins, variant
constructors, record constructors, named functions, and contract methods.

## Literals and basic values

- Integer, unsigned, float, text, and character literals as described in
  [Lexical syntax](lexical.md).
- `true`, `false` (`Bool`), and `()` (`Unit`).
- A list literal is built with the `list` builtin: `(list 1 2 3)` or
  `(list)` for empty. Element type is inferred; annotation or later usage may
  constrain it.
- A record/choice constructor call is `(Name args...)` or
  `(Variant args...)`; see [Blueprints](blueprints.md).
- A function/closure call is `(callee args...)`. A named function or local
  closure variable is called by name; an arbitrary closure expression can
  appear in head position as `((get rec f) x)`.

## Blocks and sequencing

`(do form ...)` evaluates forms left to right and returns the value of the
last form. `(do)` returns `()`. `do` introduces a nested lexical scope for
bindings created by its forms.

A function or closure body is an implicit sequence of its body forms: all but
the last are evaluated for effect and the last is the result. A zero-form body
has type `()` and is only valid for a unit-returning function/closure.

## Bindings

```crips
(let x 1)          ; immutable binding
(var y 2)          ; mutable binding
(let z Int 3)      ; optional type annotation
(var p Point expr) ; typed mutable binding
```

- Form: `(let name value)` / `(var name value)` or
  `(let name Type value)` / `(var name Type value)`.
- `let` bindings are immutable; `var` bindings can be assigned with `put!`.
- Bindings are lexically scoped to the enclosing body/`do`/branch/loop/match
  arm/closure and may shadow outer or earlier bindings in an inner or same
  sequence.
- A binding itself is an expression of type `()`; binding forms are normally
  used at statement positions in a sequence or `do`.
- Annotated bindings coerce/check the value against the annotation; they are
  the standard way to pin a generic constructor or empty list type.
- Non-Copy values move into a new `let`/`var` binding; Copy values copy. See
  [Ownership](ownership.md).

## Mutation

```crips
(put! y 42)                 ; whole-variable assignment
(put! p x 10)               ; field assignment
(put! (get p inner) v 1)    ; field through a mutable place
```

- `(put! variable value)` assigns a whole local `var` binding, an `edit`
  parameter, or a captured outer `var` binding. The target must be a symbol
  directly, not an arbitrary expression.
- `(put! place field value)` writes a record field; `place` must be a mutable
  location (mutable binding, edit parameter, or field reached through one) and
  `field` must be a symbol naming a field of the record type. `get` through a
  view/edit is accepted; `put!` through a view is rejected because a view is
  not a mutable location.
- `put!` returns `()`.
- Parameters are immutable unless declared `(edit T)`; `take`/owned and default
  `view`/value parameters cannot be reassigned with `put!`.
- Assigning a new value to a variable that was moved reinitializes it and
  makes it usable again (`put! t (Token 2)` in loop/path-move tests).
- There are no `+=`, `++`, or assignment expressions that return a value.

## Field read

```crips
(get point x)
(get view-or-edit field)
```

`(get value field)` reads a record field by symbol name. `value` may be a
record or a `view`/`edit` of a record; fields of non-record types and unknown
field names are compile-time errors. `get` is also an lvalue path for nested
`put!` targets when rooted at a mutable place.

## Other expression forms

- `(if cond then else)` - conditional; see [Control flow](control-flow.md).
- `(match subject arm...)` - pattern matching; see
  [Pattern matching](pattern-matching.md).
- `(while ...)`, `(for ...)`, `(loop ...)`, `(break ...)`, `(continue)` -
  loops; see [Control flow](control-flow.md).
- `(return [value])` - early return from the enclosing function/closure.
- `(cane ((p T)...) -> R body...)` - anonymous closure; see
  [Closures](closures.md).
- `(? outcome-expr)` - Outcome error propagation; see
  [Errors and Outcome](errors.md).
- `(unsafe expr)` - identity wrapper in the current implementation; see
  [Extern and unsafe](interop.md).
- `(where (Contract Type))` - compile-time constraint body item; see
  [Contracts](contracts.md).
- Prefix operator/builtin forms - see [Operators](operators.md) and
  [Compiler builtins](builtins.md).

## Conditions are strictly `Bool`

There is no truthiness: conditions of `if`/`while`, operands of `and`/`or`/
`not`, `assert`, and match guards must have type `Bool`. Integers, lists, and
text values are not implicitly converted to booleans.
