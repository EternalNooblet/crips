# TextUtil

Source: [`lib/TextUtil.crips`](../../../lib/TextUtil.crips) · [Reference index](../README.md)

Small text-building helpers that are not part of the core `Text` operations.

## Exports

`repeat`, `join-with`

## `repeat`

```crips
(cane repeat ((s Text) (n Int)) -> Text)
```

Returns `s` concatenated `n` times. If `n` is zero or negative, returns the empty string.

## `join-with`

```crips
(cane join-with ((sep Text) (parts (view (List Text)))) -> Text)
```

Joins `parts` with `sep` between adjacent elements. Returns the empty string for an empty list and returns a single element unchanged.
