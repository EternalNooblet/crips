# Math

Source: [`lib/Math.crips`](../../../lib/Math.crips) · [Reference index](../README.md)

Small integer math helpers.

## Exports

`clamp`, `gcd`, `min3`, `max3`, `square`

## `clamp`

```crips
(cane clamp ((x Int) (lo Int) (hi Int)) -> Int)
```

Clamps `x` to the inclusive range from `lo` to `hi`.

## `gcd`

```crips
(cane gcd ((a Int) (b Int)) -> Int)
```

Returns the non-negative greatest common divisor of `a` and `b`.

## `min3`

```crips
(cane min3 ((a Int) (b Int) (c Int)) -> Int)
```

Returns the smallest of `a`, `b`, and `c`.

## `max3`

```crips
(cane max3 ((a Int) (b Int) (c Int)) -> Int)
```

Returns the largest of `a`, `b`, and `c`.

## `square`

```crips
(cane square ((x Int)) -> Int)
```

Returns `x` multiplied by itself.
