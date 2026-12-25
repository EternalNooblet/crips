# crips — Language Plan

**Status:** design baseline + implementation status  
**Date:** 2026-12-24

> **Documentation roles:** `docs/SPEC.md` is the authoritative description of
> what is implemented today; `docs/ARCHITECTURE.md` records compiler/runtime
> internals, the safety argument, assumptions, and verification evidence. This
> document contains the long-term design baseline plus current status and
> remaining work. Sections 4–13 below remain the long-term design baseline;
> where they describe features not yet implemented (or implemented with limits),
> `docs/SPEC.md` §17 and §0 below win.

## 0. Current status

A working Rust-seed/crips-compiler implementation snapshot exists. It is not a complete
mechanized 1.0 soundness proof of every long-term plan idea. Current scope is
**only the crips language**: memory/ownership semantics, task runtime semantics,
unsafe surface, the standard-library surface implemented so far,
interpreter/native parity, and the speed/size hard requirement. The earlier
audit defects are fixed and regression-tested; current semantic limits are
collected in `docs/SPEC.md` §17, safety/evidence details are in
`docs/ARCHITECTURE.md`, and remaining project work is consolidated below.

### What exists now

- **Compiler (Rust seed):** S-expression reader, hygienic pure macro expander with fuel/depth limits, set/import resolver, local type inference, blueprints/records/choices/generics with defaults, pattern matching and exhaustiveness checking, contracts (default methods, `where` bounds, static and dynamic `(any Contract)` dispatch including generic impls and edit-through-`any` writeback), `Copy`/`Release` marker contracts with field validation, `Outcome`/`?` error conversion (Text→Problem), unsafe blocks, first-class generic canes, and an ownership/territory checker (take moves with repeated-iteration loop fixed point, immutable-edit rejection, stored/closure view validation, stored-view last-use conflict detection, view-escape rejection, fixed-point region schemes, Task `Transfer`/`Share` capture checks including `put!`-only captures). Known checker limits are listed in `docs/SPEC.md` §17 and below.
- **Execution:** tree-walking interpreter shared with the compiler's typed tables (`crips test`, `run --interp`) and a native backend lowering through clang/LLVM. Native supports closures with refcounted environments and shared locked mutable-capture cells, monomorphized generics, fixed-size generic `Array<T,N>`, insertion-ordered bucketed `Map`/`Set`, 128/256-bit SIMD (float-only sqrt/fma, compile-time lane checks where constant), structured inline `asm` operand constraints/clobbers (`%N`, `%%`), static + dynamic dispatch, edit-through-`any` writeback, stackful work-stealing `spawn`/`await` tasks with auto-join and a dedicated blocking pool, cancellation-aware async file/TCP/UDP helpers and an owned joined DNS resolver pool (`CRIPS_DNS_WORKERS` default 4/max 16; abandoned requests reaped; no detached helpers; OS `getaddrinfo` uninterruptible), deterministic `Release` lowering plus List/Bytes/Box/Array cleanup and value guards, allocation-tracked Text/temporary/closure environment cleanup at runtime cleanup, checked width-aware arithmetic/IEEE float division, lazy once-initialized `static`/`const` storage, sanitizer flags (`--sanitize[=SPEC]` / `CRIPS_SANITIZE`), and text/bytes/list/read/write/parse builtins. Range analysis elides provably safe overflow checks; checked multiply-add fusion; checked unsigned self-tail accumulator lowering.
- **Crips-written compiler (`compiler/`) — complete for its documented subset:** `compiler/compiler.crips` is the crips-written compiler and target self-hosted compiler: sets/exports/imports and aliases, consts, records/choices/pattern matching, for/loop/break/continue, floats, prelude Outcome/Maybe/Problem/Ordering with `?`, generic blueprints/canes monomorphization, contract default methods and where helper dispatch, generic implementations over blueprint families, macros/quasiquote with hygienic binder renaming and fuel/depth limits, first-class closures/lambdas with refcounted environments/destructors and locked refcounted mutable captures, inline spawn/await on a persistent work-stealing task pool with per-worker-mutex deques, untyped empty-list inference, static Copy classification, CFG-style move merging with repeated-iteration loop fixed-point analysis, unreachable-code rejection, use-after-move/double-move/take-view checks, view-origin propagation with path-aware NLL view/edit conflicts, generated drop-and-clone helpers, spawn-env destructors, runtime cleanup, and a basic static checker. `compiler/build.sh` bootstraps from `compiler-rust/` and verifies stage2 = stage3 byte-identical; `compiler/tests/run.sh` verifies 23 valid and 48 rejected programs. It is a subset (no full seed surface/stdlib/dynamic `any`/unsafe gating/async/concurrency/SIMD; export visibility not enforced in the crips compiler; macro helpers are a subset) — exact supported surface and caveats are in `docs/SPEC.md` §16.4.
- **Standard library:** Prelude plus 29 crips sets (30 `.crips` files total): `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`, `Unicode`, `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`, `Bitset`, `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Concurrency`, `Async`, `SmartPointers`, `Allocator`, `Io`, `Net`, `Sql`, `Random`, `Http`, `Reader`, `Strings`, `Parallel`. `Concurrency` wraps runtime mutex/rwlock/atomics/cancellation/channels/TCP primitives plus condvars/barriers/explicit orderings; `Async` exposes generation-tagged/refcounted async file/TCP/UDP/DNS handles over a lazy I/O helper pool; `SmartPointers` wraps `CellInt`/`RefCellInt`/`RcInt`/`ArcInt`/`WeakInt`/`ArenaInt`; `Allocator` provides a custom `Allocator` contract with a `BumpArena` and `BumpList` (contract/arena wrapper, not a general allocator ABI); `Strings`/`Parallel` add text helpers/builders and task-parallel list helpers.
- **Tests:** conformance suite (`51` files, `185` tests), compile-fail ownership/type/copy/release/array/asm/simd/loop/view/smart-pointer/task cases (`54`), native semantic fixtures (`29` files; default ASan+UBSan `53 passed` including `12` `native_fail` cases in native+interpreter = `24` checks, plus `6` worker/pool reruns not counted in the pass total), TSan mode `53 passed`, crips-compiler tests (`23` valid / `48` rejected), fixed point verified. Detailed evidence is in `docs/ARCHITECTURE.md` §6; remaining coverage/work gaps are below.
- **Performance (hard requirement):** crips must beat Blood and Rust on speed and binary size. Committed current-main benchmark artifacts (`benchmarks/REPORT.md`, `benchmarks/out/*`; 7-run baseline inputs) show geomean `1.356x` faster than Blood 0.0.22 and `1.250x` faster than Rust 1.100.1; stripped binaries `7,080–9,576 B` (`10.61x` / `35.33x` smaller); clean compile `72.5–94.9 ms` (`8.29x` / `19.46x` faster). Per-workload medians: `fib` 20.20 ms/7,080 B, `sieve` 12.71/8,304, `mandelbrot` 122.63/7,904, `matmul` 25.05/9,576, `text` 36.28/8,440. All five workloads beat both baselines with identical checksums; the earlier `matmul` caveat is closed.

### Verified baseline

Verified in this worktree on 2026-12-24 (release seed compiler built with
`cargo build --release --manifest-path compiler-rust/Cargo.toml`):

- Conformance: `51/51` files ok, `185` tests passed, `0` failed; compile-fail
  `54/54` cases passed; `TOTAL: 239 passed, 0 failed`.
- Native fixtures: `native sanitizer: address,undefined`; `native conformance:
  53 passed, 0 failed` (`29` fixture files plus `12` `native_fail` cases run in
  both native and interpreter modes = `24` checks; the `6` extra worker/pool
  reruns of `WorkStealing`/`AsyncIOCompletes`/`AsyncCancelStress` are
  output-checked and counted by the failure counter, not the pass total).
- Native TSan mode: `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh` →
  `native sanitizer: thread`; `native conformance: 53 passed, 0 failed`.
- Crips compiler: fixed point OK (`build/cripsc2.c` = `build/cripsc3.c`
  byte-identical, benchmark ~30 s in this run); tests `23 run, 48 rejected`,
  `0 failed`.
- Benchmarks (current-main rerun committed in `benchmarks/out/`):
  `fib` 20.20 ms / 7,080 B, `sieve` 12.71 ms / 8,304 B, `mandelbrot`
  122.63 ms / 7,904 B, `matmul` 25.05 ms / 9,576 B, `text` 36.28 ms / 8,440 B.
  Geomean `1.356×` faster than Blood 0.0.22 and `1.250×` faster than Rust
  1.100.1; binaries `10.61×` / `35.33×` smaller; compile `8.29×` / `19.46×`
  faster (crips compile `72.5–94.9 ms`). All five workloads beat both baselines
  with identical checksums; the earlier `matmul` caveat is closed.

Baseline commands:

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh          # default CRIPS_SANITIZE=address,undefined
CRIPS_SANITIZE=thread bash tests/run_native_tests.sh   # TSan mode
bash compiler/build.sh
bash compiler/tests/run.sh
node benchmarks/measure_crips.mjs --runs 7
```

### Revised work status

1. **Memory/ownership completion:** implemented for the checked subset — scope-exact `Text`/temporary cleanup via ownership + temp frames, refcounted closure environments/cells, fixed-point cross-set hidden region inference, repeated-iteration loop-move fixed point (body fallthrough/continue/break/condition), whole-binding `put!` re-arming cleanup guards, and validated closure-returned/aggregate/stored views with escape diagnostics and consistent lowering/execution. The borrow/view checker remains an engineering approximation (NLL/path/alias precision, last-use propagation, fixed-point cap) and not a mechanized lattice or formal soundness proof.
2. **Task runtime semantics:** implemented — stackful coroutine suspend/resume, dedicated blocking pool for synchronous blocking syscalls, cancellation-aware cooperative async file/TCP/UDP helpers that unwind/release pool slots on cancel/deadline, owned joined DNS resolver pool (`CRIPS_DNS_WORKERS` default 4/max 16; abandoned requests reaped; workers joined at shutdown; no detached helpers), and shrinking async slot tables. OS `getaddrinfo` itself remains uninterruptible. Language-level task cancellation propagation at `await` is not implemented (library `CancellationToken` + `Async` cancel/timeout only); interpreter tasks are eager and async UDP/DNS/TCP are native-only.
3. **Unsafe surface:** implemented — raw pointers/arithmetic, unchecked indexing/casts/arithmetic, manual alloc/dealloc, structured inline `asm` with validated `out`/`in`/`in-out`/`clobber` constraints, `%N`/`%%` templates, and target intrinsics behind unsafe contexts. The interpreter emulates the listed common integer asm instructions and rejects other instructions/templates as native-only; arbitrary `extern` canes are native-only beyond the runtime whitelist and aggregate pointer reads/writes are unsupported in the interpreter.
4. **Standard library surface:** implemented — compiler-native generic smart pointers/arenas/collections (fixed-size generic `Array<T,N>` with literal/filled/new creation, bounds-checked indexing, iteration, clone/equality, cleanup and compile-fail cases; insertion-ordered bucketed `Map`/`Set` with structural hashing; `Deque`; independent clone for `Cell`/`RefCell`/`Arena`/`Deque`; `arena-set!` returns `Bool`), strings helpers/builders, `Iterator` contract with `for` over custom iterators, task-parallel iterators, condition variables/barriers, explicit atomic orderings, and 128-bit/256-bit SIMD families. Remaining nuances: exotic target-specific SIMD/asm instructions beyond the documented surface; `Allocator` is a contract/arena wrapper not a general allocator ABI; `Array` length is a literal with no grow/shrink surface; `HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` aliases share the bucketed implementation.
5. **Parity:** interpreter mirrors native behavior for all new language and standard-library surfaces covered by the conformance suite, including checked arithmetic, IEEE float division, mutable captures, stored/closure views, `Array`/`Map`/`Set`/smart pointers/SIMD, and the asm integer subset. Remaining differences are listed under remaining work below and in `docs/SPEC.md` §17: eager interpreter tasks, async native-only UDP/DNS/TCP, extern whitelist, aggregate pointer limits, native-only asm templates outside the emulated integer subset, immutable capture snapshots, and crips-compiler subset limits.
6. **Performance:** current-main benchmark rerun verified and committed (see `benchmarks/REPORT.md`); all five workloads beat Blood and Rust, including `matmul` 25.05 ms vs 48.85/44.54 ms. The earlier matmul caveat is closed.

### Known deviations from the long-term design baseline

- Whole-program loading/checking with no separate-compilation interface files
  (`.cripi`), no cross-unit PGO, and source import cycles are loaded once rather
  than diagnosed. `const`/`static` are lazy runtime-once initializers, not
  compile-time evaluated: native uses `pthread_once` process-lifetime storage
  and may inline literal primitive consts/statics; the interpreter memoizes
  first use and deep-copies value containers while preserving shared handles.
  Native storage has no deterministic exit drop; avoid initialization cycles.
- No per-field/case visibility; constructors/cases share one global namespace.
  Contracts have no associated blueprints/types; orphan/local coherence and full
  generic-overlap checks are not enforced; custom `Error-From` conversion is not
  implemented (only `Text` → `Problem`).
- `view`/`edit` are statically tracked with hidden region schemes and no runtime
  lease tracking. Loop moves use a repeated-iteration fixed point and
  closure/stored views are validated with diagnostics, but the seed borrow
  checker remains approximate (NLL/path/alias precision, last-use propagation
  through closures/helpers, fixed-point cap) and is not a mechanized
  lattice/soundness proof.
- Mutable closure captures are implemented via shared refcounted locked cells in
  both seed backends, with whole-binding `put!` cleanup re-arming and capture
  discovery for `put!`-only captures; immutable captures remain snapshots
  (value-cloned in native). Shared cells synchronize whole-variable reads/`put!`
  but not concurrent interior mutation of an enclosing collection.
- `Transfer`/`Share` are built-in structural marker derivations, not
  user-implementable contracts in Prelude. Structured tasks have no language
  cancellation token/propagation at `await`; cancellation is library-level.
- Sanitizers are supported (`--sanitize[=SPEC]` / `CRIPS_SANITIZE`) and
  `tests/run_native_tests.sh` defaults to `address,undefined`; TSan mode is
  `CRIPS_SANITIZE=thread`. This is empirical evidence, not a mechanized proof.
- Macro hygiene is binder hygiene only (free template symbols resolve at use
  sites), and macros are pure/fuel-limited. The crips-written compiler is a
  documented subset (fixed point verified; export visibility not enforced;
  macro helpers subset).
- The safety case is an engineering argument plus tests/sanitizers and does not
  constitute a complete mechanized formal soundness or 1.0 proof.

### Remaining work and open gaps

This is the consolidated remaining-work list. Earlier audit defects
(loop-carried moves, closure/stored-view escapes, mutable-capture divergence,
arithmetic parity/safety, `static`/`const` initialization identity, detached
async helpers, and feature/benchmark/sanitizer coverage) are fixed and
regression-tested; their evidence is summarized in `docs/ARCHITECTURE.md` §6.1.
The items below are not claimed fixed.

**1. Full crips-compiler parity (retiring the Rust seed).** The end goal is
crips in crips: `compiler/` must become the complete compiler and
`compiler-rust/` only the historical bootstrap seed. `compiler/compiler.crips`
currently implements the documented subset in `docs/SPEC.md` §16.4 and reaches a
verified fixed point for that subset. Remaining work before the Rust seed can be
retired:
- Enumerate and implement the full seed surface, not only the current subset
  categories: complete syntax/type/checker/ownership parity, complete builtins
  and diagnostics, runtime panic/assert behavior, and CLI/tool behavior parity
  as required.
- Implement `lib/` standard-library set support (the crips compiler currently
  has only its own prelude subset), dynamic `(any Contract)` dispatch, unsafe
  gating (the crips compiler currently accepts unsafe syntax/definitions without
  gating), async and full concurrency APIs, and SIMD.
- Enforce export visibility (currently parsed but ignored).
- Close macro gaps: `gensym`, text helpers, arbitrary list/atom predicates,
  full quasiquote depth handling, macro-local recursion, and definition-site
  hygiene for non-binder template symbols.
- Replace remaining runtime-exit temporary reclamation with dedicated drop
  guards where needed, and bring crips-compiler diagnostics/error behavior to
  seed parity.
- Extend crips-compiler test coverage to match the seed surfaces, and define
  explicit acceptance criteria/definition of done for full crips-compiler parity
  (which seed features/libraries/CLI/tests must pass before retiring
  `compiler-rust/`).

**2. Language, checker, and coherence.** Execution plan:
`docs/plans/crips-item2-language-checker-coherence-plan.md`.
- Language-level cooperative task cancellation tokens and propagation at
  `await` (currently library `Async` cancel/timeout and
  `Concurrency.CancellationToken` only).
- Custom `Error-From` conversion in backends (currently checker hook only;
  only `Text` → `Problem` works in `?`).
- Orphan/local coherence rule, full generic-overlap coherence, and
  duplicate/ambiguous contract-method resolution (method names currently
  resolved globally by fixed search order).
- Contract associated types/blueprints; per-field/per-case visibility;
  per-field constructor namespaces.
- User-implementable `Transfer`/`Share` contracts (currently built-in derived
  markers only); safe `Mutex<T>`/`RwLock<T>` constructors/methods beyond library
  wrappers where required.
- Borrow/view checker precision: NLL/path/alias precision, last-use propagation
  through closures/helpers, region-scheme precision outside recorded schemes,
  and removal/formalization of the 64-pass fixed-point cap.
- Full definition-site macro hygiene (free template symbols currently resolve at
  use sites) and renaming of typed template `let`/`var` and complex binding
  shapes.
- Compile-time evaluation for `const`/`static`, deterministic exit-drop
  semantics for static storage, and defined initialization-cycle behavior.
- Front-end infinite-size recursive blueprint check (currently rejected later by
  the native C compiler), and user-written `(Task T)` type annotations (currently
  not resolved by the seed checker).
- Explicit, comprehensive semantics/tests for remaining arithmetic edge cases
  (`abs` on signed `MIN`, out-of-range shift counts, and other C signed-overflow
  edges).

**3. Separate compilation and compilation scaling.**
- `.cripi`-style interface files containing public types, contracts, inferred
  region schemes, layouts, and generic bodies.
- Separate checking/specialization per set instead of whole-program loading only;
  dedicated import-cycle diagnostics (cycles are currently loaded once).
- Cross-unit PGO and the plan's compile-time controls for specialization,
  set-interface caching, incremental checking, generic reuse, parallel
  compilation, and compile-time benchmarks.

**4. Interpreter/native parity.**
- Interpreter tasks are eager: no stackful suspension, work stealing, blocking
  pool, auto-join of un-awaited tasks, concurrent channel blocking, or real
  race modeling.
- Async UDP/DNS/TCP are native-only; the interpreter emulates async file jobs
  only.
- Arbitrary `extern` canes are native-only beyond the runtime whitelist.
- Aggregate pointer reads/writes are unsupported in the interpreter.
- Inline `asm` emulates only the listed integer instructions/templates; other
  templates are native-only.
- Immutable closure captures remain snapshots/value clones in native while the
  interpreter shares binding cells.

**5. Runtime, concurrency, and memory-model limits.**
- OS `getaddrinfo` already in progress remains uninterruptible while its
  abandoned result is discarded.
- Shared mutable capture cells synchronize whole-variable reads/`put!`, not
  concurrent interior mutation of an enclosing collection; explicit synchronized
  types are required for that.
- 256 KiB task stacks can overflow under deep recursion/large frames.
- Panics abort without guaranteed cleanup; raw `alloc` memory is not tracked by
  the allocation registry.
- Programs must not rely on C's unspecified function argument evaluation order
  compared with the interpreter's left-to-right order.
- TSan/ASan/loom-style exhaustive verification is absent; sanitizer evidence is
  empirical, and `LeakFree` still uses `crips_runtime_cleanup` as a safety net.
- Escaped `(any Contract)` handles clear writeback origin and fall back to copy
  semantics; generic dynamic dispatch enumerates concrete program types at
  compile time.

**6. Standard library, contracts, and surface breadth.**
- The broader contract catalog from §12 (equality, ordering, hashing, formatting,
  conversion, collection building, copying, cleanup, iteration, error
  conversion, `Transfer`, `Share`) is not implemented as named contracts;
  operations are plain canes/builtins or set-local helpers. Current declared
  contracts are only `Release`, `Copy`, `Iterator`, and `Allocator`.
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
- No mechanized formal soundness/1.0 proof; borrow/view checker approximations
  remain part of the trusted argument.
- Add regression/adversarial coverage for every fix above and keep default
  ASan+UBSan, TSan, crips-compiler fixed-point, and benchmark checks passing.
- §17 Definition of done remains the release bar: safe code cannot cause memory
  unsafety/UB/data races; every plan feature is specified/implemented/documented/
  tested (views, hidden lifetimes, generics, contracts, typed errors, `?`, panic
  semantics, macros, structured tasks, cancellation, unsafe, standard library);
  the crips-written compiler self-hosts, performance beats Blood and Rust, and
  interpreter/native are in parity.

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
