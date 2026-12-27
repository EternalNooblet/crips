# Crypto

Source: [`lib/Crypto.crips`](../../../lib/Crypto.crips) · [Reference index](../README.md)

Digest, HMAC, HKDF, constant-time Text comparison, and a handshake transcript helper implemented in Crips. Byte-oriented functions operate on raw `List Int` bytes; the Text hash helpers encode through this module's UTF-8 text encoder and return lowercase hexadecimal Text. Everything is synchronous and has no I/O or randomness; only `transcript-update!` mutates its argument. These functions do not return `Outcome` results, so callers must supply valid inputs and respect protocol size limits themselves.

## Exports

`sha-256`, `sha-256-bytes`, `hmac-sha256`, `constant-time-equal?`, `hkdf-extract`, `hkdf-expand`, `hkdf-expand-label`, `sha-384`, `sha-384-bytes`, `hmac-sha384`, `hkdf-extract-sha384`, `hkdf-expand-sha384`, `hkdf-expand-label-sha384`, `Transcript`, `transcript-new`, `transcript-update!`, `transcript-digest`

## `sha-256`

```crips
(cane sha-256 ((text (view Text))) -> Text)
```

Returns the SHA-256 digest of the UTF-8 encoding of `text` as a 64-character lowercase hexadecimal Text string. Empty text is allowed. Pure, allocates the result, cannot fail, and has no side effects.

## `sha-256-bytes`

```crips
(cane sha-256-bytes ((data (view (List Int)))) -> (List Int))
```

Returns the 32-byte SHA-256 digest of the raw byte list `data` as a new `List Int`. Input bytes are expected to be byte values; the input list is not modified. Empty input is allowed. Pure, no `Outcome` error, and no streaming interface (the full input is copied and padded internally).

## `hmac-sha256`

```crips
(cane hmac-sha256 ((key (view (List Int))) (msg (view (List Int)))) -> (List Int))
```

Returns the 32-byte HMAC-SHA256 of `msg` using `key` (RFC 2104): keys longer than 64 bytes are replaced by their SHA-256 digest, shorter keys are zero-padded to 64 bytes, and inner/outer pads use `0x36`/`0x5c`. Both arguments are raw byte lists and may be empty. Pure, returns a new list, cannot fail, and does not promise a constant-time comparison.

## `constant-time-equal?`

```crips
(cane constant-time-equal? ((a (view Text)) (b (view Text))) -> Bool)
```

Compares two Texts for exact equality. If `text-len` differs it returns `false` immediately; otherwise it iterates every character, ORs the XOR of `char-code` values into an accumulator, and returns `true` only if the accumulator is zero. Thus equal-length content is scanned without an early exit, but input length is still observable through the initial check, and comparison is over Text character codes rather than encoded bytes. Pure, no side effects, cannot fail.

## `hkdf-extract`

```crips
(cane hkdf-extract ((salt (view (List Int))) (ikm (view (List Int)))) -> (List Int))
```

HKDF-Extract (RFC 5869) using HMAC-SHA256. If `salt` is empty, a 32-byte all-zero key is used; otherwise `salt` is used directly as the HMAC key (any length, as handled by `hmac-sha256`). Returns the 32-byte pseudorandom key (PRK). Empty `ikm` is allowed; pure, no mutation, no `Outcome` error.

## `hkdf-expand`

```crips
(cane hkdf-expand ((prk (view (List Int))) (info (view (List Int))) (need Int)) -> (List Int))
```

HKDF-Expand (RFC 5869) using HMAC-SHA256. Starting with an empty previous block and counter 1, repeatedly computes `T(i) = HMAC-SHA256(prk, T(i-1) || info || byte(i))`, appends blocks, and returns the first `need` bytes (truncating the final block). `need <= 0` returns an empty list. The RFC maximum of 255 blocks (8160 bytes) is not enforced and the counter is masked to 8 bits, so requesting more than 8160 bytes produces wrapped/repeated blocks; keep `need` in `0..8160`. Pure, inputs are views, no `Outcome` error.

## `hkdf-expand-label`

```crips
(cane hkdf-expand-label ((secret (view (List Int))) (label (view Text)) (context (view (List Int))) (need Int)) -> (List Int))
```

TLS 1.3 HKDF-Expand-Label over SHA-256. Treats `secret` directly as the PRK (it does not run `hkdf-extract`), builds `info` as a two-byte big-endian `need`, a one-byte length `6 + len(UTF-8 label)`, the literal `"tls13 "` followed by the label bytes, a one-byte `len(context)`, and `context`, then returns `hkdf-expand` output of `need` bytes. Field lengths are masked to their low 8/16 bits without validation, so `need` must fit 16 bits, label length plus 6 and `context` length must each fit 8 bits, and `need` should stay within the 8160-byte HKDF-SHA256 limit. Pure, no `Outcome` error.

## `sha-384`

```crips
(cane sha-384 ((text (view Text))) -> Text)
```

Returns the SHA-384 digest of the UTF-8 encoding of `text` as a 96-character lowercase hexadecimal Text string. Empty text is allowed. Pure, allocates the result, cannot fail, and has no side effects.

## `sha-384-bytes`

```crips
(cane sha-384-bytes ((data (view (List Int)))) -> (List Int))
```

Returns the 48-byte SHA-384 digest of raw byte list `data` as a new list. Input is not modified and empty input is allowed. Pure, no `Outcome` error, and no streaming interface.

## `hmac-sha384`

```crips
(cane hmac-sha384 ((key (view (List Int))) (msg (view (List Int)))) -> (List Int))
```

Returns the 48-byte HMAC-SHA384 of `msg` using `key`: keys longer than the 128-byte block size are replaced by their SHA-384 digest, shorter keys are zero-padded to 128 bytes, with standard inner/outer pads. Inputs are raw byte lists and may be empty. Pure, returns a new list, cannot fail.

## `hkdf-extract-sha384`

```crips
(cane hkdf-extract-sha384 ((salt (view (List Int))) (ikm (view (List Int)))) -> (List Int))
```

HKDF-Extract using HMAC-SHA384. If `salt` is empty, a 48-byte all-zero key is used; otherwise `salt` is used as the HMAC key directly. Returns the 48-byte PRK. Pure, no mutation, no `Outcome` error.

## `hkdf-expand-sha384`

```crips
(cane hkdf-expand-sha384 ((prk (view (List Int))) (info (view (List Int))) (need Int)) -> (List Int))
```

HKDF-Expand using HMAC-SHA384. Concatenates `T(i) = HMAC-SHA384(prk, T(i-1) || info || byte(i))` blocks from counter 1 and truncates to `need` bytes; `need <= 0` returns an empty list. The RFC maximum of 255 blocks (12240 bytes for SHA-384) is not enforced and the counter is masked to 8 bits, so larger requests wrap/repeat; keep `need` in `0..12240`. Pure, no `Outcome` error.

## `hkdf-expand-label-sha384`

```crips
(cane hkdf-expand-label-sha384 ((secret (view (List Int))) (label (view Text)) (context (view (List Int))) (need Int)) -> (List Int))
```

TLS 1.3 HKDF-Expand-Label using SHA-384. Uses `secret` directly as the PRK, encodes the two-byte big-endian output length, one-byte `6 + len(UTF-8 label)`, `"tls13 "` plus label, one-byte context length and context, then calls `hkdf-expand-sha384` for `need` bytes. The same unvalidated one-byte/16-bit length truncation applies, and `need` should stay within the 12240-byte HKDF-SHA384 limit. Pure, no `Outcome` error.

## `Transcript`

```crips
(blueprint Transcript (data (List Int)))
```

Blueprint representing an accumulated handshake transcript: field `data (List Int)` holds the concatenation of all message bytes supplied so far. It stores raw bytes rather than a running hash, is mutated only through `transcript-update!`, and is read/hash-computed by `transcript-digest`. It has no synchronization, so concurrent mutation is unsafe.

## `transcript-new`

```crips
(cane transcript-new () -> Transcript)
```

Returns a new `Transcript` with an empty `data` list. Allocation only; no side effects or failure.

## `transcript-update!`

```crips
(cane transcript-update! ((t (edit Transcript)) (msg (view (List Int)))) -> ())
```

Appends a copy of `msg` bytes to the transcript's `data` field: allocates a new list from the existing data plus `msg` and stores it back into `t`. Mutates `t`, returns unit, does not hash incrementally or validate input, and runs in time linear in the current transcript plus message length. Not thread-safe.

## `transcript-digest`

```crips
(cane transcript-digest ((t (view Transcript))) -> (List Int))
```

Returns a new 32-byte SHA-256 digest of the transcript's accumulated `data` via `sha-256-bytes`. Takes a view of the transcript, does not mutate it, rehashes the full accumulated buffer on every call, and cannot fail.
