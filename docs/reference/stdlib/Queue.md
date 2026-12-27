# Queue

Source: [`lib/Queue.crips`](../../../lib/Queue.crips) · [Reference index](../README.md)

FIFO queue, LIFO stack, and fixed-capacity ring buffer for `Int` values. Queues and stacks are represented directly by `List Int`, with the conventions described below; mutating operations copy and replace the list under `edit`. `RingBuffer` is a record with a preallocated backing list and wrap-around indices. All operations are single-threaded and unsynchronized, none return `Outcome`, and empty removals return `None` instead of panicking.

## Exports

`queue-new`, `queue-push!`, `queue-pop!`, `queue-peek`, `queue-size`, `queue-empty?`, `stack-new`, `stack-push!`, `stack-pop!`, `stack-peek`, `RingBuffer`, `ring-new`, `ring-push!`, `ring-pop!`, `ring-peek`, `ring-size`, `ring-empty?`, `ring-full?`

## `queue-new`

```crips
(cane queue-new () -> (List Int))
```

Returns a new empty `List Int` queue. The front of the queue is index `0` and new values are appended at the end.

## `queue-push!`

```crips
(cane queue-push! ((q (edit (List Int))) (v Int)) -> ())
```

Appends `v` to the back of `q`, rebuilding a copy of the list and replacing `q` under `edit`. Returns unit; takes linear time because the list is copied and cannot fail.

## `queue-pop!`

```crips
(cane queue-pop! ((q (edit (List Int)))) -> (Maybe Int))
```

If `q` is empty, returns `None` and leaves `q` unchanged. Otherwise removes the front element, replaces `q` with the remaining elements under `edit`, and returns `Some` with the removed value. Takes linear time.

## `queue-peek`

```crips
(cane queue-peek ((q (view (List Int)))) -> (Maybe Int))
```

Returns `Some` with the front element when `q` is non-empty, or `None` when empty. Only views `q`, does not mutate it, and takes constant time.

## `queue-size`

```crips
(cane queue-size ((q (view (List Int)))) -> Int)
```

Returns the number of elements currently in `q`. Only views the list.

## `queue-empty?`

```crips
(cane queue-empty? ((q (view (List Int)))) -> Bool)
```

Returns `true` when `q` has no elements and `false` otherwise. Only views the list.

## `stack-new`

```crips
(cane stack-new () -> (List Int))
```

Returns a new empty `List Int` stack. The top of the stack is the last element of the list.

## `stack-push!`

```crips
(cane stack-push! ((s (edit (List Int))) (v Int)) -> ())
```

Appends `v` to the top (back) of `s`, rebuilding a copy of the list and replacing `s` under `edit`. Returns unit; takes linear time because the list is copied.

## `stack-pop!`

```crips
(cane stack-pop! ((s (edit (List Int)))) -> (Maybe Int))
```

If `s` is empty, returns `None` and leaves `s` unchanged. Otherwise removes and returns the last (top) element as `Some`, replacing `s` with the remaining elements under `edit`. Takes linear time.

## `stack-peek`

```crips
(cane stack-peek ((s (view (List Int)))) -> (Maybe Int))
```

Returns `Some` with the last (top) element when `s` is non-empty, or `None` when empty. Only views `s`, does not mutate it, and takes constant time.

## `RingBuffer`

```crips
(blueprint RingBuffer (capacity Int) (buf (List Int)) (head Int) (count Int))
```

Record representing a fixed-capacity circular buffer of `Int` values. Fields: `capacity` is the maximum number of live elements (constructed at least `1`); `buf` is the backing list of slot values, initially `capacity` zeros; `head` is the index of the oldest live element (the next value popped); and `count` is the number of live elements, from `0` through `capacity`. For a well-formed buffer, live elements occupy `count` consecutive slots starting at `head` modulo `capacity`, and operations rely on this invariant. Popped slots retain stale values in `buf` but are outside the live range.

## `ring-new`

```crips
(cane ring-new ((capacity Int)) -> RingBuffer)
```

Creates a `RingBuffer` with `capacity` forced to at least `1` when the argument is less than `1`. Allocates a backing list of that many zeros, sets `head` to `0` and `count` to `0`, and returns the record. The buffer is initially empty and not full.

## `ring-push!`

```crips
(cane ring-push! ((r (edit RingBuffer)) (v Int)) -> Bool)
```

If the buffer is already full (`count >= capacity`), returns `false` and leaves it unchanged. Otherwise writes `v` at tail index `(head + count) % capacity` in a copied backing list, updates `buf` and increments `count` under `edit`, and returns `true`. Takes linear time in `capacity` because the backing list is copied.

## `ring-pop!`

```crips
(cane ring-pop! ((r (edit RingBuffer))) -> (Maybe Int))
```

If the buffer is empty, returns `None` and leaves it unchanged. Otherwise returns `Some` with the element at `head`, advances `head` by one modulo `capacity`, and decrements `count` under `edit`. Takes constant time; the popped slot is not cleared in the backing list.

## `ring-peek`

```crips
(cane ring-peek ((r (view RingBuffer))) -> (Maybe Int))
```

Returns `Some` with the element at `head` when the buffer is non-empty, or `None` when empty. Only views the buffer, does not mutate it, and takes constant time.

## `ring-size`

```crips
(cane ring-size ((r (view RingBuffer))) -> Int)
```

Returns the current `count` of live elements in the buffer. Only views the buffer.

## `ring-empty?`

```crips
(cane ring-empty? ((r (view RingBuffer))) -> Bool)
```

Returns `true` when `count` is `0` and `false` otherwise. Only views the buffer.

## `ring-full?`

```crips
(cane ring-full? ((r (view RingBuffer))) -> Bool)
```

Returns `true` when `count` is at least `capacity` and `false` otherwise. Only views the buffer; for a well-formed buffer this matches when `ring-push!` will reject the next value.
