# Crips Remaining Work

## Remaining gaps

- **Windows 64-bit runtime:** full test suite, benchmarks, DLL export-calling,
  and a real IOCP async backend are unverified. Windows DLLs are emitted
  structurally only.
- **Blood comparison gates:** runtime, startup, compile time, and stripped
  executable size comparisons against Blood are unverified on both Linux and
  Windows.
- **TLS/HTTPS:** TLS 1.3, RSA-PSS, X25519, CRL/OCSP, and HTTP/2 are not
  implemented or claimed.
- **DNS:** resolution covers `localhost` and IPv4 literals only; there is no
  recursive resolver.
- **Compression:** the zstd-class codec is a Crips-native LZ77 frame codec, not
  wire-compatible with the Zstandard format.

## Notes needed to complete them

- Windows work requires a real 64-bit Windows machine or CI runner. Do not claim
  Windows runtime, benchmark, DLL, or Blood results without it.
- The Blood gate requires a real Blood compiler on the runner.
  `benchmarks/runner.crips` reports `UNVERIFIED` until then.
- Keep the fixed constraints: no Rust anywhere; C only in `compiler/crips.c`;
  only 64-bit Linux and 64-bit Windows targets; generated programs must not
  depend on a C compiler or C runtime.
- Relevant code and tests:
  - Windows runtime/DLL/IOCP: `compiler/crips.c`, `compiler/windows_tests/`.
  - TLS/HTTPS: `lib/Tls.crips`, `lib/Https.crips`, `lib/X509.crips`,
    `compiler/tests/tls12_demo.crips`, `compiler/openssl_tests/`.
  - DNS: `lib/Async.crips`, `compiler/crips.c`, `lib/Concurrency.crips`.
  - Compression: `lib/Compression.crips`, `compiler/tests/compression_demo.crips`.
  - Blood comparison: `benchmarks/`, `benchmarks/blood/`.
- Verification commands: `make test`, `make fuzz`, `make docs`,
  `make benchmarks`, and the ASan/UBSan-instrumented compiler harness.
