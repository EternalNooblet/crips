# crips-fmt

A line-based whitespace and indentation formatter for Crips source files.

## Synopsis

```text
crips-fmt [--check] <files...>
```

## Behavior

- Formats each file by trimming leading and trailing spaces, tabs, and carriage returns on each line and re-indenting according to parenthesis depth.
- Preserves blank lines and the presence or absence of a final newline.
- Does not parse or validate the program, reorder forms, wrap long lines, or rewrite tokens. Strings, comments (`;`), and character literals are skipped when measuring depth.
- Without `--check`, rewrites changed files in place and prints `formatted <path>`, or `unchanged <path>` when no change is needed.
- With `--check`, never writes files and prints `would reformat <path>` for files that differ.
- `-h` or `--help` prints usage but is not a standalone exit; with no files the tool prints usage and exits with an error.
- Unknown options are treated as file paths.
- Any read, write, formatting, or check failure causes a nonzero exit (`formatting check failed`).

## Examples

```text
./build/crips-fmt tools/doc.crips
./build/crips-fmt --check lib/*.crips examples/*.crips
```

Source: `tools/fmt.crips`.
