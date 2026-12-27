# Extern, unsafe, and native primitives

## `extern` declarations

Syntax:

```crips
(extern "c" name ((param Type) ...) -> ReturnType)
(extern name ((param Type) ...) -> ReturnType)
```

- The optional string literal is accepted (conventionally `"c"`). The name,
  parenthesized parameter list, `->`, and return type are required; omitting
  `->` is a parse error (`bad_extern_malformed.crips`).
- Parameters use the normal `(name Type)` list and may use parameter modes;
  arguments are checked like a function call (arity and types, view/edit/take
  coercions).
- **Important constraint**: `extern` does not provide a general C ABI or
  arbitrary linker symbol lookup. At code generation the declared name is
  looked up in the compiler's built-in native primitive table; if not found,
  compilation fails with "unsupported external primitive 'name'". The runtime
  primitives are the low-level operations used by the standard library
  (memory, atomics, synchronization, sockets, async, randomness, platform
  helpers, etc.).
- Example from `compiler/tests/random_primitive_demo.crips`:

```crips
(extern "c" crips_random_u64 () -> Int)

(cane main () -> ()
  (let a (crips_random_u64))
  ...)
```

- An extern declaration is added to its module's function list and follows
  normal visibility rules (it can be exported/used like a function).
- The implementation's calling path passes up to six arguments through the
  native argument registers for the internal primitive call; there is no stack
  argument path in code generation, so declarations are intended for the
  bundled compiler primitives and should have at most six parameters.
- Windows primitive support is unverified per platform status.

## `unsafe`

Syntax:

```crips
(unsafe expr)
```

- `unsafe` expects exactly one expression and evaluates/returns it with the
  same type.
- **Current implementation**: `(unsafe expr)` is an identity wrapper emitted
  as the inner expression. The compiler does not enforce an unsafe boundary:
  `extern` calls, `library-*` builtins, token builtins, and `unchecked-add`/
  `unchecked-mul` are all accepted outside `unsafe`. The standard library
  conventionally wraps low-level primitive calls in `(unsafe ...)`, but this
  is not currently checked by the compiler.
- Ownership, move, view/edit, and type checks still apply inside `unsafe`; it
  does not disable borrow checking.

## Dynamic library builtins

For Linux shared-library loading/calling, the compiler provides these builtins
(not `extern` declarations):

```
(library-load path)          ; Text -> Int handle
(library-symbol handle name) ; Int, Text -> Int symbol address
(library-call1 address arg)  ; Int, Int -> Int
(library-call address arg...) ; Int, Int... -> Int
```

- `library-load` loads a shared library and returns an integer handle/base.
- `library-symbol` resolves a symbol name to an integer address.
- `library-call1` calls a symbol address with one integer argument; returns an
  integer result.
- `library-call` requires a symbol address and at least one integer argument;
  passes all arguments as integers and returns an integer result.
- These are raw integer-address operations with no type safety beyond integer
  arguments/results; they are available without `unsafe` in the current
  compiler. Dynamic loading/shared-library emission is implemented for Linux;
  Windows DLL/export behavior is unverified.

## Compiler primitives versus standard library

Standard-library modules are written in Crips and declare the small native
primitive set with `extern`; normal Crips code should use those modules rather
than hard-coding primitive names. The language reference does not document
standard-library APIs; see the [standard library index](../stdlib/README.md).
