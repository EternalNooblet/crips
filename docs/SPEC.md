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
`compiler/compiler.crips` is an independent crips-written compiler that
implements a documented subset (see §16.4).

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
  `blueprint`, `case`, `contract`, `implement`, `cane`, `unsafe-cane`, `const`,
  `static`, `test`, `extern`, `macro`, `syntax`.
- `where`, `->`, `as`, `when`, `or`, `view`, `edit`, `take`, `any` are contextual
  keywords inside the corresponding type/declaration/pattern forms.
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
decl         := blueprint | cane | unsafe-cane | contract | implement
              | const | static | test | extern
blueprint    := (blueprint header field-or-case*)
header       := Name | (Name type-param*)
type-param   := Name | (Name Type)
field        := (name Type)
case-clause  := (case CaseName field*)
cane         := (cane cane-header (param*) -> Type [where-clause] expr*)
cane-header  := Name | (Name TypeParamName*)
param        := (name Type) | (name (view Type)) | (name (edit Type)) | (name (take Type))
unsafe-cane  := (unsafe-cane header (param*) -> Type [where-clause] expr*)
contract     := (contract contract-header (cane-contract-method)*)
contract-header := Name | (Name TypeParamName*)
cane-contract-method := (cane cane-header (param*) -> Type [where-clause] expr*)
implement    := (implement Contract Type [where-clause] (cane ...)*)
where-clause := (where (Contract Type*)*)
const        := (const Name [Type] expr)
static       := (static Name Type expr)
test         := (test "name" expr*)
extern       := (extern ["c" | "abi-text"] Name ((name Type)*) -> Type)
macro-def    := (macro Name (param-name*) expr*) | (syntax Name (param-name*) expr*)

Type         := Name                       ; primitive, blueprint, or type param
              | (Name Type*)               ; generic blueprint/container
              | (view Type) | (edit Type)
              | (take Type)                ; only valid as a parameter mode in practice
              | (cane (mode-Type*) -> Type) | (Cane (mode-Type*) -> Type)
              | (any Contract Type*)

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
- A `const`/`static` value is an ordinary expression, not a restricted constant
  expression; both are lazily initialized once on first use (literal primitive
  values may be inlined); see §11.6 and §17.
- `(Array T N)` is a fixed-size generic array type whose second argument `N`
  is a non-negative integer literal (`N = 0` allowed; see §12.5). The checker
  validates arity, length literal, element-type consistency, and
  declaration/value length equality (`tests/compile_fail/array_*`). Length is
  part of the type and there is no grow/shrink surface.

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
  `Copy`, `Iterator`, `is-ok`, `is-err`, `is-some`, `is-none`.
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
  set. Only exported names can be reached through another set's import;
  unexported canes/blueprints/contracts/consts/statics are private to their
  set.

### 4.2 Visibility limits

- Blueprint fields and choice cases have no per-field/per-case visibility
  modifiers. All declared field and case names are usable wherever the
  blueprint is accessible, and constructors/case names share one program-wide
  namespace (duplicate blueprint/case names are rejected).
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
| `(Mutex T)`, `(RwLock T)` | Declared built-in type names; no safe constructors/methods beyond library wrappers currently |
| `(Arena T)` | Append/get arena handle |
| `(Map K V)`, `(Set T)`, `(Deque T)` | Compiler-native collections: `Map`/`Set` are insertion-ordered bucketed hash tables (`HashMap`/`OrderedMap`/`HashSet`/`OrderedSet` are aliases); `Deque` is a ring buffer (§12.5) |
| `(Array T N)` | Fixed-size inline/owned array of compile-time length `N` (generic; §12.5) |
| `(RawPtr T)` (alias `(Ptr T)`) | Unsafe raw pointer (numeric address representation) |
| `F32x4`/`Vec4f`, `F64x2`/`Vec2d`, `I32x4`/`Vec4i`, `I64x2`, `U8x16`; `F32x8`, `F64x4`, `I32x8`, `I64x4`, `U8x32` | 128-bit and 256-bit SIMD vector types |

`(view T)` and `(edit T)` are stored/returned reference types (read-only and
exclusive respectively); `(take T)` is a parameter-mode spelling and produces a
diagnostic if used as an ordinary type annotation. `(Task T)` appears in
inferred types/diagnostics for task handles but a user-written `(Task T)` type
annotation is not resolved by the seed checker; infer task types from `spawn`.
`(any Contract [Args...])` is a type-erased contract handle (§7.3).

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
  `RawPtr`, SIMD vector types;
- a user blueprint that explicitly implements `Copy`, provided every record
  field or choice-case field is `Copy` and it does not also implement
  `Release`.

`Text`, `Bytes`, `List`, `Box`, `Array`, `Rc`, `Arc`, `Weak`, `Cell`,
`RefCell`, `Arena`, `Map`, `Set`, `Deque`, `Cane`/closures, `Task`, and
ordinary (non-`Copy`) blueprints are move-only. `Release` can only be
implemented by move-only blueprints with the signature
`((self (edit Self))) -> ()`; a blueprint implementing both `Copy` and
`Release` is rejected.

### 5.4 Numeric and text semantics

- Integer arithmetic is checked width-aware in both backends: `+`, `-`, `*`,
  unary `-`, `/`, and `%` trap via `panic` on width overflow or
  divide/modulo-by-zero. Signed `MIN / -1` traps with `integer overflow` for
  every signed width; signed `MIN % -1` evaluates to `0` without C undefined
  behaviour. Unsafe `unchecked-*` operations bypass these checks (§14.2).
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
- Duplicate field names within a record/case, duplicate blueprint names, and
  case names colliding with any blueprint/case are errors. All blueprint/case
  names share a single program-wide constructor namespace.
- Recursive blueprints must use explicit indirection (`Box`, `List`, `Rc`,
  `Arc`, `Arena`, etc.). The front end does not perform an infinite-size check;
  a by-value recursive layout is rejected later by the native C compiler.

### 6.2 Access and mutation

- `(get object field)` reads a record field. Applying `get` to a choice is an
  error; use `match` to inspect a choice case. If `object` is a view/edit and
  the field is non-`Copy`, the result is a `(view FieldType)`.
- `(put! binding value)` replaces a `var` binding (or writes through an `edit`
  parameter). `(put! object field value)` replaces a record field of a mutable
  binding/edit parameter (or a boxed allocation in the interpreter).
- Targets of `put!` must be a binding name (not an arbitrary expression).
  Immutable `let` bindings and read-only views reject writes.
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
require a catch-all. Guarded arms do not contribute to exhaustiveness. The
unreachable-arm check currently only reports arms after an unguarded catch-all
wildcard/variable (it does not detect all redundant literal combinations). A
non-exhaustive match is a compile-time error; a runtime fallback panic remains
as a defensive check in generated code.

---

## 7. Contracts, implementations, and dispatch

### 7.1 Contract declarations

```scheme
(contract Show
  (cane show ((self (view Self))) -> Text))

(contract (Iterator T)
  (cane next ((self (edit Self))) -> (Maybe T)))
```

- A contract has an optional type parameter list and one or more method `cane`
  declarations. The receiver type is the special type name `Self`; the first
  method parameter is conventionally `self`.
- A contract method may omit its body (required method) or provide one (default
  method). Default methods are inherited by an implementation that omits the
  method; implementations may override them.
- Contracts do not currently support associated types/blueprints. `Self` is
  only valid in contract/implementation signatures, not as an ordinary cane's
  return type.

### 7.2 Implementations

```scheme
(implement Show Point
  (cane show ((self (view Point))) -> Text ...))
(implement Show (List T)
  (cane show ((self (view (List T)))) -> Text ...))
```

- `(implement Contract Type [where-clause] method...)` implements a contract
  for a concrete or generic type. Every non-default method must be provided;
  unknown/extra methods and missing methods are errors.
- Generic implementations infer type parameters from short uppercase names
  (one or two characters) appearing in the implemented type, unless the name
  resolves to a declared blueprint or built-in type. Bounds on implementations
  use `(where (Contract T) ...)`.
- Duplicate implementations with the same `Contract@type-display` key are
  rejected. The seed implementation does **not** enforce the plan's
  "implementation must live in the defining set of blueprint or contract"
  orphan rule across sets, and generic overlap checks are limited to the key
  comparison (§17 item 3).
- `implement Copy T` marks a user blueprint as `Copy` after field validation.
  `implement Release T` must provide the exact infallible signature
  `((self (edit Self))) -> ()`; implementing both is rejected.

### 7.3 Static, bounded, and dynamic dispatch

- Contract method calls use ordinary prefix syntax `(show x)`; there is no
  method-call dot syntax. The checker resolves the method name across known
  contracts and picks the first matching contract/implementation that fits the
  receiver and arguments (method names are effectively shared across contracts;
  avoid ambiguous duplicate method names).
- Concrete receiver types dispatch statically to the matching implementation.
- Inside generic code, `(where (Contract T))` bounds permit bound-method
  dispatch; bounds are checked at call sites when concrete types are known.
- `(any Contract [Args...])` is an explicit type-erased handle. Coercion of a
  concrete value to `(any Contract)` requires that the concrete type implements
  the contract. Passing/declaring `(view (any Contract))` or
  `(edit (any Contract))` supports read/edit dispatch.
- Dynamic dispatch boxes the concrete value at coercion. For direct mutable
  places, edit-through-`any` writes back to the originating place; immutable
  origins are defensively copied. A handle that escapes through returns,
  closures, or containers clears its writeback origin and falls back to copy
  semantics. Dynamic dispatch of a method returning `Self` is rejected.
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

- During quasiquote capture, template syntax receives a fresh hygiene mark per
  macro invocation. Between expansion and the next round, binders introduced by
  template `let`/`var`, sequence forms (`do`/`unsafe`), anonymous `cane`
  parameters, `for` pattern bindings, and `match` arm bindings/patterns are
  alpha-renamed to fresh `name#N` symbols, and references to those binders in
  the template are rewritten consistently. `gensym` produces explicit fresh
  names.
- Call-site syntax supplied through unquoted macro arguments is not renamed, so
  a macro-introduced binder does not capture a user binding of the same name
  (`tests/conformance/Macros.crips`).
- **Hygiene limit:** free identifiers introduced by a template (not binders)
  keep their source spelling and resolve at the use site; there is no
  definition-site binding resolution for arbitrary template symbols. Typed
  `let`/`var` forms in templates and some complex nested binding shapes are not
  renamed by the expander's sequence rule. Treat binder hygiene as the
  supported guarantee and free-reference hygiene as an open limitation.

---

## 11. Ownership, territories, views, and cleanup

### 11.1 Model

crips has no user-written lifetime annotations. Every cane call, `do` block,
loop iteration, and task is a territory (scope) with an inferred lifetime.
Values are owned by the scope/binding that created or received them; moves
transfer ownership; `view`/`edit` borrow values for a statically checked live
range.

### 11.2 Moves and loans

- Passing an owned non-`Copy` value to a `take` parameter moves it; the old
  binding cannot be read, moved, or borrowed again until reinitialized with
  `put!`. Whole-binding `put!` reinitializes a moved/released binding and
  re-arms its cleanup/drop guard.
- Initializing a binding from a non-`Copy` variable, constructing records/lists,
  pushing/storing non-`Copy` values, `box`, spawning with a non-`Copy`
  transferred capture, and returning/moving a local follow ownership transfer
  rules.
- Loop move analysis runs a repeated-iteration fixed point: moved state carried
  around the loop backedge (body fallthrough, `continue`, `break`, and
  `while`/`for` condition paths) is merged into the loop-head state until it
  stabilizes (64-pass cap). A `take` move without reinitialization followed by
  a read/move on a later iteration is rejected; reinitializing before use or
  across every path is accepted (`LoopMoves`, compile-fail `loop_move_*`,
  `LoopMovesNative`, `LoopMoveRejected`).
- `edit` arguments require a mutable binding or edit parameter (or a unique
  temporary). While an edit loan is active, reads/edits/aliases of the same
  owner conflict; two `edit` loans of the same owner in one call and an edit
  plus a read of the same owner in one call are rejected.
- Stored views bind to their origin roots. Edits conflict with stored views
  that are still live; liveness uses non-lexical last-use information within a
  body (approximate; see §11.3).
- A cane returning `(view T)`/`(edit T)` must return something whose origin is
  an input `view`/`edit` parameter, not a local value or `take` parameter.
  Closure-returned views and aggregate/stored views follow the same rule:
  local/alias/`take`-parameter escapes are rejected with diagnostics, and stored
  view roots are propagated through constructors/fields/`put!` and closure
  fields (`ViewClosureFields`, compile-fail `closure_return_view_*`,
  `stored_view_*`). The compiler records which input parameters a returned view
  may point into as a hidden region scheme (`view_deps`) and refines callers'
  dependency tracking with it. Schemes are solved to a fixed point across canes
  and implementation methods over the whole program.
- Borrow checking is entirely static; there is no runtime lease tracking for
  `view`/`edit`.

### 11.3 Known checker precision limits

The seed borrow checker is an engineering implementation, not a mechanized
region calculus or formally verified lattice. Earlier audit gaps for
loop-carried moves and closure/stored views are fixed with regression tests
(`LoopMoves`, `ViewClosureFields`, compile-fail `loop_move_*`,
`closure_return_view_*`, `stored_view_*`, and native fixtures). Remaining
precision limits include approximate NLL/path/alias handling, approximate
last-use propagation through closures/helpers, conservative/incomplete path
merging, region-scheme over/under-approximation for contract calls outside
recorded schemes, and the fixed-point cap of 64 passes (if not stabilized, the
last approximation is used). Orphan/coherence checks are incomplete (§17 item
3). The safety case is therefore an engineering argument plus tests/sanitizers,
not a formal soundness proof.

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
  `Cell`/`RefCell`/`Arena`, `Map`/`Set`/`Deque`, `Array`, user blueprints, and
  `Release` implementations through generated guards/helpers. Shared mutable
  capture cells are released by cleanup guards/closure environments and drop
  their stored value once at the last release; the interpreter tracks shared
  mutable cells with refcounted tokens and drains queued `Release` calls at
  scope boundaries. Text allocations use owner-tracked temporary frames for
  scope-exact reclamation of temporaries and owned bindings.
- Allocator-registered runtime allocations have a final `crips_runtime_cleanup`
  at process exit; this is a safety net, not a substitute for deterministic
  drops. Panics abort without guaranteed unwinding/cleanup (§9.2).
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
  is checked against/used to type the value.
- `(static Name Type expr)` declares a typed immutable named value.
- Both are checked as ordinary expressions in the set context and are lazily
  initialized **once on first use** in both backends. The native backend
  lowers non-literal values to `pthread_once`-guarded process-lifetime storage
  plus an accessor that preserves shared handle identity across reads
  (`Rc`/`Arc`/`Weak` increments refcounts; `Cell`/`RefCell` retain the same
  handle; value containers are copied as needed). Literal primitive values
  (`Int`/`Float`/`Bool`/`Char`/`Unit`) may be inlined as constants. The
  interpreter memoizes the first value and deep-copies value containers on
  static reads while preserving shared handles (`Cell`/`RefCell`/`Rc`/`Arc`/
  `Weak`).
- Dynamic initializers are not compile-time evaluated or restricted to
  constant expressions; native storage has process lifetime and no
  deterministic exit-time drop. Avoid initialization cycles and do not assume
  exit-time release of static values. Side effects in an initializer occur
  once per process/run on first use; synchronized handles (e.g. `Cell`) can be
  shared and initialized safely through the once path, while mutation of
  ordinary value containers behind a static relies on copy semantics (§17 item
  8).

### 11.7 Interior mutability (`Cell`, `RefCell`, synchronization)

- `Cell<T>` provides single-task value mutation (`cell-new`/`Cell`,
  `cell-get`, `cell-set!`).
- `RefCell<T>` provides dynamically checked borrow flags
  (`refcell-borrow-read!`, `refcell-borrow-write!`,
  `refcell-release-read!`, `refcell-release-write!`, `refcell-get`,
  `refcell-set!`). Conflicting borrows/accesses panic; violations are
  programming bugs, not recoverable errors.
- Cross-task mutation uses explicit synchronization types/primitives:
  `Arc`, atomics, mutexes/rwlocks, channels, condition variables, and barriers
  (`lib/Concurrency.crips`, §12.4). Raw pointers are not automatically
  transferable or shareable.

---

## 12. Tasks, concurrency, and async I/O

### 12.1 Structured tasks

```scheme
(let task (spawn (cane () -> Int 42)))
(let value (await task))
```

- `(spawn expr)` expects a zero-argument cane value and returns a `Task` whose
  result type is the cane's return type (inferred; no explicit `Task` type
  annotation in seed syntax).
- `(await task)` waits for completion and yields the result. Awaiting the same
  task twice panics ("already awaited"/"task with no result").
- Task handles are runtime-shared cores in native code; copying a handle shares
  the same task. Structured task scopes in native code install a cleanup list
  that joins every task spawned in the scope at scope exit (including returns
  and breaks), so un-awaited tasks are still joined.
- There are no detached tasks. The interpreter executes `spawn` eagerly inline
  (storing the result for a later `await`); it does not run concurrent
  coroutines or auto-join pending tasks. Native uses the runtime scheduler.

### 12.2 Runtime model (native)

- Stackful user-level coroutines run on a work-stealing pool of pthread worker
  threads. `CRIPS_WORKERS` selects 1–16 workers (default CPU count capped at
  16); queued tasks can be stolen, a running task stays on its worker, and
  `await`/async I/O waits suspend the coroutine rather than blocking a worker
  (workers help run other tasks while waiting).
- Synchronous blocking syscalls (file/TCP/stdio runtime helpers) execute on a
  dedicated blocking pool when called from a task, so scheduler workers are not
  blocked.
- `lib/Async.crips` starts async file/TCP/UDP/DNS jobs on a lazy helper pool
  (`CRIPS_IO_WORKERS` 1–16, default 4) with generation-tagged slots, reference
  counting, release/slot reuse, shrinking slot tables, cancellation, and
  deadline wrappers. File/TCP/UDP helpers use cancellation-aware cooperative
  waits (nonblocking opens/I/O plus poll/time slices) and unwind/release their
  pool slots promptly on cancellation or deadline. DNS/hostname lookups run on
  an owned, joined resolver pool (`CRIPS_DNS_WORKERS` 1–16, default 4, max 16)
  with generation-safe request slots; abandoned requests are reaped, resolver
  workers are joined at shutdown, and there are no detached helper threads. An
  OS `getaddrinfo` call already in progress remains uninterruptible: the job
  returns/abandons promptly, the worker finishes the syscall, and the stale
  result is discarded/reaped. Cancellation remains library-level (`Async` jobs
  and `Concurrency.CancellationToken`); there is no cancellation propagation at
  `await`.
- The interpreter emulates async file jobs deterministically (status, cancel,
  timeout, release/stale handle, slot stats) and rejects async UDP/DNS/TCP as
  native-only.

### 12.3 `Transfer` and `Share`

Two auto-derived marker properties govern cross-task values:

- `Transfer`: a value may be moved to another task/worker.
- `Share`: a read-only view may be shared across tasks.

Auto-derivation rules in the seed compiler:

- `Transfer`: scalars, `Text`, `Bytes`, `Range`, SIMD, `Task<T>` (if `T`
  transferable), `Arc<T>` when `T` is both `Transfer` and `Share`, `Mutex<T>`/
  `RwLock<T>` when `T` is `Transfer`, records/choices whose fields are all
  `Transfer`. `Rc`, `Weak`, `RefCell`, `Cell`, `RawPtr`, views of non-`Share`
  data, `Cane`/`Any`, `Edit`, and generic type parameters are not transferable.
- `Share`: scalars, `Text`, `Bytes`, `Range`, SIMD, `View<T>` if `T` is
  `Share`, `Arc<T>` when `T` is both `Transfer` and `Share`, records/choices
  whose fields are all `Share`. `Rc`, `List`, `Box`, `Map`, `Set`, `Mutex`,
  `RwLock`, `Cell`, `RefCell`, `RawPtr`, `Edit`, `Cane`/`Any`, `Task`, and
  generic parameters are not shareable by this derivation.
- `Transfer`/`Share` are built-in marker classifications only: no `Transfer` or
  `Share` contract declarations exist in `Prelude`/`lib` today, so user-written
  `implement Transfer`/`implement Share` is not available (the checker requires
  a declared contract). Custom transfer/share is limited to blueprints with
  derived fields; unsafe wrappers use runtime synchronization primitives instead.
- `spawn` capture checking rejects moving a non-`Transfer` value into a task;
  capturing a view/borrow of a value requires its inner type to be `Share`.
  `put!` targets count as captures. Spawn captures are cloned/retained into the
  closure environment in native code and the source owned binding is marked
  moved where applicable; captured mutable `var`s share a locked cell.
- Mutable cross-task access must go through an exclusive move, a synchronized
  standard type (atomics, locks, channels), or a shared mutable capture cell
  (whole-variable locked reads/`put!`), whose internal unsafe code establishes
  the invariant. Raw pointers are neither `Transfer` nor `Share`.

### 12.4 Cancellation and synchronization

- Language-level cooperative task cancellation is **not** implemented: there
  is no implicit cancellation token on `Task`, no cancellation propagation at
  `await`, and no detached-task cancellation. The standard library exposes a
  `Concurrency` cancellation token (`cancel-new`, `cancel-request!`,
  `cancel-requested?`) and `Async` job `job-cancel`/`job-release!` with
  timeouts; callers must poll/check them explicitly. Native async file/TCP/UDP
  helpers use cooperative nonblocking/poll cancellation, and DNS lookups use an
  owned joined resolver pool (`CRIPS_DNS_WORKERS` default 4, max 16) with
  abandoned requests reaped and workers joined at shutdown (no detached
  helpers); an OS `getaddrinfo` already running remains uninterruptible while
  its result is discarded.
- `lib/Concurrency.crips` wraps runtime primitives: mutexes, rwlocks, atomic
  integers with default sequentially-consistent convenience operations and
  explicit `AtomicOrdering` (`Relaxed`, `Acquire`, `Release`, `AcqRel`,
  `SeqCst`) ordered operations plus `atomic-fence`; condition variables
  (`cond-wait`, `cond-wait-timeout`, notify); barriers; cancellation tokens;
  int/text channels; loopback TCP listeners/streams. Channel receive in the
  eager interpreter panics instead of blocking; native supports blocking
  cross-task channels.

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
  (`refcell-new`/`RefCell`, get/set, borrow/release flags), `Arena<T>`
  (`arena-new`/`Arena`, `arena-push!`, `arena-get`, `arena-set!`, `arena-len`,
  `arena-clear!`). `clone` on `Cell`/`RefCell`/`Arena`/`Deque` produces an
  independent copy (`RefCell` clone resets borrow flags); `arena-set!` returns
  `Bool` (`true` on in-bounds write, `false` for an out-of-bounds index without
  writing).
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

`(? expr)` requires `expr` to have type `(Outcome T E)` and the nearest
enclosing cane/closure to return an `Outcome` with a compatible error type. On
`Ok value` it yields `value`. On `Err e` it returns `Err` from the enclosing
cane immediately. Error conversion implemented today:

- identical error types propagate unchanged;
- a `Text` error converts to `Problem` (code `"error"`, message = the text)
  when the enclosing cane returns `(Outcome U Problem)`;
- the checker contains a hook for a contract named `Error-From`, but no
  `Error-From` contract exists in the Prelude/stdlib and the backends do not
  invoke a conversion method; **custom `Error-From` conversions are not
  implemented** (§17 item 4).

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
  generic `(Iterator T)` with `next -> (Maybe T)`, and outcome/maybe predicates.
- **Iterator contract:** any blueprint implementing `Iterator` with `next`
  taking `(self (edit Self))` can be iterated by `for`, including destructuring
  and `break`/`continue`. `for` also iterates ranges and lists directly.
- **Core data/text sets:** `Math`, `TextUtil`, `Json`, `JsonParse`, `Iter`,
  `Unicode`, `Result`, `Csv`, `Path`, `Collections`, `CollectionsExtra`,
  `Bitset`, `Encoding`, `Hash`, `Graph`, `Matrix`, `Queue`, `Random`, `Http`,
  `Reader`, `Strings`, `Io`, `Net`, `Sql`.
- **Concurrency/async/etc.:** `Concurrency`, `Async`, `SmartPointers`,
  `Allocator`, `Parallel`. `Allocator` declares an `Allocator` contract with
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
- **Declared contracts:** only `Release`, `Copy`, and generic `Iterator` in
  `Prelude` and `Allocator` in `lib/Allocator.crips`. The broader contract
  catalog sketched in the plan (equality, ordering, hashing, formatting,
  collection building, error conversion, etc.) is not implemented as named
  contracts; corresponding operations are plain canes/builtins (`==`, `<`,
  builtins) or set-local helpers.

See `lib/*.crips` headers for exact exported names, and
`tests/conformance/Stdlib*.crips` for tested contracts.

---

## 16. Execution, build, and CLI

### 16.1 Compiler pipeline

1. **Reader** (`sexpr.rs`): S-expressions, spans, comments, literals, quote sugar.
2. **Expander** (`expand.rs`): collect and expand hygienic macros with fuel/depth limits.
3. **AST parser** (`ast.rs`): sets/declarations/types/patterns/expressions.
4. **Loader/checker** (`loader.rs`, `check.rs`, `ty.rs`): set loading and imports,
   macro-expanded whole-program registration, type/contract/generics/exhaustiveness/
   unsafe/transfer checks and resolution side tables.
5. **Ownership checker** (`borrow.rs`): moves and repeated-iteration loop
   fixed points, edits, stored-view live conflicts, stored/closure view escape
   validation, fixed-point cross-set region schemes, transfer/share capture
   rules (including `put!`-only captures).
6. **Execution backends:**
   - `interp.rs`: tree-walking interpreter using the same checked AST/resolution
     tables; used by `crips test` and `crips run --interp`.
   - `codegen.rs` + `runtime.c`: native C11 lowering compiled by clang/LLVM
     with `-std=gnu11 -O3 -march=native -flto -fuse-ld=lld -s
     -fno-asynchronous-unwind-tables -fno-unwind-tables -pthread` and `-lm`
     (fallback omits `-march=native` if rejected). Sanitizer builds retain
     symbols/unwind info and add `-fsanitize=SPEC -fno-omit-frame-pointer -g`
     (plus `-fno-sanitize-recover=all` for `undefined`). Runtime supports
     work-stealing tasks, blocking pool, async helper pool, owned joined DNS
     resolver pool, checked width-aware arithmetic traps, text ownership,
     deterministic drops, reference-counted smart pointers/containers, SIMD lane
     helpers, and concurrency externs. `range.rs` performs checked
     overflow-check elision only for operations proven safe; unproven operations
     retain checks across all widths.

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
(native ignores the value and exits 0). `crips test` runs each test in a fresh
interpreter with a clean environment; tests must evaluate to `()`.

### 16.4 Crips-written compiler

`compiler/compiler.crips` is the crips-written compiler (the target
self-hosted compiler). It compiles crips, including its own source, to C11 and
invokes clang; `compiler/crips_rt.c` is its runtime include (UTF-8 text,
checked values, type-erased lists, closures, formatting, threads/tasks, and
file/process primitives).

**Bootstrap fixed point.** `bash compiler/build.sh` builds the Rust seed in
`compiler-rust/` if needed, compiles `compiler/compiler.crips` to produce
`build/cripsc1`, then builds `build/cripsc2` with cripsc1 and `build/cripsc3`
with cripsc2, verifies `build/cripsc2.c` and `build/cripsc3.c` are
byte-identical, and benchmarks cripsc2 compiling its own source (~30 s in the
current snapshot).

**Compiler tests.** `bash compiler/tests/run.sh` runs 23 valid programs against
expected output and checks that 48 invalid programs under `compiler/tests/bad/`
are rejected with diagnostics (`23 run, 48 rejected, 0 failed`). Test names are
listed in `compiler/tests/run.sh`; valid cases cover loops, records/choices,
imports, prelude error handling, generics/contracts/generic impls, closures and
mutable cells, closure lifecycle/list ops/record fields, shared tasks/task pool/
auto-join, path/match/loop-fixed-point moves, unreachable early code, NLL/view
origins, Copy/ownership, and macros. Rejected cases cover types/names/arity/
fields/break/generics/immutability/missing contracts, moves across calls/let/
put/constructors/take/matches/loops/breaks/continues/guards, Copy field
validation, view conflicts/aliases/returns/closures/regions/stored/conditional
cases, and unreachable code.

**Supported subset:**

- Bare top-level declarations and `(set Name ...)` wrappers with multiple
  declarations. `export` clauses are parsed but export visibility is not
  enforced. `use` supports selective imports and aliases, searches relative to
  the input file/`lib/`/current directory, follows nested imports, and skips
  repeated sets. Built-in prelude: `Problem`, generic `Outcome T (E Problem)`,
  generic `Maybe T`, and `Ordering` (`Less`/`Equal`/`Greater`); `(use Prelude)`
  is a no-op.
- Scalars `Int`, `Bool`, `Text`, `Char`, `Unit`, `Float`, plus `(List T)` using
  a generic runtime list; concrete and generic blueprints with parameter
  defaults instantiated by compile-time monomorphization; generic canes
  monomorphized from argument types (return-type hints are not used for
  inference); `(where ...)` clauses are accepted and skipped for dispatch.
- Prelude error helpers: constructors/patterns, `problem`/`with-context`,
  `is-ok`/`is-err`/`is-some`/`is-none`, `parse-int`, `?` propagation with
  `Text` → `Problem` conversion, and `Outcome`-returning `main`.
- Parameter wrappers `(view T)`, `(take T)`, `(edit T)`; typed/untyped
  `let`/`var`; typed empty lists and untyped empty-list inference from expected
  return/binding type; closure type syntax.
- Top-level `const`, records/choices, contracts/implementations, and macros
  (including `syntax` alias) with quote/quasiquote/unquote/splicing sugar.
- Macros: pure syntax evaluator supporting `quote`, `quasiquote`, `unquote`,
  `unquote-splicing`, `if`, `do`/`begin`, `let`, `list`, `cons`, `append`,
  `len`, integer `+ - * min max`, and comparisons; binder hygiene alpha-renames
  template `let`/`var` binders per invocation; fuel limit 100000 and expansion
  depth limit 128. Not supported in macros: `gensym`, text helpers, arbitrary
  list/atom predicates, nested quasiquote depth handling beyond basic cases,
  macro-local recursion, or full definition-site resolution for non-binder
  template symbols.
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
  nonzero exit.

**Crips-compiler caveats and unsupported features:**

- `(unsafe ...)` and `(unsafe-cane ...)` are accepted and compiled as normal
  expressions/definitions; unsafe operations are not gated in the crips
  compiler.
- Export visibility is parsed but not enforced; `where` clauses are skipped
  for dispatch; return-type hints are not used for generic cane inference.
- It does not cover the full seed surface, `lib/` stdlib sets (the crips
  compiler has its own prelude subset), dynamic `any`, unsafe gating,
  async/concurrency APIs, or SIMD; macro helpers are a subset; diagnostics are
  basic and there are no runtime panic/assert semantics matching the seed;
  fixed-point guarantees are verified for this subset only. It has no separate
  interface files; allocation registry cleanup at `atexit` is a safety net for
  some temporaries.
- CLI: `cripsc <input.crips> <output-binary>` emits `<output>.c` and runs
  `clang -std=gnu11 -O2 -w -I compiler -o <output> <output>.c -lm -pthread`
  (respects `CRIPS_SANITIZE` for sanitizer builds). All repository examples
  compile and run with `build/cripsc2`.

---

## 17. Known limits and deviations (summary)

This section is deliberately negative: features from the long-term plan that
are not implemented or that retain limitations must not be assumed. The earlier
audit defects (loop-carried moves, closure/stored views, mutable capture
divergence, arithmetic parity/safety, `static`/`const` evaluation identity,
detached async helpers, and feature/benchmark/sanitizer coverage gaps) are
fixed and regression-tested; see `docs/ARCHITECTURE.md` §6.1 and
`docs/plans/crips-language-plan.md`.

1. **Whole-program compilation only.** No `.cripi` interface files, no separate
   compilation/checking of sets, no LTO/PGO across separately compiled units
   beyond clang's single-program `-flto`; source import cycles are loaded once
   rather than diagnosed.
2. **Field/case/constructor privacy.** Only set-level exports are enforced;
   fields/cases have no visibility modifiers; constructors/cases share one
   global short-name namespace.
3. **No associated types/blueprints in contracts; no orphan/local coherence
   rule; no full generic-overlap coherence; contract method names are resolved
   globally by name; `Transfer`/`Share` are built-in derived markers, not
   user-implementable contracts in the Prelude.**
4. **`Error-From` custom conversions are not implemented**; only `Text` →
   `Problem` conversion in `?`.
5. **Borrow/view checker approximations.** Loop move analysis uses a
   repeated-iteration fixed point over body fallthrough/`continue`/`break`/
   condition paths (64-pass cap), and closure-returned/aggregate/stored views
   are validated with escape diagnostics and lowered/run consistently for valid
   patterns (`LoopMoves`, `ViewClosureFields`, compile-fail `loop_move_*`,
   `closure_return_view_*`, `stored_view_*`). Remaining approximations include
   NLL/path/alias precision, last-use propagation through closures/helpers,
   and region-scheme over/under-approximation for calls outside recorded
   schemes. The checker is an engineering implementation, not a mechanized
   lattice or formally verified soundness proof.
6. **Macro hygiene and sandbox limits.** Hygiene is binder hygiene only, not
   free-symbol definition-site resolution (template free identifiers keep their
   spelling and resolve at the use site; typed template `let`/`var` and some
   complex binding shapes are not renamed by all sequence paths). Macros are
   pure, fuel-limited per invocation (100,000 steps), depth-limited (128), and
   cannot perform I/O or use ambient state.
7. **Interpreter vs native semantic differences:** eager tasks, async
   UDP/DNS/TCP native-only, extern whitelist, aggregate pointer reads/writes
   unsupported in the interpreter, asm integer subset, and immutable native
   capture snapshots. Checked width-aware
   integer arithmetic, signed `MIN/-1` handling, IEEE-754 float division,
   mutable captures, validated closure/stored views, `Array`/`Map`/`Set`/smart
   pointer clone semantics, and the emulated asm integer subset now align across
   backends.
8. **`const`/`static` semantics.** Initializers are ordinary expressions
   lazily initialized once on first use in both backends, not compile-time
   evaluated. Native uses `pthread_once` process-lifetime storage with shared
   handle identity preserved; literal primitive values may be inlined as
   constants (so literal reads do not re-run an initializer and are constant).
   Interpreter static reads deep-copy value containers while preserving shared
   handles (`Cell`/`RefCell`/`Rc`/`Arc`/`Weak`). Native static storage has no
   deterministic exit-time drop; avoid initialization cycles and do not rely
   on mutable value containers behind statics changing across reads.
9. **Task cancellation is library-level only.** No implicit cancellation token
   on `Task`, no propagation, and no cancellation at `await`; `Async`
   cancel/timeout plus `Concurrency` cancellation token are explicit APIs. The
   interpreter executes tasks eagerly and does not model concurrency, blocking
   pools, work stealing, or auto-join.
10. **Async interpreter parity.** The interpreter emulates async file jobs and
    deterministic cancel/timeout/release behavior; async UDP/DNS/TCP are
    native-only (`lib/Async.crips`).
11. **Native async helper ownership/cancellation caveat.** File/TCP/UDP helpers
    use cancellation-aware cooperative nonblocking/poll waits and unwind/release
    pool slots promptly. DNS/hostname lookups run on an owned joined resolver
    pool (`CRIPS_DNS_WORKERS` 1–16, default 4, max 16); abandoned requests are
    reaped, resolver workers join at shutdown, and there are no detached helper
    threads. An OS `getaddrinfo` call already running remains uninterruptible
    while its stale result/request is discarded and its slot released.
    Cancellation is still a library-level job API.
12. **Inline `asm` surface.** Structured `out`/`in`/`in-out`/`clobber` clauses,
    `%N` operand references, `%%` literal escaping, constraint/place/scalar
    validation, and native extended-asm emission are implemented. The
    interpreter emulates only the listed common integer instructions/templates
    over declared operands and rejects other instructions as native-only;
    exotic target-specific asm/intrinsics remain unavailable.
13. **Surface breadth and representation limits.** SIMD covers only the listed
    128-bit and 256-bit families/intrinsics (float-only `sqrt`/`fma`;
    compile-time lane checks where constant, runtime checks for dynamic
    indices); exotic target intrinsics are not exposed. `Array<T, N>` is a
    working fixed-size generic array whose length is a compile-time literal
    with no grow/shrink surface. `Map`/`Set` are insertion-ordered bucketed hash
    tables with structural hashing/equality, and `HashMap`/`OrderedMap`/
    `HashSet`/`OrderedSet` aliases share that implementation. `Allocator` is a
    contract/arena wrapper (`BumpArena`/`BumpList`), not a general allocator
    ABI.
14. **Dynamic dispatch limits.** Coercion boxing/writeback works for direct
    mutable places; escaped returns/closure captures/container handles clear
    writeback origin and fall back to copy semantics. Generic dynamic dispatch
    enumerates concrete program types at compile time.
15. **Interpreter vs native differences** are summarized in item 7 above
    (eager tasks, async native-only paths, extern whitelist, aggregate pointers,
    asm instruction subset, immutable capture snapshots, and aligned checked
    arithmetic/static/views/mutable-capture surfaces).
16. **Sanitizer evidence and test harness.** `crips run`/`build` support
    `--sanitize[=SPEC]` and `CRIPS_SANITIZE`; `tests/run_native_tests.sh`
    defaults to `CRIPS_SANITIZE=address,undefined` (ASan+UBSan with leak
    detection) and supports `CRIPS_SANITIZE=thread` for TSan. Both modes pass
    the native suite (`53 passed, 0 failed`). This is empirical evidence, not a
    mechanized proof; `LeakFree` still relies on `crips_runtime_cleanup` at
    process exit as a safety net.
17. **Crips-written compiler subset.** `compiler/` is the target self-hosted
    compiler with its own documented limitations (fixed point verified, but
    export visibility not enforced, no gensym/text macro helpers, partial
    hygiene, no full seed surface/stdlib/dynamic `any`/unsafe gating/async/
    concurrency/SIMD).
18. **No complete mechanized formal soundness/1.0 proof.** The safety case is
    an engineering argument plus tests and sanitizer evidence; the borrow/view
    checker is not a mechanized lattice, shared mutable capture cells
    synchronize whole-variable reads/`put!` but not concurrent interior mutation
    of enclosing collections, OS `getaddrinfo` remains uninterruptible, and
    crips-compiler guarantees are limited to its documented subset/tests.
