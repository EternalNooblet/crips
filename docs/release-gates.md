# Crips Release Gates

A Crips release is gated on the following checks. A gate that has not been run on
real hardware is marked unverified and must not be claimed as passing.

## Gate 0: Repository and platform constraints

- No Rust source, dependency, tool, generated output, or build step is present.
- The `crips` compiler is the only C component in the repository. Runtime,
  standard library, tools, tests, packages, and applications are written in Crips.
- Supported targets are 64-bit Linux and 64-bit Windows only. No 32-bit targets
  and no other operating systems are supported.
- Generated Linux programs are native x86-64 ELF executables produced directly by
  the compiler. They do not invoke a C compiler and do not depend on a C runtime.
- Windows 64-bit PE/COFF output is a required target (`--target windows`). Any
  Windows claim must be backed by a real Windows machine or CI runner; otherwise
  it is explicitly unverified.

## Gate 1: Retained conformance and rejection suite

- Every good program in `compiler/tests/*.crips` compiles and its stdout matches
  the corresponding `compiler/tests/expected/*.out` byte for byte.
- Every program in `compiler/tests/bad/` is rejected with a diagnostic containing
  `error:` and a non-zero exit status.
- All checks run with safety enabled. There is no small-program bypass and no
  flag that disables ownership, borrow, or view checking.
- `auto_join_demo` must leave `build/compiler-tests/auto_join_probe.txt` with the
  contents `ok` after the program exits, proving spawned work is joined.
- Retained native, conditional-compilation, and epoll async demos must match
  their expected outputs.
- Toolchain checks must prove `--emit-object` + `link` produces a working
  executable, `lib` + `--library` resolves a module from a `.cripslib` archive,
  and a library module compiled once with `--emit-object --module` can be
  archived with `ar` into a native `.a` and linked with a separately compiled
  application object.

Verified on 64-bit Linux with:

```
make test
```

## Gate 2: Examples, library code, tools, and applications

- Every example in `examples/*.crips` compiles and runs with exit status 0.
- Every library module in `lib/` compiles under `crips check`, including the
  native primitive wrappers for smart pointers, concurrency, async jobs, and
  allocators.
- Every tool in `tools/` and every application in `apps/` compiles under
  `crips check`.
- `make tools` and `make apps` produce working binaries on 64-bit Linux.
- Core tools and applications are exercised on Linux: formatter, doc generator,
  profiler, package manager with Linux and cross-target Windows builds, fuzz
  harness, SHA-256 utility, expression compiler/VM, concurrent job runner, HTTP
  storage service, and persistent task manager.
- Conditional compilation selects target-specific declarations (`cfg`) at
  compilation time; both Linux and `--target windows` selection paths are
  checked.
- Async TCP/UDP jobs register non-blocking sockets with epoll and exercise
  pending, try-await, await, cancel, and timeout completion paths.
- Shared-library checks emit `libsharedmath.so`, verify its `DYN (Shared object
  file)` type and `.rela.dyn` entries, then load/call exported functions through
  the Crips loader built-ins.
- TLS/HTTPS checks run a local TLS 1.2 PSK server/client handshake, exchange
  encrypted records, and parse an HTTPS-served HTTP response (`tls_demo`).
- Windows artifact checks emit `winmath.dll`, verify `file` reports a PE32+ DLL,
  and verify `objdump -p` finds the export directory and `WinMath.add-one`.
- `make fuzz` completes its deterministic mutation gate without crashes, hangs,
  or abnormal compiler exit statuses.

## Gate 3: Performance and size versus Blood on 64-bit Linux

- Runtime, startup time, compile time, and stripped executable size are measured
  for the same kernels on both Crips and Blood.
- Linux gate: Crips runtime and executable size must be smaller/faster than Blood,
  with compile time no worse, for every benchmark kernel.
- Blood comparison kernels are in `benchmarks/blood/`; the Crips kernels and
  measurement runner are in `benchmarks/`.
- The gate can only be marked passed when a real Blood compiler is available on
  the runner. If Blood is missing or fails to build, the runner reports
  `UNVERIFIED`, which is not a pass.

Verified on 64-bit Linux: pending a Blood compiler on the runner.

## Gate 4: Windows 64-bit

- Run the full conformance, rejection, example, library, tool, application, and
  benchmark suite on a real 64-bit Windows machine or CI runner.
- Cross-target compilation with `crips --target windows` / package manifests
  produces PE32+ executable and `.dll` output that can be inspected on Linux
  (`file`, `objdump -p` export/import tables), but no execution claim is made.
- Until then, Windows support is implemented as a required target but remains
  unverified. No Windows test, benchmark, or Blood comparison may be claimed.

## Gate 5: Debug information, object/library tooling, and fuzzing

- `crips --debug` emits ELF `.symtab`/`.strtab` symbol information (`nm` lists
  module-qualified function/primitive symbols and `_start`) and DWARF v4
  `.debug_abbrev`/`.debug_info`/`.debug_line` source line tables verified with
  `readelf --debug-dump=decodedline` and `addr2line`.
- `crips build --emit-object [--module Name]` emits ELF64 relocatable objects
  with relocations and local/global/undefined symbols; `crips ar` emits native
  static archives; `crips link` performs selective symbol-driven archive
  extraction, coalesces duplicate generic instantiation symbols, relocates and
  links objects/archives (including runtime resolution across objects) into a
  working executable. Cross-object generic instantiations are emitted in the
  consuming object.
- `crips lib` emits `.cripslib` module archives consumed via `--library`.
- `--emit-shared` emits Linux ELF64 `.so` shared objects with PIC code,
  `.rela.dyn` relative relocations, exported symbols, and Crips metadata;
  `library-load`/`library-symbol`/`library-call1` load and invoke exported
  functions. Windows DLL emission is structurally verified (`file`/`objdump -p`)
  but unexecuted. libc dynamic-loader/PLT interoperability, multi-argument
  dynamic call trampolines, weak-symbol archive ordering, and DWARF
  variable/type DIEs or object-file debug sections remain pending and are not
  claimed.
- Formatter, documentation generator, profiler, package manager with lockfile
  checks, fuzz harness, and the Crips test/benchmark harness are present and
  written in Crips.
- Linux verification of these tools is performed by `make test` and `make fuzz`;
  generated documentation can be refreshed with `make docs`.
- TLS 1.2 PSK + HTTPS-PSK helpers are locally verified; X.509/PKI validation,
  RSA/ECDSA/ECDHE public-key suites, standard web HTTPS/ALPN/OpenSSL
  interoperability, IOCP/non-synchronous file-DNS async, and fuller
  compression/storage backends remain pending and are not claimed.
