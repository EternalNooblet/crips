# crips self-hosted compiler

`selfhost/compiler.crips` is the crips compiler written in crips. It compiles the core imperative crips subset to C11 and invokes clang. `selfhost/crips_rt.c` is its runtime include (string/bytes/runtime primitives shared with the seed backend).

## Bootstrap fixed point

```sh
bash selfhost/build.sh
```

This runs:

1. Rust seed (`compiler/target/release/crips`) compiles `selfhost/compiler.crips` → `build/cripsc1`.
2. `build/cripsc1 selfhost/compiler.crips build/cripsc2`
3. `build/cripsc2 selfhost/compiler.crips build/cripsc3`
4. Verifies `build/cripsc2.c` and `build/cripsc3.c` are byte-identical (stage2 = stage3 fixed point).
5. Benchmarks `build/cripsc2` compiling its own source (~0.74 s).

Latest output:

```text
stage0: seed -> build/cripsc1
stage1: cripsc1 -> build/cripsc2
stage2: cripsc2 -> build/cripsc3
checking fixed point: build/cripsc2.c == build/cripsc3.c
benchmark: cripsc2 selfhost/compiler.crips -> build/bench
benchmark: 740 ms (output: build/bench)
FIXED POINT OK: build/cripsc2.c and build/cripsc3.c are byte-identical
```

## Supported subset (stage1/2/3)

- Bare top-level `(cane name ((p T) ...) -> Ret body...)`.
- Types: `Int`, `Bool`, `Char`, `Text`, `Unit`, `(List Text)`, `(List Int)` etc. parsed as nested list names; parameter wrappers `(view T)`, `(edit (List Text))`, `(take T)` parsed (edit lists pass by pointer).
- Typed `(let name Type value)`, `(var name Type value)`, `put!`.
- Statements/expressions: `if` ternary, `while`, `do` blocks/statement expressions, `return`, `list` literals (non-empty or typed empty), recursion, top-level cane calls.
- Builtins: `args`, arithmetic/comparisons/boolean ops, `len`, `at`, `push!`, `pop!`, `set-at!`, `char-code`, `int->text`, `text-concat`, `text-concat-many`, `text-slice`, `text-starts-with`, `text-trim`, `text-from-char`, `println`, `eprintln`, `panic`, `read-text!`, `write-text!`, `system`, `list` typed construction.
- CLI: `cripsc <input.crips> <output-binary>` emits `<output>.c` and runs `clang -std=gnu11 -O2 -w -I selfhost -o <output> <output>.c -lm -pthread`.

## Not yet in the self-hosted compiler

Sets/exports/imports, blueprints/choices/pattern matching, contracts/impls/generics, macros, closures, tasks, FFI, `for`/`loop`, floats/bytes/records, list types beyond compiler-needed shapes, and full type/borrow checking of target programs. Those remain in the Rust seed compiler; the self-hosted compiler is the bootstrap proof and the base for migrating the full front end.

The earlier in-language reader prototype remains at `lib/Reader.crips` with tests in `tests/conformance/ReaderTests.crips`.
