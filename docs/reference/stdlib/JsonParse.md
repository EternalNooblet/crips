# JsonParse

Source: [`lib/JsonParse.crips`](../../../lib/JsonParse.crips) · [Reference index](../README.md)

JSON parser and serializer with an explicit `JsonValue` tree. Parsing validates a single complete JSON document; serialization emits compact JSON.

## Exports

`JsonField`, `JsonValue`, `parse-json`, `stringify`

## `JsonField`

```crips
(blueprint JsonField (key Text) (value JsonValue))
```

One object member pairing a string `key` with a `JsonValue`. Object member order and duplicate keys are preserved as parsed.

## `JsonValue`

```crips
(blueprint JsonValue (case JsonNull) (case JsonBool (value Bool)) (case JsonNumber (value Float)) (case JsonString (value Text)) (case JsonArray (items (List JsonValue))) (case JsonObject (entries (List JsonField))))
```

JSON value choice: `JsonNull`, `JsonBool`, `JsonNumber` (stored as `Float`), `JsonString`, `JsonArray` of values, or `JsonObject` of `JsonField` entries.

## `parse-json`

```crips
(cane parse-json ((src (view Text))) -> (Outcome JsonValue Problem))
```

Parses `src` as exactly one JSON value surrounded only by JSON whitespace. Returns `Err` for malformed syntax, trailing non-whitespace characters, invalid escapes, unescaped control characters in strings, or `\u` escapes with code points at or above 128 (only ASCII `\u00XX` is supported). Numbers follow JSON syntax and become `Float` values; arrays and objects reject trailing commas and missing separators.

## `stringify`

```crips
(cane stringify ((v (view JsonValue))) -> Text)
```

Serializes a `JsonValue` to compact JSON with no extra whitespace. Strings escape quote, backslash, backspace, form feed, newline, carriage return, tab, and other characters below code point 32 as `\u00xx`; non-ASCII text is emitted as-is. Numbers are formatted by `float->text`, so callers should ensure the value is finite if strict JSON is required.
