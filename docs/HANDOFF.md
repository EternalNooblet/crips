# Fresh-session handoff

**Code state:** commit `769c586` (pushed to `origin/main`)
**Snapshot date:** 2026-12-24
**Repository:** `/home/papa/projects/crips`

This file is the shortest accurate starting point for a new session. Read it
before changing code. The plan target is still
`docs/plans/crips-language-plan.md`; the project is **not** a complete 1.0
implementation.

## Working rules for the next session

1. **Stop feature sprawl.** In the previous session there was too much
   side-work: extra wrappers, deployment files, verification scaffolding and
   broad subfeatures that did not close the plan's hard requirements. Do not
   add new side features, tools, docs or tests unless they directly close a gap
   in the plan.
2. Work from the remaining plan gaps below. Finish one plan-required deliverable
   end-to-end before opening another workstream.
3. Keep the selfhost bootstrap fixed point (`bash selfhost/build.sh`,
   stage2 = stage3 byte-identical) and keep the existing verification gates
   passing.
4. Do not claim the plan is complete while the gaps in this file remain.
5. Blocked external gates (hosted infra, proof tooling, human learnability)
   must be reported as blocked, not replaced with proxy work.

## Verified baseline at `769c586`

These were the last verified results before the handoff docs edit:

- Conformance: `35/35` files, `127` tests, compile-fail `13/13`, total
  `140 passed`.
- Native fixtures: `11 passed`; leaks enabled with `CRIPS_SANITIZE=1` and
  `ASAN_OPTIONS=detect_leaks=1:abort_on_error=1`; worker variants
  `CRIPS_WORKERS=1/2` and `CRIPS_IO_WORKERS=2` pass.
- Sanitizer example audit: all clean.
- Direct LLVM backend test: `PASS` (scalars, Text, floats, records, choices,
  match, lists, Outcome/Problem/`?`, closures, ranges, chars, panics).
- FFI fuzz: `24/24` passed on seeds `20261224` and `12345` (native +
  interpreter).
- Program fuzz `48/48`; registry/LSP fuzz `24/24`; UB audit `13/13` sanitized,
  `4/4` panic, `5/5` compile-fail; adversarial `8/8` native, `10/10` invalid
  rejected, doc `1/1`; UB checker OK; model checker OK (`130` ownership/task
  assertions plus `395`-assertion work-stealing scheduler model for 1/2/3
  workers).
- Registry local/HTTP/HTTPS/auth tests pass; learnability fixture passes; LSP
  smoke passes; formatter `10 passed`.
- Selfhost: fixed point OK (~30.1 s self-compile); tests `24 run, 48 rejected`;
  `SELFHOST_TSAN=1 bash selfhost/tests/run_sanitized.sh` passes ASan/UBSan leak
  and TSan checks at workers=1/2; all repository examples compile/run with
  `build/cripsc2`.
- Benchmarks (last clean 7-run refresh): geomean `1.124x` faster than Blood,
  `1.036x` faster than Rust; binaries `6.4–8.4 KB` (`11.78x` / `39.23x`
  smaller); compile `63–91 ms` (`9.52x` / `22.35x` faster); `fib` is ~`6.9%`
  behind Rust and documented as the caveat in `benchmarks/REPORT.md`.

Baseline commands:

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh
CRIPS_SANITIZE=1 bash tests/run_native_tests.sh
bash tests/direct_llvm_test.sh
bash tests/fuzz/run_fuzz.sh --seed 20261224 --count 48
bash tests/fuzz/run_ffi_fuzz.sh --seed 20261224 --count 24
bash tests/registry_test.sh
bash tests/registry_http_test.sh
bash tests/registry_https_test.sh
bash tests/registry_auth_test.sh
bash tests/ub/run_ub_audit.sh
bash tests/ub/run_ub_check.sh
bash tests/ub/run_adversarial.sh
node tests/ub/model_check.mjs
bash selfhost/build.sh
bash selfhost/tests/run.sh
SELFHOST_TSAN=1 bash selfhost/tests/run_sanitized.sh
node benchmarks/measure_crips.mjs --runs 7
```

## What exists now (high-level)

- Rust seed compiler: full-feature compiler/interpreter, C11+clang native
  backend, ownership/region checks, generics/contracts/macros/closures, FFI,
  work-stealing task runtime, release/cleanup model, LSP, registry, docs,
  formatter, benchmarks.
- Direct textual LLVM IR backend (`--backend llvm`): a growing subset for
  Int/Float/Text, records, choices, monomorphic lists, Outcome, closures,
  pattern matching, ranges, chars, checked arithmetic and panic tests. It is
  not the full-language backend yet.
- Self-hosted crips compiler (`selfhost/`): complete — compiles crips,
  including its own source, to a fixed point, with prelude, macros/quasiquote,
  closures, shared mutable captures, work-stealing task pool, cleanup helpers,
  ownership/view checks, FFI, generic implementations and sanitizer support.
- Runtime: mutex/rwlock/atomics/cancel/channels, consumer/TCP, lazy configurable
  dynamic async I/O pool, generation-tagged refcounted job slots with release/
  reuse, cancellation/timeouts, async file/TCP/UDP/DNS, and selfhost scheduler.
- Tooling: registry local/HTTP/HTTPS, TLS, bearer-token write auth, systemd
  deployment unit and hosting notes; bounded fuzzers; UB/model/sanitizer gates.

See `README.md`, `docs/VERIFICATION.md`, `docs/SEMANTICS.md`,
`docs/CONFORMANCE.md`, `docs/GUIDE.md`, `docs/ARCHITECTURE.md`, and
`docs/REGISTRY_HOSTING.md` for details.

## Remaining plan gaps (resume here)

### 1. Selfhost completion — done

Self-hosting is complete: `selfhost/compiler.crips` compiles crips, including
its own source, and reaches a verified stage2 = stage3 fixed point. No further
selfhost work is planned.

### 2. Runtime / async / concurrency

- Language-level suspend/resume for stackful tasks (plan specifies no `async`
  keyword and no function coloring); current tasks/async use OS threads and
  cooperative awaits.
- Mid-call interruption of blocking `getaddrinfo` and stdio calls; async pool
  slot table does not shrink; job result Text remains program-owned.
- A dedicated general blocking pool per plan; interpreter tasks still run
  eagerly and async TCP/UDP/DNS remain native-only.
- Selfhost `await`/task behavior is tested; keep worker/TSan/sanitizer checks.

### 3. Direct textual LLVM backend

- Generic user blueprints; `Map`/`Set`/`Box`/`Array`/`Bytes`;
  contracts; externs/FFI; tasks/spawn/await; edit params and non-copy views;
  closure environment destruction and mutable captures.
- No direct printing/formatting of aggregates/closures/lists/Outcome; no
  per-scope drop/free for list temporaries/clones yet.
- Keep `tests/direct_llvm_test.sh` and `examples/hello.crips` passing.

### 4. Verification / release gates

- **Mechanized soundness proof: blocked** — no Lean/Coq/Rocq/Z3 binary is
  installed in this environment; `docs/SEMANTICS.md` has prose, proof sketch
  and mechanization plan, plus bounded JS models only.
- Raw-pointer/FFI Miri-style UB interpreter is not complete; FFI fuzz covers
  bounded Int/Bool/Text extern bindings only.
- Scheduler model + native stress exist; no TLA+/Iris scheduler proof or large
  stress suite.
- **Human one-hour learnability gate: blocked** — protocol, fixture and
  diagnostics exist (`docs/LEARNABILITY.md`); no human participant session has
  been run.
- Coverage-guided/native differential fuzz and arbitrary ABI/struct fuzzing are
  not covered.

### 5. Hosted registry / external infrastructure

- Actual public hosted registry, DNS, domain certificates and credentials are
  **blocked on operator-owned infrastructure**.
- Built-in TLS, bearer-token write auth, publish/search/install/add tests,
  `docs/REGISTRY_HOSTING.md` and `deploy/crips-registry.service` exist.
- No full debugger; incremental multi-file LSP checking and broader package
  registry UX (`docs/plans/crips-language-plan.md`) remain incomplete.

## Suggested next concrete step

Self-hosting is complete. No further selfhost work is planned.

## Notes that save time

- `progress.html` is gitignored and not part of the committed history; do not
  rely on it as a source of truth.
- C compiler artifacts live under `.crips-build/` and `build/` (ignored).
- `CRIPS_SANITIZE=1` + `ASAN_OPTIONS=detect_leaks=1:abort_on_error=1` enables
  leak checks; `SELFHOST_TSAN=1` exercises selfhost TSan tests.
- Selfhost tests live in `selfhost/tests/`; invalid cases are under
  `selfhost/tests/bad/` and expected outputs under
  `selfhost/tests/expected/`.
- Run `git status --short` before editing; keep generated temp files ignored.
