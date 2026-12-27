# Ownership and borrowing

Crips enforces ownership, moves, `take` transfers, `view` borrows, and `edit`
borrows at compile time. The checks are flow-sensitive across branches, loops,
matches, closures, records, choices, lists, and calls.

## Copy and move

See [Types](types.md#copy-versus-move-types) for the Copy classification.
In short, scalars/`Text`/`Char`/`Cane`/`Task`/`view`/`edit` and
`(implement Copy ...)` blueprints are Copy; lists and ordinary records/choices
are non-Copy and move.

A non-Copy value is **moved** when it flows into a consuming position:

- `(let y x)` / `(var y x)` where `x` is a non-Copy variable;
- `(put! target x)` where `x` is a non-Copy variable different from target;
- an argument passed to a `(take T)` parameter (and any owned parameter; for
  non-Copy types `take` is the explicit owned mode);
- a constructor field argument for a non-Copy field type;
- a value added by `(list ...)`, `(push! xs x)`, or `(set-at! xs i x)` where
  the value's type is non-Copy;
- an edit/assignment RHS consumed as above.

Rules after a move:

- Reusing a moved variable (reading it in an expression, passing it, calling
  `get` on it, etc.) is a compile-time error ("use of moved value").
- Moving the same variable twice is rejected.
- Passing a `view`/`edit` of a non-Copy value to a `take`/owned parameter is
  rejected ("cannot pass a view to a take/owned parameter"). A Copy inner
  value through a view can be read value.
- Flow is tracked per branch: if one branch moves a variable and the other
  branch diverges (`return`/`panic`/`break`/`continue`), the value is still
  considered available on the normal path. If both branches fall through, a
  variable moved in either branch is moved after the `if`/`match` unless
  reinitialized. Guards in `match` cannot move values.
- In loops, move state is iterated to a fixed point. A variable moved in a loop
  body must be reassigned/reinitialized (`put! t (Token ...)`) before a normal
  back-edge or `continue`; otherwise later reads/iterations are rejected.
  Early `break`/`return`/`panic`/`continue` paths are handled precisely.
- `(put! x new-value)` clears `x`'s moved state after evaluating the RHS;
  `put!` on a moved variable reinitializes it and is allowed.
- Moving a variable inside `while`/`for` body requires reinit on all continuing
  paths; nested loops are tracked separately.
- A pattern match arm moving a variable affects the merge after the match just
  like branch merging; pattern bindings themselves are new immutable locals.

## `take`

`(take T)` is primarily a parameter mode:

```crips
(cane consume ((t (take Token))) -> Int
  (get t id))
```

- It transfers ownership of the argument from the caller to the parameter.
  Passing a non-Copy variable to it moves the caller's variable; a temporary
  rvalue is consumed directly.
- Inside the function the parameter is an owned immutable binding: it can be
  read, moved onward once to another `take` call/constructor/list, and
  captured; a second use after moving it is rejected. It cannot be reassigned
  with `put!` (unless it was declared as an edit instead).
- A view of a non-Copy value cannot be passed to `take`; a view of a Copy value
  (e.g. `Text`) is dereferenced and copied.
- Returning a view derived from a `take` parameter is rejected (cannot escape
  a view of taken data).
- In non-parameter type positions the type resolver unwraps `(take T)` to `T`;
  it does not create a distinct owned type. Use it in parameter lists to mark
  ownership transfer.

## `view`

`(view T)` is a read-only borrow of a place or value:

- `get`, comparisons, arithmetic, list/text read builtins, and contract
  methods accepting views accept views (many operations automatically
  dereference a view).
- A view cannot be used as a `put!` target; `put!` requires a mutable place.
- Passing a place to a `(view T)` parameter creates a view automatically.
  Rvalues may also be passed to view parameters (temporarily stored).
- A view itself is Copy and can be copied into another binding or container;
  its borrow origins are propagated to the copy. Multi-step aliases and
  containers holding views retain origins.
- Multiple read-only views of the same owner may coexist.
- A view parameter is the only source from which a function may return a view.
  If a function returns `(view T)`, the returned value's origin must trace back
  to one of its `(view ...)` parameters (directly, through helpers, or through
  closures). Returning a view derived from a local, owned/taken parameter,
  edit parameter, or another local source is rejected ("view escapes its
  region"). Returning a view derived from a `take` or `edit` parameter is
  rejected specifically.
- If a view originates from a parameter, the call result's origin is propagated
  to the corresponding argument at the call site; this is how chained helper
  calls (`(view-of (view-of p))`) keep the original owner tracked.

## `edit`

`(edit T)` is a mutable/exclusive borrow:

- An `edit` parameter is mutable inside the function (`put!` on it or its
  fields works). It requires a mutable place at the call site: a `var` binding,
  another `edit` parameter, or a field path rooted at a mutable place.
  Passing an immutable `let` binding or a `view` where an edit of a non-Copy
  value is required is rejected.
- An edit borrows its source variable; passing a variable to an edit parameter
  does not move it.
- `edit`s are Copy handles but carry origins; storing/copying them does not
  detach the borrow.
- Returning an `edit` (or a view derived from an edit parameter) is rejected;
  edits cannot escape their function.
- `edit` of a Copy type remains a mutable borrow (unlike `view` of Copy which
  degrades to by-value).

## Borrow conflicts and liveness

Borrow checking is **last-use based** (non-lexical lifetimes): a borrow is
considered live only where it is used later, not merely because its binding is
still in lexical scope.

- Writing a variable with `put!`, writing one of its fields, and passing it to
  an `edit` parameter are checked against live views/borrows of that owner.
  If any other live value's origins include the target, the write/edit is
  rejected ("cannot ... while a live view or borrow of it exists").
- Writing the owner after the last use of a view is allowed (see
  `nll_view_demo.crips`: mutate after reading `v`).
- A write while a view is used later is rejected, including when the view was
  copied, stored in a record/list, captured by a closure, or propagated
  through a helper call or conditional.
- Liveness is computed flow-sensitively through branches, matches, loops,
  `return`/`break`/`continue`/`panic`, and closures; loops iterate to a fixed
  point.
- Passing a mutable place to an edit parameter is rejected if a live view of
  that place remains live after the call (or if the view is used later).
- A write or edit call is checked against views/borrows that are live after
  the write/call expression (liveness follows later uses through branches and
  loops); mutation through an edit while a live view remains live is rejected.
- Views of values stored in a record/choice/list/closure retain the origin of
  the source; mutating the source while that container/view remains live
  conflicts (tested by `bad_view_stored_field.crips`,
  `bad_view_closure_stored_conflict.crips`, etc.).
- Conditional return-origin mismatches are rejected: a branch returning a view
  of a local while another returns a parameter view fails the escape check
  (`bad_view_region_mismatch.crips`).

## Runtime memory behavior

Ownership and borrow rules are compile-time only. The current runtime uses a
monotonic/bump allocator for heap objects; there is no garbage collector and
no implemented automatic drop/deterministic reclamation. The Prelude
`Release` contract is a declaration only and is not automatically invoked by
the compiler. Do not rely on values being freed at scope exit.

## Known checker limits

- `(unsafe expr)` is currently a no-op wrapper and does not bypass or enforce
  ownership rules.
- List mutation builtins (`push!`, `pop!`, `clear!`, `set-at!`) accept a list
  expression after dereferencing a view/edit; the current checker does not
  separately require the underlying list place to be a mutable binding for
  those builtins. Treat views as read-only and mutate lists through `var`/edit
  bindings.
- `pop!` on an empty list returns zero rather than trapping or returning an
  optional result.
- A `for` iteration pattern that fails to match an element stops iteration
  early (see [Control flow](control-flow.md)).
