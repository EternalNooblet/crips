# Crips API reference

This is the lookup reference for Crips 0.1.0. It covers the language, the public standard library, and the command-line tools.

## Sections

- [Language reference](language/README.md): syntax, declarations, types, ownership, control flow, and runtime behavior.
- [Standard library](stdlib/README.md): public API for every module in `lib/`.
- [CLI and tools](cli/README.md): the `crips` compiler and bundled tools.

## How to read the entries

- Standard-library declarations and export lists are kept in sync with `lib/*.crips`; descriptions are edited directly in `docs/reference/stdlib/<Module>.md`.
- A `view` parameter borrows a value without consuming it. An `edit` parameter permits mutation in place. A `take` parameter consumes the value.
- Functions that can fail recoverably return an `Outcome` (usually with `Problem` as the error type). Functions that abort on invalid use panic instead.
- Limits, protocol constraints, ownership requirements, and platform caveats are stated per entry when they apply.
- If a module's export list contains a name with no matching declaration, its page marks it as not callable instead of inventing a signature.

## Platform status

Linux x86-64 is the tested platform. Windows 64-bit support exists but remains unverified; entries that describe OS behavior should be treated as unverified on Windows.

## Scope

This reference covers public `lib/` exports, language constructs, and shipped CLI tools. It does not cover compiler internals, embedding or shared-library ABI details, archive formats, or the website.

## Source and checks

All reference Markdown lives under `docs/reference/`.

- Edit standard-library pages directly in `docs/reference/stdlib/<Module>.md`.
- Run `make docs-check` (also part of `make test`) to verify export coverage and declarations against `lib/*.crips`.

The validator is `tools/doc.crips`.
