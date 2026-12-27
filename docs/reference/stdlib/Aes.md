# Aes

Source: [`lib/Aes.crips`](../../../lib/Aes.crips) · [Reference index](../README.md)

Pure-software AES-128/AES-256 (single blocks, CBC, GCM) and ChaCha20-Poly1305 primitives operating on raw byte lists (`List Int`). All functions only read their `view` inputs and return newly allocated lists. None validate input lengths: keys, IVs, blocks, and nonces must be at least the required size, and bytes beyond the required prefix are ignored; short inputs can fail at runtime when indexed. CBC functions add no padding and silently ignore a trailing partial block, while GCM and ChaCha20-Poly1305 encryption append a 16-byte tag and their decrypt companions return `Outcome` authentication results. No function generates randomness, manages nonces, or prevents nonce reuse.

## Exports

`aes128-encrypt-block`, `aes128-decrypt-block`, `aes128-encrypt-cbc`, `aes128-decrypt-cbc`, `aes128-gcm-encrypt`, `aes128-gcm-decrypt`, `aes256-encrypt-block`, `aes256-decrypt-block`, `aes256-encrypt-cbc`, `aes256-decrypt-cbc`, `aes256-gcm-encrypt`, `aes256-gcm-decrypt`, `chacha20-block`, `chacha20-poly1305-encrypt`, `chacha20-poly1305-decrypt`

## `aes128-encrypt-block`

```crips
(cane aes128-encrypt-block ((key (view (List Int))) (block (view (List Int)))) -> (List Int))
```

Encrypts one 16-byte block with AES-128 in ECB mode. Expects a key of at least 16 bytes (only the first 16 are used) and a block of at least 16 bytes (first 16 used); byte values are masked to 8 bits. Returns a new 16-byte ciphertext list. No padding or authentication is added, inputs are unchanged, and no `Outcome` failure is reported; a short key or block fails at runtime.

## `aes128-decrypt-block`

```crips
(cane aes128-decrypt-block ((key (view (List Int))) (block (view (List Int)))) -> (List Int))
```

Inverse of `aes128-encrypt-block`: decrypts one 16-byte block with AES-128 using the first 16 bytes of `key` (key and block must each provide at least 16 bytes). Returns a new 16-byte plaintext list, does not remove or validate padding, has no side effects, and reports no `Outcome` error; short inputs fail at runtime.

## `aes128-encrypt-cbc`

```crips
(cane aes128-encrypt-cbc ((key (view (List Int))) (iv (view (List Int))) (data (view (List Int)))) -> (List Int))
```

Encrypts complete 16-byte blocks with AES-128-CBC. Expects a key of at least 16 bytes (first 16 used) and reads the first 16 bytes of `iv` upfront even when `data` has no full block. Only complete 16-byte blocks of `data` are processed: a trailing remainder of 1–15 bytes is silently ignored and empty input returns an empty list. CBC chaining updates the IV state internally to each ciphertext block. Returns a new ciphertext list; no padding is added, inputs are not mutated, and there is no authentication or `Outcome` error.

## `aes128-decrypt-cbc`

```crips
(cane aes128-decrypt-cbc ((key (view (List Int))) (iv (view (List Int))) (data (view (List Int)))) -> (List Int))
```

Decrypts complete 16-byte blocks with AES-128-CBC. Expects a key of at least 16 bytes (first 16 used) and reads the first 16 bytes of `iv` upfront, including for empty/short `data`. Trailing bytes that do not form a full block are silently ignored. Returns the raw decrypted blocks without validating, removing, or interpreting padding; no authentication is performed. Inputs are unchanged and short required inputs fail at runtime.

## `aes128-gcm-encrypt`

```crips
(cane aes128-gcm-encrypt ((key (view (List Int))) (iv (view (List Int))) (aad (view (List Int))) (plaintext (view (List Int)))) -> (List Int))
```

Encrypts and authenticates with AES-GCM. `iv` must provide at least 12 bytes (only the first 12 are used); `aad` and `plaintext` may be any length, including empty. Key size selects the cipher through the shared AES dispatch: exactly 32 bytes uses AES-256, while any other key length of at least 16 bytes uses AES-128 (this function is therefore AES-128 for normal 16-byte keys, but 32-byte keys behave as AES-256). Returns `ciphertext || 16-byte tag`. The data counter starts at 2 and the tag is derived from GHASH over AAD and ciphertext with counter-1 block encryption. No nonce-reuse protection, padding, or `Outcome` error is provided; short key/IV inputs fail at runtime.

## `aes128-gcm-decrypt`

```crips
(cane aes128-gcm-decrypt ((key (view (List Int))) (iv (view (List Int))) (aad (view (List Int))) (data (view (List Int)))) -> (Outcome (List Int) Problem))
```

Authenticates and decrypts data produced by AES-GCM. `data` is ciphertext followed by a 16-byte tag; if `len(data) < 16` it returns `Err` with message `aes-gcm input too short`. The last 16 bytes are treated as the tag, the preceding bytes as ciphertext, and the expected tag is recomputed using `key`, 12-byte prefix of `iv`, and `aad`; mismatch returns `Err` with message `aes-gcm authentication failed`, otherwise `Ok` returns the plaintext. Key dispatch is shared with encryption (exactly 32-byte key selects AES-256, otherwise AES-128). It never returns unauthenticated plaintext, does not mutate inputs, and short key/IV inputs fail at runtime. No nonce-reuse protection is provided.

## `aes256-encrypt-block`

```crips
(cane aes256-encrypt-block ((key (view (List Int))) (block (view (List Int)))) -> (List Int))
```

Encrypts one 16-byte block with AES-256 (14 rounds). Expects `key` of at least 32 bytes (first 32 used, extra ignored) and `block` of at least 16 bytes (first 16 used), with bytes masked to 8 bits. Returns a new 16-byte ciphertext list; no padding/authentication, no side effects, no `Outcome` error, and short inputs fail at runtime.

## `aes256-decrypt-block`

```crips
(cane aes256-decrypt-block ((key (view (List Int))) (block (view (List Int)))) -> (List Int))
```

Inverse of `aes256-encrypt-block`: decrypts one 16-byte block with AES-256 using the first 32 bytes of a key of at least 32 bytes and first 16 bytes of a block of at least 16 bytes. Returns a new 16-byte plaintext list without padding validation or authentication; no `Outcome` failure is reported, and short inputs fail at runtime.

## `aes256-encrypt-cbc`

```crips
(cane aes256-encrypt-cbc ((key (view (List Int))) (iv (view (List Int))) (data (view (List Int)))) -> (List Int))
```

CBC encryption dispatching on key length: uses AES-256 when `len(key) == 32`, and otherwise falls back to AES-128 (which uses the first 16 bytes). Reads 16 bytes of `iv` upfront and processes only complete 16-byte blocks of `data`; a trailing partial block is silently ignored and no padding is added. Returns a new ciphertext list with CBC chaining; inputs are not mutated; no authentication or `Outcome` error, and short required key/IV inputs fail at runtime.

## `aes256-decrypt-cbc`

```crips
(cane aes256-decrypt-cbc ((key (view (List Int))) (iv (view (List Int))) (data (view (List Int)))) -> (List Int))
```

Inverse of `aes256-encrypt-cbc`: uses AES-256 only when `len(key) == 32` and otherwise falls back to AES-128 (first 16 key bytes used). Reads 16 bytes of `iv` upfront, decrypts complete 16-byte blocks, and silently ignores trailing partial bytes. Returns raw decrypted blocks without validating or removing padding and without authentication. No `Outcome` failure; short required inputs fail at runtime.

## `aes256-gcm-encrypt`

```crips
(cane aes256-gcm-encrypt ((key (view (List Int))) (iv (view (List Int))) (aad (view (List Int))) (plaintext (view (List Int)))) -> (List Int))
```

AES-GCM authenticated encryption. It is implemented identically to `aes128-gcm-encrypt`: key length controls the cipher (exactly 32 bytes selects AES-256; any other length of at least 16 bytes selects AES-128), `iv` must provide at least 12 bytes, and `aad`/`plaintext` may be empty or arbitrary length. Returns `ciphertext || 16-byte tag`; no nonce-reuse protection, no padding, and no `Outcome` failure. Short key/IV inputs fail at runtime.

## `aes256-gcm-decrypt`

```crips
(cane aes256-gcm-decrypt ((key (view (List Int))) (iv (view (List Int))) (aad (view (List Int))) (data (view (List Int)))) -> (Outcome (List Int) Problem))
```

AES-GCM authenticated decryption. `data` must contain ciphertext followed by a 16-byte tag; shorter input returns `Err` with message `aes-gcm input too short`, and tag mismatch returns `Err` with message `aes-gcm authentication failed`; otherwise `Ok` returns the plaintext. Like encryption, cipher selection is by key length (exactly 32 bytes selects AES-256, otherwise AES-128), and `iv` must provide 12 bytes. Inputs are unchanged, unauthenticated plaintext is never returned, short key/IV inputs fail at runtime, and no nonce-reuse protection exists.

## `chacha20-block`

```crips
(cane chacha20-block ((key (view (List Int))) (nonce (view (List Int))) (counter Int)) -> (List Int))
```

Computes one 64-byte ChaCha20 (RFC 8439) keystream block. Expects at least 32 bytes of `key` (eight little-endian 32-bit words), at least 12 bytes of `nonce` (three little-endian 32-bit words), and uses the low 32 bits of `counter`; extra key/nonce bytes are ignored. Performs 20 rounds (10 double rounds) with the standard constants and feed-forward addition, then returns the block as a new 64-byte list. Pure, no `Outcome` error; short key or nonce fails at runtime.

## `chacha20-poly1305-encrypt`

```crips
(cane chacha20-poly1305-encrypt ((key (view (List Int))) (nonce (view (List Int))) (aad (view (List Int))) (plaintext (view (List Int)))) -> (List Int))
```

RFC 8439 ChaCha20-Poly1305 AEAD encryption. Expects `key` of at least 32 bytes and `nonce` of at least 12 bytes; `aad` and `plaintext` may be any length including empty. Ciphertext is produced with ChaCha20 starting at counter 1; the 16-byte Poly1305 tag is computed with the one-time key from block counter 0 over padded AAD, padded ciphertext, and little-endian 64-bit lengths. Returns `ciphertext || 16-byte tag`. Inputs are unchanged, no nonce-reuse protection is provided, and no `Outcome` failure exists; short key/nonce inputs fail at runtime.

## `chacha20-poly1305-decrypt`

```crips
(cane chacha20-poly1305-decrypt ((key (view (List Int))) (nonce (view (List Int))) (aad (view (List Int))) (data (view (List Int)))) -> (Outcome (List Int) Problem))
```

Authenticates and decrypts ChaCha20-Poly1305 data. `data` must be at least 16 bytes; shorter input returns `Err` with message `chacha20-poly1305 input too short`. The last 16 bytes are treated as tag and the preceding bytes as ciphertext; the tag is recomputed with `key`, 12-byte `nonce` prefix, ciphertext, and `aad`. Mismatch returns `Err` with message `chacha20-poly1305 authentication failed`; success returns `Ok` with the decrypted plaintext. Key must provide 32 bytes and nonce 12 bytes; inputs are unchanged, short inputs fail at runtime, and no nonce-reuse protection is provided.
