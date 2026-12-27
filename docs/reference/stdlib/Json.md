# Json

Source: [`lib/Json.crips`](../../../lib/Json.crips) · [Reference index](../README.md)

Minimal JSON string escaping helpers.

## Exports

`escape`, `unescape`

## `escape`

```crips
(cane escape ((s Text)) -> Text)
```

Escapes a string for use inside JSON double quotes. Escapes `"`, `\`, newline, tab, and carriage return; other characters are copied unchanged, so other control characters are not converted to `\u` escapes.

## `unescape`

```crips
(cane unescape ((s Text)) -> Text)
```

Reverses backslash escapes in a JSON string body. `\n`, `\t`, and `\r` become their control characters, and any other escaped character is emitted literally (for example `\"` becomes `"`). A trailing lone backslash is preserved. Unicode `\uXXXX` escapes are not decoded.
