# crips-doc

`crips-doc` validates the standard-library reference pages under `docs/reference/stdlib/` against the module sources in `lib/`.

## Usage

Run from the repository root:

```text
crips-doc --check <module.crips...>
```

For example:

```text
./build/crips-doc --check lib/*.crips
make docs-check
```

`--check` validates every page in memory and reports the first problem it finds. It never writes files. On success it prints the number of validated module pages.

## Inputs

For a module whose source file declares `(set Module ...)`:

- Module source: `lib/<Module>.crips`, passed on the command line.
- Reference page: `docs/reference/stdlib/<Module>.md`.
- Module index: `docs/reference/stdlib/README.md`.

The reference page is the only standard-library documentation file. There is no separate prose source and no generated copy. Edit both descriptions and declaration blocks directly in the page.

## Page contract

- The page starts with `# <Module>` and has a non-empty overview before the first level-2 heading.
- `## Exports` is the first level-2 section and its body is the comma-separated, backticked list of public exports in source order.
- Exactly one level-2 section follows for each public export, in the same order, headed `` ## `name` `` with the exact export name. Extra, missing, duplicate, or reordered sections are errors.
- A locally declared export section starts with a fenced `crips` block whose text is exactly the declaration extracted from `lib/<Module>.crips`, followed by non-empty description text.
- A re-export imported with `(use Module (name ...))` starts with a `Re-exported from` note linking to `Module.md`, then the originating declaration block and description text.
- An export whose declaration cannot be resolved locally or through an import starts with a `No declaration found` warning block and description text instead of a declaration block.
- Headings inside fenced code blocks are ignored by the page scanner.

When a declaration block is stale, the validator prints the expected block prefix. Update the page block manually to match the module source; `crips-doc` does not generate or rewrite pages.

## Index and files

- `docs/reference/stdlib/README.md` must link every module by its `<Module>.md` filename.
- Every `.md` file in `docs/reference/stdlib/` must be either `README.md` or `<Module>.md` for a module passed for validation.

## Other behavior

- Unknown options and invalid arguments terminate with an error.
- The tool uses fixed repository-relative paths, so run it from the repository root.
- `make docs-check` runs the validator and fails if the retired `docs/stdlib.md` file or a duplicate `docs/reference/src` directory exists.
- `make test` depends on `docs-check`.

Source: `tools/doc.crips`.
