# Conditional compilation, macros, and compile-time features

Crips compile-time processing happens before native code generation:

1. Parse files into S-expressions and load modules / `use` dependencies.
2. Flatten `cfg` declarations for the selected target.
3. Collect module declarations (Prelude first).
4. Expand macros in each module's function/contract/implementation bodies and
   constant values.
5. Prepare implementations (resolve contracts, mark Copy targets, check
   required methods).
6. Resolve constants.
7. Elaborate/type-check functions and monomorphize generic instantiations.
8. Check ownership/borrow/escape rules.
9. Emit native code.

## Conditional compilation: `cfg`

Module-level syntax:

```crips
(cfg selector declaration ...)
```

- `cfg` may wrap any module-level declaration (`cane`, `blueprint`,
  `contract`, `implement`, `const`, `macro`, `extern`, `use`, `export`, or
  nested `cfg`). If the selector matches the target OS, the child declarations
  are spliced into the module as if written directly; if not, they are ignored.
- `cfg` is handled at module flattening; it is not an expression form inside
  function bodies.
- Selectors:
  - `linux`, `unix`, `not-windows`, `linux-only` — true for the Linux target.
  - `windows`, `win32`, `not-linux`, `windows-only` — true for the Windows
    target.
  - `always`, `true` — always true; `never`, `false` — always false.
  - `(not selector)` — logical negation; exactly one selector.
  - `(and selector ...)` — all selectors true (empty list is true).
  - `(or selector ...)` — any selector true (empty list is false).
- Unknown selectors and malformed selector lists are compile errors.
- Both branches of a `cfg` are still syntactically parsed as S-expressions,
  but unselected declarations are not collected, expanded, or type-checked.
- Windows-target behavior remains unverified even though `windows`/`win32`
  selectors and PE output exist.

```crips
(set ConditionalDemo
  (export main)
  (cfg linux
    (cane platform-name () -> Text "linux"))
  (cfg windows
    (cane platform-name () -> Text "windows"))
  (cane main () -> ()
    (println (format "platform=~a" (platform-name)))))
```

## Macros

Declaration form:

```crips
(macro name (param ...) `template)
```

- `name` is a symbol; `(param ...)` is a list of parameter symbols; the body
  must be exactly one quasiquote form (a backtick followed by a template).
- Macros are **module-local**: they are only found when expanding calls in the
  same module. They are not imported/exported across modules and cannot call
  another module's macro.
- Expansion happens before type checking, on the AST (S-expressions). Calls
  are lists whose head is the macro name: `(name arg ...)`; the number of
  arguments must equal the number of parameters exactly. Macros can call
  macros recursively; expansion depth over 200 is an error.
- Expansion visits: function bodies (named canes), `const` values, contract
  default method bodies, and implementation method bodies. It does not expand
  inside blueprint fields/declarations, contract method signatures, `extern`
  signatures, module names, or `use`/`export` forms (except that a macro used
  in a body/const is expanded normally). Macro definitions are collected and
  available regardless of declaration order within the module.
- Substitution:
  - `,param` (unquote) in the template inserts the corresponding argument AST
    unchanged.
  - `,param` inside a list position splices/inserts one element; `,@param`
    (splice) at a list position inserts all elements when the argument is a
    list, or inserts the value as one element otherwise.
  - `,expr` where `expr` is not a macro parameter strips the comma and inserts
    that form literally (it is not evaluated at macro-expansion time).
  - An unquote of an unknown parameter inserts the symbol/form as written.
- Hygiene: binders introduced by `let`/`var` directly inside a `do` template
  are alpha-renamed to fresh names (`__m<N>_name`) and their uses within that
  `do` are renamed, unless the name is a macro parameter. This prevents
  template-introduced `let` variables from capturing call-site variables.
  Other binders (function/closure parameters, pattern bindings, etc.) are not
  renamed by this hygiene pass.
- Quasiquote forms outside macro expansion are a compile error ("quasiquote
  template used outside macro").

Examples from `macros_demo.crips`:

```crips
(macro assert-eq (expected actual)
  `(assert (== ,expected ,actual)))

(macro twice (expr)
  `(do
     (let tmp ,expr)
     (+ tmp tmp)))

(macro prepend-zero (xs)
  `(list 0 ,@xs))

(macro invoke (f a b)
  `(,f ,a ,b))

(cane main () -> ()
  (let temp 10)
  (assert-eq (twice 21) 42)
  (assert-eq (with-temp (+ temp 5)) 15)
  (assert-eq temp 10)
  (println (format "splice=~a" (len (prepend-zero (1 2 3))))))
```

For `(prepend-zero (1 2 3))`, the argument is the list `(1 2 3)` and `,@xs`
splices its elements into `(list 0 1 2 3)`. `invoke` shows `,f` in head
position substituting the symbol `+` so `(invoke + 2 3)` expands to
`(+ 2 3)`.

## Constants

Declaration form:

```crips
(const name value)
```

- Exactly three elements; `name` must be a symbol. There is no type annotation
  syntax for constants; the type is inferred from the value.
- Allowed constant value forms:
  - integer/unsigned integer/float/text/character/boolean literals;
  - a symbol naming another constant in scope;
  - a three-element `(+ a b)` or `(- a b)` form whose operands resolve to
    `Int` constants/literals (folded at compile time only for `Int`).
- Any other expression is rejected as "not a compile-time constant". There is
  no general compile-time function evaluation or `comptime` mechanism.
- Constants are emitted into data and loaded at runtime; they are immutable.
  Export/use/qualified lookup rules are the same as other module names.
- Macros are expanded in constant values before constant resolution.
- Constant names in expression position resolve to values; they are not
  mutable variables and cannot be `put!` targets.

## Other compile-time behavior

- Generic functions, blueprints, and contracts are type-checked and
  instantiated per concrete type arguments; generic implementations match
  target patterns and infer type parameters at compile time.
- `where` constraints are checked at compile time against the program's
  implementation table.
- Contract calls are resolved to implementation method instances at compile
  time for the receiver's concrete type.
- Module-level `cfg` selection, macro expansion, constant folding, generic
  monomorphization, and contract/implementation resolution are the complete
  set of user-facing compile-time features; there is no compile-time
  reflection or arbitrary compile-time code execution.
