# Net

Source: [`lib/Net.crips`](../../../lib/Net.crips) · [Reference index](../README.md)

Text-only URL, query-string, and HTTP header helpers, plus an HTTP/1.1 request builder. Nothing here performs network I/O, mutates its inputs, or uses module-level state; inputs are borrowed views and results are newly allocated. Parsing is permissive: malformed input is skipped, left undecoded, or represented by default fields rather than causing failure. Only `url-decode` returns an `Outcome` error. Percent coding is byte-oriented and ASCII-only for decoding; non-ASCII behavior is described under `url-encode` and `url-decode`.

## Exports

`UrlParts`, `QueryParam`, `Header`, `url-encode`, `url-decode`, `parse-url`, `parse-query`, `build-query`, `get-query`, `parse-headers`, `build-headers`, `header-value`, `build-http-request`

## `UrlParts`

```crips
(blueprint UrlParts (scheme Text) (host Text) (port Int) (path Text) (query Text) (fragment Text))
```

Blueprint holding parsed URL components in `scheme`, `host`, `port`, `path`, `query`, and `fragment`. All text fields exclude their delimiters and are not percent-decoded; absent fields are `""`. `port` is `0` when no port is present or parsing fails. `parse-url` produces this value, but it can also be constructed directly.

## `QueryParam`

```crips
(blueprint QueryParam (key Text) (value Text))
```

Blueprint for one query parameter with `key` and `value` text fields. `parse-query` returns decoded keys and values and uses `""` for a missing value; `build-query` percent-encodes the fields it receives.

## `Header`

```crips
(blueprint Header (name Text) (value Text))
```

Blueprint for one HTTP-style header with `name` and `value` text fields. `parse-headers` trims names and values; `build-headers` emits them verbatim; `header-value` matches names ASCII case-insensitively. This is a distinct type from `Http.Header`.

## `url-encode`

```crips
(cane url-encode ((s (view Text))) -> Text)
```

Percent-encodes `s` by leaving ASCII letters, digits, and `-`, `.`, `_`, `~` unchanged, and encoding every other byte as two uppercase hex digits prefixed by `%` (so a space becomes `%20`). Never fails. For ASCII input this matches the RFC 3986 unreserved set. Non-ASCII input is not UTF-8-aware: each input byte `>= 0x80` is processed as if it were a code point, producing two UTF-8 `%XX` escapes, and `url-decode` will reject those escapes.

## `url-decode`

```crips
(cane url-decode ((s (view Text))) -> (Outcome Text Problem))
```

Decodes percent escapes in `s`, returning `Ok decoded` or `Err` on the first malformed sequence. `%XX` requires two hex digits (either case) and the decoded byte must be below `128`; decoded ASCII is appended and other input bytes are copied unchanged. `+` is left as literal `+` (query decoding is the place where `+` becomes space). Errors are `Problem` messages `"incomplete percent escape"` (fewer than two characters after `%`), `"invalid percent escape"` (non-hex digits), and `"non-ascii percent escape"` (byte `>= 128`). No partial result is returned on error.

## `parse-url`

```crips
(cane parse-url ((url (view Text))) -> UrlParts)
```

Splits `url` into a `UrlParts` without validation or percent-decoding and never fails. If `://` is present, `scheme` is the text before the first occurrence and parsing continues after it; otherwise `scheme` is `""`. A first `#` splits off `fragment` (after `#`), then a first `?` splits off `query` (after `?`). A first `/` in what remains starts `path`, with `authority` before it; if there is no `/`, `path` is `""`. Within the authority, the first `:` separates `host` from the port text, which is parsed with `parse-int`; absent or unparseable port text yields `port` `0` (signed integers and out-of-range values are not validated). There is no scheme/host normalization, no query/fragment decoding, no userinfo handling, and no IPv6 bracket support: `[::1]:80` is mis-split at the first colon.

## `parse-query`

```crips
(cane parse-query ((query (view Text))) -> (List QueryParam))
```

Parses `query` into an ordered `List QueryParam` and never fails. A single leading `?` is stripped if present; empty input yields an empty list. The remainder is split on `&`, empty components are skipped, and each component is split at its first `=` (a component without `=` has value `""`). Keys and values are decoded as form data: `+` becomes a space and valid ASCII `%XX` escapes are decoded; if a key or value contains a malformed percent escape, that component is kept verbatim as raw text instead of producing an error. Order, duplicate keys, empty keys, and empty values are preserved.

## `build-query`

```crips
(cane build-query ((params (view (List QueryParam)))) -> Text)
```

Encodes each `QueryParam` with `url-encode` and formats it as `key=value`; entries are joined with `&` in list order. There is no leading `?`, an empty list yields `""`, and `=` is always emitted even for an empty value. It does not mutate the list and never fails. The encoding rules and non-ASCII caveats of `url-encode` apply.

## `get-query`

```crips
(cane get-query ((query (view Text)) (key (view Text))) -> (Maybe Text))
```

Parses `query` with `parse-query` and returns `Some value` for the first parameter whose decoded key equals `key` exactly (case-sensitive), or `None` if absent. A leading `?` is accepted, duplicate keys return the first match, an empty value yields `Some ""`, and the lookup key is neither trimmed nor decoded. Malformed percent escapes in a parameter can leave raw text that will not match a decoded key. Linear scan; never fails.

## `parse-headers`

```crips
(cane parse-headers ((raw (view Text))) -> (List Header))
```

Parses header-block text into an ordered `List Header` and never fails. `raw` is split on `\n`; each line has one trailing `\r` removed and is then trimmed of bytes `<= 0x20` at both ends. Empty lines, lines starting with `HTTP/`, and lines containing ` HTTP/` are ignored. Other lines are split at the first `:`; name and value are trimmed, and lines without a colon or with an empty name are ignored. Names preserve case, duplicates and order are preserved, and there is no validation, continuation-line unfolding, or stop at a blank line: colon-containing lines after the blank line (such as body text) can also be parsed as headers.

## `build-headers`

```crips
(cane build-headers ((headers (view (List Header)))) -> Text)
```

Formats each `Header` as `name: value\r\n` in list order and returns the concatenation. An empty list yields `""`. It adds no terminating blank line and performs no trimming, validation, escaping, or newline filtering, so embedded newlines in a field are emitted inside the output.

## `header-value`

```crips
(cane header-value ((headers (view (List Header))) (name (view Text))) -> (Maybe Text))
```

Searches `headers` in order for the first whose `name` equals `name` under ASCII-only case folding (letters `A`–`Z` lowercased; non-ASCII bytes compared literally). Returns `Some value` with the stored value unchanged, or `None`. It does not trim names or values and does not combine duplicate headers.

## `build-http-request`

```crips
(cane build-http-request ((method (view Text)) (path (view Text)) (headers (view (List Header))) (body (view Text))) -> Text)
```

Builds an HTTP/1.1 request by wrapping `method`, `path`, the headers as `name: value` lines, and `body` in an `Http.Request` and delegating to `Http.build`. The resulting text is exactly `<method> <path> HTTP/1.1\r\nHost: localhost\r\n`, followed by one `name: value\r\n` line per supplied header, then `\r\n` and the body verbatim. It always inserts `Host: localhost` even if the supplied headers already contain a Host header, and never adds `Content-Length` or other headers. Fields are copied/used as given with no validation or escaping; never fails.
