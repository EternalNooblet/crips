# Logging

Source: [`lib/Logging.crips`](../../../lib/Logging.crips) · [Reference index](../README.md)

Small threshold-filtered logger that writes plain text lines to standard output. Severity levels are ordinary integers `0` (debug) through `3` (error), and a message is emitted only when its level is greater than or equal to the logger's minimum threshold. The module is synchronous, uses monotonic milliseconds for timestamps rather than wall-clock time, and has no structured fields beyond a label and message. Output is not buffered or locked, so concurrent logging can interleave lines or line fragments.

## Exports

`Logger`, `logger-new`, `logger-level`, `level-debug`, `level-info`, `level-warn`, `level-error`, `log-debug`, `log-info`, `log-warn`, `log-error`, `log-message`

## `Logger`

```crips
(blueprint Logger (minimum Int))
```

Copyable blueprint holding one `Int` field, `minimum`, the lowest severity level that will be emitted. Create it with `logger-new` and read the threshold with `logger-level`; copies carry the threshold value independently and the logger has no internal mutable state or synchronization.

## `logger-new`

```crips
(cane logger-new ((minimum Int)) -> Logger)
```

Returns a new `Logger` with `minimum` set to the supplied integer exactly. Any `Int` is accepted without validation or clamping; conventional thresholds use the `level-*` constants. No I/O, side effects, or failure mode.

## `logger-level`

```crips
(cane logger-level ((logger (view Logger))) -> Int)
```

Returns the logger's `minimum` threshold as an `Int`. The logger is only viewed and nothing is mutated; no validation or side effects.

## `level-debug`

```crips
(cane level-debug () -> Int)
```

Returns the integer constant `0`, the debug severity level. Useful as a threshold passed to `logger-new` or as the `level` argument to `log-message`. Pure and side-effect free.

## `level-info`

```crips
(cane level-info () -> Int)
```

Returns the integer constant `1`, the info severity level. Pure and side-effect free.

## `level-warn`

```crips
(cane level-warn () -> Int)
```

Returns the integer constant `2`, the warn severity level. Pure and side-effect free.

## `level-error`

```crips
(cane level-error () -> Int)
```

Returns the integer constant `3`, the error severity level. Pure and side-effect free.

## `log-debug`

```crips
(cane log-debug ((logger (view Logger)) (message (view Text))) -> ())
```

Calls `log-message` with level `0` and label `"debug"`. If the logger's threshold is `<= 0`, prints `[debug t=<milliseconds>] <message>` followed by a newline to stdout; otherwise does nothing. The logger and message are viewed, the call returns unit, and the only side effect is stdout output when emitted. Unlocked concurrent calls can interleave.

## `log-info`

```crips
(cane log-info ((logger (view Logger)) (message (view Text))) -> ())
```

Calls `log-message` with level `1` and label `"info"`. If the logger's threshold is `<= 1`, prints `[info t=<milliseconds>] <message>` followed by a newline to stdout; otherwise does nothing. The logger and message are viewed, returns unit, and has no failure mode; concurrent output is unsynchronized.

## `log-warn`

```crips
(cane log-warn ((logger (view Logger)) (message (view Text))) -> ())
```

Calls `log-message` with level `2` and label `"warn"`. If the logger's threshold is `<= 2`, prints `[warn t=<milliseconds>] <message>` followed by a newline to stdout; otherwise does nothing. The logger and message are viewed, returns unit, and no error is reported; concurrent output is unsynchronized.

## `log-error`

```crips
(cane log-error ((logger (view Logger)) (message (view Text))) -> ())
```

Calls `log-message` with level `3` and label `"error"`. If the logger's threshold is `<= 3`, prints `[error t=<milliseconds>] <message>` followed by a newline to stdout; otherwise does nothing. The logger and message are viewed, returns unit, and no error is reported; concurrent output is unsynchronized.

## `log-message`

```crips
(cane log-message ((logger (view Logger)) (level Int) (label (view Text)) (message (view Text))) -> ())
```

Emits a log line only when `level >= logger.minimum`. When emitted, formats `[<label> t=<milliseconds>] <message>` using `monotonic-ms` for the timestamp and writes it with a trailing newline to stdout via `println`; otherwise performs no output. The timestamp is monotonic, not a wall-clock or Unix timestamp. `label` and `message` are inserted verbatim with no escaping, truncation, or newline normalization, and the threshold comparison is plain integer comparison for any `level` value. The logger, label, and message are viewed, the function returns unit, and it never returns an `Outcome` or error. Each emitted line is written without locking and may interleave with other threads' output.
