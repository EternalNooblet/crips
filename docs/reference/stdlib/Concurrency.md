# Concurrency

Source: [`lib/Concurrency.crips`](../../../lib/Concurrency.crips) · [Reference index](../README.md)

Low-level synchronization, atomics, cancellation tokens, channels, and synchronous TCP helpers. The runtime objects are represented by copyable opaque handles; copying a handle does not create a new lock, token, channel, or socket. Most primitives are spin- or futex-based and perform no ownership validation, automatic cleanup, or error reporting through `Outcome`; callers must pair operations and check sentinel results as described below. `CancellationToken`, `cancel-new`, `cancel-request!`, and `cancel-requested?` are re-exported from `Prelude`.

## Exports

`MutexHandle`, `RwLockHandle`, `AtomicInt`, `CancellationToken`, `ChannelInt`, `ChannelText`, `TcpListener`, `TcpStream`, `AtomicOrdering`, `CondVar`, `Barrier`, `mutex-new`, `mutex-lock!`, `mutex-unlock!`, `rwlock-new`, `rwlock-read-lock!`, `rwlock-read-unlock!`, `rwlock-write-lock!`, `rwlock-write-unlock!`, `atomic-new`, `atomic-load`, `atomic-store!`, `atomic-add!`, `atomic-cas!`, `atomic-load-ordered`, `atomic-store-ordered!`, `atomic-add-ordered!`, `atomic-cas-ordered!`, `atomic-exchange-ordered!`, `atomic-fence`, `cond-new`, `cond-wait`, `cond-wait-timeout`, `cond-notify`, `cond-notify-all`, `barrier-new`, `barrier-wait`, `cancel-new`, `cancel-request!`, `cancel-requested?`, `chan-int-new`, `chan-int-send!`, `chan-int-recv`, `chan-text-new`, `chan-text-send!`, `chan-text-recv`, `tcp-listen`, `tcp-local-port`, `tcp-accept`, `tcp-connect`, `tcp-send!`, `tcp-recv!`, `tcp-close!`

## `MutexHandle`

```crips
(blueprint MutexHandle (handle Int))
```

Copyable opaque handle to a mutex created by `mutex-new`. All copies refer to the same mutex; there is no destructor. Lock and unlock must be paired; the implementation does not record an owner.

## `RwLockHandle`

```crips
(blueprint RwLockHandle (handle Int))
```

Copyable opaque handle to a reader/writer lock created by `rwlock-new`. Copies share the same lock state; there is no destructor.

## `AtomicInt`

```crips
(blueprint AtomicInt (handle Int))
```

Copyable opaque handle to a heap-allocated integer created by `atomic-new`. All copies refer to the same integer storage. Operations perform locked read-modify-write instructions where applicable.

## `CancellationToken`

> Re-exported from [`Prelude`](Prelude.md).

```crips
(blueprint CancellationToken)
```

Copyable opaque cancellation flag re-exported from `Prelude`. Tokens created by `cancel-new` start uncancelled and can only transition once to the cancelled state. The token only stores the flag; tasks and I/O operations do not observe it automatically.

## `ChannelInt`

```crips
(blueprint ChannelInt (handle Int))
```

Copyable opaque handle to an unbounded FIFO queue of `Int` values. Sending and receiving use the same handle and all copies share the queue. There is no close operation.

## `ChannelText`

```crips
(blueprint ChannelText (handle Int))
```

Copyable opaque handle to an unbounded FIFO queue of `Text` values. Sending and receiving use the same handle and all copies share the queue. There is no close operation.

## `TcpListener`

```crips
(blueprint TcpListener (handle Int))
```

Copyable opaque handle wrapping an operating-system listening socket descriptor. The handle is a raw descriptor holder with no finalizer or listener-specific close operation. On creation failure the wrapped descriptor is `-1`.

## `TcpStream`

```crips
(blueprint TcpStream (handle Int))
```

Copyable opaque handle wrapping an operating-system connected stream socket descriptor. Copies share the same descriptor, so closing one handle closes the underlying socket for all copies. There is no finalizer; closing does not mark the handle as invalid.

## `AtomicOrdering`

```crips
(blueprint AtomicOrdering (case Relaxed) (case Acquire) (case Release) (case AcqRel) (case SeqCst))
```

Memory-ordering selector with no fields and five cases: `Relaxed`, `Acquire`, `Release`, `AcqRel`, and `SeqCst`. They name the usual relaxed, acquire, release, acquire-release, and sequentially consistent ordering intents. In the current runtime the variant is encoded to an integer but ignored by every ordered operation and by `atomic-fence`; those entries execute the same instructions regardless of the chosen case.

## `CondVar`

```crips
(blueprint CondVar (handle Int))
```

Copyable opaque handle to a condition variable created by `cond-new`. It is used with a separate `MutexHandle` passed to `cond-wait` or `cond-wait-timeout`. Copies share the same wait state; there is no destructor.

## `Barrier`

```crips
(blueprint Barrier (handle Int))
```

Copyable opaque handle to a reusable barrier created by `barrier-new` with a configured participant count. Copies share the same arrival count and generation.

## `mutex-new`

```crips
(cane mutex-new () -> MutexHandle)
```

Creates an unlocked mutex and returns its handle.

## `mutex-lock!`

```crips
(cane mutex-lock! ((m (view MutexHandle))) -> Bool)
```

Spins with atomic exchanges and pauses until the mutex is acquired, then returns `true`. It has no timeout or cancellation and never returns `false`. The lock is not reentrant, so locking it again while already held by the same thread spins forever. Unlocking is not ownership-checked.

## `mutex-unlock!`

```crips
(cane mutex-unlock! ((m (view MutexHandle))) -> Bool)
```

Clears the mutex lock word and returns `true`. It never returns `false` and does not verify that the caller holds the lock; unlocking an unlocked mutex silently succeeds and can permit concurrent entry if used incorrectly.

## `rwlock-new`

```crips
(cane rwlock-new () -> RwLockHandle)
```

Creates a reader/writer lock with no readers, no writer, and an unlocked internal spin word, and returns its handle.

## `rwlock-read-lock!`

```crips
(cane rwlock-read-lock! ((l (view RwLockHandle))) -> Bool)
```

Acquires a shared read lock and returns `true`. It spins while a writer holds the lock or is marked active, increments the reader count, and allows multiple readers concurrently. It has no timeout or cancellation and never returns `false`. The internal reader count update is performed while holding the lock's internal spin word.

## `rwlock-read-unlock!`

```crips
(cane rwlock-read-unlock! ((l (view RwLockHandle))) -> Bool)
```

Decrements the reader count and returns `true`. It never validates ownership or whether a read lock is actually held; an unmatched call can underflow the count. The decrement is not protected by the internal spin word, so concurrent read lock/unlock traffic can race.

## `rwlock-write-lock!`

```crips
(cane rwlock-write-lock! ((l (view RwLockHandle))) -> Bool)
```

Acquires an exclusive write lock and returns `true`. It spins until there are no readers and no writer, then marks the writer active. It has no timeout or cancellation and never returns `false`; it is not reentrant.

## `rwlock-write-unlock!`

```crips
(cane rwlock-write-unlock! ((l (view RwLockHandle))) -> Bool)
```

Clears the writer flag and returns `true`. It performs no ownership validation and never returns `false`; unlocking an unlocked write lock silently succeeds.

## `atomic-new`

```crips
(cane atomic-new ((value Int)) -> AtomicInt)
```

Allocates an atomic integer with the initial `value` and returns its handle.

## `atomic-load`

```crips
(cane atomic-load ((a (view AtomicInt))) -> Int)
```

Returns the current stored integer using a plain aligned word load. It performs no locking and adds no memory-ordering fence.

## `atomic-store!`

```crips
(cane atomic-store! ((a (view AtomicInt)) (value Int)) -> Bool)
```

Stores `value` using a plain word store and returns `true`. It has no failure path, performs no ownership validation, and adds no ordering fence.

## `atomic-add!`

```crips
(cane atomic-add! ((a (view AtomicInt)) (value Int)) -> Int)
```

Atomically adds `value` to the stored integer using a locked exchange-add and returns the value that was stored before the addition. `value` may be negative. The update always occurs and the call has no failure path.

## `atomic-cas!`

```crips
(cane atomic-cas! ((a (view AtomicInt)) (expected Int) (desired Int)) -> Bool)
```

Performs an atomic compare-and-swap: if the stored integer equals `expected`, replaces it with `desired` and returns `true`; otherwise leaves the value unchanged and returns `false`. This is the only failure result and it is not an `Outcome`.

## `atomic-load-ordered`

```crips
(cane atomic-load-ordered ((a (view AtomicInt)) (order (view AtomicOrdering))) -> Int)
```

Returns the current stored integer. The `order` argument is accepted but ignored by the current runtime; this executes as a plain load identically to `atomic-load`.

## `atomic-store-ordered!`

```crips
(cane atomic-store-ordered! ((a (view AtomicInt)) (value Int) (order (view AtomicOrdering))) -> Bool)
```

Stores `value` and returns `true`. The `order` argument is accepted but ignored by the current runtime; this executes as a plain store identically to `atomic-store!`.

## `atomic-add-ordered!`

```crips
(cane atomic-add-ordered! ((a (view AtomicInt)) (value Int) (order (view AtomicOrdering))) -> Int)
```

Atomically adds `value` and returns the value held before the addition. The `order` argument is accepted but ignored by the current runtime; this executes as a locked exchange-add identically to `atomic-add!`.

## `atomic-cas-ordered!`

```crips
(cane atomic-cas-ordered! ((a (view AtomicInt)) (expected Int) (desired Int) (order (view AtomicOrdering))) -> Bool)
```

Performs compare-and-swap with the same semantics as `atomic-cas!`: returns `true` and stores `desired` on a match with `expected`, or returns `false` and leaves the value unchanged on mismatch. The `order` argument is accepted but ignored by the current runtime.

## `atomic-exchange-ordered!`

```crips
(cane atomic-exchange-ordered! ((a (view AtomicInt)) (value Int) (order (view AtomicOrdering))) -> Int)
```

Atomically replaces the stored integer with `value` and returns the previous value. The update always occurs and there is no failure path. The `order` argument is accepted but ignored by the current runtime.

## `atomic-fence`

```crips
(cane atomic-fence ((order (view AtomicOrdering))) -> Bool)
```

Executes a full `mfence` instruction and returns `true`. The `order` argument is ignored by the current runtime. It never returns `false`.

## `cond-new`

```crips
(cane cond-new () -> CondVar)
```

Creates a condition variable backed by a zeroed futex sequence word and returns its handle.

## `cond-wait`

```crips
(cane cond-wait ((c (view CondVar)) (m (view MutexHandle))) -> Bool)
```

Expects the caller to hold `m`, unlocks `m` by writing its lock word to zero, waits for a notification on the condition variable's futex, then spins to reacquire `m` before returning `true`. It has no timeout, always returns `true` even on unexpected futex return, and does not loop over spurious wakeups by itself. Because it unlocks `m` and then reads the sequence word for the futex wait, a notification between those steps can be missed; callers should re-check their predicate in a loop.

## `cond-wait-timeout`

```crips
(cane cond-wait-timeout ((c (view CondVar)) (m (view MutexHandle)) (timeout-ms Int)) -> Bool)
```

Same unlock-wait-relock sequence as `cond-wait`, using a relative timeout of `timeout-ms` milliseconds. Returns `false` only when the futex wait reports `ETIMEDOUT`; returns `true` when notified or when the wait system call returns for any other reason. The mutex is reacquired and left held in both outcomes. The timeout is not validated for negative values, and the same missed-wakeup and spurious-wakeup caveats as `cond-wait` apply.

## `cond-notify`

```crips
(cane cond-notify ((c (view CondVar))) -> Bool)
```

Atomically advances the condition's sequence word and wakes one waiting futex waiter. It returns `true` whether or not a waiter existed, and does not require or inspect a mutex.

## `cond-notify-all`

```crips
(cane cond-notify-all ((c (view CondVar))) -> Bool)
```

Atomically advances the condition's sequence word and wakes all futex waiters. It returns `true` whether or not waiters existed; it is not tied to a mutex.

## `barrier-new`

```crips
(cane barrier-new ((count Int)) -> Barrier)
```

Creates a barrier configured for `count` participating waits, with arrival count and generation both starting at zero. `count` is not validated; non-positive values make each wait complete immediately.

## `barrier-wait`

```crips
(cane barrier-wait ((b (view Barrier))) -> Bool)
```

Registers one arrival at the barrier and returns `true`. Non-final arrivals busy-spin until the generation advances; the final arrival resets the arrival count, advances the generation, wakes waiters through the futex, and returns `true`. The barrier is reusable across generations. Each phase must receive the configured number of waits; extra concurrent waits can overlap phases. It has no timeout or cancellation.

## `cancel-new`

> Re-exported from [`Prelude`](Prelude.md).

```crips
(cane cancel-new () -> CancellationToken)
```

Allocates a new cancellation token in the uncancelled state and returns its handle. It is an alias of `Prelude`'s `token-new`.

## `cancel-request!`

> Re-exported from [`Prelude`](Prelude.md).

```crips
(cane cancel-request! ((t (view CancellationToken))) -> Bool)
```

Atomically sets the token's flag to cancelled and returns `true` only if this call changed it from uncancelled to cancelled; subsequent calls return `false`. Cancellation is one-way and sticky, with no reset. It does not interrupt or signal tasks by itself; only code that explicitly queries the token observes it.

## `cancel-requested?`

> Re-exported from [`Prelude`](Prelude.md).

```crips
(cane cancel-requested? ((t (view CancellationToken))) -> Bool)
```

Returns `true` if cancellation has been requested on the token and `false` otherwise. It only reads the flag and has no side effects or blocking behavior.

## `chan-int-new`

```crips
(cane chan-int-new () -> ChannelInt)
```

Creates an empty unbounded FIFO channel for `Int` values and returns its handle.

## `chan-int-send!`

```crips
(cane chan-int-send! ((c (view ChannelInt)) (value Int)) -> Bool)
```

Appends `value` to the end of the queue, wakes one waiting receiver, and returns `true`. It never blocks on a full queue and has no failure return; the queue is unbounded and keeps growing as messages are sent.

## `chan-int-recv`

```crips
(cane chan-int-recv ((c (view ChannelInt))) -> Int)
```

Blocks until an `Int` is available, removes and returns the oldest queued value in FIFO order, and decrements the queued item count. It blocks indefinitely when the queue is empty; there is no timeout, cancellation, or close operation. Multiple senders and receivers are serialized by an internal spinlock, and consumed entries remain in the channel's backing storage rather than being compacted away.

## `chan-text-new`

```crips
(cane chan-text-new () -> ChannelText)
```

Creates an empty unbounded FIFO channel for `Text` values and returns its handle.

## `chan-text-send!`

```crips
(cane chan-text-send! ((c (view ChannelText)) (value (view Text))) -> Bool)
```

Appends `value` to the queue, wakes one waiting receiver, and returns `true`. It never blocks or fails; the queued value is the text handle passed in, not a deep character copy. The channel is unbounded.

## `chan-text-recv`

```crips
(cane chan-text-recv ((c (view ChannelText))) -> Text)
```

Blocks until a `Text` is available and returns the oldest queued value in FIFO order. It blocks indefinitely when the queue is empty; there is no timeout, cancellation, or close operation. The underlying storage retains entries already consumed rather than compacting them.

## `tcp-listen`

```crips
(cane tcp-listen ((port Int)) -> TcpListener)
```

Creates a TCP listening socket bound to the wildcard address on `port` and returns a `TcpListener`. It prefers an IPv6 dual-stack socket (`IPV6_V6ONLY` disabled) and falls back to IPv4 if IPv6 setup fails; the listen backlog is 16. Port `0` requests an ephemeral port. On failure it returns a handle wrapping `-1` instead of panicking or returning an `Outcome`; no error message is available. No listener close operation is exported.

## `tcp-local-port`

```crips
(cane tcp-local-port ((l (view TcpListener))) -> Int)
```

Queries the listener's bound socket with `getsockname` and returns the local port in host byte order. It is useful for retrieving the assigned port after listening on port `0`. Returns `-1` if the query fails, including on an invalid listener descriptor.

## `tcp-accept`

```crips
(cane tcp-accept ((l (view TcpListener))) -> TcpStream)
```

Blocking-accepts one incoming connection on the listener and returns a `TcpStream` wrapping the accepted descriptor. On failure it returns a stream handle wrapping `-1` rather than an `Outcome`. It has no timeout or cancellation and does not return the peer address.

## `tcp-connect`

```crips
(cane tcp-connect ((host (view Text)) (port Int)) -> TcpStream)
```

Performs a blocking TCP connection to `host` on `port` and returns a `TcpStream`, or a stream handle wrapping `-1` on failure. `host` may be exact case-sensitive `localhost`, a dotted IPv4 literal, an IPv6 literal, or a bracketed IPv6/IPv4 literal; arbitrary DNS names are not resolved here. No timeout, cancellation, or error message is provided.

## `tcp-send!`

```crips
(cane tcp-send! ((s (view TcpStream)) (data (view Text))) -> Bool)
```

Writes the bytes of `data` to the stream with a single `write` system call and returns `true` on any non-negative syscall result, including a partial write, or `false` on a negative result. It does not loop to guarantee the whole text is transmitted. The call may block on a blocking socket and has no timeout or cancellation.

## `tcp-recv!`

```crips
(cane tcp-recv! ((s (view TcpStream)) (max-bytes Int)) -> Text)
```

Performs one `read` system call of at most `max-bytes` bytes and returns the received bytes as `Text`. It returns the empty string on end-of-stream, a negative read result, or no bytes read, so EOF and errors are indistinguishable. A single call may return fewer bytes than `max-bytes`; callers needing a full message must read again. `max-bytes` should be non-negative and is not validated. The call may block and has no timeout or cancellation.

## `tcp-close!`

```crips
(cane tcp-close! ((s (view TcpStream))) -> Bool)
```

Closes the stream's underlying descriptor with the `close` system call and returns `true` on a non-negative result or `false` on failure. It does not clear or invalidate the handle, and all copied handles keep the same descriptor number; double-closing or closing one copy while another is in use can affect a reused descriptor.
