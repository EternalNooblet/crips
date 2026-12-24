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
- **Native backend** emits unboxed monomorphized C with checked arithmetic/division/bounds, match lowering, closures with env structs, generic cane/impl monomorphization, static and dynamic contract dispatch, extern FFI declarations, bytes/list/box helpers, and pthread-based spawn/await tasks. clang/LLVM performs optimization, bounds-check elimination, inlining and vectorization.
- **Range analysis** (`range.rs`) computes intervals over mutable locals, loop guards, monotone counters and accumulators to elide provably-safe overflow checks; unproven operations retain checked semantics. It also enables vectorization of the text loop and full bounds-check elimination in loops.
- **Optimizations** also include fused checked multiply-add and checked unsigned self-tail accumulator lowering (semantics-preserving because unsigned addends are non-negative).

## Verification

- `tests/run_tests.sh` runs 60 interpreter conformance tests and 11 compile-fail ownership/type tests (71/71 passing).
- `tests/sanitize.sh` builds and runs 8 native examples with AddressSanitizer + UBSan (leaks disabled; leaks are safe) — all clean.
- **Self-hosted bootstrap:** `selfhost/compiler.crips` (compiler written in crips) compiles its own source through stage1 → stage2 → stage3 with byte-identical stage2/stage3 C output (`bash selfhost/build.sh`, fixed point verified, ~0.74 s self-compile). The S-expression reader is also in crips at `lib/Reader.crips`.
- `benchmarks/measure_crips.mjs` verifies identical checksums on five workloads and compares against recorded Blood/Rust baselines.
- `cargo test` runs 10 formatter unit tests (including idempotency and comment preservation).

## External critic

Blind critic round 2 (anonymized dossiers, no labels) picked crips over Blood and Rust, citing runtime/binary/compile dominance plus safety/tooling; the named remaining gap is production credibility (external users, independent audit, hosted registry). A self-hosted bootstrap compiler fixed point has landed since that round; full-feature self-hosting is still in progress.

## Known limitations

- Automatic deterministic resource release (drop elaboration) is not emitted by the native backend yet; leaks are safe by design and ownership still prevents memory unsafety.
- Dynamic dispatch through `(any Contract)` boxes the concrete value at coercion; edit-through-Any mutations do not write back to the original (view-only dynamic methods are the intended use).
- Generic implementations are not dynamically dispatched (only concrete impls participate in native Any switches; interpreter resolves by runtime type).
- Structured task scoping does not yet auto-join un-awaited tasks at scope exit; `crips test`/interpreter runs tasks eagerly.
- Packages lock content hashes and support local sets; a remote registry is not implemented.
- The backend targets C11 + clang/LLVM rather than emitting LLVM IR text directly.
