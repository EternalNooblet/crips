# Blueprints: records and choices

`blueprint` defines either a record or a choice type. A blueprint is a record
unless it contains one or more `(case ...)` entries; if any `case` appears,
every child must be a `case` entry.

## Records

```crips
(blueprint Point
  (x Int)
  (y Int))

(blueprint (Pair A B)
  (first A)
  (second B))

(blueprint Empty)
```

- Fields are `(field-name Type)` in positional order.
- Zero-field records are allowed (`(blueprint Empty)`).
- Generic blueprints declare parameters in the name position:
  `(blueprint (Name T ...) ...)`; defaults use `(T Default)`.
- Construction is positional, in field order:
  `(Point 3 4)`, `(Pair 1 "one")`, `(Empty)`.
- Type arguments on construction are inferred from the expected type or from
  field arguments. Annotating a binding is a common way to choose a generic
  instance: `(let p (Pair Int Text) (Pair 1 "one"))`.
- Field read: `(get value field-name)`. `value` may be a record, or a `view`/
  `edit` of a record; field names must exist.
- Field write: `(put! place field-name value)` returns `()`. `place` must be a
  mutable location (a `var` binding, an `edit` parameter, or a field reached
  through a mutable place). `let` bindings and `view` parameters are not
  mutable.
- Records cannot be compared with `==`/`!=`; matching/destructuring is done
  with `match` (see [Pattern matching](pattern-matching.md)).
- Records constructed from borrows (views or values carrying borrow origins)
  propagate those origins; see [Ownership](ownership.md).

## Choices (variants)

```crips
(blueprint Shape
  (case Circle (radius Float))
  (case Rect (width Float) (height Float)))

(blueprint MaybeInt
  (case Just (value Int))
  (case Nothing))
```

- Each variant is `(case VariantName (field Type) ...)`. Variant fields are
  named for documentation/pattern order but construction is positional.
- Zero-field variants are written `(case Nothing)` and constructed as
  `(Nothing)`.
- A generic choice is written like a generic record:
  `(blueprint (Either A B) (case Left (l A)) (case Right (r B)))`.
- Construction uses the variant name as the constructor:
  `(Circle 2.0)`, `(Rect 3.0 4.0)`, `(Just 9)`, `(Nothing)`.
  Variant constructors are resolved by name in the current module, non-aliased
  imports, or Prelude; see [Modules](modules.md) for variant visibility.
  Expected result types constrain generic variant constructors:
  `(let l (Either Int Text) (Left 7))`.
- `get` does not access choice payloads; use `match` or constructor patterns:
  `((Circle r) ...)`, `((Rect w h) ...)`, `((Nothing) ...)`.
- Choices cannot be compared with `==`/`!=`.
- A choice can be made Copy with `(implement Copy Name)` when all fields of
  all variants are Copy. The Prelude uses this for `CancellationToken` and
  `Ordering`.

## Value formatting

`format`/`println`/`panic` convert records and choices to text
structurally: records print as `(BlueprintName field1 field2 ...)` and choices
print as `(VariantName field1 ...)` using field order and recursive value
formatting. `Ordering`/`Outcome`/`Maybe` values follow the same rule; use
`match` for custom formatting.
