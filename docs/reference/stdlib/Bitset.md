# Bitset

Source: [`lib/Bitset.crips`](../../../lib/Bitset.crips) · [Reference index](../README.md)

Bitset operations over a plain `List Int` of 32-bit bitmask words. Bit index `i` lives in word `i / 32` at bit position `i % 32` (mask `1 << (i % 32)`). No wrapper type or bit capacity is stored: the list length is the number of allocated words, `bitset-new` rounds requested bits up to whole words, and `bitset-set` can grow the list. All functions are synchronous and use no global state; mutators require `edit` access and replace the list contents with a copy, while readers take `view`. Negative indices are handled as no-ops or `false` rather than errors, and no function returns an `Outcome` or panics on index checks. The representation assumes words remain in the low 32 bits as produced by these functions; sharing a mutable list across threads requires external synchronization.

## Exports

`bitset-new`, `bitset-set`, `bitset-clear`, `bitset-test`, `bitset-count`, `bitset-union`, `bitset-intersect`, `bitset-difference`, `bitset-equal?`, `bitset-empty?`

## `bitset-new`

```crips
(cane bitset-new ((nbits Int)) -> (List Int))
```

Returns a new `List Int` of zero words, with word count `(nbits + 31) / 32` when `nbits > 0`. When `nbits <= 0` the result is an empty list. The requested bit count is not stored, so later operations are bounded only by the current list length or by growth in `bitset-set`. Pure constructor with no side effects or failure mode.

## `bitset-set`

```crips
(cane bitset-set ((bs (edit (List Int))) (i Int)) -> ())
```

Sets bit `i` in the editable bitset `bs`. If `i < 0`, does nothing. Otherwise computes word index `i / 32` and mask `1 << (i % 32)`, copies the current word list, appends zero words until the word index exists, ORs the mask into that word, and writes the resulting list back to `bs`. Other bits are preserved and the list grows as needed; there is no fixed upper limit or error return. Growth and copy cost scale with `i / 32`, and concurrent access requires external synchronization.

## `bitset-clear`

```crips
(cane bitset-clear ((bs (edit (List Int))) (i Int)) -> ())
```

Clears bit `i` in the editable bitset `bs`. If `i < 0`, does nothing. Otherwise copies the word list and, when the word index exists, ANDs that word with a 32-bit complement mask to clear the bit before writing the list back. It never grows or shrinks the list, so clearing an unallocated bit leaves bit values and list length effectively unchanged. Returns unit and never reports an error; concurrent access requires external synchronization.

## `bitset-test`

```crips
(cane bitset-test ((bs (view (List Int))) (i Int)) -> Bool)
```

Returns `true` when bit `i` is set in the viewed bitset, `false` otherwise. Negative indices and word indices at or beyond `len(bs)` immediately return `false` without indexing out of range. For valid positions it tests whether `word & (1 << (i % 32))` is non-zero, including bits beyond the original `bitset-new` size if they were set later. Read-only with no side effects or errors.

## `bitset-count`

```crips
(cane bitset-count ((bs (view (List Int)))) -> Int)
```

Returns the total number of set bits across all words in the viewed bitset, counting each word with the `w & (w - 1)` bit-clearing loop while `w > 0`. An empty or all-zero list returns `0`. Any allocated set bits are counted regardless of the original requested size; non-negative 32-bit words are assumed (negative entries are skipped by the `w > 0` loop). Read-only with no side effects or errors.

## `bitset-union`

```crips
(cane bitset-union ((a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Returns a new `List Int` of length `max(len a, len b)` whose i-th word is `a[i] | b[i]`, with missing words from the shorter list treated as `0`. The result contains every bit set in either operand; both inputs are viewed and unchanged, and no error is produced.

## `bitset-intersect`

```crips
(cane bitset-intersect ((a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Returns a new `List Int` of length `min(len a, len b)` whose i-th word is `a[i] & b[i]`. Only bits present in both operands remain, and the result is truncated to the shorter input's word count (trailing zero words may remain inside that count). Both inputs are viewed and unchanged, and no error is produced.

## `bitset-difference`

```crips
(cane bitset-difference ((a (view (List Int))) (b (view (List Int)))) -> (List Int))
```

Returns a new `List Int` of length `len a` whose i-th word is `a[i] & ~b[i]` within the low 32-bit mask, with missing words of `b` treated as `0`. The result contains bits set in `a` and not in `b`; words in `b` beyond `len a` are ignored. Both inputs are viewed and unchanged, and no error is produced.

## `bitset-equal?`

```crips
(cane bitset-equal? ((a (view (List Int))) (b (view (List Int)))) -> Bool)
```

Returns `true` when the two bitsets have identical words after treating missing words as `0`, otherwise `false`. Comparison runs through `max(len a, len b)`, so lists of different lengths compare equal if the extra words are all zero. Both inputs are viewed and unchanged, and no error is produced.

## `bitset-empty?`

```crips
(cane bitset-empty? ((bs (view (List Int)))) -> Bool)
```

Returns `true` when every word in the viewed bitset is `0` (including an empty list), otherwise `false`. Read-only with no side effects or errors.
