# BigInt

Source: [`lib/BigInt.crips`](../../../lib/BigInt.crips) · [Reference index](../README.md)

Arbitrary-precision non-negative integers represented as normalized little-endian lists of 30-bit limbs (base 2^30; each limb is `0..1073741823`, zero is the empty list, and normalized values have no trailing zero limbs). Byte conversions use big-endian byte order and carry no sign. All operations are synchronous and pure, allocate new lists, and treat inputs as views. None returns an `Outcome` or validates inputs; callers must supply normalized limbs, canonical residue ranges, and valid moduli, otherwise arithmetic can silently produce wrong results or index out of range. `ModCtx` bundles precomputed Montgomery parameters for modular arithmetic in Montgomery form.

## Exports

`ModCtx`, `mod-ctx-new`, `mod-add`, `mod-sub`, `mod-mul`, `mod-sqr`, `mod-pow`, `mod-inv`, `to-mont`, `from-mont`, `bi-from-bytes`, `bi-to-bytes`, `bi-from-int`, `bi-cmp`, `bi-add`, `bi-sub`, `bi-mul`, `bi-normalize`, `bi-bit-len`, `bi-get-bit`, `bi-zero?`, `bi-byte-len`

## `ModCtx`

```crips
(blueprint ModCtx (mod (List Int)) (n Int) (n0inv Int) (r1 (List Int)) (r2 (List Int)))
```

Blueprint holding precomputed Montgomery context for an odd modulus: `mod` is the normalized modulus limb list `m`; `n` is its limb count; `n0inv` is `-m^-1 mod 2^30` used by Montgomery reduction; `r1` is `R mod m` (the Montgomery representation of 1), where `R = 2^(30n)`; and `r2` is `R^2 mod m`, used by `to-mont`. Construct through `mod-ctx-new`; direct construction skips parameter computation.

## `mod-ctx-new`

```crips
(cane mod-ctx-new ((m0 (view (List Int)))) -> ModCtx)
```

Builds a `ModCtx` from modulus `m`. It normalizes `m`, computes `n0inv` with five Newton iterations modulo `2^30`, and builds `r1` and `r2` by repeated modular doubling (30·n doublings each). The modulus must be positive, odd, greater than one, and non-empty; even/zero moduli or empty lists are not rejected and yield invalid contexts or out-of-range access. No primality check is performed. Pure, allocates a new context, and does not mutate `m`.

## `mod-add`

```crips
(cane mod-add ((ctx (view ModCtx)) (a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Returns `(a + b) mod m` by adding the two normalized limb lists and subtracting `m` once if the sum is at least `m`. Assumes `a` and `b` are canonical residues in `0..m-1`; unreduced operands may leave a result at least `m`. Pure, returns a new normalized list, cannot fail, and has no side effects.

## `mod-sub`

```crips
(cane mod-sub ((ctx (view ModCtx)) (a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Returns `(a - b) mod m`: computes `a - b` when `a >= b`, otherwise `(a + m) - b`. Assumes both operands are canonical residues in `0..m-1`. Pure, returns a new normalized list, cannot fail, and does not mutate its inputs.

## `mod-mul`

```crips
(cane mod-mul ((ctx (view ModCtx)) (a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Performs one Montgomery multiplication: returns `a·b·R^-1 mod m` using `bi-mul` followed by Montgomery reduction. Expects both operands to be canonical values already in Montgomery form (outputs of `to-mont`, other `mod-*` operations, or `mod-ctx-new`'s `r1`) and less than `m`; the result is normalized and remains in Montgomery form. Passing ordinary integers gives a value scaled by `R^-1`, and operands at or above `m` may not be fully reduced. Pure, new list, no error reporting.

## `mod-sqr`

```crips
(cane mod-sqr ((ctx (view ModCtx)) (a (view (List Int)))) -> (List Int))
```

Montgomery squaring, implemented as `mod-mul` on `a` with itself. Same Montgomery-domain and range requirements as `mod-mul`; returns a new normalized Montgomery-form list, pure and non-mutating.

## `mod-pow`

```crips
(cane mod-pow ((ctx (view ModCtx)) (base (view (List Int))) (exp (view (List Int)))) -> (List Int))
```

Modular exponentiation in Montgomery form. `base` must be a Montgomery-form residue and `exp` a normalized, ordinary non-negative big integer. Starts from `r1` (Montgomery 1) and runs square-and-multiply from the most significant bit of `exp`, returning the Montgomery representation of `base^exp` (call `from-mont` for the canonical integer). `exp = 0` returns `r1`. The exponent is not reduced mod anything and runtime is proportional to its bit length. Pure, no mutation, no error reporting.

## `mod-inv`

```crips
(cane mod-inv ((ctx (view ModCtx)) (a (view (List Int)))) -> (List Int))
```

Computes a modular inverse in Montgomery form as `mod-pow(ctx, a, m - 2)`. This is Fermat inversion, so it is correct only for a prime modulus (and `a` a Montgomery residue); non-prime moduli, even moduli, or zero input produce incorrect results rather than an error (zero input yields zero). Pure, allocates a new list, and does not validate `a`.

## `to-mont`

```crips
(cane to-mont ((ctx (view ModCtx)) (a (view (List Int)))) -> (List Int))
```

Converts a canonical integer residue `a` into Montgomery form `a·R mod m` by multiplying by `r2` and reducing. Expects normalized `0 <= a < m`; larger values are not fully reduced and should be reduced first. Pure, returns a new normalized list, no mutation or failure.

## `from-mont`

```crips
(cane from-mont ((ctx (view ModCtx)) (a (view (List Int)))) -> (List Int))
```

Converts a Montgomery-form residue `a` back to the canonical integer `a·R^-1 mod m` via Montgomery reduction. Expects a normalized Montgomery residue less than `m`; returns a normalized canonical list. Pure, no mutation, no error reporting.

## `bi-from-bytes`

```crips
(cane bi-from-bytes ((bs (view (List Int)))) -> (List Int))
```

Converts a big-endian unsigned byte list (`bs[0]` most significant) into normalized base-2^30 limbs; an empty list is zero. Bytes are expected to be in `0..255` (not validated) and the input is only viewed. Pure, returns a new list, cannot fail.

## `bi-to-bytes`

```crips
(cane bi-to-bytes ((a (view (List Int))) (nbytes Int)) -> (List Int))
```

Formats a non-negative big integer as exactly `nbytes` big-endian bytes, left-padded with zeros. If the value needs more than `nbytes` bytes, higher-order bytes are silently truncated; `nbytes <= 0` returns an empty list. Expects normalized limbs. Pure, returns a new list, no mutation or error.

## `bi-from-int`

```crips
(cane bi-from-int ((x Int)) -> (List Int))
```

Converts an `Int` into normalized base-2^30 limbs. Zero returns the empty list; negative values are clamped to zero rather than rejected. Positive values are emitted in 30-bit chunks until exhausted. Pure, no failure.

## `bi-cmp`

```crips
(cane bi-cmp ((a (view (List Int))) (b (view (List Int)))) -> Int)
```

Compares two normalized big integers and returns `-1`, `0`, or `1`. It compares raw list lengths first and then limbs from most to least significant, so both inputs must be normalized; trailing zero limbs can cause an incorrect ordering because the function does not normalize. Pure, views inputs, no mutation or side effects.

## `bi-add`

```crips
(cane bi-add ((a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Adds two non-negative big integers limb-by-limb with carry and returns a normalized new list. Inputs are views and need not be normalized (extra zero limbs are stripped from the result). Pure, no error reporting.

## `bi-sub`

```crips
(cane bi-sub ((a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Computes `a - b` assuming `a >= b`, iterating over `a`'s limbs with borrow and normalizing the result. If `a < b`, the unresolved borrow is discarded and the result is invalid rather than negative or an error. Pure, new list, no mutation.

## `bi-mul`

```crips
(cane bi-mul ((a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Schoolbook multiplication in base `2^30`, returning a normalized new list. If either operand is empty (zero), the result is empty. Limbs are expected to be within `0..MASK`; no mutation or errors. Pure, no side effects.

## `bi-normalize`

```crips
(cane bi-normalize ((a (view (List Int)))) -> (List Int))
```

Returns a new copy of the limb list with trailing zero high limbs removed; all-zero or empty input yields the empty list (zero). The input view is not modified and limbs are not range-checked. Pure, cannot fail.

## `bi-bit-len`

```crips
(cane bi-bit-len ((a (view (List Int)))) -> Int)
```

Returns the bit length of the value: `0` for normalized zero, otherwise `30·(n-1)` plus the bit length of the top limb. Because it uses the supplied list length directly, the input must be normalized; trailing zero limbs overestimate the result. Pure, no error.

## `bi-get-bit`

```crips
(cane bi-get-bit ((a (view (List Int))) (idx Int)) -> Int)
```

Returns the bit at zero-based index `idx` from the least significant bit (`0` or `1`), using limb `idx / 30` and shift `idx % 30`. Returns `0` when the limb index is beyond the list length. `idx` must be non-negative and the list normalized for consistent behavior. Pure, no side effects or error reporting.

## `bi-zero?`

```crips
(cane bi-zero? ((a (view (List Int)))) -> Bool)
```

Returns `true` when the normalized value is zero, meaning the list is empty or contains only zero limbs. Does not mutate and cannot fail.

## `bi-byte-len`

```crips
(cane bi-byte-len ((a (view (List Int)))) -> Int)
```

Returns the minimum number of bytes needed to represent the value, `ceil(bi-bit-len / 8)` (or `0` for zero). Expects normalized input because it delegates to `bi-bit-len`. Pure, no errors or side effects.
