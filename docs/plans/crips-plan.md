# Crips Completion Plan

## Starting state

- `compiler/` currently contains only tests: good `.crips` programs, `bad/` rejection tests, `Helper.crips`, and expected `.out` files.
- The old compiler, runtime, and build script are already gone.
- `lib/`, `examples/`, `LICENSE`, and all existing test files remain in place.
- `.gitignore` still contains Rust-related entries. Those entries are the only remaining Rust references and will be removed.
- `website/` is excluded and must not be read, modified, or deleted.
- Nothing else is deleted or moved without explicit instruction.

## Fixed constraints

- The language and compiler are named Crips and `crips`.
- The `crips` compiler is the only component written in C.
- Everything else is written in Crips: runtime, standard library, tooling, tests, packages, and applications.
- No Rust at any point: no source, seed, compiler, dependency, tool, generated code, or build step.
- Supported platforms are 64-bit Windows and 64-bit Linux only. No 32-bit targets and no other operating systems.
- Generated programs compile directly to native ELF on Linux and PE/COFF on Windows. They do not pass through a C compiler and do not depend on a C runtime.
- The compiler provides a small set of machine and OS primitives. Everything above that level is implemented in Crips.
- Crips must have all of Blood's benefits with none of its gaps or weaknesses.
- Crips programs must be faster and produce smaller executables than Blood on both supported platforms, with compile time no worse.
- "Full C interop" is not a goal. Low-level systems access stays a native Crips capability without making C compatibility a requirement.
- Linux 64-bit is the only platform that can be tested in the current environment. Windows 64-bit support is implemented as a required target but remains unverified until a real Windows machine or CI runner exists. No Windows test, benchmark, or Blood comparison may be claimed without that runner.

## Phase 1: Remove Rust references and establish the test baseline

- Remove the Rust entries from `.gitignore`.
- Do not remove or move any other file.
- Keep the existing tests and expected outputs as the behavioral starting specification.
- Create a new test harness for the retained tests.
- Record expected behavior for the good tests and required rejection behavior for the `bad/` tests.
- Establish benchmarks and Blood comparison programs for 64-bit Linux now. Add the equivalent Windows benchmark run when a Windows runner is available.
- Define release gates: all tests pass, safety checks are never bypassed, and Crips beats Blood on runtime and executable size with no compile-time regression.

## Phase 2: New compiler core in C

Write the `crips` compiler from scratch in portable C. Do not reuse the old compiler design or implementation.

- Source locations and clear diagnostics.
- Lexer and parser.
- Module loading, imports, and name resolution.
- Type checking.
- Complete ownership, `take`, `edit`, and `view` checking.
- Choices, records, pattern matching, contracts, generics, closures, macros, and compile-time evaluation.
- No safety bypass based on program size.
- Built directly by a system C compiler.
- The compiler is the only C source added to the repository.

## Phase 3: Pass the retained test suite

- Compile every good test and match its expected output.
- Reject every `bad/` test with the correct diagnostic.
- Compile and run `examples/` and the existing `lib/` code where supported.
- Run all tests with safety enabled.
- Verify the complete suite on 64-bit Linux.
- The Windows suite is verified only when a Windows runner is available.
- Do not treat the compiler as usable until the full retained suite passes on the testable platform.

## Phase 4: Native backend and platform layer

- Implement a typed intermediate representation.
- Add an optimizer.
- Emit native ELF for Linux and PE/COFF for Windows directly.
- Keep platform-specific code behind a thin compiler layer: Win32 on Windows, POSIX on Linux.
- Provide compiler built-ins for memory, atomics, system calls, and OS access.
- Support executables, static libraries, and shared libraries.
- Ensure generated Crips programs do not depend on a C compiler or C runtime.

## Phase 5: Complete the language

- Finish borrow and view rules across branches, loops, match arms, closures, fields, and stored views.
- Make allocators, pointers, cells, arenas, locks, atomics, channels, tasks, and async jobs generic and type-safe.
- Add modules, visibility, conditional compilation, and separate compilation.
- Keep `unsafe` explicit and narrow.
- Add deterministic destruction, clear recoverable errors, and optional panic diagnostics.
- Support programs of any size without weakening safety.
- Keep systems-level capabilities native to Crips rather than making C compatibility a goal.

## Phase 6: Runtime and standard library in Crips

Build the runtime and standard library in Crips over the compiler primitives.

- Minimal startup and deterministic memory management.
- No global allocation list and no global allocation lock.
- Pluggable allocators.
- Native Windows and Linux implementations behind one API.
- Linux uses POSIX and epoll. Windows uses Win32, Winsock, and IOCP.
- Complete core types, strings, collections, iterators, formatting, Unicode, filesystem, paths, processes, environment, clocks, timers, random numbers, threads, synchronization, async I/O, networking, TLS, HTTP, data formats, compression, cryptography, storage, logging, CLI parsing, testing, and benchmarking.
- Complete the existing partial `lib/` modules in Crips while preserving existing files unless removal is explicitly requested.
- Maintain identical APIs and feature coverage across both platforms.

## Phase 7: Beat Blood on speed and size

- Optimize the intermediate representation: inlining, specialization, constant folding, dead-code elimination, escape analysis, stack allocation, scalar replacement, range analysis, bounds-check and overflow-check removal, loop optimization, and devirtualization.
- Remove unused functions, types, fields, library code, and runtime sections from output.
- Minimize startup code.
- Provide development, fast, small, and hardened build modes.
- Use portable defaults with no required native-CPU instruction sets.
- Measure runtime, startup, memory, compile time, and stripped executable size against Blood.
- Linux gate: verified faster and smaller than Blood on 64-bit Linux.
- Windows gate: verified faster and smaller than Blood on 64-bit Windows only when a Windows runner is available.

## Phase 8: Tooling and proof of generality

All remaining tools are written in Crips:

- build and package manager, manifests, lockfiles, versioned dependencies, reproducible builds;
- cross-compilation between 64-bit Windows and 64-bit Linux;
- formatter, documentation generator, profiler, debug information, test framework;
- real applications on both platforms: HTTP service with storage, concurrent job runner, systems utility, parser or compiler, and a larger real-world application.

## Phase 9: Hardening and release

- Conformance, rejection, fuzz, memory, leak, and concurrency tests.
- Sanitizers and native platform diagnostics where available.
- Continuous testing on 64-bit Linux immediately and on 64-bit Windows when a runner exists.
- Reproducible build of the `crips` compiler with standard C compilers.
- Final audit:
  - no Rust anywhere;
  - C appears only in the `crips` compiler;
  - only 64-bit Windows and 64-bit Linux are supported;
  - Windows claims are backed by actual Windows testing or marked unverified.
