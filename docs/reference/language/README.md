# Crips language reference

This is the lookup reference for the Crips language as implemented by
`compiler/crips.c`. It describes syntax, static rules, and runtime behavior
rather than teaching the language. Standard-library modules and CLI tools are
documented separately in the [reference index](../README.md) and
[standard library index](../stdlib/README.md).

## Platform status

- 64-bit Linux x86-64 is the tested platform.
- The compiler has a 64-bit Windows target (and `windows`/`win32` conditional
  compilation selectors), but Windows runtime, DLL, networking, and related
  behavior are unverified. Treat OS-dependent behavior on Windows as
  unverified.

## Source shape

Crips source is S-expression syntax. A source file contains exactly one
`(set ModuleName ...)` form whose children are module declarations. There are
no infix operators and no semicolon statement terminators; `;` starts a line
comment. `()` is the unit value and unit type.

```crips
(set Hello
  (export main)
  (cane main () -> ()
    (println "hello, world!")))
```

## Pages

- [Lexical syntax and literals](lexical.md) - comments, symbols, numbers,
  strings, characters, reader forms.
- [Modules](modules.md) - `set`, `use`, `export`, qualified names, visibility,
  Prelude loading, module resolution.
- [Declarations](declarations.md) - every top-level declaration form and the
  `main` entry point.
- [Types and generics](types.md) - primitive types, type constructors, Copy
  classification, generic parameters and inference.
- [Blueprints: records and choices](blueprints.md) - record fields, choice
  variants, construction and field access.
- [Contracts and implementations](contracts.md) - contracts, default methods,
  implementations, generic implementations, `Copy`, `where` constraints.
- [Expressions and bindings](expressions.md) - evaluation forms, `let`/`var`,
  `get`/`put!`, calls, blocks.
- [Operators](operators.md) - arithmetic, comparison, logical, bitwise,
  min/max/abs, unchecked operators, numeric constraints and caveats.
- [Control flow](control-flow.md) - `do`, `if`, loops, `break`, `continue`,
  `return`, unreachable code.
- [Pattern matching](pattern-matching.md) - match arms, guards, patterns,
  exhaustiveness.
- [Functions](functions.md) - `cane` declarations, parameters, modes,
  generics, `where`, function values.
- [Closures](closures.md) - anonymous `cane`, `Cane` types, capture semantics,
  closure borrow tracking.
- [Ownership and borrowing](ownership.md) - move/copy rules, `take`, `view`,
  `edit`, liveness, escape rules, runtime memory note.
- [Errors, panics, and Outcome](errors.md) - `panic`, `assert`, `Problem`,
  `Outcome`, `?`, runtime checks and build-mode limits.
- [Tasks and cancellation](concurrency.md) - `spawn`, `await`, `Task`,
  shared captures, cancellation tokens, absence of `parallel`/`shared`
  keywords.
- [Compile-time features](compile-time.md) - conditional compilation, macros,
  constants, generic/contract compile-time resolution.
- [Extern and unsafe](interop.md) - `extern`, compiler primitives, `unsafe`,
  dynamic library builtins.
- [Compiler builtins](builtins.md) - core built-in operations for text, lists,
  formatting, errors, tasks, tokens, OS access, and native helpers.

## Implementation limits worth knowing

These are behaviors of the current compiler/runtime, not aspirational rules:

- Ownership, move, view/edit, and escape checks are enforced at compile time.
  The runtime allocates monotonically (bump allocator) and does not implement
  automatic drops or deterministic reclamation.
- Runtime guards for bounds, arithmetic overflow, division by zero, and shift
  counts are emitted only in hardened build mode. Default builds do not insert
  them.
- `(unsafe expr)` is currently an identity wrapper; no unsafe boundary is
  enforced. `unsafe` is not required around `extern`, `unchecked-add`, or
  `unchecked-mul`.
- `extern` names resolve only to the compiler's built-in primitive table, not
  arbitrary C ABIs.
- A few operations accepted by the type checker are not semantically reliable:
  ordering on `Text`, floating-point `abs`/`%`, and mixed `Int`/`Float`
  arithmetic. See [Operators](operators.md).
