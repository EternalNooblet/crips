# crips — Language Plan

**Status:** design baseline + implementation status  
**Date:** 2026-12-25

> **Documentation roles:** `docs/SPEC.md` is the authoritative description of
> what is implemented today; `docs/ARCHITECTURE.md` records compiler/runtime
> internals, the safety argument, assumptions, and verification evidence. This
> document contains the long-term design baseline plus current status and
> remaining work. Sections 4–13 below remain the long-term design baseline;
> where they describe features not yet implemented (or implemented with limits),
> `docs/SPEC.md` §17 and §0 below win.

## 0. Current status

The current snapshot contains two compilers: the crips-written compiler in
`compiler/` (the primary native compiler and self-hosting target) and the Rust
compiler in `compiler-rust/` (the bootstrap stage0, reference implementation,
and the only implementation of the tree-walking interpreter). Self-hosting has
reached a byte-identical fixed point, and the committed benchmark artifacts
meet the speed/size requirement. The crips-written compiler implements a broad
subset of the seed surface, but full semantic, diagnostic, macro, CTFE, and
interpreter parity is not yet implemented or demonstrated; remaining work is
listed below. This is not a complete mechanized 1.0 soundness proof.

### What exists now

- **Compiler (Rust seed):** S-expression reader, definition-site hygienic pure macro expander with fuel/depth limits, set/import/re-export resolver, local type inference, blueprints/records/choices/generics with defaults, field/case visibility and per-blueprint constructor/field namespaces, exhaustiveness checking, front-end infinite-layout cycle diagnostics, contracts with associated types/projections, orphan/local + generic-overlap coherence, deterministic ambiguity-aware method resolution/`Contract::method` qualification, static and dynamic `(any Contract Type* (associated ...))` dispatch with matched contract/associated arguments and edit-through-`any` writeback, Prelude `Copy`/`Release`/`Transfer`/`Share`/`Error-From` contracts with field validation/gated unsafe markers/generic bound checks, custom `Error-From` conversion in `?` for both backends, compiler-native safe Mutex/RwLock/guards and task cancellation tokens with `await-checked`, `(Task T)` annotations, unsafe blocks, first-class generic canes, and a place/loan/CFG ownership checker with budget-free worklist fixed points, NLL last-use, path-aware moves/edits, stored/closure/helper view validation, contract-scheme refinement, guard-view invalidation, and Task `Transfer`/`Share` capture checks including `put!`-only captures. `const`/`static` initializers are validated/evaluated at compile time with dependency/cycle diagnostics, deterministic topological eager init, and reverse exit drops. Known remaining limits are listed in `docs/SPEC.md` §17 and below.
- **Execution:** tree-walking interpreter shared with the compiler's typed tables (`crips test`, `run --interp`) and a native backend lowering through clang/LLVM. Native supports closures with refcounted environments and shared locked mutable-capture cells, monomorphized generics, fixed-size generic `Array<T,N>`, insertion-ordered bucketed `Map`/`Set`, 128/256-bit SIMD (float-only sqrt/fma, compile-time lane checks where constant), structured inline `asm` operand constraints/clobbers (`%N`, `%%`), static + dynamic contract dispatch, edit-through-`any` writeback, stackful work-stealing `spawn`/`await` tasks with auto-join, task cancellation tokens with parent-link propagation and async-job owner-token cancellation, safe Mutex/RwLock guards/scoped APIs with cooperative contended lock yielding, a dedicated blocking pool, cancellation-aware async file/TCP/UDP helpers and an owned joined DNS resolver pool (`CRIPS_DNS_WORKERS` default 4/max 16; abandoned requests reaped; no detached helpers; OS `getaddrinfo` uninterruptible), deterministic `Release` lowering plus List/Bytes/Box/Array/container/lock-guard cleanup, eager static init/reverse exit drops, allocation-tracked Text/temporary/closure environment cleanup at runtime cleanup, checked width-aware arithmetic/shifts/abs/conversions/IEEE float semantics, sanitizer flags (`--sanitize[=SPEC]` / `CRIPS_SANITIZE`), and text/bytes/list/read/write/parse builtins. Range analysis elides provably safe overflow checks; checked multiply-add fusion; checked unsigned self-tail accumulator lowering.
- **Crips-written compiler (`compiler/`) — primary compiler, fixed point reached, broad port still incomplete:** `compiler/compiler.crips` emits C11 with the embedded runtime (`compiler/crips_rt.c` and `compiler/crips_rt_async.c`), compiles itself, and `compiler/build.sh` verifies stage2 = stage3 byte-identically. It implements sets/imports/exports and aliases, blueprints/choices, generics, contracts/associated types/projections, coherence checks, dynamic `any`, `Error-From`, closures/mutable captures, tasks and cancellation, async/concurrency/I/O, locks/guards, const/static validation and ordering, macros, SIMD, inline asm, smart pointers, collections, and all 29 standard-library sets. It is **not** yet a full seed-parity replacement: tokens carry no source locations and diagnostics are mostly panic strings; its token-based checker/borrow analysis is not equivalent to the seed's typed checker and skips safety analysis for functions over 3000 tokens or programs over 30000 tokens; macro expansion is a fixed subset with incomplete hygiene; const/static checks are token validation plus runtime startup initialization rather than true CTFE; it has no interpreter (`--interp` is ignored); and some temporaries are reclaimed only at runtime exit. These gaps and the parity evidence gaps are listed under remaining work.
- **Standard library:** Prelude plus 29 crips sets (30 `.crips` files total): `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`, `Unicode`, `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`, `Bitset`, `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Concurrency`, `Async`, `SmartPointers`, `Allocator`, `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader`, `Strings`, `Parallel`. Prelude declares `Release`, `Copy`, marker `Transfer`/`Share`, generic `Iterator T`, and `(Error-From Target)` with `Text`/`Cancelled`→`Problem` impls, plus `CancellationToken`/`Cancelled`/token builtins. `Concurrency` re-exports Prelude cancellation APIs and wraps legacy runtime mutex/rwlock/atomics/channels/TCP primitives plus condvars/barriers/explicit orderings; compiler-native safe Mutex/RwLock/guard/scoped APIs are implemented in the compiler front ends. `Async` exposes generation-tagged/refcounted async file/TCP/UDP/DNS handles over a lazy I/O helper pool; `SmartPointers` wraps `CellInt`/`RefCellInt`/`RcInt`/`ArcInt`/`WeakInt`/`ArenaInt`; `Allocator` provides a custom `Allocator` contract with a `BumpArena` and `BumpList` (contract/arena wrapper, not a general allocator ABI); `Strings`/`Parallel` add text helpers/builders and task-parallel list helpers.
- **Tests:** conformance suite (`73` files, `253` tests), compile-fail type/contract/coherence/visibility/Error-From/transfer-share/guard/cancellation/hygiene/const-static/layout/task/borrow/arithmetic/builtin cases (`129`), native semantic fixtures (`45` files; default ASan+UBSan `127 passed` including `41` `native_fail` cases in native+interpreter = `82` checks, plus `17` worker/pool/CancellationStress/AsyncCancelStress reruns not counted in the pass total), TSan mode `127 passed`, crips-compiler suite (`23` valid/conformance runs, `20` conformance files, all `129` `tests/compile_fail` plus `48` compiler-local rejected programs = `177` rejected), and fixed point verified. Coverage caveats: the self-hosted conformance run uses `20` of the `73` conformance files; the parity harness checks all conformance files, but its `lib` category only imports each library set without calling APIs, and rejection checks match expected substrings rather than full diagnostics. The default test scripts select `build/cripsc2` when present, whose `--interp` runs natively, so interpreter coverage requires explicitly selecting the Rust seed. Detailed evidence is in `docs/ARCHITECTURE.md` §6; remaining coverage/work gaps are below.
- **Performance (hard requirement):** crips must beat Blood and Rust on speed and binary size. Committed current-main benchmark artifacts built with the self-hosted compiler (`benchmarks/REPORT.md`, `benchmarks/out/*`; 7-run baseline inputs) show geomean `1.380x` faster than Blood 0.0.22 and `1.273x` faster than Rust 1.100.1; stripped binaries `12.53x` / `41.73x` smaller; clean compile `6.88x` / `16.14x` faster. Per-workload medians: `fib` 20.54 ms/6,128 B, `sieve` 11.90 ms/7,160 B, `mandelbrot` 122.77 ms/6,904 B, `matmul` 22.68 ms/7,800 B, `text` 38.50 ms/6,912 B. All five workloads beat both baselines with identical checksums. The report records the compiler/baseline flags, including crips' explicit `-march=native` versus baselines without extra CPU flags.

### Verified baseline

Recorded baseline (the full seed runs were last recorded in
`docs/ARCHITECTURE.md` §6; self-hosted fixed point and benchmarks were refreshed
on 2026-12-25). This documentation update did not rerun the suites. The test
scripts choose `build/cripsc2` first when present, so interpreter/native checks
must set `CRIPS_BIN` to the Rust seed explicitly.

- Seed conformance: `73/73` files ok, `253` tests passed, `0` failed;
  compile-fail `129/129` cases passed; `TOTAL: 382 passed, 0 failed`.
- Seed native fixtures: `native sanitizer: address,undefined`; `native
  conformance: 127 passed, 0 failed` (`45` fixture files plus `41` `native_fail`
  cases run in both native and interpreter modes = `82` checks; the `17` extra
  output-checked reruns of `WorkStealing`/`AsyncIOCompletes`/
  `CancellationNative`/`CancellationAsync`/`MutexRwLockNative`/`MutexCoopNative`/
  `CancellationStress`/`AsyncCancelStress` are counted by the failure counter,
  not the pass total).
- Seed native TSan mode: `native sanitizer: thread`; `native conformance: 127
  passed, 0 failed`.
- Crips compiler: fixed point OK (`build/cripsc2.c` = `build/cripsc3.c`
  byte-identical); compiler suite `23 run, 20 conformance, 177 rejected, 0
  failed`. The seed remains stage0 and the interpreter/oracle.
- Benchmarks (self-hosted `build/cripsc2`, committed in `benchmarks/out/` and
  `benchmarks/REPORT.md`): `fib` 20.54 ms / 6,128 B, `sieve` 11.90 ms / 7,160 B,
  `mandelbrot` 122.77 ms / 6,904 B, `matmul` 22.68 ms / 7,800 B, `text`
  38.50 ms / 6,912 B. Geomean `1.380×` faster than Blood 0.0.22 and `1.273×`
  faster than Rust 1.100.1; binaries `12.53×` / `41.73×` smaller; compile
  `6.88×` / `16.14×` faster. All five workloads beat both baselines with
  identical checksums.

Baseline commands:

```sh
# Seed interpreter + compile-fail checks
CRIPS_BIN=./compiler-rust/target/release/crips bash tests/run_tests.sh
# Seed native fixtures with interpreter/native-fail coverage
CRIPS_BIN=./compiler-rust/target/release/crips bash tests/run_native_tests.sh
CRIPS_BIN=./compiler-rust/target/release/crips CRIPS_SANITIZE=thread bash tests/run_native_tests.sh
# Primary self-hosted compiler
bash compiler/build.sh
CRIPS_BIN=./build/cripsc2 bash tests/run_tests.sh
CRIPS_BIN=./build/cripsc2 bash tests/run_native_tests.sh
bash compiler/tests/run.sh
node benchmarks/measure_crips.mjs --runs 7
```

### Revised work status

1. **Self-hosted compiler:** implemented as the primary native compiler and
   reaches a verified byte-identical fixed point; it compiles all 29 library
   sets and examples and covers a broad surface (sets, blueprints, generics,
   contracts/associated types, dynamic `any`, visibility, unsafe gating,
   closures/mutable captures, tasks/cancellation, async/concurrency/I/O, locks,
   SIMD/asm, smart pointers/collections). It is not yet full seed parity and
   cannot demonstrate equivalent checking/diagnostics (see remaining item 1).
2. **Memory/ownership completion in the seed:** implemented for the checked
   subset — place/path move/loan tracking, budget-free CFG/region worklist fixed
   points (no pass cap; internal error on non-stabilization), NLL last-use
   expiry, disjoint-path edits/views, stored/closure/helper origin propagation
   and escape rejection, contract scheme promise/refinement and dynamic-any
   schemes, lock-guard view invalidation/release rules, whole-binding `put!`
   re-arming, and scope-exact `Text`/temporary cleanup via ownership + temp
   frames and refcounted closure environments/cells. The borrow checker remains
   an engineering dataflow formalization plus tests, not a mechanized
   lattice/soundness proof; the self-hosted checker is a coarser token-level
   approximation with large-function/large-program fallbacks.
3. **Task runtime semantics:** implemented — stackful coroutine suspend/resume,
   dedicated blocking pool, task cancellation tokens with parent/child
   propagation and checked await (`await-checked` releases discarded values),
   cancellation-aware cooperative async file/TCP/UDP helpers that unwind/release
   slots on cancellation/deadline and observe task tokens, owned joined DNS
   resolver pool (`CRIPS_DNS_WORKERS` default 4/max 16; abandoned requests
   reaped; workers joined at shutdown; no detached helpers), and shrinking async
   slot tables. OS `getaddrinfo` remains uninterruptible; interpreter tasks are
   eager and async UDP/DNS/TCP are native-only.
4. **Unsafe surface:** implemented in the seed and ported to the self-hosted
   front end for the documented surface — raw pointers/arithmetic, unchecked
   indexing/casts/arithmetic, manual alloc/dealloc, structured inline `asm` with
   validated `out`/`in`/`in-out`/`clobber` constraints, `%N`/`%%` templates,
   target intrinsics behind unsafe contexts, and gated `unsafe-implement
   Transfer/Share` for local blueprints. The interpreter emulates the listed
   common integer asm instructions and rejects other instructions/templates as
   native-only; arbitrary `extern` canes are native-only beyond the runtime
   whitelist and aggregate pointer reads/writes are unsupported in the
   interpreter.
5. **Standard library surface:** implemented — compiler-native generic smart
   pointers/arenas/collections (fixed-size generic `Array<T,N>` with
   literal/filled/new creation, bounds-checked indexing, iteration,
   clone/equality, cleanup and compile-fail cases; insertion-ordered bucketed
   `Map`/`Set` with structural hashing; `Deque`; independent clone for
   `Cell`/`RefCell`/`Arena`/`Deque`; `arena-set!` returns `Bool`),
   compiler-native `Mutex`/`RwLock`/guards with scoped APIs and
   `Arc<Mutex/RwLock>` support, strings helpers/builders, `Iterator` contract
   with `for` over custom iterators, task-parallel iterators, condition
   variables/barriers, explicit atomic orderings, cancellation token
   propagation/checked await, and 128-bit/256-bit SIMD families. Remaining
   nuances: exotic target-specific SIMD/asm instructions beyond the documented
   surface; `Allocator` is a contract/arena wrapper not a general allocator ABI;
   `Array` length is a literal with no grow/shrink surface;
   `HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` aliases share the bucketed
   implementation.
6. **Parity and evidence:** the seed interpreter mirrors native behavior for the
   surfaces covered by the conformance suite, including checked
   arithmetic/conversions, IEEE float division, Error-From conversion
   selection, mutable captures, stored/closure views,
   `Array`/`Map`/`Set`/smart pointers/locks/SIMD, token cancellation APIs,
   const/static ordering/drops, and the asm integer subset. Remaining
   differences are listed below and in `docs/SPEC.md` §17. The self-hosted
   compiler has no interpreter (`--interp` is ignored), and current test scripts
   do not fully establish seed/selfhost parity: compiler conformance checks 20
   of 73 files, the parity harness only imports library sets, and rejection
   checks match substrings rather than complete diagnostics.
7. **Performance:** the committed self-hosted benchmark rerun refreshed
   `benchmarks/out/` and `benchmarks/REPORT.md`; all five workloads beat Blood
   and Rust with identical checksums (`fib` 20.54 ms, `sieve` 11.90 ms,
   `mandelbrot` 122.77 ms, `matmul` 22.68 ms, `text` 38.50 ms; geomean
   1.380×/1.273×), with `-fno-stack-protector` added explicitly to the native
   clang flags. The comparison uses `-march=native` for crips while the
   committed baseline recipes do not add extra CPU flags.

### Known deviations from the long-term design baseline

- Whole-program loading/checking with no separate-compilation interface files
  (`.cripi`), no cross-unit PGO, and source import cycles are loaded once rather
  than diagnosed.
- In the seed, `const`/`static` values are compile-time validated/evaluated
  and eagerly initialized in deterministic order; native composite values are
  rebuilt by pure startup constructors before `main` (not embedded fully as
  static data), direct static `Mutex`/`RwLock` values are rejected (wrap in
  `Arc`/`Rc`/`Cell`/`RefCell`), and cancellation/panics skip static drops. The
  self-hosted compiler currently performs token-based initializer validation,
  topological ordering, and runtime startup construction; it does not perform
  equivalent CTFE/evaluation or enforce the seed's step/depth/size limits.
- `view`/`edit` are statically tracked by the place/loan/CFG worklist analysis
  with no fixed pass cap, NLL, stored/closure/helper/contract schemes, and guard
  invalidation. Conservative merge/alias/unknown-place fallbacks and contract
  aggregate-view all-input promises may reject valid edge programs; the checker
  is an engineering dataflow formalization, not a mechanized soundness proof.
- Mutable closure captures are implemented via shared refcounted locked cells in
  both seed backends, with whole-binding `put!` cleanup re-arming and capture
  discovery for `put!`-only captures; immutable captures remain snapshots
  (value-cloned in native). Shared cells synchronize whole-variable reads/`put!`
  but not concurrent interior mutation of an enclosing collection.
- Interpreter tasks remain eager (deterministic token/async file modeling only);
  async UDP/DNS/TCP, arbitrary extern canes, aggregate pointer operations, and
  exotic asm templates are native-only; immutable native captures are snapshots
  while interpreter captures share cells.
- `Mutex`/`RwLock` poisoning is not represented (panics abort); dynamic handles
  must fix associated types and cannot dynamically dispatch methods returning
  `Self`; escaped `any` handles fall back to copy writeback semantics.
- Sanitizers are supported (`--sanitize[=SPEC]` / `CRIPS_SANITIZE`) and
  `tests/run_native_tests.sh` defaults to `address,undefined`; TSan mode is
  `CRIPS_SANITIZE=thread`. This is empirical evidence, not a mechanized proof.
- **Self-hosted compiler parity is incomplete.** `compiler/compiler.crips`
  is a token-rewriting C emitter with broad feature coverage and a verified
  fixed point, but it has no source spans (diagnostics are mostly panic text),
  uses token-based type/borrow checks rather than the seed's typed AST checker,
  and skips safety analysis for functions over 3000 tokens or programs over
  30000 flattened tokens. Its macro evaluator is a fixed subset (no general
  macro helper canes; incomplete nested quasiquote and binder hygiene; an
  unbound definition-site identifier can resolve to a caller binding if lookup
  succeeds). Some expression temporaries rely on runtime-exit reclamation. It
  has no interpreter (`--interp` runs natively). Full seed parity is therefore
  an open target, not a current property.
- OS `getaddrinfo` calls already in progress remain uninterruptible; panic
  cleanup is not guaranteed; raw `alloc` memory is untracked; 256 KiB task
  stacks can overflow under deep recursion; C argument evaluation order is
  unspecified; the broader standard contract catalog beyond the implemented
  Prelude contracts remains future work.
- The safety case is an engineering argument plus tests/sanitizers and does not
  constitute a complete mechanized formal soundness or 1.0 proof.

### Remaining work and open gaps

This is the consolidated remaining-work list. Earlier audit defects
(loop-carried moves, closure/stored-view escapes, mutable-capture divergence,
arithmetic parity/safety, `static`/`const` initialization identity, detached
async helpers, and feature/benchmark/sanitizer coverage) are fixed and
regression-tested; their evidence is summarized in `docs/ARCHITECTURE.md` §6.1.
The items below are not claimed fixed.

**1. True crips-compiler parity (retiring the Rust seed as active oracle).** The end
goal is crips in crips: `compiler/` is already the primary native compiler and
reaches a verified byte-identical fixed point, but `compiler/compiler.crips`
still has only a broad token-based port rather than demonstrable full seed
parity. Remaining work before the Rust seed can be reduced to a historical
stage0 bootstrap (and retired from interpreter/parity roles):

- Close checking and diagnostic gaps: replace token-based type/ownership
  approximations with checks equivalent to the seed, remove the function-over-
  3000-tokens/program-over-30000-tokens safety-analysis bypass, and add
  source-span diagnostics/error reporting equivalent to the seed instead of
  panic-string-only failures.
- Implement true CTFE validation/evaluation (with the seed's step/depth/size
  limits and compile-time trap/forbidden-operation checks) rather than the
  current token-validation plus runtime-startup initializer scheme.
- Close macro gaps: provide the complete seed macro evaluator surface (text/
  list/atom helpers and predicates, full quasiquote depth, macro recursion) and
  real definition-site hygiene so unbound definition-site identifiers cannot
  resolve to caller bindings; complete binder hygiene across all binding forms.
- Decide and implement the interpreter scope: either provide a crips-written
  interpreter or explicitly retire `run --interp` from the supported CLI while
  retaining a seed interpreter solely as a parity oracle until the acceptance
  gate is met.
- Replace remaining runtime-exit temporary reclamation with dedicated drop
  guards where scope-exact cleanup is required, and verify runtime, panic/assert,
  CLI, sanitizer, and library behavior against the seed.
- Make parity evidence complete: run all conformance/compile-fail/native cases
  through the self-hosted compiler, compare full diagnostics rather than
  substrings, exercise actual library APIs in the parity harness (not merely
  import each set), and make interpreter/native candidate runs explicit instead
  of silently selecting the self-hosted compiler. Define and record explicit
  acceptance criteria for full seed parity and bootstrap retirement.

**2. Language, checker, and coherence — COMPLETE.** Executed
`docs/plans/crips-item2-language-checker-coherence-plan.md` milestones
M0–M6/L1–L10. Delivered and documented: associated types/projections + dynamic
existential bindings and coherence/method resolution (L1); private
fields/cases + per-blueprint constructor/field namespaces (L2); Prelude
`Error-From` with both-backend/generic conversion and bound target checking
(L3); Prelude `Transfer`/`Share` contracts with gated local opt-ins + safe
Mutex/RwLock guards/scoped APIs and cooperative task lock waiting (L4); task
cancellation tokens, parent-link propagation, Cancelled/checked await, async-job
owner-token cancellation and stress tests (L5); place/loan/CFG worklists with
no pass caps, NLL, path/closure/helper/contract/dynamic-any schemes and >64
chain stress (L6); definition-site macro hygiene for free symbols, constructors,
contract methods and all typed/moded binder shapes (L7); compile-time
`const`/`static` validation/evaluation/limits, cross-set cycle diagnostics,
deterministic eager init and reverse exit drops (L8); front-end infinite-layout
cycle diagnostics + `(Task T)` annotations (L9); complete `abs(MIN)`/shift
count/width semantics, checked conversions and min/max NaN rules with
sanitizer-clean edge tests/range-analysis coverage (L10). Evidence: fresh
conformance/compile-fail/native ASan+UBSan/native TSan/native_fail counts,
crips-compiler fixed point/suite, and benchmark gate recorded in
`docs/ARCHITECTURE.md` §6 and `docs/SPEC.md` §17. No open L1–L10 gap remains
in the seed; the self-hosted compiler contains corresponding implementations,
but full parity/diagnostic/CTFE/macro equivalence is not yet established and is
tracked under item 1 (see `docs/SPEC.md` §16.4–§16.5).

**3. Separate compilation and compilation scaling.**
- `.cripi`-style interface files containing public types, contracts, inferred
  region schemes, layouts, and generic bodies.
- Separate checking/specialization per set instead of whole-program loading only;
  dedicated import-cycle diagnostics (cycles are currently loaded once).
- Cross-unit PGO and the plan's compile-time controls for specialization,
  set-interface caching, incremental checking, generic reuse, parallel
  compilation, and compile-time benchmarks.

**4. Interpreter/native parity.**
- The self-hosted compiler has no interpreter: `test` uses a native harness and
  `run --interp` is accepted but runs natively. Interpreter parity applies only
  to the Rust seed unless a crips-written interpreter is added.
- Interpreter tasks are eager and deterministic: no stackful suspension, work
  stealing, blocking pool, auto-join of un-awaited tasks, concurrent channel
  blocking, or real race modeling; task tokens/checked await still model
  propagation, cancellation, and discarded-result drops.
- Async UDP/DNS/TCP are native-only; the interpreter emulates async file jobs
  only. Cancellation/Error-From/const-static ordering and arithmetic/views/
  locks align where both modes implement them.
- Arbitrary `extern` canes are native-only beyond the runtime whitelist.
- Aggregate pointer reads/writes are unsupported in the interpreter.
- Inline `asm` emulates only the listed integer instructions/templates; other
  templates are native-only.
- Immutable closure captures remain snapshots/value clones in native while the
  interpreter shares binding cells.
- Native composite `const`/`static` values are constructed at deterministic
  startup by pure initializers rather than embedded as fully static data; lock
  poisoning is not modeled; dynamic handles must fix associated types and
  escaped `any` writeback falls back to copies.

**5. Runtime, concurrency, and memory-model limits.**
- OS `getaddrinfo` already in progress remains uninterruptible while its
  abandoned result is discarded.
- Shared mutable capture cells synchronize whole-variable reads/`put!`, not
  concurrent interior mutation of an enclosing collection; explicit synchronized
  types (`Arc<Mutex/RwLock>`/atomics) are required for that.
- 256 KiB task stacks can overflow under deep recursion/large frames.
- Panics abort without guaranteed cleanup (including static exit drops); raw
  `alloc` memory is not tracked by the allocation registry.
- Programs must not rely on C's unspecified function argument evaluation order
  compared with the interpreter's left-to-right order.
- TSan/ASan/loom-style exhaustive verification is absent; sanitizer evidence is
  empirical, and `LeakFree` still uses `crips_runtime_cleanup` as a safety net.
- Escaped `(any Contract ...)` handles clear writeback origin and fall back to
  copy semantics; generic dynamic dispatch enumerates concrete program types at
  compile time; methods returning `Self` are not dynamically dispatchable.
- Static direct `Mutex`/`RwLock` values are rejected (wrapped `Arc`/`Rc`/shared
  handles supported), `const` cannot contain handles, and CTFE values are
  bounded (1M steps/depth 256/size 65,536).

**6. Standard library, contracts, and surface breadth.**
- The broader contract catalog from §12 (equality, ordering, hashing, formatting,
  conversion, collection building, etc.) is not implemented as named standard
  contracts; operations are plain canes/builtins or set-local helpers. Implemented
  Prelude contracts are `Release`, `Copy`, `Transfer`, `Share`, generic
  `Iterator T`, and `(Error-From Target)`; `Allocator` is defined in
  `lib/Allocator.crips`.
- Standard-library breadth from §12 still needs gap-by-gap comparison and
  completion (e.g., directories, buffered streams, processes, terminals, timers,
  environment access, full I/O/platform surface, property/benchmark/compile-fail
  tooling).
- `Array<T, N>` length is a compile-time literal with no grow/shrink surface;
  `HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` aliases share the bucketed
  implementation; `Allocator` is a contract/arena wrapper, not a general
  allocator ABI.
- SIMD and inline `asm` cover only the documented 128/256-bit families,
  intrinsics, and emulated subset; exotic target-specific instructions are not
  exposed.

**7. Verification and release.**
- No mechanized formal soundness/1.0 proof; the borrow/region analysis (place/
  loan/CFG worklists, contractual view schemes) and macro hygiene remain
  engineering formalizations validated by tests/sanitizers. The self-hosted
  compiler's token-based checks and analysis bypasses are additional open
  evidence gaps, not a second proof.
- Keep adding regression/adversarial coverage for future fixes and keep default
  ASan+UBSan, TSan, crips-compiler fixed-point, and benchmark checks passing.
  Strengthen self-host parity evidence to cover all conformance/native/
  compile-fail cases, real library calls, and full diagnostics rather than
  subset/substring checks.
- §17 Definition of done remains the release bar: safe code cannot cause memory
  unsafety/UB/data races; every plan feature is specified/implemented/documented/
  tested (views, hidden lifetimes, generics, contracts, typed errors, `?`, panic
  semantics, macros, structured tasks, cancellation, unsafe, standard library);
  the crips-written compiler self-hosts, performance beats Blood and Rust, and
  interpreter/native are in parity where in scope. Any change to the interpreter
  scope or accepted self-hosted parity must be explicit.

## 1. Summary

crips is a statically typed, natively compiled language built around four terms:

- **Blueprint** — a type: a record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit containing blueprints, contracts, and canes.
- **Territory** — an automatically inferred lifetime, ownership, and task region.

A **contract** is the interface mechanism: it states which canes a blueprint must support.

The design target is one language with:

- Scheme-sized S-expression syntax and a small fixed core.
- Local type inference, direct diagnostics, and readable code.
- Rust-level memory safety, data-race freedom, explicit ownership, generics, zero-cost abstraction, unsafe escape hatches, and native performance.
- No garbage collector, no exception unwinding, no inheritance, no null, and no source-level lifetime annotations.

Performance is a hard requirement: release acceptance requires beating Blood and Rust on speed and binary size.

## 2. Goals and non-negotiables

### 2.1 Learnability

- One syntax: true prefix S-expressions.
- A small core of special forms; ordinary operations are canes from the prelude and standard library.
- Local type inference inside canes. Public signatures are explicit.
- Lifetime/territory relations are never written by users.
- Beginner code uses `let`, `var`, `if`, `match`, records, canes, `Outcome`, and tasks. Generics, contracts, macros, and unsafe are available without changing the language.

### 2.2 Safety

In safe code the compiler guarantees:

- No use-after-free, dangling views, double free, or uninitialized reads.
- No out-of-bounds access.
- No data races.
- No unchecked integer overflow.
- No null values.
- Exhaustive pattern matching.
- No unchecked type casts or implicit conversions.

Unsafe operations exist only behind explicit `unsafe` blocks or unsafe canes, with documented caller obligations. Safe abstractions may wrap unsafe internals. `open`, `read`, or I/O failures that are normal parts of a program are always represented as values, never as exceptions.

### 2.3 Performance

- Ahead-of-time native compilation; no interpreter or tracing GC in release builds.
- Unboxed values by default; box allocation is explicit.
- Generics specialize at compile time; dynamic dispatch is opt-in.
- No exception unwinding; error paths are ordinary return values.
- Compile-time-only borrow and territory checks; zero runtime cost for `view` and `edit`.
- Explicit SIMD plus automatic vectorization, multicore structured tasks, and allocator control.
- Whole-program optimization options across separately compiled sets: monomorphization, inlining, LTO, and PGO.
- Hard requirement: beat Blood and Rust on both speed and binary size.

### 2.4 Explicit non-goals

- No inheritance or class hierarchy.
- No garbage collector.
- No exceptions or catchable panics.
- No `null` or truthiness.
- No runtime metaprogramming or arbitrary compile-time I/O inside macros.
- No detached tasks.
- No source-level lifetime annotations.
- No foreign C ABI/interop goals.
- No registry/hosting/deployment, extra editor/tooling, formal-proof/fuzz/learnability gates, or alternate backends.

## 3. Vocabulary

| Term | Definition |
|---|---|
| **Blueprint** | Defines a record or a tagged choice. Blueprints are nominal, generic, and recursive through `Box`. |
| **Contract** | A named behavioral interface. It can require canes, associated blueprints, and default canes. |
| **Cane** | A callable operation. Named canes, methods, and anonymous closures are all canes and are first-class values. |
| **Set** | A module and separate compilation unit. It owns blueprints, contracts, implementations, canes, and constants. |
| **Territory** | The scope that owns values and bounds views. Every cane call, block, and task opens one implicitly. Users never name or declare territories. |

Supporting terms: `view` is a shared read-only reference, `edit` is an exclusive reference or exclusive loan, `take` is ownership transfer into a cane.

## 4. Surface syntax and core language

### 4.1 Syntax rules

- Code and data are S-expressions. Calls, declarations, patterns, and data all use lists.
- There is no infix operator syntax and no dot-call syntax. Prefix forms are canonical.
- Comments start with `;`.
- Literals include signed and unsigned fixed-width integers, 32- and 64-bit IEEE floats, booleans, characters, UTF-8 strings, byte strings, and the unit value `()`.
- Evaluation order is left to right. The compiler may reorder only when it can prove no observable difference.
- A body is a sequence of forms. Its final form is its value. `do` creates a nested body where a single expression is required.
- `let name value` creates an immutable binding for the rest of its body. `var name value` creates a mutable binding for the rest of its body. Same-scope shadowing is forbidden.
- `put!` replaces a mutable binding value or an editable field: `(put! x value)` or `(put! object field value)`.
- Field reads use `(get object field)`.
- `if` requires a boolean and both branches must have the same type.
- `match` supports literals, constructors, record destructuring, nested patterns, alternatives, guards, bindings, and `_`. Matching is checked for exhaustiveness; unreachable arms are errors.
- `loop`, `while`, and `for` cover iteration. `for` uses the standard iterator contract and compiles to the same native loops as hand-written `while` code.
- No truthiness, no implicit numeric conversion, no implicit string conversion, and no null.

### 4.2 Example

```scheme
(set bank
  (export Account open withdraw spend)

  (blueprint Account
    (owner Text)
    (balance Int))

  (cane open ((owner (take Text)) (amount Int)) -> Account
    (Account owner amount))

  (cane withdraw ((a (edit Account)) (amount Int)) -> (Outcome Int)
    (if (>= (get a balance) amount)
        (do
          (put! a balance (- (get a balance) amount))
          (Ok (get a balance)))
        (Err (problem "insufficient" amount))))

  (cane spend ((a (edit Account)) (amount Int)) -> (Outcome Text)
    (let left (? (withdraw a amount)))
    (Ok (format "left ~a" left))))
```

- `take` and `edit` appear only in signatures. Callers write `(spend account 30)`.
- `(? expr)` unwraps `Ok`; on `Err` it returns that error from the current cane.
- `Account` has private fields outside this set. Exporting helper canes provides the public API.
- `owner` is taken because `open` stores it in a new value. `amount` is read-only and copied because `Int` is a primitive Copy type.

### 4.3 Macros

- Macros are hygienic compile-time canes over syntax values.
- They use quote and quasiquote with automatic fresh names; expanding a macro cannot accidentally capture user bindings.
- Macro execution is pure and sandboxed: no filesystem, network, clock, randomness, or runtime state.
- Macros must terminate within compiler resource limits and produce syntax with source locations.
- Code generation requiring external inputs belongs in explicit build steps, not macros.
- The core language does not depend on user macros. Core semantics remain fixed.

## 5. Blueprints, contracts, and generics

### 5.1 Blueprints

Records use field clauses:

```scheme
(blueprint Point
  (x Int)
  (y Int))
```

Choices use `case` clauses:

```scheme
(blueprint Shape
  (case Circle (radius Float))
  (case Rect (width Float) (height Float)))
```

Records and choices cannot be mixed. Construction is `(Point 1 2)` and `(Circle 2.0)`. Patterns use `(Point x y)` and `(Circle r)`.

Blueprints are nominal. Recursive blueprints require explicit indirection through `Box`, `Rc`, `Arc`, or an arena handle; recursive values cannot have infinite size.

Exports are explicit at the set level. Field and case visibility can be restricted per blueprint; unexported fields and cases cannot be named, constructed, or matched outside their defining set. Public helper canes form the abstraction boundary.

### 5.2 Contracts and implementations

Contracts declare requirements:

```scheme
(contract Show
  (cane show ((self (view Self))) -> Text))
```

Contracts support generic parameters, associated blueprints, default canes, and blanket implementations under explicit bounds. Implementations are written in `implement` forms. Coherence follows one local rule: an implementation must live in the set that defines either the blueprint or the contract. Overlapping implementations are rejected across the whole program.

### 5.3 Dispatch and generics

- Generic canes and implementations are specialized at compile time.
- Contract bounds are explicit in public signatures through `where` clauses.
- Dynamic dispatch requires an explicit `(any Contract)` value. It uses a vtable and has normal dynamic-dispatch cost.
- Dynamic dispatch is allowed only for dispatchable contract canes: no generic canes, no `Self` return that would break uniformity, and no associated-blueprint ambiguity unless resolved through an explicit existential.
- Type parameters are introduced in declaration headers. Local bindings, closure parameters, and generic call arguments are inferred.
- Numeric literals default to `Int` for integers and `Float` for floats only when no expected type exists. Conversion is always explicit.

### 5.4 Copy, ownership, and cleanup

- Primitive scalar types are `Copy`.
- User blueprints are move-only unless they opt into the `Copy` contract and every field is `Copy`.
- A blueprint implementing `Release` cannot implement `Copy`.
- `Box`, `Rc`, `Arc`, collections, and handles are move-only owning values with defined ownership semantics.
- Generic code can require `Copy` or `Release` through contracts without special cases.

## 6. Canes, closures, and modes

### 6.1 Parameter modes

A cane signature has three parameter modes:

- `(x T)` — read-only view for the duration of the call. This is the default.
- `(x (edit T))` — exclusive view for the duration of the call.
- `(x (take T))` — ownership moves into the cane.

Modes are declared once in the signature and never repeated at call sites. The compiler checks that:

- `edit` arguments are mutable places or uniquely owned temporaries.
- no other read, edit, move, or alias conflicts with an active `edit` loan.
- `take` arguments are valid owned values; the caller cannot use the moved binding afterward.
- a borrowed argument never escapes unless its result is a view tied to that input.

Stored views use the same type forms: `(view T)` is a read-only reference stored in a blueprint or returned from a cane; `(edit T)` is an exclusive reference stored in a blueprint or returned from a cane. A bare type in a field or return position is owned. A bare type in a parameter list is shorthand for a read-only view.

### 6.2 Closures and first-class canes

- `(cane ((x T) ...) -> R body...)` is an anonymous cane. Named canes are the same values bound at set level.
- Cane values have types such as `(Cane (T (edit U)) -> R)`; parameter modes are part of the cane type.
- Closures capture names from enclosing scopes with inferred read, edit, or move capture. A closure that captures an edit loan keeps that loan exclusive until the closure is last used.
- Captures obey the same hidden lifetime constraints as other views.
- Named canes can be passed as values and specialized for generics.

### 6.3 Methods

Methods are contract canes whose first parameter is the receiver. They are called as ordinary prefix canes or through contract implementations; there is no separate dot syntax.

## 7. Errors and panics

### 7.1 Errors as values

`Outcome` is the standard result choice in the prelude:

```scheme
(blueprint (Outcome T (E Problem))
  (case Ok (value T))
  (case Err (error E)))
```

The error blueprint defaults to the standard `Problem` blueprint. Libraries may use typed errors with `(Outcome T Their-Error)`.

`Problem` contains a stable machine-readable code, a human-readable message, and an ordered list of context entries. Standard helper canes create and add context without dynamic typing.

`(? expr)` requires the nearest enclosing cane to return a compatible `Outcome`. It unwraps `Ok`. If the result is `Err`:

- the same error blueprint propagates unchanged; or
- the error converts to the enclosing error blueprint through the standard `Error-From` contract.

If neither applies, compilation fails. `?` never hides a panic and never allocates on the success path.

Normal expected failures use `Outcome`. Examples: missing file, parse error, connection reset, invalid user input, timeout, permission denied.

### 7.2 Panics

`panic` is for broken invariants and programming errors. Panics are not catchable. The process aborts immediately with a source location and diagnostic trace when available.

- There is no stack unwinding.
- Destructors and `Release` canes are not guaranteed to run after a panic.
- The operating system reclaims process memory, file descriptors, sockets, and locks.
- Checked arithmetic overflow, integer division by zero, out-of-bounds safe indexing, and failed internal assertions abort through `panic`.
- Wrapping and saturating integer canes are explicit. Checked alternatives that return `Outcome` or `Maybe` are available for untrusted input.

## 8. Territories, ownership, and views

### 8.1 The model

A territory is the lifetime of an evaluation scope. Every cane call, `do` block, loop iteration, and task opens a child territory and closes it when finished. Territories are inferred and never written in source.

A value lives in the territory that created it unless it is moved out. When a territory closes normally, values still owned there are released in deterministic order. Heap storage owned by moved values moves with them.

The compiler enforces ownership and aliasing using hidden lifetime constraints:

- A `view` may point to a value only while that value is guaranteed to remain alive and not moved or edited.
- An `edit` gives one exclusive path to a value; no readers or other editors may exist at the same time.
- A view may be stored in a blueprint, returned from a cane, or captured by a closure or task.
- Multiple inputs to a cane may contribute to a returned view. The compiler records that dependency as a hidden constraint.
- Lifetimes are non-lexical: a loan ends at its last use, not at the end of the enclosing block.

### 8.2 Inference and separate compilation

Every cane and blueprint receives an inferred hidden territory scheme describing how result views depend on input views. That scheme is stored in the set interface alongside types and contracts. Callers check against the scheme without writing region names or annotations.

The compiler solves lifetime and loan constraints from the code and rejects any program for which no sound assignment exists. Errors name the value, the cane, and the conflicting use in ordinary language:

- "`account` cannot be edited while `withdraw` is still using a view of it."
- "this result points into `name`, which is destroyed when `open` returns."
- "`point` was moved into `shift` and cannot be read here."

There is no runtime lease tracking and no fallback runtime check for `view` and `edit`. Borrow checking is entirely static.

### 8.3 Ownership and moves

- `let` bindings and `take` parameters own values.
- Passing to a default or `edit` parameter lends the value; passing to `take` moves it.
- Moving makes the old place unusable, except after a new value is written through `put!`.
- Returning an owned value moves it into the caller's territory.
- Returning a view ties the result to the territories of the inputs it may point into.
- A value created inside an inner territory can move outward only if every value it views outlives the destination.

### 8.4 Heap memory and cleanup

- `(box expr)` allocates an owned value on the heap. The resulting `Box` owns that allocation.
- Standard collections own their storage and expose explicit capacity/allocation-aware canes where performance matters.
- `Rc<T>` and `Weak<T>` provide single-task shared ownership and cycle breaking.
- `Arc<T>` and `Weak<T>` provide task-safe shared ownership; atomic reference counts are explicit in the type name.
- Territory-owned arena graph blueprints in the standard library reclaim cyclic graphs as a unit without a garbage collector.
- Memory leaks are safe, as in Rust. Leaks are not memory unsafety.
- Local variables release in reverse declaration order. Record fields release in declaration order. Replacement through `put!` releases the old value after the new value is fully evaluated.
- Custom cleanup implements `Release` with `(cane release ((self (edit Self))) ...)`. Release must be infallible. Types whose close operation can fail provide an explicit `close` cane returning `Outcome`; automatic cleanup is best-effort.
- Values with no observable cleanup may use stack allocation, scalar replacement, or territory arena bulk-free as optimizations with identical semantics.

### 8.5 Interior mutability

Safe shared mutation uses explicit standard blueprints:

- `Cell<T>` for single-task copyable values.
- `RefCell<T>` for checked dynamic borrowing in one task.
- `Mutex<T>`, `RwLock<T>`, atomics, and channels for cross-task sharing.
- Custom interior-mutable types implement the appropriate contracts and contain unsafe code with documented invariants.

A `RefCell` borrow violation is a programming bug and panics. Locks return `Outcome` on poisoning or timeout where poisoning is possible; no lock silently exposes partially updated data.

## 9. Concurrency

### 9.1 Structured tasks

- `(spawn cane-value)` creates a child task in a child territory and returns a `Task` handle.
- `(await task)` waits for completion and obtains its result.
- A territory cannot finish until every task it spawned has completed. Detaching tasks is not part of the language.
- A task may lend views from its parent territory because the parent outlives the child and normal borrow rules prevent conflicting access.
- Spawned captures and task results must satisfy ownership and transfer rules.

Long-running services are ordinary structured programs: the main task owns a server territory and spawns scoped connection tasks beneath it.

### 9.2 Runtime model

- The runtime provides lightweight stackful tasks on a work-stealing pool of worker threads.
- There is no `async` keyword and no function coloring. Any cane can await a task or call a suspending I/O cane when running inside the task runtime.
- Once a task starts, it stays on one worker thread. Queued tasks may be stolen by other workers, but a running task and its thread-affine values never migrate.
- This allows `Rc` and other non-transferable values inside a task while still load-balancing independent tasks.
- Suspending at an await or non-blocking I/O call does not block the worker thread.
- Blocking syscalls go through an explicit blocking pool. CPU-bound code runs directly on worker threads and parallelizes through spawned tasks and parallel iterators.
- Ordinary cane calls compile to normal native calls. Task switching overhead occurs only at task creation, await, and I/O suspension.

### 9.3 Data-race freedom

Two auto-derived marker contracts govern cross-task values:

- `Transfer`: a value may be moved to another task or worker thread.
- `Share`: a read-only view of a value may be shared across tasks.

Rules:

- Spawn captures and channel messages that cross tasks require `Transfer`.
- Shared captures and concurrent read-only access require `Share`.
- `view` values are transferable only when the target is `Share`.
- Mutable cross-task access requires an exclusive move or a synchronized standard type whose API enforces locking or atomic access.
- Raw pointers are neither `Transfer` nor `Share` unless wrapped in an unsafe abstraction that establishes the invariant.

The runtime and standard synchronization primitives use the C++20 atomic memory model. Safe code cannot issue a data race; explicit `Relaxed`, `Acquire`, `Release`, `AcqRel`, and `SeqCst` atomic operations are available for performance-critical synchronization. The default safe convenience operations are sequentially consistent.

### 9.4 Cancellation

Structured tasks use standard cooperative cancellation tokens. Cancellation is requested by a parent or peer and observed at suspension points or explicit checks. Long-running CPU or I/O work must check its token at chosen boundaries. Cancellation is a normal error value when requested; ignoring it is possible for code that must finish cleanup.

## 10. Unsafe code

`unsafe` blocks and unsafe cane declarations unlock:

- raw pointers and pointer arithmetic;
- unchecked indexing, casts, and arithmetic intrinsics;
- manual allocation and deallocation;
- inline assembly and target intrinsics;
- calling unsafe canes;
- implementing marker contracts with invariants the compiler cannot prove.

An unsafe cane documents its safety contract. Callers must satisfy it. Safe code cannot cause undefined behavior unless it violates an unsafe contract through an exposed unsafe API. The standard library uses unsafe internally and exposes only safe interfaces.

## 11. Sets

- A set is one source file and one compilation unit.
- Top-level forms are declarations: `use`, `export`, `blueprint`, `contract`, `implement`, `cane`, `const`, `static`, tests, and syntax definitions.
- Top-level executable statements are forbidden.
- Imports are selective, whole-set, or aliased. Name collisions are errors. Import cycles are forbidden.
- Exports are explicit. Non-exported declarations are private to the set.
- `const` values are evaluated at compile time. `static` values are immutable and must be safely shareable. Mutable global state uses synchronized interior-mutable blueprints with compile-time-valid initializers.
- Separate compilation uses set interfaces containing public types, contracts, inferred region schemes, layouts, and generic bodies needed for cross-set specialization.

## 12. Standard library and prelude

The standard library is organized as sets and includes:

- Prelude: `Outcome`, `Problem`, `Maybe`, `Ordering`, primitive operations, common traits/contracts, and core macros.
- Primitive support: fixed-width integers, floats, booleans, characters, UTF-8 text, byte slices/buffers, and checked conversions.
- Collections: arrays, growable lists, dequeues, hash and ordered maps, hash and ordered groups, strings, bitsets, and iterator adapters.
- Smart pointers and memory: `Box`, `Rc`, `Arc`, weak handles, cells, arenas, and allocator-aware collections with custom `Allocator` contract support.
- Contracts: equality, ordering, hashing, formatting, conversion, iteration, collection building, copying, cleanup, error conversion, `Transfer`, and `Share`.
- I/O: files, directories, buffered streams, networking, processes, terminals, timers, and environment access, with both blocking and runtime-integrated asynchronous APIs.
- Concurrency: task handles, cancellation tokens, channels, mutexes, read-write locks, condition variables, barriers, atomics, and parallel iterators.
- Text and data: formatting, parsing helpers, Unicode operations, base encodings, JSON, and binary encoding primitives.
- Testing and benchmarking: assertions, test registration, property generators, benchmark harnesses, and compile-fail checks.
- Platform: operating-system bindings, SIMD types, and low-level intrinsics behind unsafe APIs.

Standard-library blueprints obey the same contracts and visibility rules as user code. No standard-only language magic is exposed without documented compiler intrinsics.

## 13. Compiler architecture

The compiler is implemented in Rust and targets native code through clang/LLVM. The toolchain consists of:

1. **Reader:** source text to syntax objects with byte-accurate locations, comments, and formatting metadata.
2. **Expander:** hygienic macro expansion in a sandboxed pure compile-time evaluator.
3. **Resolver:** sets, names, visibility, imports, and binding scopes.
4. **Type and contract checker:** local inference, generics, contract solving, coherence, exhaustiveness, and dispatchability.
5. **Territory and ownership checker:** inferred lifetime/region constraints, moves, loans, captures, drops, and task transfer rules.
6. **Native backend:** typed, ownership-annotated lowering with drop elaboration, monomorphization, explicit territory scopes, and target optimization.

Set interface files contain everything needed for separate checking and specialization without re-reading private bodies. The inferred region scheme is part of every public signature and is shown in diagnostics on demand.

## 14. Verification and performance acceptance

- Correctness is checked by the crips conformance suite, compile-fail cases, native semantic fixtures, and crips-compiler fixed-point tests.
- Performance is checked with the five-workload suite in `benchmarks/` against Blood and Rust using verified checksums.
- Release acceptance requires crips to beat Blood and Rust on speed and binary size across the suite.

## 15. Implementation milestones

1. **M0 — Specification and core design**
   - Final grammar, core semantics, parser.
   - Formal region/ownership model and adversarial inference tests.
   - Macro hygiene model and pure compile-time evaluator specification.
2. **M1 — Front end and interpreter**
   - Reader, expander, resolver, type/contract checker, ownership/territory checker.
   - Interpreter for conformance testing.
   - Core blueprints, contracts, pattern matching, outcomes, views, ownership rules.
3. **M2 — Native compiler and memory model**
   - Boxes, collections, moves, drops, `Release`, `Copy`, static and dynamic dispatch.
   - Separate sets and interfaces; generics and cross-set specialization.
   - Scope-exact destruction and complete cross-set hidden region inference.
4. **M3 — Runtime, concurrency, and standard library**
   - Stackful task runtime, work-stealing, language-level suspend/resume, blocking pool, cancellation.
   - Synchronization primitives, channels, `Transfer`/`Share`, atomics, condition variables, barriers.
   - Complete core and standard sets; allocator support; iterators; SIMD.
5. **M4 — Unsafe and macros**
   - Raw pointers, unsafe checking, inline assembly/intrinsics, manual allocation.
   - Hygienic macros and compile-time evaluator.
6. **M5 — Release**
   - Interpreter/native parity.
   - Speed and binary-size hard requirement met against Blood and Rust.
   - Self-hosted compiler fixed point.
   - crips 1.0 release.

## 16. Engineering risks and controls

1. **Hidden territory inference across separate sets is the hardest technical risk.** Public signatures include hidden region schemes; higher-order canes, closures, contracts, and stored views exercise the solver. Control: formalize and test this before backend work. Source authors never write annotations, and there is no runtime fallback.
2. **Native performance of stackful tasks.** Control: runtime prototypes early, assembly context-switch implementation, worker-local scheduling, benchmark gates, and optimization of task creation and suspension.
3. **Macro safety and reproducibility.** Control: pure sandbox, fuel limits, deterministic evaluator, hygiene tests, no ambient capabilities.
4. **Unsafe soundness surface.** Control: small audited unsafe core in the standard library and documented unsafe review requirements.
5. **Compile-time growth from specialization and inference.** Control: set-interface caching, incremental checking, generic reuse, parallel compilation, and compile-time benchmarks.

## 17. Definition of done

crips 1.0 is complete when all of the following are true:

- A safe program cannot cause memory unsafety, undefined behavior, or data races.
- Every feature in this document is specified, implemented, documented, and tested: views, hidden lifetimes, generics, contracts, typed errors, `?`, panic semantics, macros, structured tasks, cancellation, unsafe, and the standard library.
- The crips-written compiler self-hosts: it compiles crips and its own source to a fixed point.
- The performance suite beats Blood and Rust on speed and binary size.
- Interpreter and native backend are in parity.
