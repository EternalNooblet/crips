# Functions

## Declaration syntax

```crips
(cane name ((param Type) ...) -> ReturnType
  body-form ...)
```

Generic form:

```crips
(cane (name T U) ((a T) (b U)) -> T
  ...)
```

- The name, parameter list, `->`, and return type are mandatory; body forms
  follow.
- A parameter is `(name Type)`. Types include parameter-mode forms
  `(view T)`, `(edit T)`, and `(take T)`.
- The body is a sequence: all but the last form are evaluated for effect, the
  last form is the returned value. A zero-form body is valid only when the
  return type is `()`.
- Explicit early return is `(return value)` or `(return)`; see
  [Control flow](control-flow.md).
- Functions are module-scoped and collected before type checking, so functions
  in the same module may call each other regardless of declaration order.
- Top-level functions are module-private unless named in `export`; see
  [Modules](modules.md).
- Named functions may call themselves recursively.

## Parameter modes

The mode of a parameter is determined as follows:

1. If the type is explicitly wrapped, the wrapper selects the mode:
   `(view T)` = read-only borrow, `(edit T)` = mutable/exclusive borrow,
   `(take T)` = ownership transfer.
2. Otherwise:
   - If `T` is a Copy type, the parameter is passed by value (owned copy).
   - If `T` is a non-Copy type, the parameter defaults to **view** mode, not
     ownership. `(cane f ((p Point)) ...)` receives a read-only borrow of
     `Point`. Use `(take Point)` to take ownership.
3. Semantic adjustment for Copy types: `(view T)` where `T` is Copy and not
   already a view/edit degrades to a plain owned value read; `(edit T)` remains
   a mutable borrow (and requires a mutable place at the call site). See
   [Ownership and borrowing](ownership.md).

Inside the body:

- Value/Copy and `take` parameters are immutable bindings; `put!` cannot
  reassign them (they may still be moved onward if non-Copy).
- `edit` parameters are mutable bindings (`put!` can mutate them or their
  fields); they are borrows of the caller's place.
- Passing a non-Copy value to a `take` parameter moves the caller's variable.
- Passing a view of a non-Copy value to a `take`/owned parameter is rejected.
- Arguments and return values are checked against their types; calls check
  arity and insert view/edit address coercions.

## Generic functions and `where`

- Generic type parameters are listed with the function name:
  `(cane (f T) ((x T)) -> T x)`.
- Type arguments are inferred at the call site from argument values, expected
  result/annotation types, and unification. There is no explicit `(f Int x)`
  type-application syntax. Unconstrained type variables are a compile error.
- A generic function value (referencing `f` without calling) requires an
  expected `(Cane (...) -> ...)` type to infer its type parameters.
- Contract requirements are written as body items:

```crips
(cane (show-all T) ((xs (List T))) -> Text
  (where (Show T))
  ...)
```

`(where (Contract Type))` checks that a matching implementation exists at
compile time and is ignored at runtime. Use repeated `where` forms for
multiple constraints. `where` is not allowed inside anonymous closures. See
[Contracts](contracts.md).

## Functions as values

Referencing a named function as a symbol value (not call position) produces a
closure/function value of type `(Cane (T...) -> R)`:

```crips
(let f add1)
(f 9)
(apply-one add1 5)
```

These values are Copy, can be stored in bindings/records/lists, and are called
with `(f args...)` or `(expr args...)`. Function values carry no captures.
Anonymous closures have the same call behavior; see [Closures](closures.md).

## Extern functions

`(extern ...)` declares a compiler-provided primitive with the same parameter
and return checking as a function call. It is limited to the compiler's native
primitive table and is documented in [Extern and unsafe](interop.md).
