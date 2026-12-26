# crips Language Specification (1.0 implementation snapshot)

**Status:** implementation specification for the current crips snapshot of the
Rust seed compiler (`compiler-rust/`), its tree-walking interpreter (`crips test`,
`crips run --interp`), and its native C11/LLVM backend (`crips run`,
`crips build`). This document describes what is implemented and tested today,
not the full long-term design wishlist in `docs/plans/crips-language-plan.md`.
It is not a mechanized formal soundness/1.0 proof; known limits and deviations
are called out throughout and collected in §17. See `docs/ARCHITECTURE.md` for
the safety argument, assumptions, and verification evidence, and
`docs/plans/crips-language-plan.md` for current status and remaining work.

Normative terms: **must** / **must not** describe required behaviour of the
language implementation; **may** describes implementation latitude. "Seed
implementation" means the Rust compiler plus interpreter/native backend.
`compiler/compiler.crips` is the primary crips-written native compiler and
reaches a verified self-hosting fixed point with broad feature coverage. It does
not yet have demonstrated full seed-surface parity: its checker/diagnostics,
macro evaluator/hygiene, CTFE, and interpreter support remain partial (see
§16.4–§16.5 and the language plan's remaining work).

---

## 1. Source model

A program is a set of UTF-8 source files. The entry file is named on the command
line. The seed compiler loads the entry file, the embedded `Prelude` set (unless
the entry set itself is named `Prelude`), and every transitively imported set
before checking the whole program.

There is no preprocessor, no separate interface file format, and no separate
compilation in the seed implementation: all loaded sets are parsed, macro
expanded, type checked, and ownership checked as one program. (See §17 item 1.)

---

## 2. Lexical structure

### 2.1 Whitespace and comments

- Whitespace separates tokens; it is otherwise insignificant.
- `;` starts a line comment that runs to the next newline or end of file.
- There are no block comments and no doc-comment syntax.
- Source locations are 1-based line and column numbers.

### 2.2 S-expressions and reader sugar

Code, patterns, and data all use S-expression lists:

- `(` and `)` delimit lists with no dotted-pair syntax.
- Quote sugar is recognized when one of these characters starts a token:

  | Sugar | Desugars to |
  |---|---|
  | `'x` | `(quote x)` |
  | `` `x `` | `(quasiquote x)` |
  | `,x` | `(unquote x)` |
  | `,@x` | `(unquote-splicing x)` |

  Quote forms are meaningful in macro bodies (see §10). Outside a macro
  evaluator, `quote`/`quasiquote` are ordinary names and are not special forms.
- Atoms are maximal sequences of characters that are not whitespace, `(`, `)`,
  `"`, or `;`. Quote characters inside an atom are ordinary atom characters;
  they only form sugar at the start of a token.
- There are no infix operators, no dot-call syntax, and no reader-level vectors
  or maps.

### 2.3 Literals

| Kind | Examples | Notes |
|---|---|---|
| Unit | `()`, `unit` | Expression value; type `()` / `Unit`. `()` as an atom or empty list. |
| Boolean | `true`, `false` | Type `Bool`. |
| Integer | `42`, `-7`, `0xff`, `0b1010`, `0o77`, `1_000` | Arbitrary `i128` reader range; optional suffix `i8`/`i16`/`i32`/`i64`/`u8`/`u16`/`u32`/`u64`/`isize`/`usize`. Unsuffixed defaults to `Int` (`i64`). |
| Float | `1.5`, `1e3`, `-2.5e-1` | Must contain `.` or `e`/`E`; optional suffix `f32`/`f64` (and unsuffixed defaults to `Float` = `f64`). |
| Character | `#\a`, `#\space`, `#\newline`, `#\tab`, `#\return`, `#\nul` | Single Unicode scalar value; type `Char`. |
| Text | `"hi\n"`, `"\u{1f600}"` | UTF-8 string literal. Escapes: `\n`, `\t`, `\r`, `\0`, `\\`, `\"`, `\u{HEX}`. No interpolation. |
| Bytes | `#b"raw"`, `#b"\x00\xff"` | Byte-string literal. Escapes: `\n`, `\t`, `\r`, `\0`, `\\`, `\"`, `\xHH`; other characters contribute their UTF-8 bytes. |

No other literal syntax exists. Lists, bytes buffers, ranges, and containers are
created by canes such as `(list ...)`, `(bytes-zero n)`, and `(range a b)`.

### 2.4 Names, keywords, and namespaces

- Symbols are atoms whose text is not recognized as a literal.
- Set-qualified names use dots, e.g. `H.add` or `Helper.add`, where `H` is an
  import alias or a whole-set namespace. A dotted name is resolved as a
  namespace reference first; otherwise it is looked up as an ordinary local or
  imported name.
- Reserved special-form heads in expression position are: `do`, `let`, `var`,
  `put!`, `get`, `if`, `match`, `while`, `loop`, `for`, `break`, `continue`,
  `return`, `?`, `unsafe`, `spawn`, `await`, `cane`.
- Reserved top-level/declaration keywords are: `set`, `export`, `use`,
  `blueprint`, `case`, `contract`, `implement`, `unsafe-implement`, `cane`,
  `unsafe-cane`, `const`, `static`, `test`, `extern`, `macro`, `syntax`.
- `where`, `->`, `as`, `when`, `or`, `view`, `edit`, `take`, `any`, `private`,
  `associated` are contextual keywords inside the corresponding
  type/declaration/pattern forms. `Owner::Name` is an associated-type projection
  spelling; `Contract::method` is a qualified contract-method call spelling in
  call (head) position, and `Blueprint::Case` qualifies a constructor.
- Macro expansion runs before parsing, so a user macro whose name matches a
  special form will intercept list forms with that head in the loaded program.

---

## 3. Grammar summary

The following is the concrete grammar accepted by the seed reader/parser. `x*`
means zero or more, `[x]` means optional, and `|` is alternation.

```text
program      := set-form | decl*
set-form     := (set Name member*)
member       := (export name+) | (use ...) | decl | macro-def
use          := (use SetName [(item*)] [as Alias])
decl          := blueprint | cane | unsafe-cane | contract | implement
              | unsafe-implement | const | static | test | extern
blueprint    := (blueprint header field-or-case*)
header       := Name | (Name type-param*)
type-param   := Name | (Name Type)
field        := (name Type) | (private name Type)
case-clause  := (case CaseName field*) | (private case CaseName field*)
cane         := (cane cane-header (param*) -> Type [where-clause] expr*)
cane-header  := Name | (Name TypeParamName*)
param        := (name Type) | (name (view Type)) | (name (edit Type)) | (name (take Type))
unsafe-cane  := (unsafe-cane header (param*) -> Type [where-clause] expr*)
contract     := (contract contract-header (associated Name)* (cane-contract-method)*)
contract-header := Name | (Name TypeParamName*)
contract-member := (associated Name) | cane-contract-method
cane-contract-method := (cane cane-header (param*) -> Type [where-clause] expr*)
implement    := (implement ContractType Type (associated Name Type)* [where-clause] (cane ...)*)
                | (unsafe-implement ContractType Type (associated Name Type)* [where-clause] (cane ...)*)
ContractType := Contract | (Contract Type*)
where-clause := (where (Contract Type*)*)
const        := (const Name [Type] expr)
static       := (static Name Type expr)
test         := (test "name" expr*)
extern       := (extern ["c" | "abi-text"] Name ((name Type)*) -> Type)
macro-def    := (macro Name (param-name*) expr*) | (syntax Name (param-name*) expr*)

Type         := Name                       ; primitive, blueprint, or type param
              | Owner::Name                ; contract associated type projection
              | (Name Type*)               ; generic blueprint/container
              | (view Type) | (edit Type)
              | (take Type)                ; only valid as a parameter mode in practice
              | (cane (mode-Type*) -> Type) | (Cane (mode-Type*) -> Type)
              | (any Contract Type* (associated Name Type)*)

expr         := literal | name | (expr expr*)
              | (do expr*)
              | (let name [Type] expr) | (var name [Type] expr)
              | (put! name expr) | (put! name field expr)
              | (get expr field)
              | (if expr expr expr)
              | (match expr arm*)
              | (while expr expr*) | (loop expr*) | (for pattern expr expr*)
              | (break [expr]) | (continue) | (return [expr])
              | (cane (param*) -> Type [where-clause] expr*)
              | (? expr) | (unsafe expr*) | (spawn expr) | (await expr)
arm          := (pattern [(when expr)] expr+)
pattern      := _ | name | true | false | int-literal | char-literal
              | text-literal | (or pattern+) | (Ctor pattern*)
```

Notes and parser rules:

- A file containing exactly one top-level `(set Name ...)` form defines that
  set. Otherwise all top-level forms are treated as declarations of an implicit
  fully-exported set named `Main`; mixing a `set` form with other forms is an
  error.
- Top-level executable statements are forbidden. `test` forms are allowed in
  sets and are only executed by `crips test`; they are ignored by native builds.
- `export` and `use` are only valid inside a `(set ...)` member list. Bare
  `(use ...)` forms are allowed in implicit-`Main` files.
- `macro`/`syntax` forms are collected and removed before AST parsing (§10).
- Cane bodies are non-empty for top-level `cane`/`unsafe-cane` declarations;
  contract methods may omit the body (required method) or provide one (default
  method); implementation methods must have a body.
- `const`/`static` initializers are compile-time evaluated under the restricted
  CTFE rules in §11.6 (pure scalar/text/container/data operations and whitelisted
  static-handle constructors for `static`); unsupported side effects/I/O/tasks/
  unsafe/cycles are compile errors, not deferred runtime behavior.
- `(Task T)` is accepted in all type positions (parameter/return/binding/field/
  generic/where/type-argument positions) and resolves to the same move-only task
  handle type inferred from `spawn`.
- `(Array T N)` is a fixed-size generic array type whose second argument `N`
  is a non-negative integer literal (`N = 0` allowed; see §12.5). The checker
  validates arity, length literal, element-type consistency, and
  declaration/value length equality (`tests/compile_fail/array_*`). Length is
  part of the type and there is no grow/shrink surface.
- `(private name Type)` is a private record field; `(private case Name ...)` is
  a private choice case (payload fields inherit case visibility; per-field
  modifiers inside a case are rejected). Default visibility is public.

---

## 4. Sets and modules

### 4.1 Loading and names

- Set files are located by searching the entry file's directory and nearby
  `lib/`, `sets/`, and `src/` directories, walking up from the entry file,
  then `$CRIPS_HOME/lib`, the current working directory's `lib/` and
  `compiler-rust/lib/`, and the repository's `lib/` relative to the compiler build.
  Candidate filenames are `<Set>.crips`, dotted paths translated to
  directories, the last dotted component `<Set>.crips`, and `<Set>/mod.crips`.
- The embedded `Prelude` always loads first unless the entry set is `Prelude`.
  `Prelude` exports `Outcome`, `Problem`, `Maybe`, `Ordering`, `Release`,
  `Copy`, `Iterator`, `Transfer`, `Share`, `Error-From`, `CancellationToken`,
  `Cancelled`, `token-new`/`cancel-new`, `token-cancel!`/`cancel-request!`,
  `token-cancelled?`/`cancel-requested?`, `is-ok`, `is-err`, `is-some`, and
  `is-none`.
- A set name must be unique across loaded files. Re-importing an already loaded
  set reuses it; a source cycle is therefore loaded once rather than diagnosed
  as a cycle error. (The plan's "import cycles are forbidden" is not enforced
  as a dedicated diagnostic; see §17 item 1.)
- `(use Set)` brings `Set` into scope as a namespace (and also its short last
  dotted component). `(use Set (a b))` imports exported names directly.
  `(use Set as Alias)` installs an alias namespace; selective list and `as` can
  be combined in one `use`.
- Selective imports require the target set to export the item (except the
  always-visible `Prelude`). Importing a missing item, unknown set, or a name
  that collides with another import or a local declaration is an error.
- `(export name ...)` is validated: every exported name must be declared in the
  set or imported into it (re-exports are allowed). Only exported names can be
  reached through another set's import or qualified namespace; unexported
  canes/blueprints/contracts/consts/statics are private to their set. Contract
  declarations are also gated by exports/imports for method resolution,
  qualification, `(any Contract)`, and bounds; macro definition-site canonical
  references follow the defining set's visibility/import environment.

### 4.2 Visibility and constructor namespaces

- Blueprint fields and choice cases support explicit `private` modifiers.
  Default is public. A private record field can be read/written via `get`/
  `put!` only inside the set that defines the blueprint; constructing or
  pattern-matching a record with any private field outside the defining set is
  rejected. A private choice case can be constructed or matched only inside its
  defining set; outside the set a match over a choice containing private cases
  must include an unguarded catch-all `_`/variable arm, and exhaustiveness
  diagnostics require that catch-all. Privacy uses the canonical defining set,
  not file path or import alias; set-level exports remain the first gate and
  compiler/Prelude built-ins are unaffected.
- Constructor/case names are scoped to their blueprint and lexical set/import
  context rather than one program-wide namespace; different sets/blueprints may
  declare the same blueprint or case name. Duplicate case names within one
  choice remain errors. Construction and patterns resolve by expected type
  first, then lexical imports, and ambiguity requires qualification
  (`Blueprint::Case`). Fields are resolved per blueprint identity, so identical
  field names in different blueprints/sets never collide. Qualified
  constructors/projections in macro templates resolve in the macro's definition
  context.
- There are no explicit interface files or `.cripi`-style artifacts; whole
  program loading is required for checking and monomorphization (§17 item 1).

---

## 5. Types and values

### 5.1 Primitive and built-in types

| Type spelling | Meaning |
|---|---|
| `Int` (alias `i64`) | 64-bit signed integer |
| `I8`, `I16`, `I32`, `I64`, `ISize` (lowercase aliases accepted) | Signed integers; `ISize` is 64-bit on supported hosts |
| `U8`/`Byte`, `U16`, `U32`, `U64`, `USize` | Unsigned integers; `USize` is 64-bit on supported hosts |
| `Float` (alias `f64`, `F64`) | 64-bit IEEE-754 float |
| `F32` (alias `f32`) | 32-bit IEEE-754 float |
| `Bool` | Boolean |
| `Char` | Unicode scalar value |
| `Text` (alias `String`) | Immutable UTF-8 text |
| `Bytes` | Mutable byte buffer (`len` bytes, byte indexing yields `U8`) |
| `Unit` / `()` | Unit value |
| `Never` | Type of expressions that do not return (panic, break, continue, return) |
| `(Range T)` | Integer range created by `(range start end)` (exclusive end) |
| `(List T)` (alias `(Vec T)`) | Growable owning list |
| `(Box T)` | Owned heap box, created by `(box expr)` |
| `(Outcome T E)` | `Ok value` / `Err error`; `E` defaults to `Problem` |
| `(Maybe T)` | `Some value` / `None` |
| `(Rc T)`, `(Arc T)`, `(Weak T)` | Reference-counted shared/weak pointers (compiler-native; §12.5) |
| `(Cell T)`, `(RefCell T)` | Interior-mutability cells |
| `(Mutex T)`, `(RwLock T)` | Compiler-native synchronized owning lock values with safe guard/scoped APIs (§12.4) |
| `MutexGuard<T>`, `RwLockReadGuard<T>`, `RwLockWriteGuard<T>` | Move-only lock guards; auto-released on scope exit/drop or explicit `guard-release!` |
| `CancellationToken`, `Cancelled` | Opaque Copy/Transfer/Share task-cancellation token and standard cancellation error value |
| `(Arena T)` | Append/get arena handle |
| `(Map K V)`, `(Set T)`, `(Deque T)` | Compiler-native collections: `Map`/`Set` are insertion-ordered bucketed hash tables (`HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` are aliases); `Deque` is a ring buffer (§12.5) |
| `(Array T N)` | Fixed-size inline/owned array of compile-time length `N` (generic; §12.5) |
| `(RawPtr T)` (alias `(Ptr T)`) | Unsafe raw pointer (numeric address representation) |
| `F32x4`/`Vec4f`, `F64x2`/`Vec2d`, `I32x4`/`Vec4i`, `I64x2`, `U8x16`; `F32x8`, `F64x4`, `I32x8`, `I64x4`, `U8x32` | 128-bit and 256-bit SIMD vector types |

`(view T)` and `(edit T)` are stored/returned reference types (read-only and
exclusive respectively); `(take T)` is a parameter-mode spelling and produces a
diagnostic if used as an ordinary type annotation. `(Task T)` is accepted in
all type positions and is move-only; it is `Copy`-false, `Transfer` iff `T` is
`Transfer`, and never `Share`. `(any Contract [TypeArgs...] (associated Name
Type)...)` is a type-erased contract handle (§7.3); contracts with associated
types require explicit `(associated Name Type)` bindings on the dynamic handle.
`(Self::Name)`/`(Owner::Name)` are associated-type projections resolved from a
contract/impl binding or a generic `where` bound (§7.1). `CancellationToken` is
an opaque Copy/Transfer/Share token handle. `Mutex<T>`, `RwLock<T>`,
`MutexGuard<T>`, `RwLockReadGuard<T>`, and `RwLockWriteGuard<T>` are
compiler-native generic lock/guard types (§12.4); guards are move-only and not
Transfer/Share.

### 5.2 Nominal blueprints and generics

Records, choices, and generic constructors are nominal types defined by
`blueprint` (§6). A value of a blueprint type has exactly the declared fields
or one declared case. Type arguments are inferred from constructor/cane usage;
explicit type-application syntax such as `(identity Int 5)` is not supported.
Unsuffixed integer/float literals adapt to an expected numeric type when one is
available, with a compile-time range check for integers; typed values do not
implicitly convert between widths. Use `to-i64`, `to-u8`, `to-f64`, etc. for
explicit conversions.

### 5.3 Copy classification

The following are `Copy`:

- `Unit`, `Bool`, `Char`, all fixed-width integer types, `Float`/`F32`/`F64`,
  `Never`, `Range`, views and edits (as aliases/loans), `(any Contract)`,
  `RawPtr`, SIMD vector types, and `CancellationToken`;
- a user blueprint that explicitly implements `Copy`, provided every record
  field or choice-case field is `Copy` and it does not also implement
  `Release`.

`Text`, `Bytes`, `List`, `Box`, `Array`, `Rc`, `Arc`, `Weak`, `Cell`,
`RefCell`, `Arena`, `Map`, `Set`, `Deque`, `Mutex`, `RwLock`, `MutexGuard`,
`RwLockReadGuard`, `RwLockWriteGuard`, `Cane`/closures, `Task`, and ordinary
(non-`Copy`) blueprints are move-only. Lock guards are additionally `Copy`-false
and neither `Transfer` nor `Share`. `Release` can only be implemented by
move-only blueprints with the signature `((self (edit Self))) -> ()`; a
blueprint implementing both `Copy` and `Release` is rejected.

### 5.4 Numeric and text semantics

- Integer arithmetic is checked width-aware in both backends: `+`, `-`, `*`,
  unary `-`, `/`, and `%` trap via `panic` on width overflow or
  divide/modulo-by-zero. Signed `MIN / -1` traps with `integer overflow` for
  every signed width; signed `MIN % -1` evaluates to `0` without C undefined
  behaviour. Division truncates toward zero; remainder sign follows dividend.
  Unsafe `unchecked-*` operations bypass these checks (§14.2).
- `abs` preserves the operand type: signed integer `abs(MIN)` traps with
  `integer overflow` for every signed width; unsigned integer `abs` is identity;
  float `abs` follows IEEE-754 (including `abs(-0.0) = +0.0`, NaN/Inf unchanged).
- Shifts `<<`/`>>` require an integer left operand and integer count; the result
  type is the left operand type. The count must be `0 <= count < width` (panic
  `shift count out of range` otherwise), and unsuffixed literal counts adapt to
  numeric context. Left shift is defined bit-level modulo 2^width (no C UB);
  signed right shift sign-extends, unsigned right shift is logical. Both
  backends implement identical width-aware behavior.
- `min`/`max` preserve numeric type and compare ordinally; for floats a single
  NaN is ignored (returns the non-NaN operand), two NaNs yield NaN, and
  unsigned integer comparisons use unsigned ordering.
- Safe conversions: `to-i8/to-i16/to-i32/to-i64/to-isize/to-u8/to-u16/to-u32/
  to-u64/to-usize` from integers wrap/truncate to the target's low bits
  (two's-complement) and widen by target sign/zero extension; from Char/Bool
  use code point/0-1 then wrap. Float-to-integer conversions truncate toward
  zero and trap with `float-to-integer conversion out of range` on NaN,
  Infinity, or out-of-range values. Integer-to-float uses IEEE rounding
  (round-to-nearest-even, with documented precision loss); f32/f64 conversions
  round through IEEE-754. `to-char` traps on invalid Unicode scalars
  (`char conversion out of range`); `to-bool` accepts 0/1 (`bool conversion out
  of range` otherwise). Explicit tests cover narrowing/widening, bounds, float
  precision/rounding, and trap behavior; `unchecked-*` casts remain unsafe and
  unchecked (§14.2).
- Floats use IEEE-754 arithmetic in both native and interpreter code; float
  division by zero yields `inf`/`-inf`/`NaN` rather than trapping, and `NaN !=
  NaN` holds in both backends. `%` requires integers.
- `Text` is UTF-8. `text-len`, `at` on text, and `text-slice` use Unicode scalar
  value indices; `len` on `Bytes` is byte count and `at` on `Bytes` yields the
  byte (`U8`). Text comparison is lexicographic by UTF-8 bytes.
- `==`/`!=` are structural for data values where the backends synthesize
  equality helpers; use explicit comparison canes for abstract/contract types.
- `format` supports `~a`, `~s`, and `~d` as display substitutions, `~~` for a
  literal tilde, and appends extra arguments separated by spaces. There is no
  width/precision formatting mini-language.

---

## 6. Blueprints: records and choices

### 6.1 Declaration and construction

```scheme
(blueprint Point (x Int) (y Int))
(blueprint Shape
  (case Circle (radius Float))
  (case Rect (width Float) (height Float)))
(blueprint (Pair A B) (first A) (second B))
(blueprint (Outcome T (E Problem))
  (case Ok (value T))
  (case Err (error E)))
```

- A record blueprint contains only `(field Type)` clauses; a choice blueprint
  contains only `(case Name (field Type) ...)` clauses. Mixing the two is an
  error. A choice must have at least one case.
- Construction is positional: `(Point 1 2)`, `(Circle 2.0)`, `(Pair "x" 3)`.
  A zero-field constructor may be used as a value or called with no arguments
  (`(None)` / `None`, `(Empty)` / `Empty`).
- Generic blueprints may declare default type arguments: `(Name T (E Problem))`.
  Defaults are applied when a still-unresolved type parameter is used after
  context unification.
- Duplicate field names within a record/case and duplicate case names within a
  single choice are errors. Blueprint/case short names are scoped to their
  defining blueprint/set/import context (different blueprints/sets may reuse
  names). Unqualified construction/patterns resolve from the expected type
  first, then accessible lexical imports/Prelude; if multiple candidates remain
  or the type is not inferable, qualification with `Blueprint::Case` is
  required and an ambiguity diagnostic lists all candidates and locations.
- Recursive blueprints must use explicit indirection (`Box`, `List`, `Rc`,
  `Arc`, `Weak`, `Arena`, `Map`, `Set`, `Deque`, `view`/`edit`, closures,
  `Task`, `Any`, `RawPtr`, TEXT/BYTES, or runtime-boxed synchronization handles
  such as `Mutex`/`RwLock`/guards). The front end checks by-value layout
  dependencies after blueprint resolution and rejects direct, choice-payload,
  fixed-array, mutual, and generic-instantiation cycles with an infinite-size
  diagnostic naming the field path and suggesting indirection (`crips check`
  time, before either backend).

### 6.2 Access and mutation

- `(get object field)` reads a record field. Applying `get` to a choice is an
  error; use `match` to inspect a choice case. If `object` is a view/edit and
  the field is non-`Copy`, the result is a `(view FieldType)`.
- `(put! binding value)` replaces a `var` binding (or writes through an `edit`
  parameter). `(put! object field value)` replaces a record field of a mutable
  binding/edit parameter (or a boxed allocation in the interpreter).
- Targets of `put!` must be a binding name (not an arbitrary expression).
  Immutable `let` bindings and read-only views reject writes.
- `get`/`put!` of a `private` field outside the blueprint's defining set is a
  compile error naming the field and set; positional construction and pattern
  destructuring of a record with private fields are likewise rejected outside
  the defining set. Inside the defining set all fields remain accessible.
- Whole-binding `put!` reinitializes a moved/moved-out binding and re-arms its
  deterministic cleanup/drop guard. Writing through a mutable place is checked
  against live stored views (§11).

### 6.3 Pattern matching

Patterns support:

- `_` wildcard; variable binding `name`; booleans `true`/`false`; signed
  integer literals; character literals; text literals;
- constructor patterns `(Point x y)`, `(Circle r)`, `(None)`, recursive nested
  patterns, and the unit pattern `()`;
- or-patterns `(or p1 p2 ...)`, whose alternatives must bind the same names;
- arm guards written as `(pattern (when cond) body...)` (the guard is the second
  list element and must evaluate to `Bool`).

Byte patterns and float patterns are not supported. Matching is checked for
exhaustiveness: wildcard/variable catch-alls; both booleans; all cases of a
choice recursively; record fields recursively; integer/character/text matches
require a catch-all. Guarded arms do not contribute to exhaustiveness.
Outside a choice's defining set, private cases are hidden and a match must
include an unguarded catch-all (the exhaustiveness diagnostic explains the
hidden private-case requirement); naming a private case there is an error.
Records with private fields cannot be pattern-matched outside their defining
set. The unreachable-arm check currently only reports arms after an unguarded
catch-all wildcard/variable (it does not detect all redundant literal
combinations). A non-exhaustive match is a compile-time error; a runtime
fallback panic remains as a defensive check in generated code.

---

## 7. Contracts, implementations, and dispatch

### 7.1 Contract declarations

```scheme
(contract Show
  (cane show ((self (view Self))) -> Text))

(contract (Iterator T)
  (cane next ((self (edit Self))) -> (Maybe T)))
```

- A contract has an optional type parameter list, optional associated-type
  declarations `(associated Name)`, and one or more method `cane` declarations.
  The receiver type is the special type name `Self`; the first method parameter
  is conventionally `self`.
- A contract method may omit its body (required method) or provide one (default
  method). Default methods are inherited by an implementation that omits the
  method; implementations may override them, and defaults may call other
  contract methods on `Self` (an implicit `(Contract Self)` bound).
- Associated types/blueprints are referenced as projections `Self::Name` (or
  `TypeParam::Name` in generic code bounded by the contract). Implementations
  bind each associated declaration with `(associated Name Type)` after the
  receiver type; missing, extra, or duplicate bindings are compile errors.
  Projections normalize through concrete impl bindings and generic `where`
  bounds; projection outside a bound/concrete impl is a compile error.
  Associated types are compile-time-only (no runtime representation).
- Contract methods may use `(take Self)` (used by `Error-From`). Contract
  method view returns carry a scheme promise: a direct `(view Self)`/`(edit
  Self)` or associated `Self::Item` view may depend only on the receiver
  parameter; other direct views may depend on view/edit parameters of the
  matching pointee type (falling back conservatively to all parameters if none
  match); nested/aggregate returns containing views conservatively allow all
  parameters. Implementations must refine that promise (§11.2).

### 7.2 Implementations

```scheme
(implement Show Point
  (cane show ((self (view Point))) -> Text ...))
(implement Show (List T)
  (cane show ((self (view (List T)))) -> Text ...))
```

- `(implement [(TypeArgs...)] Contract Type [(associated Name Type)...]
  [where-clause] method...)` implements a contract for a concrete or generic
  type. Contract type arguments may be given as `(ContractArg...)` when the
  contract is generic (or inferred from method signatures for legacy
  `Iterator`). Every non-default method must be provided; unknown/extra/missing
  methods, invalid associated bindings, and mismatched Error-From signatures are
  errors.
- Generic implementations infer type parameters from short uppercase names
  (one or two characters) appearing in the implemented type/contract arguments,
  unless the name resolves to a declared blueprint or built-in type. Bounds on
  implementations use `(where (Contract T) ...)`.
- **Orphan/local coherence:** an implementation must live in the set that
  defines either the implemented contract or the outer type constructor being
  implemented (generic arguments/primitives alone do not make it local; compiler
  built-ins are owned by `Prelude`). Violations report the contract set, type
  set, and required location.
- **Generic-overlap coherence:** implementation heads are normalized by
  contract identity + contract arguments + receiver type with generic parameters
  alpha-renamed; any two implementations for the same contract whose patterns
  can unify are rejected (including `Show (List T)` vs `Show (List Int)`),
  while `where` bounds do not make heads disjoint. Duplicate exact impls are
  rejected by the same overlap rule with both source locations.
- `implement Copy T` marks a user blueprint as `Copy` after field validation.
  `implement Release T` must provide the exact infallible signature
  `((self (edit Self))) -> ()`; implementing both is rejected.
- `unsafe-implement Transfer T` / `unsafe-implement Share T` are gated marker
  opt-ins for local user blueprints (§12.3); normal `implement Transfer` is
  rejected, and manual marker impls on built-ins/foreign types are rejected.

### 7.3 Static, bounded, and dynamic dispatch

- Method resolution considers only accessible contracts/bounds/implementations:
  the current set, `Prelude`, and contracts explicitly exported/imported into
  scope. Qualified calls `(Contract::method args...)` require the contract to be
  accessible unless produced by definition-site macro expansion; they dispatch
  only to methods declared by that contract. Ambiguity diagnostics name all
  candidate contracts and locations.
- Concrete receiver types dispatch statically to the matching implementation.
- Inside generic code, `(where (Contract T ...))` bounds permit bound-method
  dispatch; bounds are checked at call sites when concrete types are known, and
  `Transfer`/`Share` bounds use the structural classification in §12.3.
- `(any Contract [TypeArgs...] [(associated Name Type)...])` is an explicit
  type-erased handle. Coercion of a concrete value to `(any Contract ...)`
  requires an implementation whose receiver, contract type arguments, and
  associated-type bindings match the handle; mismatched or missing bindings are
  rejected. Contracts with associated types require every associated type to be
  fixed by explicit `(associated Name Type)` bindings. Coercion between two
  `(any Contract ...)` handles requires the same contract identity and
  compatible type/associated arguments. Passing/declaring
  `(view (any Contract))` or `(edit (any Contract))` supports read/edit dispatch.
  Callers of dynamic/bounded methods returning views use the contract scheme
  promise from §7.1.
- Dynamic dispatch boxes the concrete value at coercion. For direct mutable
  places, edit-through-`any` writes back to the originating place; immutable
  origins are defensively copied. A handle that escapes through returns,
  closures, or containers clears its writeback origin and falls back to copy
  semantics. Dynamic dispatch of a method returning `Self` is rejected (while
  associated projections fixed on the handle are projected and dispatched).
  Generic implementations are dynamically dispatched by compile-time
  enumeration of concrete types collected from the program.
- `(any ...)` is not a value constructor expression; use a typed binding
  `(let a (any Show) value)` or a parameter of type `(any Show)`.

---

## 8. Generics

- Blueprint and cane headers introduce type parameters:

  ```scheme
  (blueprint (Pair A B) (first A) (second B))
  (cane (identity T) ((x (take T))) -> T x)
  (cane (maybe-or T) ((m (take (Maybe T))) (d (take T))) -> T ...)
  ```

- Blueprint parameters may have defaults `(E Problem)`.
- Cane type parameters are inferred from argument types (and unified with
  expected result types where context commands it); there is no explicit type
  application syntax. Generic canes are monomorphized/specialized per concrete
  type at compile time and may be passed as first-class values (the seed
  backend specializes them on use; `tests/conformance/AnyGeneric.crips`).
- `where` bounds on canes/closures/implementations state required contracts,
  e.g. `(where (Show T))`. They are checked at concrete call sites and carried
  as assumptions inside generic bodies.
- Generic blueprints/canes are supported by both interpreter and native backend
  via monomorphization; recursive generic types must use indirection as above.

---

## 9. Canes, closures, and parameter modes

### 9.1 Cane declarations and calls

```scheme
(cane open ((owner (take Text)) (amount Int)) -> Account
  (Account owner amount))
```

- Parameters are `(name Type)` with the default read-only mode, or
  `(name (view Type))`, `(name (edit Type))`, `(name (take Type))`.
- A cane body is a sequence of expressions; the final expression is the result.
  `return` may return early with a value matching the declared return type.
- Named canes are first-class values: `(let f identity)`, `(let g add1)`,
  calling via `(f x)`, passing to higher-order canes.
- Calling an `unsafe-cane` requires an `unsafe` context (§13).
- Extern canes are imported as unsafe by default (§14.2).

### 9.2 Parameter modes

| Mode | Caller requirement | Callee view | Effect |
|---|---|---|---|
| `(x T)` / `(x (view T))` | value or place can be read | read-only view for the call; `Copy` values are passed by value | no move; edit conflicts checked |
| `(x (edit T))` | mutable place (`var` or edit parameter) or unique temporary | exclusive mutable borrow | caller must not read/edit/move while loan is live |
| `(x (take T))` | owned value, not a non-`Copy` view | ownership transfers | caller binding becomes moved/unusable until reinitialized by `put!` |

Mode syntax is only at the declaration site; callers write `(f a b)` without
mode markers. `view`/`edit` can also appear as field/return types to express
stored or returned references. Stored-view fields and closure view returns are
checked by the seed borrow checker and lowered consistently by the native
backend: a returned/stored view must point into a surviving `view`/`edit`
parameter (never a local or `take` parameter), invalid local/take-param escapes
are rejected with diagnostics, and valid view parameters, stored view fields,
closure view parameters/captures, and view-returning closure fields work in both
backends (`ViewClosureFields`, compile-fail `closure_return_view_*` and
`stored_view_*`). Path/alias precision remains approximate (§11.3).

### 9.3 Closures and first-class canes

```scheme
(let inc (cane ((x Int)) -> Int (+ x 1)))
(cane adder ((n Int)) -> (Cane (Int) -> Int)
  (cane ((x Int)) -> Int (+ x n)))
```

- Closure type spelling is `(Cane (T (edit U)) -> R)` or `(cane ...)`; parameter
  modes are part of the type.
- Closures capture free variables from enclosing scopes. In the native seed
  backend captures are cloned into a reference-counted closure environment
  (`crips_env_alloc`/retain/release) whose destructor drops owning captures;
  immutable `let` captures stay value-cloned snapshots and are never promoted
  to shared mutable cells. Free-variable capture discovery includes bindings
  that appear only as `put!` targets so spawn `Transfer`/`Share` checks see
  them.
- Captured outer mutable `var` bindings are shared through heap-allocated
  mutable cells (atomic refcount + recursive mutex in native code) in both
  seed backends: closure reads and whole-variable `put!` lock the cell, `put!`
  evaluates its RHS under the recursive lock and drops the old value before
  storing the new one, and mutations are visible to the outer binding and to
  every closure sharing the cell (including nested, returned, and spawned
  closures). Whole-binding `put!` re-arms cleanup/drop guards for the binding.
  Cell owners and closure environments release their references; the final
  release runs the value drop exactly once, and the interpreter tracks shared
  cells with refcounted cleanup tokens that queue the same final release.
  `Transfer`/`Share` rules apply to `spawn` captures, including `put!`-only
  captures.
- Closure-returned and aggregate/stored views are validated by the seed borrow
  checker: returning a view of a local/alias/`take` parameter from a closure or
  storing such a root in a blueprint field/choice (including field `put!`) is
  rejected with diagnostics (`closure_return_view_*`, `stored_view_*`). Valid
  closure view parameters, captured views, view-returning closure fields,
  stored view fields, and view lists lower and run consistently in both
  backends (`ViewClosureFields`). The checker remains approximate in some
  NLL/path/alias cases (§11.3).

---

## 10. Macros and hygiene

### 10.1 Syntax and evaluation

```scheme
(macro twice (expr)
  `(do (let tmp ,expr) (+ tmp tmp)))

(macro make-list3 (a b c)
  (let xs (list a b c) `(list ,@xs)))
```

- `(macro name (params...) body...)` (and alias `syntax`) defines a compile-time
  macro over syntax values. Macro definitions are collected from all loaded
  files and stripped before expansion; duplicate macro names are errors.
- Macro bodies are evaluated in a pure, sandboxed syntax evaluator with no
  filesystem, network, clock, randomness, or runtime state. Available
  operations include: `quote`, `quasiquote`, `unquote`, `unquote-splicing`,
  `list`, `cons`, `append`, `car`/`first`, `cdr`/`rest`, `len`, `empty?`,
  `atom?`, `symbol?`, `number?`, `text?`, `to-text`, `from-text`, `concat`,
  `gensym`, `if`, `let`, `begin`/`do`, `and`/`or`/`not`, integer
  `+ - * / % min max` (wrapping for arithmetic), `= != < <= > >=`, and `error`.
- Evaluation fuel is 100,000 steps per macro invocation and expansion depth is
  limited to 128; exceeding either is a compile-time error. Macros cannot
  define or call arbitrary helper functions or perform compile-time I/O.
- Macro arguments are substituted as syntax; a macro returning a form that
  starts with another macro name triggers further expansion (subject to the
  depth limit).

### 10.2 Hygiene model

- Syntax objects carry hygiene metadata: a set of introduction scopes and, for
  macro-template syntax, the macro's definition-site context (defining set/file,
  local declarations, imports/aliases, exports, and visible constructors/contract
  methods). Each macro invocation applies a fresh scope to template syntax
  (including free identifiers); unquoted call-site arguments retain their own
  caller context.
- Free identifiers introduced by a template resolve at the macro's definition
  site, not the use site: local/private definitions of the defining set are
  canonicalized to hidden defining-set symbols (`@crips:<Set>:<name>`), while
  selectively imported items and `Prelude` exports are canonicalized to
  `@crips-import:<Set>:<name>`. Namespace/alias-qualified references
  (`Alias.name`, `Namespace.Blueprint`, `Blueprint::Case`) resolve through the
  definition point's import namespaces. Builtins, keywords, literals and
  globally named constructors/contract methods are handled explicitly; a free
  template identifier that is unbound in the definition environment is a
  compile error even if the use site defines the same spelling.
- Template binder forms are alpha-renamed consistently: untyped and typed
  `let`/`var`, nested `do`/`unsafe` sequence blocks, anonymous `cane`/closure
  parameters (including typed/moded params), `for` destructuring patterns,
  `match` patterns including nested constructors, or-patterns and guards, and
  multiple macro expansion layers each keep distinct scopes. `gensym` produces
  fresh names that do not collide with user names. Definition-site
  constructors/contract methods in templates are rewritten to qualified hidden
  forms so definition-context resolution cannot be captured by same-named
  use-site declarations.
- Call-site syntax supplied through unquoted macro arguments is not renamed, so
  a macro-introduced binder does not capture a user binding of the same name.
- Macro quoting/quasiquote nesting preserves literal quoted data and unquotes;
  macro evaluation remains pure/sandboxed with the unchanged 100,000-step fuel
  and depth-128 limits (§10.1).

---

## 11. Ownership, territories, views, and cleanup

### 11.1 Model

crips has no user-written lifetime annotations. Every cane call, `do` block,
loop iteration, and task is a territory (scope) with an inferred lifetime.
Values are owned by the scope/binding that created or received them; moves
transfer ownership; `view`/`edit` borrow values for a statically checked live
range.

### 11.2 Moves, loans, and region schemes

- **Places:** a place is a binding root plus a statically known field path.
  Unknown indices/aliases collapse conservatively to a whole root/container;
  edits/views of provably disjoint field paths may coexist. Per-place moved
  state supports partial moves and reinitialization; whole-binding `put!`
  reinitializes a moved/released binding and re-arms its cleanup/drop guard.
- **Loans/views:** `view`/`edit` loans record their kind, root places, origin
  dependencies, and last-use/liveness. A returned or stored view must point
  into a surviving `view`/`edit` parameter, never a local or `take` parameter;
  stored view roots propagate through constructors, fields, `put!`, closures,
  containers, and `_`/choice payloads. `edit` arguments require a mutable
  binding/edit parameter (or unique temporary); active edits exclude reads,
  edits, moves, and aliases of overlapping places.
- **CFG/dataflow fixed points:** loop-carried move/edit/loan state over body
  fallthrough, `continue`, `break`, and `while`/`for` condition paths uses a
  budget-free worklist fixed point over finite monotone state (union/merge at
  joins); there is no 64-pass cap or "last approximation" fallback.
  Non-stabilization is reported as an internal compiler error.
- **NLL/last use:** a loan ends at its last use along the CFG. Branch-local
  last-use state is suspended/merged so a view live on one branch remains live
  at the join; mutating/editing a dependency after its last use is accepted.
  Closure captures keep their view loans live while the closure can be
  called/passed/stored, and helper/closure calls propagate view origins through
  inferred region schemes.
- **Region schemes:** hidden schemes for named canes, implementation methods,
  and closures are solved by monotone worklist iteration over the finite subset
  lattice of parameter dependencies until stabilization (no pass cap). Cache
  entries cover every cane and impl method (including inherited default
  methods); contract method calls use the contract's scheme promise and each
  implementation is checked to refine it, while calls through `(any Contract)`
  or generic bounds use that contract promise. Calls without a recorded scheme
  (e.g. indirect closure parameters) conservatively track all argument/closure
  origins instead of unsoundly approximating the callee.
- Borrow checking is entirely static; there is no runtime lease tracking for
  `view`/`edit`.

### 11.3 Borrow checker guarantees and conservative boundaries

The borrow checker is an engineering dataflow analysis (see
`docs/ARCHITECTURE.md` §3.3 for the formal model) rather than a mechanized
machine-checked proof. Its guarantees are:

- Moves, partial moves, reinitializations, and loop-carried state reach a
  monotone fixed point (no fixed pass cap; non-stabilization is an internal
  error).
- NLL last-use releases view loans after their last CFG use; branch-dependent
  and disjoint-field precision is supported, and multi-root/helper/contract/
  dynamic-any calls track all promised dependencies.
- Escape checks reject returning/storing views of locals or `take` parameters,
  escaping lock-guard views, and closure view returns without surviving input
  origins.
- Conservative boundaries: unknown/aliased places collapse to root places;
  closure values invoked indirectly or higher-order calls without a recorded
  scheme propagate all captured/argument origins; generic/associated types are
  handled through declared bounds/contract schemes; aggregate view returns of
  contract methods conservatively depend on all inputs. These approximations
  may reject some valid programs but do not silently ignore tracked
  dependencies. The safety case remains empirical/engineering, not a mechanized
  soundness proof.

### 11.4 Deterministic cleanup and `Release`

- Locals release in reverse declaration order at scope/function exit (including
  early `return` in normal execution); record fields and choice payload fields
  release in declaration order; replacement via `put!` evaluates the new value,
  releases the old value, then stores the new one. Whole-binding `put!`
  re-arms the cleanup/drop guard after a moved or replaced binding is
  reinitialized.
- `take` parameters own transferred values and release them at callee exit;
  moving/returning a local disables cleanup for the source binding.
- A blueprint can implement `Release` with
  `(cane release ((self (edit Self))) -> ())`. Release canes must be infallible
  (return `()`). Cleanup failures are the responsibility of explicit `close`
  canes returning `Outcome`.
- Native backend drops `Text`, `Bytes`, `Box`, `List` (recursively), closures
  (refcounted environments and captured drops), `Rc`/`Arc`/`Weak`,
  `Cell`/`RefCell`/`Arena`, `Mutex`/`RwLock` and guards, `Map`/`Set`/`Deque`,
  `Array`, user blueprints, and `Release` implementations through generated
  guards/helpers. Shared mutable capture cells are released by cleanup
  guards/closure environments and drop their stored value once at the last
  release; the interpreter tracks shared mutable cells with refcounted tokens
  and drains queued `Release` calls at scope boundaries. Text allocations use
  owner-tracked temporary frames for scope-exact reclamation of temporaries and
  owned bindings.
- Lock guards release deterministically on scope exit, early return/break, or
  explicit `guard-release!`; releasing an already-released guard is a no-op in
  runtime helpers while checker/borrow rules reject use of released-guard views.
- Static values with cleanup/drop helpers are dropped in reverse initialization
  order on orderly program exit, after local/task cleanup and before the final
  runtime allocation-registry safety net; interpreter and native complete
  static drops on both normal and error-`Outcome` exits.
- Allocator-registered runtime allocations have a final `crips_runtime_cleanup`
  at process exit; this is a safety net, not a substitute for deterministic
  drops. Panics abort without guaranteed unwinding/cleanup (§13.3).
- Memory leaks are safe in the language model (not memory unsafety), though
  tests and ownership rules aim to avoid them.

### 11.5 `Copy` and `Release` interactions

`Copy` blueprints are validated field-by-field as described in §5.3 and cannot
implement `Release`. `Release` implementations must have the exact receiver
edit signature and are run on deterministic cleanup. A blueprint may contain
non-`Copy` fields and still be moved; copying requires explicit `clone` or
`Copy` status.

### 11.6 `const` and `static`

- `(const Name [Type] expr)` declares an immutable named value; optional type
  is checked against/used to type the value. `(static Name Type expr)` declares
  a typed immutable named value.
- **Compile-time evaluation (CTFE):** before either backend runs, `const_eval`
  validates and evaluates every `const`/`static` initializer with a restricted
  pure evaluator (1,000,000 evaluation steps, expression depth 256, value-size
  limit 65,536 units). Supported expressions include literals, checked scalar
  arithmetic/comparison/bitwise ops, pure Text/Bytes/Range/list/record/choice/
  container constructors and pure immutable readers/transformations, `get`,
  pattern matching, `if`/loops over finite pure data, and the documented
  whitelisted builtins (`text-concat`, `format`, `concat`, `slice`, casts,
  collection constructors/getters, `list`, `array`, `range`, `problem`,
  `with-context`, `is-ok`/`is-err`/`is-some`/`is-none`, `panic`/`assert` whose
  traps become compile diagnostics). References to other `const`/valid
  `static` declarations are allowed.
- **Forbidden in initializers:** I/O/clock/random/env, `extern`, unsafe blocks/
  pointers/unchecked ops, contract method calls, non-whitelisted user canes,
  tasks (`spawn`/`await`), closures/indirect calls, mutation (`put!`, `set-at!`,
  `push!`, `*set!`, `cell-set!`, etc.), `return`, `?`, and reading mutable/
  interior-mutable state. Compile-time traps (overflow, divide by zero,
  out-of-range conversion, explicit panic) are compile-time diagnostics rather
  than deferred runtime traps.
- **Cycles and order:** the analyzer builds a dependency graph across all
  loaded sets, rejects direct/mutual cycles with the full path (e.g.
  `initialization cycle: a -> b -> a`), and initializes/evaluates declarations
  in deterministic topological order with declaration/load-order tie-breaking.
  Both backends eagerly initialize all declarations in that order before `main`
  or tests; there is no lazy first-use/`pthread_once` path. Literal primitive
  `const`/`static` values may be inlined where semantically equivalent.
- **Value semantics and handles:** reading a `const`/`static` value produces
  value semantics (native uses `clone_static`, interpreter uses
  `deep_clone_static`) while preserving shared-handle identity. `const`
  initializers cannot create, contain, or depend on shared handles (`Rc`, `Arc`,
  `Cell`, `RefCell`, `Mutex`, `RwLock`, `CancellationToken`, etc.). `static`
  may use the whitelisted shared-handle constructors `Rc`/`Arc`/`Cell`/
  `RefCell` (and `Arc<Mutex<T>>`/`Arc<RwLock<T>>` for synchronized handles);
  storing `Mutex`/`RwLock` directly by value in a static is rejected with a
  diagnostic recommending an `Arc`/`Rc`/`Cell`/`RefCell` wrapper.
- **Exit drops:** static values with drop/`Release` helpers are dropped once in
  reverse initialization order on orderly exit (normal return, `Outcome` error
  exit, test completion), before runtime allocation-registry cleanup. Panics/
  aborts skip guaranteed cleanup. `const` values are compile-time read-only
  values without runtime drop obligations.

### 11.7 Interior mutability (`Cell`, `RefCell`, synchronization)

- `Cell<T>` provides single-task value mutation (`cell-new`/`Cell`,
  `cell-get`, `cell-set!`).
- `RefCell<T>` provides dynamically checked borrow flags
  (`refcell-borrow-read!`, `refcell-borrow-write!`,
  `refcell-release-read!`, `refcell-release-write!`, `refcell-get`,
  `refcell-set!`). Conflicting borrows/accesses panic; violations are
  programming bugs, not recoverable errors.
- Cross-task mutation uses generated lock types/synchronization primitives:
  `Mutex<T>`/`RwLock<T>` with safe guards/scoped closure APIs (§12.4), `Arc`,
  atomics, channels, condition variables, and barriers (`lib/Concurrency.crips`).
  Raw pointers are not automatically transferable or shareable.

---

## 12. Tasks, concurrency, and async I/O

### 12.1 Structured tasks

```scheme
(let task (spawn (cane () -> Int 42)))
(let value (await task))
```

- `(spawn expr)` expects a zero-argument cane value and returns a `Task` whose
  result type is the cane's return type. `(Task T)` type annotations are
  accepted in all type positions (bindings, parameters, returns, fields,
  generics, modes, bounds) and resolve to the same move-only task handle; task
  handles are `Transfer` iff `T` is `Transfer`, and never `Share`.
- Every task owns a cancellation token linked to the spawning context's token
  (the root/main or enclosing task token). `current-token` returns the active
  token; `task-token` returns a task handle's token; canceling a parent token
  makes descendants observe cancellation through the parent link.
- `(await task)` joins the task and yields its result; awaiting the same task
  twice panics ("already awaited"/"task with no result"). Cancellation is
  cooperative/advisory: plain `await` still returns the task's value (if any);
  `(await-checked task)` returns `(Outcome T Cancelled)`, producing
  `Err(Cancelled)` when the task token is canceled at await time and otherwise
  `Ok(value)`. A canceled/discarded result value is released/dropped exactly
  once before returning `Err(Cancelled)`. Canceling a child does not cancel its
  parent/siblings; cancellation after join is harmless (tokens remain valid as
  process-lifetime handles).
- Task handles are runtime-shared cores in native code; structured task scopes
  in native code install a cleanup list that joins every task spawned in the
  scope at scope exit (including returns and breaks), so un-awaited tasks are
  still joined. Cancellation of a parent while awaiting a child propagates to
  the awaited child's token/descendants.
- There are no detached tasks. The interpreter executes `spawn` eagerly inline
  while modeling token parent/child linkage, cancellation requests, checked
  await, and deterministic result drops; it does not run concurrent coroutines,
  work stealing, or real races (native provides those).

### 12.2 Runtime model (native)

- Stackful user-level coroutines run on a work-stealing pool of pthread worker
  threads. `CRIPS_WORKERS` selects 1–16 workers (default CPU count capped at
  16); queued tasks can be stolen, a running task stays on its worker, and
  `await`/async I/O waits suspend the coroutine rather than blocking a worker
  (workers help run other tasks while waiting).
- Cancellation tokens are refcounted/process-lifetime handles with an atomic
  cancel flag and parent pointer; `crips_token_is_cancelled` walks the parent
  chain, so requesting cancellation on a parent marks all descendants canceled
  without traversing children, race-free under atomics. Spawn snapshots the
  current task/root token as parent; async jobs snapshot the current task token
  as `owner_token` and cooperative waits/helpers poll it, failing the job with
  `"async operation cancelled"` and unwinding/releasing worker slots promptly.
  Parent/child task join waits are woken by scheduler state and observe
  cancellation via the token chain.
- Synchronous blocking syscalls (file/TCP/stdio runtime helpers) execute on a
  dedicated blocking pool when called from a task, so scheduler workers are not
  blocked. Contended compiler-native lock acquisition also suspends the calling
  task cooperatively (try-lock + scheduler sleep) instead of blocking a worker;
  non-task callers use normal pthread blocking locks.
- `lib/Async.crips` starts async file/TCP/UDP/DNS jobs on a lazy helper pool
  (`CRIPS_IO_WORKERS` 1–16, default 4) with generation-tagged slots, reference
  counting, release/slot reuse, shrinking slot tables, explicit cancellation,
  and deadline wrappers. File/TCP/UDP helpers use cancellation-aware cooperative
  waits (nonblocking opens/I/O plus poll/time slices) and unwind/release their
  pool slots promptly on cancellation or deadline. DNS/hostname lookups run on
  an owned, joined resolver pool (`CRIPS_DNS_WORKERS` 1–16, default 4, max 16)
  with generation-safe request slots; abandoned requests are reaped, resolver
  workers are joined at shutdown, and there are no detached helper threads. An
  OS `getaddrinfo` call already in progress remains uninterruptible: the job
  returns/abandons promptly, the worker finishes the syscall, and the stale
  result is discarded/reaped.
- The interpreter emulates async file jobs deterministically (status, cancel,
  timeout, release/stale handle, slot stats) and rejects async UDP/DNS/TCP as
  native-only.

### 12.3 `Transfer` and `Share`

`Prelude` declares two marker contracts, `(contract Transfer)` and
`(contract Share)`. Cross-task safety uses them as follows:

- `Transfer`: a value may be moved to another task/worker.
- `Share`: a read-only view may be shared across tasks.

Structural derivation (exhaustive table):

- `Transfer` is true for: `Unit`, `Bool`, `Char`, all integer widths, floats,
  `Text`, `Bytes`, `Never`, `Range`, `ArrayLen`, all SIMD vector types,
  `CancellationToken`; `View<T>` iff `T` is `Share`; `Task<T>` iff `T` is
  `Transfer`; `Array<T,N>` iff `T` is `Transfer`; `Box`, `List`, `Deque`,
  `Arena`, and `Set` iff their element type is `Transfer`; `Map` iff key and
  value are `Transfer`; `Arc<T>` iff `T` is both `Transfer` and `Share`;
  `Mutex<T>`/`RwLock<T>` iff `T` is `Transfer`; records/choices iff all fields
  are `Transfer`; generic `T` iff `(where (Transfer T))` is in scope; and local
  user blueprints with `(unsafe-implement Transfer Blueprint)`.
  `Rc`, `Weak`, `RefCell`, `Cell`, `RawPtr`, `Any`, `Cane`, guards (`MutexGuard`,
  `RwLockReadGuard`, `RwLockWriteGuard`), `Edit`, and unbounded generic
  parameters are not `Transfer`.
- `Share` is true for: scalars, `Text`, `Bytes`, `Never`, `Range`, SIMD,
  `CancellationToken`; `View<T>` iff `T` is `Share`; `Arc<T>` iff `T` is both
  `Transfer` and `Share`; `Mutex<T>`/`RwLock<T>` iff `T` is `Transfer`;
  records/choices iff all fields are `Share`; generic `T` iff
  `(where (Share T))`; and local user blueprints with
  `(unsafe-implement Share Blueprint)`. `Rc`, `Weak`, `Box`, `List`, `Map`,
  `Set`, `Array`, `Deque`, `Arena`, `Cell`, `RefCell`, `RawPtr`, `Edit`,
  `Cane`, `Any`, `Task`, guards, and unbounded generic parameters are not
  `Share`.
- `(unsafe-implement Transfer T)` / `(unsafe-implement Share T)` are gated
  marker opt-ins only for local user blueprints; `implement Transfer`/
  `implement Share` without unsafe is rejected, and marker impls on built-ins/
  foreign types are rejected by the orphan/local rule. Explicit marker impls
  add opt-in classification for types that would otherwise fail structural
  derivation; structural derivation remains true independent of marker impls.
- `spawn` capture checking rejects moving a non-`Transfer` value into a task;
  capturing a view/borrow of a value requires the inner type to be `Share`.
  `put!` targets count as captures. Generic functions carrying
  `(where (Transfer T))` / `(where (Share T))` have those bounds checked at
  concrete call/instantiation sites. Spawn captures are cloned/retained into
  closure environments in native code and source owned bindings move where
  applicable; captured mutable `var`s share a locked cell.
- Mutable cross-task access must go through an exclusive move, a synchronized
  standard type (`Arc<Mutex<T>>`, atomics, channels, compiler lock values), or
  a shared mutable capture cell (whole-variable locked reads/`put!`), whose
  internal unsafe code establishes the invariant. Raw pointers and lock guards
  are neither `Transfer` nor `Share`.

### 12.4 Cancellation, locks, and synchronization

- **Cancellation surface (Prelude):** `CancellationToken`, `Cancelled`,
  `token-new`/`cancel-new` (create root token), `token-cancel!`/
  `cancel-request!` (idempotent cancellation request returning `Bool`),
  `token-cancelled?`/`cancel-requested?` (returns `Bool`, observing parent
  tokens), `current-token`, `task-token`, `task-cancel!`/`task-cancel`, and
  `await-checked`. `Cancelled` implements `Error-From` into `Problem` (message
  `"cancelled"`), so `?` propagates canceled operations as ordinary errors.
  Tokens are `Copy`/`Transfer`/`Share`; cancellation is cooperative and
  descendants observe ancestor requests through the token parent link.
- **Safe compiler-native locks:** `(Mutex T)`/`mutex-new` and
  `(RwLock T)`/`rwlock-new` construct owning synchronized values; `mutex-lock`
  returns a `MutexGuard<T>`, `mutex-try-lock` returns `Maybe<MutexGuard<T>>`,
  `rwlock-read-lock`/`rwlock-write-lock` and their try variants return
  `RwLockReadGuard<T>`/`RwLockWriteGuard<T>` or `Maybe<...>`. Guards expose
  `mutex-guard-get`, `mutex-guard-set!`, `rwlock-read-guard-get`,
  `rwlock-write-guard-get`, `rwlock-write-guard-set!` (read guards are
  read-only), `guard-release!`, and deterministic auto-release at scope exit.
  Scoped closure APIs `mutex-with`, `rwlock-read-with`, and `rwlock-write-with`
  pass a view/edit of the guarded value to a closure and release on return.
  Lock/with APIs also accept `Arc<Mutex<T>>`/`Arc<RwLock<T>>`.
  Guards are move-only, not `Copy`/`Transfer`/`Share`; they cannot escape a
  cane return, be captured by a closure, or be held across `await` (compile
  errors); views obtained from a guard become invalid after `guard-release!` or
  guard scope exit. Contended acquisition in a task suspends cooperatively
  rather than blocking a scheduler worker; lock poisoning is not represented
  (panics abort).
- **Legacy/wrapper concurrency API:** `lib/Concurrency.crips` re-exports the
  Prelude cancellation token API and retains backward-compatible raw wrappers:
  `MutexHandle`/`RwLockHandle` extern mutex/rwlock operations, atomic integers
  with default sequentially-consistent convenience operations plus explicit
  `AtomicOrdering` (`Relaxed`, `Acquire`, `Release`, `AcqRel`, `SeqCst`) ordered
  operations and `atomic-fence`, condition variables (`cond-wait`,
  `cond-wait-timeout`, notify), barriers, cancellation tokens, int/text
  channels, and loopback TCP listeners/streams. Channel receive in the eager
  interpreter panics instead of blocking; native supports blocking cross-task
  channels. Raw wrapper lock acquisition from tasks uses the same cooperative
  lock primitive.
- Native async file/TCP/UDP helpers use cooperative nonblocking/poll
  cancellation and task-token observation; DNS lookups use an owned joined
  resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16) with abandoned requests
  reaped and workers joined at shutdown (no detached helpers); an OS
  `getaddrinfo` already running remains uninterruptible while its result is
  discarded.

### 12.5 Compiler-native containers and smart pointers

The compiler provides built-in generic types with direct native/tree-walker
support (separate from the `lib/SmartPointers.crips` handle wrappers):

- `Rc<T>`, `Arc<T>`, `Weak<T>` (`rc-new`/`Rc`, `arc-new`/`Arc`, `rc-clone`,
  `arc-clone`, `rc-get`, `arc-get`, `rc-downgrade`, `arc-downgrade`,
  `rc-upgrade`, `arc-upgrade`, `rc/arc-strong-count`, `rc/arc-weak-count`,
  `weak-strong-count`, `weak-weak-count`). `Arc` strong/weak counts are atomic;
  `Rc` is single-task. Using a dropped shared pointer or double-dropping an
  explicit handle panics in native runtime helpers; weak upgrade returns
  `Maybe<Rc/Arc<T>>`. `clone` on `Rc`/`Arc`/`Weak` retains the shared handle
  and increments its count.
- `Cell<T>` (`cell-new`/`Cell`, `cell-get`, `cell-set!`), `RefCell<T>`
  (`refcell-new`/`RefCell`, get/set, borrow/release flags), `Mutex<T>`/`RwLock<T>`
  and their guards/scoped APIs (§12.4: `mutex-new`/`Mutex`, `rwlock-new`/`RwLock`,
  lock/try-lock/with/guard get/set/release; clone on a bare Mutex/RwLock makes
  a fresh lock copy), `Arena<T>` (`arena-new`/`Arena`, `arena-push!`,
  `arena-get`, `arena-set!`, `arena-len`, `arena-clear!`). `clone` on
  `Cell`/`RefCell`/`Arena`/`Deque` produces an independent copy (`RefCell` clone
  resets borrow flags); `arena-set!` returns `Bool` (`true` on in-bounds write,
  `false` for an out-of-bounds index without writing).
- `Map`/`HashMap`/`OrderedMap` (`map-new`/aliases, `map-put!` returns whether
  key existed, `map-get` returns `Maybe V`, `map-get-or`, `map-contains?`,
  `map-remove!`, `map-len`, `map-clear!`, `map-key-at`, `map-value-at`),
  `Set`/`HashSet`/`OrderedSet` (`set-new`/aliases, `set-insert!`,
  `set-contains?`, `set-remove!`, `set-len`, `set-clear!`, `set-at`),
  `Deque<T>` (`deque-new`/`Deque`, push/pop/peek front/back, `deque-len`,
  `deque-clear!`, `deque-at`, `deque-is-empty?`). `Map`/`Set` use bucketed
  hash tables with structural hashing/equality and a linked insertion-order
  list, giving average O(1) lookup/insert/remove while preserving deterministic
  insertion order for `key-at`/`value-at`/`set-at`; the `HashMap`/`OrderedMap`/
  `HashSet`/`OrderedSet` aliases use the same implementation.
- `Array<T, N>` operations: `(array e0 e1 ...)` (and alias `(Array ...)` in
  expression position) infers length and element type; `(array-filled N value)`
  takes an explicit non-negative length literal and fill value; `array-new`
  accepts either `(array-new N value)` or one fill value with the length
  inferred from an annotated `(Array T N)` binding/context (otherwise
  `array_infer_length` errors). Also `len`/`array-len`,
  `empty?`/`array-is-empty?`, `at`/`array-at`, `set-at!`/`array-set-at!`,
  `for` iteration, `clone`, structural equality, and deterministic element
  cleanup (including `Release` elements, nested arrays, and zero-length
  arrays). Bounds are checked in safe accessors and
  `unchecked-at`/`unchecked-set-at!` are unsafe. Length is part of the type
  (a non-negative integer literal); declaration/value length mismatch is a
  compile error, and there is no grow/shrink surface.
- `List<T>` operations: `(list ...)`, `len`, `empty?`, `at`, `set-at!`,
  `push!`, `pop!`, `clear!`, `clone`; `Box<T>`: `(box expr)`; `Bytes`:
  `bytes-zero`, `bytes-filled`, `len`, `empty?`, `at`, `set-at!`; `Range`:
  `(range start end)`.
- SIMD families `F32x4` (`Vec4f`), `F64x2` (`Vec2d`), `I32x4` (`Vec4i`),
  `I64x2`, `U8x16`, `F32x8`, `F64x4`, `I32x8`, `I64x4`, `U8x32`: sugar
  constructors `(F32x4 a b c d)`/`(F32x8 ...)` etc., `splat-*`,
  `simd-add/sub/mul/div/min/max`, `simd-neg/sqrt/abs`, `simd-fma`,
  `simd-lane`, `simd-set-lane`, `simd-reduce-add`, `simd-dot`. `simd-sqrt`
  and `simd-fma` accept only floating-point SIMD vectors (integer families are
  rejected at compile time). Constructor lane types/counts and constant lane
  indices are checked at compile time; dynamic lane indices are bounds-checked
  at runtime. Integer lane arithmetic follows backend lane semantics (wrapping
  in the runtime/interpreter implementations). Explicit SIMD breadth is the
  listed 128-bit and 256-bit families/intrinsics only; exotic target-specific
  intrinsics beyond this surface are not exposed (§17).

---

## 13. Errors, `Outcome`, `?`, and panic

### 13.1 `Outcome` and `Problem`

`Prelude` defines:

```scheme
(blueprint Problem (code Text) (message Text) (context (List Text)))
(blueprint (Outcome T (E Problem))
  (case Ok (value T))
  (case Err (error E)))
```

`(problem "message" extra...)` creates a `Problem` with code `"error"` and
displayed extras appended to `context`; `(with-context p "note")` appends
context. `is-ok`, `is-err`, `is-some`, `is-none` are prelude helpers.
`read-file`/`write-file`/`parse-int`/`parse-float` return `Outcome` with
`Problem` errors; `read-text!`/`write-file!`-style panic wrappers exist for
infallible-use cases (`read-text!`, `write-text!`).

### 13.2 `?`

`(? expr)` requires `expr` to have type `(Outcome T E1)` and the nearest
enclosing cane/closure to return an `Outcome` with error type `E2`. On `Ok` it
yields the value; on `Err` it returns `Err` from the enclosing cane, converting
once when `E1 != E2`:

- identical error types propagate unchanged;
- otherwise the checker resolves an implementation of the Prelude contract
  `(Error-From E2)` for `E1` (contract declaration in §7.1:
  `(cane error-from ((self (take Self))) -> Target)`); it records the concrete
  impl and substitutions in `try_conversions`, and both backends lower an
  explicit conversion call on the `Err` path. The success path never invokes
  the conversion. If none exists, `? cannot convert error ...` is emitted; if
  multiple/overlapping conversions apply, the coherence/ambiguity rules reject
  them. Only one conversion step is performed (no transitive chains); callers
  may compose conversions inside their own `Error-From` impl.
- `Prelude` provides `(implement (Error-From Problem) Text)` and
  `(implement (Error-From Problem) Cancelled)` (message `"cancelled"`), so
  Text errors and cancellation values convert through `?`; user sets may
  implement `Error-From` for their own error types (subject to L1 orphan/
  overlap rules and exact `take` signature validation).
- Generic/bounded conversion: `(where (Error-From E2 E1))` permits `?` inside
  generic bodies; bounds are checked at instantiation with the target error type
  and the resolved conversion is monomorphized/invoked by both backends. Bound
  satisfaction verifies both receiver and contract target type arguments, not
  merely the existence of some impl for the receiver.

`?` on a non-`Outcome`, or when the enclosing return type is not a compatible
`Outcome`, is a compile-time error.

### 13.3 `panic` and assertions

- `(panic text)` aborts the process immediately with a `panic: ...` message.
- `(assert cond)` / `(assert cond message)` aborts via panic when `cond` is
  false; the optional message is printed with `assertion failed:`.
- There is no exception unwinding and panics are not catchable. Destructors and
  `Release` canes are not guaranteed to run after a panic; the OS reclaims
  process resources. The interpreter skips drop frames on a panic trap.
- Safe runtime checks that abort through panic include bounds checks
  (`at`, `set-at!`, `pop!`, text slice/index, SIMD lane, arena/deque/map/set/
  array index, negative indices), width-aware integer overflow and
  divide/modulo-by-zero checks (including signed `MIN/-1` division) in both
  backends, RefCell borrow violations, failed exhaustiveness fallback, and
  explicit assertion/panic. Float division does not trap (IEEE-754). Unsafe
  unchecked operations disable these checks (§14).

---

## 14. Unsafe code

### 14.1 Unsafe contexts

An `unsafe` expression block or an `unsafe-cane` body enables unsafe operations.
Calling an `unsafe-cane` or an unsafe builtin outside an unsafe context is a
compile-time error. Safe code cannot issue raw pointer operations or unchecked
operations directly.

### 14.2 Unsafe operations

Only inside unsafe contexts:

- **Raw pointers:** `(RawPtr T)`/`(Ptr T)`, `ptr-null`, `ptr-from-int`,
  `ptr-to-int`, `ptr-add`, `ptr-sub`, `ptr-offset`, `ptr-diff`, `ptr-eq?`,
  `ptr-read`, `ptr-write!`, `ptr-copy!`, `ptr-addr` (address of an addressable
  local in native code; model addresses in interpreter), `ptr-cast`.
- **Manual memory:** `alloc` (returns `RawPtr U8`), `realloc`, `dealloc`
  (native uses raw `malloc`/`realloc`/`free`; interpreter models an address
  space and heap allocations).
- **Unchecked arithmetic/casts/indexing:** `unchecked-add`, `unchecked-sub`,
  `unchecked-mul`, `unchecked-div`, `unchecked-rem`, `unchecked-neg`,
  `unchecked-at`, `unchecked-set-at!`, and `unchecked-i8`/`i16`/`i32`/`i64`/
  `u8`/`u16`/`u32`/`u64`/`isize`/`usize`/`f32`/`f64`/`char`/`bool`.
- **Inline assembly:** `(asm "template" (out "=r" place) (in "r" expr) (in-out "+r" place) (clobber "cc") ...)`
  takes operand clauses for output, input, read-write (`in-out`) operands and
  clobbers, with `%0`/`%1`... references into the declared operand list and
  `%%` for a literal `%`; templates are validated for `%` escapes and operand
  bounds. Constraints must satisfy the supported GCC/Clang extended-asm shape
  (`out` starts `=`, `in-out` starts `+`, `in` has no output prefix/'&',
  early-clobber `&` allowed on outputs only, numeric inputs may match an output
  operand, no duplicate output places), memory constraints require addressable
  variable/field places, operands have scalar types, and output operands must
  be mutable scalar variable/field places. Native emits `__asm__ volatile(template
  : outputs : inputs : clobbers)`. The interpreter emulates common integer
  instructions (`mov`, `add`, `sub`, `imul`, `xor`, `and`, `or`, `shl`, `shr`,
  `inc`, `dec`, `neg`, `nop`) over declared operands and rejects other
  instructions/templates as native-only. The legacy `(asm "nop")` form with no
  clauses remains accepted.
- **Target intrinsics:** `popcount`, `clz`, `ctz`, `byte-swap`, `fence`
  (64-bit integer intrinsics; `clz`/`ctz` return 64 for zero; `fence` is a full
  memory fence).
- **Extern canes:** `(extern [abi] name ((p T)...) -> R)` declares a C-ABI
  symbol (default `"c"`), accessible only from unsafe contexts. The native
  backend emits an `extern` declaration and links against the runtime/C ABI; the
  interpreter emulates a fixed set of runtime `crips_*` primitives used by the
  standard library and rejects other extern calls as native-only.

Unchecked operations have no safety checks: out-of-bounds writes, invalid
pointer reads/writes, double frees, data races through raw pointers, and
invalid assembly are undefined behaviour. The standard library wraps unsafe
runtime externs in safe wrappers whose contracts are documented in
`docs/ARCHITECTURE.md`.

---

## 15. Standard library

The standard library lives in `lib/` as crips sets. There are 30 `.crips` files
including `Prelude` (29 standard sets plus `Prelude`).

- **Prelude:** `Outcome`, `Problem`, `Maybe`, `Ordering`, `Release`, `Copy`,
  marker contracts `Transfer` and `Share`, generic `(Error-From Target)` with
  `Text`/`Cancelled` → `Problem` impls, generic `(Iterator T)` with
  `next -> (Maybe T)`, `CancellationToken`, `Cancelled`, cancellation builtins
  (`token-new`/`cancel-new`, `token-cancel!`/`cancel-request!`,
  `token-cancelled?`/`cancel-requested?`), and outcome/maybe predicates.
- **Iterator contract:** any blueprint implementing `Iterator` with `next`
  taking `(self (edit Self))` can be iterated by `for`, including destructuring
  and `break`/`continue`. `for` also iterates ranges and lists directly.
- **Core data/text sets:** `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`,
  `Unicode`, `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`,
  `Bitset`, `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Random`, `Http`,
  `Reader`, `Strings`, `Io`, `Net`, `Sql`.
- **Concurrency/async/etc.:** `Concurrency`, `Async`, `SmartPointers`,
  `Allocator`, `Parallel`. `Concurrency` re-exports the Prelude cancellation
  token API and retains legacy raw mutex/rwlock/atomic/channel/condvar/barrier/
  TCP wrappers; compiler-native safe locks/guards are documented in §12.4.
  `Allocator` declares an `Allocator` contract with
  `alloc-int`/`alloc-count`/`alloc-reset!` and provides `BumpArena` (wrapping
  `SmartPointers.ArenaInt`) plus `BumpList`; it is not a general allocator-ABI
  replacement. `SmartPointers` provides `CellInt`, `RefCellInt`, `RcInt`,
  `ArcInt`, `WeakInt`, `ArenaInt` handle wrappers over runtime primitives.
  `Parallel` provides task-parallel list map/sum/count helpers using `spawn`/
  `await`.
- **Built-in prelude/library canes** are ordinary definitions or compiler
  builtins; no undocumented standard-only syntax magic exists beyond the
  compiler builtins listed in §5–§12 and §14. Runtime/extern primitives are
  declared with `extern` and gated by `unsafe` inside the library sets.
- **Declared contracts:** `Prelude` declares `Release`, `Copy`, marker
  `Transfer`, `Share`, generic `Iterator T`, and `(Error-From Target)`;
  `Allocator` is declared in `lib/Allocator.crips`; set-local contracts appear
  in tests/examples. The broader contract catalog sketched in the long-term plan
  (equality, ordering, hashing, formatting, collection building, etc.) is not
  implemented as named standard contracts; corresponding operations are plain
  canes/builtins or set-local helpers.

See `lib/*.crips` headers for exact exported names, and
`tests/conformance/Stdlib*.crips` for tested contracts.

---

## 16. Execution, build, and CLI

### 16.1 Compiler pipeline

1. **Reader** (`sexpr.rs`): S-expressions, spans, comments, literals, quote
   sugar, and hygiene metadata (introduction scopes plus definition-site
   context).
2. **Expander** (`expand.rs`): collect macros with definition-site
   declarations/imports/namespaces and expand with fresh scopes; template free
   identifiers and constructors/contract methods are canonicalized to
   definition-site hidden symbols; all binder shapes alpha-renamed; fuel/depth
   limits unchanged.
3. **AST parser** (`ast.rs`): sets/declarations/types (including associated
   projections, `Task T`, `any` existential bindings)/patterns/expressions.
4. **Loader/checker** (`loader.rs`, `check.rs`, `ty.rs`): set loading and
   imports/re-exports, whole-program registration, field/case visibility,
   blueprint layout cycle check, contract associated types/impls, orphan/
   overlap coherence, ambiguity-aware method resolution, Error-From bounds,
   Transfer/Share classification, lock/guard and cancellation builtins, unsafe/
   type/exhaustiveness checks and resolution side tables.
5. **Ownership checker** (`borrow.rs`): CFG/worklist fixed points (no pass cap),
   place/path-aware moves/edits, NLL last-use, closure/stored/helper view origin
   propagation, region-scheme inference and contract promise refinement,
   guard-derived view invalidation, Transfer/Share capture rules, contract
   dynamic-any scheme use.
6. **Compile-time evaluator** (`const_eval.rs`): validates pure `const`/`static`
   initializers, builds cross-set dependency graph/cycle diagnostics,
   deterministic topological order, CTFE with step/depth/size limits and
   deterministic static init/exit-drop metadata.
7. **Execution backends:**
   - `interp.rs`: tree-walking interpreter using the same checked AST/resolution
     tables; used by `crips test` and `crips run --interp`. Runs eager static
     init/drop, token/cancellation model, guard release, Error-From conversion
     selection with actual type substitutions.
   - `codegen.rs` + `runtime.c`: native C11 lowering compiled by clang/LLVM
     with `-std=gnu11 -O3 -march=native -flto -fuse-ld=lld -s
     -fno-stack-protector -fno-asynchronous-unwind-tables -fno-unwind-tables -pthread`
     and `-lm` (fallback omits `-march=native` if rejected). Sanitizer builds retain
     symbols/unwind info and add `-fsanitize=SPEC -fno-omit-frame-pointer -g`
     (plus `-fno-sanitize-recover=all` for `undefined`). Runtime supports
     work-stealing tasks with cooperative cancellation tokens, blocking pool,
     async helper pool with task-token cancellation, owned joined DNS resolver
     pool, cooperative task lock waiting/guards, checked width-aware arithmetic
     traps, text ownership, deterministic drops, eager static init and reverse
     exit drops, reference-counted smart pointers/containers, SIMD lane helpers,
     and concurrency externs. `range.rs` performs checked overflow-check elision
     only for operations proven safe; unproven operations retain checks across
     all widths.

### 16.2 CLI commands

| Command | Purpose |
|---|---|
| `crips check <file.crips>` | Load, expand, type/contract/exhaustiveness check, ownership check |
| `crips test <file.crips>` | Run `(test "name" body...)` forms in the interpreter |
| `crips run [--interp] [--sanitize[=SPEC]] <file.crips> [args...]` | Compile and run natively, or interpret |
| `crips build <file.crips> [-o out] [--sanitize[=SPEC]]` | Build native executable (default output `<stem>`) |
| `crips bench <file> [--runs N]` | Native benchmark runner (median/mean/min ms) |
| `crips profile <file> [--runs N]` | Native timing + binary size/section profile |
| `crips version` | Print compiler version (`crips 0.1.0` currently) |

Native `run`/`build` accept `--sanitize` (equivalent to
`--sanitize=address,undefined`) or `--sanitize=SPEC`, or use the
`CRIPS_SANITIZE` environment variable; a CLI flag overrides the environment.
SPEC accepts comma-separated `address`/`asan`, `undefined`/`ubsan`,
`thread`/`tsan`, `leak`, or `off`/`none`/`0`, plus aliases such as `on`, `1`,
`asan`, `ubsan`, and `tsan`. `thread` cannot be combined with `address`/`leak`.
Sanitized native builds keep symbols/unwind info and add
`-fno-omit-frame-pointer -g`; `undefined` also sets
`-fno-sanitize-recover=all`. `tests/run_native_tests.sh` defaults to
`CRIPS_SANITIZE=address,undefined`; `CRIPS_SANITIZE=thread` selects TSan mode,
and `CRIPS_SANITIZE=none` disables instrumentation.

Compiler build: `cargo build --release --manifest-path compiler-rust/Cargo.toml`
(producing `compiler-rust/target/release/crips`; debug build works too). Native
execution requires `clang` (plus `lld` and `libm`, pthreads). Test and
verification commands are listed in `README.md`; current verified counts and
remaining work are in `docs/plans/crips-language-plan.md`.

### 16.3 Entry point and process exit

`main` is the entry cane, looked up by short name `main` in any loaded
non-Prelude set (preferring set `Main`). Accepted return types:
`()`, an integer (exit status truncated to int), or `(Outcome T E)` (on `Ok`,
exit 0 unless `T` is an integer return value; on `Err`, print `error: ...` and
exit 1 in native/interpreter). Other return types are treated permissively
(native ignores the value and exits 0). Before `main`/tests run, both backends
eagerly initialize all `const`/`static` declarations in deterministic
`decl_eval_order`; on every orderly exit (main return/Outcome Err or test
completion) static values are dropped in reverse initialization order before
runtime allocation-registry cleanup. Panics abort without this drop path.
`crips test` runs each test in a fresh interpreter with static init/drop around
each test; tests must evaluate to `()`.

### 16.4 Crips-written compiler

`compiler/compiler.crips` is the primary crips-written native compiler and
self-hosting target. It compiles crips, including its own source, to C11 and
invokes clang; the runtime (`compiler/crips_rt.c` with
`compiler/crips_rt_async.c`) is deterministically located and embedded into
generated C, so builds do not depend on `-I compiler` or a fixed working
directory. It has broad coverage of the language surface: dynamic `any`
contracts, visibility and unsafe gating, error conversion, const/static
validation and startup ordering, macros, generics/impl coherence,
closures/guards/tasks/async/concurrency/I/O, collections/smart
pointers/SIMD/inline asm, and compiles all `lib/` sets and examples. Full
seed parity is not yet established; the current implementation limits are
listed at the end of this subsection and in the language plan.

**Bootstrap fixed point.** `bash compiler/build.sh` builds the Rust seed in
`compiler-rust/` if needed, compiles `compiler/compiler.crips` to produce
`build/cripsc1`, then builds `build/cripsc2` with cripsc1 and `build/cripsc3`
with cripsc2, verifies `build/cripsc2.c` and `build/cripsc3.c` are
byte-identical, and benchmarks cripsc2 compiling its own source (~30 s in the
current snapshot).

**Compiler tests.** `bash compiler/tests/run.sh` runs the valid demo programs
plus seed-surface conformance fixtures and rejects `compiler/tests/bad/*` and
all `tests/compile_fail/*` cases with the expected diagnostics. The latest
snapshot reports `23 run, 20 conformance, 177 rejected, 0 failed`. A Rust-vs-selfhost output/exit-code comparison harness is available via
`tests/run_selfhost_parity.sh` across `conformance`, `native`, `native-fail`,
`compile-fail`, `examples`, and `lib`; its `lib` category only imports each set,
and rejection checks compare diagnostic substrings rather than full diagnostics.

**Implemented self-hosted surface (partial parity):**

- Bare top-level declarations and `(set Name ...)` wrappers with multiple
  declarations. Export visibility and qualified/private namespace rules are
  enforced (private fields/cases, per-set constructors, contract privacy).
  `use` supports selective imports, re-exports/aliases, and nested imports;
  set lookup searches the input file's ancestor directories and `lib/`/cwd.
  Prelude provides `Problem`, generic `Outcome`/`Maybe`, `Ordering`, contracts
  (`Copy`, `Share`, `Transfer`, `Release`, `Iterator`, `Error-From`), and
  cancellation tokens.
- Scalars (`Int`, sized ints, `Float`/`F32`, `Bool`, `Text`, `Char`, `Unit`,
  `Bytes`), arrays, generic/runtime lists, maps/sets/deques, smart pointers,
  locks/guards, SIMD families, tasks, closures, dynamic `any` handles, concrete
  and generic blueprints/contracts/impls with associated types/projections,
  defaults, bounds, `where` dispatch, return-type-hinted generic canes, and
  coherence/overlap/orphan/ambiguity checks.
- Prelude error helpers: constructors/patterns, `problem`/`with-context`,
  `is-ok`/`is-err`/`is-some`/`is-none`, `parse-int`, `?` propagation with
  `Text` → `Problem` conversion, and `Outcome`-returning `main`.
- Parameter wrappers `(view T)`, `(take T)`, `(edit T)`; typed/untyped
  `let`/`var`; typed empty lists and untyped empty-list inference from expected
  return/binding type; closure type syntax.
- Top-level `const`, records/choices, contracts/implementations, and macros
  (including `syntax` alias) with quote/quasiquote/unquote/splicing sugar.
- Macros (partial): a fixed pure syntax evaluator supporting
  quote/quasiquote/unquote/splicing, conditionals/blocks/`let`, `list`/`cons`/
  `append`/`len`, arithmetic and comparisons, and `gensym`, with fuel limit
  100000 and expansion depth limit 128. It does not yet provide the seed's full
  macro helper surface (text/list/atom helpers, full nested quasiquote depth,
  or macro-local helper recursion); binder renaming is partial, and an
  identifier unbound at macro definition time can resolve to a caller binding
  if that lookup succeeds. These are open parity gaps.
- Closures and first-class canes: anonymous lambdas and named canes as values;
  immutable captures snapshotted/cloned into refcounted closure environments
  with generated `__ClEnvDrop` destructors; outer mutable `var` captures
  heap-boxed into shared refcounted cells with recursive mutex locking (whole-
  variable `put!` evaluates RHS under the lock); generated drop-and-clone
  helpers and cleanup guards for closure/blueprint/choice fields, list
  operations, boxed records, returns, and spawn environments. A few expression-
  temporary copies (for example match scrutinee copies and cloned boxed-object
  field reads) rely on runtime-exit reclamation rather than a dedicated drop
  guard.
- Tasks: inline `(spawn (cane () -> T ...))` and `(await task)` on a persistent
  work-stealing pool (`CRIPS_WORKERS` 1..16, default CPU count capped at 16),
  per-worker mutex-guarded deques, LIFO local execution, FIFO stealing plus
  injector queue, joining-worker help (including nested spawn/await with
  `CRIPS_WORKERS=1`), completion join, result copy/free, and structured
  auto-join at runtime cleanup before allocation registry release.
- Control flow/expressions/contracts: `if`, `do`/`block`, `while`, `loop`,
  `break`/`break value`/`continue`, `for` over ranges/lists with destructuring,
  `return`, list/record/choice construction, field `get`, binding and field
  `put!`, pattern matching with literals/`_`/variables/or-patterns/records/
  concrete and generic choice patterns/guards/nested patterns and
  exhaustiveness checks, concrete implementations, default methods, generic
  implementations over blueprint families, receiver-family dispatch, generic
  `where` helper canes, and missing-method checks.
- Builtins: `args`, arithmetic/comparisons/boolean/bitwise, `min/max/abs`,
  `len`/`text-len`, `empty?`, `at`, `set-at!`, `push!`, `pop!`, `clear!`,
  `clone`, `range`, text operations, `format` (`~a`), `char-code`,
  `text-from-char`, `int->text`, `float->text`, `to-i64/to-u8/to-f64`,
  `println`/`eprintln`, `assert`, `panic`, `read-text!`, `write-text!`, and
  `system`.
- Ownership/Copy/diagnostics: static `Copy` classification (scalars, `Text`,
  `Unit`, `Never`, `Range`, closures/canes, user blueprints implementing `Copy`
  when all fields are Copy; lists, tasks, ordinary blueprints non-Copy) with
  field validation; move tracking for `take` calls, bindings, `put!`,
  constructors, and list literals with `use of moved value` and take-view
  diagnostics; path-sensitive `if`/`match` move merging; loop move fixed points
  over body/continue/break/while/for condition paths; mutability checks;
  termination/unreachable-code rejection; view-origin propagation through
  aliases/calls/constructors/`get`/closures/lists/closure fields, escape
  rejection, and path-aware NLL edit conflicts. Unknown names/types/fields/
  constructors, generic inference failures, arity/type mismatches, duplicate
  declarations/fields/cases, non-exhaustive matches, invalid `break`/`continue`,
  missing contract methods, immutable `put!`, Copy validation, move/view
  diagnostics, and unreachable code are emitted as `panic: <message>` with
  nonzero exit (no source line/column spans).

**Current self-hosted limitations (not seed parity):**

- Tokens carry text only (no source spans), so diagnostics have no source
  locations and are mostly panic strings rather than the seed's structured
  diagnostics.
- Type/ownership checking is token-based rather than the seed's typed AST
  analysis. Safety analysis is skipped for functions over 3000 tokens and
  programs over 30000 flattened tokens; the fallback retains checks but does not
  establish checker equivalence.
- `const`/`static` checking is token-based validation plus deterministic
  topological runtime startup construction. It is not the seed's CTFE
  evaluation and does not enforce the seed's step/depth/value-size limits.
- The macro evaluator and hygiene are partial as listed above.
- There is no self-hosted interpreter. Some expression temporaries (for example
  match scrutinee copies and cloned boxed-record field reads) rely on runtime-exit
  reclamation rather than dedicated drop guards.
- Parity tests are incomplete: only 20 of 73 conformance files run in
  `compiler/tests/run.sh`; `tests/run_selfhost_parity.sh` checks all
  conformance files but only imports each library set, and compile-fail checks
  compare expected diagnostic substrings. Default test scripts prefer
  `build/cripsc2` when present, whose `--interp` runs natively; set `CRIPS_BIN`
  to the Rust seed to exercise interpreter checks.

**Crips-compiler CLI and replacement behaviors:**

- `build`, `run`, `test`, `check`, `bench`, `profile`, and `version` are
  aligned with the seed CLI (`--sanitize[=SPEC]` and `CRIPS_SANITIZE` supported
  with ASan+UBSan/TSan flags). The legacy direct form
  `<input.crips> <output-binary>` remains for parity tooling.
- The self-hosted `test` command always uses the native test harness with the
  seed-compatible `test <name> ... ok` output; `run --interp` is accepted but
  runs natively (there is no self-hosted interpreter). `check` validates the
  frontend and prints `ok` on success. `profile` prints binary size and `size`
  sections.
- Native builds embed the runtime and use optimized clang flags by default
  (`-O3 -march=native -flto -fuse-ld=lld -s -fno-stack-protector
  -fno-asynchronous-unwind-tables -fno-unwind-tables -pthread -w
  -falign-functions=64 -fno-plt`), switching to sanitizer/debug flags when
  requested. The self-hosted safety analyzer elides checked `+`/`-`/`*` only
  for interval-proven operations; functions with bodies over 3000 tokens,
  programs over 30000 flattened tokens, or unsupported forms retain all checks.
- The runtime is a broad self-hosted port split across
  `compiler/crips_rt.c` and `compiler/crips_rt_async.c` rather than the literal
  seed `runtime.c` text; it covers collections, smart pointers/locks/guards,
  closures, formatting, tasks/cancellation/async I/O, networking/DNS, and
  sanitizer-compatible cleanup.

### 16.5 Crips-compiler port delta

The surfaces tracked by the completion plan (associated types and projections,
dynamic `any`, `(Contract::method ...)`, coherence and ambiguity checks, private
fields/cases and visibility, `Error-From` conversion, cancellation/guards/locks,
macro definition-site hygiene, const/static validation and deterministic startup
initialization, `Task` annotations, recursive layout diagnostics, checked
arithmetic/SIMD/asm, stdlib/async/concurrency) have corresponding implementations
in `compiler/compiler.crips`. Equivalent behavior is not yet established for all
of them: see the current self-hosted limitations in §16.4 (no source-located
diagnostics, token-based checks and analysis fallbacks, partial CTFE/macro
parity, no interpreter, incomplete parity evidence). The Rust seed remains the
bootstrap stage0, interpreter, and parity oracle until the acceptance gaps in
the language plan are closed.

---

## 17. Known limits and deviations (summary)

This section is deliberately negative: limitations that remain in the seed
implementation must not be assumed away. Item-2 gaps L1–L10 (associated
types/coherence/method resolution, visibility/constructor namespaces,
`Error-From`, Transfer/Share contracts + safe locks, task cancellation,
borrow/region precision and pass caps, definition-site macro hygiene,
compile-time const/static + static exit drops, layout/`Task T`, arithmetic edge
cases) are implemented, documented, and covered by the test suites listed in
`docs/ARCHITECTURE.md` §6; the entries below are the remaining limits.

1. **Whole-program compilation only.** No `.cripi` interface files, no separate
   compilation/checking of sets, no LTO/PGO across separately compiled units
   beyond clang's single-program `-flto`; source import cycles are loaded once
   rather than diagnosed.
2. **Interpreter vs native semantic differences:** interpreter tasks are eager
   with deterministic token modeling but no stackful suspension, work stealing,
   blocking pool, real concurrency/races, or channel blocking; async UDP/DNS/TCP
   are native-only; arbitrary extern canes are native-only beyond the runtime
   whitelist; aggregate pointer reads/writes are unsupported in the interpreter;
   inline asm emulates only the listed integer subset; immutable native closure
   captures are value snapshots while interpreter captures share binding cells.
   Checked arithmetic/conversions, Error-From conversions, views, mutable
   captures, const/static ordering/drops, and cancellation APIs align where both
   modes implement them.
3. **Native async helper ownership/cancellation caveat.** File/TCP/UDP helpers
   use cooperative nonblocking/poll waits and observe task cancellation/owner
   tokens; DNS/hostname lookups use an owned joined resolver pool
   (`CRIPS_DNS_WORKERS` 1–16, default 4, max 16) with abandoned requests reaped
   and workers joined; no detached helper threads remain. An OS `getaddrinfo`
   call already running remains uninterruptible while its stale result/request
   is discarded and its slot released.
4. **Inline `asm` surface.** Structured `out`/`in`/`in-out`/`clobber` clauses,
   `%N` operand references, `%%` escaping, validation, and native extended-asm
   emission are implemented; the interpreter emulates only the listed common
   integer instructions/templates over declared operands and rejects other
   instructions as native-only; exotic target-specific asm/intrinsics are not
   exposed.
5. **Surface breadth and representation limits.** SIMD covers only the listed
   128/256-bit families/intrinsics (float-only `sqrt`/`fma`, compile-time lane
   checks where constant, runtime checks for dynamic indices); exotic target
   intrinsics are not exposed. `Array<T, N>` has a compile-time literal length
   with no grow/shrink. `Map`/`Set` are insertion-ordered bucketed hash tables
   with structural hashing/equality and aliases share that implementation.
   `Allocator` is a contract/arena wrapper, not a general allocator ABI.
   `Mutex`/`RwLock` poisoning is not represented (panics abort).
6. **Dynamic dispatch limits.** Coercion boxing/writeback works for direct
   mutable places; escaped returns/closure captures/container handles clear
   writeback origin and fall back to copy semantics. Generic dynamic dispatch
   enumerates concrete program types at compile time. Dynamic handles must fix
   all associated types and matching contract/associated arguments; contract
   methods returning `Self` remain rejected dynamically. Guard values cannot
   escape canes or be captured/stored where escaped borrowed access would
   outlive them (§12.4).
7. **Borrow/checker engineering boundaries.** The place/loan/CFG worklist
   analysis (no fixed pass cap; internal error on non-stabilization) is an
   engineering dataflow formalization, not a mechanized proof. Conservative
   merge/alias/unknown-place fallbacks and aggregate-contract-scheme all-input
   over-approximation may reject valid edge programs; contract implementations
   must refine the declared scheme promise (§7.1, §11.2).
8. **Const/static implementation limits.** Both backends validate/evaluate
   initializers with CTFE limits (1,000,000 steps, depth 256, size 65,536 units)
   and eagerly rerun deterministic pure initialization in declaration order;
   native does not embed all composite CTFE values as read-only static data
   (pure constructors run at startup before `main`). Static direct
   `Mutex`/`RwLock` values are rejected (wrap in `Arc`/`Rc`/`Cell`/`RefCell`);
   `const` cannot hold shared handles. Panics/aborts skip static exit drops.
9. **Sanitizer evidence and test harness.** `crips run`/`build` support
   `--sanitize[=SPEC]` and `CRIPS_SANITIZE`; `tests/run_native_tests.sh`
   defaults to `CRIPS_SANITIZE=address,undefined` (ASan+UBSan with leak
   detection) and supports `CRIPS_SANITIZE=thread` for TSan. Sanitizer results
   are empirical evidence, not a proof; `LeakFree` still relies on
   `crips_runtime_cleanup` at exit as a safety net.
10. **Crips-written compiler.** `compiler/` is the primary native compiler and
    reaches a verified byte-identical stage2 = stage3 fixed point. It implements a
    broad surface (sets/imports/visibility, blueprints/contracts/associated
    types, dynamic `any`, generic/coherent impls, closures/tasks/cancellation,
    concurrency/async/I/O, locks/guards, unsafe gating, SIMD/asm, smart
    pointers/collections, stdlib sets), but full seed parity is not yet
    established. Open limitations: no source-located diagnostics (panic strings);
    token-based type/ownership checks with safety analysis skipped for functions
    over 3000 tokens/programs over 30000 flattened tokens; const/static token
    validation plus runtime startup init rather than true CTFE; partial macro
    evaluator/hygiene; no interpreter; some expression temporaries reclaimed only
    at runtime exit; and incomplete parity tests (20/73 conformance files in
    `compiler/tests/run.sh`, library parity only imports sets, rejection checks
    are substring-based). The Rust compiler remains the bootstrap stage0,
    interpreter, and parity oracle. Approved self-hosted CLI replacement
    behaviors: `test` always uses the native test harness and ignores
    `--interp`; `run` ignores `--interp` and runs natively; `check` validates the
    front end and prints `ok` on success; the runtime C source is embedded into
    generated C by locating `compiler/crips_rt.c` (and `crips_rt_async.c`) from
    the input file's ancestor directories or the current directory, so builds do
    not require `-I compiler` or a fixed working directory; set lookup searches
    from the input file's ancestor directories for `<Set>.crips` /
    `lib/<Set>.crips` and then the working directory's `lib/`, with `Prelude`
    flattened first; `profile` reports binary size and `size` sections rather
    than DWARF section parsing. The self-hosted runtime is a broad port split
    across `compiler/crips_rt.c` and `compiler/crips_rt_async.c`, not the same
    file text as the seed runtime.
11. **No complete mechanized formal soundness/1.0 proof.** The safety case is
    an engineering argument plus tests and sanitizer evidence. Shared mutable
    capture cells synchronize whole-variable reads/`put!` but not concurrent
    interior mutation of enclosing collections; OS `getaddrinfo` is
    uninterruptible; C unspecified function argument evaluation order differs
    from the interpreter's left-to-right order; raw `alloc` memory is untracked;
    panics skip cleanup; 256 KiB task stacks can overflow under deep recursion;
    TSan/loom-style exhaustive verification is absent; crips-compiler guarantees
    are limited to its documented surface and tests, with full seed parity still
    open.
