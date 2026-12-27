# Testing

Source: [`lib/Testing.crips`](../../../lib/Testing.crips) · [Reference index](../README.md)

Minimal assertion and result-counting helpers. A `Suite` holds pass/fail counters; each check updates the counters and prints one `PASS <name>` or `FAIL <name>` line to stdout, returning `Bool` instead of throwing or aborting. Checks require `edit` access to the suite. The suite is a copyable value record with no internal synchronization, so concurrent updates require external locking and stdout lines can interleave.

## Exports

`Suite`, `suite-new`, `pass!`, `fail!`, `check`, `check-int`, `check-text`, `check-bool`, `suite-passed`, `suite-failed`, `suite-ok?`, `suite-summary`

## `Suite`

```crips
(blueprint Suite (passed Int) (failed Int))
```

Copyable blueprint with fields `passed Int` and `failed Int`, counting recorded passes and failures respectively. Start with `suite-new`; counters are incremented by `pass!`, `fail!`, and the `check*` helpers. Copies are independent value copies; the blueprint itself has no methods or synchronization.

## `suite-new`

```crips
(cane suite-new () -> Suite)
```

Returns a new `Suite` with `passed = 0` and `failed = 0`. Pure constructor with no I/O or failure mode.

## `pass!`

```crips
(cane pass! ((suite (edit Suite)) (name (view Text))) -> ())
```

Increments the mutable suite's `passed` counter by one (requiring `edit` access) and prints `PASS <name>` followed by a newline to stdout via `println`. `name` is viewed/borrowed and is not stored, and the function returns unit. No error or return value signals a failed check; concurrent stdout writes are unsynchronized.

## `fail!`

```crips
(cane fail! ((suite (edit Suite)) (name (view Text))) -> ())
```

Increments the suite's `failed` counter by one and prints `FAIL <name>` followed by a newline to stdout via `println`. Requires `edit` access to the suite; `name` is viewed/borrowed and not stored, and the function returns unit. No error is thrown and concurrent stdout writes are unsynchronized.

## `check`

```crips
(cane check ((suite (edit Suite)) (name (view Text)) (ok Bool)) -> Bool)
```

Evaluates the supplied `Bool`. If `ok` is `true`, delegates to `pass!`; otherwise delegates to `fail!`, updating the editable suite and printing the corresponding `PASS <name>` or `FAIL <name>` line. Returns `ok` itself (`true` on pass, `false` on fail) rather than raising or aborting. `name` is only viewed and no other failure mode exists; stdout writes are unsynchronized.

## `check-int`

```crips
(cane check-int ((suite (edit Suite)) (name (view Text)) (actual Int) (expected Int)) -> Bool)
```

Compares `actual` and `expected` as integers with `==` and delegates the result to `check` using the same `name`. Returns `true` and records a pass when equal, or returns `false` and records a failure when unequal; failure output is only `FAIL <name>` without the actual or expected values. Requires `edit` access to the suite; no error value is produced.

## `check-text`

```crips
(cane check-text ((suite (edit Suite)) (name (view Text)) (actual (view Text)) (expected (view Text))) -> Bool)
```

Compares `actual` and `expected` for full text equality with `==` and delegates the result to `check` with `name`. Returns `true` and records a pass when the texts are equal, or returns `false` and records a failure when they differ; output does not include the differing values. Both text arguments are only viewed, the suite requires `edit`, and no error is raised.

## `check-bool`

```crips
(cane check-bool ((suite (edit Suite)) (name (view Text)) (actual Bool) (expected Bool)) -> Bool)
```

Compares `actual` and `expected` booleans with `==` and delegates the result to `check` with `name`. Returns `true` and increments passed when equal, or returns `false` and increments failed when unequal; output is just the pass/fail line. Requires `edit` access to the suite; no error is raised.

## `suite-passed`

```crips
(cane suite-passed ((suite (view Suite))) -> Int)
```

Returns the current `passed` counter from the viewed `Suite`. Read-only with no side effects or failure mode.

## `suite-failed`

```crips
(cane suite-failed ((suite (view Suite))) -> Int)
```

Returns the current `failed` counter from the viewed `Suite`. Read-only with no side effects or failure mode.

## `suite-ok?`

```crips
(cane suite-ok? ((suite (view Suite))) -> Bool)
```

Returns `true` when the suite's `failed` counter is zero, otherwise `false`. A suite with no checks (`failed == 0`) is considered ok regardless of the `passed` count. The suite is only viewed; no side effects or errors.

## `suite-summary`

```crips
(cane suite-summary ((suite (view Suite))) -> Text)
```

Returns a new `Text` formatted exactly as `passed=<passed> failed=<failed>` using decimal integer counts, one space between the fields, and no trailing newline. It does not print anything or mutate the viewed suite, and it cannot fail.
