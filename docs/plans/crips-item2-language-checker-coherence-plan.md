# crips Item 2 Plan — Language, Checker, and Coherence

**Status:** completed (2026-12-24); see `docs/plans/crips-language-plan.md`,
`docs/SPEC.md`, and `docs/ARCHITECTURE.md` §6 for final evidence.
**Date:** 2026-12-24  
**Scope:** complete item 2 of
`docs/plans/crips-language-plan.md` ("Language, checker, and coherence") and
close every gap listed there and in `docs/SPEC.md` §17 items 2–10 that belongs
to that item.

---

## 0. Purpose, scope, and constraints

### 0.1 Purpose

This plan turns the remaining language/checker gaps into shippable, documented,
tested work. Closing item 2 means:

- the language rules are complete enough to express the long-term design;
- the checker is sound, precise, deterministic, and not dependent on hidden
  approximations or fixed pass caps;
- diagnostics for invalid programs are deliberate rather than accidental;
- `docs/SPEC.md`, `docs/ARCHITECTURE.md`, and the language plan describe what
  is actually enforced;
- all existing and new tests pass in native and interpreter modes, under
  ASan+UBSan and TSan where applicable, and the performance requirement still
  holds.

### 0.2 Gap-to-workstream map

| Gap from item 2 / §17 | Workstream |
|---|---|
| Task cancellation tokens and propagation at `await` | **L5** |
| Custom `Error-From` conversion through `?` | **L3** |
| Orphan/local coherence, generic-overlap coherence, duplicate/ambiguous contract-method resolution | **L1** |
| Contract associated types/blueprints | **L1** |
| Per-field/per-case visibility and constructor namespaces | **L2** |
| User-implementable `Transfer`/`Share`; safe `Mutex<T>`/`RwLock<T>` APIs | **L4** |
| Borrow/view checker precision: NLL/path/alias, last-use through closures/helpers, region schemes, remove 64-pass cap | **L6** |
| Full definition-site macro hygiene; typed `let`/`var` and complex binding-shape renaming | **L7** |
| Compile-time `const`/`static`, deterministic static exit drops, defined initialization cycles | **L8** |
| Front-end infinite-size recursive blueprint check | **L9a** |
| User-written `(Task T)` type annotations | **L9b** |
| Arithmetic edge-case semantics and tests (`abs` on signed `MIN`, shift counts, conversions, other C signed-overflow edges) | **L10** |

### 0.3 Scope boundaries

In scope:

- Rust seed compiler (`compiler-rust/src/{sexpr,ast,expand,ty,check,borrow,interp,codegen}.rs`,
  `compiler-rust/src/runtime.c`, `compiler-rust/src/main.rs` where CLI/diagnostics
  are affected);
- Prelude and standard-library definitions needed by this item:
  `lib/Prelude.crips`, `lib/Concurrency.crips`, `lib/Async.crips` (plus any
  set whose existing tests need migration);
- tests under `tests/conformance/`, `tests/compile_fail/`, `tests/native/`,
  `tests/native_fail/`, and the relevant harnesses;
- documentation in `docs/SPEC.md`, `docs/ARCHITECTURE.md`,
  `docs/plans/crips-language-plan.md`, and `README.md` counts/descriptions.

Out of scope (tracked by other items in the language plan):

- Item 1: implementing the same features in `compiler/` / retiring
  `compiler-rust/`. New syntax/semantics must be recorded in SPEC and in a
  "crips-compiler port delta" list, but only the seed compiler is required to
  implement them here.
- Item 3: separate compilation, `.cripi` interface files, import-cycle
  diagnostics, cross-unit PGO.
- Item 4: real suspendable/parallel interpreter tasks. L5 still models
  cancellation state deterministically in the eager interpreter so the
  language semantics and tests are defined there.
- Item 5: general runtime/memory-model limits not named above (e.g. making
  `getaddrinfo` interruptible, task stack growth, panic unwinding).
- Item 6: the broad standard-library contract catalog beyond the contracts
  explicitly introduced here (`Error-From`, `Transfer`, `Share`, and the
  standard cancellation error/token). Broader `Show`/`Eq`/etc. catalog work
  stays in item 6.

### 0.4 Working rules

- Lock the SPEC wording for each language surface change before implementing
  it; exact syntax choices below are proposals to be finalized in that SPEC
  edit.
- Every workstream lands with: implementation, positive tests, negative
  diagnostics, native/interpreter coverage, SPEC update, ARCHITECTURE update,
  and removal/adjustment of the corresponding §17 limitation text.
- Do not claim a gap closed based only on a happy-path test. Each negative
  case needs a `tests/compile_fail/<name>/input.crips` + `expected.txt`, or a
  `tests/native_fail/*.crips` + `.expected` where the failure is a runtime
  trap.
- Default verification after every merge:
  `bash tests/run_tests.sh`,
  `bash tests/run_native_tests.sh` (ASan+UBSan),
  `CRIPS_SANITIZE=thread bash tests/run_native_tests.sh`,
  `bash compiler/build.sh`, `bash compiler/tests/run.sh`.
- Run `node benchmarks/measure_crips.mjs --runs 7` after work that can affect
  generated code or runtime size (L5, L4, L8, L10, L1/L3 where codegen side
  tables change) and before the final close-out.
- Keep the safety case honest: L6 formalizes the borrow algorithm and its
  termination argument but does not claim a mechanized machine-checked proof;
  ARCHITECTURE must say what is assumed.

---

## 1. Baseline and exit criteria

### 1.1 Baseline (current committed snapshot)

From `docs/plans/crips-language-plan.md` and `docs/ARCHITECTURE.md` §6:

- Conformance: 51 files, 185 tests passed; compile-fail: 54 cases passed.
- Native fixtures: 53 passed with `CRIPS_SANITIZE=address,undefined` and with
  `CRIPS_SANITIZE=thread`.
- Crips-written compiler: 23 valid / 48 rejected tests, fixed point
  byte-identical.
- Benchmarks: geomean 1.356x faster than Blood, 1.250x faster than Rust;
  binaries 10.61x / 35.33x smaller; all five workloads ahead.

### 1.2 Definition of done for this plan

All of the following must be true before item 2 is marked complete:

1. Every workstream L1–L10 meets its own acceptance criteria below.
2. `docs/SPEC.md` grammar/semantics sections describe the new surfaces and no
   longer list these gaps in §17. Items that remain (whole-program compilation,
   interpreter task model, docs/verification limits outside this item) stay
   and are renumbered cleanly.
3. `docs/ARCHITECTURE.md` describes the new checker/macro/const/cancellation
   design, the safety argument updates, and fresh verification evidence.
4. `docs/plans/crips-language-plan.md` item 2 is marked complete (or split
   only if a genuinely deferred sub-gap remains; it must not silently keep a
   gap that is claimed fixed).
5. The full test matrix passes, including new tests in both native and
   interpreter modes where the feature is observable there, and concurrency
   tests pass repeatedly with `CRIPS_WORKERS` variations and TSan.
6. The performance gate passes: all five workloads still beat Blood and Rust
   with identical checksums and no binary-size/compile-time regression beyond
   the recorded thresholds; `benchmarks/REPORT.md` is refreshed if runtime/codegen
   changed.
7. The crips-written compiler still builds to a fixed point and passes its
   suite (new seed-only syntax stays a documented item-1 delta).

---

## 2. Sequencing and milestones

Workstream dependencies:

- **L1** is foundational for **L3** (Error-From contract), **L4**
  (`Transfer`/`Share` as contracts and bounds), and **L5** (bound checks on
  cancellation APIs); L6's contract-scheme work uses L1's method/contract
  model.
- **L2**, **L7**, **L8**, **L9**, **L10** are independent of L1 and can run in
  parallel with it, subject to shared file overlap in `ast.rs`/`check.rs`/`ty.rs`.
- **L4** precedes or lands with **L5** (token types and task handles need
  Transfer/Share classification and bounds).
- **L6** can start with design/refactoring alongside L1, then integrate
  contract schemes after L1 lands.

Milestones:

- **M0 — Design lock and baseline** (short): baseline test run; lock SPEC
  proposals for visibility spelling, associated types, method qualification,
  `Error-From` signature, `Transfer`/`Share` surface, cancellation surface,
  const/static restriction, and shift/`abs`/conversion semantics; create a
  "crips-compiler port delta" section. Record decisions in SPEC/ARCHITECTURE
  notes before code changes.
- **M1 — Low-risk language gaps:** L9 (recursive layout + `(Task T)`), L10
  (arithmetic semantics/tests), L2 (visibility + constructor namespaces).
- **M2 — Contract foundation and conversion:** L1, then L3.
- **M3 — Cross-task contracts and cancellation:** L4, then L5.
- **M4 — Macro and const/static semantics:** L7, L8.
- **M5 — Borrow/region precision:** L6 (start refactor earlier if reviewers
  are available).
- **M6 — Hardening and close-out:** full matrix, TSan stress, benchmarks,
  SPEC/ARCHITECTURE/plan cleanup, fresh verification evidence.

Each milestone ends with the default verification commands and a SPEC update;
no milestone may remove old limitation text before its replacement behavior is
tested.

---

## 3. Workstream details

### L1 — Contract model, associated types, coherence, method resolution

**Current state.** `ContractDef` has only type parameters and methods
(`compiler-rust/src/ast.rs`); `ContractInfo`/`ImplInfo` are registered in
`check.rs` (`register_contracts`, `register_impls`). Implementations are keyed
by a display string and duplicate check is `key` equality; there is no
defining-set check and no generic overlap check. Method calls in
`try_contract_call` scan all contracts containing the method name and pick the
first contract that unifies with arguments. `?` has an `Error-From` hook based
on `impl_exists`. `Self` is only valid in contract/impl signatures.

**Target design (lock exact spelling in SPEC before coding).**

1. **Associated blueprints/types in contracts.**
   - Contract member syntax: `(associated Name)` (repeated as needed, optional
     bounds to be expressed through existing `where`/bound syntax where
     supported). Contract methods may mention the associated blueprint as
     `Self::Name` (and impl bindings use the same reference in signatures).
   - `implement` gains binding clauses, e.g. `(associated Name Type)`, one per
     associated declaration. Missing, extra, or duplicate bindings are errors;
     bound type is checked against any contract bound.
   - Type-level projections are allowed in method signatures, generic
     signatures, `where` bounds, and local annotations, with unification
     normalizing projections through concrete impls and through `where`
     bounds. `Self::Name` resolves using the impl's Self type and its binding.
   - Default methods may use associated types; implementations may override.
   - Generic code with `(where ((Container C) ...))` can name projected types;
     projection outside a bound/concrete impl is a compile error.
   - Dynamic `(any Contract ...)`: reject a dynamic handle whose contract has
     associated types that are not fixed by the handle's explicit existential
     arguments. Add explicit existential associated bindings in `(any ...)`
     syntax (exact spelling finalized in SPEC) and test dynamic dispatch when
     all associated types are erased; unbound projections in dynamic calls are
     diagnosed instead of producing an arbitrary type.
   - Codegen/interp: associated types are compile-time-only; monomorphization
     and existing `Ty` substitution carry the concrete bindings. No runtime
     representation needed unless the existential encoding requires vtable
     entries for bound methods.

2. **Method resolution by contract, not first-match.**
   - Index methods by `(contract canonical name, method name)`.
   - Unqualified call `(m args...)` collects all contracts in scope/bounds and
     concrete impls whose method named `m` has matching arity and unifiable
     receiver; require exactly one applicable candidate. Zero candidates keeps
     the current unknown-name/type diagnostic; two or more is an explicit
     ambiguity error naming all candidate contracts and source locations.
   - Add a contract-qualified call spelling approved in SPEC (recommended
     `(Contract::method args...)`, avoiding existing dot set-namespace syntax)
     for disambiguation and explicit bound dispatch. Qualification resolves
     only methods declared in that contract, checks visibility/imports, and
     respects dynamic `(any Contract)` dispatch.
   - Default-method and impl-method walking must use the same candidate table;
     `where` bounds and receiver-family dispatch use the contract identity,
     not a short-name string searched globally.
   - Update existing tests/examples if any rely on accidental first-match; add
     tests with two contracts declaring the same method name on different and
     overlapping receiver types, and with same-named methods requiring
     qualification.

3. **Orphan/local coherence.**
   - Every blueprint/contract records its defining set (`ContractInfo.set`
     exists; add equivalents where missing for blueprints and built-in type
     ownership). Compiler built-ins are owned by `Prelude`; standard-library
     sets own their declared blueprints; types are local to the set that
     declares them.
   - An `implement Contract Type` is legal only if the implementation's
     containing set defines the contract or the outer type constructor being
     implemented (generic arguments do not make an implementation local).
     Built-in types follow the same ownership table; tests in user sets may
     implement locally declared contracts for built-ins, matching current
     tests, but may not implement Prelude/stdlib contracts for foreign types.
   - Emit a diagnostic naming the contract set, type set, and required
     location for an orphan implementation.

4. **Generic-overlap coherence.**
   - Normalize impl heads: contract identity plus target type with generic
     parameters alpha-renamed; include contract type parameters if generic
     contracts are implemented with parameters.
   - Two implementations for the same contract overlap if their target type
     patterns unify (structural unification over constructors, parameters,
     tuples/names/built-ins). If they can overlap, reject with a diagnostic
     showing both impl locations; `where` bounds do not make overlapping impls
     disjoint. Exact duplicates remain rejected as they are today.
   - Coherence is whole-program today (and stays compatible with future
     `.cripi` interface data); store defining set and template information in
     `Program` tables.

**Implementation steps.**

- `ast.rs`: extend `ContractDef` with associated declarations; add projection
  type-expression variant; add associated bindings to `ImplementDef`; add
  qualified method-call head parsing support if required by chosen syntax.
- `ty.rs`: add associated/projection type representation, normalization,
  display, substitution, occurs/unification hooks; extend `ImplInfo`/contract
  metadata with defining set and canonical target template.
- `check.rs`: register contracts/associated declarations first; resolve
  associated references under contract `Self`; register impl bindings and
  validate completeness/bounds; replace `try_contract_call`/`impl_exists`
  lookup with indexed resolution; add orphan/overlap validation; add
  coherence/ambiguity diagnostics with spans; update dynamic `any` checks and
  codegen side tables (`call_impls` etc.).
- `interp.rs`/`codegen.rs`: ensure qualified/dynamic dispatch and associated
  substitutions resolve through the new tables without changing runtime layout
  unless existential bindings require it.
- `lib/` and tests: adjust any ambiguous method names in existing sets/tests
  to qualified calls where needed; add contract metadata to docs.

**Tests.**

- Conformance/native: associated blueprint used in methods, default method,
  generic impl binding to type parameter, bounded generic code using
  projection, dynamic `any` with fixed associated binding(s), two contracts
  with same method name called unqualified when only one applies and qualified
  when both could; local implementations in defining set.
- Compile-fail: orphan implementation (foreign contract + foreign type),
  missing/extra/duplicate associated binding, projection outside bound,
  ambiguous unqualified method call (diagnostic lists candidates), overlapping
  generic impls (e.g. `Show (List T)` vs `Show (List Int)`, mutually
  unifiable parameterized heads), duplicate impl, dynamic handle with
  unconstrained associated type.
- Verify `crips check`, `crips test`, `crips run --interp`, and native
  fixtures agree.

**Acceptance criteria.**

- No code path chooses the first matching contract method.
- Orphan and generic-overlap rules are enforced program-wide with
  location-bearing diagnostics.
- Associated blueprints work through static, generic/bounded, default-method,
  and defined dynamic-dispatch cases; unsupported dynamic cases are explicit
  compile errors, not silent wrong types.
- All existing conformance/compile-fail/native tests pass after migrations.

---

### L2 — Per-field/per-case visibility and constructor namespaces

**Current state.** Blueprint fields and choice cases have no visibility
modifiers; all fields/cases declared by an accessible blueprint are accessible
everywhere that blueprint is accessible; all blueprint and case constructive
names share one program-wide namespace (`docs/SPEC.md` §4.2, §6.1; `ast.rs`
`FieldDef`/`CaseDef`, `check.rs` blueprint registration).

**Target design (lock exact modifier spelling in SPEC).**

1. **Visibility.**
   - Add explicit visibility markers on blueprint clauses. Recommended
     minimal, backwards-compatible syntax: default public; `(private name Type)`
     for a record field; `(private case Name fields...)` for a choice case.
     (A `public` keyword is optional sugar only if the design review wants it;
     default is public so existing stdlib/tests remain valid.)
   - A private record field may be read/written via `get`/`put!` only in its
     defining set; constructing the record positionally outside the defining
     set is rejected if any field is private (external code cannot bypass
     privacy through the constructor); destructuring/pattern-matching such a
     record outside the set is also rejected. Inside the defining set,
     everything remains available.
   - A private choice case may be constructed or matched only in the defining
     set. Outside set, naming the case in construction/pattern is rejected.
     Matching a choice that has any private cases must include an unguarded
     catch-all `_`/variable arm outside the defining set; the exhaustiveness
     checker treats hidden cases as a required catch-all and reports a clear
     diagnostic if only public cases are covered. Inside the defining set
     normal exhaustiveness applies. Case payload fields inherit case
     visibility; independent per-field modifiers inside a choice case are
     rejected (or documented as unsupported) to avoid meaningless partial
     privacy.
   - Visibility checks use the canonical defining set, not file path or import
     alias. Set-level exports remain the first gate: a non-exported blueprint
     is inaccessible regardless of field markers; exported blueprint with
     private members exposes only public surface. Diagnostics name the member,
     defining set, and use location.
   - Compiler built-ins/prelude types are unaffected; no existing set needs
     field visibility edits unless tests add private declarations.

2. **Constructor and field namespaces.**
   - Remove the single program-wide constructor/case short-name requirement.
     Constructor/case names are scoped to their blueprint (and lexical
     imports/set namespace) rather than globally unique across all blueprints.
     Duplicate case names within one choice remain errors.
   - Resolve construction/pattern constructors using expected type first
     (from annotation, return type, parameter type, match scrutinee type, or
     generic unification), then lexical imports; if still ambiguous or not
     inferable, require a blueprint-qualified spelling (final spelling in
     SPEC; e.g. `Blueprint::Case` / namespaced lookup) and emit an ambiguity
     diagnostic instead of silently choosing.
   - Field names in `get`/`put!` are already resolved relative to the
     receiver blueprint where known; make field lookup explicitly
     per-blueprint-identity so same field names in different blueprints/sets
     never collide, and ensure parser/checker handles imported and aliased
     blueprints consistently.
   - Update codegen/interp representations if constructor lookup currently
     keys globals by short name; canonical keys must include defining set and
     blueprint identity.

**Implementation steps.**

- `ast.rs`: add visibility to `FieldDef`/`CaseDef` and parser support; keep
  source order for constructor/type printing.
- `check.rs`: blueprint registration allows duplicate case names across
  different blueprints; extend constructor lookup (`ConstructorInfo`,
  expected-type resolution in expression/pattern checking) to resolve by
  expected type + lexical scope + qualified form; enforce field/case
  visibility in `get`, `put!`, construction, matching, exhaustiveness, and
  maybe destructuring; add diagnostics.
- `ty.rs`/`codegen.rs`/`interp.rs`: ensure canonical blueprint/case names are
  carried through `Ty`, `Resolved`, pattern lowering, and match helpers; no
  collision on short case names. Adjust generated C identifiers if they use
  case short names directly (must include blueprint/set disambiguator).
- `docs/SPEC.md` §4.2, §6.1, §6.3; template for multi-set conformance test
  fixture (existing `tests/conformance/Helper.crips` pattern).

**Tests.**

- Conformance/native: exported blueprint with public/private fields; access
  through public canes in defining set; choice with private case matched
  inside set; outside set with catch-all; same field/case/blueprint names in
  two sets and same case name in two blueprints resolve correctly; multiple
  imported blueprints with same case name disambiguated by expected type or
  qualification.
- Compile-fail: private field read via `get`, write via `put!`, external
  positional construction, external pattern match; private case construction
  and pattern; external match over choice with private cases and no catch-all;
  ambiguous constructor without expected type/qualification; duplicate case
  names in one blueprint; duplicate short names that should now be allowed
  across blueprints (positive test proves fix).
- Confirm visibility does not leak through set import aliases or `any`
  dispatch lowering.

**Acceptance criteria.**

- Privacy is enforced at every external access path (constructor, field
  access, `put!`, pattern, exhaustiveness).
- Constructors/cases/fields are resolved by blueprint identity and lexical
  scope, not global short-name collisions.
- SPEC and `compiler/` port-delta list updated; existing tests migrated if a
  previously accepted duplicate-name program is now resolved differently.

---

### L3 — Custom `Error-From` conversion in `?`

**Current state.** Checker has only a hook in `check.rs` (`ExprKind::Try`):
accepts identical types, `Text` → `Problem`, or any impl existence for
`Error-From` on either source/target. There is no `Error-From` contract in
Prelude, and backends (`interp.rs` and `codegen.rs` around the Try lowering)
only implement `Text` → `Problem` directly; custom conversions are not invoked.

**Target design (lock signature in SPEC).**

1. **Contract and declaration.**
   - Declare `Error-From` in `Prelude.crips` (exported). Recommended shape fits
     existing contract/receiver dispatch: a generic contract parameterized by
     the target error type, implemented for the source error type, with an
     infallible conversion method. Example shape to finalize:
     `(contract (Error-From Target) (cane error-from ((self (take Self))) -> Target))`
     — receiver ownership may be `take` (or `view` if the semantics team
     decides errors are borrowed; `take` permits zero-copy conversion and
     matches consuming `Err`). If `take` receiver is not accepted by existing
     contract method rules, extend method receiver-mode validation as part of
     L3 and document it.
   - Implement `(implement (Error-From Problem) Text ...)` in Prelude using
     the existing `Problem` construction semantics; remove the hard-coded
     special case as a checker/backend magic path (or keep only as the
     library implementation's behavior). Export the contract and ensure
     `Problem`/`Outcome` declarations order is valid.
   - Conversion must be infallible (returns target error type, not
     `Outcome`) and is only called on the `Err` path; success path must not
     allocate or call conversion.

2. **Checker semantics.**
   - For `ExprKind::Try` with source error `E1` and enclosing return error
     `E2`: if `E1 == E2`, propagate unchanged; otherwise resolve an
     applicable implementation of `(Error-From E2)` for `E1` (including
     generic impls and impls reachable in generic bodies through a `where`
     bound). If exactly one, record a side table entry (e.g.
     `try_conversions: HashMap<expr_id, ConversionTarget/ImplRef>`) for the
     backends; if none, keep a clear `? cannot convert error ...` diagnostic;
     if ambiguous, use L1 method resolution rules/diagnostic. Do not test
     `impl_exists` on the possibly-wrong side.
   - Support generic error conversions under bounds: a generic cane returning
     `(Outcome T E2)` with `(where ... Error-From ...)` can use `?` on `E1`;
     monomorphization resolves the concrete conversion during specialization.
   - One conversion step only (no transitive chains); document that callers
     can compose conversions in their own `Error-From` impl if needed.
   - Verify conversion method mode/ownership: moving/converting error must
     consume source without double-drop; borrowed conversion options require
     proper borrow behavior. Add negative tests for mode mismatch, missing
     method, wrong return type, and recursive conversion cycles if cycles are
     possible through generic bounds.

3. **Backend lowering.**
   - `interp.rs`: on `Err`, if conversion recorded, evaluate/obtain the
     source error value and call the resolved conversion implementation
     (function value / impl id), constructing `Err(converted)`; ensure drop
     ownership transfers correctly.
   - `codegen.rs`: on `Err`, emit the monomorphized conversion call (no
     generic text lookup); ensure value cleanup/drop semantics for moved
     error remain correct in generated C and no conversion symbol is
     required for same-type propagation.
   - Dynamic/any interactions: conversion impl can itself be generic or use
     methods; ensure codegen matches normal impl call path.

**Tests.**

- Conformance/native/interp: custom error types convert via `?` into a
  wrapper error/`Problem`; existing Text → Problem still works; success path
  proves conversion is not run (e.g. counter/panic in conversion cane not
  touched); generic function with bound using `?`; conversion in closure/
  method/impl; nested Outcome conversion.
- Compile-fail: no conversion available, ambiguity, conversion wrong
  signature/arity, `?` on non-Outcome/enclosing non-Outcome (regression),
  conversion impl orphan if foreign (via L1).
- Add native fixture with conversion side-effect/drop counter under ASan+UBSan
  to prove no leak/double-free.

**Acceptance criteria.**

- `Error-From` is an ordinary Prelude contract; no magic source/target check.
- `?` resolves and emits custom conversions in both backends, including
  generic/bounded contexts.
- Docs replace the §13.2/§17 item 4 limitation with implementation details.

---

### L4 — User-implementable `Transfer`/`Share` and safe `Mutex<T>`/`RwLock<T>`

**Current state.** `ty.rs` computes `is_transfer`/`is_share` structurally;
`Ty::Gen` returns false; checks look for `impls` with contract names
`"Transfer"`/`"Share"` even though no contracts exist in Prelude/lib. `borrow.rs`
uses these for spawn captures. Built-in `Mutex<T>`/`RwLock<T>` type names are
declared in SPEC/type resolution but have no safe constructors/methods beyond
`lib/Concurrency.crips` raw handle wrappers.

**Target design.**

1. **Contracts and derivation.**
   - Declare marker contracts `(contract Transfer)` and `(contract Share)` in
     `Prelude.crips` (exported, no methods). Existing built-in structural
     derivation becomes the automatic/default classification; an explicit
     `(unsafe-implement Transfer T)` / `(unsafe-implement Share T)` (or
     approved equivalent under unsafe surface) lets a local blueprint opt in
     with documented safety obligations. Decide and document restrictions:
     explicit impls only for local user blueprints (orphan rule from L1);
     built-in/foreign types cannot be manually opted in; derived true should
     not be silently removable. Marker impls cannot be implemented for types
     containing non-transfer fields by accident—the burden is the unsafe
     contract.
   - Fix classification table to cover every built-in type explicitly and
     document it in SPEC: scalars, Text, Bytes, Range, SIMD, views (depending
     on inner Share), Task, Array, Box, List, Map, Set, Deque, Rc, Arc, Weak,
     Cell, RefCell, Arena, RawPtr, Cane/Any, Mutex/RwLock, user records/
     choices, generic type parameters. In particular, audit/fix current
     inconsistent cases such as `Box`/`List`/`Map`/`Set`/`Deque` and make
     `Mutex<T>`/`RwLock<T>` shareable as shared lock handles when `T` is
     Transfer (so `Arc<Mutex<T>>` can satisfy `Arc<T>`'s both Transfer and
     Share requirement). Avoid recursion cycles with visited/coinductive or
     memoized computation; generic parameters use `where (Transfer T)` /
     `where (Share T)` bounds rather than always false.
   - Checker must understand `where (Transfer T)`/`where (Share T)` bounds in
     generic bodies and check them at instantiation/call sites (reusing L1
     bound checking). Spawn/capture checks use bound-aware classification.
   - Make `is_transfer`/`is_share` take the current bound environment/context
     and explicit impl list; remove dead `impls.iter().any` side paths or
     wire them properly.

2. **Safe `Mutex<T>`/`RwLock<T>` language/runtime surface.**
   - Implement compiler-native safe generic types with initialization and
     access operations; keep existing `lib/Concurrency.crips` raw handles as
     deprecated/backward-compatible wrappers (existing tests continue passing)
     and define the safe native path in SPEC.
   - Recommended surface shape to finalize: constructors
     `(mutex-new value)`/`(Mutex value)` and `(rwlock-new value)`/`(RwLock value)`;
     lock acquisitions return scoped guard values (`MutexGuard<T>`,
     `RwLockReadGuard<T>`, `RwLockWriteGuard<T>`) that release deterministically
     on scope exit/drop; guard read/write APIs expose borrowed access tied to
     the guard, and/or a scoped closure API (`mutex-with`, `rwlock-read-with`,
     `rwlock-write-with`) is provided for easy safe mutation. Read guards may
     coexist; write guard excludes all readers/writers. `try-lock`/timeout
     variants return `Maybe`/`Outcome`; because crips panics abort the process,
     document whether poisoning is impossible/unsupported rather than exposing
     undefined poisoning state.
   - Guards are move-only, non-`Copy`, not `Share`/`Transfer`; borrowed views
     from a guard cannot escape its lifetime (use L6 region checks/diagnostics);
     holding a guard across await/suspension is rejected or clearly specified
     as unsupported for the initial surface if it risks deadlock/thread-affinity.
   - Native runtime: back with existing pthread mutex/rwlock primitives (or
     extend runtime structs) with checked destroy/unlock, deterministic
     cleanup guard lowering, interpreter deterministic implementation enough
     for semantic tests (single-threaded lock state + borrow/panic checks).
     Integrate with task blocking pool/scheduler: lock acquisition from task
     must not block a scheduler worker; use blocking pool or cooperative wait.
   - Transfer/Share derivation: `Mutex<T>`/`RwLock<T>` Transfer if `T`
     Transfer and Share if `T` Transfer (lock handles are the synchronized
     mechanism); guards not Transfer/Share; document interior-mutability
     safety argument in ARCHITECTURE.

**Implementation steps.**

- `lib/Prelude.crips`: add `Transfer`, `Share` marker contracts and docs;
  ensure Prelude export list/tests updated.
- `ty.rs`: rewrite `is_transfer`/`is_share` with explicit table, bounds
  parameter, visited/memo handling; add guard types; update Copy/Release rules
  (guards move-only).
- `check.rs`: register marker contracts, support `unsafe-implement` gating for
  them, integrate bounds in spawn/capture checks and generic instantiation;
  resolve mutex/rwlock constructors/methods and guard types; ensure safe
  access APIs interact with borrow checker.
- `borrow.rs`: pass bound/impl environment into transfer/share checks; treat
  guard-derived views as loans tied to guard.
- `runtime.c`: safe mutex/rwlock runtime primitives, blocking-pool dispatch
  for locks, guard cleanup; `codegen.rs`/`interp.rs`: lowering/evaluation of
  constructors, guards, lock methods, drop release; update `lib/Concurrency.crips`
  wrappers if they can delegate to the built-in types.
- `docs/SPEC.md` §9.3, §12.3–12.5; `docs/ARCHITECTURE.md` concurrency safety
  argument.

**Tests.**

- Conformance/native: Transfer/Share acceptance/rejection through records,
  choices, Text, Arc, Mutex/RwLock, generic bounds; unsafe user wrapper
  implementing Transfer/Share for a local type; derived rejection of
  Rc/RefCell/RawPtr/views where required; `Arc<Mutex<T>>` spawn sharing.
- Compile-fail: non-Transfer move into spawn; non-Share capture/view; manual
  marker impl on builtin/foreign type (orphan/gated); missing Transfer/Share
  bound; guard escaping/dangling view; Copy guard.
- Native concurrency fixtures: multiple tasks incrementing Mutex-protected
  counter, RwLock multiple readers/writer exclusion, try-lock failure,
  deterministic guard release on return/break; run under ASan+UBSan, TSan, and
  `CRIPS_WORKERS=1/2` variants. Interpreter deterministic mutex/rwlock tests
  for parity of values/errors (no true concurrency required).
- Runtime leak/cleanup checks ensure guards/locks release on all normal exits.

**Acceptance criteria.**

- `Transfer`/`Share` are real Prelude contracts with documented structural
  derivation, bounds-aware checking, and gated unsafe opt-in; classification
  table is exhaustive and cyclic-safe.
- Safe `Mutex<T>`/`RwLock<T>` constructors/guards are available with
  deterministic release and verified data-race-free use in tests.
- §9.3/§12.3/§17 text updated; old "library wrappers only" limitation gone.

---

### L5 — Language-level cooperative task cancellation tokens and propagation at `await`

**Current state.** `lib/Concurrency.crips` defines `CancellationToken` as a
blueprint wrapping a raw handle with `cancel-new`, `cancel-request!`,
`cancel-requested?` and `extern` runtime functions (`crips_cancel_*`).
`lib/Async.crips` has per-job `job-cancel`/timeout. Tasks (`Task<T>`) have no
token, cancellation is not propagated at `await`, and docs/§17 item 9 call it
library-level only. Native runtime has `crips_task_core`, scheduler, and async
job cancel flags; interpreter executes tasks eagerly.

**Target design (lock surface in SPEC before coding).**

1. **Task cancellation model.**
   - Every task has a cancellation token. `spawn` gives the child a token
     linked to the spawning task's token; top-level/main has a root token (and
     a documented way to obtain it). Cancellation is a downward-propagating
     request flag (atomic for native; deterministic state interpreter),
     idempotent, and does not forcibly terminate a task.
   - Language built-ins/canes expose: cancel a task/token (`task-cancel` /
     `cancel-request!`), read the flag (`cancel-requested?`), get current/task
     token (`current-token`/`task-token`), and a checked operation that returns
     a normal `Cancelled` error value when requested. The standard
     `CancellationToken` type moves to Prelude/compiler built-in (opaque,
     Copy, Transfer, Share) and `lib/Concurrency.crips` re-exports/wraps it
     for backward compatibility with existing tests. Exact spellings are
     finalized in SPEC.
   - Add a standard prelude error blueprint (e.g. `Cancelled`) usable in
     `Outcome T Cancelled` and convertible to `Problem` via `Error-From`
     (L3) so `?` works. Cancellation observation yields that error value; code
     may ignore the token and finish cleanup (cooperative, no forced
     unwinding).
   - **Propagation at `await`:** when a task awaits a child, cancellation of
     the parent token propagates to the awaited child's token (and descendants)
     immediately, including while the parent is suspended waiting. The wait
     remains structured (child joined before parent proceeds/exits; auto-join
     preserved). Define plain `(await task)` behavior (recommended: keeps
     returning `T`; cancellation only requests child cancellation, task result
     unchanged unless child returns its own error) and a cancellation-aware
     await/check surface returning `(Outcome T Cancelled)` (recommended
     explicit builtin, e.g. `await-checked`, or documented equivalent) for
     tasks that want the normal error result; whichever surface is chosen must
     be specified with type rules and tested in both backends. Canceling a
     child must not cancel its parent/siblings. Cancellation after completion
     is a harmless no-op; token handles must remain valid/refcounted or be
     documented as invalid after task end with compile/runtime diagnostics.
   - Integrate with async suspension points: tasks making structured async
     file/TCP/UDP/DNS requests observe the current task token (linking to
     existing `crips_async_cancel`/cooperative waits) so canceling the task
     cancels its in-flight async jobs and unwinds/releases helper slots
     promptly; explicit job cancel/timeout APIs remain compatible. Document
     the `getaddrinfo` uninterruptible caveat as item 5, not solved here.

2. **Runtime and interpreter implementation.**
   - `runtime.c`: extend `crips_task_core` with refcounted cancellation state
     (atomic cancel flag + parent/child linkage or token registry with safe
     synchronization); propagate cancel from parent to descendants; wake tasks
     suspended in `await`/async waits to observe cancellation; ensure
     spawning/joining/canceling races are race-free and teardown joined (no
     detached helpers); integrate with structured auto-join and result/drop
     cleanup. Keep `crips_cancel_*` compatibility for `lib/Concurrency`.
   - `codegen.rs`: attach/derive tokens at spawn, lower cancel/token/checked
     await calls, pass token into async helpers; preserve `Task<T>` transfer
     rules (tokens are Transfer/Share classification in L4).
   - `interp.rs`: model tokens/tasks deterministically despite eager task
     execution: child tokens link to parent, cancellation propagation at
     `await` and async job checks works in deterministic tests; document any
     concurrency-ordering behaviors that remain item-4 parity gaps.
   - Prelude/stdlib: add `Cancelled`, token builtins, update Concurrency token
     wrappers, add cancellation-aware wrappers in Async/Parallel only as
     needed for tests and docs.

**Tests.**

- Conformance/interp + native: token creation/propagation; parent cancel marks
  child/descendant canceled; awaiting task observes parent's cancel request
  (child loops checking token and returns early with Outcome/Cancelled);
  checked await returns Err(Cancelled) when canceled and Ok(value) otherwise;
  cancel child does not cancel parent; idempotent cancel; cancel after join
  safe; token Copy/Transfer/Share; `?` converts `Cancelled` to `Problem`;
  async job launched in task cancels on task cancel; auto-join still joins
  un-awaited tasks and drops run exactly once.
- Native concurrency stress: many spawn/await/cancel races with
  `CRIPS_WORKERS=1/2/4`, `CRIPS_IO_WORKERS` variations, looping under TSan
  (no races/UAF) and ASan+UBSan (no leaks); verify no worker hangs by timeout.
- Compile-fail: non-Transfer capture; using a token/task incorrectly if modes
  constrain; await on non-Task; checked-await result type mismatch; canceled
  error conversion missing.
- Native_fail or deterministic tests for misuse (e.g. awaiting twice remains
  panic behavior).
- 64-bit/interpreter tests avoid timing races; use tokens/barriers/explicit
  synchronization from existing stdlib rather than sleeps.

**Acceptance criteria.**

- Tasks own/derive tokens; cancellation propagates parent-to-descendant and at
  `await`; normal error values surface through specified API and `?`/Error-From
  works.
- Async helpers cancel promptly through task cancellation; no detached
  threads/slots leaked; TSan/ASan pass.
- SPEC §12.1/§12.2/§12.4/§13 and §17 item 9 updated; interpreter parity
  limitations listed honestly.

---

### L6 — Borrow/view/region checker precision and removal of fixed caps

**Current state.** `borrow.rs` tracks moves, edits, stored/closure views,
escape checks, and cross-set schemes (`RegionScheme { view_deps: Vec<usize> }`
in `ty.rs`). `solve_regions` iterates `for _ in 0..64` (line ~295); loop move
analysis also caps at 64 passes (line ~490) and uses "last approximation" if
not stabilized. Known limits: approximate NLL/path/alias handling, last-use
propagation through closures/helpers, conservative/incomplete path merging,
region-scheme over/under-approximation for calls outside recorded schemes.
Checker is not a mechanized lattice proof.

**Target design.**

1. **Explicit place/loan analysis model.**
   - Replace ad hoc root sets and fixed loops with a documented dataflow
     model implemented in `borrow.rs`:
     - **Places:** root binding plus projection path (field names, nested
       fields, statically known projections; unknown indices/aliases collapse
       conservatively to a root/container). Track per-place initialized/moved
       state and reinitialization via `put!`.
     - **Loans:** `view`/`edit` loans with owner/root place, kind, region/last
       use, and origin dependencies for returned/stored views. Stored views in
       records/choices/collections/closures carry root dependencies.
     - **Borrow state at program points:** moved places, live loans, view
       origins/dependencies; merge at control-flow joins (if/match/loops/
       break/continue/return). Build a per-body CFG/blocks or structured
       worklist with monotone transfer functions over finite states.
   - **NLL/last-use:** compute use points for bindings/views; a loan ends at
     its last use along the CFG. Conflict diagnostics occur only when a use
     conflicts with a loan still live. Branch joins use the latest/merged
     live state (a loan live on one branch is live at join unless
     ended/overwritten on all paths as appropriate).
   - **Path/alias precision:** allow disjoint field-path edits/views where
     paths are known and provably disjoint; aliasing through `put!`, stores
     into containers/fields, or unknown callees invalidates/merges affected
     paths conservatively. Document the precision boundary; never silently
     allow a possible alias conflict.
   - **Closures/helpers last-use:** a closure's free-variable view loans stay
     live as long as the closure value can be called/passed/stored (through
     its last use/move/drop), not lexical end of block; calling/passing a
     closure counts as uses of captured loans. Helper calls use the callee's
     region scheme: arguments' view dependencies and returned view origins
     flow through the call; passing a closure/higher-order argument
     propagates its captured dependencies and invocation last-use per the
     inferred scheme (generic/bounded helpers supported via bounds).
   - **Stored/aggregate views:** continue to reject local/`take`-param escapes
     through constructors/fields/`put!`/closures/lists; path-aware dependency
     tracking should reject dangling edits/writes and allow valid stored views
     as today.

2. **Region schemes with no pass cap.**
   - Extend `RegionScheme` beyond flat `view_deps` index list if needed to
     represent per-parameter/per-path dependencies and contract-method
     schemes cleanly. Keep a canonical dependency set semantics so the
     lattice is finite and monotone.
   - Compute hidden region schemes for every cane, closure, impl method, and
     contract method via constraint generation + worklist iteration until no
     change. Remove both 64-pass caps; a fixed point is guaranteed because the
     constraint set/state space is finite and transfer functions monotone.
     Add a compiler assertion/diagnostic if no stabilization (should be
     unreachable; report internal error, never silently use an approximation).
   - Contract method calls: contract declaration/method header provides the
     scheme promise; each implementation's inferred scheme must be compatible
     (refinement: impl may depend on no more than allowed inputs; methods
     returning views of inputs must agree with contract promise). Generic
     bounds carry schemes. Calls through `any` dynamic handles use the
     dispatchable contract scheme; callers of generic/higher-order helpers use
     bounds/declared schemes. Calls outside recorded schemes get an explicit
     conservative scheme or a compile error rather than unsound approximation.
   - Loop move analysis uses the same CFG worklist fixed point (no cap); remove
     the "last approximation" fallback.

3. **Formalization/documentation.**
   - Write a dedicated ARCHITECTURE section defining places, loans, region
     constraints, transfer functions, merge rules, convergence argument (finite
     height lattice + monotone functions), and soundness assumptions
     (including which operations are conservatively approximated). Explicitly
     state this is an engineering/dataflow formalization, not a mechanized
     proof.

**Implementation steps.**

- Refactor `borrow.rs` incrementally:
  1. introduce `Place`, `Loan`, `RegionVar/Constraints`, state merge/worklist
     helpers and tests against existing compile-fail suite;
  2. port move/initialization/edit logic and loop analysis to worklist fixed
     point; remove 64 caps;
  3. add path-aware field/alias tracking and NLL last-use;
  4. port closure/stored-view/escape checks to dependency sets and last-use;
  5. extend scheme inference/worklist and contract/impl scheme compatibility;
  6. wire into `check.rs` side tables consumed by `codegen.rs`/`interp.rs`
     (view writeback/regions lowerings) without changing valid program
     behavior;
  7. update diagnostics only where deliberate; keep expected substrings in
     compile-fail tests updated consistently with SPEC.
- Update `ty.rs` scheme structures; `check.rs` contract bound scheme plumbing
  from L1; ARCHITECTURE and SPEC §11.2/§11.3.

**Tests.**

- Keep all existing loop/view/closure/stored/escape compile-fail and native
  tests passing; adjust diagnostics only with doc updates.
- Positive conformance/native: NLL reuse after last use; branch-dependent last
  use; disjoint field borrows/edit allowed; view returned from helper and used
  until last use; closure capture last-use allows later edit; multi-input
  returned view tracks all possible inputs and rejects conflicting mutation of
  either; generic helper with view return bound; contract method view return
  with matching impls; recursive data stored views valid patterns.
- New compile-fail: use while loan live (variants), edit conflict via alias,
  closure hold past intended edit, helper returning view allowing mutation of
  dependency, contract impl returning view from disallowed input/lying scheme,
  dynamic any view use conflict, loop-carried move/edit conflict, stored view
  escape through list/record/closure/conditionally, reinit path missing on one
  loop branch.
- Fixed-point stress: generate a valid deep chain of calls/schemes requiring
  >64 iterations (e.g. 100+ functions or nested view dependencies) and a
  compile-fail/positive loop case beyond 64 iterations; assert compile
  succeeds/rejects correctly with no cap fallback. Add a debug assertion or
  unit test for stabilization and monotonic pass termination.
- Runtime fixtures under ASan+UBSan for allowed view operations to prove
  lowering still matches checker.

**Acceptance criteria.**

- No 64-pass cap or "last approximation" remains in `borrow.rs`.
- CFG/worklist merge, NLL last-use, path/alias tracking, closure/helper
  propagation, and contract/impl region schemes are implemented and exercised
  by positive + negative tests.
- ARCHITECTURE documents the formal model and its assumptions; SPEC §11.3
  limitation text is replaced with the precise guarantee/conservative cases.
- All existing safety tests and new stress/counterexample tests pass in both
  backends.

---

### L7 — Full definition-site macro hygiene and complete binder renaming

**Current state.** `expand.rs` attaches a mark per macro invocation and
alpha-renames binders in template `let`/`var`, sequence `do`/`unsafe`, anonymous
`cane` params, `for` patterns, and `match` arm bindings/patterns. Free template
identifiers keep spelling and resolve at the use site (no definition-site
capture); typed `let`/`var` forms and some complex binding shapes are not
renamed; `gensym` exists. `SPEC.md` §10.2 and §17 item 6 document the limit.

**Target design.**

1. **Syntax-object hygiene contexts.**
   - Extend syntax objects (`sexpr.rs`) from single `mark` to carry hygiene
     context/scopes (at minimum: introduction scope(s) and definition-site
     module context for macro-introduced identifiers; call-site arguments keep
     their own contexts).
   - During macro definition collection, record the definition-site context
     (file/set, imports/aliases, prelude/global names known at definition
     point; expansion happens before full AST parsing, so collect enough
     syntactic declaration/import/name environment to canonicalize free
     symbols later or pass resolution metadata into the resolver).
   - Each macro invocation applies a fresh introduction scope to template
     syntax (including free identifiers, not only binders). Call-site syntax
     supplied through unquoted args is not marked and retains caller context.
   - After expansion, resolve identifiers using scope sets:
     - template-introduced free identifiers resolve in the macro's
       definition environment (exported/private definitions of the defining
       set, its imports/aliases, prelude), unaffected by use-site bindings or
       imports;
     - macro-introduced binders bind only references with the matching
       introduction scope; call-site identifiers with the same spelling do
       not bind to them and vice versa;
     - gensym names/alpha-renamed names remain fresh and never collide with
       user names.
   - Canonicalize/resolve free identifiers to canonical qualified references
     (or equivalent resolver metadata) before/inside the normal checker so
     existing later stages still operate on stable names; diagnostics point to
     macro definition/source spans. A free identifier unbound at definition
     site is diagnosed even if the use site defines that name.

2. **Complete binder renaming for all binding shapes.**
   - Handle untyped and typed `let`/`var` including optional type annotations
     and any new type spelling from L1/L2/L9 (ensure binder position is not
     confused with type syntax).
   - Handle anonymous `cane`/closure params with typed/moded params, nested
     sequences (`do`, `unsafe`, nested bodies), `for` patterns with
     destructuring, `match` arms with nested constructors, or-patterns (all
     alternatives bind same names and rename consistently), guards, and
     nested local bindings.
   - Do not rewrite inside quoted syntax/quasiquoted literal data except
     unquotes; preserve quasiquote depth behavior. Ensure macro expansion that
     returns forms starting with another macro continues to work and each
     macro layer has distinct scopes/definition contexts.
   - Keep macro evaluator pure/sandboxed, fuel 100,000, depth 128 unchanged;
     `gensym` remains available and interacts safely with scope sets.

**Implementation steps.**

- `sexpr.rs`: hygiene metadata on `Sexp`, cloning/equality/display updates;
  quote sugar carries metadata safely.
- `expand.rs`: replace single-mark `hygienize` with scope-set/context
  transformation; record macro definition file/set/import context; update
  binding-form recognition (typed let/var, patterns/canes); template free
  symbols tagged with definition context; add canonicalization pass or emit
  scope metadata consumed by resolver; error reporting for unbound
  definition-site symbols.
- `ast.rs`/`check.rs`: resolver accepts/canonicalizes definition-site symbols
  (if rewrite-to-canonical approach, add hidden aliases/qualified names that
  existing name resolution handles across sets); ensure top-level macros in
  sets resolve private helpers in that set and remain re-exportable; ensure
  no ambient use-site capture.
- `interp.rs`/`codegen.rs`: generated names from alpha-renaming remain valid
  C identifiers; canonical names across sets lower correctly.
- SPEC §10.1/§10.2 update with exact hygiene guarantee and examples.

**Tests.**

- Conformance/native/interp:
  - macro defined in set M references private helper `h`; caller set defines
    a conflicting `h`/local binding/import; expansion calls M's helper (and
    works across sets).
  - exported macro references its set's imported alias/type/contract; use
    site has different aliases with same spellings.
  - caller declares local binding with same name as template free symbol;
    definition-site resolution wins.
  - typed `let`/`var` template binders `(let tmp Int ...)`, nested `do`/
    `unsafe`, closure params, `for` destructuring, `match` nested and
    or-patterns; caller has same names; ensure no capture and correct types.
  - multiple macro layers/nested expansion each resolve own definition
    context; gensym + macro-generated binders.
  - macro-generated references to private definition-set canes work when
    macro is exported (resolve to canonical symbol).
- Compile-fail: macro free identifier unbound at definition site but bound at
  use site (must fail); definition-set private/doesn't exist diagnostic;
  ambiguous/duplicate binder shape errors still rejected.
- Update existing `Macros` conformance/native fixtures if behavior becomes
  stricter; add docs examples.

**Acceptance criteria.**

- Free template identifiers resolve at definition site, not use site; binder
  hygiene covers typed let/var, sequences, closures, for, and all match/pattern
  shapes.
- No accidental capture in either direction across sets/imports/locals.
- Macro sandbox/limits unchanged; SPEC §10/§17 item 6 updated.

---

### L8 — Compile-time `const`/`static`, deterministic exit drops, and initialization cycles

**Current state.** `const`/`static` initializers are arbitrary expressions
evaluated once lazily on first use; native uses `pthread_once` process-lifetime
storage and inlines literal primitive `const`s; interpreter memoizes values and
deep-copies containers; no compile-time evaluation, no deterministic exit drop
for native statics, and initialization cycles are undefined. Existing
`tests/{conformance,native}/ArithmeticStatic.crips` exercise lazy side effects
in initializers and will need migration to the new semantics.

**Target design (lock exact restrictions in SPEC).**

1. **Compile-time evaluation for `const` and `static` initializers.**
   - Add a deterministic, fuel/value-size-limited compile-time evaluator (CTFE)
     used by both backends. Supported values/expressions: literals and pure
     scalar operations (checked; compile-time traps become compile diagnostics),
     Text/Bytes/Range operations, records/choices construction/field get/pattern
     match, lists/arrays/Box/containers constructors and pure immutable
     transformations, references to other `const`/valid `static` declarations,
     and explicit whitelist of pure builtins (`list`, `text-concat`, `format` if
     pure, arithmetic/comparison, `range`, etc.). Forbidden: I/O, clock/random/
     env, unsafe/pointers/externs, `spawn`/`await`, mutation (`put!`/`set-at!`/
     `cell-set!`), reading mutable/interior-mutable runtime state, non-whitelisted
     user canes, tasks/closures with non-static captures. Unsupported expression:
     clear compile error naming the reason and location.
   - `const` declarations are evaluated at compile time; no runtime
     initialization. Backends share one canonical constant value
     representation so native emitted literals and interpreter values match
     (including Text/Bytes/float bit patterns and record/choice identity).
     Reads have value semantics consistent between backends (e.g. read-only
     shared structure or copy as SPEC defines); no runtime side effects.
   - `static` initializers must be statically evaluable (CTFE data or
     whitelisted static-initializer constructors for synchronized handles such
     as `Cell`/`Rc`/shared primitives as SPEC decides; arbitrary runtime
     calls/side effects rejected). Document allowed types and whether static
     values are shared identity vs copied on read; preserve handle identity
     (`Rc`/`Arc`/`Cell`) as today but remove process-lazy behavior.
   - Existing `ArithmeticStatic` semantics (initializer increments a `Cell` as a
     side effect) moves out of const/static tests into ordinary runtime
     tests; add negative compile-fail for such side effects in initializers.

2. **Initialization order and cycle diagnostics.**
   - Build a static dependency graph of references from each `const`/`static`
     initializer to other declarations. Detect cycles before evaluation and
     emit a compile error with the cycle path; no runtime initialization cycle
     behavior remains. Evaluate/initialize in deterministic topological order
     with stable tie-breaking (load/set order and declaration order as
     documented); `const`s are purely compile-time values; `static`s get a
     generated startup initializer executed once before `main` in that order.
   - `static` initialization is not lazy first-use: program semantics do not
     depend on which cane happens to touch a static first. If a static's
     initializer cannot be statically represented by design (if any allowed
     case remains), reject with diagnostic rather than revert to hidden lazy
     initialization.

3. **Deterministic exit-drop semantics.**
   - Track the normal initialization completion of statics; at orderly program
     exit (main returns or normal interpreter completion, including error
     outcome exit) drop static values that have cleanup/`Release`/drop helpers
     in reverse initialization order (define relation to local drops and
     `crips_runtime_cleanup`: static drops run before the final runtime
     allocation-registry safety net). Panics/aborts still skip guaranteed
     cleanup per panic semantics and docs must say so.
   - Native: replace `pthread_once` lazy accessors for non-literal statics with
     startup init function called from the program entry prologue (after
     runtime init, before `main`) and a shutdown/drop function called on every
     orderly return path before process exit; generated guards/drop helpers
     run once, release shared handles correctly, and mark dropped state so
     runtime cleanup safety net does not double-free.
   - Interpreter: evaluate static initialized values in the same order before
     program execution (or at equivalent deterministic point), and run static
     drops in reverse order after main/test execution; preserve deep-copy/
     shared-handle read semantics as specified, matching native outputs and
     `Release` invocation counts.
   - Keep literal primitive const inlining only when it is semantically
     equivalent (no initializer side effects under new rules).

**Implementation steps.**

- New `compiler-rust/src/const_eval.rs` (or equivalent module) with value
  representation, evaluator, fuel/size limits, dependency graph/cycle
  detection, diagnostics; wire into program loading/checking before codegen.
- `ast.rs`/`check.rs`: parse/type-check allowed const/static initializers
  under CTFE rules; expose evaluated values and static init order to backends;
  add side tables for const values/statics; reject cycles and non-static
  expressions; ensure generic/type resolution works for const initializers.
- `interp.rs`: replace lazy memoization with precomputed const/static values,
  startup init/exit drops, diagnostics/parity tests.
- `codegen.rs`: emit constant data/initializers, startup init and shutdown
  calls for statics, drop registrations/order, handle early/outcome exits and
  cleanup interactions; remove or confine `pthread_once` lowering to
  explicitly documented non-static runtime helpers if still needed.
- `runtime.c`: startup/shutdown hooks if needed; ensure static drops integrate
  with task auto-join/runtime cleanup ordering and final allocation registry.
- `lib/Prelude.crips`/tests using const/static; update `ArithmeticStatic`
  fixture split; docs SPEC §11.6/§17 item 8, ARCHITECTURE const/static text.

**Tests.**

- Conformance/native: const values for scalars/Text/records/lists/arrays/
  computed consts; static values initialized before `main` regardless of first
  access; shared handle identity across reads; deterministic init order
  observable via initialized values; static drop order/Release counter printed
  after main output in native fixture; error-outcome exit still drops statics;
  interpreter tests mirror values and drop side effects where runnable.
- Compile-fail: non-const expression in const/static (I/O/mutation/spawn/unsafe/
  non-whitelisted cane), const/static initializer cycle (self/mutual via
  references), bad declared type, dependency on later runtime value, use of
  dropped/foreign private item, type mismatch.
- Native_fail/interpreter: runtime traps in const evaluation should be
  compile-time diagnostics, not deferred traps (test check fails).
- Leak/cleanup: native static drops run once and don't conflict with
  `crips_runtime_cleanup` under ASan+UBSan/LSan; tests verify no double-free.

**Acceptance criteria.**

- Both backends evaluate const/static initializers at compile time with shared
  semantics and limits; no lazy runtime once behavior for statics.
- Cycles are diagnosed with path; static init/exit order is deterministic and
  documented; static cleanup runs on orderly exit in both backends.
- SPEC §11.6/§17 item 8 and ARCHITECTURE updated; existing tests migrated.

---

### L9 — Front-end recursive blueprint layout check and `(Task T)` annotations

#### L9a — Infinite-size recursive blueprint check

**Current state.** Recursive blueprints must use explicit indirection, but the
front end has no infinite-size check; by-value recursive layouts fail later
in the native C compiler (`docs/SPEC.md` §6.1/§17). Interpreter may accept or
behave inconsistently depending on representation.

**Target design.**

- After blueprint resolution in `check.rs`, build a layout dependency graph
  and reject any blueprint with infinite size at `crips check` time, before
  either backend.
- By-value containment edges: record fields, choice payload fields (all cases),
  fixed-size `Array<T,N>` elements, and fields of any generic instantiation
  after substituting type arguments. Indirection/reference boundary types
  stop the traversal: `Box`, `Rc`, `Arc`, `Weak`, `List`, `Map`, `Set`,
  `Deque`, `Arena`, `RawPtr`, `Text`, `Bytes`, closures (`Cane` env/reference),
  `Task`, `any` handles, `view`/`edit` references, and runtime-boxed
  synchronization handles as defined by L4. Be explicit in SPEC whether each
  container is indirection; if a built-in stores elements inline (e.g. Mutex
  if changed), include it as containment edge.
- Detect cycles including mutual recursion, self-recursion through generic
  applications/aliases, and generic parameter substitution (e.g. `(Wrap Bad)`
  where `Wrap<T>` contains `T` inline). Use DFS/SCC or per-concrete-layout
  memoized expansion with an active stack; handle generic declarations both
  when instantiated concretely and conservatively for uninstantiated
  parametric definitions. Report the blueprint, field path, and indirection
  suggestion at the blueprint/field span.
- Checker runs before both backends; no dependence on clang/LLVM C diagnostics.
  Interpreter and codegen must never see an infinite-size type.

**Implementation steps.**

- `check.rs` after `resolve_blueprints`: compute layout graph over resolved
  `BlueprintInfo`/`Ty`; include builtins with inline fields; run cycle/SCC
  analysis and emit diagnostics; handle generic defaults/substitution.
- `ty.rs`: helper `is_indirection_type`/layout traversal; keep consistent
  with transfer/share table and L4 builtins.
- Tests: compile-fail cases direct record recursion (`Node next Node`),
  choice recursion, mutual recursion, generic recursion via instantiation,
  nested array/record recursion; expected diagnostic substring. Positive
  conformance/native cases recursion via `Box`, `Rc`, `Arc`, `List`, `Map`,
  `Set`, `Deque`, `Arena`, `Weak`, `view`/`edit`, closures; confirm `crips
  check` accepts and both backends run/cleanup.
- SPEC §6.1/§17 update removing "rejected later by C compiler".

**Acceptance criteria.** Front end rejects all infinite-size layouts with a
clear diagnostic and accepts all documented indirection forms in both modes.

#### L9b — User-written `(Task T)` type annotations

**Current state.** `Ty::Task(T)` exists and is inferred from `spawn`, but
`resolve_type` does not accept `(Task T)` in user annotations; SPEC §5.1 says
users must infer task types. Grammar Type currently only has generic
application forms; add explicit `(Task T)` handling if needed.

**Target design.**

- Accept `(Task T)` in all type positions where inferred `Ty::Task(T)` is
  already legal: parameter types, return types, `let`/`var` annotations, record/
  choice fields (subject to Copy/Release rules), generic arguments, view/edit
  modes as allowed by the type rules, and `where`/type arguments.
- Check arity/type; unify with `spawn` result type; ensure `Task<T>` remains
  move-only, not Copy/Share, Transfer iff `T` Transfer per L4, with existing
  auto-join/drop/await behavior. Display/parse round-trip in diagnostics and
  generated names. Generic Task types monomorphize correctly; dynamic `any`
  and fields holding tasks follow existing representation; `await` on an
  annotated task works. Reject invalid uses (wrong arity, await non-Task,
  Task used where view/Share required if disallowed) with precise diagnostics.
- Update SPEC grammar §3, §5.1, §12.1 and remove the "not resolved by seed
  checker" caveat.

**Implementation steps.**

- `ast.rs`: add `Task` type AST variant or explicit parse of `(Task T)` in
  `parse_type` with arity error; `ty.rs`/`check.rs` resolve to `Ty::Task`,
  update substitution/display/unification/ownership/Transfer/Share paths
  (ensure no changes needed where `Ty::Task` already handled).
- `codegen.rs`/`interp.rs`: verify type annotations lower/evaluate identically
  to inferred tasks, including cleanup/auto-join.
- Tests: conformance/native/interp with annotated let/var, parameter, return,
  field (maybe), generic wrapper (`(blueprint Holder T (task (Task T)))`),
  await result; compile-fail arity/non-Task await/type mismatch/Transfer-Share
  violations for tasks containing non-transfer types.
- SPEC/ARCHITECTURE docs.

**Acceptance criteria.** User-written `(Task T)` annotations work across
types/positions and both backends with diagnostics matching inference rules.

---

### L10 — Arithmetic edge-case semantics and tests

**Current state.** Integer arithmetic is checked width-aware for `+ - * / %`
and unary minus; `MIN / -1` traps, `MIN % -1 = 0`; floats IEEE-754. `abs`
currently wraps in interpreter (`wrapping_abs`) and emits `-MIN` in C
(undefined behaviour for signed `MIN`); `<<`/`>>` lower directly to C
operators without shift-count/overflow checks and interpreter may mask counts;
integer/float conversions lower with raw C casts; edge cases are not fully
specified or tested (`docs/SPEC.md` §17 item 18 mention only `abs`/shifts as
not comprehensive).

**Target design (lock a complete table in SPEC first).**

1. **`abs`.**
   - Signed integer `abs(MIN)` traps via checked arithmetic panic ("integer
     overflow") for every signed width; define unsigned behavior (identity or
     compile error; if allowed, values already non-negative/width-preserving);
     floats follow IEEE (`abs(-0.0)=+0.0`, NaN/Inf unchanged); type is preserved.
   - Remove wrapping interpreter behavior and C `-MIN` UB; implement checked
     helpers/range analysis so elision never hides `MIN`.

2. **Shifts (`<<`, `>>`).**
   - Define count type/coercion rules and runtime semantics for all widths:
     count must be non-negative and less than left operand bit width;
     otherwise panic "shift count out of range" (checked). Negative counts
     panic. Shift count conversion follows numeric literal adaptation rules;
     tests for mismatched widths.
   - Define signed left shift/right shift behavior without C UB: choose and
     document bit-level semantics (recommended: left shift defined modulo
     2^width with count check, or checked representability if policy insists
     no silent high-bit loss—lock one in SPEC); signed right shift arithmetic
     sign-extending, unsigned logical; implement via unsigned operations/
     helpers so no UBSan reports. Interpreter must match exactly.
   - Ensure range analysis/optimizer never elides count checks or changes
     signed semantics; add tests with loop-variable counts and constant edges.

3. **Division/modulo/negation/min/max.**
   - Confirm/document truncation toward zero, remainder sign follows dividend,
     divide/modulo by zero panic, `MIN / -1` overflow panic, `MIN % -1` zero,
     unary minus `MIN` overflow panic for all signed widths; floats IEEE
     inf/NaN, no traps; `min`/`max` type/NaN behavior defined (e.g. explicit
     comparison semantics) and tested.
   - Cover all widths and boundary values; verify checked helpers used where
     C would be UB.

4. **Conversions and casts.**
   - Specify integer↔integer `to-*`: narrowing wraps two's-complement
     (truncates), widening sign/zero extends per target; explicit tests.
   - Float→int `to-i*`/`to-u*`: trap on NaN/Infinity/out-of-range target
     (recommended checked; avoid C UB) or lock saturating alternative in SPEC;
     int→float uses IEEE round-to-nearest-even, document precision loss;
     f32↔f64 IEEE; bool/char conversions rules and bounds checks; unchecked
     casts remain exclusively unsafe `unchecked-*`.
   - Implement checked conversion helpers in codegen/runtime/interpreter;
     match exact results and traps in both backends; ensure range analysis
     doesn't assume unchecked casts.
   - Include `unchecked-*` distinction tests (safe ops trap vs unsafe
     unchecked operations documented UB/no checks).

**Implementation steps.**

- `check.rs`: finalize typing for abs/shifts/conversions (if unsigned/typed
  count rules need tightening); diagnostics.
- `codegen.rs`: emit checked helpers for `abs`, shifts, conversions; replace
  raw C shifts/casts; keep fast paths/range elision where provably safe;
  update `range.rs` interaction.
- `interp.rs`: match exact semantics including width-aware shift count checks,
  checked `abs`, conversion traps/wrapping/rounding; avoid host-language
  wrapping shortcuts.
- `runtime.c`: helpers if needed; `docs/SPEC.md` §5.4/§13.3/§17; ARCHITECTURE
  arithmetic safety text.

**Tests.**

- Conformance: boundary arithmetic for all widths (already present plus new
  shift counts within range, signed/unsigned shifts, abs values, conversions
  around boundaries including float precision/rounding, min/max with NaN).
- Native_fail (runs native and interpreter, checks expected message): abs of
  MIN for i8/i16/i32/i64/isize; shift count negative/equal-width/greater-width
  for each width; signed/unsigned division and modulo edge cases; conversion
  traps on NaN/out-of-range floats; unary minus MIN.
- Native fixture comparing output with interpreter; sanitizer runs ensure no
  UBSan shift/overflow reports for valid/in-range operations and traps are
  clean panics not UB.
- Range-analysis cases: loops with counters/shifts where elision applies and
  where it must not apply; compile/run both modes.

**Acceptance criteria.**

- SPEC contains a complete, unambiguous arithmetic/conversion table; both
  backends implement and test it with no C UB for safe operations.
- `abs(MIN)`, out-of-range shifts, conversions, and other signed-overflow
  edges are covered by native_fail/conformance tests and sanitizer-clean.
- §17/ARCHITECTURE limitation text updated.

---

## 4. Cross-cutting verification and documentation

### 4.1 Test additions checklist

- `tests/conformance/*.crips`: feature-positive semantics run by `crips test`
  (interpreter), including each L1–L10 feature and cross-set tests using
  `Helper.crips`-style fixtures.
- `tests/compile_fail/*`: diagnostics for orphan/overlap/ambiguity/associated
  bindings/projections, visibility/privacy/exhaustiveness/constructor
  ambiguity, Error-From missing/wrong/ambiguous, Transfer/Share negative cases,
  mutex/guard misuse, macro definition-site capture/unbound cases,
  const/static restrictions/cycles, infinite-size recursive blueprints, Task
  annotation errors, borrow/region counterexamples.
- `tests/native/*.crips` + `.expected`: native semantic fixtures (especially
  contracts/associated dispatch, mutex/rwlock/cancellation, static exit drops,
  deaths, generated code parity); add task/cancellation tests to the harness
  worker-repetition list in `tests/run_native_tests.sh` where useful.
- `tests/native_fail/*.crips` + `.expected`: runtime traps run in native and
  interpreter modes (arithmetic edges, cancellation/await misuse, guard
  misuse, any newly specified runtime diagnostic).
- Fixed-point stress tests for L6 (>64 iterations), cancellation stress under
  TSan/worker counts, macro multi-set fixtures, const/static cross-set
  dependency tests.
- Keep test names/expected outputs deterministic; no wall-clock sleeps where
  synchronization primitives/barriers/tokens can be used.

### 4.2 Documentation update list

- `docs/SPEC.md`:
  - §2–§4 grammar/keywords/visibility/constructor namespaces;
  - §5 types (`Task T`, associated projections, built-in Mutex/RwLock/guards,
    cancellation token/error types), arithmetic/conversion table;
  - §6 blueprints (visibility, infinite-size check, constructor resolution);
  - §7 contracts (associated types, method resolution/qualification, orphan
    and overlap coherence, Error-From), dispatch;
  - §9 modes if `take` receiver/guard rules added;
  - §10 macros (definition-site hygiene, full binder shapes);
  - §11 ownership/views (new dataflow model/guarantees/conservative cases,
    const/static CTFE/order/drops/cycles);
  - §12 tasks/cancellation/Transfer/Share/Mutex/RwLock;
  - §13 Error-From/`?`/Cancelled;
  - §15 Prelude/stdlib contract list;
  - §17 rewrite: remove closed items/gaps, keep genuinely out-of-scope items
    with accurate cross-references.
- `docs/ARCHITECTURE.md`:
  - compiler pipeline modules (`const_eval`, expanded borrow model, macro
    hygiene/resolution);
  - trust model/safety argument updates for checker formalization, macro
    hygiene, coherence, const/static, cancellation/mutex synchronization;
  - verification evidence section with fresh test counts/commands (do not
    quote stale counts; run tests to populate);
  - remaining gaps section trimmed to true out-of-scope limits.
- `docs/plans/crips-language-plan.md`:
  - mark item 2 complete with concrete status/evidence; update "What exists
    now", "Verified baseline", "Known deviations", "Remaining work" and
    cross-reference this plan; update counts in README if changed.
- `README.md`: update quick feature description/counts only if they change.

### 4.3 Performance and sanity gates

- After codegen/runtime-touching changes (L1/L3/L4/L5/L6/L8/L10), run the
  benchmark suite and verify all five workloads still beat Blood and Rust;
  inspect binary sizes and compile times. If a change regresses size/speed,
  optimize before close-out (e.g. keep cancellation token overhead out of
  non-task code, keep const data emitted compactly, preserve range-check
  elision).
- Keep `compiler/build.sh` fixed point and `compiler/tests/run.sh` green;
  record new seed-only syntax in the item-1 port delta (no requirement to port
  here).
- Review new unsafe surfaces (`unsafe-implement`, runtime mutex/cancellation
  code, CTFE) against documented safety contracts and sanitizer evidence.

---

## 5. Risks, mitigations, and open design decisions

| Risk / decision | Mitigation / proposed choice |
|---|---|
| Cancellation surface could change task result types and break existing programs | Recommended non-breaking model: tokens are advisory; `await` remains `T` and propagates requests; add checked await/error-return API plus `Cancelled` error. Lock in M0 SPEC; update all tests/docs if reviewers choose a different surface. |
| Borrow checker rewrite may regress accepted valid programs | Land refactor in steps behind the existing conformance/compile-fail suite; add positive cases for every precision improvement; keep conservative behavior where paths are unknown; document precision boundary. |
| Coherence/method-resolution changes break existing sets/tests relying on first-match or duplicate constructors | Run full suite early; qualify/rename affected existing definitions with docs; add same-name tests proving new deterministic behavior. |
| Associated types + dynamic `any` complexity | Start with static/generic/default-method support and explicit diagnostic for unbound dynamic projections; add existential binding spelling in M0; do not silently erase wrong types. |
| Visibility default breaks stdlib/tests | Default public styles backwards-compatible; explicit `private` marker only; add extensive privacy tests. If design review wants private-by-default, treat as a larger migration with stdlib audit. |
| Macro scope-set implementation complexity | Isolate in `expand.rs`/`sexpr.rs`; canonicalize definition-site symbols before parser where possible; test cross-set capture cases; keep evaluator sandbox limits. |
| Const/static restriction breaks existing `ArithmeticStatic` lazy side effects | Make the breaking change explicit in SPEC/release notes; move side-effect test to ordinary runtime test; add compile-fail for non-CTFE initializers; ensure static drop tests cover identity/drops. |
| Static drop order interacts with runtime cleanup/tasks | Define order explicitly (statics reverse init after main/auto-join, before final registry cleanup); test with target counters and sanitizers; ensure no double drops. |
| Cancellation/mutex runtime races | Use atomics/locks with clear ownership/refcount design; stress with TSan and multiple worker counts; keep synchronous blocking paths on blocking pool; add deterministic interpreter tests. |
| Arithmetic changes affect optimizer/range analysis | Make range elision conservative and tested; verify UBSan-clean boundary tests; benchmark. |
| Formalization overclaim | ARCHITECTURE states engineering/dataflow argument and assumptions; no unsupported "proven" claims. |

---

## 6. Close-out checklist (per gap)

- [x] **L1** associated types/bounds/dynamic handling; deterministic method
      resolution/qualification; orphan + overlap coherence; diagnostics; tests;
      SPEC §7/§17.
- [x] **L2** field/case privacy enforcement; per-blueprint constructor/field
      resolution; multi-set resolution tests; compile-fail privacy cases;
      SPEC §4.2/§6.
- [x] **L3** Prelude `Error-From` contract + Text→Problem impl; checker
      conversion resolution/side table; both backends conversion lowering;
      generic/bounded conversions; tests; SPEC §13/§17.
- [x] **L4** Prelude `Transfer`/`Share` marker contracts; gated unsafe impl;
      exhaustive bound-aware derivation table; safe Mutex/RwLock/guards;
      concurrency/sanitizer tests; SPEC §9.3/§12/§17.
- [x] **L5** task tokens + parent/child propagation + await propagation +
      Cancelled error/checked API; async helper integration; runtime/interp
      work; stress/TSan tests; SPEC §12/§13/§17.
- [x] **L6** place/loan/CFG dataflow; NLL/path/alias precision; closure/helper
      last-use; contract/impl schemes; removed 64-pass caps; stress and
      counterexample tests; ARCHITECTURE formalization; SPEC §11/§17.
- [x] **L7** scope-set/definition-context syntax objects; free symbol
      definition-site resolution; all binder shapes incl. typed let/var;
      cross-set macro tests/compile-fail; SPEC §10/§17.
- [x] **L8** CTFE evaluator/limits; const compile-time evaluation; static
      eager deterministic init; dependency cycle diagnostics; static exit
      drops on orderly exit; both backends; tests/migration; SPEC §11.6/§17.
- [x] **L9** front-end infinite-size layout check with tests; `(Task T)`
      annotation support/tests; SPEC §5/§6/§12.
- [x] **L10** complete arithmetic/conversion semantics table; checked abs/shift/
      conversions in both backends; range analysis audit; conformance/native_fail
      tests; UBSan-clean; SPEC §5.4/§13/§17.
- [x] Cross-cutting: full test matrix (ASan+UBSan, TSan, interpreter/native,
      compiler fixed point), benchmarks refreshed/no regression, docs/README
      updated, §17 and ARCHITECTURE §6.2 trimmed honestly, item 2 marked done
      in `docs/plans/crips-language-plan.md`.
