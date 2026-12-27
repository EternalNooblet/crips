# Unicode

Source: [`lib/Unicode.crips`](../../../lib/Unicode.crips) · [Reference index](../README.md)

Byte-oriented text code and ASCII classification helpers. Despite the module name, Crips `Text` is byte-indexed and these functions do not decode UTF-8 into Unicode scalar values: `char-count` and `codepoints` operate on bytes, `at`/`char-code` yields byte values `0..255`, and `codepoint-text` accepts only the ASCII range `0..127`. All functions are pure and synchronous, take `view` text or `Int` arguments without mutating anything, and only `codepoint-at` and `codepoint-text` can return `Err`.

## Exports

`char-count`, `reverse-text`, `codepoints`, `codepoint-at`, `codepoint-text`, `ascii-upper`, `ascii-lower`, `is-ascii-text`, `is-ascii-code`, `is-digit-code`, `is-alpha-code`, `is-upper-code`, `is-lower-code`, `is-space-code`

## `char-count`

```crips
(cane char-count ((s (view Text))) -> Int)
```

Returns the byte length of `s`, delegating to `text-len`. For ASCII this equals the character count; for multi-byte UTF-8 it is the number of bytes, not the number of Unicode scalar values or graphemes. Empty text returns `0`. `s` is viewed; no side effects or errors.

## `reverse-text`

```crips
(cane reverse-text ((s (view Text))) -> Text)
```

Returns a new `Text` with the bytes of `s` in reverse order, iterating byte indices from the end down to zero and appending one-byte slices. Empty text returns `""`. Because reversal is byte-wise, multi-byte UTF-8 sequences are reversed into potentially invalid UTF-8; ASCII text round-trips correctly. `s` is viewed and no error is produced.

## `codepoints`

```crips
(cane codepoints ((s (view Text))) -> (List Int))
```

Returns a new `List Int` containing `char-code` for each byte position of `s` from left to right. Each value is a byte code in `0..255`; for ASCII text these coincide with character codes, but for multi-byte UTF-8 the list contains the constituent UTF-8 bytes rather than decoded Unicode scalar values. Empty text yields an empty list. `s` is viewed; no side effects or errors.

## `codepoint-at`

```crips
(cane codepoint-at ((s (view Text)) (i Int)) -> (Outcome Int Problem))
```

Takes a zero-based byte index `i`. If `i < 0` or `i >= text-len(s)`, returns `Err` with a `Problem` whose code is `"problem"`, message is `"codepoint index out of range"`, and context is empty. Otherwise returns `Ok` with the byte value `0..255` from `char-code (at s i)`. The bounds check prevents out-of-range indexing; it does not decode UTF-8 or select a Unicode scalar. `s` is viewed.

## `codepoint-text`

```crips
(cane codepoint-text ((n Int)) -> (Outcome Text Problem))
```

Takes an integer code `n`. If `n < 0` or `n >= 128`, returns `Err` with a `Problem` whose code is `"problem"`, message is `"codepoint outside ASCII range"`, and context contains the decimal text of `n`. For `0..127`, returns `Ok` with a one-byte ASCII `Text` for that code (the module's table includes control bytes and NUL). Non-ASCII code points are rejected rather than encoded. No side effects or I/O.

## `ascii-upper`

```crips
(cane ascii-upper ((s (view Text))) -> Text)
```

Returns a new `Text` mapping only ASCII lowercase letters `a`-`z` (codes `97..122`) to uppercase `A`-`Z` (code minus 32); every other byte, including non-ASCII bytes, is copied unchanged. This is ASCII case conversion rather than full Unicode case mapping. `s` is viewed; no error is produced.

## `ascii-lower`

```crips
(cane ascii-lower ((s (view Text))) -> Text)
```

Returns a new `Text` mapping only ASCII uppercase letters `A`-`Z` (codes `65..90`) to lowercase `a`-`z` (code plus 32); every other byte, including non-ASCII bytes, is copied unchanged. This is ASCII case conversion rather than full Unicode case mapping. `s` is viewed; no error is produced.

## `is-ascii-text`

```crips
(cane is-ascii-text ((s (view Text))) -> Bool)
```

Returns `true` when every byte of `s` is below `128`, otherwise `false`; empty text returns `true`. It checks only that no byte is `>=128` and does not otherwise interpret or validate UTF-8. `s` is viewed; no side effects or errors.

## `is-ascii-code`

```crips
(cane is-ascii-code ((n Int)) -> Bool)
```

Returns `true` when `n` is in the inclusive range `0..127`, otherwise `false`. Pure `Int` predicate with no side effects.

## `is-digit-code`

```crips
(cane is-digit-code ((n Int)) -> Bool)
```

Returns `true` when `n` is in the inclusive range `48..57` (ASCII digits `0`-`9`), otherwise `false`. Pure `Int` predicate with no side effects.

## `is-alpha-code`

```crips
(cane is-alpha-code ((n Int)) -> Bool)
```

Returns `true` when `n` is an ASCII uppercase letter (`65..90`) or ASCII lowercase letter (`97..122`), otherwise `false`. Non-ASCII letters are not recognized. Pure `Int` predicate with no side effects.

## `is-upper-code`

```crips
(cane is-upper-code ((n Int)) -> Bool)
```

Returns `true` when `n` is in the inclusive range `65..90` (ASCII uppercase letters), otherwise `false`. Pure `Int` predicate with no side effects.

## `is-lower-code`

```crips
(cane is-lower-code ((n Int)) -> Bool)
```

Returns `true` when `n` is in the inclusive range `97..122` (ASCII lowercase letters), otherwise `false`. Pure `Int` predicate with no side effects.

## `is-space-code`

```crips
(cane is-space-code ((n Int)) -> Bool)
```

Returns `true` when `n` is space (`32`) or in the inclusive range `9..13` (tab, LF, vertical tab, form feed, carriage return), otherwise `false`. Other whitespace characters are not included. Pure `Int` predicate with no side effects.
