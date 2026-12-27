# Env

Source: [`lib/Env.crips`](../../../lib/Env.crips) · [Reference index](../README.md)

Read-only helpers over the process environment. Names are borrowed views and returned values are copied `Text`. There is no setter or snapshot API: each call reads the current process environment. On Unix lookup compares names byte-for-byte (case-sensitive); Windows uses the platform environment API and is unverified. Because all helpers detect missing variables by checking for an empty result, a variable that exists with an empty value is treated the same as an unset variable.

## Exports

`get`, `get-or`, `has?`, `lookup`

## `get`

```crips
(cane get ((name (view Text))) -> (Maybe Text))
```

Returns `Some value` when `name` is set to a non-empty value, otherwise `None`. A variable present with an empty value also yields `None`. Never fails or mutates anything.

## `get-or`

```crips
(cane get-or ((name (view Text)) (fallback (view Text))) -> Text)
```

Returns the variable's value when set and non-empty; otherwise returns a copy of `fallback`. A variable present with an empty value also produces the fallback. Never fails.

## `has?`

```crips
(cane has? ((name (view Text))) -> Bool)
```

Returns `true` only when `name` exists with a non-empty value; returns `false` for unset and empty-valued variables. Never fails.

## `lookup`

```crips
(cane lookup ((name (view Text))) -> Text)
```

Returns the raw environment value as `Text`, or `""` when the variable is unset or empty. Unlike `get`, it does not distinguish missing from empty. Never fails.
