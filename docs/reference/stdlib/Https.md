# Https

Source: [`lib/Https.crips`](../../../lib/Https.crips) · [Reference index](../README.md)

The `Https` module provides TLS-backed HTTP/1.1 clients, HPACK header compression, HTTP/2 framing and connection handling for TLS 1.2, TLS 1.3, and cleartext h2c, a shared HTTP/2 connection wrapper, and redirect URL resolution.

Network and TLS operations are synchronous and blocking. Functions that can recover from failure return `Outcome` with an `Err Problem`; no exported function in this module calls `panic`. Functions whose names end in `!` mutate connection or HPACK context state and require an `edit` binding. Caller-owned TLS connections and TCP streams are not closed by the `-on` and `-io` variants; one-shot client helpers manage their own connection and close it before returning once setup succeeds.

## Exports

`https-psk-request`, `https-psk-get`, `https-psk-post`, `https12-request`, `https12-request-on`, `https12-get`, `https12-post`, `https12-get-follow`, `https13-request`, `https13-request-on`, `https13-get`, `https13-post`, `https13-get-follow`, `HpackContext`, `HpackInt`, `HpackString`, `hpack-context-new`, `hpack-set-max-size!`, `hpack-context-size`, `hpack-context-count`, `hpack-dynamic-entry`, `hpack-encode-integer`, `hpack-decode-integer`, `hpack-huffman-encode`, `hpack-huffman-decode`, `hpack-encode-string`, `hpack-encode-headers`, `hpack-decode-headers`, `hpack-static-table`, `Http2FrameHeader`, `Http2Frame`, `Http2Io`, `Http2Connection`, `Http2Request`, `Http2Push`, `http2-frame-header-encode`, `http2-frame-header-decode`, `http2-frame-encode`, `http2-frame-decode`, `http2-header-list-size`, `http2-client-new`, `http2-server-new`, `http2-client-handshake`, `http2-server-handshake`, `http2-pump-frame`, `http2-send-frame`, `http2-pump-frame-io`, `http2-send-frame-io`, `http2-client-handshake-io`, `http2-server-handshake-io`, `http2-request-io`, `http2-server-next-request-io`, `http2-server-respond-io`, `http2-request-on`, `http2-client-request`, `http2-server-next-request`, `http2-server-respond`, `http2-pump-frame-13`, `http2-send-frame-13`, `http2-client-handshake-13`, `http2-server-handshake-13`, `http2-request-on-13`, `http2-client-request-13`, `http2-server-next-request-13`, `http2-server-respond-13`, `https2-request`, `https2-get`, `https2-post`, `https2-request-13`, `https2-get-13`, `https2-post-13`, `http2-set-scheme!`, `http2-set-local-max-concurrent!`, `http2-set-local-max-header-list-size!`, `http2-set-local-initial-window!`, `http2-set-send-padding!`, `http2-set-header-padding!`, `http2-enable-push!`, `http2-set-enable-push!`, `http2-set-priority!`, `http2-client-priority-io`, `http2-client-priority-on`, `http2-client-priority-on-13`, `http2-client-open-io`, `http2-client-flush-io`, `http2-client-await-io`, `http2-client-ready?`, `http2-client-open-on`, `http2-client-flush-on`, `http2-client-await-on`, `http2-client-open-on-13`, `http2-client-flush-on-13`, `http2-client-await-on-13`, `http2-client-take-push`, `http2-client-next-push-io`, `http2-flow-pause!`, `http2-flow-resume-io`, `http2-flow-resume-on`, `http2-flow-resume-on-13`, `http2-server-push-promise-io`, `http2-server-push-io`, `http2-server-queue-response-io`, `http2-server-flush-io`, `http2-tcp-io`, `h2c-client-new`, `h2c-server-new`, `h2c-request`, `h2c-get`, `h2c-post`, `h2c-request-on`, `h2c-server-next-request`, `h2c-server-respond`, `h2c-upgrade-request`, `h2c-upgrade-request-on`, `h2c-upgrade-request-io`, `h2c-upgrade-get`, `h2c-upgrade-post`, `h2c-request-upgrade`, `h2c-request-upgrade-on`, `h2c-get-upgrade`, `h2c-post-upgrade`, `http2-set-h2c-upgrade-reject!`, `h2c-reject-upgrade!`, `Http2Shared`, `http2-shared-new`, `http2-shared-io`, `http2-shared-from`, `http2-shared-tcp`, `http2-shared-tcp-from`, `http2-shared-ready?`, `http2-shared-open`, `http2-shared-flush`, `http2-shared-await`, `http2-shared-request`, `http2-shared-take-push`, `http2-shared-priority`, `http2-shared-server-next-request`, `http2-shared-server-respond`, `http2-shared-server-queue-response`, `http2-shared-server-flush`, `http2-shared-server-push`, `http2-shared-flow-pause!`, `http2-shared-flow-resume`, `http2-shared-handshake`, `http2-shared-pump-frame`, `redirect-resolve`, `redirect-path`, `redirect-target-resolve`, `HttpRedirectTarget`

## `https-psk-request`

```crips
(cane https-psk-request ((host (view Text)) (port Int) (psk (view Text)) (method (view Text)) (path (view Text)) (body (view Text))) -> (Outcome Text Problem))
```

Opens a TCP connection to `host:port`, negotiates TLS-PSK using `psk` (with `host` as the server name), writes a minimal HTTP/1.1 request with `Host`, `Content-Length`, and `Connection: close`, and returns the raw response text. The request uses `method`, `path`, and `body`. Reads at most 32 chunks of 4096 bytes, stopping once the response appears complete (headers plus a complete chunked body or enough bytes for `Content-Length`) or the peer closes; an `unexpected eof` after some data is treated as completion. The TLS connection is closed after reading. Returns `Err` for TLS negotiation, write, or read failures; the response is not parsed into `Response` and redirects are not followed.

## `https-psk-get`

```crips
(cane https-psk-get ((host (view Text)) (port Int) (psk (view Text)) (path (view Text))) -> (Outcome Text Problem))
```

Convenience wrapper around `https-psk-request` that sends `GET` to `path` with an empty body and returns the raw response text as an `Outcome`.

## `https-psk-post`

```crips
(cane https-psk-post ((host (view Text)) (port Int) (psk (view Text)) (path (view Text)) (body (view Text))) -> (Outcome Text Problem))
```

Convenience wrapper around `https-psk-request` that sends `POST` to `path` with `body` and returns the raw response text as an `Outcome`.

## `https12-request`

```crips
(cane https12-request ((host (view Text)) (port Int) (method (view Text)) (path (view Text)) (headers (view (List Text))) (body (view Text))) -> (Outcome Response Problem))
```

Opens a TCP connection to `host:port`, negotiates TLS 1.2 with ALPN `http/1.1`, sends one HTTP/1.1 request, returns the parsed `Response` from `Http`, and closes the TLS connection before returning. `headers` is a list of raw header lines sent verbatim in addition to the generated `Host`, `Connection: keep-alive`, and `Content-Length` headers. Returns `Err` if TLS negotiation or the request/response exchange fails. One connection is used per call; no redirects are followed.

## `https12-request-on`

```crips
(cane https12-request-on ((conn (edit Tls12Connection)) (host (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Text))) (body (view Text))) -> (Outcome Response Problem))
```

Sends one HTTP/1.1 request over the caller-owned TLS 1.2 connection `conn` without closing it. `headers` is a list of raw header lines; `body` is sent with a generated `Content-Length` computed from its byte length, and `Connection: keep-alive` is requested. Reads the response in up to 256 chunks of 4096 bytes, stopping when complete or at EOF; a `tls12 alert` or `unexpected eof` after some data is treated as end of response. Returns the parsed `Response` or an `Err` from TLS write/read or response completion. The caller remains responsible for keeping the connection open for reuse and closing it.

## `https12-get`

```crips
(cane https12-get ((host (view Text)) (port Int) (path (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `https12-request` that sends `GET` to `path` with no extra headers and an empty body.

## `https12-post`

```crips
(cane https12-post ((host (view Text)) (port Int) (path (view Text)) (body (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `https12-request` that sends `POST` to `path` with no extra headers and the supplied body.

## `https12-get-follow`

```crips
(cane https12-get-follow ((host (view Text)) (port Int) (path (view Text)) (max-redirects Int)) -> (Outcome Response Problem))
```

Opens a TLS 1.2 connection with ALPN `http/1.1` and repeatedly sends `GET` requests, following HTTP redirects (`301`, `302`, `303`, `307`, `308` with a `Location` header) up to `max-redirects` hops. An empty starting path is treated as `/`. Redirect locations are resolved with `redirect-resolve` relative to the current host, port, and path. Redirects to a scheme other than `https`, empty or malformed locations, or connection/request failures return `Err`. If the redirect limit is already zero, the redirect response itself is returned as `Ok`. The connection is reused when the target has the same host and port and the response is keep-alive; otherwise the old connection is closed and a new one opened. The final TLS connection is always closed before returning.

## `https13-request`

```crips
(cane https13-request ((host (view Text)) (port Int) (method (view Text)) (path (view Text)) (headers (view (List Text))) (body (view Text))) -> (Outcome Response Problem))
```

TLS 1.3 equivalent of `https12-request`: opens a TCP connection, negotiates TLS 1.3 with ALPN `http/1.1`, sends one HTTP/1.1 request, returns the parsed `Response`, and closes the TLS connection. Returns `Err` on TLS negotiation, write, or read failure.

## `https13-request-on`

```crips
(cane https13-request-on ((conn (edit Tls13Connection)) (host (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Text))) (body (view Text))) -> (Outcome Response Problem))
```

TLS 1.3 equivalent of `https12-request-on`: sends one HTTP/1.1 request over a caller-owned TLS 1.3 connection without closing it and returns the parsed `Response`. Reads the response in up to 256 chunks of 4096 bytes; a `tls13 alert` or `unexpected eof` after some data is treated as end of response. The caller owns and must close the connection.

## `https13-get`

```crips
(cane https13-get ((host (view Text)) (port Int) (path (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `https13-request` that sends `GET` to `path` with no extra headers and an empty body.

## `https13-post`

```crips
(cane https13-post ((host (view Text)) (port Int) (path (view Text)) (body (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `https13-request` that sends `POST` to `path` with no extra headers and the supplied body.

## `https13-get-follow`

```crips
(cane https13-get-follow ((host (view Text)) (port Int) (path (view Text)) (max-redirects Int)) -> (Outcome Response Problem))
```

TLS 1.3 equivalent of `https12-get-follow`: follows `GET` redirects up to `max-redirects` hops, resolves locations relative to the current request, rejects non-`https` targets and malformed or empty locations with `Err`, reuses the connection only for the same host and port with a keep-alive response, and closes the final TLS 1.3 connection. A zero redirect budget returns the redirect response as `Ok`; an empty path starts as `/`.

## `HpackContext`

```crips
(blueprint HpackContext (dynamic (List Header)) (size Int) (max-size Int) (limit-size Int) (pending-min Int) (pending-final Int))
```

HPACK dynamic table and pending size-update state. Fields:

- `dynamic`: newest-first list of `Header` entries in the dynamic table; list index 0 corresponds to HPACK index 62.
- `size`: current dynamic table size in bytes, counting `32 + name text length + value text length` per entry.
- `max-size`: current maximum dynamic table size in bytes.
- `limit-size`: highest table maximum seen or advertised; inbound dynamic table size updates larger than this are rejected.
- `pending-min` and `pending-final`: minimum and final pending table size updates to emit on the next `hpack-encode-headers` call, or `-1` when there is no pending update.

## `HpackInt`

```crips
(blueprint HpackInt (value Int) (next Int))
```

Result of decoding an HPACK integer. `value` is the decoded integer and `next` is the offset in the input byte list immediately after the consumed bytes.

## `HpackString`

```crips
(blueprint HpackString (value Text) (next Int))
```

Result of decoding an HPACK string. `value` is the decoded text and `next` is the offset immediately after the encoded string bytes.

## `hpack-context-new`

```crips
(cane hpack-context-new () -> HpackContext)
```

Creates a fresh `HpackContext` with an empty dynamic table, size `0`, maximum and limit size `4096`, and no pending table size updates (`pending-min` and `pending-final` set to `-1`). No I/O or validation is involved.

## `hpack-set-max-size!`

```crips
(cane hpack-set-max-size! ((ctx (edit HpackContext)) (new-size Int)) -> ())
```

Mutates the context by setting its maximum dynamic table size to `new-size` and immediately evicting oldest dynamic entries until the table fits. If `new-size` exceeds `limit-size`, `limit-size` is raised to match. Records a pending size update: `pending-min` becomes the smallest requested size since the last encode and `pending-final` becomes `new-size`; these are emitted by the next `hpack-encode-headers` call. `new-size` is not validated, so negative values evict all existing entries immediately, suppress pending update emission, and cause subsequent insertions to clear the table as well; no bytes are written by this call.

## `hpack-context-size`

```crips
(cane hpack-context-size ((ctx (view HpackContext))) -> Int)
```

Returns the current dynamic table size in bytes from the context. This is a read-only query with no mutation.

## `hpack-context-count`

```crips
(cane hpack-context-count ((ctx (view HpackContext))) -> Int)
```

Returns the number of entries currently stored in the dynamic table. This is a read-only query with no mutation.

## `hpack-dynamic-entry`

```crips
(cane hpack-dynamic-entry ((ctx (view HpackContext)) (index Int)) -> (Maybe Header))
```

Returns `Some` with a freshly cloned `Header` for the zero-based dynamic table `index` (index `0` is the newest entry), or `None` when `index` is negative or at least the entry count. Does not mutate the context and does not expose the internal stored header.

## `hpack-encode-integer`

```crips
(cane hpack-encode-integer ((value Int) (prefix-bits Int) (prefix-byte Int)) -> (List Int))
```

Encodes a non-negative integer using an HPACK integer prefix of `prefix-bits` bits and preserving the non-prefix high bits of `prefix-byte`. Values smaller than the prefix mask fit in one byte; values at or above the mask use continuation bytes (note that `value` exactly equal to the mask produces a continuation encoding beginning with the mask followed by `0`). Returns a newly allocated byte list. `value`, `prefix-bits`, and `prefix-byte` are not range-checked.

## `hpack-decode-integer`

```crips
(cane hpack-decode-integer ((bytes (view (List Int))) (offset Int) (prefix-bits Int)) -> (Outcome HpackInt Problem))
```

Decodes an HPACK integer starting at `offset` using a `prefix-bits`-wide prefix. On success returns `Ok` with an `HpackInt` holding the value and offset just past the encoding. Returns `Err` with an `hpack integer truncated` problem when `offset` is out of bounds or continuation bytes end early, and `hpack integer overflow` if the decoded shift reaches or exceeds 63 bits. Does not mutate its input.

## `hpack-huffman-encode`

```crips
(cane hpack-huffman-encode ((data (view (List Int)))) -> (List Int))
```

Encodes a byte list as HPACK Huffman code and pads the final partial byte with one bits. Inputs are expected to contain byte values `0..255`; an out-of-range value silently stops encoding at that element, returning the bytes produced for the valid prefix (with any pending bits padded) rather than an error. Returns a new byte list.

## `hpack-huffman-decode`

```crips
(cane hpack-huffman-decode ((data (view (List Int)))) -> (Outcome Text Problem))
```

Decodes HPACK Huffman-coded bytes into `Text`. Empty input decodes to an empty `Ok` string. Returns `Err` for an invalid Huffman code, an unexpected EOS symbol, or invalid final padding (more than seven pending bits, or pending bits that are not all one bits when the decoder is not at a code boundary). Does not mutate its input.

## `hpack-encode-string`

```crips
(cane hpack-encode-string ((s (view Text)) (use-huffman Bool)) -> (List Int))
```

Encodes `s` as an HPACK string with a seven-bit length prefix. When `use-huffman` is `true`, sets the Huffman flag bit and emits Huffman-coded bytes; otherwise emits raw bytes with the flag unset. Returns a newly allocated byte list and does not choose the shorter representation automatically.

## `hpack-encode-headers`

```crips
(cane hpack-encode-headers ((ctx (edit HpackContext)) (headers (view (List Header)))) -> (List Int))
```

Encodes a list of `Header` values into an HPACK block while mutating `ctx`. First emits any pending dynamic table size update(s): `pending-min` with a five-bit prefix, and a second update with `pending-final` if the two differ, then clears both pending fields. For each header in order, emits an indexed representation when an exact static or dynamic match exists; otherwise emits a literal-with-incremental-indexing representation using an indexed name when available (or a literal name otherwise) plus the value, then inserts the entry into the dynamic table with eviction as needed. String values use Huffman only when its encoding is strictly shorter. Returns a newly allocated byte list; has no `Outcome` and does not validate header names, values, or lowercase requirements.

## `hpack-decode-headers`

```crips
(cane hpack-decode-headers ((ctx (edit HpackContext)) (block (view (List Int)))) -> (Outcome (List Header) Problem))
```

Decodes an HPACK block into a new list of cloned `Header` values while mutating `ctx`. Supports indexed fields, literal fields with incremental indexing (inserted into the dynamic table), literal fields without indexing (not inserted), and dynamic table size updates. Dynamic table size updates are allowed only before the first header in the block, must not exceed `ctx.limit-size`, and immediately resize and evict the table. Returns `Ok` with headers in decoded order or `Err` on zero/out-of-range indices, malformed or truncated integers/strings, invalid Huffman data, a size update after a header, or an oversized size update. The dynamic table may already contain entries from earlier headers in the block when an error is returned. No header list size or name/value validation is performed.

## `hpack-static-table`

```crips
(cane hpack-static-table () -> (List Header))
```

Returns a fresh list of the 61 standard HPACK static table entries as `Header` values, in HPACK index order (list index 0 is HPACK index 1). The entries start with `:authority` `""`, `:method` `GET`/`POST`, and continue through the standard header names, with values as defined in the HPACK static table. Each call allocates a new list and new headers, so mutating the returned list does not affect later calls.

## `Http2FrameHeader`

```crips
(blueprint Http2FrameHeader (length Int) (frame-type Int) (flags Int) (stream-id Int))
```

Decoded or to-be-encoded HTTP/2 frame header fields: `length` is the 24-bit payload length; `frame-type` and `flags` are 8-bit values; `stream-id` is the 31-bit stream identifier with the reserved high bit cleared. Constructing the blueprint directly performs no validation.

## `Http2Frame`

```crips
(blueprint Http2Frame (frame-type Int) (flags Int) (stream-id Int) (payload (List Int)))
```

HTTP/2 frame value: `frame-type`, `flags`, and `stream-id` identify the frame header, and `payload` is the frame payload as a list of byte integers. Used by frame encoding/decoding and I/O helpers; constructing the blueprint directly does not validate field ranges or payload size.

## `Http2Io`

```crips
(blueprint Http2Io (read-text (Cane (Int) -> (Outcome Text Problem))) (write-text (Cane (Text) -> (Outcome () Problem))))
```

Transport callback pair used by the HTTP/2 I/O functions. `read-text` is a function taking a maximum byte count and returning `Outcome Text Problem`; a returned empty `Text` signals EOF to the pump, and non-empty text supplies raw bytes. `write-text` takes a `Text` containing encoded frame bytes and returns `Outcome () Problem`. Callbacks are synchronous and are invoked without buffering beyond the connection's receive buffer; errors returned by callbacks propagate to the caller.

## `Http2Connection`

```crips
(blueprint Http2Connection (is-client Bool) (encoder HpackContext) (decoder HpackContext) (next-stream-id Int) (last-peer-stream-id Int) (local-max-frame-size Int) (peer-max-frame-size Int) (local-initial-window Int) (peer-initial-window Int) (send-window Int) (recv-window Int) (peer-max-concurrent Int) (peer-enable-push Bool) (local-enable-push Bool) (stream-ids (List Int)) (stream-states (List Int)) (stream-send-windows (List Int)) (stream-recv-windows (List Int)) (stream-headers (List (List Header))) (stream-bodies (List (List Int))) (stream-statuses (List Int)) (ready-requests (List Int)) (ready-responses (List Int)) (recv-buffer (List Int)) (pending-active Bool) (pending-stream-id Int) (pending-block (List Int)) (pending-end-stream Bool) (expected-peer-settings Bool) (goaway-received Bool) (goaway-last-stream-id Int) (goaway-error-code Int) (closed Bool) (preface-received Bool) (preface-sent Bool) (scheme Text) (local-max-concurrent Int) (local-max-header-list-size Int) (peer-max-header-list-size Int) (conn-flow-paused Bool) (conn-window-pending Int) (stream-flow-paused (List Int)) (stream-window-pending (List Int)) (stream-deps (List Int)) (stream-weights (List Int)) (stream-credits (List Int)) (stream-exclusive (List Int)) (stream-push-parents (List Int)) (stream-pushed (List Int)) (stream-pending-data (List (List Int))) (stream-pending-end (List Int)) (stream-response-ready (List Int)) (send-padding Int) (send-header-padding Int) (push-queue (List Http2Push)) (pending-kind Int) (pending-promised-id Int) (sync-mutex MutexHandle) (sync-cond CondVar) (reader-active Bool) (pump-error Text) (h2c-reject-status Int) (h2c-reject-body Text))
```

Complete HTTP/2 connection state. Fields:

- Role and codecs: `is-client` is `true` for client connections and `false` for servers; `encoder` and `decoder` are HPACK contexts for outbound and inbound blocks; `next-stream-id` is the next locally initiated stream id (odd for clients starting at 1, even for servers starting at 2); `last-peer-stream-id` is the highest accepted peer-initiated stream id; `scheme` is the `:scheme` pseudo-header used for outgoing requests and pushes (`"https"` by default, `"http"` for h2c constructors).
- Frame and flow-control settings: `local-max-frame-size` and `peer-max-frame-size` are acceptable inbound and peer-advertised outbound frame sizes (default `16384`); `local-initial-window` and `peer-initial-window` are initial stream window sizes advertised by each side (default `65535`); `send-window` and `recv-window` are connection-level flow-control windows; `peer-max-concurrent` is the peer's advertised concurrent-stream limit (`-1` unlimited); `local-max-concurrent` is the locally advertised/enforced limit (`-1` unlimited for clients, `100` for servers); `local-max-header-list-size` and `peer-max-header-list-size` are inbound limits and peer-advertised outbound limits (`-1` unlimited).
- Push flags: `peer-enable-push` records whether the peer accepts server pushes; `local-enable-push` records whether this side accepts pushes (clients default `false`, servers default `true`).
- Per-stream parallel arrays, indexed by the same slot: `stream-ids` holds stream ids; `stream-states` holds state codes (`0` idle, `1` open, `2` local half-closed, `3` remote half-closed, `4` closed); `stream-send-windows` and `stream-recv-windows` hold per-stream flow-control windows; `stream-headers` and `stream-bodies` accumulate decoded headers and body bytes; `stream-statuses` holds the parsed `:status` for client responses; `stream-flow-paused` marks streams whose receive window updates are paused; `stream-window-pending` holds withheld inbound byte counts; `stream-deps`, `stream-weights`, and `stream-exclusive` hold the HTTP/2 priority tree parent, weight (`1..256`), and exclusivity flag; `stream-credits` holds scheduler credits; `stream-push-parents` holds the parent stream id for pushed streams (`-1` otherwise); `stream-pushed` marks pushed/promised streams; `stream-pending-data` holds queued outbound body bytes; `stream-pending-end` marks whether END_STREAM follows pending data; `stream-response-ready` is a per-stream flag initialized/reset to `0` and not otherwise read by this module.
- Consumption queues and input: `ready-requests` and `ready-responses` list stream ids whose remote end has completed and which await consumption; `recv-buffer` stores unconsumed inbound bytes.
- Header-block continuation state: `pending-active` is true while a CONTINUATION sequence is expected; `pending-stream-id`, `pending-block`, `pending-end-stream`, `pending-kind` (`0` none, `1` HEADERS, `5` PUSH_PROMISE), and `pending-promised-id` hold the partial frame metadata and accumulated block.
- Handshake and shutdown: `expected-peer-settings` is true after sending local SETTINGS until a non-ACK SETTINGS arrives; `goaway-received`, `goaway-last-stream-id`, and `goaway-error-code` record a processed GOAWAY; `closed` marks a terminal connection error; `preface-received` and `preface-sent` track handshake progress.
- Pause state and outbound shaping: `conn-flow-paused` and `conn-window-pending` track connection-level receive pause and withheld bytes; `send-padding` is the number of DATA padding bytes (`0` disables); `send-header-padding` is the number of HEADERS/PUSH_PROMISE padding bytes (`0` disables); `push-queue` stores received `Http2Push` records.
- Synchronization and h2c rejection: `sync-mutex` serializes exported operations on the connection; `sync-cond` coordinates blocking pump/read waits; `reader-active` indicates a thread is blocked in an underlying read; `pump-error` stores the last read/EOF error text; `h2c-reject-status` and `h2c-reject-body` configure an HTTP status/body for rejecting HTTP/1.1 h2c upgrade requests (`status <= 0` disables rejection).

## `Http2Request`

```crips
(blueprint Http2Request (stream-id Int) (method Text) (path Text) (scheme Text) (authority Text) (headers (List Header)) (body Text))
```

Decoded HTTP/2 request delivered to a server. Fields: `stream-id` is the request stream; `method`, `path`, `scheme`, and `authority` come from the corresponding `:` pseudo-headers (empty if absent); `headers` holds cloned regular headers with pseudo-headers removed; `body` holds accumulated request DATA bytes decoded as text.

## `Http2Push`

```crips
(blueprint Http2Push (stream-id Int) (parent-stream-id Int) (method Text) (path Text) (scheme Text) (authority Text) (headers (List Header)))
```

Received HTTP/2 server push promise. Fields: `stream-id` is the promised stream id; `parent-stream-id` is the associated request stream; `method`, `path`, `scheme`, and `authority` come from the promised request pseudo-headers; `headers` holds cloned regular headers without pseudo-headers.

## `http2-frame-header-encode`

```crips
(cane http2-frame-header-encode ((length Int) (frame-type Int) (flags Int) (stream-id Int)) -> (List Int))
```

Encodes a 9-byte HTTP/2 frame header as a new byte list: 24-bit big-endian length, 8-bit frame type, 8-bit flags, and 31-bit big-endian stream id. Type and flags are masked to 8 bits, the stream id's reserved high bit is cleared, and the length is written in its low 24 bits; no range validation or error is reported.

## `http2-frame-header-decode`

```crips
(cane http2-frame-header-decode ((bytes (view (List Int))) (offset Int)) -> (Outcome Http2FrameHeader Problem))
```

Decodes the 9-byte frame header at `offset` from the byte list. Returns `Ok` with an `Http2FrameHeader` (reserved stream-id bit cleared) or `Err` with `http2 truncated frame header` if `offset` is negative or fewer than nine bytes remain. Does not validate the declared payload length against the buffer or maximum frame size.

## `http2-frame-encode`

```crips
(cane http2-frame-encode ((frame (view Http2Frame))) -> (List Int))
```

Serializes an `Http2Frame` to a new byte list by encoding a frame header with the payload length and then appending the payload bytes verbatim. Header type/flags are masked to 8 bits and the stream id to 31 bits. No frame-size, field-range, or payload-byte-range validation is performed.

## `http2-frame-decode`

```crips
(cane http2-frame-decode ((bytes (view (List Int))) (offset Int)) -> (Outcome Http2Frame Problem))
```

Decodes one frame starting at `offset`. Returns `Err` if the nine-byte header is truncated or if fewer than the declared payload bytes remain (`http2 truncated frame payload`). On success returns `Ok` with a new `Http2Frame` containing a fresh copy of the payload and ignores any trailing bytes after that frame. Does not enforce maximum frame size or validate frame type, flags, or stream id.

## `http2-header-list-size`

```crips
(cane http2-header-list-size ((hs (view (List Header)))) -> Int)
```

Computes the HTTP/2 header list size for a list of headers as the sum over entries of `32 + name length + value length`, using text lengths. Returns the total as an `Int` without enforcing any limit or mutating input.

## `http2-client-new`

```crips
(cane http2-client-new () -> Http2Connection)
```

Creates a fresh client `Http2Connection` without performing I/O or a handshake. Defaults include `is-client` true, new HPACK contexts, `next-stream-id` `1`, `last-peer-stream-id` `0`, local and peer max frame size `16384`, local and peer initial windows `65535`, send and receive connection windows `65535`, `peer-max-concurrent` `-1`, `peer-enable-push` true, `local-enable-push` false (the client must enable push to accept pushes), `local-max-concurrent` `-1`, both max header list sizes `-1`, scheme `"https"`, zero padding, empty queues and buffers, and fresh synchronization primitives.

## `http2-server-new`

```crips
(cane http2-server-new () -> Http2Connection)
```

Creates a fresh server `Http2Connection` without performing I/O or a handshake. Defaults make it a server (`is-client` false), `next-stream-id` `2`, `last-peer-stream-id` `0`, max frame size `16384`, initial windows `65535`, connection windows `65535`, `peer-max-concurrent` `-1`, both push flags true, `local-max-concurrent` `100`, both max header list sizes `-1`, scheme `"https"`, zero padding, empty queues and buffers, and fresh synchronization primitives.

## `http2-client-handshake`

```crips
(cane http2-client-handshake ((tls (edit Tls12Connection)) (h2 (edit Http2Connection))) -> (Outcome () Problem))
```

Delegates to `http2-client-handshake-io` using callbacks over the caller-owned TLS 1.2 connection. Sends the client connection preface and SETTINGS once, mutating `h2` handshake flags; does not close `tls`. Returns `Err` on write failure.

## `http2-server-handshake`

```crips
(cane http2-server-handshake ((tls (edit Tls12Connection)) (h2 (edit Http2Connection))) -> (Outcome () Problem))
```

Delegates to `http2-server-handshake-io` over the caller-owned TLS 1.2 connection. It accepts either the HTTP/2 prior-knowledge preface or an HTTP/1.1 `Upgrade: h2c` request and sends server SETTINGS on success; does not close `tls`. Returns `Err` on handshake, protocol, IO, or upgrade failure.

## `http2-pump-frame`

```crips
(cane http2-pump-frame ((tls (edit Tls12Connection)) (h2 (edit Http2Connection))) -> (Outcome Bool Problem))
```

Delegates to `http2-pump-frame-io` using callbacks over the caller-owned TLS 1.2 connection. Reads and dispatches at most one frame, mutating both `tls` and `h2`; returns `Ok true` after a processed frame or `Err` on IO/protocol failure. Does not close `tls`.

## `http2-send-frame`

```crips
(cane http2-send-frame ((tls (edit Tls12Connection)) (frame (view Http2Frame))) -> (Outcome () Problem))
```

Delegates to `http2-send-frame-io` using the caller-owned TLS 1.2 connection, writing one encoded frame. Returns the write `Outcome`; it does not mutate connection state beyond the TLS write and does not close `tls`.

## `http2-pump-frame-io`

```crips
(cane http2-pump-frame-io ((io (view Http2Io)) (h2 (edit Http2Connection))) -> (Outcome Bool Problem))
```

Reads and dispatches one HTTP/2 frame from `io`, mutating `h2`. It locks the connection mutex, uses any already-buffered complete frame first, otherwise performs a synchronous callback read of up to 16384 bytes, appends to the receive buffer, parses a frame, and dispatches handlers. Handlers update state and may write control frames (SETTINGS ACK, PING ACK, WINDOW_UPDATE, RST_STREAM, GOAWAY) through `io`. Returns `Ok true` when a frame is processed, or `Err` on read failure, unexpected EOF, malformed input, or protocol violations; some errors send GOAWAY/RST and set `closed`. Uses `sync-mutex` and `sync-cond` so another blocked pump/waiter coordinates rather than reading simultaneously.

## `http2-send-frame-io`

```crips
(cane http2-send-frame-io ((io (view Http2Io)) (frame (view Http2Frame))) -> (Outcome () Problem))
```

Encodes `frame` and writes its bytes through `io.write-text`. Returns `Ok ()` on write success or the write callback's `Err`. It does not inspect or mutate connection state, enforce frame size limits, or lock the connection mutex; callers must serialize writes.

## `http2-client-handshake-io`

```crips
(cane http2-client-handshake-io ((io (view Http2Io)) (h2 (edit Http2Connection))) -> (Outcome () Problem))
```

Performs the client HTTP/2 handshake over `io` if not already sent. Locks the connection mutex; if `preface-sent` is already true, returns `Ok ()` without I/O. Otherwise writes the 24-byte client preface (`PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n`), then sends a SETTINGS frame advertising `ENABLE_PUSH` from `local-enable-push`, `MAX_CONCURRENT_STREAMS` when `local-max-concurrent >= 0`, `INITIAL_WINDOW_SIZE` when `local-initial-window` differs from `65535`, and `MAX_HEADER_LIST_SIZE` when `local-max-header-list-size >= 0`. On success sets `preface-sent` and `expected-peer-settings` and returns `Ok ()`; write failures return `Err`. Does not wait for the peer's SETTINGS.

## `http2-server-handshake-io`

```crips
(cane http2-server-handshake-io ((io (view Http2Io)) (h2 (edit Http2Connection))) -> (Outcome () Problem))
```

Performs the server handshake over `io` and handles cleartext h2c upgrade negotiations. If `preface-received` is already true, returns `Ok ()`. Reads at least four bytes: if they begin with `PRI `, validates the full 24-byte client preface (sending GOAWAY with error code 1 and setting `closed` on mismatch), marks `preface-received`, sends server SETTINGS (`MAX_CONCURRENT_STREAMS` if enabled, `MAX_FRAME_SIZE` `16384`, optional initial window and header list size), sets `preface-sent` and `expected-peer-settings`, and returns `Ok ()`. If the input does not start with `PRI ` but starts with an uppercase ASCII byte, it treats the connection as an HTTP/1.1 `Upgrade: h2c` request: validates HTTP/1.1 version, `Upgrade: h2c`, `Connection` tokens `upgrade` and `http2-settings`, and the `HTTP2-Settings` header; on invalid requests it writes a `426 Upgrade Required` response and returns `Err`. Invalid base64url or settings payload writes `400 Bad Request` and returns `Err`. If `h2c-reject-status > 0`, it writes that rejection status/body and returns `Err`. Otherwise it writes `101 Switching Protocols`, maps the HTTP/1.1 request onto stream 1 (including any body), marks the remote side ended and `last-peer-stream-id` 1, sends server SETTINGS, then reads the HTTP/2 client preface and returns `Ok ()`. A non-`PRI ` first byte outside `A`–`Z` sends GOAWAY protocol error and returns `Err`. Returns `Err` on IO/protocol failure.

## `http2-request-io`

```crips
(cane http2-request-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Convenience client operation over `io`: verifies `h2` is a client, performs the client handshake if needed, opens a new stream with `http2-client-open-io`, flushes queued request body with `http2-client-flush-io`, and awaits the response for that stream with `http2-client-await-io`. Returns the `Response` or `Err` from any step. Mutates `h2` and writes request frames; no connection close is performed. Because it expects the awaited stream's response to be the next ready response, concurrent outstanding requests should use the open/flush/await functions instead; if another stream's response is ready first, this returns an `unexpected response stream` error.

## `http2-server-next-request-io`

```crips
(cane http2-server-next-request-io ((io (view Http2Io)) (h2 (edit Http2Connection))) -> (Outcome Http2Request Problem))
```

Server-only operation over `io`: verifies `h2` is a server, performs the server handshake if needed, then pumps inbound frames until a stream has completed its request (remote END_STREAM) and is listed in `ready-requests`. Pops that stream from the ready queue and returns an `Http2Request` built from its accumulated pseudo-headers, regular headers, and body. The stream remains available for a response. Returns `Err` if the connection is not a server or on handshake/read/protocol/EOF failure. Mutates `h2` and may send SETTINGS ACKs and other control frames while pumping.

## `http2-server-respond-io`

```crips
(cane http2-server-respond-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (stream-id Int) (status Int) (headers (view (List Header))) (body (view Text))) -> (Outcome () Problem))
```

Sends a response immediately for `stream-id` over `io`. Requires server mode, a known stream, and stream state other than idle, local half-closed, or closed. Builds headers containing `:status`, automatically adds `Content-Length` when the body is non-empty and no `content-length` header was provided, lowercases regular header names, and drops pseudo-headers from the caller's header list. Sends HEADERS (with END_STREAM when the body is empty) followed by DATA for the body; the DATA sender respects flow control and may pump inbound frames to receive window updates. Marks the local side ended. Returns `Err` if the role/stream/state is invalid or a write/read/flow-control operation fails.

## `http2-request-on`

```crips
(cane http2-request-on ((tls (edit Tls12Connection)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Delegates to `http2-request-io` using callbacks over the caller-owned TLS 1.2 connection, performing a full request/response exchange for `authority`, `method`, `path`, `headers` (a `List Header`), and `body`. Returns the `Response` or `Err`. Mutates `h2` and writes through `tls`; the caller owns and must close the TLS connection. Same single-request response-ordering caveat as `http2-request-io`.

## `http2-client-request`

```crips
(cane http2-client-request ((tls (edit Tls12Connection)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Alias for `http2-request-on`; performs the same client request over the supplied TLS 1.2 connection and returns `Outcome Response Problem`. Caller owns the connection.

## `http2-server-next-request`

```crips
(cane http2-server-next-request ((tls (edit Tls12Connection)) (h2 (edit Http2Connection))) -> (Outcome Http2Request Problem))
```

Delegates to `http2-server-next-request-io` over the caller-owned TLS 1.2 connection. Performs the server handshake if needed and returns the next completed `Http2Request` or `Err`. Mutates `h2`; does not close `tls`.

## `http2-server-respond`

```crips
(cane http2-server-respond ((tls (edit Tls12Connection)) (h2 (edit Http2Connection)) (stream-id Int) (status Int) (headers (view (List Header))) (body (view Text))) -> (Outcome () Problem))
```

Delegates to `http2-server-respond-io` over the caller-owned TLS 1.2 connection, sending the response headers and body immediately for the given stream. Returns `Outcome () Problem`; does not close `tls`.

## `http2-pump-frame-13`

```crips
(cane http2-pump-frame-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection))) -> (Outcome Bool Problem))
```

TLS 1.3 equivalent of `http2-pump-frame`: delegates to `http2-pump-frame-io` with callbacks over the caller-owned TLS 1.3 connection, processes at most one frame, mutates `tls` and `h2`, and returns `Ok true` or `Err`. Does not close `tls`.

## `http2-send-frame-13`

```crips
(cane http2-send-frame-13 ((tls (edit Tls13Connection)) (frame (view Http2Frame))) -> (Outcome () Problem))
```

TLS 1.3 equivalent of `http2-send-frame`: writes one encoded frame through the caller-owned TLS 1.3 connection and returns the write `Outcome`. Does not close `tls` or mutate connection state.

## `http2-client-handshake-13`

```crips
(cane http2-client-handshake-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection))) -> (Outcome () Problem))
```

TLS 1.3 adapter for `http2-client-handshake-io` over the caller-owned TLS 1.3 connection. Sends the client preface and SETTINGS once and returns `Outcome () Problem`; does not close `tls`.

## `http2-server-handshake-13`

```crips
(cane http2-server-handshake-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection))) -> (Outcome () Problem))
```

TLS 1.3 adapter for `http2-server-handshake-io` over the caller-owned TLS 1.3 connection. Accepts prior-knowledge HTTP/2 or HTTP/1.1 h2c upgrade, sends server SETTINGS on success, and returns `Outcome () Problem`; does not close `tls`.

## `http2-request-on-13`

```crips
(cane http2-request-on-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

TLS 1.3 equivalent of `http2-request-on`: delegates to `http2-request-io` using callbacks over the caller-owned TLS 1.3 connection. Returns the `Response` or `Err`, mutates `h2`, and leaves `tls` open. Same single-request response-ordering caveat as `http2-request-io`.

## `http2-client-request-13`

```crips
(cane http2-client-request-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Alias for `http2-request-on-13`; performs a full client request over the supplied TLS 1.3 connection and returns `Outcome Response Problem`. Caller owns the connection.

## `http2-server-next-request-13`

```crips
(cane http2-server-next-request-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection))) -> (Outcome Http2Request Problem))
```

TLS 1.3 adapter for `http2-server-next-request-io` over the caller-owned TLS 1.3 connection. Performs the server handshake if needed and returns the next completed `Http2Request` or `Err`; does not close `tls`.

## `http2-server-respond-13`

```crips
(cane http2-server-respond-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection)) (stream-id Int) (status Int) (headers (view (List Header))) (body (view Text))) -> (Outcome () Problem))
```

TLS 1.3 adapter for `http2-server-respond-io` over the caller-owned TLS 1.3 connection. Sends response headers and body immediately for the stream and returns `Outcome () Problem`; does not close `tls`.

## `https2-request`

```crips
(cane https2-request ((host (view Text)) (port Int) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

One-shot HTTP/2 over TLS 1.2 client request. Opens a TCP connection to `host:port`, negotiates TLS 1.2 with ALPN `h2`, verifies the negotiated ALPN is `h2` (otherwise closes TLS and returns `Err`), creates a fresh `http2-client-new`, performs the request via `http2-request-on` with `host` as authority, and closes TLS before returning. `headers` is a `List Header`; `body` is text. Returns the parsed `Response` or `Err` on TLS/ALPN/handshake/protocol failure. No redirects are followed and the connection is not reusable.

## `https2-get`

```crips
(cane https2-get ((host (view Text)) (port Int) (path (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `https2-request` that sends `GET` to `path` with no extra headers and an empty body.

## `https2-post`

```crips
(cane https2-post ((host (view Text)) (port Int) (path (view Text)) (body (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `https2-request` that sends `POST` to `path` with no extra headers and the supplied body.

## `https2-request-13`

```crips
(cane https2-request-13 ((host (view Text)) (port Int) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

TLS 1.3 equivalent of `https2-request`: opens TCP, negotiates TLS 1.3 with ALPN `h2`, requires negotiated ALPN `h2` (otherwise closes TLS and returns `Err`), runs one request on a fresh HTTP/2 client connection with `host` as authority, and closes TLS before returning the `Response` or `Err`.

## `https2-get-13`

```crips
(cane https2-get-13 ((host (view Text)) (port Int) (path (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `https2-request-13` that sends `GET` to `path` with no extra headers and an empty body.

## `https2-post-13`

```crips
(cane https2-post-13 ((host (view Text)) (port Int) (path (view Text)) (body (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `https2-request-13` that sends `POST` to `path` with no extra headers and the supplied body.

## `http2-set-scheme!`

```crips
(cane http2-set-scheme! ((h2 (edit Http2Connection)) (scheme (view Text))) -> ())
```

Locks the connection mutex and replaces `h2.scheme` with a cloned copy of `scheme`. This value is used for the `:scheme` pseudo-header of future client requests and pushes. No validation or I/O is performed and the return value is unit.

## `http2-set-local-max-concurrent!`

```crips
(cane http2-set-local-max-concurrent! ((h2 (edit Http2Connection)) (limit Int)) -> ())
```

Locks the connection mutex and sets `local-max-concurrent` to `limit`. The value is advertised in subsequent handshake SETTINGS (when non-negative) and used to enforce local concurrent stream limits on inbound streams; a negative value means unlimited. The call itself does not emit a SETTINGS frame.

## `http2-set-local-max-header-list-size!`

```crips
(cane http2-set-local-max-header-list-size! ((h2 (edit Http2Connection)) (limit Int)) -> ())
```

Locks the connection mutex and sets `local-max-header-list-size` to `limit`. A non-negative value is advertised in subsequent handshake SETTINGS and causes inbound header blocks or push promises exceeding the calculated header list size to be rejected with RST `ENHANCE_YOUR_CALM` (code 11); a negative value disables the check. No SETTINGS frame is sent by the setter itself.

## `http2-set-local-initial-window!`

```crips
(cane http2-set-local-initial-window! ((h2 (edit Http2Connection)) (window Int)) -> ())
```

Locks the connection mutex. If `window` is greater than zero, sets both `local-initial-window` and the connection receive window `recv-window` to `window`; values of zero or less are ignored. The value is used in future handshake SETTINGS and for newly created streams' receive windows. Existing per-stream receive windows are not adjusted and no SETTINGS frame is emitted by this call.

## `http2-set-send-padding!`

```crips
(cane http2-set-send-padding! ((h2 (edit Http2Connection)) (bytes Int)) -> ())
```

Locks the connection mutex and sets the DATA padding byte count to `bytes`; negative values are stored as `0`. When enabled, outbound DATA frames carry that many zero padding bytes plus a pad-length byte, and the scheduler accounts for the overhead. Direct data-sending paths return `Err` if padding overhead is at least the peer max frame size, while the scheduler will not consider a stream schedulable when no room remains. No frame is sent by this call.

## `http2-set-header-padding!`

```crips
(cane http2-set-header-padding! ((h2 (edit Http2Connection)) (bytes Int)) -> ())
```

Locks the connection mutex and sets the HEADERS/PUSH_PROMISE padding byte count to `bytes`; negative values are stored as `0`. Padding is applied to the initial padded frame and overhead reduces its capacity; too much padding causes header or push-promise sending to return `Err`. No frame is sent by this call.

## `http2-enable-push!`

```crips
(cane http2-enable-push! ((h2 (edit Http2Connection))) -> ())
```

Locks the connection mutex and sets `local-enable-push` to `true`. For a client this advertises a non-zero `ENABLE_PUSH` setting on the next handshake and allows accepting incoming PUSH_PROMISE frames. No SETTINGS frame is sent by this call; set it before the handshake for it to be advertised. Returns unit.

## `http2-set-enable-push!`

```crips
(cane http2-set-enable-push! ((h2 (edit Http2Connection)) (enabled Bool)) -> ())
```

Locks the connection mutex and sets `local-enable-push` to `enabled`. For a client this controls whether `ENABLE_PUSH` is advertised on the next handshake and whether an incoming PUSH_PROMISE is accepted. It does not send a SETTINGS frame immediately and does not inspect the peer's push setting. Returns unit.

## `http2-set-priority!`

```crips
(cane http2-set-priority! ((h2 (edit Http2Connection)) (sid Int) (dep Int) (weight Int) (exclusive Bool)) -> ())
```

Locks the connection mutex and updates only the local scheduling priority tree for `sid`, dependency `dep`, `weight`, and `exclusive`. The underlying update requires `sid > 0`, `dep >= 0`, `sid != dep`, and `weight` in `1..256`; invalid combinations are silently ignored. Referenced stream ids may be added as idle nodes so the priority tree remains valid, and dependency cycles are repaired by reparenting. No PRIORITY frame is sent and no error is returned.

## `http2-client-priority-io`

```crips
(cane http2-client-priority-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (sid Int) (dep Int) (weight Int) (exclusive Bool)) -> (Outcome () Problem))
```

Locks the connection mutex, validates `sid > 0`, `dep >= 0`, `weight` in `1..256`, and `sid != dep`, updates the local priority tree, and sends a PRIORITY frame (type 2) on `sid` carrying the dependency with an exclusive high bit if set and weight minus one. Returns `Err` for validation failure or write failure; on write failure the local priority update has already been applied. Writes synchronously through `io`.

## `http2-client-priority-on`

```crips
(cane http2-client-priority-on ((tls (edit Tls12Connection)) (h2 (edit Http2Connection)) (sid Int) (dep Int) (weight Int) (exclusive Bool)) -> (Outcome () Problem))
```

TLS 1.2 adapter for `http2-client-priority-io` over the caller-owned TLS 1.2 connection. Validates and sends a PRIORITY frame, mutating `h2`; does not close `tls`.

## `http2-client-priority-on-13`

```crips
(cane http2-client-priority-on-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection)) (sid Int) (dep Int) (weight Int) (exclusive Bool)) -> (Outcome () Problem))
```

TLS 1.3 adapter for `http2-client-priority-io` over the caller-owned TLS 1.3 connection. Validates and sends a PRIORITY frame, mutating `h2`; does not close `tls`.

## `http2-client-open-io`

```crips
(cane http2-client-open-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Int Problem))
```

Locks the connection mutex and opens a new client stream without waiting for its response. Requires client mode and a connection that is neither closed nor shutting down. Performs the client handshake if needed, checks the peer concurrent-stream limit, builds request headers (`:method`, `:scheme` from `h2.scheme`, `:path`, `:authority`, plus lowercased non-pseudo regular headers), checks the peer header list limit and configured header padding, allocates the next odd stream id (up to `2147483645`), adds the stream, and sends its HEADERS frame with END_STREAM if the body is empty. If the body is non-empty, it is copied into `stream-pending-data` with `stream-pending-end` set and is not sent until `http2-client-flush-io` is called. Returns `Ok` with the stream id or `Err` on validation/handshake/send failure. Validation failures do not allocate a stream; write failures after allocation can leave partial state.

## `http2-client-flush-io`

```crips
(cane http2-client-flush-io ((io (view Http2Io)) (h2 (edit Http2Connection))) -> (Outcome Int Problem))
```

Locks the connection mutex and runs the outbound DATA scheduler for client streams, writing queued request body bytes through `io`. Eligible streams are those in open or remote-half-closed state with pending data, sufficient connection and stream send windows, and positive usable frame capacity; a stream whose ancestor is currently schedulable is deferred so parents drain first, and selection uses weighted credits. Frames carry at most 4096 data bytes per chunk (less when padding or windows reduce capacity), honor configured padding, and set END_STREAM on the final frame when pending-end is marked. Returns `Ok` with the number of frames written, `Ok 0` when nothing is currently sendable, or `Err` on write failure. It does not read incoming frames; to progress when windows are exhausted, pump frames and flush again.

## `http2-client-await-io`

```crips
(cane http2-client-await-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (stream-id Int)) -> (Outcome Response Problem))
```

Waits for and returns the response for `stream-id` on a client connection. It locks the connection mutex, returns an error if not a client or if the stream is unknown/missing or closed without a ready response, and otherwise cycles: if the stream is in `ready-responses`, removes it and returns a `Response` built from its status, regular headers, and accumulated body (reason text mapped for common statuses, `chunked` false, `keep-alive` true); if not ready, it flushes queued client data and pumps frames (using the condition variable/watch mechanism to wake when the stream becomes ready) until ready or an error occurs. Returns `Err` on protocol/IO failure, unknown stream, or closed stream. The returned response is removed from the ready queue; the connection and TLS remain caller-owned.

## `http2-client-ready?`

```crips
(cane http2-client-ready? ((h2 (view Http2Connection)) (stream-id Int)) -> Bool)
```

Returns `true` if `stream-id` is currently in the connection's `ready-responses` queue, otherwise `false`. This is a plain read-only check without locking or I/O; concurrent callers must provide their own synchronization if another thread may mutate the connection.

## `http2-client-open-on`

```crips
(cane http2-client-open-on ((tls (edit Tls12Connection)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Int Problem))
```

TLS 1.2 adapter for `http2-client-open-io` over the caller-owned TLS 1.2 connection. Opens and sends request headers, queues any body for flushing, and returns the new stream id or `Err`; does not close `tls`.

## `http2-client-flush-on`

```crips
(cane http2-client-flush-on ((tls (edit Tls12Connection)) (h2 (edit Http2Connection))) -> (Outcome Int Problem))
```

TLS 1.2 adapter for `http2-client-flush-io` over the caller-owned TLS 1.2 connection. Sends schedulable queued request DATA frames and returns the frame count or `Err`; does not close `tls`.

## `http2-client-await-on`

```crips
(cane http2-client-await-on ((tls (edit Tls12Connection)) (h2 (edit Http2Connection)) (stream-id Int)) -> (Outcome Response Problem))
```

TLS 1.2 adapter for `http2-client-await-io` over the caller-owned TLS 1.2 connection. Returns the stream's `Response` or `Err` and does not close `tls`.

## `http2-client-open-on-13`

```crips
(cane http2-client-open-on-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Int Problem))
```

TLS 1.3 adapter for `http2-client-open-io` over the caller-owned TLS 1.3 connection. Opens a stream and returns its id or `Err`; does not close `tls`.

## `http2-client-flush-on-13`

```crips
(cane http2-client-flush-on-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection))) -> (Outcome Int Problem))
```

TLS 1.3 adapter for `http2-client-flush-io` over the caller-owned TLS 1.3 connection. Sends schedulable queued request DATA frames and returns the frame count or `Err`; does not close `tls`.

## `http2-client-await-on-13`

```crips
(cane http2-client-await-on-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection)) (stream-id Int)) -> (Outcome Response Problem))
```

TLS 1.3 adapter for `http2-client-await-io` over the caller-owned TLS 1.3 connection. Returns the stream's `Response` or `Err` and does not close `tls`.

## `http2-client-take-push`

```crips
(cane http2-client-take-push ((h2 (edit Http2Connection))) -> (Maybe Http2Push))
```

Locks the connection mutex and removes the oldest queued `Http2Push` from `push-queue`, returning `Some` with it or `None` when the queue is empty. Mutates only the queue and performs no I/O.

## `http2-client-next-push-io`

```crips
(cane http2-client-next-push-io ((io (view Http2Io)) (h2 (edit Http2Connection))) -> (Outcome Http2Push Problem))
```

Locks the connection mutex, ensures the client handshake has been sent, and returns the next queued push if one exists; otherwise pumps frames synchronously until a PUSH_PROMISE is processed and queued. Returns `Ok` with an `Http2Push` or `Err` on handshake/read/protocol/EOF failure. The client must have local push enabled before receiving promises, otherwise the connection treats a PUSH_PROMISE as a protocol error. Holds the mutex during blocking I/O; awaiting the promised stream's response is a separate `http2-client-await-io` call.

## `http2-flow-pause!`

```crips
(cane http2-flow-pause! ((h2 (edit Http2Connection)) (stream-id Int)) -> ())
```

Locks the connection mutex and pauses receive-window replenishment for `stream-id`. A `stream-id` of `0` pauses the connection-level receive window; a nonzero id pauses the matching stream if it exists, and unknown ids are silently ignored. While paused, inbound DATA reduces receive windows but WINDOW_UPDATE frames are withheld and consumed byte counts accumulate in pending fields; data already delivered is still appended to the stream body. Performs no I/O.

## `http2-flow-resume-io`

```crips
(cane http2-flow-resume-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (stream-id Int)) -> (Outcome Int Problem))
```

Locks the connection mutex and resumes receive-window replenishment. For `stream-id` `0`, clears the connection pause flag and, if pending bytes accumulated, resets the pending count, adds it to the connection receive window, sends a connection WINDOW_UPDATE (stream 0), and returns `Ok` with the resumed byte count (`Ok 0` if none); write failure returns `Err` after state has been updated. For a nonzero id, an unknown stream returns `Err`; otherwise clears the stream pause flag, restores any pending bytes to the stream receive window, and if pending bytes are positive sends a stream WINDOW_UPDATE unless the stream is closed (state 4), returning `Ok` with the resumed count (`Ok 0` when none). No frame is sent when the resumed count is zero.

## `http2-flow-resume-on`

```crips
(cane http2-flow-resume-on ((tls (edit Tls12Connection)) (h2 (edit Http2Connection)) (stream-id Int)) -> (Outcome Int Problem))
```

TLS 1.2 adapter for `http2-flow-resume-io` over the caller-owned TLS 1.2 connection. Resumes flow control for the connection or stream and returns the resumed byte count or `Err`; does not close `tls`.

## `http2-flow-resume-on-13`

```crips
(cane http2-flow-resume-on-13 ((tls (edit Tls13Connection)) (h2 (edit Http2Connection)) (stream-id Int)) -> (Outcome Int Problem))
```

TLS 1.3 adapter for `http2-flow-resume-io` over the caller-owned TLS 1.3 connection. Resumes flow control and returns the resumed byte count or `Err`; does not close `tls`.

## `http2-server-push-promise-io`

> **No declaration found in `lib/Https.crips`.** This name is listed in the export list but has no definition in the module, so it is not callable.

This name is listed in the module export list, but there is no declaration for it in `lib/Https.crips`, so it is not callable in the current release. The private helper `h2-send-push-promise-io` implements push-promise sending internally and is used by `http2-server-push-io`; use `http2-server-push-io` for the public push operation.

## `http2-server-push-io`

```crips
(cane http2-server-push-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (parent-sid Int) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (status Int) (resp-headers (view (List Header))) (body (view Text))) -> (Outcome Int Problem))
```

Locks the connection mutex, sends a push promise with `http2-server-push-promise-io`, then immediately sends the pushed response (status, response headers, body) on the promised stream with `http2-server-respond-io`. Returns `Ok` with the promised stream id, or `Err` if the promise or response fails. Requires server mode, accepted push, a valid parent stream, and flow control availability for the body; a failure after the promise was sent leaves the promised stream partially established.

## `http2-server-queue-response-io`

```crips
(cane http2-server-queue-response-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (stream-id Int) (status Int) (headers (view (List Header))) (body (view Text))) -> (Outcome () Problem))
```

Locks the connection mutex and queues a server response for `stream-id`. Requires server mode, a known stream whose state is not idle, local half-closed, or closed. Builds response headers with `:status`, an automatic `Content-Length` when the body is non-empty and missing from the caller's headers, lowercased regular headers, and no pseudo-headers from the caller. Sends the HEADERS frame immediately with END_STREAM when the body is empty and returns `Ok ()`; when the body is non-empty it sends HEADERS without END_STREAM, stores a copy of the body bytes in the stream's pending data, marks pending END_STREAM, resets the stream's scheduler credits, and returns `Ok ()` without sending DATA. The body is transmitted later by `http2-server-flush-io` subject to flow control and priority. Returns `Err` on role/stream/state/header-send failure.

## `http2-server-flush-io`

```crips
(cane http2-server-flush-io ((io (view Http2Io)) (h2 (edit Http2Connection))) -> (Outcome Int Problem))
```

Locks the connection mutex and runs the DATA scheduler for queued server response bodies, writing through `io`. Uses the same eligibility, dependency-aware weighted selection, 4096-byte chunk cap, padding, and flow-control accounting as `http2-client-flush-io`. Returns `Ok` with the number of frames written, `Ok 0` if nothing is currently sendable, or `Err` on write failure. Does not read incoming frames; pump frames and flush again when send windows are exhausted.

## `http2-tcp-io`

```crips
(cane http2-tcp-io ((stream TcpStream)) -> Http2Io)
```

Wraps a `TcpStream` as an `Http2Io` callback pair. The read callback calls `tcp-recv!` for the requested byte count and returns the received text as `Ok` (an empty result acts as EOF to the HTTP/2 pump). The write callback calls `tcp-send!` and returns `Ok ()` on success or `Err` with `tcp send failed` when it reports false. The wrapper performs no buffering, timeout, or locking and does not close the stream; the caller must keep it open for the lifetime of the I/O object.

## `h2c-client-new`

```crips
(cane h2c-client-new () -> Http2Connection)
```

Creates a fresh client `Http2Connection` with the same defaults as `http2-client-new` except `scheme` is set to `"http"`. No I/O or handshake is performed.

## `h2c-server-new`

```crips
(cane h2c-server-new () -> Http2Connection)
```

Creates a fresh server `Http2Connection` with the same defaults as `http2-server-new` except `scheme` is set to `"http"`. No I/O or handshake is performed.

## `h2c-request`

```crips
(cane h2c-request ((host (view Text)) (port Int) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

One-shot cleartext HTTP/2 prior-knowledge request. Opens a TCP connection to `host:port`, creates an `h2c-client-new`, delegates to `h2c-request-on` with `host` as authority, and closes the TCP stream before returning. `headers` is a `List Header`; `body` is text. Returns the parsed `Response` or `Err` from handshake/request/protocol/IO failure. Does not follow redirects and does not reuse the connection.

## `h2c-get`

```crips
(cane h2c-get ((host (view Text)) (port Int) (path (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `h2c-request` that sends `GET` to `path` with no extra headers and an empty body.

## `h2c-post`

```crips
(cane h2c-post ((host (view Text)) (port Int) (path (view Text)) (body (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `h2c-request` that sends `POST` to `path` with no extra headers and the supplied body.

## `h2c-request-on`

```crips
(cane h2c-request-on ((stream TcpStream) (h2 (edit Http2Connection)) (host (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Sets the connection scheme to `"http"` under the connection mutex, wraps the caller-owned TCP `stream` with `http2-tcp-io`, and delegates to `http2-request-io` for `host`, `method`, `path`, `headers`, and `body`. Performs the client prior-knowledge handshake if needed, sends the request, flushes its body, and awaits the response. Returns `Response` or `Err`; mutates `h2` and writes to `stream`, but does not close `stream`. Same single-request response-ordering caveat as `http2-request-io`.

## `h2c-server-next-request`

```crips
(cane h2c-server-next-request ((stream TcpStream) (h2 (edit Http2Connection))) -> (Outcome Http2Request Problem))
```

Sets the connection scheme to `"http"` under the connection mutex, wraps the caller-owned TCP `stream` with `http2-tcp-io`, and delegates to `http2-server-next-request-io`. Performs the server handshake if needed (accepting either the cleartext prior-knowledge preface or an HTTP/1.1 `Upgrade: h2c` request) and returns the next completed `Http2Request` or `Err`. Mutates `h2`; does not close `stream`.

## `h2c-server-respond`

```crips
(cane h2c-server-respond ((stream TcpStream) (h2 (edit Http2Connection)) (stream-id Int) (status Int) (headers (view (List Header))) (body (view Text))) -> (Outcome () Problem))
```

Wraps the caller-owned TCP `stream` with `http2-tcp-io` and delegates to `http2-server-respond-io` to send response headers and body immediately for `stream-id`, `status`, `headers`, and `body`. Returns `Outcome () Problem`; mutates `h2` and does not close `stream`.

## `h2c-upgrade-request`

```crips
(cane h2c-upgrade-request ((host (view Text)) (port Int) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

One-shot HTTP/1.1 `Upgrade: h2c` request over cleartext TCP. Opens a TCP connection to `host:port`, creates an `h2c-client-new`, delegates to `h2c-upgrade-request-on`, and closes the TCP stream before returning. Returns the HTTP/1.1 response if the upgrade is declined, or the HTTP/2 response on stream 1 if accepted, as `Outcome Response Problem`. No redirects are followed and the connection is closed.

## `h2c-upgrade-request-on`

```crips
(cane h2c-upgrade-request-on ((stream TcpStream) (h2 (edit Http2Connection)) (host (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Sets the connection scheme to `"http"`, wraps the caller-owned TCP `stream` with `http2-tcp-io`, and delegates to `h2c-upgrade-request-io`. Performs an HTTP/1.1 h2c upgrade or falls back to an ordinary HTTP/2 request if the connection already completed a preface. Returns `Response` or `Err`; mutates `h2`; does not close `stream`.

## `h2c-upgrade-request-io`

```crips
(cane h2c-upgrade-request-io ((io (view Http2Io)) (h2 (edit Http2Connection)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Performs HTTP/1.1 `Upgrade: h2c` over `io` or an ordinary HTTP/2 request if `preface-sent` is already true (in which case it delegates to `http2-request-io`). Otherwise requires client mode, an open connection, and no GOAWAY; builds an HTTP/1.1 request with `Host: authority`, `Connection: Upgrade, HTTP2-Settings`, `Upgrade: h2c`, `HTTP2-Settings` containing base64url-encoded client SETTINGS, `Content-Length` from the body byte length, filtered custom headers, and the body; writes it and reads the HTTP/1.1 response. A non-101 response is returned as `Ok Response` without advancing HTTP/2 handshake state. On 101, it requires an `Upgrade` header token `h2c` (otherwise `Err`), sends the HTTP/2 client preface and SETTINGS, registers stream 1 as the upgraded request with its local side ended, sets `next-stream-id` to `3`, and awaits/returns the HTTP/2 response for stream 1. Returns `Err` on wrong role/closed/shutting-down state, malformed or missing upgrade response token, write/read errors, or handshake/await errors.

## `h2c-upgrade-get`

```crips
(cane h2c-upgrade-get ((host (view Text)) (port Int) (path (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `h2c-upgrade-request` that sends `GET` to `path` with no extra headers and an empty body.

## `h2c-upgrade-post`

```crips
(cane h2c-upgrade-post ((host (view Text)) (port Int) (path (view Text)) (body (view Text))) -> (Outcome Response Problem))
```

Convenience wrapper around `h2c-upgrade-request` that sends `POST` to `path` with no extra headers and the supplied body.

## `h2c-request-upgrade`

```crips
(cane h2c-request-upgrade ((host (view Text)) (port Int) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Alias for `h2c-upgrade-request`; performs a one-shot cleartext HTTP/1.1 h2c upgrade request and returns `Outcome Response Problem`.

## `h2c-request-upgrade-on`

```crips
(cane h2c-request-upgrade-on ((stream TcpStream) (h2 (edit Http2Connection)) (host (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Alias for `h2c-upgrade-request-on`; performs an h2c upgrade over the caller-owned TCP stream and returns `Outcome Response Problem` without closing the stream.

## `h2c-get-upgrade`

```crips
(cane h2c-get-upgrade ((host (view Text)) (port Int) (path (view Text))) -> (Outcome Response Problem))
```

Alias for `h2c-upgrade-get`; performs a one-shot cleartext h2c upgrade `GET` request and returns `Outcome Response Problem`.

## `h2c-post-upgrade`

```crips
(cane h2c-post-upgrade ((host (view Text)) (port Int) (path (view Text)) (body (view Text))) -> (Outcome Response Problem))
```

Alias for `h2c-upgrade-post`; performs a one-shot cleartext h2c upgrade `POST` request with the supplied body and returns `Outcome Response Problem`.

## `http2-set-h2c-upgrade-reject!`

```crips
(cane http2-set-h2c-upgrade-reject! ((h2 (edit Http2Connection)) (status Int) (body (view Text))) -> ())
```

Sets `h2c-reject-status` to `status` and `h2c-reject-body` to a cloned copy of `body`. If `status > 0`, a server processing an HTTP/1.1 h2c upgrade request in `http2-server-handshake-io` responds with that status, reason (mapped for known statuses), and body content and returns `Err`; a non-positive status disables rejection. This function does not lock the connection mutex and performs no validation or I/O.

## `h2c-reject-upgrade!`

```crips
(cane h2c-reject-upgrade! ((h2 (edit Http2Connection)) (status Int) (body (view Text))) -> ())
```

Alias for `http2-set-h2c-upgrade-reject!`; configures the HTTP status and body used to reject HTTP/1.1 h2c upgrade requests and returns unit. Same lack of mutex locking and validation.

## `Http2Shared`

```crips
(blueprint Http2Shared (io Http2Io) (h2 Http2Connection))
```

Bundle pairing an `Http2Io` transport (`io`) with an `Http2Connection` (`h2`) for use by the shared convenience functions. The blueprint itself has no methods; the exported `http2-shared-*` functions operate on the stored pair and require a mutable `shared` binding.

## `http2-shared-new`

```crips
(cane http2-shared-new ((io Http2Io) (h2 Http2Connection)) -> Http2Shared)
```

Constructs an `Http2Shared` storing the supplied `io` and `h2` values. No I/O, handshake, or validation is performed; subsequent shared operations operate on the connection stored in the shared value through the stored transport.

## `http2-shared-io`

```crips
(cane http2-shared-io ((io Http2Io) (h2 Http2Connection)) -> Http2Shared)
```

Constructs an `Http2Shared` from `io` then `h2`, in the same order and with the same behavior as `http2-shared-new`. No I/O is performed.

## `http2-shared-from`

```crips
(cane http2-shared-from ((h2 Http2Connection) (io Http2Io)) -> Http2Shared)
```

Constructs an `Http2Shared` with reversed argument order (`h2` then `io`), storing `io` and `h2` for shared operations. No I/O or validation is performed.

## `http2-shared-tcp`

```crips
(cane http2-shared-tcp ((stream TcpStream) (h2 Http2Connection)) -> Http2Shared)
```

Constructs an `Http2Shared` by wrapping the supplied `TcpStream` with `http2-tcp-io` and pairing it with `h2`. Does not close or read/write the stream at construction.

## `http2-shared-tcp-from`

```crips
(cane http2-shared-tcp-from ((h2 Http2Connection) (stream TcpStream)) -> Http2Shared)
```

Constructs an `Http2Shared` with reversed argument order (`h2` then `stream`), wrapping `stream` with `http2-tcp-io` and pairing it with `h2`. Does not close or perform I/O at construction.

## `http2-shared-ready?`

```crips
(cane http2-shared-ready? ((shared (edit Http2Shared)) (stream-id Int)) -> Bool)
```

Locks the stored connection's mutex, checks whether `stream-id` is in its `ready-responses` queue, and returns the boolean result after unlocking. It is a read-only query with respect to the connection and performs no I/O.

## `http2-shared-open`

```crips
(cane http2-shared-open ((shared (edit Http2Shared)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Int Problem))
```

Delegates to `http2-client-open-io` using the shared `io` and `h2`: performs handshake if needed, opens and sends request headers for a new client stream, queues any body, and returns the stream id or `Err`. Mutates the shared connection; does not flush queued body data.

## `http2-shared-flush`

```crips
(cane http2-shared-flush ((shared (edit Http2Shared))) -> (Outcome Int Problem))
```

Delegates to `http2-client-flush-io` using the shared `io` and `h2`: sends schedulable queued client DATA frames and returns the frame count or `Err`. Mutates the shared connection and writes through its transport.

## `http2-shared-await`

```crips
(cane http2-shared-await ((shared (edit Http2Shared)) (stream-id Int)) -> (Outcome Response Problem))
```

Delegates to `http2-client-await-io` using the shared `io` and `h2` to wait for and return the `Response` for `stream-id`, or `Err`. May flush queued client data and pump inbound frames while waiting; mutates the shared connection and transport.

## `http2-shared-request`

```crips
(cane http2-shared-request ((shared (edit Http2Shared)) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> (Outcome Response Problem))
```

Delegates to `http2-request-io` using the shared `io` and `h2`, performing open, flush, and await for a single client request and returning its `Response` or `Err`. Same single-request response-ordering caveat as `http2-request-io`; mutates the shared connection and transport.

## `http2-shared-take-push`

```crips
(cane http2-shared-take-push ((shared (edit Http2Shared))) -> (Maybe Http2Push))
```

Delegates to `http2-client-take-push` on the shared connection, returning and removing the oldest queued `Http2Push` as `Some` or returning `None`. Performs no I/O; locks the connection mutex internally.

## `http2-shared-priority`

```crips
(cane http2-shared-priority ((shared (edit Http2Shared)) (sid Int) (dep Int) (weight Int) (exclusive Bool)) -> (Outcome () Problem))
```

Delegates to `http2-client-priority-io` using the shared `io` and `h2`: validates the priority arguments, updates the local priority tree, sends a PRIORITY frame, and returns `Outcome () Problem`.

## `http2-shared-server-next-request`

```crips
(cane http2-shared-server-next-request ((shared (edit Http2Shared))) -> (Outcome Http2Request Problem))
```

Delegates to `http2-server-next-request-io` using the shared `io` and `h2`: performs server handshake if needed, pumps inbound frames, and returns the next completed `Http2Request` or `Err`. Mutates the shared connection and transport.

## `http2-shared-server-respond`

```crips
(cane http2-shared-server-respond ((shared (edit Http2Shared)) (stream-id Int) (status Int) (headers (view (List Header))) (body (view Text))) -> (Outcome () Problem))
```

Delegates to `http2-server-respond-io` using the shared `io` and `h2`, sending response headers and body immediately for `stream-id`, `status`, `headers`, and `body`. Returns `Outcome () Problem` and mutates shared state/transport.

## `http2-shared-server-queue-response`

```crips
(cane http2-shared-server-queue-response ((shared (edit Http2Shared)) (stream-id Int) (status Int) (headers (view (List Header))) (body (view Text))) -> (Outcome () Problem))
```

Delegates to `http2-server-queue-response-io` using the shared `io` and `h2`: sends response headers immediately and queues any non-empty body for later flushing, returning `Outcome () Problem`. Call `http2-shared-server-flush` to transmit queued data.

## `http2-shared-server-flush`

```crips
(cane http2-shared-server-flush ((shared (edit Http2Shared))) -> (Outcome Int Problem))
```

Delegates to `http2-server-flush-io` using the shared `io` and `h2`: sends schedulable queued server DATA frames and returns the frame count or `Err`. Mutates shared state and transport.

## `http2-shared-server-push`

```crips
(cane http2-shared-server-push ((shared (edit Http2Shared)) (parent-sid Int) (authority (view Text)) (method (view Text)) (path (view Text)) (headers (view (List Header))) (status Int) (resp-headers (view (List Header))) (body (view Text))) -> (Outcome Int Problem))
```

Delegates to `http2-server-push-io` using the shared `io` and `h2`: sends a push promise and immediate pushed response, returning the promised stream id or `Err`. Mutates shared state and transport.

## `http2-shared-flow-pause!`

```crips
(cane http2-shared-flow-pause! ((shared (edit Http2Shared)) (stream-id Int)) -> ())
```

Delegates to `http2-flow-pause!` on the shared connection, pausing receive-window replenishment for the connection (`stream-id` 0) or the matching stream. Performs no I/O.

## `http2-shared-flow-resume`

```crips
(cane http2-shared-flow-resume ((shared (edit Http2Shared)) (stream-id Int)) -> (Outcome Int Problem))
```

Delegates to `http2-flow-resume-io` using the shared `io` and `h2`, resuming flow control for the connection or `stream-id`, sending any needed WINDOW_UPDATE, and returning the resumed byte count or `Err`. Mutates shared state and transport.

## `http2-shared-handshake`

```crips
(cane http2-shared-handshake ((shared (edit Http2Shared))) -> (Outcome () Problem))
```

Selects `http2-client-handshake-io` when the stored connection has `is-client` true, otherwise `http2-server-handshake-io`, using the shared `io` and `h2`. Performs the handshake if not already done and returns `Outcome () Problem`; mutates shared state and writes through the transport.

## `http2-shared-pump-frame`

```crips
(cane http2-shared-pump-frame ((shared (edit Http2Shared))) -> (Outcome Bool Problem))
```

Delegates to `http2-pump-frame-io` using the shared `io` and `h2`, reading and dispatching one frame. Returns `Ok true` after a processed frame or `Err` on IO/protocol failure; mutates shared state and transport.

## `redirect-resolve`

```crips
(cane redirect-resolve ((base-scheme (view Text)) (base-host (view Text)) (base-port Int) (base-path (view Text)) (loc0 (view Text))) -> (Outcome HttpRedirectTarget Problem))
```

Resolves a redirect `Location` against base scheme/host/port/path and returns an `HttpRedirectTarget` or `Err`. Trims leading/trailing whitespace, strips any `#fragment`, and rejects an empty result with `redirect empty location`. Recognizes case-insensitive `https://` and `http://` absolute URLs, protocol-relative `//host/...` (inheriting the lowercased base scheme), and rejects any other `scheme://` as `redirect unsupported scheme`. Relative locations beginning with `?` replace only the query, those beginning with `/` are root-relative, and other relative paths are resolved against the base path's directory. Absolute authorities strip optional userinfo before the last `@`, default ports to 443 for `https` and 80 for `http`, accept bracketed IPv6 literals and `host:port`, and validate ports are `1..65535`; missing or malformed hosts/ports yield errors. The target scheme is lowercased, the host is preserved as text (IPv6 brackets removed), and the path is normalized by collapsing empty/`.` segments, resolving `..` with clamping at root, preserving a trailing slash on non-root paths and preserving the query string. No network I/O is performed.

## `redirect-path`

```crips
(cane redirect-path ((loc (view Text))) -> Text)
```

Resolves `loc` with `redirect-resolve` using base scheme `https`, host `localhost`, port `443`, and base path `/`, and returns the normalized target path on success. If resolution fails, it never returns an error: it returns a cloned copy of the original input if it starts with `/`, otherwise `"/"` concatenated with the original input (no trimming or normalization in the fallback).

## `redirect-target-resolve`

```crips
(cane redirect-target-resolve ((base-host (view Text)) (base-port Int) (base-path (view Text)) (loc (view Text))) -> (Outcome HttpRedirectTarget Problem))
```

Convenience wrapper around `redirect-resolve` that uses base scheme `https` with `base-host`, `base-port`, `base-path`, and `loc`. Returns the resolved `HttpRedirectTarget` or `Err`; relative redirects keep the supplied host and port.

## `HttpRedirectTarget`

```crips
(blueprint HttpRedirectTarget (scheme Text) (host Text) (port Int) (path Text))
```

Resolved redirect target produced by `redirect-resolve` and `redirect-target-resolve`. Fields: `scheme` is the lowercased scheme (`"http"` or `"https"`); `host` is the target host text with IPv6 brackets removed; `port` is the explicit or default valid port (`1..65535`); `path` is the normalized absolute request path, including any query string. Direct construction does not validate these fields.
