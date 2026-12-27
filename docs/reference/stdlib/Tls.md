# Tls

Source: [`lib/Tls.crips`](../../../lib/Tls.crips) · [Reference index](../README.md)

TLS support for Crips: a legacy PSK-only handshake (`tls-psk-*`, `tls-*`), a TLS 1.2 ECDHE/CBC implementation (`tls12-*`), and a TLS 1.3 implementation (`tls13-*`) supporting X25519/P-256/P-384, AES-128-GCM, AES-256-GCM, ChaCha20-Poly1305, RSA-PSS/ECDSA certificates, ALPN, PSK resumption and 0-RTT early data, KeyUpdate, mTLS, OCSP stapling, and CRL/OCSP policy hooks. Handshake and record functions are synchronous and perform blocking `TcpStream` I/O; they mutate the connection or config they receive where noted and have no internal locking, so one connection must not be used concurrently by multiple tasks. Handshake and record errors return `Err` with a `Problem` except where a boolean/false or unit result is noted below. Connection-owning helpers do not close the socket on failure; callers are responsible for closing the stream.

## Exports

`TlsConnection`, `TlsRecord`, `Tls12Connection`, `Tls13Connection`, `TlsCertPolicy`, `Tls13Session`, `Tls13ClientConfig`, `Tls13ServerConfig`, `Tls12ClientConfig`, `Tls12ServerConfig`, `Tls13TicketKeyRing`, `Tls13ReplayCache`, `tls-psk-client`, `tls-psk-server`, `tls-write`, `tls-read`, `tls-close`, `tls12-client`, `tls12-server`, `tls12-write`, `tls12-read`, `tls12-close`, `tls12-alpn`, `tls12-client-config`, `tls12-server-config`, `tls12-client-with`, `tls12-server-with`, `tls12-server-config-set-ocsp-staple!`, `tls12-server-fetch-ocsp-staple!`, `tls13-client`, `tls13-server`, `tls13-write`, `tls13-read`, `tls13-close`, `tls13-alpn`, `tls-cert-policy-default`, `tls-cert-policy-with-roots`, `tls13-client-config`, `tls13-server-config`, `tls13-client-with`, `tls13-server-with`, `tls13-client-resume`, `tls13-client-early`, `tls13-key-update`, `tls13-session`, `tls13-early-data-accepted`, `tls13-peer-cert`, `tls13-resumed`, `tls13-stapled-ocsp`, `tls13-ticket-key-generate`, `tls13-ticket-key-derive`, `tls13-ticket-key-ring-new`, `tls13-ticket-key-ring-rotate!`, `tls13-ticket-key-ring-keys`, `tls13-server-config-set-ticket-key!`, `tls13-server-config-rotate-ticket-key!`, `tls13-replay-cache-new`, `tls13-replay-cache-new-sized`, `tls13-replay-cache-accept?`, `tls13-replay-cache-clear!`, `tls13-replay-cache-count`, `tls13-server-config-set-ocsp-staple!`, `tls13-server-fetch-ocsp-staple!`, `tls-cert-policy-refresh-crls!`

## `TlsConnection`

```crips
(blueprint TlsConnection (stream TcpStream) (read-mac (List Int)) (write-mac (List Int)) (read-key (List Int)) (write-key (List Int)) (read-iv (List Int)) (write-iv (List Int)) (read-seq Int) (write-seq Int) (read-cipher Bool) (write-cipher Bool) (read-buf (List Int)))
```

Blueprint for the legacy PSK connection state returned by `tls-psk-client` and `tls-psk-server`. Fields: `stream` is the underlying `TcpStream`; `read-mac` and `write-mac` are 32-byte HMAC-SHA256 keys; `read-key` and `write-key` are 16-byte AES-128-CBC keys; `read-iv` and `write-iv` are 16-byte CBC IV states (each record updates the relevant IV to the last ciphertext block); `read-seq` and `write-seq` are per-record sequence counters used in MAC inputs; `read-cipher` and `write-cipher` record ChangeCipherSpec state for this simplified protocol; and `read-buf` holds leftover decrypted plaintext for `tls-read`. Handshake code initializes it; record functions mutate sequence numbers, IVs, and `read-buf`, so mutating operations require an editable connection.

## `TlsRecord`

```crips
(blueprint TlsRecord (rtype Int) (payload (List Int)))
```

Blueprint for one decoded or raw TLS record: `rtype` is the content-type byte (`20` change_cipher_spec, `21` alert, `22` handshake, `23` application_data) and `payload` is the raw record payload bytes. The module's record readers construct it; it has no methods and no ownership of the socket.

## `Tls12Connection`

```crips
(blueprint Tls12Connection (stream TcpStream) (read-mac (List Int)) (write-mac (List Int)) (read-key (List Int)) (write-key (List Int)) (read-iv (List Int)) (write-iv (List Int)) (read-seq Int) (write-seq Int) (read-cipher Bool) (write-cipher Bool) (read-buf (List Int)) (hs-buf (List Int)) (alpn Text))
```

Blueprint for a TLS 1.2 connection. Fields: `stream` is the socket; `read-mac`/`write-mac` are 32-byte HMAC-SHA256 keys; `read-key`/`write-key` are 16-byte AES-128 keys; `read-iv`/`write-iv` are 16-byte static IVs from the key block (`write-iv` is mixed with the key and sequence number to derive each explicit record IV; `read-iv` is not used when decrypting because the record carries its own IV); `read-seq`/`write-seq` are record counters; `read-cipher`/`write-cipher` are flags set after ChangeCipherSpec (`write-cipher` controls whether `tls12-close` sends `close_notify`); `read-buf` stores unconsumed decrypted application data; `hs-buf` is the handshake-message reassembly buffer; and `alpn` is the negotiated ALPN protocol, or `""` if none. Handshake and I/O functions mutate these fields.

## `Tls13Connection`

```crips
(blueprint Tls13Connection (stream TcpStream) (read-key (List Int)) (write-key (List Int)) (read-iv (List Int)) (write-iv (List Int)) (read-seq Int) (write-seq Int) (read-buf (List Int)) (alpn Text) (recv-closed Bool) (sent-closed Bool) (cipher Int) (hash-alg Int) (read-secret (List Int)) (write-secret (List Int)) (resumption-master (List Int)) (hs-buf (List Int)) (has-session Bool) (session Tls13Session) (early-accepted Bool) (resumed Bool) (peer-cert (List Int)) (pending-key-update Bool) (peer-stapled-ocsp (List (List Int))))
```

Blueprint for a TLS 1.3 connection. Fields: `stream` is the socket; `read-key`/`write-key` are current AEAD traffic keys; `read-iv`/`write-iv` are 12-byte IVs; `read-seq`/`write-seq` are record counters; `read-buf` stores leftover decrypted application data; `alpn` is the negotiated protocol (`""` if none); `recv-closed`/`sent-closed` track close-notify reception/sending; `cipher` is the negotiated cipher suite (`0x1301`, `0x1302`, or `0x1303`); `hash-alg` is an internal hash id (`2` for SHA-256, `3` for SHA-384); `read-secret`/`write-secret` are traffic secrets used for KeyUpdate; `resumption-master` is the resumption master secret used to derive PSK from NewSessionTicket; `hs-buf` reassembles post-handshake messages; `has-session`/`session` hold the latest received resumption ticket state for `tls13-session`; `early-accepted` records whether 0-RTT was accepted; `resumed` records whether PSK resumption was used; `peer-cert` stores a copy of the peer leaf certificate DER (empty when none); `pending-key-update` is present in the record layout but not read or written by the current implementation; and `peer-stapled-ocsp` holds peer-stapled OCSP DER responses (populated on clients from the server certificate message; server handshakes currently leave it empty). Mutating operations require an editable connection.

## `TlsCertPolicy`

```crips
(blueprint TlsCertPolicy (check-hostname Bool) (check-time Bool) (trust-roots (List (List Int))) (allow-untrusted-root Bool) (crls (List (List Int))) (ocsp-responses (List (List Int))) (check-revocation Bool) (require-revocation-status Bool) (auto-refresh-crl Bool) (crl-urls (List Text)) (auto-fetch-ocsp Bool) (ocsp-urls (List Text)) (require-ocsp-staple Bool) (revocation-cache X509RevocationCache) (crl-fetch (Cane (Text) -> (Outcome (List Int) Problem))) (ocsp-fetch (Cane (Text (view (List Int))) -> (Outcome (List Int) Problem))))
```

Blueprint for certificate, hostname, and revocation validation policy, converted into an `X509ValidateConfig` for validation and fetching. Fields: `check-hostname` enables certificate hostname checking against the configured host; `check-time` enables validity-period checking against the current time; `trust-roots` is a list of DER trust-anchor certificates; `allow-untrusted-root` permits chains not rooted in `trust-roots` (the default policy sets this to `true`, while `tls-cert-policy-with-roots` sets it to `false`); `crls` is a list of DER CRLs; `ocsp-responses` is a list of DER OCSP responses; `check-revocation` enables revocation checking; `require-revocation-status` fails validation when no valid revocation information covers a link; `auto-refresh-crl` enables fetching CRLs from `crl-urls` and leaf CRL URLs during validation; `crl-urls` is an extra Text list of CRL URLs; `auto-fetch-ocsp` enables fetching OCSP when no cached response exists; `ocsp-urls` is an extra Text list of OCSP responder URLs; `require-ocsp-staple` requires a valid stapled OCSP response; `revocation-cache` is the shared `X509RevocationCache` used by validation and fetch helpers; `crl-fetch` is a closure `(Text) -> (Outcome (List Int) Problem)` fetching a DER CRL from a URL (default `x509-http-get-bytes`); and `ocsp-fetch` is a closure `(Text (view (List Int))) -> (Outcome (List Int) Problem)` fetching a DER OCSP response for a URL and request bytes (default `x509-http-ocsp-post`). Validation/fetch operations may mutate the shared revocation cache and invoke the fetch closures (network I/O).

## `Tls13Session`

```crips
(blueprint Tls13Session (ticket (List Int)) (psk (List Int)) (cipher Int) (lifetime Int) (age-add Int) (obtained-ms Int) (max-early-data Int))
```

Blueprint for TLS 1.3 resumption state. Fields: `ticket` is the opaque ticket bytes from a NewSessionTicket; `psk` is the derived resumption PSK; `cipher` is the cipher suite associated with the ticket; `lifetime` is the ticket lifetime in seconds; `age-add` is the 32-bit ticket-age obfuscation value; `obtained-ms` is the local Unix millisecond timestamp when the client received the ticket (used to compute obfuscated ticket age); and `max-early-data` is the maximum 0-RTT bytes permitted by the ticket (`0` means no early data). Obtained on clients through `tls13-session`; passed to `tls13-client-resume` or `tls13-client-early`. Server-side resumption is stateless (encrypted tickets); no server-side session store is populated by the handshake.

## `Tls13ClientConfig`

```crips
(blueprint Tls13ClientConfig (host Text) (alpn (List Text)) (groups (List Int)) (ciphers (List Int)) (cert-policy TlsCertPolicy) (client-cert (List Int)) (client-chain (List (List Int))) (client-key-kind Int) (client-key (List Int)))
```

Blueprint for TLS 1.3 client configuration. Fields: `host` is the expected server hostname (must be non-empty for `tls13-client-with`; used for certificate hostname validation and not sent as an SNI extension by this implementation); `alpn` is the offered protocol list; `groups` is the ordered key-exchange group list (`29` X25519, `23` P-256, `24` P-384; unsupported entries are filtered and an empty result falls back to all three); `ciphers` is the ordered offered cipher list (`0x1301`, `0x1302`, `0x1303`; unsupported entries are filtered and an empty result falls back to all three); `cert-policy` is the validation policy; `client-cert` is the client leaf certificate DER for mTLS; `client-chain` is an optional full DER certificate chain (if non-empty it is sent instead of just `client-cert`, with the leaf first); `client-key-kind` selects the signing key type (`0` infer from the leaf, `1` RSA, `2` ECDSA); and `client-key` is the private key bytes in the representation expected by the TLS signing helpers. Configs are read as views during handshakes.

## `Tls13ServerConfig`

```crips
(blueprint Tls13ServerConfig (cert-der (List Int)) (cert-chain (List (List Int))) (key-kind Int) (priv (List Int)) (alpn (List Text)) (groups (List Int)) (cert-policy TlsCertPolicy) (request-client-cert Bool) (require-client-cert Bool) (ticket-key (List Int)) (ticket-lifetime Int) (max-early-data Int) (ticket-key-ring Tls13TicketKeyRing) (ticket-key-hook (Cane (Int) -> (List Int))) (replay-cache Tls13ReplayCache) (replay-cache-enabled Bool) (ocsp-staple (List Int)) (auto-staple-ocsp Bool))
```

Blueprint for TLS 1.3 server configuration. Fields: `cert-der` is the leaf certificate DER; `cert-chain` is an optional full DER chain used instead of `cert-der` when non-empty; `key-kind` is the leaf key type (`1` RSA, `2` ECDSA) and must match the certificate at handshake time; `priv` is the private key bytes; `alpn` is the server's ordered ALPN preference list; `groups` is the server's ordered supported-group list; `cert-policy` is the validation policy used for client certificates and OCSP fetch trust; `request-client-cert` asks the client for a certificate; `require-client-cert` rejects a missing client certificate; `ticket-key` is the 32-byte current ticket-encryption key; `ticket-lifetime` is the issued-ticket lifetime in seconds; `max-early-data` is the maximum accepted 0-RTT byte count (`0` disables early data); `ticket-key-ring` holds additional active/previous ticket keys; `ticket-key-hook` is a closure `(Int) -> (List Int)` called with the current time in seconds to supply a candidate 32-byte key (default returns empty); `replay-cache` is the 0-RTT replay cache; `replay-cache-enabled` controls whether 0-RTT acceptance consults it; `ocsp-staple` is the DER OCSP response to staple to the leaf certificate; and `auto-staple-ocsp` attempts to fetch a staple during the handshake when none is configured and `cert-chain` contains an issuer. Server handshakes read this config as a view, but shared policy caches and the replay cache may mutate during use.

## `Tls12ClientConfig`

```crips
(blueprint Tls12ClientConfig (host Text) (alpn (List Text)) (cert-policy TlsCertPolicy) (client-cert (List Int)) (client-chain (List (List Int))) (client-key-kind Int) (client-key (List Int)))
```

Blueprint for TLS 1.2 client configuration. Fields: `host` is the expected server hostname used for certificate validation (not sent as an SNI extension by this implementation); `alpn` is the offered protocol list; `cert-policy` is the validation policy; `client-cert` is the optional client leaf certificate DER for mTLS; `client-chain` is an optional full chain sent instead of `client-cert` when non-empty (leaf first); `client-key-kind` is `0` to infer from the leaf, `1` RSA, or `2` ECDSA; and `client-key` is the private key bytes. Handshakes take it as a view.

## `Tls12ServerConfig`

```crips
(blueprint Tls12ServerConfig (cert-der (List Int)) (cert-chain (List (List Int))) (key-kind Int) (priv (List Int)) (alpn (List Text)) (cert-policy TlsCertPolicy) (request-client-cert Bool) (require-client-cert Bool) (ocsp-staple (List Int)))
```

Blueprint for TLS 1.2 server configuration. Fields: `cert-der` is the leaf certificate DER; `cert-chain` is an optional full chain used instead of `[cert-der]` when non-empty; `key-kind` is the leaf key type (`1` RSA, `2` ECDSA) and is checked against the parsed leaf; `priv` is the private key bytes; `alpn` is the ordered server ALPN preference list; `cert-policy` is the validation policy used for client certificates and OCSP fetch trust; `request-client-cert` asks the client for a certificate; `require-client-cert` rejects a missing client certificate; and `ocsp-staple` is the DER OCSP response sent in a CertificateStatus message when non-empty and the client requested status. Server handshakes read it as a view; shared policy caches may mutate during validation.

## `Tls13TicketKeyRing`

```crips
(blueprint Tls13TicketKeyRing (active (List Int)) (previous (List (List Int))))
```

Blueprint holding ticket-decryption rotation state: `active` is the current key bytes and `previous` is a list of older key bytes. Ring operations copy keys, retain at most 8 previous keys through rotate/set helpers, and skip empty entries; ticket candidates are only used by the server when they are exactly 32 bytes. It does not itself generate keys or encrypt tickets; see `tls13-ticket-key-ring-new`, `tls13-ticket-key-ring-keys`, and `tls13-ticket-key-ring-rotate!`.

## `Tls13ReplayCache`

```crips
(blueprint Tls13ReplayCache (op (Cane (Int (view (List Int)) Int Int) -> Int)))
```

Blueprint wrapping the thread-safe 0-RTT replay cache implementation. Its single field `op` is a closure taking `(action Int, key bytes, now Int, ttl Int)` and returning an Int; `action` `0` checks/inserts a key, `1` clears the cache, and `2` reports the stored count. The closure captures mutable key/expiry lists and a mutex created by `tls13-replay-cache-new` or `tls13-replay-cache-new-sized`; treat it as opaque and use the cache functions rather than calling `op` directly.

## `tls-psk-client`

```crips
(cane tls-psk-client ((stream (view TcpStream)) (psk (view Text)) (identity (view Text))) -> (Outcome TlsConnection Problem))
```

Runs the legacy PSK client handshake on `stream` using `psk` and `identity`. Returns `Ok` with a new `TlsConnection` after verifying the server's encrypted Finished message, or `Err` on any protocol, cryptographic, EOF, or send failure. An empty PSK byte sequence returns `Err` with `empty psk`. The handshake is a simplified TLS-1.2-like exchange using AES-128-CBC and HMAC-SHA256 derived from the PSK; no certificates, hostname checks, or ALPN are performed, and `identity` is sent in client key exchange without being verified by the server. It is blocking, performs no timeouts, leaves the stream open on failure, and has no session/thread-safety support.

## `tls-psk-server`

```crips
(cane tls-psk-server ((stream (view TcpStream)) (psk (view Text))) -> (Outcome TlsConnection Problem))
```

Runs the legacy PSK server handshake on `stream` using `psk`. Returns `Ok` with a new `TlsConnection` after verifying the client's encrypted Finished message, or `Err` on protocol/read/send/crypto failure. Empty PSK bytes return `Err` with `empty psk`. It reads the ClientHello and ClientKeyExchange, derives the same AES-128-CBC/HMAC-SHA256 keys, and sends its ServerHello/ServerHelloDone and encrypted Finished; it does not validate the client's PSK identity, use certificates, check ALPN, or enforce timeouts. Blocking; leaves the stream open on failure; no thread safety.

## `tls-write`

```crips
(cane tls-write ((conn (edit TlsConnection)) (data (view Text))) -> (Outcome () Problem))
```

Encrypts and sends `data` as one legacy application-data record (type 23) on an editable `TlsConnection`. Empty `data` returns `Ok ()` without writing or mutating the connection. Non-empty data is converted with `text-to-bytes`, encrypted with AES-128-CBC plus HMAC-SHA256 padding/MAC, and `write-seq` and `write-iv` are advanced before the TCP send; if `tcp-send!` returns false it returns `Err` with `tls write failed` (state has already advanced). It sends a single record with no fragmentation or payload-length check and no internal locking; blocking on the socket.

## `tls-read`

```crips
(cane tls-read ((conn (edit TlsConnection)) (max-bytes Int)) -> (Outcome Text Problem))
```

Returns up to `max-bytes` (expected positive) of decrypted application data as Text, using `read-buf` first and otherwise reading/decrypting records. Decrypted records must have valid length, padding, and HMAC; successful authentication advances `read-seq` and updates `read-iv`. Excess plaintext from a record is kept in `read-buf`. Handshake records (type 22) are ignored and reading continues; alert records (type 21) return `Err` with `tls alert`; other record types return `unexpected tls record`; malformed/decryption/EOF/send-read failures return `Err`. Blocks until data or error, mutates the connection, is not thread-safe, and returns raw bytes converted via `text-from-bytes`.

## `tls-close`

```crips
(cane tls-close ((conn (edit TlsConnection))) -> Bool)
```

Calls `tcp-close!` on the connection's stream and returns its boolean result. It does not send a `close_notify`/alert for this legacy connection, does not clear keys or flags, and does not prevent repeated calls from invoking `tcp-close!` again.

## `tls12-client`

```crips
(cane tls12-client ((stream (view TcpStream)) (host (view Text)) (alpn (view (List Text)))) -> (Outcome Tls12Connection Problem))
```

Convenience TLS 1.2 client: creates a default config with `tls12-client-config` from `host` and `alpn`, then runs the TLS 1.2 client handshake on `stream`. Returns `Ok Tls12Connection` after validating the server certificate chain against the default policy and verifying the server Finished, or `Err` on any parse, validation, protocol, crypto, or I/O failure. The default policy checks hostname and time but allows untrusted roots and performs no revocation checking. The connection uses ECDHE P-256, AES-128-CBC, HMAC-SHA256, and one of the offered CBC-SHA256 cipher suites for RSA or ECDSA certificates; it offers the supplied ALPN list but does not send SNI. Blocking; no timeouts; stream is not closed on failure; use `tls12-client-with` for custom scripts, mTLS, revocation, or trust roots.

## `tls12-server`

```crips
(cane tls12-server ((stream (view TcpStream)) (cert-der (view (List Int))) (key-kind Int) (priv (view (List Int))) (alpn-list (view (List Text)))) -> (Outcome Tls12Connection Problem))
```

Convenience TLS 1.2 server: builds a default config with `tls12-server-config` from `cert-der`, `key-kind`, `priv`, and `alpn-list`, then runs the server handshake. The leaf certificate must parse and its key type must match `key-kind` (`1` RSA or `2` ECDSA), otherwise it returns `Err`. It chooses a common cipher according to the key type (`0xc023` for ECDSA, `0xc027` for RSA), chooses the first server `alpn-list` entry also offered by the client (returning `Err` if the server list is non-empty and no protocol matches), validates any requested client certificate if configured via `with`, and returns `Ok Tls12Connection`. Errors from parsing, protocol mismatch, validation, crypto, or I/O return `Err`; uses ECDHE P-256, AES-128-CBC, and HMAC-SHA256. Blocking; leaves stream open on failure.

## `tls12-write`

```crips
(cane tls12-write ((conn (edit Tls12Connection)) (data (view Text))) -> (Outcome () Problem))
```

Encrypts and sends `data` as one TLS 1.2 application-data record (type 23) on an editable `Tls12Connection`. Empty `data` returns `Ok ()` without writing or mutation. Non-empty data is converted with `text-to-bytes`; each record prepends an explicit 16-byte IV derived as the first 16 bytes of `SHA-256(write-key || write-seq || write-iv)`, followed by AES-128-CBC ciphertext and HMAC-SHA256 with TLS padding. `write-seq` increments before the send; `tcp-send!` failure returns `Err` with `tls12 write failed`. No fragmentation or payload length check; no internal locking; blocking.

## `tls12-read`

```crips
(cane tls12-read ((conn (edit Tls12Connection)) (max-bytes Int)) -> (Outcome Text Problem))
```

Returns up to `max-bytes` (expected positive) of decrypted TLS 1.2 application data as Text, draining `read-buf` first and otherwise reading/decrypting records. Each encrypted record must have a 16-byte explicit IV, a 16-byte-multiple body, valid padding, and a valid HMAC; successful authentication increments `read-seq`. Handshake records (type 22) are ignored and reading continues; alert records (type 21) return `Err` with `tls12 alert`; other types return `unexpected tls12 record`; malformed/decryption/EOF failures return `Err`. Excess plaintext stays in `read-buf`. Blocks, mutates the connection, and is not thread-safe.

## `tls12-close`

```crips
(cane tls12-close ((conn (edit Tls12Connection))) -> Bool)
```

If `write-cipher` is true, attempts to send an encrypted `close_notify` alert record (type 21, payload `[1, 0]`), ignoring any send failure; then always calls `tcp-close!` on the stream and returns its boolean result. It does not wait for the peer's close-notify, does not clear state flags, and repeated calls will call `tcp-close!` again (and retry the alert while `write-cipher` remains true). Mutates write sequence state if the alert is attempted.

## `tls12-alpn`

```crips
(cane tls12-alpn ((conn (view Tls12Connection))) -> Text)
```

Returns the negotiated ALPN protocol Text stored in the connection, or `""` if none was negotiated. Takes a view and has no side effects or failure mode.

## `tls12-client-config`

```crips
(cane tls12-client-config ((host (view Text)) (alpn (view (List Text)))) -> Tls12ClientConfig)
```

Creates a `Tls12ClientConfig` by copying `host` and the `alpn` protocol list. The config starts with a new default cert policy (hostname/time checks enabled, untrusted roots allowed, revocation disabled), empty `client-cert` and `client-chain`, `client-key-kind` `0`, and empty `client-key`. It does not validate the host or protocols and cannot fail.

## `tls12-server-config`

```crips
(cane tls12-server-config ((cert-der (view (List Int))) (key-kind Int) (priv (view (List Int))) (alpn (view (List Text)))) -> Tls12ServerConfig)
```

Creates a `Tls12ServerConfig` by copying `cert-der`, `priv`, and the `alpn` list. It starts with an empty `cert-chain`, a new default cert policy, `request-client-cert` and `require-client-cert` false, and empty `ocsp-staple`. It does not parse or verify the certificate/key match at construction and cannot fail.

## `tls12-client-with`

```crips
(cane tls12-client-with ((stream (view TcpStream)) (config (view Tls12ClientConfig))) -> (Outcome Tls12Connection Problem))
```

Runs the TLS 1.2 client handshake on `stream` using the supplied `Tls12ClientConfig` (taken as a view). Behaves like `tls12-client` but uses the config's host, ALPN, cert policy, and optional mTLS fields (`client-chain` if non-empty, otherwise `client-cert`, plus `client-key` and `client-key-kind` with `0` meaning infer from the leaf). If the server requests a client certificate it chooses a compatible scheme from those offered, sends the certificate (possibly empty), and sends CertificateVerify when a certificate was sent. Returns `Ok Tls12Connection` or `Err` on handshake, certificate validation, protocol, crypto, or I/O failure. Blocking; does not mutate the config; does not send SNI; leaves stream open on failure.

## `tls12-server-with`

```crips
(cane tls12-server-with ((stream (view TcpStream)) (config (view Tls12ServerConfig))) -> (Outcome Tls12Connection Problem))
```

Runs the TLS 1.2 server handshake on `stream` using the supplied `Tls12ServerConfig` as a view. It validates that the parsed leaf certificate matches `key-kind`, uses `cert-chain` when non-empty (otherwise the leaf), selects cipher/ALPN as in `tls12-server`, honors client-certificate request/require flags, and sends `ocsp-staple` in CertificateStatus when non-empty and the client requested status. Returns `Ok Tls12Connection` after verifying the client Finished, or `Err` on config/certificate validation, protocol, crypto, or I/O failure. Shared policy caches may mutate during validation; blocking; leaves stream open on failure.

## `tls12-server-config-set-ocsp-staple!`

```crips
(cane tls12-server-config-set-ocsp-staple! ((config (edit Tls12ServerConfig)) (stapled (view (List Int)))) -> ())
```

Replaces `config.ocsp-staple` with a fresh copy of the supplied DER OCSP response byte list. Passing an empty list clears the staple. It does not parse, validate, or fetch the response and cannot fail; it mutates only the config field. The staple is sent only if non-empty and the client offers `status_request`.

## `tls12-server-fetch-ocsp-staple!`

```crips
(cane tls12-server-fetch-ocsp-staple! ((config (edit Tls12ServerConfig)) (issuer (view X509Cert)) (now Int)) -> (Outcome (List Int) Problem))
```

Fetches an OCSP response for the leaf in `config.cert-der` from `issuer` at time `now` (seconds), using the config's cert policy. It merges `policy.ocsp-urls` followed by the leaf certificate's OCSP URLs (deduplicated) and returns `Err` with `no ocsp responder url` if none exist; otherwise it calls `x509-ocsp-fetch-with!` with the policy's revocation cache, trust roots, time, and `ocsp-fetch` closure. On success it copies the DER response into `config.ocsp-staple` and returns another copy; on any leaf parse, network, OCSP parse/verification, or validation failure it returns `Err` and leaves the config unchanged. Blocking network side effects through the policy closure; may update the shared revocation cache.

## `tls13-client`

```crips
(cane tls13-client ((stream (view TcpStream)) (host (view Text)) (alpn (view (List Text)))) -> (Outcome Tls13Connection Problem))
```

Convenience TLS 1.3 client: creates a default config with `tls13-client-config` from `host` and `alpn` and runs the full TLS 1.3 handshake (no PSK resumption or early data). A host whose text length is zero returns `Err` with `tls13 empty host`. With defaults it offers X25519/P-256/P-384, all three TLS 1.3 cipher suites, ALPN, and validates the server chain with the default policy (hostname/time checks, untrusted roots allowed, revocation off); it supports HelloRetryRequest, RSA-PSS/ECDSA server certificates, and verifies the server Finished. Returns `Ok Tls13Connection`; all parse, validation, protocol, crypto, and I/O failures return `Err`. The host is not sent as SNI. Blocking; no session is available until a post-handshake NewSessionTicket is processed by `tls13-read`; stream is not closed on failure.

## `tls13-server`

```crips
(cane tls13-server ((stream (view TcpStream)) (cert-der (view (List Int))) (key-kind Int) (priv (view (List Int))) (alpn-list (view (List Text)))) -> (Outcome Tls13Connection Problem))
```

Convenience TLS 1.3 server: builds a default config with `tls13-server-config` from `cert-der`, `key-kind`, `priv`, and `alpn-list`, then runs the server handshake. The leaf certificate must parse and its key type must match `key-kind`, otherwise it returns `Err`. With defaults it uses a fresh random 32-byte ticket key, 3600-second ticket lifetime, no early data, a 4096-entry enabled replay cache, all supported groups/ciphers, no client-certificate request, no OCSP staple, and the default cert policy. The handshake supports HRR, ALPN, PSK tickets issued by that config's active key, and issues a NewSessionTicket after the handshake when a 32-byte ticket key is available. Returns `Ok Tls13Connection` or `Err` on parse, group/cipher/ALPN negotiation, certificate validation, replay, protocol, crypto, or I/O failure. Because each call creates a fresh config/ticket key, resumption across separate `tls13-server` calls is not available; use `tls13-server-with` with a persistent config. Blocking; does not mutate caller data; stream remains open on failure.

## `tls13-write`

```crips
(cane tls13-write ((conn (edit Tls13Connection)) (data (view Text))) -> (Outcome () Problem))
```

Encrypts and sends `data` as TLS 1.3 application data on an editable `Tls13Connection`. Empty data returns `Ok ()` without writing or mutation. Non-empty UTF-8 bytes are split into chunks of at most 16384 bytes; each chunk is sent as an encrypted record (outer type 23, inner type 23) and advances `write-seq` only after a successful TCP send. If a chunk send fails it returns `Err` with `tls13 write failed` and stops; earlier chunks may already have been delivered and their sequence increments persist. It does not check `sent-closed`, has no internal locking, and blocks on the socket.

## `tls13-read`

```crips
(cane tls13-read ((conn (edit Tls13Connection)) (max-bytes Int)) -> (Outcome Text Problem))
```

Returns up to `max-bytes` (expected positive) of decrypted TLS 1.3 application data as Text, draining `read-buf` first. If `recv-closed` is true it returns `Ok ""`. Otherwise it reads records and handles inner content types: application data returns the requested prefix and buffers the remainder; an alert with description `0` (`close_notify`) sets `recv-closed` and returns `Ok ""`, while any other alert returns `Err` with `tls13 alert`; post-handshake handshake messages are appended to `hs-buf` and completed NewSessionTicket messages update `has-session`/`session`, while completed KeyUpdate messages update read keys and, when a response is requested, send a KeyUpdate response (updating write keys) or return `Err` on failure; other content types return `Err`. Decryption, parse, EOF, and I/O failures return `Err`. Mutates connection buffers, sequence numbers, keys, and session state; blocks; not thread-safe.

## `tls13-close`

```crips
(cane tls13-close ((conn (edit Tls13Connection))) -> Bool)
```

If `sent-closed` is false, attempts to send an encrypted `close_notify` alert (inner type 21, payload `[1, 0]`); on success sets `sent-closed` true, and on failure ignores the error. It then always calls `tcp-close!` on the stream and returns its boolean result. It does not wait for the peer's close-notify and repeated calls call `tcp-close!` again (skipping the alert only after a successful send). Mutates connection flags/sequence state when the alert is sent.

## `tls13-alpn`

```crips
(cane tls13-alpn ((conn (view Tls13Connection))) -> Text)
```

Returns the negotiated ALPN protocol stored in the connection, or `""` if none was negotiated. Takes a view and has no side effects or failure mode.

## `tls-cert-policy-default`

```crips
(cane tls-cert-policy-default () -> TlsCertPolicy)
```

Returns a new `TlsCertPolicy` with hostname checking on, time checking on, empty `trust-roots`, `allow-untrusted-root` set to `true`, empty `crls` and `ocsp-responses`, revocation checking and required revocation status off, auto CRL refresh off with empty `crl-urls`, auto OCSP fetch off with empty `ocsp-urls`, required OCSP stapling off, a fresh 256-entry `X509RevocationCache`, and default fetch closures (`x509-http-get-bytes` for CRLs and `x509-http-ocsp-post` for OCSP). Thus the default checks hostname and time but accepts untrusted roots and does no revocation checks. Allocates a new cache and closures; cannot fail.

## `tls-cert-policy-with-roots`

```crips
(cane tls-cert-policy-with-roots ((roots (view (List (List Int))))) -> TlsCertPolicy)
```

Creates a new policy by copying `tls-cert-policy-default` and replacing `trust-roots` with deep copies of the supplied DER root certificates, then setting `allow-untrusted-root` to `false`. All other defaults remain (hostname/time checks enabled, revocation checks disabled, fresh cache/closures). The roots are not parsed or validated here; cannot fail.

## `tls13-client-config`

```crips
(cane tls13-client-config ((host (view Text)) (alpn (view (List Text)))) -> Tls13ClientConfig)
```

Creates a `Tls13ClientConfig` copying `host` and `alpn`, with default `groups` `[29, 23, 24]`, default `ciphers` `[0x1301, 0x1302, 0x1303]`, a new default cert policy, empty `client-cert` and `client-chain`, `client-key-kind` `0`, and empty `client-key`. It performs no validation and cannot fail.

## `tls13-server-config`

```crips
(cane tls13-server-config ((cert-der (view (List Int))) (key-kind Int) (priv (view (List Int))) (alpn (view (List Text)))) -> Tls13ServerConfig)
```

Creates a `Tls13ServerConfig` copying `cert-der`, `priv`, and `alpn`, with empty `cert-chain`, default `groups` `[29, 23, 24]`, a new default cert policy, client-certificate request/require false, a newly generated random 32-byte `ticket-key`, `ticket-lifetime` 3600, `max-early-data` 0, an empty ticket key ring, a ticket-key-hook closure returning an empty list, a new enabled 4096-entry replay cache, empty `ocsp-staple`, and `auto-staple-ocsp` false. It draws random bytes for the ticket key and does not verify the certificate/key match or parse the cert until handshake; cannot return an error.

## `tls13-client-with`

```crips
(cane tls13-client-with ((stream (view TcpStream)) (config (view Tls13ClientConfig))) -> (Outcome Tls13Connection Problem))
```

Runs a full TLS 1.3 client handshake (no PSK/early data) on `stream` using the supplied `Tls13ClientConfig` as a view. Uses config host validation, ALPN, filtered groups/ciphers (falling back to all supported ones if none remain), cert policy, and optional mTLS fields when the server sends CertificateRequest (chain/key-kind/key handling as in the config description). Supports HRR, all three cipher suites and three groups, RSA-PSS/ECDSA server certificates, and verifies the server Finished. Returns `Ok Tls13Connection` or `Err` on empty host, negotiation, parsing, certificate validation, protocol, crypto, or I/O failure. Shared policy caches may mutate; blocking; stream left open on failure.

## `tls13-server-with`

```crips
(cane tls13-server-with ((stream (view TcpStream)) (config (view Tls13ServerConfig))) -> (Outcome Tls13Connection Problem))
```

Runs a TLS 1.3 server handshake on `stream` using the supplied `Tls13ServerConfig` as a view. Selects a common group/cipher/ALPN (erroring when the server offers ALPN but none matches), supports HRR and PSK resumption using candidate keys from the ticket-key hook, `ticket-key`, and ticket key ring, optionally accepts 0-RTT if both ticket and config `max-early-data` allow it and the replay cache accepts the ticket PSK (when enabled; replay detection returns `Err`), requests/requires client certificates when configured, staples or auto-fetches OCSP, and sends a NewSessionTicket after the handshake if a 32-byte ticket key is available. Returns `Ok Tls13Connection` or `Err` on certificate/key mismatch, negotiation, validation, replay, parse, protocol, crypto, or I/O failure. May mutate the replay cache and policy revocation cache; blocking; stream left open on failure.

## `tls13-client-resume`

```crips
(cane tls13-client-resume ((stream (view TcpStream)) (config (view Tls13ClientConfig)) (session (view Tls13Session))) -> (Outcome Tls13Connection Problem))
```

Runs the TLS 1.3 client handshake offering PSK resumption from `session` (no early data), using `config` as a view. The session's ticket/PSK are offered with an obfuscated ticket age computed from elapsed time since `obtained-ms` plus `age-add`, and the session's cipher is placed first if supported. If the server accepts PSK, `tls13-resumed` is true and server certificate authentication is skipped; if it rejects PSK, the handshake falls back to a full handshake (`resumed` false). On HRR resumption can still proceed, with the second ClientHello recomputing the binder over the updated transcript. Returns `Ok Tls13Connection` or `Err` on invalid PSK selection/unexpected acceptance, negotiation, protocol, crypto, or I/O failure. Does not mutate `config` or `session`; blocking.

## `tls13-client-early`

```crips
(cane tls13-client-early ((stream (view TcpStream)) (config (view Tls13ClientConfig)) (session (view Tls13Session)) (early-data (view Text))) -> (Outcome Tls13Connection Problem))
```

Like `tls13-client-resume`, but also sends `early-data` as 0-RTT application data encrypted with the client early traffic secret derived from `session`'s PSK and cipher before the handshake completes. Requires `session.max-early-data > 0`, otherwise returns `Err` with `tls13 session does not allow early data` before sending the ClientHello. The client does not itself cap the total early byte count against the session limit; the server enforces `min(ticket max-early-data, config max-early-data)` and may reject early data (or an HRR discards it). `tls13-early-data-accepted` reports the outcome; rejected early data is not automatically retransmitted, so callers must resend it after the handshake if desired. Returns `Err` if the server accepts early data unexpectedly, exceeds limits, or any protocol/crypto/I/O failure occurs. Does not mutate `config` or `session`; blocking.

## `tls13-key-update`

```crips
(cane tls13-key-update ((conn (edit Tls13Connection)) (request Bool)) -> (Outcome () Problem))
```

Sends an encrypted TLS 1.3 KeyUpdate handshake message on an editable connection, with `request` selecting whether the peer is asked to update its sending keys (`true` sets request_update=1, `false` sets 0). Only after a successful send, it advances the local write traffic secret via HKDF-Expand-Label `"traffic upd"`, derives new write key/IV, and resets `write-seq` to `0`. On send failure it returns `Err` and leaves write state unchanged. It does not change read keys; a peer's KeyUpdate is processed by `tls13-read`, which updates read keys and replies automatically when requested. Blocks on send; mutates connection state; no internal locking.

## `tls13-session`

```crips
(cane tls13-session ((conn (view Tls13Connection))) -> (Outcome Tls13Session Problem))
```

Returns `Ok` with a copy of the latest stored `Tls13Session` when `has-session` is true, or `Err` with `no tls13 session ticket available` otherwise. On clients the session is populated/updated only when NewSessionTicket post-handshake messages are processed during `tls13-read`; server connections do not store a session in the handshake, so this normally returns `Err` on servers. Copies all fields including ticket and PSK; takes a view and has no side effects.

## `tls13-early-data-accepted`

```crips
(cane tls13-early-data-accepted ((conn (view Tls13Connection))) -> Bool)
```

Returns the connection's `early-accepted` boolean: `true` only when 0-RTT early data was accepted during the handshake (on either client or server side), and `false` for full or ordinary resumption handshakes and when early data was rejected or discarded by HRR. Pure view; no side effects or failure.

## `tls13-peer-cert`

```crips
(cane tls13-peer-cert ((conn (view Tls13Connection))) -> (List Int))
```

Returns a copy of the peer leaf certificate DER bytes, or an empty list when no peer certificate was authenticated (for example a PSK-resumed client handshake where certificate authentication is skipped, or a server connection with no client certificate). On clients it is set from the server certificate chain; on servers it is set from the client leaf when client authentication completes. Pure view; no side effects or failure.

## `tls13-resumed`

```crips
(cane tls13-resumed ((conn (view Tls13Connection))) -> Bool)
```

Returns `true` if the handshake used PSK resumption (the server accepted the client's offered PSK), and `false` for a full handshake or when PSK was offered but rejected. Pure view; no side effects or failure.

## `tls13-stapled-ocsp`

```crips
(cane tls13-stapled-ocsp ((conn (view Tls13Connection))) -> (List (List Int)))
```

Returns a list of copied DER OCSP responses stapled in the peer's TLS 1.3 Certificate message (CertificateEntry extension type 5), or an empty list when none were sent. On clients this is populated from the server's certificate message when certificate authentication occurs; the current server handshake path does not store client-stapled responses, so it returns an empty list on server connections. Pure view; no side effects or failure.

## `tls13-ticket-key-generate`

```crips
(cane tls13-ticket-key-generate () -> (List Int))
```

Returns 32 fresh bytes from the secure random source, intended for use as a TLS 1.3 ticket encryption key. Has the side effect of consuming randomness; cannot fail through an `Outcome` and does not validate anything.

## `tls13-ticket-key-derive`

```crips
(cane tls13-ticket-key-derive ((secret (view (List Int))) (label (view Text)) (epoch Int)) -> (List Int))
```

Deterministically derives a 32-byte ticket key from `secret`, `label`, and `epoch`. It performs HKDF-SHA256 extract with a 32-zero-byte salt and `secret` as input keying material (using 32 zero bytes as input when `secret` is empty), then `hkdf-expand-label` with label `"ticket key"` and context consisting of the UTF-8 bytes of `label` followed by the 4-byte big-endian `epoch`, requesting 32 bytes. Same inputs always produce the same key; pure, no side effects or failure.

## `tls13-ticket-key-ring-new`

```crips
(cane tls13-ticket-key-ring-new ((active (view (List Int)))) -> Tls13TicketKeyRing)
```

Creates a `Tls13TicketKeyRing` whose `active` field is a copy of the supplied bytes and whose `previous` list is empty. No key length validation or generation is performed; cannot fail.

## `tls13-ticket-key-ring-rotate!`

```crips
(cane tls13-ticket-key-ring-rotate! ((ring (edit Tls13TicketKeyRing)) (derive-from (view (List Int))) (label (view Text)) (epoch Int)) -> (List Int))
```

Computes a new ticket key: if `derive-from` is non-empty it calls `tls13-ticket-key-derive` with `label` and `epoch`, otherwise it generates 32 random bytes. It sets `active` to a copy of the new key and builds `previous` starting with a copy of the old active key (if non-empty) followed by old `previous` keys in order, skipping empty keys and keys equal to the new key, stopping at 8 previous entries. Mutates the ring and returns a copy of the new key; may consume randomness when `derive-from` is empty; cannot return an error.

## `tls13-ticket-key-ring-keys`

```crips
(cane tls13-ticket-key-ring-keys ((ring (view Tls13TicketKeyRing))) -> (List (List Int)))
```

Returns a list of copied non-empty keys from the ring: `active` first if non-empty, followed by each non-empty entry in `previous` in stored order. Empty keys are skipped; entries of non-32-byte length are still returned here even though server ticket selection ignores non-32-byte candidates. Takes a view and has no side effects or failure.

## `tls13-server-config-set-ticket-key!`

```crips
(cane tls13-server-config-set-ticket-key! ((config (edit Tls13ServerConfig)) (key (view (List Int)))) -> Bool)
```

Sets a caller-supplied ticket key on an editable server config. If `key` is not exactly 32 bytes it returns `false` and leaves the config unchanged. Otherwise it sets both `config.ticket-key` and `config.ticket-key-ring.active` to copies of `key`, and rebuilds `ring.previous` with the old `config.ticket-key` first when it was 32 bytes and different from `key`, followed by old `ring.previous` keys that are non-empty, differ from `key`, and are not already kept, up to 8 previous entries. Returns `true`; mutates config and ring; no other side effects.

## `tls13-server-config-rotate-ticket-key!`

```crips
(cane tls13-server-config-rotate-ticket-key! ((config (edit Tls13ServerConfig)) (derive-from (view (List Int))) (label (view Text)) (epoch Int)) -> (List Int))
```

Generates the next ticket key: derives it with `tls13-ticket-key-derive` using `derive-from`, `label`, and `epoch` when `derive-from` is non-empty, otherwise generates 32 random bytes. Updates `config.ticket-key` and `ring.active` to copies of the new key, and rebuilds `ring.previous` starting with the old `config.ticket-key` if non-empty followed by old ring previous keys, skipping empty, new-key-equal, and duplicate entries, capped at 8 previous entries. Mutates the config/ring and returns a copy of the new key; may consume randomness; cannot fail through an `Outcome`.

## `tls13-replay-cache-new`

```crips
(cane tls13-replay-cache-new () -> Tls13ReplayCache)
```

Creates a new thread-safe `Tls13ReplayCache` with the default capacity of 4096 entries, equivalent to `tls13-replay-cache-new-sized 4096`. Allocation only; no failure.

## `tls13-replay-cache-new-sized`

```crips
(cane tls13-replay-cache-new-sized ((limit Int)) -> Tls13ReplayCache)
```

Creates a new thread-safe `Tls13ReplayCache` whose capacity is `limit` when `limit > 0`, otherwise 4096. Operations are protected by an internal mutex; keys are stored as copied byte lists with expiry times, and when full the oldest inserted entries (front of the insertion list) are evicted before a new entry is added. Cannot fail through an `Outcome`.

## `tls13-replay-cache-accept?`

```crips
(cane tls13-replay-cache-accept? ((cache (view Tls13ReplayCache)) (key (view (List Int))) (now Int) (ttl Int)) -> Bool)
```

Atomically checks and inserts a 0-RTT ticket key in `cache` under its mutex. First removes entries whose expiry is less than or equal to `now`; if `key` is still present it returns `false` without changing the entry's expiry (replay). Otherwise it evicts oldest entries while at capacity, stores a copy of `key` with expiry `now + max(1, ttl)`, and returns `true`. `now` and `ttl` are arbitrary Int time units as long as callers are consistent. Thread-safe; mutates cache internal state; returns a Bool and has no error outcome.

## `tls13-replay-cache-clear!`

```crips
(cane tls13-replay-cache-clear! ((cache (view Tls13ReplayCache))) -> ())
```

Removes all stored keys and expiries from the replay cache under its mutex. Takes a view of the cache but mutates the state captured by its closure; returns unit and is thread-safe. No failure mode.

## `tls13-replay-cache-count`

```crips
(cane tls13-replay-cache-count ((cache (view Tls13ReplayCache))) -> Int)
```

Returns the current number of stored cache entries under the cache mutex. It does not prune expired entries, so entries whose expiry has passed remain counted until a subsequent `tls13-replay-cache-accept?` prunes them or the cache is cleared. Thread-safe; takes a view and does not otherwise mutate state; no failure mode.

## `tls13-server-config-set-ocsp-staple!`

```crips
(cane tls13-server-config-set-ocsp-staple! ((config (edit Tls13ServerConfig)) (stapled (view (List Int)))) -> ())
```

Replaces `config.ocsp-staple` with a fresh copy of the supplied DER OCSP response byte list; an empty list clears it. No parsing, validation, or fetching is performed, and it cannot fail. The bytes are encoded and stapled to the leaf certificate entry in TLS 1.3 Certificate messages during server handshakes.

## `tls13-server-fetch-ocsp-staple!`

```crips
(cane tls13-server-fetch-ocsp-staple! ((config (edit Tls13ServerConfig)) (issuer (view X509Cert)) (now Int)) -> (Outcome (List Int) Problem))
```

Fetches an OCSP response for the leaf in `config.cert-der` from `issuer` at time `now` (seconds), using the config's cert policy. It merges policy `ocsp-urls` followed by the leaf's OCSP URLs (deduplicated), returning `Err` with `no ocsp responder url` when none exist; otherwise it calls `x509-ocsp-fetch-with!` with the policy's revocation cache, trust roots, time, and `ocsp-fetch` closure. On success it copies the DER response into `config.ocsp-staple` and returns another copy; on parse, network, OCSP verification, or validation failure it returns `Err` and leaves the config unchanged. Blocking network side effects via the closure; may update the shared revocation cache.

## `tls-cert-policy-refresh-crls!`

```crips
(cane tls-cert-policy-refresh-crls! ((policy (edit TlsCertPolicy)) (leaf (view X509Cert)) (issuer (view X509Cert)) (now Int)) -> Int)
```

Refreshes CRLs for `leaf`/`issuer` at time `now` into the policy's shared revocation cache. It merges the policy's `crl-urls` followed by the leaf certificate's CRL URLs (deduplicated); if there are no URLs it returns `0`. For each URL not already fresh for that issuer in the cache, it calls the policy's `crl-fetch` closure, parses and verifies the CRL against `issuer` and `now`, and stores valid CRLs in the cache. Returns the number of URLs successfully refreshed/updated; fetch, parse, verification, or validity failures are ignored and simply not counted. The cache contents are mutated; policy fields themselves are not replaced; blocking network side effects through the fetch closure.
