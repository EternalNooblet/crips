# Crips Remaining Work

## Remaining gaps

### Windows 64-bit runtime
- Full Windows test suite, benchmarks, DLL export-calling, IOCP async
  backend, and Windows Blood comparison gate are unverified. Windows CSPRNG
  and networking paths are structurally emitted only.

### TLS / HTTPS
- TLS 1.2 still uses the legacy `x509-verify-chain` path; it lacks policy
  trust-root chain validation and CRL/OCSP enforcement.
- TLS 1.3 0-RTT has no anti-replay cache; session tickets require a
  caller-supplied 32-byte ticket key; HelloRetryRequest combined with 0-RTT is
  unsupported.
- CRL/OCSP are caller-supplied hook data only; there is no network fetching,
  OCSP stapling, or automatic CRL refresh.
- X.509 ECDSA signature verification is P-256-only; OCSP embedded certificate
  chain building and CRL delta-CRL/IDP semantics are not implemented.
- HTTP/2 h2c supports prior knowledge only (no HTTP/1.1 Upgrade handshake);
  concurrent HTTP/2 handles are single-owner/cooperative and cannot be shared
  across threads; PRIORITY on idle streams is not retained; HTTP/1.1 over TLS
  1.3 follows redirects only on the same host and port.

### DNS
- DNSSEC supports only RSA/SHA-256 (algorithm 8) and ECDSA P-256/SHA-256
  (algorithm 13), DS digests SHA-1/SHA-256 only, and NSEC3 hash algorithm 1
  with a 2500-iteration cap and simplified proof handling.
- Persistent TTL cache is file-backed and best-effort with no inter-process
  lock.
- IPv6 literal parsing lacks `%zone` scope suffixes.

### Zstandard
- 8-byte frame content sizes above signed 64-bit maximum are rejected because
  Crips `Int` is signed 64-bit.
- Encoding with a formatted dictionary uses encoder-generated entropy tables
  instead of reusing the dictionary's entropy tables.
- The encoder falls back to raw literals when FSE-compressed Huffman weights
  exceed the 127-byte table-description limit.

### Compiler / tooling
- Hardened build mode adds bounds checks for list/text indexing, slicing, and
  list updates, but does not check arithmetic or every unsafe operation.
- `crips-fmt` can exhaust the 1 GB bump allocator when formatting the whole
  tree in one process; `fmt-check` invokes it per file.

## Notes needed to finish remaining gaps

- **Windows:** requires a real 64-bit Windows machine or CI runner; do not
  claim Windows runtime, benchmark, DLL, IOCP, or Blood results without it.
- **TLS 1.2 validation:** route TLS 1.2 verification through the same
  `x509-validate` chain/trust/CRL/OCSP policy path used by TLS 1.3.
- **TLS 1.3 0-RTT and tickets:** add a replay cache and key-management hook,
  and define HRR + 0-RTT behavior.
- **Revocation fetching:** add HTTP/CRL/OCSP update plumbing and stapling;
  test against local responder fixtures.
- **X.509 coverage:** extend ECDSA verification beyond P-256, add OCSP
  embedded-chain handling, and model delta-CRL/IDP rules.
- **HTTP/2:** add HTTP/1.1 Upgrade-based h2c, shared/concurrent handle
  synchronization, idle-stream priority retention, and broader redirect
  handling.
- **DNS:** add remaining DNSSEC algorithms/digests and NSEC3 proof cases,
  locking for the file cache, and `%zone` scope parsing.
- **Zstandard:** add large-size/unsigned FCS handling, reuse formatted
  dictionary entropy tables during encoding, and extend Huffman weight
  encoding beyond the 127-byte description limit.
- **Compiler/tooling:** extend hardened-mode arithmetic checks and reduce
  `crips-fmt` allocation/memory usage.
- Relevant code: `compiler/crips.c`, `benchmarks/`, `tools/fmt.crips`,
  `lib/Tls.crips`, `lib/Https.crips`, `lib/X509.crips`, `lib/Dns.crips`,
  `lib/Compression.crips`.
- Keep the fixed constraints: no Rust anywhere; C only in `compiler/crips.c`;
  only 64-bit Linux and 64-bit Windows targets; generated programs must not
  depend on a C compiler or C runtime.
