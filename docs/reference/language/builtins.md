# Compiler builtins

These names are recognized directly by the compiler (`lookup_builtin_name` in
`compiler/crips.c`), not defined in a standard-library module. Operator forms
are covered in [Operators](operators.md). Standard-library functions live in
`lib/` and are documented separately.

## Text and conversion builtins

| Form | Types / result | Notes |
| --- | --- | --- |
| `(int->text n)` | `Int -> Text` | decimal signed integer text |
| `(float->text f)` | `Float -> Text` | fixed-point decimal formatting (up to 6 fractional digits, trailing zeros trimmed) |
| `(parse-int s)` | `Text -> (Outcome Int Problem)` | parses optional `-` and decimal digits; invalid input returns `Err` with a `Problem` |
| `(parse-float s)` | `Text -> (Outcome Float Problem)` | parses a float; failure returns `Err Problem` |
| `(char-code c)` | `Char -> Int` | character code value |
| `(text-from-char c)` | `Char -> Text` | UTF-8 encoding of the character |
| `(text-concat s ...)` | `Text ... -> Text` | variadic concatenation; zero arguments returns `""` |
| `(text-len s)` | `Text -> Int` | byte length |
| `(len value)` | `Text -> Int` or `(List T) -> Int` | byte length for Text, element count for List |
| `(text-slice s start end)` | `Text, Int, Int -> Text` | byte slice `[start, end)`; bounds checked only in hardened mode |
| `(text-starts-with s prefix)` | `Text, Text -> Bool` | prefix test |
| `(text-ends-with s suffix)` | `Text, Text -> Bool` | suffix test |
| `(text-contains s needle)` | `Text, Text -> Bool` | substring test |
| `(text-split s sep)` | `Text, Text -> (List Text)` | split by separator |
| `(text-trim s)` | `Text -> Text` | trim surrounding whitespace |
| `(text-from-bytes bytes)` | `(List Int) -> Text` | treat integer byte values as text bytes |
| `(text-to-bytes s)` | `Text -> (List Int)` | text bytes as integer values |

## Lists and ranges

| Form | Types / result | Notes |
| --- | --- | --- |
| `(list x ...)` | element type inferred -> `(List T)` | list literal; zero arguments makes an empty list with inferred element type |
| `(at list-or-text i)` | `List T -> T`, `Text -> Char` | index access; list bounds check only hardened; text index byte-based |
| `(push! xs value)` | `(List T), T -> ()` | append; view/edit of list is dereferenced by the checker |
| `(pop! xs)` | `(List T) -> T` | remove and return last element; on an empty list returns 0, no trap or Option |
| `(clear! xs)` | `(List T) -> Bool` | clears length, returns true |
| `(clone xs)` | `(List T) -> (List T)` | shallow list copy (element handles copied) |
| `(set-at! xs i value)` | `(List T), Int, T -> ()` | replace element; bounds checked only hardened |
| `(range start end)` | `Int, Int -> (List Int)` | list `[start, end)` (empty if `start >= end`) |
| `(empty? value)` | `Text`/`List -> Bool` | length is zero |

`List` mutation builtins accept view/edit expressions after dereferencing; see
the checker-limits note in [Ownership](ownership.md#known-checker-limits).

## Formatting, printing, assertions

| Form | Types / result | Notes |
| --- | --- | --- |
| `(format "literal" args...)` | format string must be a literal `Text`; returns `Text` | `~a` consumes one argument converted to text; `~~` emits `~`; placeholder/argument counts must match exactly |
| `(println value)` | any value -> `()` | converts one value to text and prints it with a newline to stdout |
| `(assert cond)` | `Bool -> ()` | false prints "assertion failed" to stderr and exits 1 |
| `(panic value)` | any -> `Never` | converts value to text, prints "panic: ..." to stderr, exits 1 |

Value-to-text conversion used by `format`/`println`/`panic`/`problem`
arguments: `Text` directly; `Int`/`U64` decimal; `Float` decimal; `Bool`
`true`/`false`; `Char` UTF-8; `()` as `()`; records as
`(Blueprint fields...)`; choices as `(Variant fields...)`; lists as
`[a, b]`. Views/edits print through their borrowed value. Other values
(closures/tasks/etc.) use a placeholder representation.

## Errors and Outcome support

| Form | Types / result | Notes |
| --- | --- | --- |
| `(problem message args...)` | message `Text` (converted), extra args converted -> `Problem` | code `"problem"`, message, context list |
| `(with-context p text)` | `Problem, Text -> Problem` | appends to context and returns the problem |
| `(? outcome)` | `(Outcome T E) -> T` | early-returns `Err` from an Outcome-returning function; see [Errors](errors.md) |

## Tasks and cancellation

| Form | Types / result | Notes |
| --- | --- | --- |
| `(spawn closure)` | `(Cane () -> R) -> (Task R)` | starts a native task; see [Tasks](concurrency.md) |
| `(await task)` | `(Task T) -> T` | blocks for result; reusable |
| `(__token-new)` | `() -> CancellationToken` | new zeroed cancellation token |
| `(__token-cancel! token)` | token -> `Bool` | atomic transition to cancelled; true if newly cancelled |
| `(__token-cancelled? token)` | token -> `Bool` | read flag |

## OS and runtime builtins

These builtins are available directly and are also wrapped by standard-library
modules; they are listed here as compiler intrinsics. Server/host behavior on
Windows is unverified.

| Form | Types / result | Notes |
| --- | --- | --- |
| `(args)` | `() -> (List Text)` | process argument texts |
| `(system command)` | `Text -> Int` | execute command via host shell; status result |
| `(list-dir path)` | `Text -> (List Text)` | directory entries |
| `(env-get name)` | `Text -> Text` | environment value lookup |
| `(monotonic-ms)` | `() -> Int` | monotonic milliseconds |
| `(monotonic-us)` | `() -> Int` | monotonic microseconds |
| `(unix-ms)` | `() -> Int` | Unix epoch milliseconds |
| `(sleep-ms ms)` | `Int -> ()` | sleep milliseconds |
| `(read-text! path)` | `Text -> Text` | read whole file; panics on failure with the error message |
| `(write-text! path content)` | `Text, Text -> Bool` | write file contents; boolean success |
| `(read-file path)` | `Text -> (Outcome Text Problem)` | read file with recoverable error |
| `(write-file path content)` | `Text, Text -> (Outcome () Problem)` | write file with recoverable error |
| `(library-load path)` | `Text -> Int` | load shared library handle |
| `(library-symbol handle name)` | `Int, Text -> Int` | resolve symbol address |
| `(library-call1 address arg)` | `Int, Int -> Int` | call address with one integer argument |
| `(library-call address args...)` | `Int, Int... -> Int` | call address with integer arguments |

## Builtin value checking notes

- Most builtins accept `view`/`edit` arguments by dereferencing their inner
  value where the operation is read-only; results are based on the inner type.
- `set-at!`, `push!`, `pop!`, and `clear!` are typed for `List` values and
  return the listed types; see ownership notes about view mutation.
- Builtin arity is checked at compile time; wrong operand types or non-Bool
  conditions produce compile errors.
