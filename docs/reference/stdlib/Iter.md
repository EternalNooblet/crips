# Iter

Source: [`lib/Iter.crips`](../../../lib/Iter.crips) · [Reference index](../README.md)

Synchronous list iteration helpers for `List Int`, `List Text`, and callback-driven transforms. Every operation borrows its input list with `view`, calls its closure in element order on the current thread without parallelism, and never mutates the input list. Transforms, filters, zips, and slices return newly allocated lists; reductions and searches return scalars or `Outcome`. There is no stored iterator state, no error reporting inside the loops, and no concurrency support beyond ordinary callback execution. Callbacks are borrowed `Cane` closures; their side effects run in iteration order, and sharing mutable state across threads requires external synchronization.

## Exports

`IntPair`, `map-ints`, `map-texts`, `filter-ints`, `filter-texts`, `fold-ints`, `sum`, `zip-ints`, `find-int`, `any-int`, `all-int`, `take-ints`, `drop-ints`, `take-texts`, `drop-texts`, `flat-map-ints`

## `IntPair`

```crips
(blueprint IntPair (a Int) (b Int))
```

Blueprint representing a pair of integers produced by `zip-ints`. Field `a` is the element from the first list and field `b` is the element from the second list at the same index. Values are constructed positionally as `(IntPair a b)`.

## `map-ints`

```crips
(cane map-ints ((xs (view (List Int))) (f (view (Cane (Int) -> Int)))) -> (List Int))
```

Applies `f` once to each element of `xs` from left to right and returns a new `List Int` containing the results in the same order. The returned list always has the same length as `xs` (an empty list for empty input). `xs` is only viewed and `f` is borrowed; no error value is produced, and any panic or side effect originates in `f`. Execution is synchronous and single-threaded.

## `map-texts`

```crips
(cane map-texts ((xs (view (List Text))) (f (view (Cane (Text) -> Text)))) -> (List Text))
```

Applies `f` once to each element of `xs` from left to right and returns a new `List Text` of results in the same order. Empty input yields an empty list, `xs` is only viewed, and `f` is borrowed. No error is returned; callback panics or side effects propagate from `f`. Runs synchronously on the calling thread.

## `filter-ints`

```crips
(cane filter-ints ((xs (view (List Int))) (pred (view (Cane (Int) -> Bool)))) -> (List Int))
```

Returns a new `List Int` containing each element of `xs` for which `pred` returns `true`, preserving original order. `pred` is called once for every element from left to right without short-circuiting, even after enough matches are found. `xs` is viewed, not mutated, and no error is produced; callback side effects occur in element order.

## `filter-texts`

```crips
(cane filter-texts ((xs (view (List Text))) (pred (view (Cane (Text) -> Bool)))) -> (List Text))
```

Returns a new `List Text` containing each element of `xs` for which `pred` returns `true`, preserving original order. `pred` is called once for every element from left to right without short-circuiting. `xs` is viewed, not mutated, and no error is produced; callback side effects occur in element order.

## `fold-ints`

```crips
(cane fold-ints ((xs (view (List Int))) (init Int) (f (view (Cane (Int Int) -> Int)))) -> Int)
```

Performs a left fold over `xs`: the accumulator starts as `init`, then for each element `x` in order the accumulator becomes `f(acc, x)`, and the final accumulator is returned. An empty list returns `init`. `xs` is viewed, `f` is borrowed, callbacks run once per element in order, and no error value exists; callback side effects and panics follow normal execution.

## `sum`

```crips
(cane sum ((xs (view (List Int)))) -> Int)
```

Returns the arithmetic sum of all integers in `xs` by folding from `0` with integer addition. An empty list returns `0`. `xs` is viewed and not mutated; ordinary `Int` addition is used and there is no `Outcome` or error return.

## `zip-ints`

```crips
(cane zip-ints ((xs (view (List Int))) (ys (view (List Int)))) -> (List IntPair))
```

Returns a new `List IntPair` of length `min(len xs, len ys)`. The i-th pair is `(IntPair xs[i] ys[i])`; excess elements of the longer list are ignored, and an empty input list yields an empty result. Both lists are only viewed and neither is mutated; no error is produced.

## `find-int`

```crips
(cane find-int ((xs (view (List Int))) (pred (view (Cane (Int) -> Bool)))) -> (Outcome Int Problem))
```

Scans `xs` from left to right, calling `pred` until it first returns `true`. On a match it stops scanning (predicate is not called again) and returns `Ok x` containing the matching element's value, not its index. If no element matches, returns `Err` with a `Problem` whose code is `"problem"`, message is `"no matching element"`, and context is empty. `xs` is viewed, `pred` is borrowed, and any side effects before the match run in order.

## `any-int`

```crips
(cane any-int ((xs (view (List Int))) (pred (view (Cane (Int) -> Bool)))) -> Bool)
```

Returns `true` as soon as `pred` returns `true` for any element, stopping the scan immediately; remaining elements are not tested. Returns `false` when no element matches, including for an empty list. `xs` is viewed and no error value is produced; predicate side effects before the stop occur in order.

## `all-int`

```crips
(cane all-int ((xs (view (List Int))) (pred (view (Cane (Int) -> Bool)))) -> Bool)
```

Returns `true` when `pred` returns `true` for every element, stopping at the first `false` result so later elements are not tested. An empty list returns `true` (vacuous truth). `xs` is viewed and no error value is produced; predicate side effects before the stop occur in order.

## `take-ints`

```crips
(cane take-ints ((xs (view (List Int))) (n Int)) -> (List Int))
```

Returns a new `List Int` containing the first `min(max(n, 0), len xs)` elements. When `n <= 0` the result is empty; when `n >= len xs` all elements are copied into a new list. `xs` is viewed and unchanged; no panic or error is produced.

## `drop-ints`

```crips
(cane drop-ints ((xs (view (List Int))) (n Int)) -> (List Int))
```

Returns a new `List Int` containing elements of `xs` from index `max(n, 0)` onward. When `n <= 0` all elements are copied; when `n >= len xs` the result is empty. `xs` is viewed and unchanged; no panic or error is produced.

## `take-texts`

```crips
(cane take-texts ((xs (view (List Text))) (n Int)) -> (List Text))
```

Returns a new `List Text` containing the first `min(max(n, 0), len xs)` elements. When `n <= 0` the result is empty; when `n >= len xs` all elements are copied into a new list. `xs` is viewed and unchanged; no panic or error is produced.

## `drop-texts`

```crips
(cane drop-texts ((xs (view (List Text))) (n Int)) -> (List Text))
```

Returns a new `List Text` containing elements of `xs` from index `max(n, 0)` onward. When `n <= 0` all elements are copied; when `n >= len xs` the result is empty. `xs` is viewed and unchanged; no panic or error is produced.

## `flat-map-ints`

```crips
(cane flat-map-ints ((xs (view (List Int))) (f (view (Cane (Int) -> (List Int))))) -> (List Int))
```

For each element `x` of `xs` in order, calls `f(x)` once to obtain a `List Int` and appends all elements of that returned list to a new result list in order. Flattening is one level only; the input list and returned sublists are not mutated. Empty input or empty sublists contribute no elements, and no error value is produced. `xs` and `f` are borrowed, and callbacks execute synchronously in outer-element order.
