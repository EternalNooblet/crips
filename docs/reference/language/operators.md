# Operators

All operators are prefix forms; there is no infix syntax. Arithmetic and
comparison forms are compiler builtins, checked by the elaborator and emitted
inline.

## Arithmetic

```
(+ a b ...)
(- a)                 ; unary negation (one operand only)
(- a b ...)
(* a b ...)
(/ a b ...)
(% a b ...)
```

- All except unary `-` require at least two operands and fold left to right
  (`(+ 1 2 3)` = `(+ (+ 1 2) 3)`). `(+ 1)` and `(* 2)` are rejected.
- Operands must be numeric types `Int`, `U64`, or `Float`; the operand types
  must match. Views/edits are dereferenced for arithmetic.
- `Int` arithmetic is signed 64-bit, `U64` unsigned 64-bit; `Float` is
  64-bit. Integer `/` truncates toward zero and `%` is the corresponding
  remainder.
- **Mixed `Int`/`Float` arithmetic is not reliably supported**: the checker
  currently promotes the result type to `Float` when mixing them, but code
  generation does not convert the integer operand. Do not rely on mixed
  arithmetic.
- **`Float` `%` is not a remainder**: the checker accepts it, but code
  generation performs floating division. Use integers for `%`.
- Unary `-` accepts `Int`, `U64`, or `Float` and subtracts from integer `0` in
  the emitted form; for `U64` use unsigned arithmetic with care.
- Overflow/underflow behavior depends on build mode; see
  [Runtime checks](errors.md#runtime-checks).

## Comparison

```
(== a b)  (!= a b)
(< a b)   (<= a b)   (> a b)   (>= a b)
```

- Exactly two operands; both must unify to the same type (views/edits are
  dereferenced).
- `==`/`!=` are allowed for primitive scalar types, `Text`, `Char`, views/edits
  of those, and other same-typed values except that records, choices, and lists
  are explicitly rejected with "cannot compare ...". `Text` equality compares
  bytes.
- Ordering `<`, `<=`, `>`, `>=` requires one of `Int`, `U64`, `Float`, `Char`,
  or `Text` (after dereferencing views/edits). `Bool` is not ordered.
- **Ordering on `Text` is not lexicographic**: the type checker permits it, but
  code generation compares the text pointer values. Use explicit text
  comparison logic if you need ordering.
- Results are `Bool`.

## Logical

```
(and a b ...)
(or a b ...)
(not a)
```

- `and`/`or` require at least two operands; all operands must be `Bool`;
  operands evaluate left to right and short-circuit (`and` stops on false, `or`
  stops on true). Result is `Bool`.
- `not` requires exactly one `Bool`.

## Bitwise and shifts

```
(& a b)   (| a b)   (^ a b)
(<< a b)  (>> a b)
```

- Exactly two operands. The first must be `Int` or `U64` (views/edits
  dereferenced); the second is coerced to `Int`. Result has the type of the
  first operand.
- `>>` emits a logical (zero-filling) right shift for both `Int` and `U64`,
  not an arithmetic sign-extending shift.
- In hardened mode the shift count must be in `0..63`; otherwise a runtime
  panic occurs. In default mode the shift count is used as the x86 shift count
  (masked by the hardware). There is no unary bitwise-not operator builtin.
- There is no logical/boolean `&`/`|`/`^`; use `and`/`or` for booleans.

## `min`, `max`, `abs`

```
(min a b)
(max a b)
(abs a)
```

- `min`/`max` take exactly two operands of the same type. Code generation
  compares them with signed integer comparison, so they are reliable for
  `Int`/`Char` values; unsigned `U64` high-bit values and `Float` operands are
  not reliably ordered by the current implementation.
- `abs` takes one `Int` or `Float` operand at the type level, but code
  generation negates the raw representation as a signed integer. It is
  reliable for `Int`; `Float` `abs` is not implemented correctly. Hardened mode
  checks overflow for `Int` `abs`.

## Unchecked arithmetic

```
(unchecked-add a b ...)
(unchecked-mul a b ...)
```

- Same arity and numeric-type rules as `+` and `*`.
- In hardened mode these skip the overflow/underflow trap for the operation;
  in default mode ordinary `+`/`*` already perform wrapping machine
  arithmetic. There are no `unchecked-sub`, `unchecked-div`, or
  `unchecked-mod` builtins.
- They are accepted anywhere; the compiler does not require them to be inside
  `unsafe`.

## Runtime condition of checks

In the default build, arithmetic wraps at the machine width and division by
zero is left to the hardware. In hardened build mode, `+`, `-`, `*`,
division/modulo, and `abs` insert runtime checks (except the explicit
`unchecked-add`/`unchecked-mul` operations). Bounds/text/shift checks follow
the same build-mode gate; see [Runtime checks](errors.md#runtime-checks).
