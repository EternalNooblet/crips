# Graph

Source: [`lib/Graph.crips`](../../../lib/Graph.crips) · [Reference index](../README.md)

Directed unweighted graph helpers backed by an adjacency list in the `Graph` blueprint. Vertices are numbered `0..size-1`, and each adjacency row lists outgoing neighbor vertex indices; edges may be duplicated and self-loops are allowed. Construction, mutation, and traversals are synchronous with no global state, weights, or internal synchronization. Mutators require `edit` access and replace the adjacency rows; queries and traversals take `view` and never modify the graph. All traversal and analysis functions ignore stored neighbor indices outside `0..size-1`.

## Exports

`Graph`, `graph-new`, `graph-add-edge`, `graph-add-undirected`, `graph-has-edge?`, `bfs-order`, `dfs-order`, `connected?`, `topo-sort`

## `Graph`

```crips
(blueprint Graph (size Int) (adj (List (List Int))))
```

Blueprint with fields `size Int` and `adj (List (List Int))`. `size` is the number of vertices, numbered `0` through `size - 1`; `adj` is the parallel outer list of neighbor rows, where row `u` lists the target vertex indices of outgoing edges from `u`. It is normally created with `graph-new`, which produces one empty row per vertex, and mutated through the graph helpers. The blueprint has no methods, synchronization, or automatic deduplication.

## `graph-new`

```crips
(cane graph-new ((n Int)) -> Graph)
```

Returns a new `Graph` with `size = n` when `n >= 0` and `size = 0` when `n < 0`, containing `size` empty adjacency rows and no edges. Negative sizes are silently clamped to zero. No I/O, validation beyond that clamp, or failure mode; allocation is proportional to `n`.

## `graph-add-edge`

```crips
(cane graph-add-edge ((g (edit Graph)) (u Int) (v Int)) -> ())
```

Adds the directed edge `u -> v` to the editable graph by appending `v` to row `u` in a copied adjacency list and replacing `g.adj`. Both endpoints must lie in `0..size-1`; if either is out of range, the call silently does nothing and returns unit without an error. Duplicate edges are not checked or removed, and self-loops (`u == v`) are allowed. Requires `edit` access; no synchronization is provided.

## `graph-add-undirected`

```crips
(cane graph-add-undirected ((g (edit Graph)) (u Int) (v Int)) -> ())
```

Adds both directed edges `u -> v` and `v -> u` by calling `graph-add-edge` twice on the editable graph. If either endpoint is out of range, both additions are silently skipped. Existing duplicates are retained, and a self-loop (`u == v`) appends the neighbor twice because both calls target the same row. Returns unit with no error; requires `edit` access and has no internal synchronization.

## `graph-has-edge?`

```crips
(cane graph-has-edge? ((g (view Graph)) (u Int) (v Int)) -> Bool)
```

Returns `true` when `u` and `v` are both in `0..size-1` and row `u` contains `v`, otherwise `false`. Out-of-range endpoints immediately return `false`, and missing edges return `false`; the scan is linear in the degree of `u`. The graph is only viewed, so no mutation, side effects, or errors occur.

## `bfs-order`

```crips
(cane bfs-order ((g (view Graph)) (start Int)) -> (List Int))
```

Returns the breadth-first traversal order starting at `start`, following outgoing adjacency entries as directed edges. If `start < 0` or `start >= size`, returns an empty list. The start vertex is visited first, neighbors are scanned in stored row order, and each reachable vertex is emitted once in dequeue/discovery order; out-of-range neighbor indices are ignored and unreachable vertices are omitted. The traversal uses a local visited list and queue, only views the graph, and has no error return.

## `dfs-order`

```crips
(cane dfs-order ((g (view Graph)) (start Int)) -> (List Int))
```

Returns the depth-first preorder starting at `start`, following outgoing adjacency entries as directed edges. If `start` is outside `0..size-1`, returns an empty list. An iterative stack marks a vertex visited when popped, appends it to the output, then pushes its valid unvisited neighbors in reverse row order so lower-indexed row entries are explored first; duplicate stack entries are skipped when popped, each reachable vertex appears once, and unreachable vertices are omitted. The graph is only viewed; no mutation or errors occur.

## `connected?`

```crips
(cane connected? ((g (view Graph))) -> Bool)
```

Returns `true` for a graph with `size <= 1` (including an empty graph). Otherwise returns `true` when every vertex is reachable from vertex `0` after treating stored edges as undirected (weak connectivity), computed by repeatedly propagating visited marks both forward and backward across rows until no new vertex is reached. Out-of-range neighbor indices are ignored. The graph is only viewed and the call has no side effects or error return.

## `topo-sort`

```crips
(cane topo-sort ((g (view Graph))) -> (Outcome (List Int) Problem))
```

Computes a topological ordering of the directed graph using Kahn's algorithm and returns `Ok order` containing every vertex `0..size-1` exactly once, with every valid stored edge `u -> v` ordered so `u` appears before `v`. Zero-indegree vertices are initially queued in ascending index order, and subsequent ready vertices enter the queue in stored adjacency order, giving a deterministic result for a given adjacency list; duplicate edges are counted and decremented consistently, and out-of-range neighbor indices are ignored. An empty graph returns `Ok` of an empty list. If a cycle (including a self-loop) prevents ordering all vertices, returns `Err` with a `Problem` whose code is `"problem"`, message is `"graph has a cycle"`, and context is empty. The graph is only viewed; no mutation or panic occurs.
