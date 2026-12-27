# Ecc

Source: [`lib/Ecc.crips`](../../../lib/Ecc.crips) · [Reference index](../README.md)

Elliptic-curve primitives for the NIST prime curves P-256, P-384, and P-521 (short Weierstrass `y² = x³ - 3x + b`) plus X25519 (RFC 7748). Big integers are BigInt limb lists; curve point coordinates use Montgomery form internally, while affine/public/key outputs and signatures use big-endian byte lists. All functions are synchronous and pure, only view their inputs, and never return `Outcome`: verification and validation return `Bool`, invalid peer keys return an empty byte list, and callers must satisfy range, normalization, and hashing requirements. X25519 byte inputs are 32-byte little-endian arrays.

## Exports

`Curve`, `p256`, `p384`, `p521`, `curve-len`, `Point`, `Affine`, `point-infinity`, `point-is-inf?`, `point-double`, `point-add`, `point-affine`, `scalar-mult`, `base-point`, `point-from-affine`, `point-on-curve?`, `ecdsa-verify`, `ecdsa-sign`, `ecdh-shared`, `random-scalar`, `public-key-bytes`, `x25519`, `x25519-public`, `x25519-shared`, `hex-bytes`

## `Curve`

```crips
(blueprint Curve (pctx ModCtx) (nctx ModCtx) (p (List Int)) (n (List Int)) (b (List Int)) (gx (List Int)) (gy (List Int)))
```

Blueprint describing one prime curve: `pctx` is the `ModCtx` for the prime field modulus `p`; `nctx` is the `ModCtx` for the subgroup order `n`; `p` and `n` are normalized BigInt limb lists; `b` is the curve constant in `y² = x³ - 3x + b`; and `gx`, `gy` are the affine base-point coordinates as canonical BigInt limbs. The implementation assumes prime `p` and `n`, coefficient `a = -3`, and complete/generator points as stored by the built-in constructors; custom `Curve` values are not validated.

## `p256`

```crips
(cane p256 () -> Curve)
```

Returns a newly allocated `Curve` for NIST P-256 (secp256r1) with its standard prime, order, `b`, and generator coordinates, and initialized `pctx`/`nctx`. Deterministic, pure, no errors. Its coordinate width is 32 bytes.

## `p384`

```crips
(cane p384 () -> Curve)
```

Returns a newly allocated `Curve` for NIST P-384 (secp384r1). Deterministic, pure, no errors. Its coordinate width is 48 bytes.

## `p521`

```crips
(cane p521 () -> Curve)
```

Returns a newly allocated `Curve` for NIST P-521 (secp521r1). Deterministic, pure, no errors. Its coordinate width is 66 bytes (521 bits fit with leading zero bits in fixed-width encodings).

## `curve-len`

```crips
(cane curve-len ((c (view Curve))) -> Int)
```

Returns the curve's fixed coordinate byte width, `ceil(bitlen(p)/8)` (`32`, `48`, or `66` for the built-in curves). Used for fixed-width coordinate/scalar byte encodings. Expects normalized `p`; pure, view only, cannot fail.

## `Point`

```crips
(blueprint Point (x (List Int)) (y (List Int)) (z (List Int)))
```

Blueprint for a projective/Jacobian point: `x`, `y`, and `z` are BigInt limb lists. Coordinates are in Montgomery form relative to `pctx`; infinity is represented by a zero `z` (the canonical `point-infinity` uses empty `x`, `y`, and `z`). Points returned by library operations own new lists; passing raw canonical affine coordinates as a `Point` is not equivalent and will compute incorrectly. Direct field mutation outside the module is unsupported.

## `Affine`

```crips
(blueprint Affine (x (List Int)) (y (List Int)))
```

Blueprint for an affine point with canonical (non-Montgomery) BigInt limb lists `x` and `y`. `point-affine` returns empty `x`/`y` to represent infinity. `point-from-affine` and `point-on-curve?` do not treat empty coordinates as infinity specially, so validate or check infinity as needed.

## `point-infinity`

```crips
(cane point-infinity () -> Point)
```

Returns the canonical point at infinity as `Point` with empty `x`, `y`, and `z` lists. Pure, allocates a new value, no error.

## `point-is-inf?`

```crips
(cane point-is-inf? ((p (view Point))) -> Bool)
```

Returns `true` when the point's `z` coordinate is zero (`bi-zero?`, covering an empty or all-zero limb list), otherwise `false`. It ignores `x` and `y`, so any zero-`z` point is considered infinity. Pure, view only, cannot fail.

## `point-double`

```crips
(cane point-double ((c (view Curve)) (p (view Point))) -> Point)
```

Jacobian doubling on the curve (using the `a = -3` formulas) in Montgomery coordinates. Returns infinity if the input is infinity or has `y = 0`; otherwise returns a new `Point` computed with `pctx`. Does not check that the point lies on the curve or that coordinates are reduced; inputs are assumed valid. Pure, no mutation, no error reporting.

## `point-add`

```crips
(cane point-add ((c (view Curve)) (p (view Point)) (q (view Point))) -> Point)
```

Jacobian addition of two points on the same curve. If either input is infinity, returns a normalized copy of the other; otherwise computes `U1`, `U2`, `S1`, `S2` and, when the points share the same affine location (`H = 0`), calls `point-double` when `R = 0` or returns infinity when `R != 0`; otherwise uses the full addition formula. Expects valid Montgomery-form points and does not validate on-curve membership. Pure, returns a new `Point`, no mutation or errors.

## `point-affine`

```crips
(cane point-affine ((c (view Curve)) (p (view Point))) -> Affine)
```

Converts a projective point to affine coordinates. Returns `Affine` with empty lists for infinity; otherwise inverts `z` modulo `p` (Fermat inversion, relying on prime `p`) and returns canonical `x = x/z²` and `y = y/z³` via `from-mont`. Pure, new lists, no mutation; malformed/non-invertible points are not handled as errors.

## `scalar-mult`

```crips
(cane scalar-mult ((c (view Curve)) (k (view (List Int))) (p (view Point))) -> Point)
```

Computes `k·P` by binary double-and-add, scanning bits of normalized non-negative BigInt `k` from most significant to least significant. `k = 0` yields infinity. The scalar is not reduced mod `n`, `P` is not validated or checked for infinity/on-curve, and results are new Montgomery-coordinate points. Pure, no mutation, runtime linear in the bit length of `k`.

## `base-point`

```crips
(cane base-point ((c (view Curve))) -> Point)
```

Returns the curve generator as a new `Point` in Montgomery form, converting stored `gx`/`gy` with `to-mont` and setting `z` to `r1` (Montgomery 1). Pure, deterministic, no errors.

## `point-from-affine`

```crips
(cane point-from-affine ((c (view Curve)) (a (view Affine))) -> Point)
```

Converts canonical affine coordinates `x`,`y` to a Montgomery-form `Point` with `z = r1`, via `to-mont`. Does not validate on-curve membership or that `0 <= x,y < p`; empty affine coordinates become zero coordinates with non-zero `z` (not infinity), so callers must validate first. Pure, allocates new lists, no error.

## `point-on-curve?`

```crips
(cane point-on-curve? ((c (view Curve)) (a (view Affine))) -> Bool)
```

Validates an affine point for the built-in `a = -3` curve model: returns `false` if `x` or `y` is zero (this also rejects infinity/empty coordinates) or if either is greater than or equal to `p`; otherwise verifies `y² ≡ x³ - 3x + b (mod p)` using Montgomery arithmetic. Coordinates are canonical BigInt limbs. Pure, no mutation, returns only `Bool`; does not check subgroup order.

## `ecdsa-verify`

```crips
(cane ecdsa-verify ((c (view Curve)) (pubx (view (List Int))) (puby (view (List Int))) (hash (view (List Int))) (rb (view (List Int))) (sb (view (List Int)))) -> Bool)
```

Verifies an ECDSA signature over an externally supplied digest. `pubx`, `puby` are canonical BigInt limbs; `rb`, `sb` are big-endian byte lists for `r` and `s`; `hash` is raw digest bytes (not hashed internally). Returns `false` if `r` or `s` is zero or `>= n`, if the public key fails `point-on-curve?`, or if the computed point is infinity or its x-coordinate mod `n` differs from `r`. Otherwise computes `z` from the first `min(len(hash), curve-len)` bytes big-endian, `w = s^-1 mod n`, `u1 = z·w`, `u2 = r·w`, and `R = u1·G + u2·Q`. Reduction of `z` subtracts `n` at most eight times, so unusually large prefixes (notably 66-byte values on P-521) may remain unreduced; normal digest prefixes are fine. Does not enforce low-S or hash length. Pure, view inputs, no `Outcome`, malformed inputs generally return `false`.

## `ecdsa-sign`

```crips
(cane ecdsa-sign ((c (view Curve)) (priv (view (List Int))) (hash (view (List Int))) (seed (view (List Int)))) -> (List Int))
```

Produces an ECDSA signature as `bi-to-bytes(r, curve-len) || bi-to-bytes(s, curve-len)` (big-endian, `2·curve-len` bytes) from private scalar `priv` (canonical BigInt limbs), raw digest `hash`, and `seed`. Computes `z` from the hash prefix like `ecdsa-verify` (same eight-subtraction reduction caveat), derives `k = random-scalar(c, seed)`, `r = x(k·G) mod n`, and `s = k^-1·(z + r·priv) mod n`. The result is deterministic given `seed`; `seed` is not hashed/mixed here, so callers must supply a strong unique seed per signature. It does not validate `priv` range, hash length, or that `r`/`s` are nonzero, and returns no error. Pure, no mutation.

## `ecdh-shared`

```crips
(cane ecdh-shared ((c (view Curve)) (priv (view (List Int))) (peerx (view (List Int))) (peery (view (List Int)))) -> (List Int))
```

Computes the ECDH x-coordinate shared secret: validates peer affine coordinates `peerx`,`peery` with `point-on-curve?`, multiplies the peer point by canonical scalar `priv`, and returns the affine x-coordinate as exactly `curve-len` big-endian bytes. Returns an empty list if the peer point is invalid/off-curve or the product is infinity. `priv` is not range-reduced or checked and no KDF/hash is applied; the output is the raw field x-coordinate. Pure, view inputs, no `Outcome`.

## `random-scalar`

```crips
(cane random-scalar ((c (view Curve)) (seed (view (List Int)))) -> (List Int))
```

Deterministically maps a seed byte list to a scalar: takes the first `min(len(seed), curve-len)` bytes as a big-endian integer, reduces it modulo `n` with at most eight subtractions, and returns `1` if the result is zero. Empty/zero seed therefore yields `1`. This is not a randomness source or CSPRNG, performs no hashing, truncates longer seeds, and for P-521 high-valued 66-byte prefixes the bounded reduction may leave a value `>= n`. Callers must provide uniformly random full-width seed bytes. Pure, no errors.

## `public-key-bytes`

```crips
(cane public-key-bytes ((c (view Curve)) (priv (view (List Int)))) -> (List Int))
```

Computes `priv·G` and returns the uncompressed affine public key as `x || y`, each exactly `curve-len` big-endian bytes (total `2·curve-len`, no `0x04` prefix). `priv` is canonical BigInt limbs and is not range-checked; if the product is infinity (for example `priv = 0` or a multiple of `n`), `point-affine` returns empty coordinates and the result is `2·curve-len` zero bytes rather than an error. Pure, no mutation, deterministic.

## `x25519`

```crips
(cane x25519 ((scalar (view (List Int))) (u (view (List Int)))) -> (List Int))
```

Computes the RFC 7748 X25519 scalar multiplication `scalar · u` over `GF(2^255 - 19)`. Both `scalar` and `u` must be at least 32 bytes; only the first 32 bytes are used, and shorter lists will access out of range. Reduces scalar and `u` bytes to 8 bits each, clamps the scalar (clears the low three bits of byte 0, clears the top bit and sets bit 6 of byte 31), masks the top bit of `u`, interprets `u` little-endian, and runs the Montgomery ladder with constant 121665, returning 32 little-endian bytes. Pure, no mutation; does not reject low-order inputs or all-zero outputs, and the ladder uses data-dependent conditional branches rather than a documented constant-time implementation. No `Outcome` error.

## `x25519-public`

```crips
(cane x25519-public ((priv (view (List Int)))) -> (List Int))
```

Returns the 32-byte little-endian X25519 public key for private scalar bytes `priv`, computed as `x25519(priv, base)` where base is the 32-byte little-endian encoding of 9. Requires `priv` to be at least 32 bytes (first 32 used; shorter accesses out of range); same clamping and no-error behavior as `x25519`. Pure, no mutation.

## `x25519-shared`

```crips
(cane x25519-shared ((priv (view (List Int))) (peer (view (List Int)))) -> (List Int))
```

Returns the 32-byte little-endian X25519 shared secret `x25519(priv, peer)`. Requires both byte lists to be at least 32 bytes (only first 32 used; shorter accesses out of range). Does not reject low-order peers or an all-zero result, and has no `Outcome`. Pure, no mutation.

## `hex-bytes`

```crips
(cane hex-bytes ((s (view Text))) -> (List Int))
```

Decodes hex text into a byte list by reading character pairs high nibble then low nibble, case-insensitive for `0-9`, `a-f`, and `A-F`. Non-hex characters are not rejected and decode as value `0` via the helper fallback; the input must have even length because the final loop reads `i+1`, and odd lengths index past the end. No `0x` prefix handling, whitespace stripping, mutation, or error return. Pure; empty text yields an empty list.
