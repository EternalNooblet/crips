# Allocator

Source: [`lib/Allocator.crips`](../../../lib/Allocator.crips) · [Reference index](../README.md)

Bump-style integer storage built on `SmartPointers` arenas, plus the `Allocator` contract it implements.

## Exports

`Allocator`, `BumpArena`, `BumpList`, `bump-new`, `bump-capacity`, `arena-get-int`, `arena-set-int!`, `bump-list-new`, `bump-list-push!`, `bump-list-get`, `bump-list-len`, `bump-list-clear!`

## `Allocator`

```crips
(contract Allocator (cane alloc-int ((self (view Self)) (value Int)) -> Int) (cane alloc-count ((self (view Self))) -> Int) (cane alloc-reset! ((self (view Self))) -> Bool))
```

Contract for value allocators. Implementations provide `alloc-int`, `alloc-count`, and `alloc-reset!` for storing integers and reporting or resetting the number of entries.

## `BumpArena`

```crips
(blueprint BumpArena (arena ArenaInt))
```

Copyable arena wrapper around an `ArenaInt`. Values are appended through `alloc-int` and addressed by zero-based index.

## `BumpList`

```crips
(blueprint BumpList (arena BumpArena))
```

Copyable dynamic list of integers. The wrapper holds a `BumpArena`; mutation operations take `edit` access to the wrapper.

## `bump-new`

```crips
(cane bump-new () -> BumpArena)
```

Creates an empty `BumpArena`.

## `bump-capacity`

```crips
(cane bump-capacity () -> Int)
```

Returns the bump capacity constant, currently `64`.

## `arena-get-int`

```crips
(cane arena-get-int ((a (view BumpArena)) (idx Int)) -> Int)
```

Returns the integer at zero-based index `idx`. Out-of-range access is rejected by the underlying arena.

## `arena-set-int!`

```crips
(cane arena-set-int! ((a (view BumpArena)) (idx Int) (v Int)) -> Bool)
```

Replaces the integer at zero-based index `idx` with `v` and returns whether the write succeeded.

## `bump-list-new`

```crips
(cane bump-list-new () -> BumpList)
```

Creates an empty `BumpList`.

## `bump-list-push!`

```crips
(cane bump-list-push! ((self (edit BumpList)) (value Int)) -> Int)
```

Appends `value` to the list, growing it as needed, and returns its new zero-based index.

## `bump-list-get`

```crips
(cane bump-list-get ((self (view BumpList)) (idx Int)) -> Int)
```

Returns the integer at zero-based index `idx`.

## `bump-list-len`

```crips
(cane bump-list-len ((self (view BumpList))) -> Int)
```

Returns the number of integers currently stored in the list.

## `bump-list-clear!`

```crips
(cane bump-list-clear! ((self (edit BumpList))) -> Bool)
```

Removes all integers from the list and returns whether the reset succeeded.
