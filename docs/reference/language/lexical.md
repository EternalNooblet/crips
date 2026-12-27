# Lexical syntax and literals

Crips reads S-expressions. Whitespace separates datums, and a source file must
contain exactly one top-level form (normally `(set Module ...)`); any trailing
form after it is an error.

## Comments

- `;` starts a line comment that runs to the end of the line.
- There are no block comments.
- `#` is not a comment character; it starts a character literal.

```
; line comment
(println "text") ; trailing comment
```

## Lists and symbols

- Lists are `( ... )` and may be empty. `()` is the unit value and unit type.
- A symbol (atom) is a run of characters other than whitespace and the reader
  delimiters `(`, `)`, `;`, `"`, `` ` ``, and `,`.
- Symbols are case-sensitive. Examples: `main`, `list-length`, `put!`,
  `empty?`, `+`, `->`, `H.add`, `where`.
- `true` and `false` are symbols with boolean value. `()` is unit. There are
  no other boolean syntax forms.
- `#` at the start of a datum begins a character literal and cannot start a
  plain symbol.

## Numbers

Numeric atoms are parsed before symbols:

- **Integer literals**: decimal digits or hexadecimal `0x`/`0X` followed by
  hex digits, with an optional leading `+` or `-`.
- An unsigned suffix `u`, `u32`, or `u64` selects type `U64` when the literal
  is non-negative. A negative literal with that suffix is still signed `Int`.
- A signed suffix `i`, `i32`, or `i64`, or no suffix, selects signed `Int`.
- `Int` is signed 64-bit and `U64` is unsigned 64-bit. There is no binary or
  octal literal syntax.
- **Float literals**: a numeric form containing `.` that parses as a
  double-precision number, for example `3.0`, `-0.5`, `1.0e3`. A form without
  `.` (such as `1e3`) is not a float literal. `Float` is 64-bit.
- No implicit numeric conversions are performed between `Int`, `U64`, and
  `Float`; use matching literals/types.

```
42        ; Int
-7        ; Int
0xffff    ; Int
42u64     ; U64
0x9e3779b97f4a7c15u64
3.14      ; Float
```

## Strings (Text)

Double-quoted string literals produce `Text`:

- A string may contain literal newlines.
- Escape sequences: `\n`, `\t`, `\r`, `\\`, `\"`, `\0`, and
  `\u{H...}` where `H...` is one or more hexadecimal digits (encoded as UTF-8).
- Any other escape is a compile-time error.
- `\0` is stored as a byte in the text value.
- There is no string interpolation or single-quoted string syntax.
- `Text` is an immutable byte/UTF-8 buffer; `text-len` and text indexing count
  bytes, not Unicode scalar values.

```
"hello"
"line1\nline2"
"\u{03bb}"
```

## Characters

Character literals start with `#\`:

- If the next character is not alphabetic, it is the character value:
  `#\/`, `#\(`, `#\;`, `#\\`, `#\"`.
- If it is alphabetic, the reader reads letters/digits until a delimiter.
  Recognized names are `space`, `newline`, `tab`, `return`, `eof`, and `nul`.
  A single-letter name such as `#\a` yields that ASCII character.
- An unknown character name is an error.
- `#\u` is the character `u`, not a Unicode escape. Build non-ASCII character
  values through text/character operations rather than a `#\u{...}` form.
- `Char` holds a character/code-point value. `char-code` converts a `Char` to
  `Int`; `text-from-char` encodes a `Char` as UTF-8 `Text`.

## Reader forms for macros

These reader forms exist for macro templates:

- `` `form `` - quasiquote / quote template.
- `,form` - unquote.
- `,@form` - splice unquote (valid as a list element to insert the elements of
  a list argument).
- The reader also accepts a leading `@form` as a splice form.

Quasiquote/unquote/splice are only valid inside macro processing; using one as
an ordinary expression is a compile error ("quasiquote template used outside
macro"). See [Compile-time features](compile-time.md).
