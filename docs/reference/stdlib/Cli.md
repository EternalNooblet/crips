# Cli

Source: [`lib/Cli.crips`](../../../lib/Cli.crips) · [Reference index](../README.md)

Small command-line argument parser producing a command, options, flags, and positionals.

## Exports

`Option`, `Parsed`, `parse`, `option-value`, `has-option?`, `flag?`, `positional-count`, `positional`

## `Option`

```crips
(blueprint Option (name Text) (value Text))
```

Parsed option with its `name` and `value`, created from an argument of the form `--name=value`.

## `Parsed`

```crips
(blueprint Parsed (command Text) (options (List Option)) (flags (List Text)) (positionals (List Text)))
```

Result of `parse`: the first positional `command`, `options` from `--name=value`, boolean-style `flags`, and remaining `positionals`.

## `parse`

```crips
(cane parse ((argv (view (List Text)))) -> Parsed)
```

Parses an argument vector using Crips `(args)` conventions: index `0` is skipped as the program name and parsing starts at index `1`.

- Arguments beginning with `--` and containing `=` become an `Option`; text before the first `=` is the name and text after it is the value (the value may be empty).
- Other arguments beginning with `--` become flags with both leading dashes removed.
- Arguments beginning with a single `-` and longer than one character become flags with the leading dash removed. Combined short options are not split.
- The first argument that is not an option or flag becomes `command`; later positionals are collected in order.
- A bare `-` is treated as a positional.

The parser does not validate names, reject duplicates, or treat `--` as an end-of-options marker.

## `option-value`

```crips
(cane option-value ((p (view Parsed)) (name (view Text))) -> (Maybe Text))
```

Returns the value of the first option named `name` as `Some value`, or `None` if no `--name=value` option was parsed. Repeated options keep the first value visible through this lookup.

## `has-option?`

```crips
(cane has-option? ((p (view Parsed)) (name (view Text))) -> Bool)
```

Returns `true` if an option with `name` was parsed. A `--name` argument without `=` is a flag, so it returns `false` here; use `flag?` for that case.

## `flag?`

```crips
(cane flag? ((p (view Parsed)) (name (view Text))) -> Bool)
```

Returns `true` if a flag with the exact stored `name` was parsed. For `--verbose` the stored name is `verbose`; for `-v` it is `v`.

## `positional-count`

```crips
(cane positional-count ((p (view Parsed))) -> Int)
```

Returns the number of positionals after `command`.

## `positional`

```crips
(cane positional ((p (view Parsed)) (idx Int)) -> Text)
```

Returns the positional at zero-based index `idx`, or the empty string when `idx` is negative or past the end. The `command` is stored separately and is not part of the positional list.
