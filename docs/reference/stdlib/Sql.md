# Sql

Source: [`lib/Sql.crips`](../../../lib/Sql.crips) · [Reference index](../README.md)

Small SQL text builders. They quote identifiers and string literals and assemble simple statements; they do not parse SQL, manage connections, or escape backslash sequences for any particular SQL dialect.

## Exports

`quote-ident`, `quote-literal`, `is-safe-ident`, `select-query`, `insert-query`, `where-eq`, `and-where`, `build-select`

## `quote-ident`

```crips
(cane quote-ident ((name (view Text))) -> Text)
```

Wraps `name` in double quotes and doubles embedded double quotes, producing a quoted SQL identifier. It does not reject empty names, dots, or other characters.

## `quote-literal`

```crips
(cane quote-literal ((value (view Text))) -> Text)
```

Wraps `value` in single quotes and doubles embedded single quotes, producing a SQL string literal. Other characters are copied unchanged.

## `is-safe-ident`

```crips
(cane is-safe-ident ((name (view Text))) -> Bool)
```

Returns `true` when `name` is a non-empty ASCII identifier: the first character is a letter or `_`, and remaining characters are letters, digits, or `_`. It does not accept dashes or non-ASCII letters.

## `select-query`

```crips
(cane select-query ((columns (view (List Text))) (table (view Text))) -> Text)
```

Builds `SELECT <columns> FROM "<table>"`. An empty `columns` list produces `SELECT *`. Column names and `table` are passed through `quote-ident`; no trailing semicolon is added.

## `insert-query`

```crips
(cane insert-query ((table (view Text)) (columns (view (List Text))) (values (view (List Text)))) -> (Outcome Text Problem))
```

Builds `INSERT INTO "<table>" (<columns>) VALUES ('<values>')` with identifiers and values quoted. Returns `Err` when `columns` is empty or when `columns` and `values` have different lengths. All values are treated as text literals; `NULL` or numeric literals are not special-cased.

## `where-eq`

```crips
(cane where-eq ((column (view Text)) (value (view Text))) -> Text)
```

Builds a single equality clause `"<column>" = '<value>'` using `quote-ident` and `quote-literal`.

## `and-where`

```crips
(cane and-where ((clauses (view (List Text)))) -> Text)
```

Joins already formatted condition clauses with ` AND `. Clauses are not parenthesized or validated.

## `build-select`

```crips
(cane build-select ((columns (view (List Text))) (table (view Text)) (conditions (view (List Text)))) -> Text)
```

Builds a select query with `select-query` and appends ` WHERE ` plus `and-where` when `conditions` contains at least one clause. With no conditions, returns the plain select query.
