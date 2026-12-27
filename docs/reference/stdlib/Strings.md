# Strings

Source: [`lib/Strings.crips`](../../../lib/Strings.crips) · [Reference index](../README.md)

Text transformation and splitting helpers plus a small mutable `StringBuilder`. Crips `Text` is a byte-indexed string (`text-len` is byte length and `at`/`text-slice` index bytes), so these helpers are literal byte operations rather than Unicode-aware segmentation. Functions are synchronous, take inputs with `view` where non-mutating, and return new `Text` or `List Text` values without an `Outcome` error channel. Inputs are not modified, and no explicit size limit is enforced beyond available memory.

## Exports

`strings-join`, `strings-split`, `strings-lines`, `strings-replace`, `strings-starts?`, `strings-ends?`, `strings-contains?`, `strings-pad-left`, `strings-pad-right`, `strings-chars`, `StringBuilder`, `sb-new`, `sb-append!`, `sb-finish`

## `strings-join`

```crips
(cane strings-join ((parts (view (List Text))) (sep (view Text))) -> Text)
```

Returns a new `Text` formed by concatenating `parts` in order with exactly one `sep` between adjacent elements. An empty list yields `""`, a one-element list yields that element, and no leading or trailing separator is added. Elements are not escaped or inspected. `parts` and `sep` are only viewed; no side effects or errors.

## `strings-split`

```crips
(cane strings-split ((s (view Text)) (sep (view Text))) -> (List Text))
```

Splits `s` into a new `List Text` at every non-overlapping occurrence of `sep`, using literal byte-substring matching and preserving empty segments (leading, interior, and trailing). For example, `"a,"` yields `["a", ""]`; input with no match yields a one-element list containing `s`. If `sep` is empty, returns a one-element list containing `s` itself (so empty `s` with empty `sep` yields `[""]`). Neither argument is mutated and no error is produced.

## `strings-lines`

```crips
(cane strings-lines ((s (view Text))) -> (List Text))
```

Equivalent to splitting `s` on `"\n"` with `strings-split`. Newlines produce separate segments, a trailing newline produces a trailing empty segment (`"a\n"` yields `["a", ""]`), and `\r` bytes are not stripped, so CRLF input leaves a trailing `\r` on each line. Empty text yields `[""]`. `s` is viewed; no side effects or errors.

## `strings-replace`

```crips
(cane strings-replace ((s (view Text)) (from (view Text)) (to (view Text))) -> Text)
```

Returns a new `Text` with every non-overlapping occurrence of `from` in `s` replaced by `to`, implemented as splitting on `from` and joining with `to`. Matching is literal and replacement text is not rescanned. When `from` is empty, returns an unchanged copy of `s` instead of inserting `to`. The inputs are viewed and no error is produced.

## `strings-starts?`

```crips
(cane strings-starts? ((s (view Text)) (prefix (view Text))) -> Bool)
```

Returns `true` when `s` begins with the exact byte sequence `prefix`, otherwise `false`. An empty `prefix` always returns `true`; a prefix longer than `s` returns `false`. Matching is case-sensitive and operates on bytes. Both arguments are viewed; no side effects or errors.

## `strings-ends?`

```crips
(cane strings-ends? ((s (view Text)) (suffix (view Text))) -> Bool)
```

Returns `true` when `s` ends with the exact byte sequence `suffix`, otherwise `false`. An empty `suffix` always returns `true`; a suffix longer than `s` returns `false`. Matching is case-sensitive and byte-based. Both arguments are viewed; no side effects or errors.

## `strings-contains?`

```crips
(cane strings-contains? ((s (view Text)) (needle (view Text))) -> Bool)
```

Returns `true` when the exact byte sequence `needle` occurs anywhere in `s`, otherwise `false`. An empty `needle` returns `true`; a needle longer than `s` returns `false`. Searching is case-sensitive and literal, with no pattern syntax. Both arguments are viewed; no side effects or errors.

## `strings-pad-left`

```crips
(cane strings-pad-left ((s (view Text)) (width Int) (c Char)) -> Text)
```

If `text-len s` is at least `width`, returns a copy of `s` unchanged. Otherwise returns a new `Text` consisting of `width - text-len(s)` copies of `c` (each converted with `text-from-char`, which UTF-8 encodes it) prepended to `s`. `width` is compared against the byte length of `s`, while the number of repetitions counts characters; a non-ASCII `c` therefore can make the final byte length exceed `width`. Non-positive widths never pad. `s` is viewed; no error is produced.

## `strings-pad-right`

```crips
(cane strings-pad-right ((s (view Text)) (width Int) (c Char)) -> Text)
```

If `text-len s` is at least `width`, returns a copy of `s` unchanged. Otherwise returns a new `Text` consisting of `s` followed by `width - text-len(s)` copies of `c` (each converted with `text-from-char`, which UTF-8 encodes it). `width` is compared against byte length, so non-ASCII padding characters can make the result longer than `width` bytes. Non-positive widths never pad. `s` is viewed; no error is produced.

## `strings-chars`

```crips
(cane strings-chars ((s (view Text))) -> (List Text))
```

Returns a new `List Text` with one entry per byte position of `s`, taking the `Char` byte at each index and converting it with `text-from-char`. For bytes `0..127` each entry is the same one-byte ASCII character; bytes `>=128` are treated as separate code values and re-encoded as UTF-8, so this is a byte-based split and not a Unicode codepoint or grapheme splitter. Empty text yields an empty list. `s` is viewed; no error is produced.

## `StringBuilder`

```crips
(blueprint StringBuilder (text Text))
```

Mutable text accumulator blueprint with a single `Text` field, `text`, holding the accumulated contents. Create it with `sb-new`, append with `sb-append!`, and extract the result by consuming it with `sb-finish`. It has no internal synchronization; concurrent access requires external locking, and appends require `edit` access.

## `sb-new`

```crips
(cane sb-new () -> StringBuilder)
```

Returns a new empty `StringBuilder` whose `text` field is `""`. It performs no I/O, has no failure mode, and does not share state with other builders.

## `sb-append!`

```crips
(cane sb-append! ((self (edit StringBuilder)) (s (view Text))) -> ())
```

Appends `s` to the end of `self.text` by replacing the field with a fresh concatenation of the old contents and `s`. Requires `edit` access to the builder, mutates only `self`, and returns unit. No error is produced; each call allocates a new full text rather than using a chunked buffer. `s` is only viewed.

## `sb-finish`

```crips
(cane sb-finish ((self (take StringBuilder))) -> Text)
```

Consumes the builder with `take` and returns its accumulated `Text` (empty text for a fresh builder). After this call the builder is moved and cannot be appended to or used again. It performs no I/O or reset and has no failure mode.
