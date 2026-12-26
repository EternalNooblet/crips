# Crips Remaining Work

## Remaining gaps

### Windows 64-bit runtime
- Full Windows test suite, benchmarks, DLL export-calling, IOCP async
  backend, and Windows Blood comparison gate are unverified. Windows CSPRNG
  and networking paths are structurally emitted only.

## Notes needed to finish remaining gaps

- **Windows:** requires a real 64-bit Windows machine or CI runner; do not
  claim Windows runtime, benchmark, DLL, IOCP, or Blood results without it.
- Keep the fixed constraints: no Rust anywhere; C only in `compiler/crips.c`;
  only 64-bit Linux and 64-bit Windows targets; generated programs must not
  depend on a C compiler or C runtime.
