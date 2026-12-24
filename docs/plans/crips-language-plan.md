# crips — Full Language Plan

**Status:** design baseline + implementation status  
**Date:** 2026-12-23 (baseline) · implementation status updated 2026-12-24  
**Working name:** crips

## 0. Implementation status (2026-12-24)

A working v0.1 bootstrap exists and is committed (`db54356`). It is not a
complete implementation of the 1.0 goals; the plan below remains the target.

### What exists now

- **Compiler (Rust seed, `compiler/`):** S-expression reader, hygienic pure macro
  expander with fuel/depth limits, set/import resolver, local type inference,
  blueprints/records/choices/generics with defaults, pattern matching and
  exhaustiveness checking, contracts (default methods, `where` bounds, static
  and dynamic `(any Contract)` dispatch), `Outcome`/`?` error conversion, unsafe
  blocks and C `extern` FFI, and an ownership/territory checker (take moves,
  immutable-edit rejection, stored-view last-use conflict detection, view-escape
  rejection, region schemes, Task `Transfer`/`Share` capture checks).
- **Execution:** tree-walking interpreter shared with the compiler's typed
  tables (`crips test`, `run --interp`, REPL) and a native backend lowering to
  C11 compiled by clang/LLVM (`-O3 -march=native -flto -s`). Native supports
  closures, monomorphized generics, static + native dynamic dispatch,
  pthread-backed `spawn`/`await`, FFI externs with asm-aliased symbols, and
  text/bytes/list/read/write/parse builtins. Range analysis elides provably safe
  overflow checks; checked multiply-add fusion; checked unsigned self-tail
  accumulator lowering.
- **Self-hosting bootstrap (`selfhost/`):** `selfhost/compiler.crips` is a
  crips-written compiler for the core imperative subset. `selfhost/build.sh`
  drives Rust seed → stage1 → stage2 → stage3 and verifies byte-identical
  stage2/stage3 C output (fixed point); self-compile ~740 ms. The
  S-expression reader/parser/renderer is also in crips (`lib/Reader.crips`).
- **Tooling:** `crips check/build/run/test/fmt/repl/doc/new/bench/lsp`;
  canonical comment-preserving formatter; docs generator showing region
  schemes; package manifest `crips.pkg` + SHA-256 `crips.lock`; LSP diagnostics
  and formatting over stdio; benchmark runner.
- **Standard library:** Prelude plus crips sets `Math`, `TextUtil`, `Json`,
  `Result`, `Csv`, `Path`, `Collections`, `Random`, `Http`, `Reader`.
- **Verification:** 60 conformance tests (16 files) + 11 compile-fail
  ownership/type cases = 71/71 passing; 10 formatter tests; 8 native examples
  clean under ASan+UBSan (leak detection disabled; leaks are safe by design).
- **Benchmarks (5 identical workloads, verified checksums):** geomean 1.16×
  faster than Blood 0.0.22 and 1.07× faster than Rust 1.100.1; stripped binaries
  5.6–6.8 KB (13.6× smaller than Blood, 45× smaller than Rust); clean compile
  55–69 ms (11.1× / 26.1× faster). Raw results in `benchmarks/REPORT.md` and
  `benchmarks/out/`.

### Milestone status

| Milestone | Status | Notes |
|---|---|---|
| M0 — Specification and risk retirement | **Partial** | Syntax, formatter, basic ownership model and macro hygiene work; full formal semantics, adversarial hidden-region suite and backend-free exit gate not complete. |
| M1 — Front end and interpreter | **Mostly complete (core)** | Reader/expander/resolver/type+contract+exhaustiveness and ownership checks plus interpreter and REPL; ownership checker is pragmatic rather than the full solver across separate sets. |
| M2 — Native compiler and memory model | **Partial** | Native compiler and static/dynamic dispatch exist, but backend is C11+clang/LLVM (not direct LLVM IR), no automatic deterministic drop/`Release` lowering, no allocators, separate-set interfaces are basic. |
| M3 — Runtime, concurrency, standard library | **Partial** | pthread spawn/await and tasks; no auto-join structured scope; 10 stdlib sets and builtin collections/text/bytes; no full networking/I/O, allocator-aware collections, or package breadth from the plan. |
| M4 — Unsafe, FFI, macros, tooling | **Partial** | Unsafe/FFI, macros, formatter, REPL, doc, bench, LSP (diagnostics+formatting), local package lockfile; no hosted registry/publishing, full LSP (rename/goto/hover), or doc compile-tests. |
| M5 — Verification and release gates | **Not started** | No mechanized soundness proof, Miri-style UB checker, formal learnability gate, or full acceptance decision; only tests + ASan/UBSan audit so far. |

### Revised remaining work (priority order)

1. **Self-hosting completion:** port blueprints/choices/matching, contracts/impls,
   generics, macros, closures, tasks/FFI, type/borrow checking and LLVM IR
   lowering into the crips compiler; retire the Rust seed.
2. **Memory model completion:** automatic deterministic drop/`Release` lowering,
   allocator contracts/arena support, sound NLL region solver across sets, and
   generic-dynamic-dispatch/edit-through-`any` semantics.
3. **Runtime and stdlib breadth:** structured task auto-join, full collections /
   iterators / Unicode text / I/O / networking / JSON-parser / SQL-type breadth,
   plus a local/remote package registry with fetching and publishing.
4. **Tooling depth:** full LSP (rename, goto-definition, hover, incremental
   checking), doc tests checked at compile time, debugger/profiler, full test
   harness integration.
5. **Verification gates:** formal operational semantics + mechanized safe-core
   proof, Miri-like UB interpreter, fuzzing/differential suite, one-hour
   learnability gate, and final benchmark/acceptance report against all listed
   baselines.

## 1. Summary

crips is a statically typed, natively compiled language built around four terms:

- **Blueprint** — a type: a record, tagged choice, or generic type constructor.
- **Cane** — a function, method, or closure.
- **Set** — a module and compilation unit containing blueprints, contracts, and canes.
- **Territory** — an automatically inferred lifetime, ownership, and task region.

A **contract** is the interface mechanism: it states which canes a blueprint must support.

The design target is one language with:

- Scheme-sized S-expression syntax and a small fixed core.
- Python-like first-hour readability, local type inference, a formatter, a REPL, and direct diagnostics.
- Rust-level memory safety, data-race freedom, explicit ownership, generics, zero-cost abstraction, unsafe/FFI escape hatches, and native performance.
- No garbage collector, no exception unwinding, no inheritance, no null, and no source-level lifetime annotations.

Performance is an implementation result, not something a design document can prove. The design removes every forced runtime cost, and release acceptance is gated by a public benchmark suite against C, C++, Rust, Go, Java, JavaScript, and Python.

## 2. Goals and non-negotiables

### 2.1 Learnability

- One syntax: true prefix S-expressions.
- A small core of special forms; ordinary operations are canes from the prelude and standard library.
- Local type inference inside canes. Public signatures are explicit.
- Lifetime/territory relations are never written by users.
- One canonical formatter. Formatting is not configurable.
- Beginner code uses `let`, `var`, `if`, `match`, records, canes, `Outcome`, and tasks. Generics, contracts, macros, unsafe, and custom allocators are available without changing the language.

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
- Explicit SIMD plus automatic vectorization, multicore structured tasks, direct C interop, and allocator control.
- Whole-program optimization options across separately compiled sets: monomorphization, inlining, LTO, and PGO.

### 2.4 Explicit non-goals

- No inheritance or class hierarchy.
- No garbage collector.
- No exceptions or catchable panics.
- No `null` or truthiness.
- No runtime metaprogramming or arbitrary compile-time I/O inside macros.
- No detached tasks.
- No source-level lifetime annotations.

## 3. Vocabulary

| Term | Definition |
|---|---|
| **Blueprint** | Defines a record or a tagged choice. Blueprints are nominal, generic, and recursive through `Box`. |
| **Contract** | A named behavioral interface. It can require canes, associated blueprints, and default canes. |
| **Cane** | A callable operation. Named canes, methods, and anonymous closures are all canes and are first-class values. |
| **Set** | A module and separate compilation unit. It owns blueprints, contracts, implementations, canes, and constants. |
| **Territory** | The scope that owns values and bounds views. Every cane call, block, and task opens one implicitly. Users never name or declare territories. |

Supporting terms: `view` is a shared read-only reference, `edit` is an exclusive reference or exclusive loan, and `take` is ownership transfer into a cane.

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
- The core language does not depend on user macros. Prelude forms such as `for` may expand to core forms, but core semantics remain fixed.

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
- Custom cleanup implements `Release` with `(cane release ((self (edit Self))) ...)`. Release must be infallible. Types whose close operation can fail provide an explicit `close` cane returning `Outcome`; automatic cleanup is best-effort, matching operating-system and standard-library conventions.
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
- Blocking syscalls and foreign blocking calls go through an explicit blocking pool. CPU-bound code runs directly on worker threads and parallelizes through spawned tasks and parallel iterators.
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

## 10. Unsafe code and foreign interfaces

### 10.1 Unsafe

`unsafe` blocks and unsafe cane declarations unlock:

- raw pointers and pointer arithmetic;
- unchecked indexing, casts, and arithmetic intrinsics;
- manual allocation and deallocation;
- inline assembly and target intrinsics;
- calling unsafe canes and foreign functions;
- implementing marker contracts with invariants the compiler cannot prove.

An unsafe cane documents its safety contract. Callers must satisfy it. Safe code cannot cause undefined behavior unless it violates an unsafe contract through an exposed unsafe API. The standard library uses unsafe internally and exposes only safe interfaces.

### 10.2 Layout and ABI

- Blueprints can request explicit C layout or custom alignment/packing for FFI and low-level performance.
- C ABI declarations and exports are first-class.
- Panics abort, so no crips unwinding crosses foreign boundaries.
- Ownership crossing FFI is explicit. Borrowed foreign pointers are raw pointers inside unsafe code or wrapped in audited safe handle blueprints.
- Linking native libraries, static/shared library selection, symbol visibility, and target-specific calling conventions are build-system features.

## 11. Sets, packages, and tooling

### 11.1 Sets

- A set is one source file and one compilation unit.
- Top-level forms are declarations: `use`, `export`, `blueprint`, `contract`, `implement`, `cane`, `const`, `static`, tests, and syntax definitions.
- Top-level executable statements are forbidden.
- Imports are selective, whole-set, or aliased. Name collisions are errors. Import cycles are forbidden.
- Exports are explicit. Non-exported declarations are private to the set.
- `const` values are evaluated at compile time. `static` values are immutable and must be safely shareable. Mutable global state uses synchronized interior-mutable blueprints with compile-time-valid initializers.

### 11.2 Packages

- A package is a versioned collection of sets with a manifest and lockfile.
- Dependencies are content-addressed and builds are reproducible. Vendoring and private registries are supported.
- Separate compilation uses set interfaces containing public types, contracts, inferred region schemes, layouts, and generic bodies needed for cross-set specialization.
- Tests and benchmarks live inside sets and are run by the tool. Property tests, snapshot tests, and compile-fail tests are first-class.

### 11.3 Tooling

A single `crips` driver provides:

- `build`, `run`, `test`, `bench`;
- `fmt` with one canonical formatting style;
- `doc` with examples checked as compile tests;
- dependency resolution, locking, publishing, and auditing;
- a language server with incremental checking, formatting, rename, go-to-definition, and ownership diagnostics;
- a REPL using the same parser, type checker, and evaluator semantics as compiled code.

Debug builds emphasize fast incremental compilation and checks. Release builds enable LLVM optimization, monomorphization, LTO, PGO, and optional target-specific tuning.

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
- Platform and FFI: operating-system bindings, C interop helpers, SIMD types, and low-level intrinsics behind unsafe APIs.

Standard-library blueprints obey the same contracts and visibility rules as user code. No standard-only language magic is exposed without documented compiler intrinsics.

## 13. Compiler architecture

The compiler is implemented initially in Rust and targets LLVM. The toolchain consists of:

1. **Reader:** source text to syntax objects with byte-accurate locations, comments, and formatting metadata.
2. **Expander:** hygienic macro expansion in a sandboxed pure compile-time evaluator.
3. **Resolver:** sets, names, visibility, imports, and binding scopes.
4. **Type and contract checker:** local inference, generics, contract solving, coherence, exhaustiveness, and dispatchability.
5. **Territory and ownership checker:** inferred lifetime/region constraints, moves, loans, captures, drops, and task transfer rules.
6. **MIR:** typed, ownership-annotated intermediate representation with drop elaboration, monomorphization, and explicit territory scopes.
7. **Backend:** LLVM IR generation, target layout, ABI lowering, runtime calls, and object emission.
8. **Linker driver and package manager:** native linking, set interfaces, dependency graphs, reproducible caches, and build metadata.

Set interface files contain everything needed for separate checking and specialization without re-reading private bodies. The inferred region scheme is part of every public signature and is shown in documentation and diagnostics on demand.

## 14. Verification and acceptance

### 14.1 Safety verification

- A formal operational semantics for the safe core, including territories, views, moves, drops, contracts, and tasks.
- A mechanized soundness proof of progress and preservation for the safe core: well-typed safe programs do not get stuck and do not violate memory or data-race safety.
- A conformance suite covering parser, macros, hygiene, type inference, coherence, region inference, borrow conflicts, drops, panic behavior, task isolation, and FFI.
- A Miri-like undefined-behavior interpreter and sanitizer instrumented runtime used against unsafe and standard-library tests.
- Scheduler stress tests and a deterministic concurrency model checker for synchronization primitives.
- Fuzzing for parser, expander, type/region checker, package metadata, and FFI bindings.
- Adversarial tests for hidden region inference: stored views, returned views with multiple origins, higher-order canes, closures, contracts, tasks, and separate compilation.

### 14.2 Performance verification

The benchmark suite measures:

- startup and binary size;
- integer/float loops and bounds-check elimination;
- allocation-heavy and collection workloads;
- string and byte processing;
- generic abstraction and dynamic dispatch;
- structured task spawn/await, CPU scaling, and channel throughput;
- async network I/O latency and throughput;
- FFI call overhead and memory footprint;
- incremental and clean compile time.

Every workload runs with optimized builds and documented settings against current C, C++, Rust, Go, Java, JavaScript, and Python baselines. Release acceptance requires:

- the highest geometric-mean score across the suite;
- no headline workload more than 5% behind the best baseline outside statistical noise;
- leading startup, memory footprint, and async I/O latency;
- published raw results and reproducible hardware/software configuration.

### 14.3 Learnability verification

- A Python programmer with no Scheme experience can write, run, and test a small record-and-choice program within one hour using only the guide, formatter, and diagnostics.
- Public error-message tests ensure diagnostics state the problem, the cause, and a concrete fix without exposing internal region variables.
- Every public standard-library blueprint and cane has a checked example.

## 15. Implementation milestones

These are build-order milestones, not optional feature cuts. Version 1.0 requires all of them.

1. **M0 — Specification and risk retirement**
   - Final grammar, core operational semantics, parser, formatter.
   - Formal region/ownership model and adversarial inference suite.
   - Macro hygiene model and pure compile-time evaluator specification.
   - Exit: region inference handles every planned form without annotations; no backend code started before this passes.

2. **M1 — Executable front end and interpreter**
   - Reader, expander, resolver, type/contract checker, ownership/territory checker.
   - Tree-walking or bytecode interpreter for conformance testing; REPL prototype.
   - Core blueprints, contracts, pattern matching, outcomes, views, clones of ownership rules.
   - Exit: conformance suite passes in checked mode; diagnostics meet message standard.

3. **M2 — Native compiler and memory model**
   - MIR and LLVM backend; boxes, collections, moves, drops, `Release`, `Copy`, static and dynamic dispatch.
   - Separate sets and interfaces; generics and cross-set specialization.
   - Exit: native test suite matches interpreter semantics; safety conformance passes.

4. **M3 — Runtime, concurrency, and standard library**
   - Stackful task runtime, work-stealing, I/O integration, blocking pool, cancellation.
   - Synchronization primitives, channels, `Transfer`/`Share`, atomics.
   - Complete core and standard sets; allocator support; package manifest and build driver.
   - Exit: concurrency, leak, stress, and safety suites pass.

5. **M4 — Unsafe, FFI, macros, and tooling**
   - Raw pointers, unsafe checking, C ABI, layout controls, inline assembly/intrinsics.
   - Hygienic macros, compile-time evaluator, formatter, docs, language server, REPL parity.
   - Exit: FFI and unsafe suites pass; formatter is idempotent; docs examples compile.

6. **M5 — Formal verification and release gates**
   - Mechanized safety proof and UB tooling complete.
   - PGO/LTO pipeline, SIMD and parallel iterators tuned.
   - Full benchmark and learnability gates pass.
   - Exit: crips 1.0 release.

## 16. Engineering risks and controls

1. **Hidden territory inference across separate sets is the hardest technical risk.** Public signatures include hidden region schemes; higher-order canes, closures, contracts, and stored views exercise the solver. Control: formalize and test this before backend work. Source authors never write annotations, and there is no runtime fallback.
2. **Native performance of stackful tasks.** Control: runtime prototypes early in M1/M2, assembly context-switch implementation, worker-local scheduling, benchmark gates, and optimization of task creation and suspension.
3. **Macro safety and reproducibility.** Control: pure sandbox, fuel limits, deterministic evaluator, hygiene tests, no ambient capabilities.
4. **Unsafe soundness surface.** Control: small audited unsafe core in the standard library, Miri-style UB checks, sanitizer builds, soundness proof, and public unsafe review requirements.
5. **Compile-time growth from specialization and inference.** Control: set-interface caching, incremental checking, generic MIR reuse, parallel compilation, and explicit compile-time benchmarks in the release gate.

## 17. Definition of done

crips 1.0 is complete when all of the following are true:

- A safe program cannot cause memory unsafety, undefined behavior, or data races.
- Every feature in this document is specified, implemented, documented, and tested: views, hidden lifetimes, generics, contracts, typed errors, `?`, panic semantics, macros, structured tasks, cancellation, unsafe, FFI, packages, and tooling.
- The compiler has passed the formal safe-core soundness proof and the unsafe UB test program.
- The public performance suite meets the acceptance thresholds against all comparison languages.
- The learnability gate passes for a beginner with Python experience but no Scheme or Rust background.
- The formatter, REPL, language server, documentation generator, test runner, benchmark runner, package manager, and release compiler ship together as one toolchain.
