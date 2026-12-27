# Encoding

Source: [`lib/Encoding.crips`](../../../lib/Encoding.crips) · [Reference index](../README.md)

Base64, hexadecimal, and percent encoding helpers. Encoding converts text characters to UTF-8 bytes; decoding currently supports only decoded ASCII bytes (`0..127`) and returns `Err` when a non-ASCII byte would result.

## Exports

`base64-encode`, `base64-decode`, `hex-encode`, `hex-decode`, `percent-encode`, `percent-decode`

## `base64-encode`

```crips
(cane base64-encode ((s (view Text))) -> Text)
```

Encodes the UTF-8 bytes of `s` as standard Base64 with `+` and `/` and `=` padding. No line breaks are inserted.

## `base64-decode`

```crips
(cane base64-decode ((s (view Text))) -> (Outcome Text Problem))
```

Decodes standard padded Base64. The input length must be a multiple of four; whitespace, URL-safe characters, and non-terminal padding are rejected. Returns `Err` for invalid characters or padding and for any decoded byte at or above `128` (non-ASCII decoded text is not supported).

## `hex-encode`

```crips
(cane hex-encode ((s (view Text))) -> Text)
```

Encodes the UTF-8 bytes of `s` as lowercase hexadecimal with two digits per byte.

## `hex-decode`

```crips
(cane hex-decode ((s (view Text))) -> (Outcome Text Problem))
```

Decodes pairs of hexadecimal digits (upper- or lowercase). Returns `Err` for odd length, invalid digits, or any decoded byte at or above `128`.

## `percent-encode`

```crips
(cane percent-encode ((s (view Text))) -> Text)
```

Percent-encodes the UTF-8 bytes of `s`. ASCII unreserved bytes (`A-Z`, `a-z`, `0-9`, `-`, `.`, `_`, `~`) are copied; every other byte becomes `%XX` with uppercase hexadecimal digits. Spaces become `%20`, not `+`.

## `percent-decode`

```crips
(cane percent-decode ((s (view Text))) -> (Outcome Text Problem))
```

Decodes `%XX` escapes; other characters are copied unchanged and `+` remains `+`. Returns `Err` for incomplete or invalid escapes or when a decoded byte is at or above `128` (non-ASCII bytes are not decoded as UTF-8).
