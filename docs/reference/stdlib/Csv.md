# Csv

Source: [`lib/Csv.crips`](../../../lib/Csv.crips) · [Reference index](../README.md)

Minimal comma/tabular text splitting helpers. They do not implement quoted CSV fields or escaping; values are split directly on the delimiter.

## Exports

`split-line`, `split-lines`, `join`

## `split-line`

```crips
(cane split-line ((line (view Text))) -> (List Text))
```

Splits one line on every comma and returns the fields. A trailing comma produces a trailing empty field.

## `split-lines`

```crips
(cane split-lines ((src (view Text))) -> (List Text))
```

Splits text on every newline character (`\n`) and returns the resulting lines. It does not strip `\r`, so CRLF input leaves `\r` at the end of each line.

## `join`

```crips
(cane join ((parts (view (List Text))) (sep (view Text))) -> Text)
```

Joins `parts` with `sep` between adjacent elements. Despite living in this module, `sep` is caller-supplied rather than fixed to a comma.
