# Io

Source: [`lib/Io.crips`](../../../lib/Io.crips) · [Reference index](../README.md)

Synchronous whole-file text helpers, line splitting/joining, process arguments, and shell command execution. File operations load or write the whole file in memory, perform no locking or atomic replacement, and do not create parent directories. Recoverable functions report generic `Problem` messages (`"read failed"` or `"write failed"`) with an operation name appended to `context`; they do not expose OS error details.

## Exports

`read-text`, `write-text`, `read-text-panic`, `write-text-panic`, `split-lines`, `join-lines`, `read-lines`, `write-lines`, `arguments`, `run-command`

## `read-text`

```crips
(cane read-text ((path (view Text))) -> (Outcome Text Problem))
```

Reads the entire file at `path` and returns `Ok content` with the bytes unchanged, or `Err` with message `"read failed"` and `"read-text"` appended to the problem's `context`. No newline conversion, BOM handling, streaming, or size limit is applied. Blocks until the file is read; concurrent modification or locking is the caller's responsibility.

## `write-text`

```crips
(cane write-text ((path (view Text)) (content (view Text))) -> (Outcome () Problem))
```

Creates or truncates `path` (write-only, create, truncate; mode `0644` before umask) and writes `content` verbatim without adding a trailing newline. Returns `Ok ()` if the file was opened successfully, or `Err` with message `"write failed"` and `"write-text"` in `context` if it could not be opened. Errors from the write syscall after opening (such as a short write or full disk) are not reported. Not atomic and performs no locking.

## `read-text-panic`

```crips
(cane read-text-panic ((path (view Text))) -> Text)
```

Returns the entire file content, or panics with `"read failed"` (writing to stderr and terminating the process with exit status 1) if the file cannot be read. Unlike `read-text`, it returns `Text` directly and adds no problem context. Uses the same whole-file read behavior as `read-file`.

## `write-text-panic`

```crips
(cane write-text-panic ((path (view Text)) (content (view Text))) -> Bool)
```

Despite the name, this does not panic: it delegates to the `write-text!` primitive and returns `Bool`. Returns `true` after opening/creating and writing the file, and `false` if the file cannot be opened. Like `write-text`, write errors after a successful open are ignored, no trailing newline is added, and no error context is produced.

## `split-lines`

```crips
(cane split-lines ((src (view Text))) -> (List Text))
```

Splits `src` into lines. Empty input returns an empty list. Otherwise splits on each `\n`, removes one trailing `\r` from every segment when present, and omits the final segment only when it is empty (so a trailing newline does not create an extra line). Interior and repeated blank lines are preserved. For example, `"a\nb\n"` yields `["a", "b"]` and `"a\n\n"` yields `["a", ""]`. Line contents are otherwise unchanged.

## `join-lines`

```crips
(cane join-lines ((lines (view (List Text)))) -> Text)
```

Joins `lines` with a single `\n` between adjacent elements. Adds no trailing newline; an empty list yields `""` and a one-element list yields that element unchanged. It does not inspect or escape element contents and never fails.

## `read-lines`

```crips
(cane read-lines ((path (view Text))) -> (Outcome (List Text) Problem))
```

Reads the entire file with `read-file` and applies `split-lines` to the content. Returns `Ok lines`, or `Err` with message `"read failed"` and `"read-lines"` appended to `context`. A trailing newline does not produce a trailing empty line; CRLF line endings lose their trailing `\r`; an empty file yields an empty list. No locking or streaming.

## `write-lines`

```crips
(cane write-lines ((path (view Text)) (lines (view (List Text)))) -> (Outcome () Problem))
```

Joins `lines` with `join-lines` (single `\n`, no trailing newline) and writes the result with `write-file`. Returns `Ok ()` if the file was opened, or `Err` with message `"write failed"` and `"write-lines"` appended to `context`. As with `write-text`, errors after opening are not reported and parent directories are not created.

## `arguments`

```crips
(cane arguments () -> (List Text))
```

Returns a new `List Text` snapshot of the process command-line arguments. On Unix this is the OS `argv` array copied element by element: element 0 is the executable name/path and the remaining elements are its arguments. On Windows the implementation returns a single-element list containing the full command line, so it should be treated as unverified there. Never fails.

## `run-command`

```crips
(cane run-command ((cmd (view Text))) -> Int)
```

Executes `cmd` synchronously through `/bin/sh -c` with the current environment and inherited standard input, output, and error, waits for the child, and returns its exit code (`0`–`255`). Returns `-1` if the fork fails; on Windows it always returns `-1` without running anything. Shell signal termination is collapsed by the exit-code extraction and appears as `0`. There is no output capture, timeout, or argument escaping; the shell interprets metacharacters in `cmd` and arbitrary side effects are possible.
