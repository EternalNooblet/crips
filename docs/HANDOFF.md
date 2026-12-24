# Fresh-session handoff

**Snapshot date:** 2026-12-24
**Repository:** `/home/papa/projects/crips`

This file is the shortest accurate starting point for a new session. Read it before changing code. The language plan is `docs/plans/crips-language-plan.md`; the project is **not** a complete 1.0 implementation.

## Working rules for the next session

1. **Scope: only the crips language.**
2. Work only from the language gaps below. Finish one gap end-to-end in both the interpreter and native backend before opening another.
3. Keep the selfhost bootstrap fixed point (`bash selfhost/build.sh`, stage2 = stage3 byte-identical) and the existing crips tests passing.
4. Speed and binary size are hard requirements: crips must beat Blood and Rust.
5. Do not claim the language is complete while the gaps in this file remain.

## Verified baseline

- Conformance: `35/35` files, `127` tests, compile-fail `13/13`, total `140 passed`.
- Native fixtures: `11` semantic fixtures. (Run `bash tests/run_native_tests.sh`.)
- Selfhost: fixed point OK; tests `23 run, 48 rejected`.
- Benchmarks: geomean `1.124x` faster than Blood, `1.036x` faster than Rust; binaries `6.4–8.4 KB` (`11.78x` / `39.23x` smaller); compile `63–91 ms` (`9.52x` / `22.35x` faster). `fib` is ~`6.9%` behind Rust and is the documented caveat in `benchmarks/REPORT.md`.

Baseline commands:

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh
bash selfhost/build.sh
bash selfhost/tests/run.sh
node benchmarks/measure_crips.mjs --runs 7
```

## What exists now

- Rust seed compiler: full-feature compiler/interpreter, C11+clang native backend, ownership/region checks, generics/contracts/macros/closures, work-stealing task runtime, release/cleanup model.
- Self-hosted crips compiler (`selfhost/`): compiles crips, including its own source, to a fixed point, with prelude, macros/quasiquote, closures, shared mutable captures, work-stealing task pool, cleanup helpers, ownership/view checks, generic implementations, and runtime cleanup.
- Runtime: mutex/rwlock/atomics/cancel/channels, consumer/TCP, lazy configurable dynamic async I/O pool, generation-tagged refcounted job slots with release/reuse, cancellation/timeouts, async file/TCP/UDP/DNS, and selfhost scheduler.
- Standard library: Prelude plus 27 crips sets (28 total).
- Tooling: `check`, `build`, `run`, `test`, `bench`, `profile`.

## Remaining language gaps (resume here)

### 1. Selfhost — done

Self-hosting is complete: `selfhost/compiler.crips` compiles crips, including its own source, and reaches a verified stage2 = stage3 fixed point. No further selfhost work is planned.

### 2. Memory / ownership semantics

- Scope-exact destruction for `Text`/closure/temporary values instead of exit-scoped tracked reclamation.
- Complete cross-set hidden region inference across higher-order canes, closures, contracts and stored views.

### 3. Task runtime semantics

- Language-level suspend/resume for stackful tasks (no `async` keyword and no function coloring); await and non-blocking I/O suspension must not block the worker thread.
- Dedicated blocking pool for blocking syscalls; mid-call interruption of blocking `getaddrinfo`/stdio calls; async slot-table shrinking.

### 4. Unsafe surface

- Raw pointers and pointer arithmetic, unchecked indexing/casts/arithmetic intrinsics, manual allocation/deallocation, inline assembly/intrinsics.

### 5. Standard library surface required by the plan

- Compiler-native generic `Box`/`Rc`/`Arc`/`Weak`/`Cell`/`RefCell` and arena families; allocator-aware collections.
- Hash and ordered `Map`/`Set`, deque, arrays, strings; iterator contract with `for` over iterators; parallel iterators.
- Condition variables, barriers, and explicit atomic memory orderings (`Relaxed`, `Acquire`, `Release`, `AcqRel`, `SeqCst`).
- SIMD types and intrinsics.

### 6. Interpreter/native parity

- Keep the interpreter and main native backend in parity as each gap lands.

## Out of scope (do not work on)

- C FFI/foreign interfaces, C ABI/layout/packing, or C interop.
- Hosted registry, package management, DNS/certificates/deployment/systemd.
- Proofs, model checkers, fuzzers, sanitizer audits, learnability studies.
- Debugger, LSP, formatter, REPL, doc generator, package manager.
- Benchmark runs are required for the speed/size hard requirement; benchmark gaming or unrelated benchmark tooling is not a language feature.

## Suggested next concrete step

Start with gap 2 (scope-exact destruction and cross-set region inference), then gap 3 (language-level suspend/resume and blocking pool), gap 4 (unsafe surface), gap 5 (stdlib surface), keeping interpreter/native parity throughout. Keep checking the speed/size requirement against Blood and Rust.

## Notes that save time

- `progress.html` is gitignored and not part of the committed history; do not rely on it as a source of truth.
- C compiler artifacts live under `.crips-build/` and `build/` (ignored).
- Selfhost tests live in `selfhost/tests/`; invalid cases are under `selfhost/tests/bad/` and expected outputs under `selfhost/tests/expected/`.
- Run `git status --short` before editing; keep generated temp files ignored.
