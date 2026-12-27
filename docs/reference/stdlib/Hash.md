# Hash

Source: [`lib/Hash.crips`](../../../lib/Hash.crips) · [Reference index](../README.md)

Small hashing helpers and a map-style API represented as a plain `List HashEntry`. Despite the `hash-map-*` names, every map operation scans the list linearly; `hash-text` and `hash-int` are deterministic, non-cryptographic 32-bit mixers and are not used internally by the map functions. All operations are synchronous and have no I/O; only the mutating map functions change their `entries` argument.

## Exports

`HashEntry`, `hash-text`, `hash-int`, `hash-map-new`, `hash-map-get`, `hash-map-put`, `hash-map-remove`, `hash-map-has?`, `hash-map-size`

## `HashEntry`

```crips
(blueprint HashEntry (key Text) (value Text))
```

Blueprint pairing a Text `key` with a Text `value`. It is the element type stored in the `List HashEntry` used by the map functions. Entries are compared by exact Text equality on `key`. `hash-map-put` copies keys and values into new entries; the other map operations read entries in place.

## `hash-text`

```crips
(cane hash-text ((s (view Text))) -> Int)
```

Returns a 32-bit FNV-1a hash of the UTF-8 encoding of the input Text. Starts from the offset basis `2166136261`; for each byte it XORs the byte into the running value and multiplies by `16777619`, masking to 32 bits. The result is a deterministic non-negative Int in `0..4294967295`; the empty string hashes to `2166136261`. It is non-cryptographic and collision-prone, does no validation, mutates nothing, and has no failure mode.

## `hash-int`

```crips
(cane hash-int ((n Int)) -> Int)
```

Returns a deterministic 32-bit mix of an Int. It masks `n` to its low 32 bits, then applies `x = ((x ^ (x >> 16)) * 16777619) mod 2^32`, `x = ((x ^ (x >> 13)) * 16777619) mod 2^32`, and `x = x ^ (x >> 16)`, returning the low 32 bits in `0..4294967295`. Negative inputs are first reduced to their low 32 bits. It is non-cryptographic, has no side effects, and cannot fail.

## `hash-map-new`

```crips
(cane hash-map-new () -> (List HashEntry))
```

Returns a fresh empty `List HashEntry`. There is no map wrapper type: the list itself is the map value passed to the other map functions. Allocation only; no side effects or failure.

## `hash-map-get`

```crips
(cane hash-map-get ((entries (view (List HashEntry))) (key (view Text)) (fallback (view Text))) -> Text)
```

Scans `entries` in order and returns the value of the first entry whose key equals `key`. If no entry matches, returns a copy of `fallback` (via a full text slice). Because lookup is first-match linear scan, duplicate keys in a manually built list resolve to the earliest entry. Takes views of `entries`, `key`, and `fallback`, does not mutate anything, is O(n), and cannot fail.

## `hash-map-put`

```crips
(cane hash-map-put ((entries (edit (List HashEntry))) (key (view Text)) (value (view Text))) -> ())
```

Mutates `entries` in place by rebuilding the list. Every existing entry whose key equals `key` is replaced by a new `HashEntry` containing copied key and value Text; if no entry matches, a new entry with copied key and value is appended. Duplicate existing matches are all replaced rather than collapsed. Returns unit and does not return the previous value. O(n); no failure; not synchronized for concurrent access.

## `hash-map-remove`

```crips
(cane hash-map-remove ((entries (edit (List HashEntry))) (key (view Text))) -> Bool)
```

Mutates `entries` by rebuilding the list without any entry whose key equals `key`, removing all matches if duplicates exist. Returns `true` if at least one entry was removed and `false` otherwise. The list is replaced even when nothing matched. O(n); no failure; not synchronized for concurrent access.

## `hash-map-has?`

```crips
(cane hash-map-has? ((entries (view (List HashEntry))) (key (view Text))) -> Bool)
```

Returns `true` if any entry in `entries` has a key equal to `key`, otherwise `false`. Uses a linear first-found scan; takes a view and has no side effects. O(n); cannot fail.

## `hash-map-size`

```crips
(cane hash-map-size ((entries (view (List HashEntry)))) -> Int)
```

Returns the number of entries in `entries`, including any duplicate keys. Takes a view, has no side effects, is O(1), and cannot fail.
