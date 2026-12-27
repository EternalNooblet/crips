# Memory Safety Plan

## Goal

Make the website "Memory safe" section true in every normal build:

- Safe code has no null references.
- Bounds, overflow, division by zero, shift range, and allocation exhaustion are checked by default.
- Compile-time checks reject provable violations; runtime traps cover values that cannot be proven statically.
- Territories track ownership, lifetimes, views, edits, and aliasing at compile time across the whole language.
- Memory is reclaimed deterministically through territories and ownership, with no tracing GC and no GC pauses.
- `unsafe` is an enforced boundary, not a comment or convention.

The website section has already been updated to this target behavior.

## 1. Default-On Safety

- Remove the split between normal builds and the optional hardened mode. Every build mode uses the same safety rules.
- Enable runtime checks by default for list and text indexing, slicing, arithmetic overflow and underflow, division and modulo by zero, shift counts, and allocation failure.
- Add compile-time proof passes for constants, ranges, loop bounds, and flow-sensitive conditions. Reject provable violations at compile time and remove runtime checks only when the proof holds.
- Insert runtime traps for all remaining unproven cases. No normal path may skip a check.
- Remove public unchecked arithmetic operations, or move them behind the enforced unsafe boundary.
- Enforce `unsafe`: low-level primitives, raw handles, and unchecked operations are only legal inside explicit unsafe regions. Safe code cannot call them directly.
- Close null-producing paths in safe APIs:
  - Popping an empty list must not return a raw zero for a reference-like element type. It must trap or return an explicit optional result.
  - Failed weak upgrades must return an explicit optional result, never a usable zero handle.
  - Runtime primitives must not produce zero-valued records, lists, text, closures, or tasks that safe code can use as values.

## 2. Territories

Define a territory as the scope or explicit block that owns a value and bounds its views and edits.

- Every value belongs to one territory.
- Ownership moves between variables and territories; `take` transfers ownership explicitly.
- Views are read-only borrows tied to their source territory.
- Edits are exclusive mutable borrows tied to their source territory.
- Multiple live views are allowed; an edit conflicts with any live view; two live edits conflict.
- Mutation through a view is rejected, including through builtins such as list mutation and clearing operations.
- A view or edit cannot outlive its territory or escape through a return value, record field, list, closure, branch, loop, match arm, or stored closure.
- Borrow and ownership rules apply uniformly through records, fields, lists, closures, generics, contracts, branches, loops, matches, and builtins.
- Replace the separate partial origin and liveness passes with one coherent territory and borrow checker, or extend them until the same rules are enforced everywhere.
- Diagnostics must name the territory, the conflicting borrow, and the rejected escape or mutation.

## 3. Deterministic Memory Without GC

- Territories own their allocations. Ending a territory reclaims its allocations as a unit.
- Owners that outlive their scope are released by deterministic drop at known points.
- No tracing collector is added, and no GC pauses are introduced.
- Shared ownership primitives release memory when the final strong owner is dropped.
- Allocation failure is checked and reported; the allocator must never return a pointer past the end of the heap.
- Long-running programs must reach stable memory use when short-lived values leave scope. Unbounded growth is a defect.
- Remove the current never-free bump arena as the only memory strategy. Keep bump allocation only inside a territory that reclaims its memory as a unit.

## 4. Migration and Implementation Order

1. Specify territory, borrow, move, drop, and unsafe rules and add conformance tests.
2. Enforce the unsafe boundary and remove safe access to unchecked operations.
3. Close null-producing API paths.
4. Make bounds, arithmetic, shift, division, and allocation checks default; add compile-time proof and rejection.
5. Implement territory checking across expressions and builtins.
6. Implement territory-scoped reclamation and deterministic drops; add allocation failure checks.
7. Migrate libraries, apps, examples, tools, and tests to satisfy the enforced rules.
8. Remove the hardened-only mode split and update CLI help and docs.

## 5. Verification

- Rejection tests for null paths, unchecked bypasses, view mutation, conflicting borrows, stored-view escapes, closure escapes, and use after move.
- Default-build runtime tests for bounds, overflow, division by zero, shift range, and allocation failure.
- Long-running allocation tests proving memory stabilizes after scopes and territories end.
- Tests for deterministic drop and shared-ownership release.
- Fuzz and conformance runs with safety enabled only.
- Existing good tests, examples, apps, and libraries compile and pass under the default build.

## Acceptance

The plan is complete when, in every normal build:

- the four website claims are true without a special mode;
- compile-time rules and runtime guards match the website wording;
- territories exist as real checked language rules;
- deterministic reclamation replaces leak-only allocation;
- and the test suite proves each claim.
