# crips compiler architecture

The compiler is a Rust crate at `compiler/` (no external crates).

## Pipeline

```
source (.crips)
  → sexpr.rs      reader: S-expressions, spans, strings/bytes/chars, comments
  → expand.rs     hygienic pure macro expander (fuel-limited sandbox, alpha-renaming)
  → ast.rs        AST + type expressions + declaration parser
  → check.rs      sets/imports, local type inference, blueprints/choices, generics,
                  contracts, static + dynamic dispatch, exhaustiveness, `?`/Outcome,
                  unsafe context checks, transfer/share checks
  → borrow.rs     territories: moves, edit exclusivity, stored-view liveness,
                  view-escape/region-scheme inference, task capture rules
  → interp.rs     tree-walking interpreter (same typed AST/resolution tables)
  → codegen.rs    native lowering to C11 (compiled by clang/LLVM -O3 -flto)
  → runtime.c     tiny runtime: strings, bytes, checked arithmetic traps, threads
```

Supporting modules: `range.rs` (interval/overflow-elision analysis), `fmt.rs` (canonical formatter), `tools.rs` (REPL, docs, packages/lockfiles, bench, SHA-256), `lsp.rs` (stdio JSON-RPC language server), `loader.rs` (set/import resolution and embedded Prelude).

## Language implementation highlights

- **Reader** supports signed/unsigned literals with suffixes, hex/bin/oct, floats, chars (`#\a`), UTF-8 text with escapes, byte strings, quote sugar for macros.
- **Macros** are compile-time pure functions over syntax with quotation/quasiquotation and automatic binder hygiene; fuel limit 100k steps and expansion depth 128.
- **Types** include records, choices, generic blueprints with defaults (`Outcome T (E Problem)`), parameter modes (`view`/`edit`/`take`), first-class cane types, `(any Contract)`, `(Task T)`, ranges, Lists, Box, and primitive widths.
- **Inference** is unification-based per body; public signatures are explicit; numeric literals adapt to expected widths and overflow-range check.
- **Contracts** support concrete and generic implementations with `where` bounds, default methods, static monomorphized dispatch, bound-method dispatch inside generics, and dynamic dispatch via `(any Contract)` (interpreter and native tag-switch).
- **Exhaustiveness** checks choices, booleans, nested records/choices, or-patterns, and unreachable arms.
- **Ownership/territories** tracks moves (take params, constructors, returns, put! reinitialisation), exclusive edits, shared stored views with last-use (non-lexical) expiry, view-return dependencies and escape rejection, plus Transfer/Share capture validation for `spawn`.
- **Interpreter** shares the resolved side tables (`expr_ty`, `resolved`, `call_modes`, `call_impls`) so semantics match compiled code; used for `test`, `run --interp`, and the REPL.
- **Native backend** emits unboxed monomorphized C with checked arithmetic/division/bounds, match lowering, closures with env structs, generic cane/impl monomorphization, static and dynamic contract dispatch (concrete + generic impls, edit-through-`any` writeback), extern FFI declarations, bytes/list/box helpers, deterministic `Release`/List/Bytes/Box cleanup guards, and pthread-based spawn/await tasks with structured auto-join. clang/LLVM performs optimization, bounds-check elimination, inlining and vectorization.
- **Range analysis** (`range.rs`) computes intervals over mutable locals, loop guards, monotone counters and accumulators to elide provably-safe overflow checks; unproven operations retain checked semantics. It also enables vectorization of the text loop and full bounds-check elimination in loops.
- **Optimizations** also include fused checked multiply-add and checked unsigned self-tail accumulator lowering (semantics-preserving because unsigned addends are non-negative).

## Verification

- `tests/run_tests.sh` runs 127 interpreter conformance tests across 35 files and 13 compile-fail ownership/type cases (140/140 passing).
- `tests/run_native_tests.sh` runs 11 native semantic fixtures (dynamic dispatch/generic canes, `Release` drop order, task auto-join, `Copy`, leak-free container/Release cleanup, Text/closure cleanup, concurrency/channels/TCP, smart pointers/arena, stackful work-stealing nested tasks, allocator contract/arena, async file/TCP jobs with worker-await helping), all with leak detection enabled; passes with `CRIPS_SANITIZE=1`.
- `tests/sanitize.sh` builds and runs 8 native examples with AddressSanitizer + UBSan + leak detection — all clean.
- `tests/ub/run_ub_audit.sh` runs 13 sanitized programs, 4 expected panic paths and 5 compile-fail cases; `tests/fuzz/run_fuzz.sh` runs deterministic differential fuzzing; `tests/learnability/run_learnability.sh` checks the beginner fixture/diagnostics; `node tests/lsp_smoke.mjs` checks the LSP stdio surface; `bash tests/registry_test.sh` exercises publish/install/add/search.
- `docs/SEMANTICS.md` documents operational semantics + proof sketch and `tests/ub/model_check.mjs` executes a bounded safe-core ownership/task model (mechanized proof still open).
- **Self-hosted bootstrap:** `selfhost/compiler.crips` (compiler written in crips) compiles a growing subset — sets/imports, consts, records/choices and pattern matching, for/loop/break, floats, generic runtime lists, prelude Outcome/Maybe/Problem/Ordering with `?` and problem/with-context, generic blueprints/canes monomorphization, contract default methods and where helper dispatch, generic implementations over blueprint families, macros/quasiquote with hygienic binder renaming and fuel/depth limits, first-class closures/lambdas with refcounted environments/destructors and locked refcounted mutable captures, FFI/extern/unsafe, inline spawn/await on a persistent work-stealing task pool with per-worker-mutex deques, untyped empty-list inference, static Copy classification, CFG-style if/match/loop/break/continue move merging with repeated-iteration loop fixed points, semantic terminator detection/unreachable-code rejection, view-origin propagation through aliases/expressions/constructors/stored fields/returns/closures/closure fields/lists with path-aware NLL conflicts, record/choice/closure drop-and-clone helpers, spawn-env destructors, runtime tracked cleanup + ASan/UBSan/TSan switches, and basic static checking — through stage1 → stage2 → stage3 with byte-identical stage2/stage3 C output (`bash selfhost/build.sh`, fixed point verified, ~30.1 s self-compile; `bash selfhost/tests/run.sh` passes 24 programs and rejects 48 invalid cases; `run_sanitized.sh` passes ASan/UBSan leak and optional TSan tests; all repository examples compile/run). The S-expression reader is also in crips at `lib/Reader.crips`. Exact region schemes/lifetime parameters, cross-iteration view-edit fixed points, full SSA/CFG loop precision, closure explicit-return origin descriptors/closure fields in choices/generic templates, constant-true loop Never inference, some temporary/container drop guards, lock-free deques, broader macro/generic-container/`where` coverage, generic Copy soundness and composite FFI marshalling remain on the Rust seed.
- `benchmarks/measure_crips.mjs` verifies identical checksums on five workloads and compares against recorded Blood/Rust baselines.
- `cargo test` runs 10 formatter unit tests (including idempotency and comment preservation).

## External critic

Blind critic round 2 (anonymized dossiers, no labels) picked crips over Blood and Rust, citing runtime/binary/compile dominance plus safety/tooling; the named remaining gap is production credibility (external users, independent audit, hosted registry). A self-hosted bootstrap compiler fixed point has landed since that round; full-feature self-hosting is still in progress.

## Known limitations

- Deterministic `Release` and List/Bytes/Box cleanup are emitted in native code and mirrored for observable interpreter `Release` effects; an allocation registry reclaims remaining Text/temporary allocations and closure environments (with capture destructors) at runtime exit. Immediate per-scope drop of Text/closure temporaries and arena allocators remain future work.
- Dynamic dispatch through `(any Contract)` boxes concrete values at coercion; edit-through-`any` writes back for direct mutable places and clears writeback origin on returns/closure captures (escaped container handles fall back to copy semantics). Generic impls are dynamically dispatched by compile-time candidate enumeration.
- Structured task scopes auto-join un-awaited tasks and share a runtime task core; runtime uses a stackful work-stealing worker pool with mutex/rwlock/atomics/cancellation/channels/TCP/UDP FFI primitives (`lib/Concurrency.crips`/`lib/Async.crips`) plus a lazy I/O helper pool (`CRIPS_IO_WORKERS` 1–16, dynamic growth to 16) and generation-tagged refcounted async file/TCP/UDP/DNS job handles with explicit release/slot reuse, cancellation/timeout wrappers, and worker-await helping, while language-level suspend/resume, mid-call interruption of blocking `getaddrinfo`/stdio calls, and slot-table shrinking are still future work.
- Content-addressed package registry supports directories/`file://`/`http://`/`https://` via built-in `serve-registry` (including `--tls-cert`/`--tls-key` OpenSSL TLS and verified HTTPS clients) and transitively vendors dependencies with lockfile hash verification; hosted public registry infrastructure is not implemented.
- The default backend targets C11 + clang/LLVM (with optional textual LLVM IR export via `--emit-llvm-ir`); `--backend llvm` adds a direct textual LLVM IR backend for the scalar/Text/Float/non-generic-blueprint/List/Outcome/closure core subset (checked arithmetic, F64/F32 arithmetic/comparisons/formatting, `match` on Bool/Int/records/choices with nested patterns/guards/equality, monomorphized `List<T>` push/at/set/pop/clone/equality/for-loops and bounds panics, `Outcome`/`Problem`/`?` with Text conversion, first-class closures/lambdas with heap capture envs and higher-order/stored/returned closures, `for` ranges, Char/Text operations, recursion, loops, printing, assertions; `examples/hello.crips` builds/runs), while generic user blueprints, Map/Set/Box/Array/Bytes, contracts, externs, tasks, edit params, closure env destruction and full-language direct LLVM lowering are still future work.
- `lib/Allocator.crips` provides a custom `Allocator` contract with a `BumpArena` implementation backed by arena runtime primitives; built-in allocator-aware collections remain incomplete.
- Full self-hosting remains in progress: the crips-written compiler covers an expanding subset with a verified fixed point; advanced language features still go through the Rust seed compiler.
