# Tasks, spawn/await, and cancellation

The language has task builtins `spawn` and `await`, the type `(Task T)`, and
cancellation-token builtins. There are no `parallel` or `shared` keywords or
declaration forms in the language; parallelism is expressed with `spawn`/
`await`. The `Parallel` module in the standard library is ordinary library
code built with `spawn`/`await` (see [Parallel](../stdlib/Parallel.md)).

## `spawn`

```
(spawn closure-expression)
```

- The argument must be a closure value taking zero arguments:
  `(Cane () -> R)`. The result type is `(Task R)`.
- `spawn` creates a native task/thread with a 1 MiB stack on Linux and starts
  running the closure; the returned `Task R` holds the result/join handle.
- Example:

```crips
(let t1 (spawn (cane () -> Int (work base))))
(let t2 (spawn (cane () -> Int (* 6 7))))
```

- `Task T` is Copy; storing the task in a binding does not consume it.
- Tasks are registered with the runtime. At program exit the startup code waits
  for all spawned tasks (`wait_all` is emitted on both targets; Windows runtime
  behavior is unverified), so an unawaited task is still joined before the
  process exits. Do not rely on task completion before exit otherwise.

## `await`

```
(await task-expression)
```

- `task-expression` must have type `(Task T)` (views/edits are dereferenced).
- Blocks until that task completes and returns its result value of type `T`.
  The result is stored in the task object, so awaiting a completed task again
  re-reads the same result.
- `await` does not consume the task; it can be awaited again or ignored.
- Nested spawn and await work (a task can spawn/await child tasks); see
  `task_pool_demo.crips`.

## Shared captures and data races

- A spawned closure captures outer variables using the same shared heap cells
  as ordinary closures. Reads and writes from the task and enclosing scope see
  the same cell.
- The language does **not** enforce `Send`/`Sync` or forbid data races. There
  is no compiler check that captured mutable state is synchronized; Prelude's
  `Transfer`/`Share` contracts are declarations only and are not applied to
  `spawn`. The test `shared_tasks_demo.crips` increments a shared `var` from
  two tasks; updates are ordinary unsynchronized loads/stores unless the
  program uses explicit synchronization from a library module.
- A task may return closures/records/lists and override captured cells; those
  cells remain shared with the task's result.

## Cancellation tokens

The compiler provides three native token builtins (they are also wrapped by
Prelude's `CancellationToken` API; see [Prelude](../stdlib/Prelude.md)):

```
(__token-new)             ; -> CancellationToken (zero-field Copy blueprint)
(__token-cancel! token)   ; -> Bool
(__token-cancelled? token); -> Bool
```

- The token is a one-word atomic flag allocated by the runtime.
- `__token-cancel!` atomically sets the flag to cancelled and returns `true` if
  the token was previously uncancelled, `false` if it was already cancelled.
- `__token-cancelled?` returns whether the flag is set.
- The compiler builtins take a token value (views/edits are dereferenced for
  them); Prelude's `CancellationToken` blueprint is marked Copy and its
  exported functions provide `token-new`, `cancel-new`, `token-cancel!`,
  `cancel-request!`, `token-cancelled?`, and `cancel-requested?` wrappers.
- Cancellation is advisory/cooperative: setting a token does not interrupt,
  stop, or kill a spawned task; tasks or library jobs must poll the token
  themselves. There is no built-in cancellation of `spawn` tasks.
