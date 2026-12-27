# Prelude

Source: [`lib/Prelude.crips`](../../../lib/Prelude.crips) · [Reference index](../README.md)

Core prelude choices, the standard `Problem` error record, ownership contracts, cancellation tokens, and small outcome/optional predicates. The compiler automatically makes Prelude exports visible in every module, so they normally need no `use` declaration. Nothing here performs I/O or panics; cancellation is cooperative and observed only by code that queries a token or passes it to an API that does.

## Exports

`Outcome`, `Problem`, `Maybe`, `Ordering`, `Release`, `Copy`, `Iterator`, `Transfer`, `Share`, `Error-From`, `CancellationToken`, `Cancelled`, `token-new`, `cancel-new`, `token-cancel!`, `cancel-request!`, `token-cancelled?`, `cancel-requested?`, `is-ok`, `is-err`, `is-some`, `is-none`

## `Outcome`

```crips
(blueprint (Outcome T (E Problem)) (case Ok (value T)) (case Err (error E)))
```

Standard result choice with cases `Ok(value T)` and `Err(error E)`. The error type parameter defaults to `Problem` when omitted, so `Outcome Text` means success text or a `Problem` failure. Matching is exhaustive; there are no methods. The `?` operator unwraps `Ok` values and returns `Err` early in functions returning an `Outcome`.

## `Problem`

```crips
(blueprint Problem (code Text) (message Text) (context (List Text)))
```

Record describing a failure. `code` is a short category text: the built-in `problem` constructor sets `"problem"`, while runtime I/O and parsing failures commonly use `"error"`; it is not an enumerated type. `message` is the primary description. `context` is a list of additional text notes, initially empty; `problem` accepts optional extra arguments converted to text and stores them in `context`, and `with-context` appends one more text to a problem's existing context list in place and returns the same problem.

## `Maybe`

```crips
(blueprint (Maybe T) (case Some (value T)) (case None))
```

Optional choice with cases `Some(value T)` and `None`. It carries either one value or no value and is used by lookups, pops, and other operations that can find nothing. Matching is exhaustive.

## `Ordering`

```crips
(blueprint Ordering (case Less) (case Equal) (case Greater))
```

Three-case comparison choice with cases `Less`, `Equal`, and `Greater`, each carrying no fields.

## `Release`

```crips
(contract Release (cane release ((self (edit Self))) -> ()))
```

Contract with one required operation `release`, taking an `edit` receiver of `Self` and returning unit. An implementation supplies a mutating `release` method that frees or resets the receiver's resources. There is no default implementation and Prelude does not invoke it automatically; callers call `release` explicitly.

## `Copy`

```crips
(contract Copy)
```

Built-in marker contract with no required methods. Implementing `Copy` for a record or choice marks it copyable, so values can be copied instead of moved and remain usable after passing or assignment. The compiler rejects a `Copy` implementation whose record fields or choice variant fields are not themselves `Copy`. Primitive scalars, `Text`, views/edits, closures, and tasks are already `Copy`; lists are not.

## `Iterator`

```crips
(contract (Iterator T) (cane next ((self (edit Self))) -> (Maybe T)))
```

Generic contract for iterators producing `T`. Implementations must provide `next`, which takes an `edit` receiver and returns `(Maybe T)`: `Some` yields the next item and advances the iterator, while `None` signals exhaustion. The contract has no default method and Prelude provides no iterator implementations.

## `Transfer`

```crips
(contract Transfer)
```

Marker contract with no required operations. It declares that a type is intended to be transferable across ownership boundaries, but defines no methods, runtime behavior, or automatic invocation in this module.

## `Share`

```crips
(contract Share)
```

Marker contract with no required operations. It declares that a type is intended to be shareable, but defines no methods or runtime behavior in this module.

## `Error-From`

```crips
(contract (Error-From Target) (cane error-from ((self (take Self))) -> Target))
```

Generic conversion contract into error type `Target`, with one required operation `error-from` that consumes `Self` with `take` and returns `Target`. Prelude implements `(Error-From Problem)` for `Text`, yielding a `Problem` with code `"problem"`, the input text as `message`, and empty context, and for `Cancelled`, yielding a `Problem` with code `"problem"`, message `"cancelled"`, and empty context. The `?` operator currently only converts `Outcome ... Text` errors to `Problem` directly; use `error-from` explicitly for other conversions.

## `CancellationToken`

```crips
(blueprint CancellationToken)
```

Copyable opaque cancellation flag. All copies refer to the same underlying flag; once cancelled, it cannot be reset. The token does not observe or interrupt tasks, sockets, or I/O by itself—only code that queries the token or APIs that accept one react to it. Create tokens with `token-new` or `cancel-new`.

## `Cancelled`

```crips
(blueprint Cancelled)
```

Zero-field blueprint value representing cancellation as an error. It has no fields or cases, and `(Error-From Problem)` is implemented for it, converting a `Cancelled` value to a `Problem` whose message is `"cancelled"`.

## `token-new`

```crips
(cane token-new () -> CancellationToken)
```

Allocates and returns a new independent `CancellationToken` in the uncancelled state. The flag storage is atomic; this function cannot fail and performs no other side effects.

## `cancel-new`

```crips
(cane cancel-new () -> CancellationToken)
```

Alias of `token-new`: allocates and returns a new uncancelled `CancellationToken`.

## `token-cancel!`

```crips
(cane token-cancel! ((t (view CancellationToken))) -> Bool)
```

Atomically sets the token's cancelled flag and returns `true` only if this call changed it from uncancelled to cancelled; subsequent or concurrent calls return `false`. Cancellation is one-way and sticky, safe across copies and threads, and has no side effect on tasks or I/O other than making cooperating queries observe cancellation.

## `cancel-request!`

```crips
(cane cancel-request! ((t (view CancellationToken))) -> Bool)
```

Alias of `token-cancel!`: atomically requests cancellation and returns `true` if this call performed the uncancelled-to-cancelled transition, or `false` if already cancelled.

## `token-cancelled?`

```crips
(cane token-cancelled? ((t (view CancellationToken))) -> Bool)
```

Reads the token flag and returns `true` when cancellation has been requested, otherwise `false`. It has no side effects, never blocks, and sees updates made through any copy of the token.

## `cancel-requested?`

```crips
(cane cancel-requested? ((t (view CancellationToken))) -> Bool)
```

Alias of `token-cancelled?`: returns `true` when cancellation has been requested on the token and `false` otherwise.

## `is-ok`

```crips
(cane (is-ok T E) ((o (view (Outcome T E)))) -> Bool)
```

Returns `true` when the viewed `Outcome` is `Ok` and `false` when it is `Err`. The value is only viewed and the payload is neither consumed nor inspected.

## `is-err`

```crips
(cane (is-err T E) ((o (view (Outcome T E)))) -> Bool)
```

Returns `true` when the viewed `Outcome` is `Err` and `false` when it is `Ok`. The payload is not consumed or inspected.

## `is-some`

```crips
(cane (is-some T) ((o (view (Maybe T)))) -> Bool)
```

Returns `true` when the viewed `Maybe` is `Some` and `false` when it is `None`. The contained value is not consumed or inspected.

## `is-none`

```crips
(cane (is-none T) ((o (view (Maybe T)))) -> Bool)
```

Returns `true` when the viewed `Maybe` is `None` and `false` when it is `Some`. The contained value is not consumed or inspected.
