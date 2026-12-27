# SmartPointers

Source: [`lib/SmartPointers.crips`](../../../lib/SmartPointers.crips) · [Reference index](../README.md)

Heap-backed mutable storage, borrow-tracked cells, reference-counted handles, weak references, and dynamic integer arenas. All handles are copyable wrappers around runtime pointers; copying a handle shares the underlying storage rather than duplicating it. Ordinary `Copy` handling of `RcInt`, `ArcInt`, or `WeakInt` does not adjust counters—only the explicit clone and downgrade operations increment them, and only the drop operations decrement them. There are no destructors or general free operations: `rc-drop!`, `arc-drop!`, and `weak-drop!` only update counters, and cleared arenas retain their allocated capacity. `CellInt`, `RefCellInt`, and `ArenaInt` are not synchronized and must not be mutated concurrently without external synchronization. `RcInt` and `ArcInt` use the same shared-allocation runtime implementation in this version; their difference is naming only.

## Exports

`CellInt`, `RefCellInt`, `RcInt`, `ArcInt`, `WeakInt`, `ArenaInt`, `cell-new`, `cell-get`, `cell-set!`, `refcell-new`, `refcell-get`, `refcell-set!`, `refcell-borrow-read!`, `refcell-borrow-write!`, `refcell-release-read!`, `refcell-release-write!`, `rc-new`, `rc-clone`, `rc-get`, `rc-strong-count`, `rc-drop!`, `arc-new`, `arc-clone`, `arc-get`, `arc-strong-count`, `arc-drop!`, `weak-downgrade-rc`, `weak-downgrade-arc`, `weak-upgrade-rc`, `weak-upgrade-arc`, `weak-upgrade-int`, `weak-count`, `weak-live?`, `weak-drop!`, `arena-new`, `arena-push!`, `arena-get`, `arena-set!`, `arena-len`, `arena-clear!`

## `CellInt`

```crips
(blueprint CellInt (handle Int))
```

Copyable handle to a heap cell holding one `Int`. Copies share the same mutable storage, and access is unsynchronized.

## `RefCellInt`

```crips
(blueprint RefCellInt (handle Int))
```

Copyable handle holding one `Int` value plus a borrow counter. The borrow counter is a logical flag scheme (`-1` for an active write borrow, positive for the number of active read borrows), not an operating-system lock and not atomic.

## `RcInt`

```crips
(blueprint RcInt (handle Int))
```

Copyable handle to a shared integer allocation with strong and weak reference counters. It is created by `rc-new`; cloning increments the strong count, and all clones refer to the same value.

## `ArcInt`

```crips
(blueprint ArcInt (handle Int))
```

Copyable handle to the same shared integer allocation type used by `RcInt`. Its operations mirror `rc-*`; strong and weak counter updates use locked atomic instructions in the runtime, but the implementation is otherwise identical to `RcInt`.

## `WeakInt`

```crips
(blueprint WeakInt (handle Int))
```

Copyable handle referring to a shared allocation's weak reference count. Weak handles do not own a strong reference. They are produced by `weak-downgrade-rc` or `weak-downgrade-arc` and can be upgraded, counted, checked for liveness, or dropped.

## `ArenaInt`

```crips
(blueprint ArenaInt (handle Int))
```

Copyable handle to a growable, zero-based array of `Int` values backed by the runtime list layout. Mutating operations modify the shared backing storage even though their parameters are borrowed views; there is no synchronization.

## `cell-new`

```crips
(cane cell-new ((v Int)) -> CellInt)
```

Allocates a cell containing `v` and returns its handle.

## `cell-get`

```crips
(cane cell-get ((c (view CellInt))) -> Int)
```

Returns the current value stored in the cell. It performs no borrowing or borrow-state check.

## `cell-set!`

```crips
(cane cell-set! ((c (view CellInt)) (v Int)) -> Bool)
```

Overwrites the stored value with `v` and returns `true`. It always succeeds, does not return the old value, and ignores any borrow state.

## `refcell-new`

```crips
(cane refcell-new ((v Int)) -> RefCellInt)
```

Allocates a reference-tracked cell containing `v` with borrow state zero and returns its handle.

## `refcell-get`

```crips
(cane refcell-get ((c (view RefCellInt))) -> Int)
```

Returns the current stored value. It does not check or consume a borrow state, so it can be called while a write borrow is logically active.

## `refcell-set!`

```crips
(cane refcell-set! ((c (view RefCellInt)) (v Int)) -> Bool)
```

Overwrites the stored value with `v` and returns `true`. It always succeeds and does not check the borrow state.

## `refcell-borrow-read!`

```crips
(cane refcell-borrow-read! ((c (view RefCellInt))) -> Bool)
```

Attempts to take a shared read borrow. If the borrow state is non-negative (initially zero), increments the read-borrow count and returns `true`; if a write borrow is active (`-1`), returns `false` and changes nothing. Multiple read borrows may coexist.

## `refcell-borrow-write!`

```crips
(cane refcell-borrow-write! ((c (view RefCellInt))) -> Bool)
```

Attempts to take an exclusive write borrow. Succeeds and returns `true` only when the borrow state is exactly zero, setting it to `-1`. Returns `false` if any read or write borrow is already active. It does not track which caller owns the borrow.

## `refcell-release-read!`

```crips
(cane refcell-release-read! ((c (view RefCellInt))) -> Bool)
```

Releases one shared read borrow. If the borrow state is positive, decrements it and returns `true`; otherwise (zero or write-borrowed) returns `false` and leaves the state unchanged. It does not verify which caller took the borrow.

## `refcell-release-write!`

```crips
(cane refcell-release-write! ((c (view RefCellInt))) -> Bool)
```

Releases an exclusive write borrow. If the borrow state is `-1`, resets it to zero and returns `true`; otherwise returns `false` and leaves the state unchanged. It does not verify ownership.

## `rc-new`

```crips
(cane rc-new ((v Int)) -> RcInt)
```

Allocates a shared integer with value `v`, strong count `1`, and weak count `0`, and returns its `RcInt` handle.

## `rc-clone`

```crips
(cane rc-clone ((r (view RcInt))) -> RcInt)
```

Atomically increments the shared allocation's strong count and returns another `RcInt` handle referring to the same allocation. It does not copy the stored value.

## `rc-get`

```crips
(cane rc-get ((r (view RcInt))) -> Int)
```

Returns the integer stored in the shared allocation. It does not check whether a strong reference remains, so it can still read after the strong count reaches zero.

## `rc-strong-count`

```crips
(cane rc-strong-count ((r (view RcInt))) -> Int)
```

Returns the current strong reference count. The read is a plain load, and the count can be decremented by `rc-drop!` or incremented by `rc-clone`.

## `rc-drop!`

```crips
(cane rc-drop! ((r (view RcInt))) -> Bool)
```

Atomically decrements the strong reference count and returns `true` if at least one strong reference remains, or `false` if the count reached zero or was already non-positive. It does not free the allocation; the stored value remains readable through any remaining handle. Each `rc-new`/`rc-clone` increment must be balanced, and calling it with no live strong reference underflows the count.

## `arc-new`

```crips
(cane arc-new ((v Int)) -> ArcInt)
```

Allocates a shared integer with value `v`, strong count `1`, and weak count `0`, and returns its `ArcInt` handle. It uses the same shared allocation as `rc-new`.

## `arc-clone`

```crips
(cane arc-clone ((a (view ArcInt))) -> ArcInt)
```

Atomically increments the shared allocation's strong count and returns another `ArcInt` handle to the same allocation. It does not copy the value.

## `arc-get`

```crips
(cane arc-get ((a (view ArcInt))) -> Int)
```

Returns the integer stored in the shared allocation without checking whether any strong reference remains.

## `arc-strong-count`

```crips
(cane arc-strong-count ((a (view ArcInt))) -> Int)
```

Returns the current strong reference count as a plain load.

## `arc-drop!`

```crips
(cane arc-drop! ((a (view ArcInt))) -> Bool)
```

Atomically decrements the strong reference count and returns `true` if at least one strong reference remains, or `false` if the decrement brings the count to zero or the count was already non-positive. It does not free the allocation; the value remains readable. Unbalanced drops underflow the count.

## `weak-downgrade-rc`

```crips
(cane weak-downgrade-rc ((r (view RcInt))) -> WeakInt)
```

Atomically increments the weak count on the allocation referred to by `r` and returns a `WeakInt` handle sharing that allocation. It does not change the strong count and does not consume `r`; each downgrade adds a weak reference that should later be released with `weak-drop!`.

## `weak-downgrade-arc`

```crips
(cane weak-downgrade-arc ((a (view ArcInt))) -> WeakInt)
```

Atomically increments the weak count on the allocation referred to by `a` and returns a `WeakInt` handle to the same allocation. It leaves the strong count unchanged and does not consume `a`.

## `weak-upgrade-rc`

```crips
(cane weak-upgrade-rc ((w (view WeakInt))) -> RcInt)
```

If the strong count is greater than zero, atomically increments it and returns an `RcInt` handle to the same allocation; otherwise returns an `RcInt` wrapping a null (`0`) handle. It does not check whether the weak count is still positive, so it can upgrade even after `weak-drop!` as long as a strong reference remains. The liveness check and increment are separate operations, so concurrent final strong drops can race with an upgrade; callers must not treat the returned null handle as usable.

## `weak-upgrade-arc`

```crips
(cane weak-upgrade-arc ((w (view WeakInt))) -> ArcInt)
```

Same behavior as `weak-upgrade-rc`: if the strong count is greater than zero, atomically increments it and returns an `ArcInt` handle to the allocation; otherwise returns an `ArcInt` wrapping `0`. It ignores the weak count and has the same concurrent-drop race.

## `weak-upgrade-int`

```crips
(cane weak-upgrade-int ((w (view WeakInt))) -> Int)
```

Attempts to upgrade the weak reference and returns the result directly as an integer. If the strong count is greater than zero, it atomically increments the strong count and returns the upgraded shared allocation handle as a non-zero integer (not the stored payload value); if no strong reference remains, it returns `0`. The returned strong-reference increment has no accompanying `RcInt`/`ArcInt` wrapper in this API, and the check/increment race described for `weak-upgrade-rc` applies.

## `weak-count`

```crips
(cane weak-count ((w (view WeakInt))) -> Int)
```

Returns the current weak reference count as a plain load.

## `weak-live?`

```crips
(cane weak-live? ((w (view WeakInt))) -> Bool)
```

Returns `true` only when both the strong count and the weak count are greater than zero; otherwise returns `false`. If the weak count has been dropped to zero, it returns `false` even if strong references remain. Both reads are plain loads.

## `weak-drop!`

```crips
(cane weak-drop! ((w (view WeakInt))) -> Bool)
```

Atomically decrements the weak reference count and returns `true` if at least one weak reference remains, or `false` if the count reached zero or was already non-positive. It does not affect the strong count or free the allocation. Unbalanced drops underflow the weak count.

## `arena-new`

```crips
(cane arena-new () -> ArenaInt)
```

Creates an empty growable `ArenaInt` and returns its handle.

## `arena-push!`

```crips
(cane arena-push! ((a (view ArenaInt)) (v Int)) -> Int)
```

Appends `v` to the arena, growing the backing storage as needed, and returns the zero-based index where the value was stored (the previous length). The backing array grows from capacity 8 by doubling. It never fails.

## `arena-get`

```crips
(cane arena-get ((a (view ArenaInt)) (idx Int)) -> Int)
```

Returns the value at zero-based index `idx`. Under hardened builds an out-of-range index triggers a bounds panic; the non-hardened runtime performs unchecked memory access. Negative indices are also out of range.

## `arena-set!`

```crips
(cane arena-set! ((a (view ArenaInt)) (idx Int) (v Int)) -> Bool)
```

Replaces the value at zero-based index `idx` with `v` and returns `true` on success. Out-of-range indices follow the same hardened-panic versus unchecked behavior as `arena-get`. There is no `false` result for an invalid index in the non-panicking path.

## `arena-len`

```crips
(cane arena-len ((a (view ArenaInt))) -> Int)
```

Returns the number of elements currently in the arena.

## `arena-clear!`

```crips
(cane arena-clear! ((a (view ArenaInt))) -> Bool)
```

Sets the arena length to zero, retaining the allocated backing capacity for reuse, and returns `true`. Previously stored values are logically removed but their slots are not zeroed; subsequent pushes overwrite slots from index zero.
