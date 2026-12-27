# Declarations

Inside a file's single `(set ModuleName ...)` form, only the following
declaration heads are recognized. Anything else is an "unknown declaration"
compile error.

| Declaration | Purpose | Reference |
| --- | --- | --- |
| `(use ...)` | load/import another module | [Modules](modules.md) |
| `(export names...)` | mark module names public | [Modules](modules.md) |
| `(cfg selector declaration...)` | select declarations by target OS | [Compile-time features](compile-time.md) |
| `(const name value)` | compile-time constant | [Compile-time features](compile-time.md) |
| `(blueprint ...)` | record or choice type | [Blueprints](blueprints.md) |
| `(contract ...)` | contract/interface declaration | [Contracts](contracts.md) |
| `(implement ...)` | implement a contract for a type | [Contracts](contracts.md) |
| `(cane ...)` | named function or generic function | [Functions](functions.md) |
| ``(macro name (params) `template)`` | syntax macro | [Compile-time features](compile-time.md) |
| `(extern ["c"] name ((p T)...) -> R)` | declare a compiler primitive | [Extern and unsafe](interop.md) |

Declarations may appear in any order within a module. `cfg` can wrap any
module-level declaration, including `use` and `export`.

## Module entry point

A program's main module (the input file passed to the compiler) must define a
`main` function unless checking or building a library/object without an entry
point. The compiler looks up `main` in that module and calls it with no
arguments; `main`'s signature is not separately validated, so it should take
zero parameters. Its return value is ignored by the startup code, so the usual
signature is:

```crips
(cane main () -> ()
  ...)
```

`(export main)` is conventional (and used by all examples) but entry lookup
is local to the main module.

## Other declaration rules

- Function declarations require a name, parameter list, `->`, and return type;
  see [Functions](functions.md).
- Blueprint declarations, choice cases, contract methods, and implementation
  methods have their own form requirements documented in their pages.
- Duplicate declaration names are not diagnosed as a separate declaration
  error; lookup uses the first matching declaration in its search order.
- A `macro` body must be exactly one quasiquote form; macros are expanded
  before type checking in the defining module only.
- An `extern` declaration without `->` or with a malformed parameter list is
  rejected at parse time. The optional string literal before the name is
  accepted (conventionally `"c"`).
