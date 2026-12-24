# Verification Gates and Current Status

**Fresh-session resume point:** read `docs/HANDOFF.md` first for the committed
baseline, exact verified counts, remaining plan gaps, blocked external gates and
working rules. This file remains the detailed verification inventory.

**Snapshot:** 2026-12-24, run from the repository root (`/home/papa/projects/crips`)
with `compiler/target/debug/crips` (and release build for benchmarks) and Node
v26.15.0. The outputs below are the latest reruns after integrating the memory,
dynamic-dispatch, stdlib, tooling, concurrency/network and self-hosted compiler
work, plus the deterministic Miri-style UB/contract checker, adversarial
region/concurrency fixtures, and package/LSP fuzzing added in this pass.

Scripts and fixtures live under `docs/`, `tests/fuzz/`, `tests/ub/`,
`tests/learnability/`, `tests/direct_llvm/`, and the registry test scripts;
the current round also extends compiler/runtime features (stackful work-stealing
scheduler, HTTPS/TLS registry, smart-pointer/allocator primitives, direct LLVM
IR core-subset backend). Work/build files used by the scripts are repo-local
(`tests/fuzz/.work`, `tests/fuzz/.work-registry-<pid>`, `tests/ub/.work`,
`tests/ub/.work-adversarial`, `.crips-build`). Leak detection is enabled for
`tests/sanitize.sh`, `tests/run_native_tests.sh` under `CRIPS_SANITIZE=1`, and
the explicit `leakfree_containers.crips` fixture; it remains disabled only for
the broader `run_ub_audit.sh`/adversarial ASan runs and non-leakfree
adversarial fixtures where leaks are safe by design.

## 1. Gate Summary

| Gate | Command | Latest status | Evidence |
|---|---|---|---|
| Bounded safe-core model | `node tests/ub/model_check.mjs` | **PASS** | 130 ownership/loan/task assertions; depth-4 exploration: 12 actions, 226 states, 377 valid / 619 rejected edges; abstract work-stealing scheduler model: 395 assertions across 1/2/3 workers (15/96/266 states) verifying queue/stack ownership, join-before-done, no stuck states, completion, stealing, joining-worker help and nested helping |
| Deterministic Miri-style UB/contract checker | `bash tests/ub/run_ub_check.sh` | **PASS** | 13/13 concrete source cases (9 `ub_cases` + 4 imported panics); adversarial corpus 8 valid + 10 invalid, 7/7 features; exhaustive ownership/territory/task model 489 states, depth 11, 2546 valid / 5767 rejected edges; exhaustive checked-fault model 15 states with overflow/divzero/bounds panics; 16 contract assertions |
| Adversarial hidden-region/concurrency fixtures | `bash tests/ub/run_adversarial.sh` | **PASS** | valid 8/8, native ASan/UBSan 8/8 (all valid fixtures, including returned-view fixtures), leak-free fixture 1 with `detect_leaks=1`, invalid 10/10 rejected, doc hidden region scheme `a, b` 1/1 |
| Deterministic program fuzz + differential oracle | `bash tests/fuzz/run_fuzz.sh --seed 20261224 --count 48` | **PASS** | 24 valid / 24 invalid, 48/48 passed (same result with `--seed 12345 --count 48`) |
| Package manifest/lockfile + LSP framing fuzz | `bash tests/fuzz/run_registry_fuzz.sh --seed 20261224 --count 24` | **PASS** | manifest 24/24, lockfile 24/24, accepted 7 / clean reject 41; LSP session 18 frames, malformed framing 12/12 clean exit (same pass counts with `--seed 12345 --count 24`, accepted 8/rejected 40) |
| Extended ASan/UBSan + compile-fail audit | `bash tests/ub/run_ub_audit.sh` | **PASS** | sanitized 13/13 (9 examples + 4 edge programs), panic 4/4, compile-fail 5/5 |
| Learnability fixture + diagnostics | `bash tests/learnability/run_learnability.sh` | **PASS** | fixture check/fmt/test/`run --interp` + 5/5 diagnostic expectations |
| Existing sanitizer audit | `bash tests/sanitize.sh` | **PASS** | 8 examples clean with ASan `detect_leaks=1`, 2 compile-fail rejected as expected |
| Existing conformance + compile-fail suite | `bash tests/run_tests.sh` | **PASS** | 35/35 files ok, 127 conformance tests passed, 0 failed; compile-fail 13/13 passed (140 total) |
| Native semantic conformance | `bash tests/run_native_tests.sh` | **PASS** | 11/11 fixtures: dynamic dispatch, task auto-join, concurrency/net primitives, Release drops, Copy, leak-free containers/Release, text/closure cleanup, smart pointers/arena, allocator contract/arena, stackful work-stealing nested tasks, async file/TCP/UDP/DNS jobs with worker-await helping, cancellation/timeouts, generation-safe release/1000-cycle slot reuse and dynamic I/O pool growth (also passes with `CRIPS_SANITIZE=1` and ASan `detect_leaks=1`) |
| Direct textual LLVM IR backend | `bash tests/direct_llvm_test.sh` | **PASS** | `--backend llvm` emits checked arithmetic intrinsics and `@main`; recursion/loops/control flow, F64/F32 arithmetic/comparisons/formatting, non-generic records/choices with constructors/field get-put/nested patterns/guards/equality, Bool/Int match with guards, monomorphized List literals/ops/clone/equality/for-loops with list-bounds/empty-pop panics, Outcome/Problem/`?` propagation and Outcome-returning main, first-class closures/lambdas with heap capture envs/higher-order/returned/stored closures, for ranges, Char/Text ops/equality/trim, and overflow/divzero/modzero/signed-div-overflow panics verified; core scalar/Text/Float/non-generic-blueprint/List/Outcome/closure subset only |
| FFI binding fuzzing | `bash tests/fuzz/run_ffi_fuzz.sh --seed 20261224 --count 24` | **PASS** | 24/24 generated extern-cell/arena/text-channel/shared-weak programs match JS oracle on both native build and interpreter |
| Package registry/content-addressed publish | `bash tests/registry_test.sh && bash tests/registry_http_test.sh && bash tests/registry_https_test.sh && bash tests/registry_auth_test.sh` | **PASS** | local directory + HTTP + HTTPS/TLS server/client (OpenSSL cert verification + self-signed rejection + `CRIPS_CAFILE`) + bearer-token write auth (missing/wrong token rejected, correct token publish, public search/read, authenticated add/run) with publish/search/install/add transitive deps, lockfile/vendor resolution, hash verification, profile and doc checks; systemd unit + hosting guide in `deploy/`/`docs/REGISTRY_HOSTING.md` |
| LSP stdio smoke | `node tests/lsp_smoke.mjs` | **PASS** | diagnostics, formatting, hover, definition, references, rename, symbols, completion |
| Formatter unit tests | `cargo test --manifest-path compiler/Cargo.toml` | **PASS** | 10 passed, 0 failed |
| Mechanized soundness proof | — | **NOT DONE** | `docs/SEMANTICS.md` is prose + proof sketch; only finite/bounded models exist (no Lean/Coq/Rocq development) |
| Miri-like UB interpreter (safe core) | `bash tests/ub/run_ub_check.sh` | **PASS (model)** | Deterministic model/runtime checker over concrete source cases, panics, territories/Release, views/edit/tasks; no raw-pointer/FFI language exists yet |
| Raw-pointer/FFI Miri + sanitizer audit | `examples/ffi_abs.crips` / `run_ub_audit.sh` / `run_ffi_fuzz.sh` | **PARTIAL** | FFI/unsafe checked empirically by sanitizers, compile-fail diagnostics and bounded Int/Bool/Text extern fuzzing; no raw-pointer Miri or arbitrary C ABI/struct fuzzer |
| Scheduler/concurrency model checker | `bash tests/ub/run_ub_check.sh` + `node tests/ub/model_check.mjs` + native fixtures | **PARTIAL** | Exhaustive structured-task capture/Share/Transfer/view-loan-until-join/auto-join model; abstract stackful work-stealing scheduler model with per-worker deques, stealing, joining-worker help and nested helping (1-3 workers, 377 reachable states total); native stackful work-stealing worker pool verified by `WorkStealing.crips` (workers=1/2) and async I/O helper pool by `AsyncIOCompletes.crips` with `AutoJoin.crips`/`ConcurrencyNet.crips`; no TLA+/Iris scheduler proof or large stress suite |
| Learnability human one-hour gate | `docs/LEARNABILITY.md` protocol | **PENDING** | Task, rubric, fixture, and diagnostics ready; no participant session run yet |
| Self-hosted bootstrap fixed point | `bash selfhost/build.sh && bash selfhost/tests/run.sh` | **PASS** | stage2 = stage3 byte-identical (~30.1 s self-compile); 24 valid programs + 48 rejects passed; loop fixed-point moves, unreachable-code rejection, closure/view-origin/NLL checks, record-closure drop, per-worker-mutex work-stealing task-pool/auto-join, closure-lifecycle/list, macros/FFI/generic-impl/Copy/stacks fixtures plus all examples compile/run |
| Self-hosted sanitizer/TSan tests | `SELFHOST_TSAN=1 bash selfhost/tests/run_sanitized.sh` | **PASS** | mutable-closures/closure-lifecycle/closure-list/record-closure/shared-tasks/task-pool under ASan/UBSan leak detection at workers=1/2; shared-tasks and task-pool data-race clean under ThreadSanitizer at workers=1/2 |
| Benchmarks | `node benchmarks/measure_crips.mjs --runs 7` | **PASS (7-run refresh)** | geomean 1.124× vs Blood, 1.036× vs Rust; binaries 6.4–8.4 KB (11.78× / 39.23× smaller); compile 63–91 ms (9.52× / 22.35× faster); all five checksums match; `fib` is ~6.9% behind Rust (documented caveat in `benchmarks/REPORT.md`) |

## 2. Artifact Inventory

- `docs/SEMANTICS.md` — prose formal operational semantics for the safe core:
  syntax/values, territories/moves, views/edit loans/NLL/escape, contracts and
  generics, `Outcome`/`?`/panic/no-unwind, structured tasks and specified
  auto-join, macro purity/hygiene, progress/preservation statement + proof
  sketch + honest mechanization plan/gaps.
- `tests/ub/model_check.mjs` — executable bounded transition model with 130
  ownership/loan/task assertions, finite transition exploration depth 4,
  invariant checks, sample bad transitions (use-after-move, edit conflicts, view
  escape, task Transfer/Share, stale views, auto-join, plus a negative invariant
  meta-test), and an abstract stackful work-stealing scheduler model (395
  assertions for 1/2/3 workers) covering per-worker deques, stealing,
  joining-worker help, nested helping, join-before-done, no stuck states and
  completion.
- `tests/ub/ub_check.mjs`, `tests/ub/run_ub_check.sh` — deterministic
  Miri-style dynamic UB/contract checker: lightweight S-expression reader +
  ownership/loan/territory/Release/task interpreter for concrete source cases,
  adversarial-corpus cross-check, exhaustive fixed-slot ownership/task
  exploration (489 reachable states, depth 11, task view loans held until join,
  absorbing panics, release/close order invariants), exhaustive checked-fault
  model (overflow/divzero/bounds), and negative invariant meta-tests.
- `tests/ub/ub_cases/*.crips` — 9 concrete model/source cases (use-after-move,
  edit alias conflict, local/take view escape, deterministic Release/territory
  order, task auto-join, task non-Transfer/non-Share, Copy take) executed by
  `ub_check.mjs`; `tests/ub/panics/*.crips` are also imported for panic paths.
- `tests/ub/adversarial/valid/*.crips` + `.expected` (+ `.leakfree` sidecar) — 8 valid fixtures: stored-view NLL, multiple view return origins (with doc hidden-region-scheme check), higher-order closure capturing views, contract view/edit methods, task Transfer/Share captures, un-awaited auto-join side effects/early return, deterministic Release order, and a leak-free containers/Release fixture.
- `tests/ub/adversarial/invalid/*.crips` + `.expected.txt` — 10 invalid
  fixtures: stored-view edit conflict, local return origin, closure read-only
  write/move-into-take, contract view edit conflict, task non-Share/non-Transfer
  captures, spawn move use-after-move, task view/edit conflict, bad Release
  signature.
- `tests/ub/run_adversarial.sh` — runs valid fixtures through `check`, `test`,
  `run --interp`, and native ASan/UBSan (leak detection enabled for the
  `.leakfree` fixture), rejects invalid fixtures through `check`+`test` with
  expected diagnostic substrings, and verifies hidden region deps in `crips doc`
  output.
- `tests/fuzz/fuzz.mjs`, `tests/fuzz/run_fuzz.sh` — deterministic seeded
  generator (valid record/choice/contract/generic/Outcome/macro/task programs
  with computed oracle output, invalid ownership/type/task/unsafe/macro cases,
  malformed syntax) running `crips check`, `crips test`, and `crips run --interp`
  under timeouts; classifies valid/invalid and detects crashes/hangs/panics.
- `tests/fuzz/registry_fuzz.mjs`, `tests/fuzz/run_registry_fuzz.sh` —
  deterministic seeded package manifest/lockfile malformed-input fuzzer plus
  LSP JSON-RPC framing fuzzer (long-lived malformed JSON/bogus params/unknown
  method session and 12 malformed header/frame short-lived processes), requiring
  clean errors/clean exits with no crash/hang/panic.
- `tests/ub/run_ub_audit.sh` — extended ASan/UBSan native audit
  (`CRIPS_SANITIZE=1`, `detect_leaks=0`), panic-path checks, compile-fail
  ownership/unsafe checks.
- `tests/sanitize.sh` — example sanitizer audit now runs with ASan
  `detect_leaks=1` (8 examples plus 2 compile-fail rejects).
- `tests/native/*.crips` + `.expected` — 11 native semantic fixtures including
  `ConcurrencyNet.crips` (mutex/atomic/int+text channels/cancel/loopback TCP),
  `TextClosureLeak.crips`, `LeakFree.crips`, `AutoJoin.crips`,
  `DropRelease.crips`, `CopyValue.crips`, `AnyGeneric.crips`,
  `SmartPointersNative.crips`, `AllocatorNative.crips`,
  `WorkStealing.crips` (nested work-stealing spawn/await under workers=1/2),
  and `AsyncIOCompletes.crips` (async file/TCP/UDP/DNS jobs, errors, concurrent
  tasks, loopback echo/UDP, DNS localhost/timeout, start/await timeouts,
  cancellation, generation-safe release/1000-cycle slot reuse, 6 concurrent
  file/TCP jobs with dynamic I/O pool growth, helping under `CRIPS_WORKERS=1/2`
  and `CRIPS_IO_WORKERS=1/2/6/8`); all pass with ASan leak detection enabled
  under `CRIPS_SANITIZE=1`.
- `tests/direct_llvm/basic.crips`, `control.crips`, `text.crips`, `float.crips`,
  `match.crips`, `ranges.crips`, `char_text.crips`, `records.crips`,
  `choices.crips`, `lists.crips`, `outcome.crips`, `outcome_main.crips`,
  `closures.crips`, `tests/direct_llvm_test.sh` — direct LLVM IR backend
  fixtures and overflow/divzero/list-bounds/empty-pop/panic tests.
- `tests/fuzz/ffi_fuzz.mjs`, `tests/fuzz/run_ffi_fuzz.sh` — deterministic
  seeded FFI binding fuzzer with native + interpreter differential oracle.
- `tests/ub/programs/*.crips` — edge programs for ownership/views/edit,
  contracts/choices/macros/Outcome, native tasks, text/bytes/lists.
- `tests/ub/panics/*.crips` — checked overflow, division-by-zero, bounds, and
  assert failure paths (must panic cleanly, never emit a sanitizer report).
- `tests/ub/compile_fail/*/input.crips` + `expected.txt` — read-only-view write,
  view move into take, use-after-spawn-move, unsafe-cane without unsafe block,
  view return of local binding.
- `tests/learnability/beginner_program.crips`,
  `expected_main_output.txt`, `diagnostics/*`, `run_learnability.sh` —
  canonical complete beginner fixture, exact expected output, five diagnostic
  expectations, one-command check.
- `docs/REGISTRY_HOSTING.md`, `deploy/crips-registry.service` — HTTPS +
  bearer-token registry deployment guide and systemd unit.
- `tests/registry_auth_test.sh` — bearer-token write-auth/publish/public-read/add/run test.
- `docs/LEARNABILITY.md` — eligibility, 60-minute protocol, concrete task,
  complete reference program, expected behavior, diagnostic table, 10-point
  rubric with mandatory items, and automation notes.

## 3. Actual Command Outputs

### 3.1 Bounded model checker

```console
$ node tests/ub/model_check.mjs
model_check: OK
  sample transition assertions: 130
  bounded exploration: depth=4, actions=12, states=226, valid_edges=377, rejected_edges=619
  work-stealing scheduler model: assertions=395 workers=1:states=15/edges=14/done=1/steal=false/help=true/nested=true workers=2:states=96/edges=146/done=1/steal=true/help=true/nested=true workers=3:states=266/edges=495/done=1/steal=true/help=true/nested=true
  invariants checked: no use-after-move/close, edit exclusivity, view roots live, view escape, task Transfer/Share, auto-join, scheduler ownership/join/progress
```

### 3.2 Deterministic fuzz/differential harness

```console
$ bash tests/fuzz/run_fuzz.sh --seed 20261224 --count 48
fuzz: OK seed=20261224 count=48 valid=24 invalid=24 passed=48 failed=0

$ bash tests/fuzz/run_fuzz.sh --seed 12345 --count 48
fuzz: OK seed=12345 count=48 valid=24 invalid=24 passed=48 failed=0
```

Bounded usage: `bash tests/fuzz/run_fuzz.sh [--seed N] [--count N] [--timeout-ms N] [--keep] [--verbose]`
(seed default `20261224`, count default `48`, max 200, timeout default 8000 ms).
`crips test` is interpreter-only by CLI design; `crips run --interp` supplies
the differential main-output check for generated valid programs. Invalid
programs must exit non-zero on both `check` and `test` with the expected
diagnostic substring (when applicable), and no invocation may time out or
crash.

### 3.3 Extended ASan/UBSan audit

```console
$ bash tests/ub/run_ub_audit.sh
== native ASan/UBSan runs (leak detection disabled) ==
sanitize examples/bank.crips ... ok
sanitize examples/ffi_abs.crips ... ok
sanitize examples/hello.crips ... ok
sanitize examples/macros.crips ... ok
sanitize examples/shapes.crips ... ok
sanitize examples/stacks.crips ... ok
sanitize examples/stdlib_demo.crips ... ok
sanitize examples/tasks.crips ... ok
sanitize examples/word_count.crips ... ok
sanitize tests/ub/programs/contracts_choices.crips ... ok
sanitize tests/ub/programs/ownership_views.crips ... ok
sanitize tests/ub/programs/tasks_workers.crips ... ok
sanitize tests/ub/programs/text_bytes_lists.crips ... ok
== expected-native-panic runs (no sanitizer report allowed) ==
panic-case tests/ub/panics/assert_fail.crips ... ok (panic: assertion failed)
panic-case tests/ub/panics/bounds.crips ... ok (panic: list index out of bounds)
panic-case tests/ub/panics/divzero.crips ... ok (panic: integer division by zero)
panic-case tests/ub/panics/overflow.crips ... ok (panic: integer overflow)
== compile-fail ownership/unsafe checks ==
compile-fail edit_through_view ... rejected as expected
compile-fail move_view_into_take ... rejected as expected
compile-fail return_view_of_local_binding ... rejected as expected
compile-fail unsafe_cane_requires_block ... rejected as expected
compile-fail use_after_spawn_move ... rejected as expected
ub audit: OK (sanitized=13/13, panic=4/4, compile-fail=5/5)
```

### 3.4 Existing sanitizer audit (leak detection enabled)

```console
$ bash tests/sanitize.sh
sanitize examples/hello.crips ... ok
sanitize examples/bank.crips ... ok
sanitize examples/word_count.crips ... ok
sanitize examples/shapes.crips ... ok
sanitize examples/macros.crips ... ok
sanitize examples/stacks.crips ... ok
sanitize examples/ffi_abs.crips ... ok
sanitize examples/tasks.crips ... ok
sanitize-check tests/compile_fail/use_after_move_take/input.crips ... rejected as expected
sanitize-check tests/compile_fail/return_view_of_local/input.crips ... rejected as expected
sanitize: all clean
```

`tests/sanitize.sh` now sets `ASAN_OPTIONS=detect_leaks=1:abort_on_error=1`, and all
8 examples are leak-clean under the tracked allocation cleanup.

### 3.5 Learnability fixture/diagnostics

```console
$ bash tests/learnability/run_learnability.sh
check fixture ...
format fixture ...
test fixture ...
run fixture --interp ...
diagnostic edit_immutable.crips ... ok
diagnostic non_exhaustive.crips ... ok
diagnostic type_mismatch.crips ... ok
diagnostic unknown_name.crips ... ok
diagnostic use_after_move.crips ... ok
learnability fixture: OK (fixture check/test/run/fmt + 5 diagnostics)
```

### 3.6 Existing conformance/compile-fail suite

```console
$ bash tests/run_tests.sh
conformance: 35/35 files ok, 127 tests passed, 0 failed
compile-fail: 13/13 cases passed
TOTAL: 140 passed, 0 failed
```

### 3.7 Native semantic conformance (incl. leak-free + concurrency/net audit)

```console
$ bash tests/run_native_tests.sh
native AllocatorNative.crips ... ok
native AnyGeneric.crips ... ok
native AsyncIOCompletes.crips ... ok
native AutoJoin.crips ... ok
native ConcurrencyNet.crips ... ok
native CopyValue.crips ... ok
native DropRelease.crips ... ok
native LeakFree.crips ... ok
native SmartPointersNative.crips ... ok
native TextClosureLeak.crips ... ok
native WorkStealing.crips ... ok
native conformance: 11 passed, 0 failed

$ CRIPS_SANITIZE=1 bash tests/run_native_tests.sh
...
native conformance: 11 passed, 0 failed
```

`WorkStealing.crips` is also checked with `CRIPS_WORKERS=1` and
`CRIPS_WORKERS=2` to exercise joining-worker help and cross-worker stealing.

All native fixtures run with `ASAN_OPTIONS=detect_leaks=1:abort_on_error=1`.
`LeakFree.crips` exercises `List`, nested `List`, `Bytes`, `Box`, record fields,
choice payloads, and `Release`; `TextClosureLeak.crips` exercises `Text` slices,
splits, record/list `Text` fields, closure environments, and captured `Text`;
`ConcurrencyNet.crips` exercises mutex, atomics, int/text channels, cancellation,
and loopback TCP.

### 3.8 Registry/tooling and LSP smoke

```console
$ bash tests/registry_test.sh
registry test: PASS

$ bash tests/registry_http_test.sh
serving http://127.0.0.1:39633
published mathlib 1.0.0 e309b84a78cd849fcc7e716debcfa2974da0bdd8d35692cd6eee8cc7c0dda568
mathlib 1.0.0 e309b84a78cd849fcc7e716debcfa2974da0bdd8d35692cd6eee8cc7c0dda568
triple=42
registry HTTP test: PASS

$ bash tests/registry_https_test.sh
serving https://127.0.0.1:<port>
published mathlib 1.0.0 <hash>
mathlib 1.0.0 <hash>
quad=44
registry HTTPS test: PASS

$ bash tests/registry_auth_test.sh
serving http://127.0.0.1:<port> (token protected)
published mathlib 1.0.0 <hash>
mathlib 1.0.0 <hash>
quint=45
registry auth test: PASS

$ node tests/lsp_smoke.mjs
LSP smoke test passed
```

### 3.8b Direct textual LLVM IR backend

```console
$ bash tests/direct_llvm_test.sh
wrote LLVM IR .../basic.ll
direct LLVM backend test: PASS
```

Emitted IR uses `@llvm.sadd.with.overflow.i64`/signed/unsigned checked arithmetic
and direct `@main`; checked overflow/divzero/modzero/signed-division-overflow
abort cleanly. The script also builds/runs `examples/hello.crips` and fixtures
for F64/F32 arithmetic/formatting, non-generic records/choices (constructors,
nested values, field get/put, equality, nested constructor patterns/guards),
Bool/Int `match` with guards, `for` ranges, Char/Text equality/trim/from-char,
and text helpers, plus monomorphized lists (`%crips_list_i64`) with bounds
panics/clone/equality/for-loops, `Outcome`/`Problem`/`?` (`%crips_outcome_*`)
with Outcome-returning main, and closures (`%crips_closure`, `crips_lambda_*`)
with heap capture envs/higher-order/returned/stored/nested closures.

### 3.8d Async I/O helper pool and FFI binding fuzzing

```console
$ bash tests/fuzz/run_ffi_fuzz.sh --seed 20261224 --count 24
ffi_fuzz: OK seed=20261224 count=24 passed=24 failed=0

$ CRIPS_WORKERS=1 ./compiler/target/debug/crips run tests/native/AsyncIOCompletes.crips
file=async-hello
file-job=async-hello
missing=true
concurrent=true:three
tcp-client=echo:hello
tcp-server=echo:hello
tcp-help=ping:true
accept-timeout=true:true
await-timeout=true
cancel=true:false:true
pool-files=true
pool6=true
udp=true:udp-hello:true:true
dns=true:true
release-stress=true:true
```

`AsyncIOCompletes.crips` also passes with `CRIPS_WORKERS=1/2`,
`CRIPS_IO_WORKERS=1/2/6/8`, and with
`CRIPS_SANITIZE=1 ASAN_OPTIONS=detect_leaks=1:abort_on_error=1`. `lib/Async.crips`
uses a lazy configurable/dynamic I/O helper pool (default 4, max 16) and
generation-tagged/refcounted job slots with explicit release/reuse; awaits from
work-stealing workers help execute queued tasks and poll for completion, with
cooperative 20 ms cancellation/timeout slices for file/TCP/UDP jobs and
pre/post-checked DNS resolution.

### 3.8c Self-hosted bootstrap fixed point

```console
$ bash selfhost/build.sh
stage0: seed -> build/cripsc1
stage1: cripsc1 -> build/cripsc2
stage2: cripsc2 -> build/cripsc3
checking fixed point: build/cripsc2.c == build/cripsc3.c
benchmark: cripsc2 selfhost/compiler.crips -> build/bench
benchmark: 30099 ms (output: build/bench)
FIXED POINT OK: build/cripsc2.c and build/cripsc3.c are byte-identical

$ bash selfhost/tests/run.sh
...
ok record_closure_demo
ok shared_tasks_demo
ok task_pool_demo
ok auto_join_demo
ok path_move_demo
ok match_move_demo
ok loop_fixed_point_demo
ok unreachable_early_demo
ok nll_view_demo
ok view_origin_demo
ok closure_view_demo
ok copy_ownership_demo
ok macros_demo
ok ffi_demo
...
ok reject bad_loop_read_move.crips
ok reject bad_loop_continue_carrier.crips
ok reject bad_loop_nested_carrier.crips
ok reject bad_unreachable_return.crips
ok reject bad_unreachable_break.crips
ok reject bad_unreachable_panic.crips
ok reject bad_unreachable_match_return.crips
ok reject bad_match_move_arm.crips
ok reject bad_match_guard_move.crips
ok reject bad_view_alias_return.crips
ok reject bad_view_expr_return.crips
ok reject bad_view_onward_alias.crips
ok reject bad_view_stored_field.crips
ok reject bad_view_conditional.crips
ok reject bad_view_closure_alias_return.crips
ok reject bad_view_helper_local_return.crips
ok reject bad_view_closure_stored_conflict.crips
ok reject bad_view_region_mismatch.crips
...
selfhost tests: 24 run, 48 rejected, 0 failed

$ SELFHOST_TSAN=1 bash selfhost/tests/run_sanitized.sh
...
ok sanitized record_closure_demo (workers=1)
ok sanitized record_closure_demo (workers=2)
ok sanitized shared_tasks_demo (workers=1)
ok sanitized shared_tasks_demo (workers=2)
ok sanitized task_pool_demo (workers=1)
ok sanitized task_pool_demo (workers=2)
ok tsan shared_tasks_demo (workers=1)
ok tsan shared_tasks_demo (workers=2)
ok tsan task_pool_demo (workers=1)
ok tsan task_pool_demo (workers=2)
selfhost sanitized tests: ok
```

`selfhost/README.md` documents the supported subset (including macros/quasiquote,
first-class closures with refcounted environments/destructors, locked refcounted
mutable captures, FFI/extern/unsafe, generic blueprint implementations, untyped
empty-list inference, static Copy classification, CFG-style if/match/loop/break/
continue move merging with repeated-iteration loop fixed-point analysis,
semantic terminator detection/unreachable-code rejection, view-origin/NLL alias/
field/expression/return/closure/closure-field/list checks, generated record/
choice/closure drop-and-clone helpers, spawn-env destructors, selfhost persistent
per-worker-mutex work-stealing task pool + auto-join) and remaining gaps (exact
region schemes/lifetime parameters, cross-iteration view-edit fixed points, full
SSA/CFG loop precision, closure explicit-return descriptors/closure fields in
choices or generic templates, constant-true loop termination, some temporary/
container drop guards, lock-free deques, broader macro/generic-container/`where`
coverage, generic Copy soundness, composite FFI marshalling).

### 3.9 Formatter unit tests

```console
$ cargo test --manifest-path compiler/Cargo.toml
...
running 10 tests
test fmt::tests::empty_and_comment_only_files ... ok
test fmt::tests::errors_are_reported_for_bad_syntax ... ok
test fmt::tests::literals_and_quote_sugar_are_preserved ... ok
test fmt::tests::multiline_string_token_stays_intact ... ok
test fmt::tests::long_trailing_comments_are_degraded_idempotently ... ok
test fmt::tests::top_level_set_is_always_expanded ... ok
test fmt::tests::top_level_forms_and_comments ... ok
test fmt::tests::long_list_breaks_and_cane_header_stays ... ok
test fmt::tests::nested_comments_and_closing_parens ... ok
test fmt::tests::hello_and_bank_examples ... ok
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

### 3.10 Deterministic Miri-style UB/contract checker

```console
$ bash tests/ub/run_ub_check.sh
ub_check: OK
  concrete source cases: 13/13 (ub_cases ok=3 panic=0 violation=6; imported panics=4)
  adversarial corpus cross-check: valid=8, invalid=10, features=7/7
  exhaustive ownership/territory/task exploration: actions=17, states=489, valid_edges=2546, rejected_edges=5767, max_depth=11
  exhaustive checked-fault exploration: actions=7, states=15, valid_edges=72, rejected_edges=12, max_depth=4, panics={"divzero":6,"bounds":6,"overflow":4}
  contract assertions: 16 sample + 13 source + 18 corpus files; elapsed=194ms
  invariants checked: moves/use-after-move, edit exclusivity, view escape/liveness, checked overflow/divzero/bounds panics, territory tree/close order/release order, task Transfer/Share + view-loan-until-join + auto-join
```

The checker parses/executes the concrete `tests/ub/ub_cases/*.crips` programs and
imports `tests/ub/panics/*.crips` through a small executable ownership runtime
(moves, views/edit aliases, view escape, panics, deterministic Release order,
tasks/captures/auto-join), then exhaustively explores two finite transition
systems. It is a model/runtime checker, not a compiler-level Miri for raw
pointers (crips has no raw-pointer language yet).

### 3.11 Adversarial hidden-region/concurrency fixtures

```console
$ bash tests/ub/run_adversarial.sh
== valid adversarial fixtures ==
valid autojoin_unawaited.crips ... ok (check/test/interp; native sanitized ok, detect_leaks=0)
valid closure_view_capture.crips ... ok (check/test/interp; native sanitized ok, detect_leaks=0)
valid contract_view_methods.crips ... ok (check/test/interp; native sanitized ok, detect_leaks=0)
valid leakfree_containers.crips ... ok (check/test/interp; native sanitized ok, detect_leaks=1)
valid multi_return_origins.crips ... ok (check/test/interp; native sanitized ok, detect_leaks=0)
valid release_order.crips ... ok (check/test/interp; native sanitized ok, detect_leaks=0)
valid stored_view_nll.crips ... ok (check/test/interp; native sanitized ok, detect_leaks=0)
valid task_capture_transfer_share.crips ... ok (check/test/interp; native sanitized ok, detect_leaks=0)
== invalid adversarial fixtures ==
invalid autojoin_use_after_spawn_move.crips ... rejected as expected
invalid closure_view_move_into_take.crips ... rejected as expected
invalid closure_view_readonly_write.crips ... rejected as expected
invalid contract_view_edit_conflict.crips ... rejected as expected
invalid multi_return_local_origin.crips ... rejected as expected
invalid release_bad_signature.crips ... rejected as expected
invalid stored_view_edit_conflict.crips ... rejected as expected
invalid task_capture_non_share.crips ... rejected as expected
invalid task_capture_non_transfer.crips ... rejected as expected
invalid task_view_edit_conflict.crips ... rejected as expected
adversarial: OK (valid=8/8, native=8/8, interp_only=0, leakfree=1, invalid=10/10, doc=1/1)
```

All eight valid fixtures now pass native ASan/UBSan, including returned
`(view Blueprint)` lowering for `multi_return_origins.crips` and
`stored_view_nll.crips`. The multiple-origin fixture also asserts via `crips doc`
that `pick`, `pick-early`, and `pick-stored` expose hidden region scheme `a, b`.

### 3.12 Package manifest/lockfile + LSP framing fuzzing

```console
$ bash tests/fuzz/run_registry_fuzz.sh --seed 20261224 --count 24
registry_fuzz: OK seed=20261224 count=24 manifest=24/24 lockfile=24/24 accepted=7 rejected=41 lsp_frames=18 lsp_framing=12/12

$ bash tests/fuzz/run_registry_fuzz.sh --seed 12345 --count 24
registry_fuzz: OK seed=12345 count=24 manifest=24/24 lockfile=24/24 accepted=8 rejected=40 lsp_frames=18 lsp_framing=12/12
```

Malformed manifests/lockfiles must produce clean `error:` diagnostics (never
crash/hang/signal); malformed JSON-RPC bodies must not kill the long-lived LSP
session (unknown method returns `-32601`, invalid params return clean null/error,
subsequent valid formatting succeeds), and 12 malformed framing/header cases must
exit cleanly when stdin closes.

## 4. Honest Coverage Gaps (Plan §14)

- **Soundness proof:** not mechanized. `docs/SEMANTICS.md` gives precise prose
  transition rules, soundness statements, proof sketch, and a Lean 4 / Rocq
  mechanization plan. `tests/ub/model_check.mjs` (depth 4, 226 states) and
  `tests/ub/ub_check.mjs` (exhaustive fixed-slot 489-state ownership/task graph
  plus concrete source-case execution and 15-state fault model) are executable
  models/tests, not proofs of the compiler or full syntax/semantics. No
  Lean/Coq/Rocq artifact exists yet.
- **Unsafe/FFI and UB:** the deterministic Miri-style UB/contract checker covers
  the safe-core runtime contracts (moves, edit/view loans, escape, checked
  panics, territory/Release order, task Transfer/Share/auto-join) and executes
  concrete source cases. There is still no raw-pointer/unsafe-handle language
  or Miri-style interpreter for arbitrary foreign ABI misuse; FFI remains
  empirical via `examples/ffi_abs.crips` and compile-fail diagnostics. Native
  tracked cleanup now passes ASan with leak detection enabled for all 8
  examples (`tests/sanitize.sh`) and all 11 native fixtures including
  `LeakFree.crips` and `TextClosureLeak.crips`; `lib/Allocator.crips` adds a
  custom `Allocator` contract + `BumpArena` over arena primitives, while a fully
  general allocator-aware collection surface is still incomplete.
- **Concurrency:** structured-task Transfer/Share capture, task view loan
  lifetime until join, and auto-join are modeled in both `model_check.mjs` and
  the exhaustive `ub_check.mjs` ownership/task graph; native task scopes
  auto-join un-awaited tasks and share one runtime task core (`AutoJoin.crips`).
  Runtime tasks now run on a stackful work-stealing worker pool with per-worker
  deques, stealing and joining-worker help (`WorkStealing.crips` under
  `CRIPS_WORKERS=1/2`). `lib/Async.crips` adds generation-tagged/refcounted
  async file/TCP/UDP/DNS job handles on a lazy configurable/dynamic I/O helper
  pool with explicit release/slot reuse, worker-await helping, per-job
  cancellation and timeout start/await wrappers (`AsyncIOCompletes.crips` under
  workers=1/2, I/O workers=1/2/6/8 and ASan leak checks). Native
  `ConcurrencyNet.crips` covers mutex/atomics/int+text channels/cancellation/
  loopback TCP and is leak-clean under ASan. There is still no language-level
  suspend/resume syntax, mid-call interruption of blocking `getaddrinfo`/stdio
  calls, slot-table shrinking, TLA+/Iris model of work stealing/suspension,
  scheduler stress suite, or data-race model checker for synchronization
  primitives; interpreter tasks run eagerly and async TCP/UDP/DNS are
  native-only.
- **Fuzzing breadth:** `tests/fuzz/fuzz.mjs` remains deterministic seeded
  template-based program generation with interpreter differential oracle;
  `tests/fuzz/registry_fuzz.mjs` adds seeded malformed package manifest/lockfile
  parsing and LSP JSON-RPC framing/malformed-JSON fuzzing; `tests/fuzz/ffi_fuzz.mjs`
  adds seeded extern Cell/Arena/Text-channel/shared-weak binding programs
  cross-checked against a JS oracle in native and interpreter. Still uncovered:
  coverage-guided mutations, arbitrary C ABI/struct/pointer FFI misuse, and
  native-backend differential fuzzing for all language constructs.
- **Learnability human gate:** protocol/rubric/task/fixtures exist and the
  fixture passes; no human Python programmer session has been run, so the
  one-hour gate is pending and no pass is claimed.
- **Implementation deviations:** `docs/SEMANTICS.md` §8/current docs track the
  remaining gaps: no raw-pointer/FFI Miri, region checker is pragmatic,
  container/escaped-`any` edge cases use copy semantics, compiler-native generic
  smart-pointer families and allocator-aware built-in collections remain partial,
  HTTPS/TLS + bearer-token write auth + systemd/deployment templates exist for
  the built-in registry but actual public hosted infrastructure/DNS/certificates
  remain operator-owned, and full-language
  direct LLVM lowering is not complete (direct textual LLVM IR backend covers
  the scalar/Text/Float/non-generic-blueprint/List/Outcome/closure core subset
  with records/choices, monomorphized List ops/bounds panics/for-loops,
  Outcome/Problem/`?` Text conversion, first-class closures/lambdas with heap
  capture envs, nested patterns/guards/equality, match/for/Char/Text ops; generic
  user blueprints/Map/Set/Box/Array/Bytes/contracts/FFI/tasks/edit params,
  closure env destruction and mutable captures remain unsupported). Structured
  auto-join, tracked cleanup, stackful work-stealing scheduler, async I/O
  helper pool + generation-safe file/TCP/UDP/DNS job handles, HTTP/HTTPS+token registry, smart-pointer/allocator
  wrappers + `Allocator` contract, native returned-view lowering, concurrency/
  net primitives, generic dynamic dispatch, and edit-through-`any` writeback
  have landed. The self-hosted compiler now has CFG-style if/match/loop/break/
  continue move merging with repeated-iteration loop fixed points, semantic
  unreachable-code rejection, view-origin/NLL alias/field/expression/return/
  closure/closure-field/list checks, refcounted closure environments/destructors,
  locked refcounted mutable captures, record/choice/closure drop-and-clone
  helpers, spawn-env destructors and a persistent per-worker-mutex work-stealing
  task pool verified under ASan/UBSan/TSan, but still lacks exact region schemes,
  cross-iteration view-edit fixed points, full SSA/CFG loop precision, closure
  explicit-return descriptors/closure fields in choices or generic templates,
  constant-true loop termination inference, drop guards for some temporary/
  container-element clones, lock-free scheduler deques, broader macro/generic-
  container/`where` coverage, generic Copy soundness, and composite FFI
  marshalling.

## 5. Reproduce All New Gates

```sh
node tests/ub/model_check.mjs
bash tests/ub/run_ub_check.sh
bash tests/ub/run_adversarial.sh
bash tests/fuzz/run_fuzz.sh --seed 20261224 --count 48
bash tests/fuzz/run_registry_fuzz.sh --seed 20261224 --count 24
bash tests/fuzz/run_ffi_fuzz.sh --seed 20261224 --count 24
bash tests/ub/run_ub_audit.sh
bash tests/learnability/run_learnability.sh
```

For the full existing inventory:

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh
CRIPS_SANITIZE=1 bash tests/run_native_tests.sh
bash tests/sanitize.sh
node tests/lsp_smoke.mjs
bash tests/registry_test.sh
bash tests/registry_http_test.sh
bash tests/registry_https_test.sh
bash tests/registry_auth_test.sh
cargo test --manifest-path compiler/Cargo.toml
bash selfhost/build.sh
bash selfhost/tests/run.sh
SELFHOST_TSAN=1 bash selfhost/tests/run_sanitized.sh
node benchmarks/measure_crips.mjs --runs 7
```
