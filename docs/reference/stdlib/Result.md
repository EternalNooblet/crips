# Result

Source: [`lib/Result.crips`](../../../lib/Result.crips) · [Reference index](../README.md)

Helpers for transforming and extracting values from `Outcome`.

## Exports

`unwrap-or`, `map-ok`, `map-err`

## `unwrap-or`

```crips
(cane (unwrap-or T E) ((o (take (Outcome T E))) (fallback (take T))) -> T)
```

Consumes an `Outcome` and returns the contained success value, or `fallback` when it is an error.

## `map-ok`

```crips
(cane (map-ok T U E) ((o (take (Outcome T E))) (f (Cane (T) -> U))) -> (Outcome U E))
```

Consumes an `Outcome` and applies `f` to the success value, leaving an error unchanged.

## `map-err`

```crips
(cane (map-err T E F) ((o (take (Outcome T E))) (f (Cane (E) -> F))) -> (Outcome T F))
```

Consumes an `Outcome` and applies `f` to the error value, leaving a success unchanged.
