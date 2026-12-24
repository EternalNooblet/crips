# crips One-Hour Learnability Gate

**Status:** protocol, task, reference solution, diagnostic expectations, and
machine-checked fixture are complete. **No human participant session has been
conducted yet**, so no learnability pass claim is made. The one-hour gate is a
release acceptance criterion from `docs/plans/crips-language-plan.md` §14.3;
this document makes it repeatable and fixes the task/rubric before testing.

## 1. Gate Statement

A Python programmer with no prior Scheme experience can write, run, and test a
small record-and-choice program within one hour, using only `docs/GUIDE.md`, the
canonical formatter, `crips check`/`run`/`test`, and compiler diagnostics. The
task uses the beginner subset: `let`, `var`, `if`, `match`, records, choices,
canes, `Outcome`, and tasks are available but not required. Generics, contracts,
macros, unsafe, and FFI are not needed.

## 2. Participant and Environment

- **Eligibility:** at least six months of practical Python; no Scheme,
  S-expression, Rust, or prior crips experience. Screen-share and think-aloud
  are optional; the observer records timestamps silently.
- **Materials:** repository checkout with a built compiler
  (`compiler/target/debug/crips`), `docs/GUIDE.md`, and the task brief in §4.
  The participant does **not** see the reference solution, rubric details, or
  `tests/learnability/` fixtures before the timer ends.
- **Workspace:** use a repo-local directory, e.g.
  `tests/learnability/session-<date>/` (do not use `/tmp`). Start from an empty
  directory containing only the task brief. Keep all generated files there.
- **Tooling allowed:** `crips check`, `crips run --interp`, `crips test`,
  `crips fmt`, and `docs/GUIDE.md`. No internet, AI assistants, or other users'
  code. The facilitator may clarify the task statement only (max one
  clarification for a pass; record any extra).
- **Timer:** 60:00 wall clock starts when the task brief is handed over. At
  60:00 stop and evaluate the file on disk.

## 3. Protocol (60-minute session)

| Time | Activity | Observer records |
|---|---|---|
| 0:00–0:05 | Read task and GUIDE quick start; verify `crips check` on a starter hello file; create target file | Start time, any confusion locating commands |
| 0:05–0:15 | Define `Book` record and `ShelfStatus` choice blueprints; construct `Book`, run `crips check` | First successful `check` time |
| 0:15–0:25 | Implement `borrow` with `edit` parameter, `put!` field mutation, `Outcome`, `problem` | First successful run of `borrow` (test or main) |
| 0:25–0:35 | Implement `status` and exhaustive `match` in `describe`; use diagnostic if non-exhaustive | First successful exhaustive match |
| 0:35–0:45 | Implement `main` with three borrow calls and `(test ...)`; run `crips test` | First passing test time |
| 0:45–0:52 | Run `crips fmt --check` then format; intentionally exercise at least one diagnostic if not already | Diagnostic recoveries, formatter use |
| 0:52–0:60 | Final verification: exact output, both tests/check green, copy final file path | End time, # clarifications, # interventions |

Facilitator interventions allowed for a *pass*: none on language syntax; one
task clarification maximum. An observer may rescue a participant after 20
minutes on the same error only as a **non-pass** practice session and must mark
it "assisted".

## 4. Task Brief

> **Library Desk (60 minutes)**
>
> Write a single crips file `library.crips` that models a tiny lending desk:
>
> 1. A record `Book` with fields `title` of type `Text` and `copies` of type
>    `Int`.
> 2. A choice `ShelfStatus` with cases `InStock (copies Int)` and
>    `OutOfStock (title Text)`.
> 3. A cane `borrow` taking a mutable book `(b (edit Book))` and returning
>    `(Outcome Int)` (the error type defaults to `Problem`). If `copies > 0`, it
>    decrements `copies` with `put!` and returns `(Ok remaining)`. Otherwise it
>    returns `(Err (problem "out of stock" title))`.
> 4. A cane `status` taking `(b (view Book))` and returning `ShelfStatus`:
>    `InStock copies` when copies > 0, otherwise `OutOfStock title`.
> 5. A cane `describe` taking a view of `ShelfStatus` and returning `Text`:
>    `"in stock: N"` or `"out of stock: TITLE"` using an exhaustive `match`.
> 6. A cane `main` starting with `(var book (Book "crips" 2))`, attempting to
>    borrow three times. After the first borrow print the status with `describe`.
>    Each borrow prints either `borrowed, N left` or `error: MESSAGE`.
> 7. One `(test "borrow until out of stock" ...)` that borrows a one-copy book
>    until it fails and asserts the remaining count, the error message
>    `"out of stock"`, and the final `OutOfStock` status.
>
> Use only safe language features (no `unsafe`, FFI, macros, or generics).
> The file must pass `crips check`, `crips test`, produce the expected `main`
> output in §6, and be accepted by `crips fmt --check`.

## 5. Complete Beginner-Style Reference Program

Readable source of the model solution (`tests/learnability/beginner_program.crips`
is the same program in canonical formatter output; the check script below
verifies it):

```scheme
(set Library
  (export main)

  (blueprint Book
    (title Text)
    (copies Int))

  (blueprint ShelfStatus
    (case InStock (copies Int))
    (case OutOfStock (title Text)))

  (cane borrow ((b (edit Book))) -> (Outcome Int)
    (if (> (get b copies) 0)
        (do
          (put! b copies (- (get b copies) 1))
          (Ok (get b copies)))
        (Err (problem "out of stock" (get b title)))))

  (cane status ((b (view Book))) -> ShelfStatus
    (if (> (get b copies) 0)
        (InStock (get b copies))
        (OutOfStock (get b title))))

  (cane describe ((s (view ShelfStatus))) -> Text
    (match s
      ((InStock n) (format "in stock: ~a" n))
      ((OutOfStock title) (format "out of stock: ~a" title))))

  (cane main () -> ()
    (var book (Book "crips" 2))
    (match (borrow book)
      ((Ok left) (println (format "borrowed, ~a left" left)))
      ((Err p) (println (format "error: ~a" (get p message)))))
    (println (describe (status book)))
    (match (borrow book)
      ((Ok left) (println (format "borrowed, ~a left" left)))
      ((Err p) (println (format "error: ~a" (get p message)))))
    (match (borrow book)
      ((Ok left) (println (format "borrowed, ~a left" left)))
      ((Err p) (println (format "error: ~a" (get p message))))))

  (test "borrow until out of stock"
    (var b (Book "demo" 1))
    (match (borrow b)
      ((Ok left) (assert (== left 0)))
      ((Err _) (assert false)))
    (match (borrow b)
      ((Ok _) (assert false))
      ((Err p) (assert (== (get p message) "out of stock"))))
    (match (status b)
      ((InStock _) (assert false))
      ((OutOfStock t) (assert (== t "demo"))))))
```

## 6. Expected Behaviour

`crips test tests/learnability/beginner_program.crips`:

```
test borrow until out of stock ... ok
1 passed; 0 failed
```

`crips run --interp tests/learnability/beginner_program.crips` (also native
after build):

```
borrowed, 1 left
in stock: 1
borrowed, 0 left
error: out of stock
```

## 7. Diagnostic Expectations

The public diagnostics below are verified by `tests/learnability/run_learnability.sh`
(one fixture per diagnostic). Messages must name the source location, the
problem, and ideally the concrete fix, without exposing internal region
variables.

| Learner mistake (fixture) | Actual diagnostic (excluding path:line:col) | Concrete fix the learner should infer |
|---|---|---|
| Add `Int` and `Text` (`diagnostics/type_mismatch.crips`) | `error: + operands have different types: Int and Text` | Use matching types or explicit conversion (`int->text`) |
| Match omits `Blue` (`diagnostics/non_exhaustive.crips`) | `error: non-exhaustive match on Color` | Add the missing case or `_` arm |
| Use a `take` argument twice (`diagnostics/use_after_move.crips`) | `error[move]: \`tok\` was moved into \`consume\` and cannot be read here` | Pass `view`/`edit` if reuse is intended, or clone/use ownership once |
| Pass immutable `let` to `edit` (`diagnostics/edit_immutable.crips`) | `error[borrow]: \`c\` is not mutable; declare it with var or pass it as edit` | Declare the value with `var` (or pass an editable path) |
| Refer to misspelled name (`diagnostics/unknown_name.crips`) | `error: unknown name 'missing'` | Define/import the name or correct the spelling |

Full location-prefixed examples from the current build:

```
tests/learnability/diagnostics/edit_immutable.crips:9:9: error[borrow]: `c` is not mutable; declare it with var or pass it as edit
tests/learnability/diagnostics/non_exhaustive.crips:7:3: error: non-exhaustive match on Color
tests/learnability/diagnostics/type_mismatch.crips:3:6: error: + operands have different types: Int and Text
tests/learnability/diagnostics/unknown_name.crips:2:3: error: unknown name 'missing'
tests/learnability/diagnostics/use_after_move.crips:10:19: error[move]: `tok` was moved into `consume` and cannot be read here
```

If the participant encounters an error not covered above, the observer records
the exact message and whether the participant could act on it. A diagnostic that
fails to state a cause or fix is a **language/tooling defect**, not a
participant failure; file it as an issue and count it in the rubric notes.

## 8. Evaluation Rubric (10 points; pass ≥ 8 and all mandatory items)

Mandatory pass items (all must be true):
- `crips check` exits 0 on the submitted file.
- `crips test` reports the test passing (1 passed; 0 failed).
- `crips run --interp` (and native, if available) produces the exact four output
  lines in §6 (order/spacing included).
- Program uses a record and a choice with an exhaustive `match`, a cane with an
  `edit` parameter and `put!`, and `Outcome`/`?` or `match` error handling.
- Completed independently within 60:00, with at most one task clarification and
  no syntax interventions.

| Dimension | Points | Observable criterion |
|---|---:|---|
| Correctness/deliverable | 3 | All mandatory outputs/tests/check pass; file at requested path; no `unsafe`/FFI/macros/generics |
| Idiomatic beginner core | 2 | Declares `Book`/`ShelfStatus`, uses `var` where mutation is required, `view`/`edit` appropriately, exhaustive `match`, `Outcome` errors as values |
| Diagnostics and process | 2 | Checks incrementally; recovers from any encountered type/exhaustiveness/move diagnostic without observer help; explains the fix |
| Formatter and tooling | 1 | Uses `crips fmt` and ends with `crips fmt --check` passing |
| Time and independence | 2 | First successful test by 45:00 (1 pt), final green by 60:00 with no interventions (1 pt) |

Record these metrics for every session: time to first `check` green, time to
first tester pass, total diagnostics encountered/recovered, formatter uses,
clarifications, interventions, final score, and participant qualitative notes.
A session below 8 points or missing any mandatory item is a **fail** and the
observed blocker feeds back into GUIDE/diagnostic improvements; do not lower the
bar to make the gate pass.

## 9. Automated Fixture and Reproduction

```sh
bash tests/learnability/run_learnability.sh
```

This checks the reference fixture (`check`, `fmt --check`, `test`,
`run --interp` exact output) and all five diagnostic expectations. It verifies
the task is solvable and the documented messages are current; it does **not**
substitute for the human 60-minute protocol. `docs/VERIFICATION.md` records the
current automated status and that the human gate remains pending.
