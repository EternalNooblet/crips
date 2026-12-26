# Crips Implementation Status

## Phase 1: Cleanup, tests, benchmarks, and gates

- Rust-only entries were removed from `.gitignore`.
- The retained tests are the behavioral specification. Their expected outputs and
  required rejections are exercised by the Crips-written harness in
  `tools/test.crips`.
- Release gate criteria and verification status are summarized under Release gates below.
- Benchmark kernels and a Crips-written measurement/comparison runner are in
  `benchmarks/`. Blood comparison kernels are in `benchmarks/blood/`. The Blood
  Linux gate is explicitly unverified until a Blood compiler is present on the
  runner; the Windows gate is unverified until a Windows runner exists.

Current Linux harness result:

```
passed=144 failed=0
all tests passed
```

This includes the retained good/rejection tests, examples, all library modules,
all tools, all applications, native runtime conformance, conditional
compilation, epoll async I/O, object emission/linking, module archive checks, and
per-module object plus native static archive (`.a`) linking.

## Phase 2: Compiler core in C

`compiler/crips.c` is the only C source file added. It is built directly by a
system C compiler (`cc`).

Implemented compiler stages:

- source locations and structured `file:line:col: error:` diagnostics;
- S-expression lexer and parser with strings, escapes, Unicode escapes, character
  literals, integers, floats, unsigned literals, and quasiquote syntax;
- module loading, `use` imports, selective imports, aliases, constant imports,
  `--lib` search directories, `--library` module archives, and normal allocation
  with `set`, `export`, `use`, `cane`, `blueprint`, `contract`, `implement`,
  `macro`, `const`, and `extern` declarations;
- top-level conditional compilation with `(cfg selector decl...)`; selectors
  include `linux`, `windows`, `unix`, `win32`, `not-linux`, `not-windows`,
  `always`, `never`, plus `(not ...)`, `(and ...)`, and `(or ...)` combinators;
  active branches are flattened before declaration collection and import/export
  scanning, inactive branches are not elaborated;
- type checking with generic blueprints, generic functions, generic contract
  implementations, default generic parameters, defaults in contracts, and
  structural record/choice/closure/list types;
- complete ownership passes for move/reinitialization, `take`, `edit`, `view`,
  borrow liveness across branches/loops/match arms/closures/stored views, and
  view region escape validation;
- choices, records, pattern matching, contracts, generics, closures with shared
  mutable capture cells, hygienic macros, and compile-time constant evaluation;
- safety checking is always enabled; there is no size-based bypass.

## Phase 3: Retained test suite

- All retained good tests compile and match expected output on 64-bit Linux.
- All 48 retained bad tests are rejected with diagnostics and non-zero exit
  status.
- All 9 examples compile and run.
- All 41 library modules compile under `crips check`; the four former native
  wrapper modules (`SmartPointers`, `Concurrency`, `Async`, `Allocator`) now
  link against the emitted primitive layer with no pending skips.
- All 5 applications and all 6 tools compile under `crips check`.
- Retained tests added for native runtime primitives and SHA-256
  (`native_runtime_demo`), conditional compilation (`conditional_demo`),
  epoll async TCP/UDP/cancel/timeout behavior (`async_epoll_demo`), and local
  TLS 1.2 handshake/encrypted-record plus HTTPS response parsing (`tls_demo`).
- The harness also verifies relocatable ELF object emission plus linking
  (`toolchain emit-object link`), loading a module from a `.cripslib` archive
  with no source file beside the importing module (`toolchain library archive`),
  and compiling a library module once to `.o`, archiving it with `crips ar` to
  `.a`, compiling the application to a separate object referencing external
  module symbols, and linking them (`toolchain module object static archive
  link`). That check also proves generic instantiations (`pick#Int`,
  `pick#Text`) are emitted into the consuming application object from a
  compiled-once library archive, and that an unused archive member with an
  intentionally unresolved dependency is not extracted. Also verified:
  `--debug` DWARF line information with
  `readelf --debug-dump=decodedline` (`toolchain dwarf line table`),
  `--emit-shared` `.so` creation/loading/calling (`toolchain shared library`),
  and `--target windows --emit-dll` PE32+ DLL artifact/export-table inspection
  (`toolchain windows dll`).

## Phase 4: Native backend and platform layer

- Typed internal representation with constant folding for constants and
  monomorphized generic instances.
- Direct generation of native x86-64 machine code and direct ELF64 executable
  emission on Linux (no assembler, linker, C compiler, or C runtime involved).
- Generated programs use direct Linux syscalls for allocation, files, processes,
  threads (`clone`/`futex`), sockets, epoll, clocks, sleep, environment access,
  standard output, and process exit.
- Built-ins cover memory/atomics/filesystem/process/thread/environment/time
  operations, and the runtime layer is embedded directly in the emitted
  executable.
- Native primitive layer emitted for the legacy wrapper modules: cells,
  reference cells, shared strong/weak counters, arenas, spin mutexes, read/write
  locks, atomics/fences, condition variables, barriers, integer/text channels,
  TCP stream/listener operations, UDP bind/send/receive, non-blocking async
  socket jobs with epoll registration/status/result/error/stream/cancel/timeout/
  release operations, async table accounting, and localhost/IPv4 host resolution.
- `--emit-object` emits genuine ELF64 relocatable objects (`ET_REL`) with
  `.text`, `.data`, `.bss`, `.rela.text`, `.rela.data`, `.symtab`, `.strtab`,
  and `.shstrtab` sections; fixups become `R_X86_64_64` / `R_X86_64_PC32`
  relocations and symbols.
- Per-module object emission: `--emit-object --module <Name>` emits only that
  module's functions/constants. A library object has no runtime/start code and
  references runtime symbols as undefined externals; an application object
  includes runtime/start code and references imported module functions as
  undefined externals. Top-level functions/constants get stable module-qualified
  global symbols (`Module.function`, `Module.constant`); runtime and primitive
  symbols are globally resolvable across objects; internal labels stay local.
- `crips link <objects|archives...> -o <exe>` is the Crips object linker: it
  loads ELF objects and System V `ar` static archives (`.a`), performs
  symbol-driven selective archive extraction (pulling only members that define
  currently undefined symbols, iterating to a fixed point), merges sections,
  resolves global/undefined symbols across objects, applies ELF relocations,
  finds `_start`, and emits a native ELF64 executable. Duplicate global symbols
  from generic instantiations across objects coalesce to the first definition.
- Cross-object generic instantiation: when an application imports a generic
  function from a compiled-once library module, the consuming object emits the
  concrete `Module.function#Type` instantiation; non-generic library symbols
  resolve from the static archive/object.
- `crips ar <objects...> -o <archive.a>` writes a native System V `ar` static
  archive; `crips lib <modules...> -o <archive.cripslib>` packages Crips module
  interfaces/sources into a static module archive; `--library <archive>`
  resolves imported modules from archives before filesystem search paths.
- Linux ELF64 shared-library emission: `--emit-shared` emits an `ET_DYN`
  shared object (`.so`) using position-independent RIP-relative label
  addressing, a single `PT_LOAD`, `.text`/`.data`/`.bss`/`.rela.dyn`/`.symtab`/
  `.strtab`, `R_X86_64_RELATIVE` relocations for data pointers, and a
  `CRIPSMET` metadata record at file offset `0x80`. Shared objects contain their
  runtime (with lazy heap initialization), omit start code, and export
  module-qualified symbols. Runtime built-ins `library-load`,
  `library-symbol`, and `library-call1` map the image, apply relative
  relocations, resolve exported symbols, and invoke Crips-ABI functions; the
  test loads `.so` code that uses runtime `format`/`parse-int` and a relocated
  constant `Text` pointer.
- Linux ELF executable emission supports `--debug`, which appends `.strtab`,
  `.symtab`, `.shstrtab`, and DWARF v4 `.debug_abbrev`, `.debug_info`, and
  `.debug_line` sections. Symbol tables include module-qualified function,
  primitive, and `_start` symbols; the line program records source file/line
  rows at emitted instruction offsets. `readelf --debug-dump=decodedline` lists
  source lines and `addr2line` resolves emitted addresses (for example
  `./examples/hello.crips:3` for `Hello.main` and line 4 for its body).
- 64-bit Windows PE/COFF output is emitted directly by `--target windows`,
  with a Windows runtime path using imported kernel32 primitives (allocation,
  console/file I/O, environment, clocks/sleep, process exit, and threads).
  `--emit-dll` emits a PE32+ DLL (`IMAGE_FILE_DLL`, entry point 0) with an
  export directory containing sorted module-qualified function exports,
  function/name/ordinal tables, `crips.dll` name, and kernel32 import table.
  `file`/`objdump -p` verify the DLL characteristic and `WinMath.add-one`
  export. It is a required target and remains unverified at runtime until tested
  on a real Windows machine or CI runner; no Windows runtime claim is made here.

## Phase 5: Language completion

- Branch/loop/match/closure/field/stored-view ownership and borrow checking.
- Generic containers, closures, allocators/arenas, tasks, and synchronization
  surfaces are type-checked with generic contracts.
- Explicit `unsafe` regions are available for primitive operations.
- Deterministic process/thread shutdown joins spawned tasks before exit.
- Panics and assertions produce diagnostics and non-zero exit status.
- Module search paths are configurable with `--lib`; module archives are
  supported with `--library`; conditional compilation is implemented with `cfg`.

## Phase 6: Runtime and standard library

- Native startup, deterministic bump/no-free runtime path with an atomic
  allocator, pluggable list/string/format primitives, task spawning/awaiting,
  file I/O, environment access, monotonic clocks, and sleep.
- Core operations are native in generated code; higher-level standard library
  modules remain in `lib/` and are compiled in Crips.
- Existing library modules were preserved and now all compile. New Crips-written
  modules added:
  - `Time`: monotonic millisecond/microsecond clocks, sleep, stopwatch;
  - `Env`: environment variable lookup;
  - `Cli`: command/option/flag/positional parsing;
  - `Compression`: deterministic run-length encode/decode;
  - `Storage`: line-oriented escaped key-value persistence;
  - `Crypto`: SHA-256, SHA-256 raw bytes, HMAC-SHA256, and constant-time equality;
  - `Aes`: AES-128 block and CBC encrypt/decrypt verified against standard vectors;
  - `Tls`: TLS 1.2 PSK handshake and AES-128-CBC-SHA256 encrypted record layer
    (client/server, ChangeCipherSpec, Finished verification, alerts/errors);
  - `Https`: HTTPS-over-TLS-PSK request helpers (`https-psk-request`,
    `https-psk-get`, `https-psk-post`) with HTTP response length parsing;
  - `Logging`: leveled logger;
  - `Testing`: small test suite/assertion framework.
- TCP/UDP networking over direct Linux syscalls is available through
  `Concurrency` and `Async`; HTTP request parsing/formatting and server/client
  applications are written in Crips.
- Async socket jobs are genuinely non-blocking and epoll-driven: TCP connect,
  accept, send, recv and UDP send/recv register with a shared epoll instance,
  return pending jobs, and complete through `job-try-await`, `job-await`,
  `job-await-timeout`, or `job-cancel!`. Cross-thread completion is noticed with
  a 1 ms cooperative poll fallback because a shared epoll fd can deliver a
  ready event to another waiting thread. Async file/DNS jobs remain synchronous
  completed jobs.
- Async timeout wrappers in `lib/Async.crips` now use `job-await-timeout`, so
  timeout variants actually enforce their timeout argument.
- TLS 1.2 PSK/AES-128-CBC-SHA256 client and server handshakes, encrypted record
  protection, and HTTPS-PSK response parsing are implemented in Crips and
  verified by the retained local `tls_demo` test (raw TLS echo plus TLS-served
  HTTP 200 response parsed with `status-code`/`body`). X.509/PKI certificate
  validation, RSA/ECDSA/ECDHE public-key suites, standard web HTTPS cipher
  suites/ALPN, OpenSSL interoperability, a true IOCP backend, and fuller HTTP
  stack features remain future work and are not claimed.

## Phase 7: Performance

- Optimized direct native x86-64 code generation with no runtime dependency.
- Development/hardened checks always include safety; unstripped ELF output has no
  optional debug sections unless `--debug` is requested.
- Benchmark runner measures compile time, runtime, and binary size on Linux.
- Latest Linux measurements (Blood unavailable, so comparison gate is
  `UNVERIFIED`):
  - `bench_loop`: run ~3.28 ms, 17,749 bytes
  - `bench_calls`: run ~2.40 ms, 17,829 bytes
  - `bench_alloc`: run ~2.25 ms, 18,022 bytes
  - `bench_startup`: run ~1.56 ms, 17,507 bytes
- Linux Blood comparison gate remains unverified until Blood is available; no
  Windows benchmarks are claimed without a Windows runner.

## Phase 8: Tooling and generality

All tools are written in Crips:

- `tools/fmt.crips`: deterministic S-expression-aware indentation/whitespace
  formatter with `--check`;
- `tools/doc.crips`: tokenizer and Markdown documentation generator for library
  modules (emits module exports, functions, blueprints, contracts, macros);
- `tools/prof.crips`: command profiler measuring warmup/runs with min/avg/max
  microsecond timings;
- `tools/pkg.crips`: manifest/lockfile build and package manager with local
  versioned dependencies, SHA-256 dependency lock hashes, build/check/run/init/
  lock/deps commands, `--compiler`/`CRIPS_COMPILER`, and Linux/Windows target
  cross-compilation;
- `tools/fuzz.crips`: deterministic mutation fuzz harness that runs the compiler
  on random malformed and template sources and treats crashes, hangs, or
  abnormal exit statuses as failures;
- `tools/test.crips`: conformance/rejection/example/library/app/tool test
  harness plus object/link/archive toolchain checks;
- `benchmarks/runner.crips`: benchmark and Blood comparison runner.

Real applications in `apps/`:

- `expr_compiler.crips`: lexer/recursive-descent parser compiling infix
  expressions to bytecode and executing them on a stack VM;
- `sysutil.crips`: multi-command systems utility (SHA-256, file hashing,
  compress/decompress, persistent key-value store, info);
- `job_runner.crips`: concurrent job runner using a channel worker pool;
- `http_service.crips`: persistent-storage HTTP service with health, key-value,
  and key-listing endpoints;
- `taskboard.crips`: persistent task manager using the CLI and storage modules.

`Makefile` targets build `tools`, `apps`, `docs`, `test`, `benchmarks`, and
`fuzz`. `docs/stdlib.md` can be regenerated with `make docs`.

## Phase 9: Hardening

- Conformance and rejection tests run through the Crips harness, now including
  native runtime primitives, epoll async behavior, conditional compilation, and
  all library/app/tool compilation checks.
- Primitive layer was exercised with dedicated concurrency, socket, async, and
  crypto tests; SHA-256 output is verified against the standard FIPS vectors
  (`""`, `"abc"`, and the 56-byte multi-block vector).
- `make fuzz` runs deterministic mutation testing of the compiler parser/checker
  (100 iterations per default gate run); crashes, timeouts, and abnormal statuses
  fail the gate.
- Full harness also passes with an ASan/UBSan-instrumented `crips` compiler
  (`ASAN_OPTIONS=detect_leaks=0`), with no runtime memory errors or undefined
  behavior reports.
- Compiler build is a single warning-clean `cc` invocation via `make`.
- Final audit status:
  - no Rust source/dependency/build step outside the narrative plan text;
  - C appears only in `compiler/crips.c`;
  - only 64-bit Linux and 64-bit Windows are targeted;
  - Windows claims remain unverified until a real Windows runner is used.

## Release gates

A gate that has not been run on real hardware is marked unverified and is not
claimed as passing.

- **Gate 0 — repository and platform constraints (verified on Linux):** no Rust
  source, dependency, tool, generated output, or build step; `compiler/crips.c`
  is the only C component; targets are 64-bit Linux and 64-bit Windows only;
  generated Linux programs are native x86-64 ELF executables with no C compiler
  or C runtime dependency; Windows PE/COFF output is required but any Windows
  claim requires a real Windows machine or CI runner.
- **Gate 1 — retained conformance and rejection suite (verified on Linux via
  `make test`):** every good test compiles and matches expected output; every bad
  test is rejected with `error:` and non-zero status; safety checks are always
  enabled with no bypass; `auto_join_demo` proves spawned work joins by leaving
  `build/compiler-tests/auto_join_probe.txt` containing `ok`; native runtime,
  conditional compilation, epoll async, and object/link/archive/lib toolchain
  checks pass.
- **Gate 2 — examples, libraries, tools, and applications (verified on Linux):**
  all examples compile and run; all library modules, tools, and applications
  compile; `make tools` and `make apps` build working binaries; formatter, doc
  generator, profiler, package manager (Linux and cross-target Windows builds),
  fuzz harness, SHA-256 utility, expression compiler/VM, concurrent job runner,
  HTTP storage service, persistent task manager, conditional compilation,
  epoll async TCP/UDP paths, shared-library loading, TLS/HTTPS-PSK local checks,
  and Windows DLL artifact inspection (`file`/`objdump -p` export table) are
  exercised. `tls_demo` covers the local TLS 1.2 PSK handshake/encrypted records
  and HTTPS-served HTTP response parsing.
- **Gate 3 — performance and size versus Blood on 64-bit Linux (UNVERIFIED):**
  runtime, startup, compile time, and stripped executable size must be measured
  for the same kernels on Crips and Blood (`benchmarks/`, `benchmarks/blood/`).
  The runner reports `UNVERIFIED` until a real Blood compiler is available; this
  is not a pass.
- **Gate 4 — Windows 64-bit (UNVERIFIED runtime):** running the full suite and
  benchmarks requires a real Windows machine or CI runner. Linux-side artifact
  inspection (`--target windows`, PE32+ executable and DLL exports/imports via
  `file`/`objdump -p`) is done, but no Windows execution, benchmark, or Blood
  comparison is claimed.
- **Gate 5 — debug info, object/library tooling, and fuzzing (partially verified
  on Linux):** `--debug` emits ELF `.symtab`/`.strtab` and DWARF v4
  `.debug_abbrev`/`.debug_info`/`.debug_line` verified with `nm`, `readelf
  --debug-dump=decodedline`, and `addr2line`; `--emit-object [--module]`,
  `crips ar`, `crips link` (selective extraction, generic coalescing, cross-object
  runtime resolution), `crips lib` + `--library`, Linux `.so` emission with
  `library-load`/`library-symbol`/`library-call1`, and structural Windows DLL
  export checking are verified. `make test`, `make fuzz`, and `make docs` cover
  the Crips-written tools. Pending items are listed under Remaining gaps.

## Remaining gaps (explicitly not claimed complete)

- Linux `.so` shared libraries use a Crips-native loader built on `library-load`/
  `library-symbol`/`library-call1` rather than libc `dlopen`/`dlsym`, and only
  single-Int-argument calls are exposed by the current loader helper. Windows
  DLL `.dll` files are emitted structurally but have no Windows runtime or
  export-calling verification; standard dynamic-loader/PLT interoperability and
  multi-argument dynamic call trampolines are not implemented. Static-archive
  linking supports symbol-driven selective extraction and cross-object generic
  instantiation by coalescing duplicate instantiation symbols, but does not
  support archive-group cyclic re-scanning beyond the implemented fixed-point
  member selection or weak-symbol ordering semantics. DWARF line tables cover
  executables; relocatable object debug sections and full variable/type DIEs are
  not yet emitted.
- TLS-PSK handshake/record support and HTTPS-PSK client helpers are implemented
  and tested locally, but PKI/X.509 certificate validation, RSA/ECDSA/ECDHE
  public-key handshakes, standard web HTTPS cipher suites/ALPN, OpenSSL
  interoperability, and a full HTTP production stack remain pending. Async
  file/DNS jobs still complete synchronously, and the Windows async path lacks a
  real IOCP implementation (Windows runtime remains unverified).
- Compression currently provides RLE rather than full Deflate/gzip/zstd-class
  codecs; storage is file-backed key-value storage rather than a database engine.
- Blood performance/size gates remain unverified until a Blood compiler is
  available on the Linux runner; Windows execution gates remain unverified until
  a real Windows machine/CI runner exists.
