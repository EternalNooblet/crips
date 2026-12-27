# Contracts and implementations

Contracts are named interfaces made of method signatures and optional default
method bodies. Implementations attach method bodies to concrete types.

## Contract declaration

```crips
(contract Describe
  (cane describe ((self (view Self))) -> Text))

(contract Tag
  (cane tag ((self (view Self))) -> Text "default-tag"))

(contract Loud
  (cane says ((self (view Self))) -> Text)
  (cane shout ((self (view Self))) -> Text "DEFAULT"))

(contract (Iterator T)
  (cane next ((self (edit Self))) -> (Maybe T)))
```

- Form: `(contract Name (cane method ((param Type) ...) -> Ret [body...]) ...)`.
- A contract may have no methods, e.g. `(contract Copy)` or
  `(contract Transfer)`.
- Contract methods use the ordinary `cane` signature syntax. The first
  parameter is conventionally `self` and is usually a `view` or `edit` borrow
  of `Self`, but `self` is just a parameter name and `Self` is a type alias for
  the eventual target type.
- If a method has one or more body forms, it is a **default method** and an
  implementation may omit it. A contract method without body forms is
  required unless implemented.
- Generic contracts put type parameters in the name position:
  `(contract (Name T ...) ...)`. Prelude's `Error-From` is declared as
  `(contract (Error-From Target) (cane error-from ((self (take Self))) -> Target))`.

## Implementation

```crips
(implement Describe Shape
  (cane describe ((self (view Shape))) -> Text
    (match self
      ((Circle r) (format "circle r=~a" r))
      ((Rect w h) (format "rect ~a x ~a" w h)))))

(implement Tag Point)   ; all methods have defaults

(implement Show Int
  (cane show ((self (view Int))) -> Text
    (int->text self)))

(implement (Error-From Problem) Text
  (cane error-from ((self (take Text))) -> Problem
    (problem self)))
```

Form:

```
(implement Contract Target (cane method ...) ...)
```

Rules:

- `Contract` is a contract name, optionally applied to type arguments as in
  `(Error-From Problem)`.
- `Target` may be a primitive type name (`Int`, `U64`, `Bool`, `Float`, `Char`,
  `Text`, `Unit`/`()`), a blueprint/choice type (`Point`, `(Pair A B)`,
  `(List T)`), or a pattern-like type expression. Unknown type names in the
  target pattern that are not known blueprints become inferred generic
  implementation parameters (`A`, `B` in `(implement Show (Pair A B) ...)`).
  Wrapper `(take ...)`, `(view ...)`, `(edit ...)` in a target pattern are
  unwrapped when matching.
- Every required contract method must be supplied by name; otherwise
  compilation fails with "implementation of C for type is missing required
  method 'm'". Methods with default bodies may be omitted. An implementation
  with no method bodies is valid when every method has a default or the
  contract has none.
- The compiler's validation checks required method **names**. Method
  signatures used for argument/result checking come from the implementation's
  `cane` declarations (or the contract default when omitted), so contract and
  implementation signatures should be kept in matching types.
- `Self` inside an implementation method signature/body resolves to the
  concrete target type (including generic arguments from a generic
  implementation). An implementation may write the concrete type instead of
  `Self`.
- Implementations are matched program-wide when a contract method is called or
  a `where` constraint is checked. They are not imported/exported individually.

## Calling contract methods

Contract methods are not called through a special syntax. Call the method by
name with the receiver as the first argument:

```crips
(describe s)
(area (Circle 2.0))
(show pt)
(tag (Named "x"))
```

Resolution looks up the method name across contracts and selects an
implementation whose target matches the receiver's base type (views/edits are
looked through to their inner type). If no matching implementation exists, the
compiler reports "no implementation of contract C for type T". Method
arguments are checked against the selected method signature, with the same
`view`/`edit`/`take` argument rules as ordinary calls. Method-name lookup scans
contracts in the current module, used modules, and Prelude (and then all
loaded modules); it does not require the contract to be in an `export` list.

## `Copy`

Prelude declares `(contract Copy)` with no methods. `Copy` is special-cased by
the compiler:

- `(implement Copy RecordOrChoiceName)` marks that blueprint's values as Copy.
- For a non-generic record target, every field must be Copy; for a choice
  target, every field of every variant must be Copy. Otherwise compilation
  fails with a "cannot implement Copy ... field is not Copy" diagnostic.
- Primitive scalar/text/`Cane`/`Task`/view/edit types are already Copy without
  an implementation. Lists are never Copy.
- Other Prelude contracts (`Release`, `Transfer`, `Share`) exist as
  declarations but are not automatically enforced or invoked by the compiler.

## `where` constraints

A named function (including contract/implementation methods) can require
contract implementations for its type parameters by placing `where` forms in
its body:

```crips
(cane (show-all T) ((xs (List T))) -> Text
  (where (Show T))
  (var out "[")
  ...)
```

- Syntax: `(where (Contract Type))` as a body item. The compiler checks that a
  matching implementation exists for that contract/type; at runtime the form
  is a no-op and contributes no executable step.
- Use repeated `(where (C T))` forms for multiple constraints. A single
  `(where (C1 T) (C2 U))` form is not supported as a multi-constraint list:
  only the first child after `where` is examined, and the nested
  `(where ((C1 T) (C2 U)))` shape is also not handled. Use repeated forms.
- `where` is not allowed inside anonymous closures; the compiler reports
  "where not allowed in closure".
