# Reader

Source: [`lib/Reader.crips`](../../../lib/Reader.crips) · [Reference index](../README.md)

A small S-expression reader for token lists and `Sexp` trees. It is independent of the compiler parser and keeps quoted strings as raw text tokens.

## Exports

`tokenize`, `parse-all`, `render`, `Sexp`

## `tokenize`

```crips
(cane tokenize ((src (view Text))) -> (List Text))
```

Splits source into parentheses, quoted string tokens (including the surrounding quotes), and unquoted atoms. Whitespace separates atoms, and `;` starts a line comment that runs to the next newline. Backslash escapes inside strings are honored while scanning; an unterminated string token runs to the end of input. It does not validate escape sequences or report lexical errors.

## `parse-all`

```crips
(cane parse-all ((src (view Text))) -> (List Sexp))
```

Tokenizes `src`, then parses every top-level form into a list of `Sexp` values. Stray top-level `)` tokens are skipped. Parsing is lenient: an unclosed `(` group consumes tokens up to the end of input instead of failing.

## `render`

```crips
(cane render ((s (view Sexp))) -> Text)
```

Converts an `Sexp` back to text. Atoms and text literals are emitted verbatim, and groups are emitted as `(` followed by their children separated by single spaces and `)`. Because text literals retain their original token text, rendering is not a normalized pretty-printer.

## `Sexp`

```crips
(blueprint Sexp (case Atom (value Text)) (case TextLit (value Text)) (case Group (items (List Sexp))))
```

S-expression value: an unquoted atom, a string literal token including its quotes, or a parenthesized group of nested `Sexp` values.
