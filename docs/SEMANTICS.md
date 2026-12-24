# crips Safe-Core Operational Semantics

**Status:** prose specification of the v0.1 safe core plus a bounded executable
model (`tests/ub/model_check.mjs`) and a deterministic Miri-style UB/contract
model/runtime checker (`tests/ub/ub_check.mjs`). **No full proof-assistant
development or mechanized soundness proof exists yet.** This document separates
what is specified, what is tested by the models/fuzzer/sanitizers, and what
remains a mechanization plan (§9). Implementation deviations are listed in §8 so
the specification is not confused with a claim that every pass matches it.

The language is S-expression syntax; all terms below are the expanded core AST
after hygienic macro expansion. Evaluation order is left to right. Abrupt
control is limited to `return`, `loop`'s `break`, and `panic`; there is no
exception unwinding.

---

## 1. Syntax and Values

### 1.1 Surface categories

```
set      ::= (set S (export x*) decl*)
decl     ::= blueprint | contract | implement | cane | const | static
          | macro | test | use | extern
e        ::= () | true | false | n | f | c | text | bytes | x
          | (if e e e) | (do e*) | (let [τ] x e) | (var [τ] x e)
          | (put! x e) | (put! x f e) | (get e f)
          | (cane ((x m τ)*) -> τ e*) | (e e*)
          | (match e arm*) | (while e e*) | (loop e*)
          | (for p e e*) | (break e?) | (continue) | (return e?)
          | (? e) | (spawn e) | (await e)
          | (unsafe e*) | (panic e)
m        ::= view | edit | take                    -- parameter modes
arm      ::= (p e*) | (p (when e) e*)
p        ::= _ | x | literal | (C p*) | (or p*)
τ        ::= Int | U8 | U16 | U32 | U64 | I8 | I16 | I32 | I64
          | USize | ISize | Float | F32 | F64 | Bool | Char | Text | Bytes | ()
          | (List τ) | (Box τ) | (Rc τ) | (Arc τ) | (Outcome τ ε)
          | (Maybe τ) | (Range τ) | (view τ) | (edit τ) | (take τ)
          | (Cane ((m τ)*) -> τ) | (any C) | (Task τ) | (B τ*)
```

A body `e*` evaluates forms left to right; its result is the value of the last
form (`()` for an empty body). `let x e` binds immutably; `var x e` binds
mutably; shadowing in the same scope is rejected. The only mutation forms are
whole-place `(put! x v)` and field `(put! x f v)`, both requiring a mutable
place or an exclusive edit path. `get`, `put!`, and match scrutinees check
nominal blueprint fields/cases. `break`/`continue` are only legal in loops;
`return` targets the nearest enclosing cane. Public declarations have explicit
signatures; local `let`/`var` types are inferred.

`(view τ)` and `(edit τ)` are view types (read-only and exclusive).
`(take τ)` is a parameter/type mode denoting ownership transfer; it is not a
storable value type. `(Task τ)` is a one-shot task handle. `(any C)` is an
existential contract box.

### 1.2 Runtime values and stores

```
v ::= () | b | n_w | f_w | c | s | #b"..." 
    | C_k(v*)                         -- record/case constructor
    | (cane-λ x₁:m₁...xₙ:mₙ -> τ. e)   -- closure
    | (any_C v)                       -- boxed contract value
    | (Task_τ h)                      -- task handle
```

Values live in a store `μ` mapping heap locations `ℓ` to values and in
territory-owned places. A *place* is a typed, named location with state

```
place ::= Live(v) | Moved(κ) | Uninit | Dead
```

where `Moved(κ)` records the destination/call that consumed the value. Copy
values are fixed-width scalars, `Bool`, `Char`, `()`; user blueprints may opt
into `Copy` only when all fields are `Copy` (and not `Release`). All other
values are move-only affine values (owned boxes, lists, `Rc`, `Arc`, `Task`,
records/choices by default, `Text`/`Bytes` in this implementation).

A configuration is a pair `⟨T, μ; e⟩` (sequentially), where `T` is the
territory tree (§3), or a family of active task configurations sharing `μ` and
the territory tree (concurrent §6). A well-formed configuration additionally
satisfies the ownership invariants in §4.3.

---

## 2. Evaluation and Control

### 2.1 Pure/safe-call evaluation

The small-step relation evaluates in left-to-right order. The key reductions
(with `σ` abbreviating `T, μ`):

```
σ; e₁ → σ'; e₁'        (non-value left-to-right context)
----------------------------------------------------
σ; (f e₁ ... eₙ) → σ'; (f e₁' ... eₙ)
```

```
eval(e) = v, fresh place p            eval(e) = v, fresh place p
--------------------------------      ---------------------------------
σ; (let x e) → σ[p := Live(v)]; ()    σ; (var x e) → σ[p := Live(v)]; ()
```

```
lookup(p) = Live(v)                  lookup(p) = Moved(κ)
-------------------                  ----------------------------
σ; x → σ; v                           σ; x → panic("use after move")
```

Literals reduce to their value; `do` pushes a child scope and evaluates the
sequence; `if` requires a `Bool`; `while`/`for`/`loop` create child territories
per iteration and propagate `break`/`continue`; `return v` transfers `v` to the
caller and closes the cane's territory. We use `panic(m)` as a terminal,
aborting configuration (not a catchable value):

```
σ; (panic m) → Panic(loc, m)          -- terminal; process aborts
```

### 2.2 Call modes

At a call `(f a₁ ... aₙ)`, signatures fix each parameter mode `mᵢ`. Arguments
are evaluated left to right. For argument place `p` holding `Live(v)`:

```
m = view : create a shared view loan rooted at p; pass a view of v.
m = edit : require a mutable, unloaned place (or exclusive edit path);
           create one exclusive edit loan rooted at p; pass access through it.
m = take : if τ is Copy, pass v by copy and leave p Live.
           otherwise require p Live with no live loans; set p := Moved(f);
           transfer ownership of v into the callee's parameter place.
```

After the call returns, call-lifetime loans end at their last use (NLL). Passing
a `view`/`edit` loan into a `take` parameter is rejected when the value is not
`Copy` (see §4.2). A callee may return an owned value (`take` of result into
caller's territory) or a view whose roots are restricted by §4.2.

### 2.3 Records, choices, and matching

Construction `(C v₁ ... vₙ)` evaluates fields left to right and transfers
non-`Copy` field arguments into the new value's ownership. `(get e f)` evaluates
`e` and projects the nominal field; projecting a non-`Copy` field yields a value
dependent on `e`'s place (a place read/loan in the ownership judgment).
Destructuring match arms bind fields owned by the matched scrutinee; a bound
field is usable in that arm and does not outlive the arm. `match` is checked
exhaustive at compile time; a runtime match failure on an unchecked malformed
value is a `panic`, not a value.

### 2.4 Outcome, `?`, and no-unwind panic

`(Outcome T E)` has cases `Ok(value T)` and `Err(error E)` (default
`E = Problem`). `Problem` is a record `{code Text, message Text, context (List
Text)}`; `(problem msg args...)` and `(with-context p note)` construct/update it.
Errors are ordinary values and use the same ownership rules.

```
eval(e) = Ok(v)                     eval(e) = Err(err)
----------------------------        ---------------------------------------
σ; (? e) → σ; v                     convert(err, E_ret) = err'
                                    σ; (? e) → return Err(err') from nearest cane
```

`?` is well-typed only inside a cane whose return type is an `Outcome T E`;
`convert` is identity when error blueprints match, and the standard
`Text -> Problem` conversion is applied when the enclosing return error is
`Problem`. `?` never catches a panic and never unwinds destructors. `?` on a
non-`Outcome` is a static error.

`panic` covers compiler checked failures: integer overflow, division/modulo by
zero, list/bounds errors, failed internal `assert`, and unreachable runtime
match failures. Panics are not catchable; they abort immediately. No `Release`
or destructor is guaranteed to run after a panic; the OS reclaims process
resources. Safe code therefore cannot observe a half-unwound state or continue
after a trap.

---

## 3. Territories, Lifetimes, and Ownership

### 3.1 Territory tree and release

A territory is an evaluation scope: every cane invocation, `do` block, loop
iteration, and spawned task opens a child territory `T'` whose `parent` is the
enclosing territory `T`. Territories form a finite tree. A parent outlives all
its children; a child cannot outlive its parent.

Each territory owns a frame of places declared in it. There are no source-level
lifetime annotations; the checker infers the tree relations and view-origin
sets. On normal close of territory `T`:

1. All child tasks and child territories have completed/closed (§6 auto-join).
2. Remaining live owned places in `T` are released in reverse declaration order
   (record fields in declaration order; replacement via `put!` releases the old
   value after the new value is fully evaluated).
3. `T` becomes closed; every place in `T` becomes `Dead`; any view rooted there
   is dangling and may never be used.

The formal model treats release as a no-op with respect to memory safety in
v0.1 (leaks are safe); the ordering rule specifies deterministic cleanup when
`Release` lowering exists. A moved value is not released in its old territory
because its new owner releases it.

### 3.2 Moves and reinitialization

Ownership is unique for every non-`Copy` live value. The invariant is:

> For each live non-`Copy` value `v`, exactly one place/record field/task owns
> it; all other places are `Moved`/`Dead`, and no view/edit loan roots in a
> moved or dead owner.

A move through a `take` argument, return, constructor, or task capture sets the
source place to `Moved(κ)`. Reading, viewing, editing, moving, or returning a
moved place is an error. A mutable place may be reinitialized with
`(put! p v_new)` after a move (and only after any conflicting loans have
expired); the place becomes `Live(v_new)` again. Immutable places cannot be
reinitialized (`let` => not mutable error). A field `put!` requires an exclusive
path to the record (a mutable local or an active edit view).

### 3.3 Views, edit loans, and non-lexical lifetimes (NLL)

For each place `p`, the loan state is a multiset of active loans:

```
L(p) ⊆ { View(root=p), Edit(root=p) }
```

Rules:

- **Shared views:** any number of `View(p)` loans may coexist with reads of
  `p`. A view may be read only while its root place is `Live` and its territory
  is open.
- **Edit exclusivity:** an `Edit(p)` loan requires a mutable/owned place and
  excludes *every* other loan on `p` (all views, other edits, and direct
  read/write/move). While `Edit(p)` is active, only paths through that exclusive
  loan may read or write; a second edit is rejected.
- **Move and edit conflict:** moving/writing a place with any active loan on its
  root is rejected. Editing a place while any view is live is rejected with the
  named-view diagnostic.
- **Non-lexical lifetimes:** a loan's lifetime ends at its last use. The checker
  may end it before the enclosing scope ends (`endLoan` transition), so an edit
  after the last read of a stored view is accepted; extending a loan past its
  last use only makes checking stricter, never unsound. Runtime has no lease
  table and no dynamic borrow check.

### 3.4 View origin sets and escape

A value expressed as a view carries a *root set* `ρ(e) ⊆ Places` of owners it
may point into:

```
ρ(local place x)      = {x}
ρ(get e f)            = ρ(e)
ρ(call f e₁..eₙ)      = (output view roots) ⊆ ⋃_{i: modeᵢ∈{view,edit}} ρ(eᵢ)
                         determined by f's hidden region scheme
ρ(const/copy literal) = ∅
```

A cane's inferred **region scheme** `D(f) ⊆ {1..n}` records which input
parameter indices a returned view may point into; it is stored in the set
interface and shown by `crips doc` (never written in source). At a call with a
view result, every root `r ∈ ρ(result)` must belong to its declared input
dependency set and must outlive the call. Returning a view is legal only if:

- its root set is nonempty;
- every root is a `view` or `edit` input parameter (or a value reachable through
  one), not a local, temporary, or `take` parameter;
- the corresponding parameter is not destroyed by the time the caller uses the
  result.

Stored views in blueprint fields or closure captures obey the same root-set
liveness constraints. A closure may not outlive a loan it captures beyond the
loan's live region. A view returned from a cane that points into a local or a
`take` parameter is rejected (`destroyed when this cane returns` /
`was taken by value ...`).

### 3.5 Static ownership judgment (shape)

Typing and ownership are checked together on the expanded AST. A representative
judgment is `Γ; L ⊢ e : τ ▷ ρ, effects`, where `Γ` maps names to types/place
states, `L` is the active loan table, `ρ` is the view root set, and `effects`
records moves/loans. Selected rules:

```
Γ(x) = τ, state(x) = Live, no active Edit(root(x)) or conflicting loan
---------------------------------------------------------------------- (Read)
Γ; L ⊢ x : τ ▷ root(x)

Γ(x) = τ, state(x) = Moved(κ)
------------------------------ (NoUseAfterMove)
reject "`x` was moved into κ and cannot be read here"

Γ; L ⊢ e : τ ▷ ρ, E     eval-order
---------------------------------------------------------------- (TakeCall)
mode(f,i) = take, τ non-Copy, ρ(e) root has no live loan
⇒ move place, check no use of moved place on subsequent paths

Γ; L ⊢ e : (view τ) ▷ ρ
ρ ≠ ∅, all r ∈ ρ are params with mode view/edit, roots survive
--------------------------------------------------------------- (ReturnView)
Γ; L ⊢ (return e) : Never ▷ ρ, D(cane) ⊇ param_indices(ρ)
```

The full implementation combines unification-based local type inference,
exhaustiveness, contract resolution, and the pragmatic loan/root checker in
`compiler/src/{check,borrow}.rs`. Separate-set region schemes are represented
by `view_deps` in the compiler today; cross-set solving is limited (§8).

---

## 4. Contracts, Generics, and Marker Contracts

### 4.1 Blueprints and coherence

A blueprint declaration introduces a nominal type constructor with explicit
type parameters and optional defaults (e.g. `(Outcome T (E Problem))`), either a
record (`(field τ)*`) or a tagged choice (`(case C (field τ)*)`). Records and
choices cannot mix. Recursive types require indirection (`Box`, `Rc`, `Arc`).

A contract declares required method canes with receiver `self` and optional
default method bodies. `(implement C τ ...)` supplies methods for a nominal
type (or a generic type under `where` bounds). Coherence is enforced by two
rules: an implementation must be in the set defining either the blueprint or
the contract, and overlapping implementations for the same `(contract, type)`
are rejected. Contract defaults are inherited when an implementation omits a
method; required methods missing from an implementation are a compile error.
Implementations cannot be added for a type parameter without a bound.

### 4.2 Generics and dispatch

Generic canes/blueprints have explicit type parameters in declaration headers
(`(cane (identity T) ((x (take T))) -> T ...)`) and are specialized at compile
time. Type checking substitutes `τ[θ]` consistently in parameter, return,
field, and `where`-bound types. At a call, type arguments are inferred by local
unification; numeric literals default only when no expected type exists.

`where (C T)` bounds require an implementation to be found by the coherence
rules. Static dispatch elaborates each call to the selected implementation with
substituted types; default methods elaborate to their contract body. A generic
implementation body is checked once under its bounds and its substituted
instance must type-check.

Dynamic dispatch is explicit through `(any C)` values: coercion boxes a
concrete contract-implementing value, and a method call on `(any C)` dispatches
on the runtime concrete implementation. It is limited to dispatchable contract
methods; generic implementations are dispatched by matching the runtime
concrete type against impl patterns, and edit methods write back through the
original mutable place when one was captured as a writeback origin (immutable
origins receive a defensive copy; returned or closure-captured handles clear
the origin to remain safe). Contract method calls preserve receiver mode
(`view` receiver cannot mutate; `edit` receiver receives the exclusive loan).

Marker contracts `Transfer` and `Share` are auto-derived predicates used by task
capture rules (§6): `Transfer(τ)` means a value can move to another task;
`Share(τ)` means a `view τ` can be shared read-only across tasks. In this
implementation scalars/`Text`/`Bytes`/`Range` are `Transfer`; `Share` holds for
scalars/`Text`/`Bytes`/`Range`/`Arc<T>` when `T` is `Transfer+Share`; `Rc`,
`RefCell`, `Cell`, records containing non-Share fields are not `Share`; raw
pointers/unsafe handles are neither unless hidden behind a sound abstraction.
Explicit `implement Transfer`/`Share` is permitted only where the compiler can
trust the invariant (unsafe/FFI boundary).

---

## 5. Macros: Purity and Hygiene

Macros are compile-time syntax transformers, not runtime functions. A source
`(macro name (params*) body*)` is collected before type checking and removed
from the runtime program. Expansion is deterministic and pure:

- Macro values are syntax objects only: atoms, text, bytes, chars, parenthesized
  lists. There is no file, network, clock, randomness, FFI, heap mutation, or
  access to runtime state. Only pure syntax operations are available: `quote`,
  `quasiquote`, `unquote`, `unquote-splicing`, `list`, `cons`, `car`/`cdr`,
  `append`, `len`, predicates, arithmetic/comparison, `if`, `let`, `begin`,
  `and`/`or`/`not`, `gensym`, and `error`.
- Every macro evaluation is fuel-limited (`100_000` evaluator steps per
  invocation; expansion depth `128` in the current expander). Exceeding a limit,
  an unbound macro variable, an arity mismatch, duplicate macro names, or
  `(error ...)` produces a compile diagnostic; macros never diverge the compiler.
- Each macro invocation receives a fresh hygiene mark `k`. Template identifiers
  carry `k`; binders introduced by a template (`let`/`var`/pattern/closure) are
  alpha-renamed to fresh names unique to that mark, and references introduced by
  the template resolve to those renamed binders. User syntax arguments preserve
  their existing marks; `gensym` produces fresh symbols (`base#n`) from a
  deterministic counter.
- Therefore a template binder `temp` cannot capture a user variable `temp`, and
  a user-supplied argument can refer to the user's enclosing bindings. Expansion
  is recursive over the produced syntax with the depth limit. Macro expansion
  preserves the binding structure of user syntax and produces well-marked core
  syntax; errors are reported before the type/ownership checker runs.
- Hygiene invariant: if two source identifiers are bound differently in the
  input, expansion maps them to identifiers with the same binding relation; no
  template-introduced binder captures a user free identifier. The pure
  evaluator has no observable effect other than returning syntax/errors and
  incrementing fresh counters.

---

## 6. Structured Tasks and Auto-Join

A task is a child territory with a closure and a one-shot handle:

```
G ⊢ e : Cane () -> τ, Transfer(captured non-Copy moves) / Share(view captures)
--------------------------------------------------------------------------- (Spawn)
σ; (spawn e) → spawn child territory T', handle h fresh, task runs e
                 σ; (Task_τ h)
```

Capture rules (checked where `spawn` is expanded):

- `Copy` captures are copied into the closure; the parent place stays live.
- Non-`Copy` captures by value require `Transfer(τ)`. Ownership moves into the
  child territory and the parent place becomes `Moved("a spawned task")`. If
  `Transfer(τ)` does not hold, compilation rejects the capture.
- A captured `view`/shared capture requires `Share(target τ)`; otherwise the
  compiler rejects it. The task holds a shared read loan rooted at the parent
  place for the duration of the task, which blocks conflicting parent edits or
  moves until join.
- Mutable cross-task access is not allowed through a raw capture; it requires an
  explicit synchronized abstraction (`Mutex`/`Arc` etc.) in the standard model,
  which is outside this core fragment.

Task handle semantics:

```
task h status = Done(v)                 task h status = Running
-------------------------               --------------------------
σ; (await h) → σ; v (h := Joined)        σ; (await h) → block until Done(v)
```

Awaiting an already-awaited handle is a panic. The result type must satisfy
`Transfer` when crossing back into the parent; ownership of the result moves to
the caller. A task cannot detach.

**Auto-join (specified semantics):** a territory is not permitted to finish
until every child task it spawned has completed. On scope/cane exit, the
runtime implicitly waits for all un-awaited child tasks, joins them, drops their
results (if unobserved), closes their child territories, and only then releases
the parent's places and closes the parent territory. In small-step terms a
close attempt with a runnable child is blocked/stutters until child completion,
then auto-join transitions make each task `Done`/`Joined`; a closed territory
therefore has no running or unjoined child task. This yields structured
concurrency: no task can outlive the territory whose views it borrowed or whose
captures it owns, and parent-child territories form a tree. Progress under a
fair scheduler follows because awaiting a running task makes the child runnable
and the tree is acyclic.

*Implementation status:* the native backend now installs cleanup guards on
scope/function blocks that join all un-awaited tasks registered in the scope
(including on early return), and task handles share one runtime task core so
copy/await/auto-join observe the same task. Interpreter `spawn` remains eager
(equivalent to immediate completion/join). The bounded model
(`tests/ub/model_check.mjs`) checks the auto-join/invariants transitions, the
deterministic UB/contract checker (`tests/ub/ub_check.mjs`) exhaustively
explores the fixed-slot task/ownership state graph (including view loans held
until join, Transfer/Share capture rejection, and auto-join) and executes
concrete source cases; `docs/VERIFICATION.md` / `tests/native/AutoJoin.crips` /
`tests/native/ConcurrencyNet.crips` record verified native behavior.

---

## 7. Type and Ownership Soundness

Let a **safe-core program** be an expanded program that passes:
1. hygiene/expansion checks, local type inference + public signatures;
2. contract coherence/bounds and exhaustiveness;
3. ownership/territory/loan checking, including task Transfer/Share capture and
   view-escape rules;
4. no unsafe block/unsafe cane call/foreign extern call outside an explicit
   unsafe context (unsafe operations are outside this theorem).

Define a **well-formed configuration** as one satisfying typing, the place-state
ownership invariant (§3.2), loan exclusivity/liveness (§3.3), view-origin
containment (§3.4), and structured-task capture/territory invariants (§6).

### Theorem 1 (Progress)

For every well-formed safe-core configuration `C` (nonempty runnable task set
under fair scheduling), either `C` is a terminal value/error-result, or it
reduces to `C'` in one step, or it performs a defined `panic` (checked
overflow/division/bounds/assert violation). In particular, it never reaches a
nonterminal stuck state such as reading a moved/uninitialized place, calling a
null value, a non-exhaustive match fallthrough, or a dangling view.

**Proof sketch.** Induction on the typing/ownership derivation of the active
expression. Literals, variables (`Live`), canes, constructors, `if`, and `do`
have immediate rules. Exhaustiveness supplies a matching arm for every value of
a choice/boolean/record pattern; literal patterns are checked the same way.
Calls evaluate arguments left to right; `take` moves are permitted only from
live, unloaned, non-`Copy` places, `edit` only from mutable unloaned places, and
`view` from live unloaned roots. `put!`/`get` field availability is checked
against nominal blueprints. `?` has a rule for both `Ok`/`Err` and the enclosing
type is statically `Outcome`; `panic` is itself a terminal rule for every checked
faulting primitive. For tasks, a blocked `await` has a runnable child by
fairness, and a close with pending children has an auto-join premise; the
territory tree is finite/acyclic. Macro expansion is complete before execution
and terminates via fuel/depth, so it cannot create a stuck core term.

### Theorem 2 (Preservation / Safety)

If `C` is well-formed and `C → C'`, then `C'` is well-formed. Consequently a
safe-core program cannot:
- read a moved/uninitialized/dead place or use a view into a closed territory;
- violate edit exclusivity, double-free, free a moved value, or create a
  dangling view;
- overflow checked integers unobserved or perform out-of-bounds/uninitialized
  memory access;
- race on shared data through safe captures (captures obey `Transfer`/`Share`,
  and active task view loans block conflicting parent mutation);
- let a child task outlive its parent territory (auto-join).

Memory leaks remain permitted (a leak is not memory unsafety).

**Proof sketch.** Preservation is a case analysis over each transition:
- Variable/place rules preserve the unique-owner invariant because a move marks
  the source `Moved` and creates the destination `Live` in exactly one place;
  `put!` evaluates the replacement fully before releasing the old owner and
  requires mutability and absence of conflicting loans.
- Loan transitions only add a view when no edit is active, add an edit only when
  no loan exists, and expire loans at last use; conflict predicates in the
  static judgment ensure the runtime check never encounters a forbidden overlap.
  View escape rules ensure every returned/stored view root is a live view/edit
  input whose territory outlives the call, so no view outlives its owner.
- Contract/generic substitution preserves types and method dispatch matches the
  static implementation/dictionary; coherence prevents ambiguous implementations.
  Exhaustiveness makes pattern matching total on well-typed values.
- `?` propagates a converted `Err` as a return, preserving the cane's declared
  `Outcome` error type; `panic` aborts and has no post-state to corrupt.
- Task spawn checks move captures are `Transfer` and view captures are `Share`,
  transfers moved values uniquely into the child territory, and registers a
  parent-held task; await/auto-join consumes the one-shot handle, transfers the
  result back under `Transfer`, closes the child, and cannot close a parent with
  live children. Fair scheduling and the finite tree give task progress.
- Macro expansion preserves binding structure by fresh marks/alpha-renaming and
  terminates within fuel/depth; its output is checked by the same typing and
  ownership rules before execution.

**Corollary (no UB in safe code).** Safe-core programs have no memory-safety
violations, dangling views, or data races; checked failure paths abort through
`panic` rather than continuing with undefined behavior. This statement excludes
unsafe blocks and FFI, whose correctness rests on exported safety contracts and
is audited by tests/sanitizers rather than this theorem.

### What is actually checked today

| Artifact | What it checks | Not covered |
|---|---|---|
| This document | Prose transition rules and proof sketch | Not machine-checked |
| `tests/ub/model_check.mjs` | Bounded transition exploration (depth 4) + 130 assertions over abstract ownership/loan/view-escape/task rules and auto-join invariants; plus 395-assertion abstract work-stealing scheduler model for 1/2/3 workers (per-worker deques, stealing, joining-worker help, nested helping, join-before-done, no stuck states, completion) | Abstract finite model; not the compiler or full type system |
| `tests/ub/ub_check.mjs` + `run_ub_check.sh` | Deterministic Miri-style model/runtime checker: executes concrete source cases (`tests/ub/ub_cases/`, imported `tests/ub/panics/`), cross-checks adversarial corpus; exhaustive fixed-slot ownership/task exploration (489 states, depth 11) and checked-fault exploration (15 states; overflow/divzero/bounds) with territory/release/close order, view loan-until-join, task Transfer/Share + auto-join invariants | Finite model/runtime, not the compiler or full type system; no raw-pointer/FFI Miri |
| `tests/ub/run_adversarial.sh` | Valid/invalid hidden-region/concurrency fixtures: stored views, multiple return origins, higher-order view closures, contract view/edit methods, task transfer/share, auto-join side effects, Release order; check/test/interp/native ASan/UBSan, doc region deps | Bounded fixture suite; all 8 valid fixtures pass natively |
| `tests/fuzz/fuzz.mjs`, `tests/fuzz/run_fuzz.sh` | Deterministic random valid/invalid programs, macros, malformed sources; check/test/`run --interp` crash/hang/oracle classification | Bounded CLI seeds/count; not exhaustive; no native differential in default run |
| `tests/fuzz/registry_fuzz.mjs`, `run_registry_fuzz.sh` | Seeded malformed package manifest/lockfile parsing and LSP JSON-RPC framing/malformed-JSON/bogus-params fuzzing; clean error/exit and no crash/hang | Bounded seeds/count; no FFI or native differential fuzzing; not coverage-guided |
| `tests/ub/run_ub_audit.sh` | Native examples + edge programs under ASan/UBSan (leaks off), panic paths, compile-fail ownership cases | Only executed examples; unsafe/FFI audit breadth limited |
| `tests/run_tests.sh` | 127 conformance tests across 35 files + 13 compile-fail diagnostics | Tests check examples, not all semantic cases |
| Native semantic fixtures + `tests/sanitize.sh` | 11 native fixtures incl. `LeakFree`, `TextClosureLeak`, `ConcurrencyNet`, `SmartPointersNative`, `AllocatorNative`, `WorkStealing`, `AsyncIOCompletes`, plus 8 examples under ASan with leak detection enabled | Empirical, bounded; not exhaustive concurrency/ABI |
| `tests/direct_llvm_test.sh` | Direct textual LLVM IR backend for scalar/Text/Float/non-generic-blueprint/List/Outcome/closure core: checked arithmetic, F64/F32, match on Bool/Int/records/choices with nested patterns/guards/equality, monomorphized List ops/bounds panics/for-loops, Outcome/Problem/`?` Text conversion, first-class closures/lambdas with heap envs/higher-order/stored/returned closures, for ranges, Char/Text ops, recursion, loops, formatting, printing, assertions, overflow/divzero/empty-pop/list-bounds panics | Core subset only; generic user blueprints/Map/Set/Box/Array/Bytes/contracts/FFI/tasks, closure env drop and mutable captures still use C11+clang or unsupported |
| Mechanized proof | **Not yet done** | See plan below |

---

## 8. Honest Implementation Gaps (v0.2)

The following deviations/limitations remain and are documented in the repo
(`README.md`, `docs/ARCHITECTURE.md`, `docs/GUIDE.md`); they do not change the
specified target semantics but mean the implementation is not yet a complete
realization of it:

- Deterministic `Release` lowering and `List`/`Bytes`/`Box` cleanup are emitted
  by the native backend and mirrored by observable interpreter cleanup; tracked
  allocation cleanup also covers `Text`/closure environments/temporaries
  exercised by `TextClosureLeak.crips`, and all examples/native fixtures pass
  ASan leak detection. `lib/Allocator.crips` provides a custom `Allocator`
  contract and `BumpArena` implementation over arena runtime primitives; a fully
  general allocator-aware collection/library surface and exotic allocation paths
  outside those tests remain incomplete (leaks are safe, not UB).
- No full proof-assistant soundness proof; ownership checker is pragmatic rather
  than a complete region solver across separate sets/interfaces. Native lowering
  of returned `(view Blueprint)` values now works (all 8 adversarial fixtures pass
  natively).
- Dynamic `(any Contract)` supports concrete + generic impls and
  edit-through-`any` writeback for direct mutable places; escaped container
  handles fall back to copy semantics, and interpreter/native may diverge on
  exotic alias patterns.
- Structured task auto-join and shared task cores are implemented natively on a
  stackful work-stealing worker pool (per-worker deques, stealing, joining
  workers help execute queued tasks); synchronization/net primitives (mutex,
  atomics, int/text channels, cancellation, TCP) are exercised in
  `ConcurrencyNet.crips` and `WorkStealing.crips`. `lib/Async.crips` adds a lazy
  configurable/dynamic I/O helper pool (`CRIPS_IO_WORKERS` 1–16, growth to 16)
  and generation-tagged/refcounted async file/TCP/UDP/DNS job handles with
  explicit release/slot reuse, polling/await/error/result, per-job cancellation
  and timeout wrappers, and worker-await helping (`AsyncIOCompletes.crips`).
  There is no language-level suspend/resume syntax, mid-call interruption of
  blocking `getaddrinfo`/stdio calls, slot-table shrinking, or dedicated general
  blocking pool yet; synchronization primitives are not covered by a data-race
  model checker; interpreter tasks run eagerly and async TCP/UDP/DNS are
  native-only.
- The full native backend emits C11 compiled by clang/LLVM and exports textual
  LLVM IR via `--emit-llvm-ir`; `--backend llvm` additionally provides a direct
  textual LLVM IR backend for the scalar/Text/Float/non-generic-blueprint/List/
  Outcome/closure core subset (F64/F32, match on Bool/Int/records/choices with
  nested patterns/guards/equality, monomorphized List ops/bounds panics/for-loops,
  Outcome/Problem/`?` Text conversion, first-class closures/lambdas with heap
  capture envs and higher-order/stored/returned closures, for ranges, Char/Text
  ops), while generic user blueprints/Map/Set/Box/Array/Bytes/contracts/FFI/tasks,
  closure env destruction/mutable captures and full-language direct LLVM lowering
  remain future work.
- `?` error conversion currently implements identity and `Text -> Problem`
  built-in conversion; the broader `Error-From` contract surface is limited.
- Safe-core proof excludes `unsafe` blocks/unsafe canes and FFI; their audit is
  empirical via sanitizers/compile-fail tests, not proved.
- C11 `Copy`/`Release` checks validate field Copy-ness and marker conflicts;
  smart-pointer/synchronization wrapper sets exist (`CellInt`/`RefCellInt`/
  `RcInt`/`ArcInt`/`ArenaInt`, mutex/rwlock/atomic/channel/TCP handles) but
  compiler-native generic smart-pointer families and allocator-aware built-in
  collections are not complete; package registry supports local/`file://`/HTTP
  and HTTPS/TLS with a built-in serve-registry, but not hosted public
  infrastructure.

---

## 9. Mechanization Plan

**Phase A — present artifacts (done in this pass):** prose specification above,
bounded executable transition model (`tests/ub/model_check.mjs`), deterministic
Miri-style model/runtime UB/contract checker (`tests/ub/ub_check.mjs`),
adversarial region/concurrency fixtures (`tests/ub/adversarial/`), deterministic
program and manifest/LSP fuzz harnesses (`tests/fuzz/`), sanitizer/UB audit
(`tests/ub/run_ub_audit.sh`, `tests/sanitize.sh`), learnability fixture/protocol
(`docs/LEARNABILITY.md`, `tests/learnability/`), and verification inventory
(`docs/VERIFICATION.md`). These support confidence but remain bounded testing;
they are **not** a proof.

**Phase B — sequential safe-core mechanization (Lean 4 preferred):**
1. Encode syntax, typing/ownership judgments, loan table, place states, and
   small-step semantics in Lean 4 (or Rocq/Coq) with no `sorry`/axioms beyond
   standard foundations.
2. Prove Theorem 1 (progress) and Theorem 2 (preservation) for the sequential
   safe core, including view-root containment, loan exclusivity, and checked
   fault panics. Extract a reference checker/evaluator and cross-check its traces
   against conformance/fuzz cases.
3. Mechanize the region-scheme constraint generation/solver and prove that its
   accepted programs satisfy the ownership judgment (soundness); add separate
   completeness caveats if the checker is deliberately conservative.

**Phase C — contracts, macros, concurrency:**
1. Prove generic substitution/contract dispatch and exhaustiveness correctness
   (or tie an executable checker to the judgment).
2. Prove macro expansion hygiene/alpha-renaming and termination under fuel/depth
   in a mechanized model of syntax values.
3. Model structured tasks + auto-join in a concurrent program logic (Iris/Coq or
   a TLA+/model-checked scheduler abstraction), prove data-race freedom and
   auto-join lifetime containment; test refinement against a fair scheduler
   model. Extend the deterministic Miri-style model/runtime checker to
   raw-pointer/unsafe/FFI tests once that surface exists.
4. Maintain unsafe/FFI as a trusted computing base with explicit contracts and
   audit gates (sanitizers, model UB checker, code review checklists).

**Exit criterion for claiming "mechanized soundness proof":** a committed,
CI-built proof development with no admitted theorems/axioms beyond the chosen
logic, theorems matching §7, and extraction/refinement tests. Until then the
accurate claim is "prose semantics + bounded executable model + fuzz/sanitizer
audits", never "mechanized proof".
