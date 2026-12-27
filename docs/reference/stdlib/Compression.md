# Compression

Source: [`lib/Compression.crips`](../../../lib/Compression.crips) · [Reference index](../README.md)

Compression and encoding helpers for text and raw bytes: run-length encoding, raw DEFLATE, gzip, and Zstandard (one-shot, dictionaries, and streaming). Byte-oriented functions take and return `List Int` byte values; Text wrappers convert through `text-to-bytes`/`text-from-bytes`. Everything is synchronous and deterministic with no I/O or randomness. Stateless functions only view their inputs; `ZstdEncoder` and `ZstdDecoder` are mutable stream states whose `push!`/`finish!` operations mutate them and are not safe for concurrent use. Decompressors report malformed, truncated, checksum-mismatched, or dictionary-mismatched data as `Outcome ... Problem`; compressors generally cannot fail and return bytes directly.

## Exports

`rle-encode`, `rle-decode`, `compress`, `decompress`, `deflate-compress-bytes`, `deflate-decompress-bytes`, `gzip-compress-bytes`, `gzip-decompress-bytes`, `zstd-compress-bytes`, `zstd-decompress-bytes`, `deflate-compress`, `deflate-decompress`, `gzip-compress`, `gzip-decompress`, `zstd-compress`, `zstd-decompress`, `ZstdEncoder`, `ZstdDecoder`, `ZFrameInfo`, `zstd-compress-bytes-dict`, `zstd-decompress-bytes-dict`, `zstd-compress-dict`, `zstd-decompress-dict`, `zstd-compress-bytes-multisegment`, `zstd-stream-compress-new`, `zstd-stream-compress-new-window`, `zstd-stream-compress-new-dict`, `zstd-stream-compress-new-opts`, `zstd-stream-compress-push!`, `zstd-stream-compress-finish!`, `zstd-stream-compress-finished?`, `zstd-stream-decompress-new`, `zstd-stream-decompress-new-limit`, `zstd-stream-decompress-new-dict`, `zstd-stream-decompress-new-opts`, `zstd-stream-decompress-push!`, `zstd-stream-decompress-finish!`, `zstd-stream-decompress-done?`, `zstd-frame-info`

## `rle-encode`

```crips
(cane rle-encode ((s (view Text))) -> Text)
```

Run-length encodes consecutive identical text characters as `<count>:<character>` runs, using decimal counts and one character per run (for example `"aaabb"` becomes `"3:a2:b"`). Empty input returns `""`. It operates on text characters (`char-code`), not UTF-8 bytes, performs no escaping, has no count/size limit, and is pure and non-failing.

## `rle-decode`

```crips
(cane rle-decode ((s (view Text))) -> (Outcome Text Problem))
```

Decodes the `<count>:<character>` format produced by `rle-encode`, repeating the character after the colon `count` times (`0` is accepted and emits nothing). Returns `Outcome Text Problem`: malformed input yields `Err` with `Problem` message `"missing run length"`, `"expected ':' in compressed stream"`, or `"missing run character"`. Counts are unbounded, so malicious input can request very large allocations/output; trailing incomplete runs error. Pure, view input.

## `compress`

```crips
(cane compress ((s (view Text))) -> Text)
```

Alias for `gzip-compress`: UTF-8 encodes the Text, wraps the bytes in a deterministic single-member gzip stream, and converts the result back to Text. Pure, cannot fail, no side effects.

## `decompress`

```crips
(cane decompress ((s (view Text))) -> (Outcome Text Problem))
```

Alias for `gzip-decompress`: converts Text to bytes, decodes one gzip member with CRC/length verification, and returns the decompressed bytes as Text, propagating any `Err(Problem)` from gzip decoding. Pure, view input.

## `deflate-compress-bytes`

```crips
(cane deflate-compress-bytes ((data (view (List Int)))) -> (List Int))
```

Encodes `data` as a raw RFC 1951 DEFLATE stream in a single fixed-Huffman block (BTYPE 1, BFINAL 1, ending with end-of-block). Uses greedy LZ77 with a 32 KiB window, 3-byte hash, at most 64 hash-chain steps, and a maximum match length of 258 bytes. Output has no zlib/gzip wrapper, is deterministic, and empty input produces a valid empty fixed block. No error return, no input mutation, and no explicit input size limit.

## `deflate-decompress-bytes`

```crips
(cane deflate-decompress-bytes ((data (view (List Int)))) -> (Outcome (List Int) Problem))
```

Inflates a raw DEFLATE stream into bytes, supporting stored (BTYPE 0), fixed-Huffman (BTYPE 1), and dynamic-Huffman (BTYPE 2) blocks. Validates stored-block length complement, dynamic code-length tables, Huffman symbols, and match distances; rejects malformed or truncated streams with `Err(Problem)` (including invalid block type `3`). Stops after the final block and returns its concatenated output; trailing bytes after BFINAL are ignored because consumed length is not exposed or checked. No decompression-size cap is enforced. Pure, view input, no side effects.

## `gzip-compress-bytes`

```crips
(cane gzip-compress-bytes ((data (view (List Int)))) -> (List Int))
```

Builds one deterministic gzip member around `deflate-compress-bytes data`: fixed 10-byte header (`1f 8b 08 00`, zero MTIME, XFL `0`, OS `3`), no optional fields, raw DEFLATE payload, then an 8-byte trailer containing CRC-32 (standard `0xEDB88320` polynomial, little-endian) and uncompressed length ISIZE (little-endian low 32 bits). Returns new bytes, cannot fail, does not mutate input; empty input is valid.

## `gzip-decompress-bytes`

```crips
(cane gzip-decompress-bytes ((data (view (List Int)))) -> (Outcome (List Int) Problem))
```

Decodes one gzip member from `data`. Requires length at least 18 and header magic `1f 8b` with method 8, else returns `Err` `"invalid gzip header"`. Reads header flags and skips FEXTRA (2-byte little-endian length plus payload), NUL-terminated FNAME and FCOMMENT, and a 2-byte FHCRC when flagged; header CRC is not verified and reserved flag bits are not rejected. Inflates the payload from the computed offset, then uses the consumed byte count to read and verify the 8-byte trailer: `Err` with `"truncated gzip trailer"`, `"gzip crc mismatch"`, or `"gzip size mismatch"` (or the underlying DEFLATE error). Processes only the first gzip member; trailing data after its trailer is ignored and concatenated members are not decoded. Pure, view input.

## `zstd-compress-bytes`

```crips
(cane zstd-compress-bytes ((data (view (List Int)))) -> (List Int))
```

Compresses `data` into one single-segment Zstandard frame with content size and 32-bit XXH64 checksum enabled and no dictionary id. Splits input into blocks of at most 131072 bytes and chooses raw, RLE, or compressed encoding per block using greedy 3-byte-hash LZ77 (128-step chain, distances limited by the window), literal Huffman coding (raw/RLE/compressed sections, four streams above 512 literals, FSE-compressed Huffman weights), and predefined/RLE FSE sequence tables; falls back to raw when the compressed payload is not smaller. Deterministic, interoperable with standard zstd, pure, no mutation, no error return; empty input yields a valid empty frame.

## `zstd-decompress-bytes`

```crips
(cane zstd-decompress-bytes ((data (view (List Int)))) -> (Outcome (List Int) Problem))
```

Decodes a complete Zstandard stream consisting of one or more concatenated standard frames and/or skippable frames, with no dictionary and no output-size limit. Validates frame magic/reserved bits/window/block headers, block types and size limits, literals/sequences entropy and repeat offsets, content size when declared, and the low-32-bit XXH64 checksum when present; skippable frame payloads are skipped and concatenated frame outputs are concatenated. Supports single- and multi-segment frames, 1/2/4/8-byte content sizes, large windows, and skippable-only input (returns `Ok` empty). Returns `Err(Problem)` for empty input (`"empty zstd input"`), truncation, malformed data, checksum/content-size mismatch, or dictionary requirements (`"zstd dictionary required"`, `"zstd dictionary id mismatch"`). Pure, view input, no side effects.

## `deflate-compress`

```crips
(cane deflate-compress ((s (view Text))) -> Text)
```

Text wrapper for `deflate-compress-bytes`: converts Text to bytes with `text-to-bytes`, compresses, and converts the raw DEFLATE bytes back with `text-from-bytes`. Pure, cannot fail.

## `deflate-decompress`

```crips
(cane deflate-decompress ((s (view Text))) -> (Outcome Text Problem))
```

Text wrapper for `deflate-decompress-bytes`: converts input Text to bytes, decodes raw DEFLATE, converts `Ok` bytes back to Text, and propagates `Err(Problem)` unchanged. Pure, view input.

## `gzip-compress`

```crips
(cane gzip-compress ((s (view Text))) -> Text)
```

Text wrapper for `gzip-compress-bytes`: UTF-8 encodes Text, builds a deterministic gzip member, and returns the bytes as Text. Pure, cannot fail.

## `gzip-decompress`

```crips
(cane gzip-decompress ((s (view Text))) -> (Outcome Text Problem))
```

Text wrapper for `gzip-decompress-bytes`: converts input Text to bytes, decodes one gzip member, returns `Ok` decompressed Text via `text-from-bytes`, and propagates gzip `Err(Problem)` results. Pure, view input.

## `zstd-compress`

```crips
(cane zstd-compress ((s (view Text))) -> Text)
```

Text wrapper for `zstd-compress-bytes`: converts Text to UTF-8 bytes, compresses to a single-segment zstd frame, and returns it as Text. Pure, cannot fail.

## `zstd-decompress`

```crips
(cane zstd-decompress ((s (view Text))) -> (Outcome Text Problem))
```

Text wrapper for `zstd-decompress-bytes`: converts Text to bytes, decodes the zstd stream, converts output bytes to Text, and propagates any `Err(Problem)`. Pure, view input.

## `ZstdEncoder`

```crips
(blueprint ZstdEncoder (window Int) (dict ZDictInfo) (started Bool) (finished Bool) (input-buf (List Int)) (history (List Int)) (xxh ZXxh64) (ent ZEncEnt))
```

Mutable streaming Zstandard compressor state returned by the `zstd-stream-compress-*` constructors and modified by `zstd-stream-compress-push!`/`finish!`. Fields: `window` is the configured sliding-window/history limit in bytes; `dict` is a cloned parsed dictionary (content, ID, and entropy tables); `started` records whether a frame header has been emitted; `finished` records successful `finish!`; `input-buf` holds unconsumed input bytes awaiting a full block; `history` holds the tail of dictionary/previous input up to `window` for LZ matches; `xxh` is the incremental XXH64 checksum state over all pushed input; and `ent` stores entropy-dictionary flags indicating whether the dictionary's Huffman/FSE tables may be reused. Treat fields as internal; direct edits are unsupported, and the object is not safe for concurrent mutation.

## `ZstdDecoder`

```crips
(blueprint ZstdDecoder (dict ZDictInfo) (inbuf (List Int)) (inpos Int) (phase Int) (frames Int) (failed Bool) (err Text) (input-done Bool) (ended Bool) (skip-rem Int) (active Bool) (frame-window Int) (frame-has-fcs Bool) (frame-fcs Int) (frame-checksum Bool) (state ZFrameState) (hist ZDecHistory) (xxh ZXxh64) (block-type Int) (block-size Int) (block-last Bool) (out-limit Int) (frame-fcs-hi Int) (frame-fcs-lo Int))
```

Mutable streaming Zstandard decoder state returned by `zstd-stream-decompress-*` constructors and modified by `push!`/`finish!`. Fields: `dict` (cloned parsed dictionary); `inbuf` and `inpos` (buffered unconsumed input and read offset); `phase` (parser state: 0 frame header, 1 block header, 2 block payload, 3 checksum, 4 skippable payload); `frames` (completed standard/skippable frame count); `failed` and `err` (sticky failure flag and message); `input-done` (finish succeeded); `ended` (`finish!` was called); `skip-rem` (remaining skippable-frame bytes); `active` (inside a standard frame); `frame-window`, `frame-has-fcs`, `frame-fcs`, `frame-fcs-hi`, `frame-fcs-lo`, and `frame-checksum` (current frame metadata); `state` (persistent per-frame entropy tables and repeat offsets); `hist` (decoded history plus dictionary/window bookkeeping); `xxh` (frame checksum accumulator); `block-type`, `block-size`, and `block-last` (current block header); and `out-limit` (soft per-drain output threshold, `0` for unlimited). Treat fields as internal; not safe for concurrent mutation.

## `ZFrameInfo`

```crips
(blueprint ZFrameInfo (next Int) (window-size Int) (has-content-size Bool) (content-size Int) (has-checksum Bool) (dictionary-id Int) (single-segment Bool) (content-size-hi Int) (content-size-lo Int) (window-size-hi Int) (window-size-lo Int))
```

Blueprint returned by `zstd-frame-info` describing a parsed frame header. Fields: `next` is the byte offset immediately after the header (start of the first block); `window-size` is the decoded window size (equal to the content size for single-segment frames); `has-content-size` indicates whether a Frame_Content_Size field is present; `content-size` is that value (`0` if absent); `has-checksum` is the content-checksum flag; `dictionary-id` is the parsed dictionary ID (`0` if absent); `single-segment` is the single-segment flag; `content-size-hi` and `content-size-lo` split 8-byte content sizes into high/low 32 bits (for smaller sizes `hi` is `0` and `lo` holds the value); and `window-size-hi`/`window-size-lo` split the window size into high/low 32 bits. It describes only the header and does not validate following blocks.

## `zstd-compress-bytes-dict`

```crips
(cane zstd-compress-bytes-dict ((data (view (List Int))) (dict (view (List Int)))) -> (Outcome (List Int) Problem))
```

Compresses `data` into one single-segment Zstandard frame (content size and checksum enabled) using dictionary bytes `dict`, returning `Outcome (List Int) Problem`. Accepts either raw dictionary content or a formatted zstd dictionary (magic `55 a4 30 ec` / `0xEC30A437` little-endian); formatted dictionaries are parsed for Huffman/FSE tables, dictionary ID, and content, and malformed/truncated formatted dictionaries return `Err(Problem)` with a parse message. LZ matching starts with the dictionary content as history; formatted dictionaries enable reuse of their entropy tables and set the frame dictionary ID (encoded in 1, 2, or 4 bytes as sized; `0` is omitted). Raw dictionaries have ID `0` and no tables, so frames using their content do not signal a required dictionary on decode; the same raw dictionary must be supplied or decoding can fail. Deterministic, pure, no mutation.

## `zstd-decompress-bytes-dict`

```crips
(cane zstd-decompress-bytes-dict ((data (view (List Int))) (dict (view (List Int)))) -> (Outcome (List Int) Problem))
```

Decodes a complete Zstandard stream like `zstd-decompress-bytes`, using raw or formatted dictionary bytes `dict`. Parses the dictionary first (malformed formatted dictionaries return `Err(Problem)`), seeds decode history with dictionary content, and uses formatted tables when present. Frames with a nonzero dictionary ID require a provided valid dictionary with matching ID (`Err` `"zstd dictionary required"` or `"zstd dictionary id mismatch"`); frames with ID `0` still use the provided dictionary content/tables if referenced. Supports concatenated and skippable frames, content-size/checksum validation, empty-input errors, and no output limit. Pure, view inputs, no mutation.

## `zstd-compress-dict`

```crips
(cane zstd-compress-dict ((s (view Text)) (dict (view Text))) -> (Outcome Text Problem))
```

Text wrapper for `zstd-compress-bytes-dict`: converts `s` and dictionary text `dict` to UTF-8 bytes with `text-to-bytes`, compresses, returns `Ok` compressed Text via `text-from-bytes`, or propagates dictionary `Err(Problem)`. Pure, no mutation.

## `zstd-decompress-dict`

```crips
(cane zstd-decompress-dict ((s (view Text)) (dict (view Text))) -> (Outcome Text Problem))
```

Text wrapper for `zstd-decompress-bytes-dict`: converts compressed text and dictionary text to bytes, decodes with the dictionary, returns `Ok` Text via `text-from-bytes`, or propagates `Err(Problem)`. Pure, no mutation.

## `zstd-compress-bytes-multisegment`

```crips
(cane zstd-compress-bytes-multisegment ((data (view (List Int))) (window Int)) -> (Outcome (List Int) Problem))
```

Compresses `data` into one multi-segment Zstandard frame (single-segment flag clear, content size and checksum present, no dictionary) using requested `window`. Validates that `window >= 1024` and is representable by a zstd window descriptor whose decoded capacity is at least `window`; descriptors encode `2^(10+exp) + mantissa·2^(7+exp)`, so the advertised window may be rounded up. Invalid windows return `Err(Problem)` `"unsupported zstd window size"`. Uses `window` as the history/distance limit and blocks of `min(131072, window)` bytes; empty input is valid. Deterministic, pure, no mutation.

## `zstd-stream-compress-new`

```crips
(cane zstd-stream-compress-new () -> ZstdEncoder)
```

Creates a fresh `ZstdEncoder` with default window 1 MiB (`1048576` bytes), no dictionary, empty input/history, fresh XXH64 state, and entropy flags from an empty dictionary. No error; no frame header is emitted until the first nonempty `push!` or `finish!`. Pure, only allocates the result.

## `zstd-stream-compress-new-window`

```crips
(cane zstd-stream-compress-new-window ((window Int)) -> (Outcome ZstdEncoder Problem))
```

Creates a fresh encoder with custom `window`, using the same validation as `zstd-compress-bytes-multisegment` (`window >= 1024` and descriptor-representable); returns `Err(Problem)` `"unsupported zstd window size"` otherwise. On success returns `Ok` encoder with empty dictionary, no frame emitted yet; the stored/actual window is the requested value even if the header descriptor rounds up. Pure, only allocates the result.

## `zstd-stream-compress-new-dict`

```crips
(cane zstd-stream-compress-new-dict ((dict (view (List Int)))) -> (Outcome ZstdEncoder Problem))
```

Creates a fresh encoder with default 1 MiB window and dictionary parsed from raw or formatted `dict` bytes (`zstd-stream-compress-new-opts 1048576 dict`). Returns `Err(Problem)` for malformed formatted dictionary; raw dictionary bytes (including empty) are accepted as raw content with ID `0`. Dictionary content seeds initial history (tail limited to the window), formatted tables are reusable, and dictionary ID is written into the frame header. No frame emitted at construction.

## `zstd-stream-compress-new-opts`

```crips
(cane zstd-stream-compress-new-opts ((window Int) (dict (view (List Int)))) -> (Outcome ZstdEncoder Problem))
```

Creates a fresh encoder with custom `window` and dictionary `dict` bytes. Parses the dictionary first, returning `Err(Problem)` for malformed formatted dictionaries, then validates the window and returns `Err(Problem)` `"unsupported zstd window size"` if invalid. On success returns `Ok` encoder configured with cloned dictionary, dictionary history tail, fresh XXH64 state, and no emitted bytes yet.

## `zstd-stream-compress-push!`

```crips
(cane zstd-stream-compress-push! ((enc (edit ZstdEncoder)) (data (view (List Int)))) -> (Outcome (List Int) Problem))
```

Mutates `enc`, feeding `data` bytes and returning `Ok` with newly produced compressed bytes (possibly empty). If `enc` is already finished, returns `Err(Problem)` `"zstd stream already finished"` without changing it. On the first nonempty push it emits a multi-segment frame header (window descriptor, no content size, checksum enabled, dictionary ID if nonzero). All pushed bytes immediately update the running XXH64 checksum and are appended to the input buffer; only emitted blocks update history. While the buffer holds at least `min(131072, window)` bytes, it emits non-final blocks (compressed using LZ against dictionary/history plus entropy coding, or raw/RLE when smaller), removes them from the buffer, and appends them to history trimmed to the window. Empty `data` is accepted and emits nothing unless draining is possible (the invariant keeps the buffer below one block). Compression failures fall back to raw blocks, so the only error is pushing to a finished encoder. Synchronous, mutating, not thread-safe.

## `zstd-stream-compress-finish!`

```crips
(cane zstd-stream-compress-finish! ((enc (edit ZstdEncoder))) -> (Outcome (List Int) Problem))
```

Mutates `enc`, completing the frame and returning `Ok` with final compressed bytes. Returns `Err(Problem)` `"zstd stream already finished"` if already finished. If no nonempty push started the frame, emits the frame header now, so an empty stream produces a valid empty frame. Emits one final block (last flag set) from any buffered input, or an empty raw final block if none, clears the input buffer, appends the 4-byte little-endian low 32 bits of the serialized XXH64 digest of all pushed input, and marks `finished` true. Remaining buffered bytes are not added to history (no later blocks). No other error is reported; synchronous, mutating, not thread-safe.

## `zstd-stream-compress-finished?`

```crips
(cane zstd-stream-compress-finished? ((enc (view ZstdEncoder))) -> Bool)
```

Returns the encoder's `finished` flag: `true` only after `finish!` succeeded, `false` before. View only, no mutation or error; it does not indicate whether buffered input remains (only `finish!` reports/flushes final output).

## `zstd-stream-decompress-new`

```crips
(cane zstd-stream-decompress-new () -> ZstdDecoder)
```

Creates a fresh `ZstdDecoder` with no dictionary, unlimited output (`out-limit` `0`), empty input buffer/history, phase `0`, and fresh checksum state. Returns the decoder directly and cannot fail. Feed bytes incrementally with `push!` (concatenated standard and skippable frames are supported) and end with `finish!`.

## `zstd-stream-decompress-new-limit`

```crips
(cane zstd-stream-decompress-new-limit ((limit Int)) -> ZstdDecoder)
```

Creates a fresh decoder with the same initial state as `zstd-stream-decompress-new` and a per-drain soft output limit `limit`; values `<= 0` (negative normalized to `0`) mean unlimited. During `push!`, draining stops before starting another parser step once accumulated output reaches `limit`; processing is per block/step, so a single step can overshoot the limit, and the limit is not a total stream cap. Call `push!` again with empty data or `finish!` to drain more. Never fails at construction.

## `zstd-stream-decompress-new-dict`

```crips
(cane zstd-stream-decompress-new-dict ((dict (view (List Int)))) -> (Outcome ZstdDecoder Problem))
```

Creates a decoder with raw/formatted dictionary bytes `dict` and unlimited output, equivalent to `zstd-stream-decompress-new-opts(0, dict)`. Malformed formatted dictionaries return `Err(Problem)`; raw bytes are accepted as raw dictionary content. On success returns `Ok` decoder using dictionary content as initial history and formatted tables when present.

## `zstd-stream-decompress-new-opts`

```crips
(cane zstd-stream-decompress-new-opts ((limit Int) (dict (view (List Int)))) -> (Outcome ZstdDecoder Problem))
```

Creates a decoder with output limit `limit` and dictionary `dict` bytes. Malformed formatted dictionaries return `Err(Problem)`; raw dictionary bytes (including empty) are accepted. On success returns `Ok` decoder with `out-limit` set to `limit` (negative becomes `0`/unlimited), dictionary history/tables configured, and frame dictionary-ID checking enabled when frames carry a nonzero ID.

## `zstd-stream-decompress-push!`

```crips
(cane zstd-stream-decompress-push! ((dec (edit ZstdDecoder)) (data (view (List Int)))) -> (Outcome (List Int) Problem))
```

Mutates `dec`, appending `data` to its input buffer and returning `Ok` with newly available decoded bytes (possibly empty or partial due to the soft output limit or incomplete input). Retains unconsumed bytes after compacting consumed input. If `dec` is in sticky failure (`failed`), returns `Err(Problem)` with the stored message without consuming input; otherwise if `finish!` was called (`ended` or `input-done`), returns `Err(Problem)` `"zstd stream already finished"`. Incrementally parses concatenated standard frames and skippable frames, validates headers/blocks/entropy/dictionary IDs/content size/checksum, and skips skippable payloads. On any decode/validation error, sets `failed` and `err` and returns `Err(Problem)`; failures are sticky for later calls. With a positive out-limit, call repeatedly (including with empty data) to drain remaining buffered output; `finish!` ignores the limit. Does not mutate `data`; synchronous, not thread-safe.

## `zstd-stream-decompress-finish!`

```crips
(cane zstd-stream-decompress-finish! ((dec (edit ZstdDecoder))) -> (Outcome (List Int) Problem))
```

Mutates `dec`, signaling end of input and draining all remaining output (`finish = true`, ignoring the soft limit). If `dec` already failed, returns the stored `Err(Problem)`; if `finish!` was already called (`ended`/`input-done`), returns `Err(Problem)` `"zstd stream already finished"`. Always sets `ended` true. With `finish` active, incomplete frame magic/headers/blocks/checksum/skippable payloads report truncation errors; parse/validation errors set `failed`/`err` and return `Err`. If parsing succeeds it sets `input-done` true; if zero frames were completed (empty input) it returns `Err` `"empty zstd input"` without setting `failed`; otherwise returns `Ok` with all remaining decoded bytes. Subsequent calls after success return already-finished errors; after empty-input error they also return already-finished, while after a failure they return the stored failure message. Synchronous, mutating, not thread-safe.

## `zstd-stream-decompress-done?`

```crips
(cane zstd-stream-decompress-done? ((dec (view ZstdDecoder))) -> Bool)
```

Returns the decoder's `ended` flag, which becomes `true` as soon as `finish!` is called, whether it succeeded, failed, or reported empty input. It does not mean decoding succeeded; inspect the `Outcome` returned by `finish!`. View only, no mutation or error.

## `zstd-frame-info`

```crips
(cane zstd-frame-info ((data (view (List Int))) (start Int)) -> (Outcome ZFrameInfo Problem))
```

Parses only a Zstandard frame header starting at byte offset `start` and returns `Outcome ZFrameInfo Problem`. Validates the magic `28 b5 2f fd` (bytes `40 181 47 253`), the reserved header bit, and completeness of the header fields through the content-size field; it does not inspect blocks, checksum, or trailing bytes, and `start` may point inside a larger buffer. Handles single- and multi-segment flags, window descriptor decoding (including high/low split), dictionary ID fields of 0/1/2/4 bytes, checksum flag, and 1/2/4/8-byte content sizes (2-byte adds 256; 8-byte is split into hi/lo). Errors are `Err(Problem)` with messages including `"truncated zstd frame"`, `"invalid zstd magic"`, `"zstd reserved bit set"`, `"truncated zstd window descriptor"`, `"truncated zstd dictionary id"`, and `"truncated zstd content size"`. Pure, view input, no side effects.
