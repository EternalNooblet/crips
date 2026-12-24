# crips

**crips** is a statically typed, natively compiled systems and general-purpose language built around four terms from the full design plan (`docs/plans/crips-language-plan.md`):

- **Blueprint** — a nominal record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit.
- **Territory** — an inferred lifetime, ownership, and task region (never written in source).

The toolchain implements the plan's safe core: hygienic compile-time macros, local type inference, generics with contracts, exhaustive pattern matching, `Outcome` errors with `?`, hidden-lifetime ownership (`view` / `edit` / `take`), deterministic-cleanup-friendly move semantics (leaks are safe), structured tasks, unsafe blocks and C FFI, plus a formatter, REPL, docs generator, package manifest/lockfile, native compiler and benchmark suite.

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
| `crips build <file-or-pkg> [-o out]` | Compile to a native binary through LLVM (clang) |
| `crips run [--interp] <file-or-pkg> [args...]` | Build and run natively, or interpret with `--interp` |
| `crips test <file-or-pkg>` | Run `(test "name" ...)` forms in the interpreter |
| `crips fmt <file...>` | Canonical formatter (idempotent, comment-preserving) |
| `crips repl` | Persistent declaration REPL on the same parser/checker/evaluator |
| `crips doc <file> [-o out.md]` | Generate API docs including hidden view-region schemes |
| `crips new <dir>` | Create a package (`crips.pkg`, `src/`, `tests/`) |
| `crips bench <file> [--runs N]` | Native benchmark runner (median/mean/min ms) |
| `crips lsp` | Language server (diagnostics, formatting) over stdio |

Packages are directories with a `crips.pkg` manifest; building a package verifies content hashes and writes `crips.lock`.

## Benchmarks against Blood 0.0.22 and Rust 1.100.1

Five identical single-file workloads (same checksums verified) on the same host:

| Workload | crips | Blood | Rust | crips binary | Blood / Rust binary |
|---|---:|---:|---:|---:|---:|
| fib(35) | **22.3 ms** | 27.2 ms | 22.7 ms | **5.6 KB** | 86 KB / 290 KB |
| sieve 10M | 14.9 ms | 18.8 ms | 14.3 ms | **6.8 KB** | 87 KB / 290 KB |
| mandelbrot 1600×1200 | **123.1 ms** | 129.1 ms | 132.8 ms | **6.3 KB** | 86 KB / 290 KB |
| matmul 512³ | **44.4 ms** | 48.8 ms | 44.5 ms | **6.7 KB** | 89 KB / 291 KB |
| text 16 MB | **35.0 ms** | 40.8 ms | 45.6 ms | **6.7 KB** | 87 KB / 290 KB |

Geomean: **1.16× faster than Blood**, **1.07× faster than Rust**; binaries **13.6× smaller than Blood**, **45× smaller than Rust**; clean compile **11.1× faster than Blood**, **26× faster than Rust** (~55–69 ms per workload). Full methodology and raw JSON are in `benchmarks/REPORT.md` and `benchmarks/out/`.

## Repository layout

- `compiler/` — Rust seed compiler for the full language: reader, hygienic macro expander, type/contract checker, ownership checker, interval/range optimizer, interpreter, native C/LLVM backend, formatter, REPL, docs, packages, LSP.
- `selfhost/` — **self-hosted crips compiler written in crips** (`selfhost/compiler.crips`, runtime `selfhost/crips_rt.c`, bootstrap `selfhost/build.sh`). It compiles the core imperative crips subset (canes, typed let/var, if/while/do, lists of Text, core builtins, recursion) and reaches a verified **stage2 = stage3 fixed point**: Rust seed builds stage1, stage1 builds stage2, stage2 builds stage3 from the same source with byte-identical generated C. Core subset only; advanced features still go through the Rust seed compiler.
- `lib/` — standard library sets in crips: `Prelude`, `Math`, `TextUtil`, `Json`, `Result`, `Csv`, `Path`, `Collections`, `Random`, `Http`, `Reader` (the last is a bootstrap S-expression reader/parser/renderer).
- `examples/` — runnable programs (FFI, macros, shapes, stacks, tasks, word count, stdlib demo).
- `tests/` — 16 conformance files (60 tests) and 11 compile-fail ownership/type cases (`tests/run_tests.sh`), plus ASan/UBSan audit (`tests/sanitize.sh`).
- `selfhost/` — crips-written self-hosted compiler fixed point (`bash selfhost/build.sh`) and notes.
- `benchmarks/` — identical Rust, Blood and crips workloads plus harness, raw results and `REPORT.md`.
- `docs/` — language plan (`docs/plans/crips-language-plan.md`), `GUIDE.md`, `CONFORMANCE.md`, `ARCHITECTURE.md`.

## Current limitations (v0.1)

- Automatic deterministic drop lowering for heap-owning values is not yet emitted in the native backend; memory leaks are safe by design, and checked ownership prevents use-after-free.
- Dynamic dispatch `(any Contract)` boxes the concrete value on coercion; edit-through-Any mutations do not write back to the original (view-only dynamic methods are the intended use). Generic implementations are not dynamically dispatched.
- Structured task scoping does not auto-join un-awaited tasks at scope exit; explicit `spawn`/`await` works in both interpreter and native builds (native uses threads).
- Package dependencies are manifest/locked by content hash; remote registry resolution is not yet implemented.
- The full-feature compiler (blueprints/choices, matching, contracts, generics, macros, closures, tasks, FFI, borrow checking) is still the Rust seed. The crips-written self-hosted compiler covers the core imperative subset and reaches a stage2/stage3 fixed point; migrating advanced passes to it is next.
- Native backend emits C11 compiled by clang/LLVM rather than textual LLVM IR directly.

## Verification

```sh
bash tests/run_tests.sh     # 60 conformance tests + 11 compile-fail cases (71 total)
bash tests/sanitize.sh      # ASan + UBSan native audit of examples (leaks disabled; leaks are safe)
bash selfhost/build.sh      # Rust seed -> stage1 -> stage2 -> stage3 fixed point
node benchmarks/measure_crips.mjs --runs 7
cd compiler && cargo test   # 10 formatter unit tests
```
