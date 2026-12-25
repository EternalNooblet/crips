# Self-hosting Compiler Completion Plan

Plan: complete the self-hosted compiler in `compiler/compiler.crips` so it matches the Rust compiler’s language, checker, runtime, and tests. Keep the Rust compiler as seed/oracle only; no longer needed once the self-hosted compiler replaces it as the primary compiler.

Features already supported by the self-hosted subset are listed only where seed parity or edge-case hardening remains, not as absent features.

## Definition of done / retirement gate

Do not retire `compiler-rust/` until all of these are true:

- Full seed-surface parity: syntax, types, checker, ownership/territory rules, builtins, diagnostics, and runtime panic/assert behavior.
- Export visibility enforced, unsafe gating enforced, dynamic `(any Contract)` dispatch, full `lib/` stdlib support, async/full concurrency APIs, and SIMD are implemented.
- All `lib/` sets, `examples/`, `tests/conformance`, `tests/native`, `tests/native_fail`, and `tests/compile_fail` pass through the self-hosted compiler and its test runner.
- `compiler/tests` is extended to match the seed surfaces.
- CLI/tool behavior parity is implemented or the replacement behavior is explicitly documented, including the decision on interpreter vs native test runner for `(test ...)` forms.
- `compiler/build.sh` still proves stage2 = stage3 byte-identical fixed point.
- Verification passes: `tests/run_tests.sh`, `tests/run_native_tests.sh` with ASan+UBSan, TSan mode, and the benchmark hard gate (beats Blood and Rust on speed and binary size with unchanged checksums).
- Documentation records the implemented self-hosted compiler behavior and remaining limits.

## Phases

**1. Parity harness first**
- Add a script that builds `build/cripsc2`, compiles each test/example with it, runs the binary, and compares output/exit code with the Rust compiler.
- Run all `tests/conformance`, `tests/native`, `tests/native_fail`, `tests/compile_fail`, `examples`, and `lib` programs through it.
- Add native test-runner support for `(test ...)` forms, and decide/document whether the self-hosted compiler keeps an interpreter or replaces `crips test` with the native harness.
- Keep `compiler/build.sh` fixed point green after every slice.

**2. Full type and value support**
- Extend `parse-type`, `ctype`, `zero-ty`, drop/clone helpers for all Rust compiler types: sized ints/floats, `Byte`, `Bytes`, `Array`, `RawPtr`, `any` + associated types, all containers, guards, SIMD, `Task`.
- Add all literals: hex/binary/suffixed ints, typed floats, escapes, bytes, arrays.
- Add every builtin from `check.rs` `is_builtin_name` to the self-hosted frontend/codegen, with unsafe rules matching the Rust compiler.
- Match width-aware arithmetic edge semantics: checked `abs(MIN)`, shift counts/bit semantics, float-to-integer conversions, `min`/`max` NaN rules, and width edge diagnostics.

**3. Language forms and generics**
- Close reachable subset limits: `static`, `unsafe-implement`, `extern` List params, spawn lambdas with params, non-record `for` destructuring; audit remaining panics for reachability before calling them gaps.
- Bring already-supported subset features to seed parity: generic canes (return-type-hint inference, `where` dispatch, remaining edge cases), match guards/nested patterns, closures, tasks.
- Complete generic blueprints/contracts/impls, where bounds, associated types, contract defaults, dynamic contracts, `?` conversions.
- Enforce export visibility and unsafe gating.
- Complete macro parity: `gensym`, text helpers, list/atom predicates, full quasiquote depth handling, macro-local recursion, definition-site hygiene for non-binder template symbols, and full binder renaming.
- Match `use`/`export` privacy rules.

**4. Checker parity**
- Use the 129 compile-fail cases as the spec: visibility, recursive layout, Copy, impl coherence, const/static evaluation, unsafe, task transfer/share, contract view schemes, macro hygiene, move/borrow/view precision, loops, paths, closures.
- Replace panic-only behavior with the required diagnostics and runtime panic/assert behavior where tests check message text.
- Complete `const`/`static` rules: CTFE restrictions/limits, dependency/cycle detection, deterministic eager initialization, and reverse exit drops.
- Port contract/associated-type/coherence rules, Error-From conversion, visibility/constructor namespaces, and `Task T` annotations.

**5. Runtime and codegen parity**
- Unify `compiler/crips_rt.c` with `compiler-rust/src/runtime.c`; grow it to cover all collections, smart pointers, locks, tasks/cancellation/async, I/O/net/allocator helpers.
- Embed or deterministically locate the runtime so the self-hosted compiler does not depend on `-I compiler` or cwd.
- Port remaining codegen: drop/release/clone for all types, dedicated drop guards replacing runtime-exit temporary reclamation, closures, guards, statics, SIMD, inline asm, sanitizer/build flags.
- Match runtime panic/assert and exit behavior.

**6. Standard library and self-build**
- Compile and run every `lib/*.crips` module and `examples/*.crips` with the self-hosted compiler; fix each exposed gap.
- Expand `compiler/tests` to cover seed surfaces and parity cases.
- Make the self-hosted compiler compile itself and prove byte-identical stage2/stage3 fixed point.
- Pass all existing suites as native runs with the self-hosted compiler, including ASan+UBSan and TSan runs.

**7. Cutover**
- Make Rust seed stage0-only in `compiler/build.sh`; add CI for full parity + fixed point + sanitizer/TSan + benchmark gates on the self-hosted compiler.
- Make the self-hosted compiler the primary compiler; keep the Rust compiler only as historical bootstrap seed/reference.
- Align CLI/tool behavior and build flags (`check`, `build`, `run`, `test`, `bench`, `profile`, `version`, sanitizer flags) and library lookup (`CRIPS_HOME`/`lib`) with the Rust compiler, or document the approved replacement behavior.
- Update documentation with implemented behavior and remaining limits.

Work in vertical feature slices so each slice updates frontend, checker, codegen, runtime, and tests together, and must pass the parity harness before moving on.
