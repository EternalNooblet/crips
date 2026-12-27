# CollectionsExtra

Source: [`lib/CollectionsExtra.crips`](../../../lib/CollectionsExtra.crips) · [Reference index](../README.md)

List-based key/value map helpers, deduplication, sorting, set operations, and a double-ended queue. All functions are built on `List`, use linear scans or copies, and have no `Outcome` or panic paths for normal inputs. Functions taking `view` never mutate their inputs; mutating functions require `edit` and replace the list contents in place. None of these helpers are synchronized for concurrent access.

## Exports

`MapEntry`, `map-get`, `map-put`, `map-remove`, `dedup-ints`, `dedup-texts`, `sort-ints`, `sort-texts`, `set-ints`, `set-texts`, `deque-new`, `deque-push-front`, `deque-push-back`, `deque-pop-front`, `deque-pop-back`, `deque-peek-front`, `deque-peek-back`, `deque-size`, `deque-empty?`

## `MapEntry`

```crips
(blueprint MapEntry (key Text) (value Text))
```

Record with `key` and `value` `Text` fields used by the map helpers. Keys are compared by exact text equality; lists are not required to keep keys unique, and duplicate behavior is described per helper.

## `map-get`

```crips
(cane map-get ((entries (view (List MapEntry))) (key (view Text)) (fallback (view Text))) -> Text)
```

Linear-searches `entries` from front to back and returns the `value` of the first entry whose `key` equals `key`. If no entry matches, returns a fresh copy of `fallback`. With duplicate keys the first match wins; `entries` is only viewed and not mutated.

## `map-put`

```crips
(cane map-put ((entries (edit (List MapEntry))) (key (view Text)) (value (view Text))) -> ())
```

Rebuilds `entries` under `edit`, replacing every existing entry whose key equals `key` with a new `MapEntry` holding copies of `key` and `value`. If no matching key exists, appends one entry at the end. Existing duplicate entries for the key are all replaced rather than collapsed. Returns unit and takes linear time.

## `map-remove`

```crips
(cane map-remove ((entries (edit (List MapEntry))) (key (view Text))) -> Bool)
```

Removes every entry whose key equals `key`, rebuilding `entries` under `edit`. Returns `true` if at least one entry was removed and `false` otherwise. The list is replaced even when nothing matched, with the remaining entries unchanged; duplicate keys are all removed.

## `dedup-ints`

```crips
(cane dedup-ints ((xs (view (List Int)))) -> (List Int))
```

Returns a new `List Int` containing each distinct integer once, preserving first-occurrence order from `xs`. Does not mutate `xs`; equality is numeric and the scan is quadratic in the worst case.

## `dedup-texts`

```crips
(cane dedup-texts ((xs (view (List Text)))) -> (List Text))
```

Returns a new `List Text` containing each distinct text once, preserving first-occurrence order from `xs`. Equality is exact text equality; `xs` is not mutated.

## `sort-ints`

```crips
(cane sort-ints ((xs (view (List Int)))) -> (List Int))
```

Returns a new ascending-sorted `List Int` built by insertion, preserving the relative order of equal values. Does not mutate `xs`; has no error result and takes quadratic time in the worst case.

## `sort-texts`

```crips
(cane sort-texts ((xs (view (List Text)))) -> (List Text))
```

Returns a new `List Text` sorted lexicographically by the `char-code` sequence of each text, with a shorter prefix ordered before a longer one. Equal texts preserve their input order. Does not mutate `xs` and uses an insertion-sort implementation with quadratic worst-case cost.

## `set-ints`

```crips
(cane set-ints ((xs (view (List Int)))) -> (List Int))
```

Returns a new `List Int` containing the distinct values of `xs` in ascending order, equivalent to deduplicating `xs` and then sorting it. Does not mutate `xs`.

## `set-texts`

```crips
(cane set-texts ((xs (view (List Text)))) -> (List Text))
```

Returns a new `List Text` containing the distinct texts of `xs` sorted lexicographically. Does not mutate `xs` and uses the same exact-equality deduplication and character-code ordering as `dedup-texts` and `sort-texts`.

## `deque-new`

```crips
(cane deque-new () -> (List Int))
```

Returns a new empty `List Int` to be used as a double-ended queue. By convention the front is index `0` and the back is the last index.

## `deque-push-front`

```crips
(cane deque-push-front ((xs (edit (List Int))) (v Int)) -> ())
```

Prepends `v` to the front of `xs`, rebuilding the list under `edit` and replacing `xs` in place. Copies all existing elements and returns unit; takes linear time and cannot fail.

## `deque-push-back`

```crips
(cane deque-push-back ((xs (edit (List Int))) (v Int)) -> ())
```

Appends `v` to the back of `xs`, rebuilding the list under `edit` and replacing `xs` in place. Copies all existing elements and returns unit; takes linear time and cannot fail.

## `deque-pop-front`

```crips
(cane deque-pop-front ((xs (edit (List Int)))) -> (Maybe Int))
```

If `xs` is empty, returns `None` and leaves it unchanged. Otherwise removes the front element, replaces `xs` with the remaining elements under `edit`, and returns `Some` with the removed value. Takes linear time because the list is rebuilt.

## `deque-pop-back`

```crips
(cane deque-pop-back ((xs (edit (List Int)))) -> (Maybe Int))
```

If `xs` is empty, returns `None` and leaves it unchanged. Otherwise removes the last element, replaces `xs` with the preceding elements under `edit`, and returns `Some` with the removed value. Takes linear time.

## `deque-peek-front`

```crips
(cane deque-peek-front ((xs (view (List Int)))) -> (Maybe Int))
```

Returns `Some` with the front element when `xs` is non-empty, or `None` when empty. Only views `xs`, does not mutate it, and takes constant time.

## `deque-peek-back`

```crips
(cane deque-peek-back ((xs (view (List Int)))) -> (Maybe Int))
```

Returns `Some` with the last element when `xs` is non-empty, or `None` when empty. Only views `xs`, does not mutate it, and takes constant time.

## `deque-size`

```crips
(cane deque-size ((xs (view (List Int)))) -> Int)
```

Returns the number of elements in `xs`. Only views the list and cannot fail.

## `deque-empty?`

```crips
(cane deque-empty? ((xs (view (List Int)))) -> Bool)
```

Returns `true` when `xs` contains no elements and `false` otherwise. Only views the list.
