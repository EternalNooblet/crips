# Types and generics

## Type syntax

| Type form | Meaning |
| --- | --- |
| `Int` | signed 64-bit integer |
| `U64` | unsigned 64-bit integer |
| `Bool` | boolean (`true`/`false`) |
| `Float` | 64-bit floating-point |
| `Char` | character/code-point value |
| `Text` | immutable byte/UTF-8 text |
| `Unit` or `()` | unit type |
| `Never` | divergent expression type (produced by `return`, `break`, `continue`, `panic`) |
| `(List T)` | ordered, mutable, growable list of `T` |
| `(Task T)` | handle to a spawned task returning `T` |
| `(view T)` | read-only borrow of `T` |
| `(edit T)` | mutable/exclusive borrow of `T` |
| `(take T)` | ownership-transfer parameter mode of `T`; in non-parameter type positions it resolves to `T` |
| `(Cane (T1 T2 ...) -> R)` | closure/function value taking listed parameter types and returning `R` |
| `Name` | blueprint/choice type with no required type arguments |
| `(Name A B ...)` | blueprint/choice type instantiated with type arguments |

Type expressions are ordinary parenthesized forms in declaration positions.
Parameters, return types, fields, case fields, and contract signatures all
resolve types in their module and type-parameter environment. `Self` is an
additional type name available in contract declarations and implementation
methods; it denotes the implementation target/self type.

## Copy versus move types

Copy behavior is decided by `type_is_copy` in the compiler:

- **Always Copy**: `Unit`, `Int`, `U64`, `Bool`, `Float`, `Char`, `Text`,
  `Never`, `view T`, `edit T`, `Cane ...`, and `Task T`.
- **Never Copy**: `(List T)`.
- **Records and choices**: non-Copy by default. A blueprint becomes Copy when
  its module contains `(implement Copy Name)`. For a non-generic record or
  choice target the compiler checks that all fields (all variants for a
  choice) are Copy; the field validation is skipped for generic Copy targets.
- Copy values may be used repeatedly and are copied on binding/passing.
- Non-Copy values move; see [Ownership and borrowing](ownership.md).

`view`/`edit` being Copy means the borrow handle itself is copied while its
borrow origins still propagate. `Task` being Copy means a task handle can be
awaited or copied without consuming it.

## `Never` and type compatibility

`Never` is the type of expressions that do not produce a normal value:
`return`, `break`, `continue`, and `panic`. In branches (`if`, `match`) a
`Never` arm unifies with the other arm's type; in a sequence, a divergent form
makes following forms unreachable (rejected at compile time).

There are no implicit numeric conversions between `Int`, `U64`, and `Float`.
Types must unify exactly except through generic type-variable inference and the
special `Never` rule. Views/edits automatically dereference for many read
operations (`get`, comparisons, arithmetic operands, etc.), and non-Copy
values can be borrowed as views at call/binding sites.

## Generic parameters

Generic parameters are declared inline with the declared name:

```crips
; generic function: (cane (name T U) params -> Ret body...)
(cane (identity T) ((x T)) -> T
  x)

; generic blueprint: (blueprint (Name T U) ...)
(blueprint (Either A B)
  (case Left (l A))
  (case Right (r B)))

; generic contract: (contract (Name T) ...)
(contract (Iterator T)
  (cane next ((self (edit Self))) -> (Maybe T)))
```

- Blueprint type parameters may have defaults, written
  `(blueprint (Box (T Int) (E Text)) ...)`. Omitted trailing type arguments
  are filled from defaults; defaults resolve in the environment of preceding
  parameters. A generic blueprint can be referenced bare only if all required
  parameters have defaults. (Prelude's `Outcome` uses this for
  `(Outcome T (E Problem))`.)
- Generic function and contract type arguments have no explicit call-site
  argument syntax; they are inferred by unifying parameter and expected result
  types. If a type variable remains unconstrained, the compiler reports
  "cannot infer generic type parameter" (for example `(None)` with no expected
  type in `bad_generic.crips`).
- Expected types from `let`/`var` annotations, parameters, return positions,
  constructors, and enclosing calls drive inference:

```crips
(let l (Either Int Text) (Left 7))
(let p (make-pair 3 "three"))
```

- Generic functions/blueprints are monomorphized per concrete instantiation.
  A generic function used as a value needs an expected `Cane` type to resolve
  its parameters.
- Generic implementations infer their type parameters from type variables in
  the target pattern; see [Contracts](contracts.md).

## Type annotations and inference

- Parameters, return types, blueprint fields, variant fields, and contract
  methods always carry explicit type expressions.
- Local bindings may omit the type: `(let x expr)` / `(var x expr)`. The
  optional annotation form is `(let x Type expr)` / `(var x Type expr)`.
- A local list literal `(list)` starts with an inferred element type variable
  that can be constrained by later uses in the same function or by the
  expected return type.
- Choices/records chosen by a constructor are inferred from arguments and the
  expected type; when neither constrains a generic constructor, inference
  fails.
- There are no type aliases, newtype wrappers, or separate type declaration
  forms beyond blueprints and contracts.
