# Collections

Source: [`lib/Collections.crips`](../../../lib/Collections.crips) · [Reference index](../README.md)

Basic helpers for lists of integers. List arguments are borrowed with `view`, so the source lists are not consumed.

## Exports

`sum-ints`, `max-int`, `contains-int`, `reverse-ints`

## `sum-ints`

```crips
(cane sum-ints ((xs (view (List Int)))) -> Int)
```

Returns the sum of all integers in `xs`, or `0` for an empty list.

## `max-int`

```crips
(cane max-int ((xs (view (List Int))) (fallback Int)) -> Int)
```

Returns the largest integer in `xs`. When `xs` is empty, returns `fallback` instead.

## `contains-int`

```crips
(cane contains-int ((xs (view (List Int))) (want Int)) -> Bool)
```

Returns `true` if any element of `xs` equals `want`.

## `reverse-ints`

```crips
(cane reverse-ints ((xs (view (List Int)))) -> (List Int))
```

Returns a new list containing the elements of `xs` in reverse order. The input list is unchanged.
