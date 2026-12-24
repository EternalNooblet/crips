# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms from the full design plan (`docs/plans/crips-language-plan.md`):

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region (never written in source).

The toolchain implements the plan's safe core: hygienic compile-time macros, local type inference, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime ownership (`view` / `edit` / `take`), deterministic `Release`/container cleanup with allocation-tracked Text/closure/temporary reclamation, `Copy` blueprints, structured tasks with scope auto-join, concrete + generic dynamic dispatch with edit-through-`any` writeback, unsafe blocks and C FFI, runtime mutex/rwlock/atomics/cancellation/channels/TCP wrappers, a content-addressed package registry, a richer LSP, formatter, REPL, docs/doc-tests, native compiler, verification/fuzz/model-check fixtures and benchmark suite.

## Quick start

```sh
cd compiler && cargo build --release && cd ..
./compiler/target/release/crips run examples/hello.crips
./compiler/target/release/crips run examples/bank.crips
bash tests/run_tests.sh
```

```scheme
(set Hello
  (export main)
  (cane main () -> ()
    (println (format "hello crisps ~a" (+ 40 2)))))
```

## Commands

| Command | Purpose |
|---|---|
| `crips check <file-or-pkg>` | Type, contract, exhaustiveness and ownership/territory checks |
| `crips build <file-or-pkg> [-o out] [--backend c\|llvm] [--emit-llvm-ir out.ll]` | Compile to a native binary through LLVM (clang); `--backend llvm` uses the direct LLVM IR emitter for the scalar/Text/Float core subset, `--emit-llvm-ir` exports textual LLVM IR |
| `crips run [--interp] <file-or-pkg> [args...]` | Build and run natively, or interpret with `--interp` |
| `crips test <file-or-pkg>` | Run `(test "name" ...)` forms in the interpreter |
| `crips fmt <file...>` | Canonical formatter (idempotent, comment-preserving) |
| `crips repl` | Persistent declaration REPL on the same parser/checker/evaluator |
| `crips doc <file> [-o out.md]` | Generate API docs including hidden view-region schemes |
| `crips doc --check/--test <doc.md>` | Extract and compile-test fenced examples |
| `crips new <dir>` | Create a package (`crips.pkg`, `src/`, `tests/`) |
| `crips bench <file> [--runs N]` | Native benchmark runner (median/mean/min ms) |
| `crips profile <file> [--runs N]` | Native timing + binary size/section profile |
| `crips publish <pkg-dir> [--registry DIR\|URL]` | Publish content-addressed package to a directory, file:// or http:// registry |
| `crips install <name[@version]> [--registry DIR\|URL]` | Install package + transitive deps into `.crips/vendor` with lockfile/hash checks |
| `crips add <name[@version>] [--registry DIR\|URL]` | Add dependency to `crips.pkg` and install it |
| `crips search [query] [--registry DIR\|URL]` | Search registry metadata |
| `crips serve-registry [dir] [--port N] [--tls-cert cert.pem --tls-key key.pem] [--token TOKEN]` | Serve a content-addressed registry over HTTP/HTTPS with optional bearer-token write auth (`--token`/`CRIPS_SERVE_TOKEN`; clients send `CRIPS_REGISTRY_TOKEN`) |
| `crips lsp` | Stdio LSP: diagnostics, formatting, hover, definition, references, rename, symbols, completion |

Packages are directories with a `crips.pkg` manifest; building a package verifies content hashes and writes `crips.lock`. Vendored dependencies resolve through `lib/`, `src/`, or `sets/` directories.

## Benchmarks against Blood 0.0.22 and Rust 1.100.1

Five identical single-file workloads (same checksums verified) on the same host:

| Workload | crips | Blood | Rust | crips binary | Blood / Rust binary |
|---|---:|---:|---:|---:|---:|
| fib(35) | 24.3 ms | 27.2 ms | 22.7 ms | **6.4 KB** | 86 KB / 290 KB |
| sieve 10M | **14.7 ms** | 18.8 ms | 14.3 ms | **7.5 KB** | 87 KB / 290 KB |
| mandelbrot 1600×1200 | **123.8 ms** | 129.1 ms | 132.8 ms | **7.1 KB** | 86 KB / 290 KB |
| matmul 512³ | **46.5 ms** | 48.8 ms | 44.5 ms | **8.4 KB** | 89 KB / 291 KB |
| text 16 MB | **35.6 ms** | 40.8 ms | 45.6 ms | **7.6 KB** | 87 KB / 290 KB |

Geomean: **1.12× faster than Blood**, **1.04× faster than Rust**; binaries **11.8× smaller than Blood**, **39.2× smaller than Rust**; clean compile **9.5× faster than Blood**, **22.4× faster than Rust** (~63–91 ms per workload). Full methodology and raw JSON are in `benchmarks/REPORT.md` and `benchmarks/out/`.

## Repository layout

- `compiler/` — Rust seed compiler for the full language: reader, hygienic macro expander, type/contract checker, ownership checker, interval/range optimizer, interpreter, native C/LLVM backend, formatter, REPL, docs/doc-tests, package registry, profiler, LSP.
- `selfhost/` — **self-hosted crips compiler written in crips** (`selfhost/compiler.crips`, runtime `selfhost/crips_rt.c`, bootstrap `selfhost/build.sh`). It compiles a growing subset — sets/exports/imports and aliases, consts, records/choices and pattern matching, `for`/`loop`/`break`/`continue`, floats, generic runtime lists, prelude `Outcome`/`Maybe`/`Problem`/`Ordering` with `?` and `problem`/`with-context`, generic blueprints/canes with monomorphization, contract default methods and `where` helper dispatch, generic implementations over blueprint families, macros/quasiquote with hygienic binder renaming and fuel/depth limits, first-class closures/lambdas with refcounted environments/destructors and locked refcounted mutable captures, FFI/extern/unsafe, inline `spawn`/`await` on a persistent work-stealing worker pool with per-worker-mutex deques and joined auto-join cleanup, untyped empty-list inference, static Copy classification, CFG-style if/match/loop/break/continue move merging with repeated-iteration loop fixed-point analysis, semantic terminator detection and unreachable-code rejection, use-after-move/double-move/take-view checks, view-origin propagation through aliases/expressions/constructors/stored fields/returns/closures/closure fields/lists with path-aware NLL view/edit conflicts, generated record/choice/closure drop-and-clone helpers and spawn-env destructors, runtime tracked cleanup + `CRIPS_SANITIZE=1`/`xthread` support, and a basic static checker — and reaches a verified **stage2 = stage3 fixed point** (`selfhost/tests/run.sh`: 24 run + 48 rejected; all repository examples compile/run). Remaining selfhost gaps: exact region schemes/lifetime parameters, cross-iteration view-edit fixed points, full SSA/CFG block-precision loop analysis, closure explicit-return origin descriptors and closures in choice/generic fields, constant-true loop termination inference, drop guards for some expression temporaries/container elements, lock-free scheduler deques (currently per-worker mutex + global wakeup mutex), broader macro/generic-container/`where` coverage, generic Copy soundness, and composite FFI marshalling.
- `lib/` — standard library sets in crips: `Prelude`, `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`, `Unicode`, `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`, `Bitset`, `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Concurrency`, `Async`, `SmartPointers`, `Allocator`, `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader` (28 sets total, including Prelude).
- `examples/` — runnable programs (FFI, macros, shapes, stacks, tasks, word count, stdlib demo).
- `tests/` — 35 conformance files (127 tests) + 13 compile-fail ownership/type/copy/release cases (`tests/run_tests.sh`), 11 native semantic fixtures (`tests/run_native_tests.sh`), ASan/UBSan/leak audit (`tests/sanitize.sh`), direct LLVM backend tests (`tests/direct_llvm_test.sh`), FFI binding fuzzer (`tests/fuzz/run_ffi_fuzz.sh`), extended UB/fuzz/learnability/LSP/registry HTTP+HTTPS/auth scripts.
- `selfhost/` — crips-written self-hosted compiler fixed point (`bash selfhost/build.sh`) and notes.
- `benchmarks/` — identical Rust, Blood and crips workloads plus harness, raw results and `REPORT.md`.
- `docs/` — language plan (`docs/plans/crips-language-plan.md`), fresh-session handoff (`docs/HANDOFF.md`), `GUIDE.md`, `CONFORMANCE.md`, `ARCHITECTURE.md`, `SEMANTICS.md`, `LEARNABILITY.md`, `REGISTRY_HOSTING.md`, `VERIFICATION.md`.
- `deploy/` — deployment artifacts including `crips-registry.service` systemd unit for HTTPS/token-protected registry hosting.

## Current limitations (v0.2)

- Deterministic `Release`/List/Bytes/Box cleanup and move guards are emitted natively; traced allocations (Text, temporary lists/bytes/boxes/Any handles/tasks) and closure environments with capture destructors are reclaimed at runtime exit, while interpreter cleanup mirrors observable `Release`. Residual temporary lifetimes are exit-scoped rather than fully territory-scoped.
- Dynamic dispatch `(any Contract)` boxes concrete values on coercion, supports concrete + generic impls, and edit-through-`any` writes back to direct mutable origins; returned/escaped origins are cleared to copy semantics. Immutable origins get a defensive copy.
- Structured scopes auto-join un-awaited tasks; runtime uses a stackful work-stealing worker pool (persistent workers, per-worker deques, stealing, joining workers help execute queued tasks) with shared task cores plus FFI-backed mutex/rwlock/atomic/cancellation/channel/TCP/UDP primitives. `lib/Async.crips` adds a lazy I/O helper pool (configurable via `CRIPS_IO_WORKERS` 1–16, default 4, dynamic growth up to 16) with generation-tagged, refcounted async job slots for text file/TCP/UDP/DNS, explicit `job-release!` slot reuse and stale-handle rejection, polling/await/error/result accessors, per-job cancellation and timeout start/await wrappers, and worker-await helping (avoids worker starvation under `CRIPS_WORKERS=1`); language-level suspend/resume syntax, mid-call interruption of blocking `getaddrinfo`/stdio, and slot-table shrinking remain future work.
- Package dependencies are content-addressed and locked; directory, `file://`, `http://`, and `https://` registry publish/install/add/search works with the built-in `crips serve-registry` HTTP/HTTPS server (OpenSSL TLS, certificate verification, optional `CRIPS_CAFILE`, bearer-token write auth via `--token`/`CRIPS_SERVE_TOKEN` and `CRIPS_REGISTRY_TOKEN`) and hash verification. Deployment guidance/systemd unit live in `docs/REGISTRY_HOSTING.md` and `deploy/crips-registry.service`; actual public hosting/DNS/certificates remain operator-owned infrastructure.
- Smart-pointer and arena wrappers (`CellInt`, `RefCellInt`, `RcInt`, `ArcInt`, `WeakInt`, `ArenaInt`) exist in `lib/SmartPointers.crips` with native/interpreter runtime primitives (including weak downgrade/upgrade/liveness) and copy-safe handles; `lib/Allocator.crips` adds an `Allocator` contract with a `BumpArena` implementation and arena primitives. Compiler-native generic container families (`Rc`/`Arc`/`Cell`/`RefCell`) and allocator-aware built-in collections remain incomplete. `Io`/`Net`/`Concurrency` provide text/HTTP parsing, file, synchronization, channel and TCP helpers.
- Advanced self-hosting remains in progress beyond the verified bootstrap fixed point: CFG move merging with repeated-iteration loop fixed points and semantic terminator/unreachable rejection, view-origin/NLL alias/field/return/closure/closure-field tracking, refcounted closure environments/destructors, locked shared mutable captures, record/choice/closure drop-and-clone helpers, spawn-env destructors, and a persistent per-worker-mutex work-stealing task pool (ASan/UBSan/TSan clean) are implemented, while exact region schemes, cross-iteration view-edit fixed points, closure explicit-return origin descriptors/closures in choice fields, constant-true loop termination, some temporary/container drop guards, lock-free deques, broader macro/generic-container/`where` coverage, generic Copy soundness and composite FFI marshalling remain on the Rust seed.
- Native backend primarily emits C11 compiled by clang/LLVM; `--backend llvm` is a direct textual LLVM IR backend for the scalar/Text/Float/non-generic-blueprint/List/Outcome/closure core subset (checked arithmetic, F64/F32 arithmetic/comparisons/formatting, `match` on Bool/Int/records/choices with nested patterns/guards/equality, monomorphized `List<T>` operations/bounds panics/`for`-over-list, `Outcome`/`Problem`/`?` with Text conversion, first-class closures/lambdas with heap capture envs and higher-order/stored/returned closures, `for` ranges, Char/Text operations, loops, printing, assertions; `examples/hello.crips` builds/runs) with clang assembling the IR. Generic user blueprints, Map/Set/Box/Array/Bytes, contracts, externs, tasks, edit params, closure env destruction, and full-language direct LLVM lowering remain future work.
- Soundness is documented (`docs/SEMANTICS.md`) with a bounded executable model, fuzzing, UB audit and learnability fixtures; mechanized proof and a human one-hour learnability session remain open.

## Verification

```sh
bash tests/run_tests.sh              # 35 files / 127 tests + 13 compile-fail = 140 passing
bash tests/run_native_tests.sh       # 11 native semantic fixtures, leak detection active (also with CRIPS_SANITIZE=1)
bash tests/sanitize.sh               # ASan + UBSan + leak detection native audit
bash tests/direct_llvm_test.sh       # direct textual LLVM IR backend smoke/overflow checks
bash tests/ub/run_ub_audit.sh        # sanitized + panic + compile-fail checks
bash tests/fuzz/run_fuzz.sh          # deterministic differential fuzzing
bash tests/fuzz/run_ffi_fuzz.sh      # native + interpreter FFI binding fuzzing
bash tests/learnability/run_learnability.sh
node tests/lsp_smoke.mjs
bash tests/registry_test.sh          # local registry publish/install/add/search/vendor resolution
bash tests/registry_http_test.sh     # HTTP registry server + remote publish/search/add/run
bash tests/registry_https_test.sh    # HTTPS/TLS registry server + certificate verification test
bash tests/registry_auth_test.sh     # bearer-token write auth + public read registry test
bash selfhost/build.sh               # Rust seed -> stage1 -> stage2 -> stage3 fixed point (~30.1 s self-compile)
bash selfhost/tests/run.sh           # selfhost valid/reject tests (24 run, 48 rejected)
bash selfhost/tests/run_sanitized.sh # selfhost ASan/UBSan leak tests (SELFHOST_TSAN=1 optional TSan)
node benchmarks/measure_crips.mjs --runs 7
cd compiler && cargo test            # 10 formatter unit tests
```
