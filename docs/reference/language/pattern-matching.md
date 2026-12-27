# Pattern matching

```crips
(match subject
  (pattern body-form ...)
  (pattern (when guard-expr) body-form ...))
```

- `match` takes a subject expression followed by one or more arms.
- If the subject has type `view T` or `edit T`, it is dereferenced to `T`
  before matching.
- An arm is `(pattern body...)` or `(pattern (when guard) body...)`.
  A guard is exactly `(when BoolExpr)`. If the guard is false, matching
  continues with the next arm.
- Multiple body forms in an arm form an implicit sequence; the arm's value is
  its last form. All arm result types must unify (with `Never` arms adopting
  the other type).
- A guard may not move a non-Copy value (moving inside a match guard is a
  compile-time error).
- Matching does not move/consume the subject variable; it remains usable after
  the match, subject to normal move tracking in the arms.

## Pattern grammar

| Pattern | Meaning |
| --- | --- |
| `_` | wildcard, matches anything |
| `name` | any symbol other than `_`, `true`, `false` binds a new immutable local for that arm |
| `true`, `false` | boolean literal pattern; subject must be `Bool` |
| integer literal | `Int` or `U64` pattern; subject must be integer (`Int` or `U64`) |
| `(or pat ...)` | matches if any alternative matches |
| `(Variant pat ...)` | choice variant pattern with one subpattern per variant field (exact arity) |
| `(RecordName pat ...)` | record pattern with one subpattern per field (exact arity, in field order) |

Constraints and omissions:

- Patterns are supported for `Bool`, `Int`, `U64`, choices, and records.
  Float, `Char`, `Text`, unit, and list patterns have no constructor syntax;
  only `_`, a binding, or an `or` of those can match them. In particular `()`
  is not a valid pattern; match unit with `_`.
- Variant names in patterns are the bare variant name, e.g. `((Just x)...)`.
  Record pattern heads must match the record blueprint name, e.g.
  `((Point x y)...)`.
- Choice/record patterns require exactly the declared number of fields; there
  is no `..` rest pattern and no named field pattern syntax.
- Nested patterns work in both variant and record fields:

```crips
(match n
  ((Nested (Point x y) (Just v)) (+ (+ x y) v))
  ((Nested (Point x y) (Nothing)) (+ x y)))
```

- Or-patterns with literal alternatives are tested, e.g. `((or 0 1) "small")`.
  Or-pattern binders are not tested/specified; use separate arms when binding
  values.
- Pattern bindings are immutable (`let`-like); `put!` cannot target them.

## Guards

```crips
(match n
  (_ (when (> n 0)) 1)
  (_ (when (< n 0)) -1)
  (_ 0))
```

Guards must be `Bool`. A guarded arm does not count toward exhaustiveness.

## Exhaustiveness

The compiler requires every `match` to be exhaustive at compile time;
otherwise it reports "non-exhaustive match on Type". Arm order is significant,
and guarded arms are excluded from the coverage check. Ignoring guarded arms:

- **Bool**: both `true` and `false` must be covered.
- **Choice**: every variant must be covered, and for each variant every field
  pattern must recursively cover that field's type. Binders and `_` cover a
  whole type at their position. `or` alternatives are flattened for coverage.
- **Record**: a record pattern (or binder/wildcard) must cover the value, and
  each field position must recursively cover its field type across the record
  patterns.
- **All other types** (including `Int`, `U64`, `Float`, `Char`, `Text`, unit):
  at least one unguarded wildcard `_` or binding pattern is required, because
  literal coverage is not computed for these types.

Verified examples:

```crips
(match b
  (true 1)
  (false 0))

(match m
  ((Just x) x)
  ((Nothing) d))
```

A match over Bool with only `true`, or a choice match missing a variant, is a
compile-time error (`bad_match_bool.crips`, `bad_match_choice.crips`).
