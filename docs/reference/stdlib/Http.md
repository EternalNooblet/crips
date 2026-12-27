# Http

Source: [`lib/Http.crips`](../../../lib/Http.crips) · [Reference index](../README.md)

HTTP/1.1 request construction and response parsing helpers. These functions build request text or parse raw response text into a `Response`; they perform no networking, TLS, redirect following, or strict protocol validation. Parsing is lenient: malformed responses yield status `0`, empty text, or partial fields rather than panicking, and only `decode-chunked` reports errors through `Outcome`. Header-name matching is ASCII case-insensitive. All functions are synchronous and do not mutate their inputs.

## Exports

`Request`, `Header`, `Response`, `request`, `build`, `status-code`, `reason`, `body`, `parse-response`, `header`, `header?`, `decode-chunked`, `chunked?`, `redirect?`, `location`, `keep-alive?`, `header-value`

## `Request`

```crips
(blueprint Request (method Text) (path Text) (headers (List Text)) (body Text))
```

Record describing an HTTP request. `method` and `path` are the request-line tokens, `headers` is a list of raw header-line texts (each without CRLF; `build` appends CRLF after each), and `body` is the body text. No field is validated.

## `Header`

```crips
(blueprint Header (name Text) (value Text))
```

Record with `name` and `value` `Text` fields representing one HTTP header. Header lines produced by `parse-response` already have surrounding whitespace trimmed from both name and value.

## `Response`

```crips
(blueprint Response (status Int) (reason Text) (headers (List Header)) (body Text) (chunked Bool) (keep-alive Bool))
```

Record produced by `parse-response`. Fields: `status` is the parsed numeric status code (`0` if the status line is missing or the code is not a valid integer); `reason` is the full reason phrase text (`""` if absent); `headers` is the parsed list of `Header` records in order; `body` is the decoded body text; `chunked` records whether `Transfer-Encoding` contained `chunked`; and `keep-alive` is the computed persistence decision. It does not retain the HTTP version or raw status line.

## `request`

```crips
(cane request ((method (take Text)) (path (take Text))) -> Request)
```

Consumes `method` and `path` and returns a new `Request` with those values, an empty `headers` list, and an empty `body`. It performs no validation or normalization.

## `build`

```crips
(cane build ((req (view Request))) -> Text)
```

Builds HTTP/1.1 request text from `req`: the request line `METHOD PATH HTTP/1.1`, always followed by `Host: localhost` and CRLF, then each string in `headers` followed by CRLF verbatim, then a blank CRLF and the body text. It does not compute `Content-Length`, add other headers, validate or sanitize header lines, or inspect the body; the request is only viewed.

## `status-code`

```crips
(cane status-code ((response (view Text))) -> Int)
```

Parses the status code from the first CRLF-delimited line of raw response text. It splits that line on single spaces and parses the second token as an integer; it returns the number when parsing succeeds, or `0` when fewer than two tokens exist or the token is not a valid integer. It does not parse headers or body.

## `reason`

```crips
(cane reason ((response (view Text))) -> Text)
```

Returns only the third single-space-separated token of the first CRLF-delimited status line—the first word of the reason phrase—or `""` when fewer than three tokens exist. For example a line with `Not Found` yields only `Not`. This is narrower than `parse-response`, whose `reason` field joins all tokens after the status code with single spaces.

## `body`

```crips
(cane body ((response (view Text))) -> Text)
```

Parses raw response text with `parse-response` and returns the resulting decoded `body` field. Consequently chunked responses are dechunked when valid, `Content-Length` truncates only when it is a valid non-negative length within the available bytes, and malformed chunked data leaves the raw body text unchanged.

## `parse-response`

```crips
(cane parse-response ((raw (view Text))) -> Response)
```

Parses raw HTTP response text into a `Response` without failing. It looks for the first `\r\n\r\n`: text before it is the head and text after it is the raw body; if no separator exists, the whole input is treated as head and the raw body is empty. The first head line is split on single spaces to obtain the status code from the second token (default `0`) and the reason phrase by joining all tokens from the third onward with single spaces. Remaining lines are parsed as headers by skipping empty lines, finding the first colon with a non-zero position, and trimming surrounding whitespace from name and value; malformed lines are ignored and duplicate headers are kept in order. If the case-insensitive `Transfer-Encoding` header contains `chunked`, `chunked` is set and `decode-chunked` is attempted; on failure the raw body is retained. Otherwise, if a case-insensitive `Content-Length` header exists and parses to a non-negative integer no greater than the raw body length, the body is truncated to that many characters; invalid or out-of-range values are ignored. `keep-alive` defaults to `true`; a status line starting exactly with `HTTP/1.0` makes it `true` only when the `Connection` header case-insensitively contains `keep-alive`, while any other status line makes it `false` when `Connection` case-insensitively contains `close`.

## `header`

```crips
(cane header ((resp (view Response)) (name (view Text))) -> (Maybe Text))
```

Searches `resp.headers` in order for the first header whose name equals `name` case-insensitively and returns `Some` with its value. Returns `None` when no matching header exists or when the matching header's value is empty, so an explicitly empty header is indistinguishable from an absent one.

## `header?`

```crips
(cane header? ((resp (view Response)) (name (view Text))) -> Bool)
```

Returns `true` when `header` finds a matching non-empty-value header for `name` in `resp`, and `false` otherwise (including when the header is absent or has an empty value). Only views `resp`.

## `decode-chunked`

```crips
(cane decode-chunked ((raw (view Text))) -> (Outcome Text Problem))
```

Decodes an HTTP/1.1 chunked body from `raw`. Repeatedly reads a CRLF-terminated chunk-size line starting at the current position: it strips a chunk extension after a semicolon only when the semicolon is after the first character, trims whitespace, and parses hexadecimal digits (upper- or lowercase) with an empty line parsing as size `0`. A size of `0` terminates successfully with `Ok` containing all concatenated chunk data, without consuming or validating trailing headers or the final CRLF. A positive size requires enough bytes for the chunk data plus two bytes, appends the data text, and skips those two trailing bytes without checking that they are CRLF. Returns `Err` with a `Problem` whose message is `"truncated chunk header"`, `"invalid chunk size"`, or `"truncated chunk data"` for the corresponding malformed input. Only views `raw`.

## `chunked?`

```crips
(cane chunked? ((resp (view Response))) -> Bool)
```

Returns the `chunked` flag recorded on `resp`, indicating that `parse-response` found `chunked` in `Transfer-Encoding`. It does not inspect the body or headers again.

## `redirect?`

```crips
(cane redirect? ((resp (view Response))) -> Bool)
```

Returns `true` only when `resp.status` is one of `301`, `302`, `303`, `307`, or `308` and `header?` finds a non-empty `Location` header. Redirects without a usable `Location` value return `false`.

## `location`

```crips
(cane location ((resp (view Response))) -> Text)
```

Returns the value of the first `Location` header matched case-insensitively in `resp.headers`, or `""` when absent. It does not check the status code and does not trim manually constructed header values.

## `keep-alive?`

```crips
(cane keep-alive? ((resp (view Response))) -> Bool)
```

Returns the `keep-alive` flag computed by `parse-response` and stored on `resp`. It does not re-read the headers.

## `header-value`

```crips
(cane header-value ((headers (view (List Header))) (name (view Text))) -> Text)
```

Scans a `List Header` in order and returns the value of the first header whose name equals `name` under ASCII case-insensitive comparison (only `A`–`Z` are folded). Returns `""` when no header matches; an empty value is returned as `""` and cannot be distinguished from absence. It does not trim values or combine duplicate headers.
