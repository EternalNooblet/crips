# Parallel

Source: [`lib/Parallel.crips`](../../../lib/Parallel.crips) · [Reference index](../README.md)

Parallel integer-list helpers built on `spawn` and `await`. Each function borrows its input list with `view`, copies chunk elements into four separate lists, and runs one worker per chunk when the input has at least four elements; smaller inputs use a direct sequential loop. Workers are native threads, and every function blocks until all workers finish. There is no cancellation, timeout, or error result.

## Exports

`par-sum-ints`, `par-map-scale-ints`, `par-count-positive`

## `par-sum-ints`

```crips
(cane par-sum-ints ((xs (view (List Int)))) -> Int)
```

Returns the sum of all integers in `xs`, or `0` for an empty list. Inputs shorter than four elements are summed sequentially. For longer inputs, `xs` is split into four contiguous chunks (the last chunk also receives any remainder from division by four), each chunk is summed on its own spawned worker, and the four results are added after awaiting them. The input list is not modified.

## `par-map-scale-ints`

```crips
(cane par-map-scale-ints ((xs (view (List Int))) (factor Int)) -> (List Int))
```

Returns a new list in which every element of `xs` is multiplied by `factor`, preserving the original element order. Inputs shorter than four elements are scaled sequentially. For longer inputs, four contiguous chunks are copied, each is scaled on a spawned worker, and the awaited results are appended in chunk order (including the remainder in the final chunk). The input list is not modified. Like native `*`, integer overflow behavior follows the runtime's default arithmetic.

## `par-count-positive`

```crips
(cane par-count-positive ((xs (view (List Int)))) -> Int)
```

Counts the elements of `xs` that are strictly greater than zero; zero and negative values are not counted. Inputs shorter than four elements are counted sequentially. For longer inputs, the list is divided into four contiguous chunks, each chunk is counted on a spawned worker, and the four counts are summed after awaiting. The input list is not modified.
