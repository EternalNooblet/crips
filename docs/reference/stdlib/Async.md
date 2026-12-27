# Async

Source: [`lib/Async.crips`](../../../lib/Async.crips) · [Reference index](../README.md)

Asynchronous file I/O, TCP, UDP, and DNS operations. Each operation has a non-blocking `*-start` form returning a copyable `AsyncJob`, status/result helpers, and usually an `*-async` convenience form that starts, awaits, collects the result, and releases the job. File jobs run in background workers, TCP/UDP jobs use a shared Linux epoll loop, and DNS jobs use spawned tasks. The implementation is Unix/Linux-specific; other platforms are unverified.

Jobs must be released manually. Releasing only updates bookkeeping: it does not cancel work, reclaim the runtime job allocation, or close descriptors. TCP descriptors are transferred into a `TcpStream` by `job-result-stream` and must then be closed with `tcp-close!` from `Concurrency`. Await helpers return only success/failure; obtain payloads with the result getters. Common problem messages are `"read failed"`, `"write failed"`, `"connect failed"`, `"send failed"`, `"io failed"`, `"cancelled"`, `"timeout"`, `"invalid async job handle"`, `"async job is still pending"`, and `"async job did not produce a TCP stream"`.

The `*-start-timeout` forms do not enforce a timeout when the job is created: for file, TCP, and UDP starts the runtime ignores the timeout argument there. Deadlines take effect only through `job-await-timeout` (which the `*-async-timeout` wrappers use); DNS start-timeout also passes the timeout to the resolver. Several start functions retain borrowed `Text` pointers (notably file paths, write content, and send data) until completion, so keep those inputs alive and unchanged while the job is pending. `AsyncJob` and `UdpSocket` are `Copy`; copies share mutable job or descriptor state, so avoid concurrently awaiting/cancelling the same job or using a socket after another copy closes it.

## Exports

`AsyncJob`, `UdpSocket`, `read-text-start`, `write-text-start`, `read-text-start-timeout`, `write-text-start-timeout`, `tcp-connect-start`, `tcp-accept-start`, `tcp-send-start`, `tcp-recv-start`, `tcp-connect-start-timeout`, `tcp-accept-start-timeout`, `tcp-send-start-timeout`, `tcp-recv-start-timeout`, `job-status`, `job-done?`, `job-try-await`, `job-await`, `job-await-timeout`, `job-cancel!`, `job-cancel`, `job-release!`, `job-release`, `job-error`, `job-result-text`, `job-result-stream`, `job-table-capacity`, `job-table-used`, `read-text-async`, `write-text-async`, `read-text-async-timeout`, `write-text-async-timeout`, `tcp-connect-async`, `tcp-accept-async`, `tcp-send-async`, `tcp-recv-async`, `tcp-connect-async-timeout`, `tcp-accept-async-timeout`, `tcp-send-async-timeout`, `tcp-recv-async-timeout`, `udp-bind`, `udp-local-port`, `udp-local-addr`, `udp-close!`, `udp-send-start`, `udp-send-start-timeout`, `udp-recv-start`, `udp-recv-start-timeout`, `udp-send-async`, `udp-send-async-timeout`, `udp-recv-async`, `udp-recv-async-timeout`, `dns-resolve-start`, `dns-resolve-start-timeout`, `dns-resolve`, `dns-resolve-timeout`

## `AsyncJob`

```crips
(blueprint AsyncJob (case CJob (handle Int)) (case ReadyJob (result Text) (error Text) (state Int)) (case DnsJob (task (Task (Outcome Text Problem))) (status AtomicInt) (cancel CancellationToken)))
```

Copyable result of a start operation, with three cases. `CJob (handle Int)` wraps an opaque runtime job handle for file, TCP, and UDP jobs; the handle must come from a start function, not be fabricated. `ReadyJob (result Text) (error Text) (state Int)` is a pre-completed job used for fast DNS results: `state` `1` means success with `result`, state `2` means failure with `error`; helpers treat state `1` as success and other states as failure, with `job-error` exposing `error` only for state `2`; it is always done, cannot be cancelled, releases trivially, and never yields a stream. `DnsJob (task (Task (Outcome Text Problem))) (status AtomicInt) (cancel CancellationToken)` represents background DNS resolution; `task` yields the resolution outcome, `status` is the internal atomic state (`0` pending, `1` success, `2` failure, `3` cancelled, `4` timed out), and `cancel` is the cooperative cancellation token passed to the resolver. Copying an `AsyncJob` shares the underlying job, atomic status, and token.

## `UdpSocket`

```crips
(blueprint UdpSocket (handle Int))
```

Copyable wrapper around one OS UDP socket descriptor in `handle`. Created by `udp-bind`; there is no destructor, reference count, or automatic close, so every copy shares the same descriptor and must be closed explicitly with `udp-close!`. Using a descriptor after close or closing it from multiple copies is not protected; pending jobs also continue to reference the descriptor if it is closed while they are in flight.

## `read-text-start`

```crips
(cane read-text-start ((path (view Text))) -> AsyncJob)
```

Starts a background worker that reads the entire file at `path` and returns a `CJob` immediately. On success the job status becomes `1` and the result text is the file content; on failure status becomes `2` with error `"read failed"`. Cancelling marks the job failed with `"cancelled"` but cannot interrupt a blocked file operation (such as a FIFO), and the worker discards its result if the job is no longer pending. The path pointer may be retained by the worker; keep it alive and unchanged until completion, then release the job.

## `write-text-start`

```crips
(cane write-text-start ((path (view Text)) (content (view Text))) -> AsyncJob)
```

Starts a background worker that creates/truncates `path` and writes `content`, returning a `CJob` immediately. Success sets status `1` with an empty result text; failure sets status `2` with `"write failed"`. Cancellation marks the job `"cancelled"` but may race with an in-flight write and does not undo any bytes already written. The path and content values may be retained until completion, so keep them alive and unchanged; release the job when done.

## `read-text-start-timeout`

```crips
(cane read-text-start-timeout ((path (view Text)) (timeout-ms Int)) -> AsyncJob)
```

Identical to `read-text-start`, including status/result/error behavior. `timeout-ms` is accepted and forwarded but ignored when the job is created; use `job-await-timeout` on the returned job (or `read-text-async-timeout`) to enforce a deadline. The path may be retained until completion.

## `write-text-start-timeout`

```crips
(cane write-text-start-timeout ((path (view Text)) (content (view Text)) (timeout-ms Int)) -> AsyncJob)
```

Identical to `write-text-start`, including status/result/error behavior. `timeout-ms` is ignored at start; apply a deadline with `job-await-timeout` on the returned job. Cancellation/timeout does not stop an in-flight worker write or undo partial output, and path/content may be retained until completion.

## `tcp-connect-start`

```crips
(cane tcp-connect-start ((host (view Text)) (port Int)) -> AsyncJob)
```

Starts a non-blocking TCP connect to `host` on `port` and returns a `CJob`. `host` is parsed immediately and must be `localhost`, a dotted IPv4 literal, an IPv6 literal, or the same literal in brackets; other hostnames are not resolved and fail as `"connect failed"` (use DNS resolution separately). Success stores the connected descriptor for `job-result-stream` and status `1`; failure (malformed host, socket error, or asynchronous connect failure) sets status `2` with `"connect failed"`. The descriptor is switched back to blocking mode before being handed out. Release the job, and close the resulting stream after taking it.

## `tcp-accept-start`

```crips
(cane tcp-accept-start ((l (view TcpListener))) -> AsyncJob)
```

Registers the listener's descriptor with the shared epoll loop to wait for one incoming connection and returns a `CJob`. On success status becomes `1` and the accepted descriptor is available via `job-result-stream`; errors (including epoll registration/accept failures) set status `2` with `"connect failed"`. The listener stays open and reusable; keep it open until the job completes. Only one pending accept job per listener descriptor is supported because the descriptor is added directly to the shared epoll set. Release the job when done.

## `tcp-send-start`

```crips
(cane tcp-send-start ((s (view TcpStream)) (data (view Text))) -> AsyncJob)
```

Starts sending `data` on `stream` and returns a `CJob`. It attempts one non-blocking send; immediate success sets status `1` with empty result text, while `EAGAIN` registers the stream in the epoll loop for a later write attempt; other send errors set status `2` with `"send failed"`. The implementation uses a single send syscall and does not verify that all bytes were written, so large payloads may be partially sent. `data` is retained while the job is pending; keep it alive and unchanged. The stream remains caller-owned.

## `tcp-recv-start`

```crips
(cane tcp-recv-start ((s (view TcpStream)) (max-bytes Int)) -> AsyncJob)
```

Starts one non-blocking receive of at most `max-bytes` bytes from `stream` and returns a `CJob`. When readable, the job succeeds with the received text as its result (up to the cap), or `""` on orderly connection close/EOF; a receive error sets status `2` with `"io failed"`. Only one receive is performed, so a result may contain fewer than `max-bytes`; callers needing a full frame must loop. The stream remains caller-owned and must stay open until completion.

## `tcp-connect-start-timeout`

```crips
(cane tcp-connect-start-timeout ((host (view Text)) (port Int) (timeout-ms Int)) -> AsyncJob)
```

Identical to `tcp-connect-start`; `timeout-ms` is ignored at start. A deadline applies only when awaiting with `job-await-timeout`, which marks the job failed with `"timeout"` without cancelling/closing the underlying connect attempt.

## `tcp-accept-start-timeout`

```crips
(cane tcp-accept-start-timeout ((l (view TcpListener)) (timeout-ms Int)) -> AsyncJob)
```

Identical to `tcp-accept-start`; `timeout-ms` is ignored at start. Use `job-await-timeout` to bound the wait; timing out marks the job `"timeout"` but does not remove the listener registration or close the listener.

## `tcp-send-start-timeout`

```crips
(cane tcp-send-start-timeout ((s (view TcpStream)) (data (view Text)) (timeout-ms Int)) -> AsyncJob)
```

Identical to `tcp-send-start`; `timeout-ms` is ignored at start. Use `job-await-timeout` for a deadline; timing out sets the job error `"timeout"` without cancelling the send or closing the stream. The data pointer may be retained.

## `tcp-recv-start-timeout`

```crips
(cane tcp-recv-start-timeout ((s (view TcpStream)) (max-bytes Int) (timeout-ms Int)) -> AsyncJob)
```

Identical to `tcp-recv-start`; `timeout-ms` is ignored at start. Use `job-await-timeout` for a deadline; timing out sets the job error `"timeout"` without cancelling the receive or closing the stream.

## `job-status`

```crips
(cane job-status ((j (view AsyncJob))) -> Int)
```

Returns the job's current status without blocking. For `CJob`: `0` pending, `1` completed successfully, `2` failed/cancelled/timed out, or `-1` for a zero handle. For `ReadyJob`: returns its stored `state` verbatim. For `DnsJob`: maps `0` to `0` pending, `1` to `1` success, `2` failure, `3` cancelled, and `4` timeout to `2`, and returns `-1` for any other status. Does not release or modify the job.

## `job-done?`

```crips
(cane job-done? ((j (view AsyncJob))) -> Bool)
```

Returns `true` when the job has reached a terminal state. `CJob` returns `false` for a zero handle and otherwise whether status is non-zero; `ReadyJob` is always done; `DnsJob` is done when its atomic status is non-zero. Cancellation and timeout count as done even though background workers or DNS tasks may still be winding down. Does not block or release.

## `job-try-await`

```crips
(cane job-try-await ((j (view AsyncJob))) -> (Outcome Bool Problem))
```

Performs a non-blocking poll and returns `Ok false` if the job is still pending, `Ok true` if it has completed successfully, or `Err` with a problem for failure, cancellation, timeout, an invalid handle, or an unknown DNS status. For socket jobs it processes any ready epoll events once; for worker/file jobs it only checks status. For `ReadyJob`, `state == 1` yields `Ok true` and any other state yields `Err (problem error)` (it never returns `Ok false`). For a failed `DnsJob` it awaits the task to surface the resolver error. It does not return payload data and does not release the job.

## `job-await`

```crips
(cane job-await ((j (view AsyncJob))) -> (Outcome () Problem))
```

Blocks until the job reaches a terminal state and returns `Ok ()` only on success, otherwise `Err` with the failure problem (`"cancelled"`, `"timeout"`, I/O error, `"invalid async job handle"`, etc.). For `CJob` it polls the shared epoll loop and job status; for `DnsJob` it awaits the resolution task; `ReadyJob` returns immediately (`Ok ()` if state is `1`, otherwise `Err (problem error)`). It does not expose the result value or release the job; use `job-result-text` or `job-result-stream` afterward.

## `job-await-timeout`

```crips
(cane job-await-timeout ((j (view AsyncJob)) (timeout-ms Int)) -> (Outcome () Problem))
```

Waits for the job for approximately `timeout-ms` milliseconds (polling in short sleeps, roughly 1–2 ms per iteration) and returns `Ok ()` on success or `Err` with the job's failure problem. If still pending at the deadline it returns `Err (problem "timeout")`; for `CJob` it marks the job status failed with error `"timeout"` without cancelling the underlying I/O or closing descriptors, while for `DnsJob` it attempts to transition status to timed-out and requests cancellation via the job's token. `ReadyJob` ignores the timeout and returns immediately. A zero or negative timeout times out immediately if the job is still pending, but an already completed/failed job still returns its actual outcome. Does not release the job.

## `job-cancel!`

```crips
(cane job-cancel! ((j (view AsyncJob))) -> Bool)
```

Requests cancellation and returns `true` only if the job transitioned from pending to cancelled; returns `false` for an already terminal job, an invalid handle, or a `ReadyJob`. For a pending `CJob` it sets status failed with error `"cancelled"`; file workers may keep blocking internally and simply discard their result, while pending epoll jobs are removed from the loop (only an in-progress TCP connect closes its socket; other stream, listener, and UDP descriptors stay open). For a `DnsJob` it atomically marks the job cancelled and requests the cancellation token, which the resolver observes cooperatively. Subsequent cancel calls return `false`. Does not release the job.

## `job-cancel`

```crips
(cane job-cancel ((j (view AsyncJob))) -> Bool)
```

Alias for `job-cancel!` with identical behavior and return value.

## `job-release!`

```crips
(cane job-release! ((j (view AsyncJob))) -> Bool)
```

Releases the job's bookkeeping slot. For a `CJob` it marks the job released and decrements the active job count once, returning `true`; repeated calls return `true` without decrementing again, and a zero/invalid handle returns `false`. For `ReadyJob` and `DnsJob` it simply returns `true` and has no accounting effect. Release does not cancel pending work, free the runtime job allocation, close descriptors, or make the handle unusable; it is not a substitute for `tcp-close!` or `udp-close!`. For `DnsJob` the background task and token keep their state.

## `job-release`

```crips
(cane job-release ((j (view AsyncJob))) -> Bool)
```

Alias for `job-release!` with identical behavior.

## `job-error`

```crips
(cane job-error ((j (view AsyncJob))) -> Text)
```

Returns the job's error text, or `""` when there is no error. For `CJob` it returns the stored failure/cancellation/timeout message (`""` for pending, success, or a zero handle). For `ReadyJob` it returns `error` only when `state == 2`, else `""`. For `DnsJob` it returns `"cancelled"` for cancelled status, `"timeout"` for timeout status, and for failed status awaits the task and returns its error message (or `""` if the task turned out successful); pending and successful jobs yield `""`. It does not clear the error or release the job.

## `job-result-text`

```crips
(cane job-result-text ((j (view AsyncJob))) -> (Outcome Text Problem))
```

Returns the job's textual result without waiting: `Ok text` if the job succeeded, or `Err` with a problem if pending (`"async job is still pending"`), invalid (`"invalid async job handle"`), failed/cancelled/timed out (the stored error), or, for `DnsJob`, cancellation/timeout errors or the resolver error. Successful jobs without a textual payload (write, send, connect, and accept jobs) yield `Ok ""`; read, TCP/UDP receive, and DNS jobs yield their content/IP text. `ReadyJob` returns `Ok result` when state is `1`, otherwise `Err (problem error)`. It neither waits nor releases and, for a failed `DnsJob`, may await the finished task to read its error.

## `job-result-stream`

```crips
(cane job-result-stream ((j (view AsyncJob))) -> (Outcome TcpStream Problem))
```

Returns `Ok stream` and transfers ownership of the completed TCP descriptor for a successful TCP connect or accept job; the job's stored descriptor is cleared so a second call fails. The returned `TcpStream` belongs to the caller and must be closed with `tcp-close!`. Pending jobs yield `Err "async job is still pending"`, invalid handles `Err "invalid async job handle"`, failed/cancelled/timed-out jobs the corresponding error, and successful non-TCP jobs (or a second call, `ReadyJob` success, or `DnsJob` success) `Err "async job did not produce a TCP stream"`. For a failed `DnsJob` or `ReadyJob` the stored error is returned instead. Does not release the job; releasing afterward does not close the handed-out stream.

## `job-table-capacity`

```crips
(cane job-table-capacity () -> Int)
```

Returns the runtime's reported async-job capacity, a fixed `256`. The implementation does not enforce this limit, so it is informational rather than a hard bound. Never fails.

## `job-table-used`

```crips
(cane job-table-used () -> Int)
```

Returns the number of `CJob` handles created by file, TCP, or UDP starts and not yet released; the counter is incremented when each such job is created and decremented once by `job-release!` regardless of whether the job succeeded, failed, or was cancelled. `ReadyJob` and `DnsJob` values are not counted. Because capacity is not enforced, the count can exceed `job-table-capacity`. Never blocks or fails.

## `read-text-async`

```crips
(cane read-text-async ((path (view Text))) -> (Outcome Text Problem))
```

Convenience operation that starts a read job, awaits it, retrieves the result text, releases the job, and returns `Ok content` or `Err` with the failure problem (for example `"read failed"`). It blocks the caller with no timeout and always releases the job, including on failure. Whole-file semantics match `read-text-start`; the path view must remain valid for the duration of the call (which it does).

## `write-text-async`

```crips
(cane write-text-async ((path (view Text)) (content (view Text))) -> (Outcome () Problem))
```

Convenience operation that starts a write job, awaits it, releases the job, and returns `Ok ()` or `Err` with the failure problem (`"write failed"`). It blocks until completion, has no timeout, and always releases the job. It uses the runtime file write semantics: create/truncate/write content verbatim, no added newline, and errors after opening are not reported.

## `read-text-async-timeout`

```crips
(cane read-text-async-timeout ((path (view Text)) (timeout-ms Int)) -> (Outcome Text Problem))
```

Starts a read job with `timeout-ms`, awaits it via `job-await-timeout` with the same timeout, retrieves the result text on success, releases the job, and returns `Ok content` or `Err`. On timeout returns `Err (problem "timeout")`; the underlying read worker is not cancelled and may continue in the background, while the job is marked failed and released. A zero/negative timeout times out immediately unless the job is already done.

## `write-text-async-timeout`

```crips
(cane write-text-async-timeout ((path (view Text)) (content (view Text)) (timeout-ms Int)) -> (Outcome () Problem))
```

Starts a write job with `timeout-ms`, awaits it via `job-await-timeout`, releases the job, and returns `Ok ()` or `Err`. On timeout returns `Err (problem "timeout")`; the worker is not cancelled and may still finish writing after the call reports failure. Always releases the job.

## `tcp-connect-async`

```crips
(cane tcp-connect-async ((host (view Text)) (port Int)) -> (Outcome TcpStream Problem))
```

Starts a TCP connect, awaits completion, takes the stream with `job-result-stream`, and releases the job, returning `Ok stream` or `Err`. It blocks with no timeout; `host` must be a literal/localhost form accepted by `tcp-connect-start` (no DNS resolution). On success the caller owns the returned `TcpStream` and must close it with `tcp-close!`. The job is released on both success and failure.

## `tcp-accept-async`

```crips
(cane tcp-accept-async ((l (view TcpListener))) -> (Outcome TcpStream Problem))
```

Starts accepting one connection on the listener, awaits completion, takes the accepted stream, and releases the job, returning `Ok stream` or `Err`. It blocks with no timeout; on success the caller owns the accepted `TcpStream` and must close it with `tcp-close!`. The listener remains open and is released only by the caller. The job is released on both success and failure.

## `tcp-send-async`

```crips
(cane tcp-send-async ((s (view TcpStream)) (data (view Text))) -> (Outcome () Problem))
```

Starts sending `data` on `stream`, awaits completion, releases the job, and returns `Ok ()` or `Err` (for example `"send failed"`). It blocks with no timeout and uses the same single-send behavior and data-retention caveat as `tcp-send-start`; the stream remains caller-owned. Always releases the job.

## `tcp-recv-async`

```crips
(cane tcp-recv-async ((s (view TcpStream)) (max-bytes Int)) -> (Outcome Text Problem))
```

Starts one receive of up to `max-bytes`, awaits completion, retrieves the result text, and releases the job, returning `Ok text` or `Err` (for example `"io failed"`). It blocks with no timeout; an orderly EOF yields `Ok ""`, and the result may be shorter than `max-bytes`. The stream remains caller-owned. Always releases the job.

## `tcp-connect-async-timeout`

```crips
(cane tcp-connect-async-timeout ((host (view Text)) (port Int) (timeout-ms Int)) -> (Outcome TcpStream Problem))
```

Same as `tcp-connect-async` but starts with `timeout-ms` and awaits via `job-await-timeout` with that timeout, returning `Ok stream` or `Err` (`"timeout"` on deadline). On timeout the C-job is marked failed but the pending connect is not cancelled or closed, and the job is still released. On success the returned `TcpStream` must be closed by the caller. The start-timeout argument has no effect beyond the wait.

## `tcp-accept-async-timeout`

```crips
(cane tcp-accept-async-timeout ((l (view TcpListener)) (timeout-ms Int)) -> (Outcome TcpStream Problem))
```

Same as `tcp-accept-async` with a `timeout-ms` wait via `job-await-timeout`. Returns `Ok stream` or `Err` (`"timeout"` on deadline); the listener stays open and its epoll registration is not explicitly removed on timeout. The caller must close any returned stream, and the job is released either way.

## `tcp-send-async-timeout`

```crips
(cane tcp-send-async-timeout ((s (view TcpStream)) (data (view Text)) (timeout-ms Int)) -> (Outcome () Problem))
```

Same as `tcp-send-async` with a `timeout-ms` wait via `job-await-timeout`. Returns `Ok ()` or `Err` (`"timeout"` on deadline); timing out does not cancel the send or close the stream, and the job is always released.

## `tcp-recv-async-timeout`

```crips
(cane tcp-recv-async-timeout ((s (view TcpStream)) (max-bytes Int) (timeout-ms Int)) -> (Outcome Text Problem))
```

Same as `tcp-recv-async` with a `timeout-ms` wait via `job-await-timeout`. Returns `Ok text` or `Err` (`"timeout"` on deadline); timing out does not cancel the receive or close the stream, and the job is always released.

## `udp-bind`

```crips
(cane udp-bind ((port Int)) -> (Outcome UdpSocket Problem))
```

Binds a wildcard UDP socket on `port` (`0` chooses an ephemeral port). It prefers a dual-stack IPv6 socket with IPv6-only disabled and falls back to IPv4 if IPv6 is unavailable. Returns `Ok socket` or `Err (problem "cannot bind UDP socket")` on bind/setup failure; OS error details are not exposed. The socket must be closed with `udp-close!`; use `udp-local-port` to discover the chosen port. The underlying descriptor is blocking, but async UDP operations use non-blocking calls.

## `udp-local-port`

```crips
(cane udp-local-port ((s (view UdpSocket))) -> Int)
```

Returns the local port of `s` (`0`–`65535`) by querying the bound descriptor, or `-1` if the query fails (for example after the socket was closed or for an invalid handle). It does not bind, mutate, or close the socket, and copies share the same descriptor.

## `udp-local-addr`

```crips
(cane udp-local-addr ((s (view UdpSocket))) -> Text)
```

Returns the local address text. In this implementation it always returns the constant `"0.0.0.0"`, regardless of the actual bound family, address, or whether the socket is open; it is not a real address query. Never fails.

## `udp-close!`

```crips
(cane udp-close! ((s (view UdpSocket))) -> Bool)
```

Closes the underlying UDP descriptor and returns `true` if the system close call succeeds, `false` on failure (for example a second close or invalid descriptor). There is no reference counting: every `UdpSocket` copy becomes invalid. Pending UDP jobs are not cancelled or waited for; closing while a job is pending can cause that job to fail or lose its response.

## `udp-send-start`

```crips
(cane udp-send-start ((s (view UdpSocket)) (host (view Text)) (port Int) (data (view Text))) -> AsyncJob)
```

Starts sending `data` as one UDP datagram from `s` to `host` on `port` and returns a `CJob`. `host` is parsed synchronously and accepts `localhost`, dotted IPv4, IPv6 literals, or bracketed literals (no DNS resolution); the target family must be compatible with the socket (IPv4 targets work on a dual-stack IPv6 socket via mapped addresses). Immediate send success sets status `1` with empty result text; `EAGAIN` registers the socket for writability and retries later; malformed host, family mismatch, invalid socket, or send errors set status `2` with `"send failed"`. Delivery is not guaranteed. The data pointer is retained if the send is deferred, so keep `data` alive and unchanged until completion; the socket remains caller-owned.

## `udp-send-start-timeout`

```crips
(cane udp-send-start-timeout ((s (view UdpSocket)) (host (view Text)) (port Int) (data (view Text)) (timeout-ms Int)) -> AsyncJob)
```

Identical to `udp-send-start`, including status and error behavior. `timeout-ms` is ignored when creating the job; apply a deadline with `job-await-timeout` on the returned job. Data-retention and UDP non-guarantee caveats apply.

## `udp-recv-start`

```crips
(cane udp-recv-start ((s (view UdpSocket)) (max-bytes Int)) -> AsyncJob)
```

Starts one receive of at most `max-bytes` from `s` into a new buffer and returns a `CJob`. When readable it succeeds with the datagram payload as result text, truncated to `max-bytes` if larger; a zero-length datagram succeeds with `""`. The sender address is not captured, and a receive error sets status `2` with `"io failed"`. Only one datagram is read per job, and the socket remains caller-owned and open.

## `udp-recv-start-timeout`

```crips
(cane udp-recv-start-timeout ((s (view UdpSocket)) (max-bytes Int) (timeout-ms Int)) -> AsyncJob)
```

Identical to `udp-recv-start`, including status/result/error behavior. `timeout-ms` is ignored at start; use `job-await-timeout` to bound the wait. On timeout the job is marked failed with `"timeout"`, but the receive is not cancelled and the socket is not closed.

## `udp-send-async`

```crips
(cane udp-send-async ((s (view UdpSocket)) (host (view Text)) (port Int) (data (view Text))) -> (Outcome () Problem))
```

Starts a UDP send, awaits completion, releases the job, and returns `Ok ()` or `Err` (`"send failed"`, `"cancelled"`, or `"timeout"`). It blocks with no timeout; success only means the datagram was accepted locally, not delivered. The socket remains caller-owned. Always releases the job.

## `udp-send-async-timeout`

```crips
(cane udp-send-async-timeout ((s (view UdpSocket)) (host (view Text)) (port Int) (data (view Text)) (timeout-ms Int)) -> (Outcome () Problem))
```

Same as `udp-send-async` with a `timeout-ms` wait via `job-await-timeout`. Returns `Ok ()` or `Err` (`"timeout"` on deadline); timing out does not cancel the send or close the socket, and the job is always released. The start-timeout argument has no effect beyond the wait.

## `udp-recv-async`

```crips
(cane udp-recv-async ((s (view UdpSocket)) (max-bytes Int)) -> (Outcome Text Problem))
```

Starts one UDP receive, awaits completion, retrieves the result text, and releases the job, returning `Ok payload` or `Err` (`"io failed"`, `"cancelled"`, or `"timeout"`). It blocks with no timeout; a zero-length datagram yields `Ok ""`, and payloads longer than `max-bytes` are truncated. The socket remains caller-owned. Always releases the job.

## `udp-recv-async-timeout`

```crips
(cane udp-recv-async-timeout ((s (view UdpSocket)) (max-bytes Int) (timeout-ms Int)) -> (Outcome Text Problem))
```

Same as `udp-recv-async` with a `timeout-ms` wait via `job-await-timeout`. Returns `Ok payload` or `Err` (`"timeout"` on deadline); timing out marks the C-job failed but does not cancel the receive or close the socket, and the job is always released.

## `dns-resolve-start`

```crips
(cane dns-resolve-start ((host (view Text))) -> AsyncJob)
```

Starts resolving `host` to an IP address string and returns an `AsyncJob` without blocking on network queries. If `host` (after trimming) is `localhost`, a valid IPv4 literal, or a valid IPv6 literal (with optional `%zone`), it returns a completed `ReadyJob state 1` immediately with the canonical IP (`localhost` becomes `"127.0.0.1"`); this fast path does not use the job table. Otherwise it copies the host, creates a cancellation token, and spawns a `DnsJob` resolving through `Dns`'s default configuration (environment-provided roots/timeout/cache) using the configured timeout. Result text is the resolved IPv4 address, falling back to IPv6 when no A data exists; failures carry the resolver's problem (for example `"nxdomain"`, `"timeout"`, `"cancelled"`). Use `job-await`, `job-await-timeout`, `job-result-text`, `job-cancel!`, and `job-release!` to manage it.

## `dns-resolve-start-timeout`

```crips
(cane dns-resolve-start-timeout ((host (view Text)) (timeout-ms Int)) -> AsyncJob)
```

Same fast-path behavior as `dns-resolve-start` (including succeeding regardless of timeout for `localhost`/IP literals). For a hostname requiring resolution, passes `timeout-ms` to the resolver configuration; a non-positive timeout fails as `"timeout"` once the task runs. The job is still asynchronous—no outer wait deadline is applied until `job-await-timeout` is used. The host is copied and cancellation/timeout/result helpers behave as for `DnsJob`.

## `dns-resolve`

```crips
(cane dns-resolve ((host (view Text))) -> (Outcome Text Problem))
```

Convenience resolver that starts resolution, awaits the job, retrieves the result text, releases the job, and returns `Ok ip` or `Err` with the resolver problem. It blocks until completion using the default resolver timeout for hostnames; `localhost` and IP literals return immediately through the `ReadyJob` fast path. The job is released on success and failure.

## `dns-resolve-timeout`

```crips
(cane dns-resolve-timeout ((host (view Text)) (timeout-ms Int)) -> (Outcome Text Problem))
```

Convenience resolver with `timeout-ms` passed both to the resolver start and to `job-await-timeout`; it retrieves the result text and releases the job, returning `Ok ip` or `Err`. `localhost` and IP literals still succeed immediately even with timeout `0`; for hostnames, if the resolver has not finished by the wait deadline the call returns `Err (problem "timeout")` and requests cancellation through the job's token. The job is released in all cases.
