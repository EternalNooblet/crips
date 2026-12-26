# Crips Status

## Verified on 64-bit Linux

- **Blood comparison gate:** verified against Blood 0.0.23 for `bench_loop`,
  `bench_calls`, `bench_alloc`, and `bench_startup`. All four gates pass on
  runtime, compile time, and executable size (including stripped binaries), and
  benchmark outputs match.
- **TLS/HTTPS:** TLS 1.3 is implemented with `TLS_AES_128_GCM_SHA256`,
  X25519 key exchange, and ECDSA P-256 / RSA-PSS SHA-256 authentication.
  X25519, RSA-PSS, HKDF, AES-128-GCM, and transcript hashing are in the Crips
  crypto libraries. CRL and OCSP parsing/verification are implemented in
  `lib/X509.crips`. HTTP/2 and HPACK are implemented in `lib/Https.crips` over
  TLS 1.2 and TLS 1.3. Verified against OpenSSL 4.1.1, `curl --http2`,
  `nghttp`, and `h2load`; existing TLS 1.2 behavior is preserved.
- **DNS:** pure-Crips recursive resolver in `lib/Dns.crips` with built-in IPv4
  root hints, referrals, bailiwick filtering, glue and no-glue NS resolution,
  CNAME chains, UDP with TCP fallback, TTL/negative caching, and loop/timeout
  limits. Async `dns-resolve*` APIs use Crips tasks with fast paths for
  `localhost` and IPv4 literals. Tested against local `unbound` fixtures.
- **Compression:** `lib/Compression.crips` has a wire-compatible Zstandard
  frame encoder/decoder (including Huffman/FSE entropy coding, sequence
  decoding, repeat offsets, and xxhash64 checksums). Interop with the system
  `zstd` CLI passes in both directions; existing deflate/gzip/rle APIs remain.
- **Verification:** `make test` (175 passed, 0 failed), `make fuzz` (OK),
  ASan/UBSan-instrumented compiler harness (175 passed, 0 failed with leak
  detection off), `make docs`, and `make benchmarks` with `.tools/bin` on
  `PATH`.

## Remaining gaps and limits

- **Windows 64-bit runtime:** full test suite, benchmarks, DLL export-calling,
  a real IOCP async backend, and the Windows Blood comparison gate are
  unverified. Windows DLLs are emitted structurally only.
- **TLS/HTTPS scope:** TLS 1.3 supports only AES-128-GCM/SHA-256, X25519, and
  ECDSA P-256 or RSA-PSS SHA-256. AES-256-GCM, ChaCha20-Poly1305, SHA-384,
  HelloRetryRequest, PSK/resumption, 0-RTT, key update, client certificates/mTLS,
  and OCSP/CRL integration into the TLS handshake are not implemented. TLS
  certificate chain handling uses the existing linear chain verification.
  HTTP/2 has a sequential client API, supports TLS only (no h2c), has no
  server push, and does not strictly enforce every SETTINGS limit.
- **DNS scope:** resolver queries use IPv4 nameserver transport only; AAAA
  records are parsed/resolved but not queried over IPv6 transport. No
  EDNS/DNSSEC validation. The default `dns-resolve` call uses a fresh cache per
  call; cross-call caching is available through `DnsCache`.
- **Compression scope:** Zstandard dictionaries are rejected; windows above
  128 MiB and 8-byte frame-content sizes above 2 GiB are rejected with explicit
  errors. The encoder emits single-segment frames and uses raw literals within
  compressed blocks when literal sets exceed its Huffman limits.

## Notes

- Windows work requires a real 64-bit Windows machine or CI runner. Do not
  claim Windows runtime, benchmark, DLL, IOCP, or Blood results without it.
- The Linux Blood gate requires the Blood compiler. The local toolchain is
  under `.tools/bin/` (not committed); prepend it to `PATH` before
  `make benchmarks`. `benchmarks/runner.crips` reports `UNVERIFIED` when no
  `blood` binary is on `PATH`.
- Keep the fixed constraints: no Rust anywhere; C only in `compiler/crips.c`;
  only 64-bit Linux and 64-bit Windows targets; generated programs must not
  depend on a C compiler or C runtime.
- Relevant code and tests:
  - Windows runtime/DLL/IOCP: `compiler/crips.c`, `compiler/windows_tests/`.
  - TLS/HTTPS: `lib/Tls.crips`, `lib/Https.crips`, `lib/X509.crips`,
    `lib/Crypto.crips`, `lib/Aes.crips`, `lib/Ecc.crips`, `lib/Rsa.crips`,
    `compiler/tests/tls12_demo.crips`, `compiler/tests/tls13_*_demo.crips`,
    `compiler/tests/x509_crl_ocsp_demo.crips`, `compiler/tests/hpack_demo.crips`,
    `compiler/tests/http2_*_demo.crips`, `compiler/openssl_tests/`.
  - DNS: `lib/Dns.crips`, `lib/Async.crips`, `compiler/tests/dns_demo.crips`.
  - Compression: `lib/Compression.crips`,
    `compiler/tests/compression_demo.crips`,
    `compiler/tests/zstd_interop_demo.crips`.
  - Blood comparison: `benchmarks/`, `benchmarks/blood/`, `package.blood`.
- Verification commands: `make test`, `make fuzz`, `make docs`,
  `make benchmarks`, and the ASan/UBSan-instrumented compiler harness.
