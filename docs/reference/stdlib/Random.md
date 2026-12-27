# Random

Source: [`lib/Random.crips`](../../../lib/Random.crips) · [Reference index](../README.md)

Deterministic pseudo-random state and OS-backed secure random helpers. `Rng` is a small linear congruential generator for reproducible sequences; `secure-*` functions use the native random source and are suitable when unpredictability matters.

## Exports

`Rng`, `seed`, `next-u64`, `next-range`, `secure-random-u64`, `secure-random-bytes`, `secure-random-range`

## `Rng`

```crips
(blueprint Rng (state U64))
```

Mutable pseudo-random generator state. Advance it with `next-u64` or `next-range`; those functions take `edit Rng`.

## `seed`

```crips
(cane seed ((value U64)) -> Rng)
```

Creates an `Rng` from `value`. A zero seed is replaced with the fixed nonzero constant `0x9e3779b97f4a7c15`, so seeding with `0` and with that constant produce the same initial state.

## `next-u64`

```crips
(cane next-u64 ((r (edit Rng))) -> U64)
```

Advances `r` with the 64-bit LCG and returns the new state. Deterministic for a given starting state.

## `next-range`

```crips
(cane next-range ((r (edit Rng)) (bound U64)) -> U64)
```

Returns a value in `[0, bound)`. For `bound == 0` it returns `0` without advancing the state; otherwise it advances `r` once and returns `next-u64 % bound` (modulo reduction, so it is not rejection-sampled).

## `secure-random-u64`

```crips
(cane secure-random-u64 () -> Int)
```

Returns 64 bits from the platform secure random source as an integer.

## `secure-random-bytes`

```crips
(cane secure-random-bytes ((n Int)) -> (List Int))
```

Returns `n` secure random bytes as a list of integers in `0..255`. For `n <= 0` returns an empty list. Bytes are extracted from successive 64-bit random words.

## `secure-random-range`

```crips
(cane secure-random-range ((bound Int)) -> Int)
```

Returns an unbiased secure random value in `[0, bound)` using rejection sampling. For `bound <= 1` it returns `0`.
