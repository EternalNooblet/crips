# Modules, imports, exports, and visibility

## Module form

Every source file contains one `(set ModuleName declaration ...)` form:

```crips
(set Helper
  (export Widget add base-value)
  (const base-value 10)
  (blueprint Widget (n Int))
  (cane add ((x Int)) -> Int (+ x 1)))
```

- The module name is a symbol after `set`.
- The file is discovered as `<ModuleName>.crips` (the loader searches relative
  to the importing file, configured library directories, `lib`/`runtime`
  directories, the main file directory and its `../lib`, plus library archives
  and the embedded standard library).
- A module is loaded once per program by its declared name. Instead of only
  rejecting cycles, the loader registers a module before loading its
  dependencies, so mutually referring modules can be loaded; the test modules
  `CycleA`/`CycleB` exercise this.
- Only declarations are allowed directly inside `set`. `cfg` may wrap any
  module-level declaration and contributes its children when selected; see
  [Conditional compilation](compile-time.md).
- Declarations in loaded modules are collected before type checking, so a
  function can call another function declared later in the same module
  regardless of declaration order (for duplicate names, the first match in
  lookup order wins).

## `use`

`use` is a module-level declaration in one of these forms:

```crips
(use Module)                  ; load module; no unqualified imports
(use Module (name1 name2))    ; load and import listed exported names
(use Module as Alias)         ; load and bind a qualifier Alias
```

Rules as implemented:

- `(use M)` loads `M`. Its exported names are then reachable with qualified
  syntax `M.name` (the module is registered under its declared name), but the
  names are not added to unqualified scope.
- `(use M (a b))` loads `M` and makes the listed names available unqualified,
  provided each name is exported by `M`. Importing a missing/non-exported name
  fails when the name is looked up. Functions, blueprints, contracts, and
  constants use this list.
- `(use M as A)` loads `M` and binds alias `A`; use qualified names such as
  `A.add` and `A.Widget`. A canonical `use` has either an alias or a name list,
  not both.
- Qualified names use a dot: `Alias.name` or `ModuleName.name`. The target
  name must be exported by the target module.
- Variant constructors are looked up specially: a non-aliased `use M` exposes
  exported variant constructors of `M` unqualified even if a selective name
  list is present (the current resolver does not consult the name list for
  variants). A variant is considered exported if either the variant name or
  its enclosing blueprint name is exported. Qualified constructor calls through
  an alias or module name (`A.Variant`) also resolve. Pattern heads compare
  against the bare variant/record name, not a qualified name.

## `export` and visibility

```crips
(export main Account open)
```

- `export` takes one or more symbol names; multiple `export` forms accumulate.
- Names not listed in `export` are private to the defining module. Exported
  declarations: `cane` functions, blueprints (records/choices), contracts,
  constants, and `extern` declarations.
- Exporting a blueprint makes its variants visible as described above;
  exporting a variant name alone also makes that variant visible.
- Macros are module-local and cannot be imported or exported to another
  module.
- Implementations are not imported/exported; the program's implementation
  table is searched when a contract method is called or a `where` constraint
  is checked.
- Imported names are not re-exported. Exporting a name that is not defined in
  the module does not create a usable export.

## Prelude

The module `Prelude` is loaded automatically. Its exported names (types,
contracts, functions, constants, and variant constructors) are available to
other modules as a fallback even without an explicit `use Prelude`. The
prelude defines core types such as `Outcome`, `Problem`, `Maybe`, `Ordering`,
and `CancellationToken`; see [Prelude](../stdlib/Prelude.md) for its public
API.
