# Time

Source: [`lib/Time.crips`](../../../lib/Time.crips) · [Reference index](../README.md)

Monotonic clock, sleeping, and a simple stopwatch.

## Exports

`Stopwatch`, `stopwatch-new`, `stopwatch-elapsed`, `milliseconds`, `microseconds`, `sleep`, `elapsed-ms`, `sleep-until`

## `Stopwatch`

```crips
(blueprint Stopwatch (started Int))
```

Copyable stopwatch record holding the monotonic millisecond timestamp at which it was created.

## `stopwatch-new`

```crips
(cane stopwatch-new () -> Stopwatch)
```

Creates a stopwatch whose start time is the current monotonic clock in milliseconds.

## `stopwatch-elapsed`

```crips
(cane stopwatch-elapsed ((s (view Stopwatch))) -> Int)
```

Returns the number of monotonic milliseconds elapsed since `s` was created.

## `milliseconds`

```crips
(cane milliseconds () -> Int)
```

Returns the current monotonic clock value in milliseconds. The epoch is unspecified and monotonic; this is not a wall-clock date/time.

## `microseconds`

```crips
(cane microseconds () -> Int)
```

Returns the current monotonic clock value in microseconds.

## `sleep`

```crips
(cane sleep ((ms Int)) -> ())
```

Suspends the calling task for `ms` milliseconds by delegating to `sleep-ms`.

## `elapsed-ms`

```crips
(cane elapsed-ms ((started Int)) -> Int)
```

Returns the monotonic milliseconds elapsed since the timestamp `started`. This is the raw computation used by stopwatches.

## `sleep-until`

```crips
(cane sleep-until ((deadline Int)) -> ())
```

Sleeps until the monotonic millisecond `deadline` is reached. Returns immediately if the deadline is already at or before the current clock.
