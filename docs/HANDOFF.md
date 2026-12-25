# Fresh-session handoff

**Snapshot date:** 2026-12-24
**Repository:** `/home/papa/projects/crips`

## Status

The v0.2 language gaps tracked here are now implemented across the Rust seed compiler, interpreter, native backend, runtime, standard library, and tests. The project is still **not** a complete 1.0 implementation of every long-term idea in the plan, but the tracked language-surface gaps below are closed.

## Working rules

1. **Scope: only the crips language.**
2. Finish one change end-to-end in both the interpreter and native backend.
3. Keep the selfhost bootstrap fixed point (`bash selfhost/build.sh`, stage2 = stage3 byte-identical) and all crips tests passing.
4. Speed and binary size are hard requirements: crips must beat Blood and Rust.
5. Do not claim the language is complete beyond what is implemented and tested.

## Verified baseline

- Conformance: `46/46` files, `159` tests, compile-fail `37/37`, total `196 passed`, `0 failed`.
- Native fixtures: `23` fixtures plus runtime bounds-rejection checks. (Run `bash tests/run_native_tests.sh`.)
- Selfhost: fixed point OK; tests `23 run, 48 rejected`, `0 failed`.
- Benchmarks (`--runs 3`): geomean `1.181x` faster than Blood, `1.089x` faster than Rust; binaries `7.2–9.2 KB`; compile `75–97 ms`. `matmul` is within ~2% of Rust and faster than Blood; `fib` is slightly ahead of Rust and ~23% ahead of Blood.

Baseline commands:

```sh
bash tests/run_tests.sh
bash tests/run_native_tests.sh
bash selfhost/build.sh
bash selfhost/tests/run.sh
node benchmarks/measure_crips.mjs --runs 7
```

## Implemented surface

- **Memory/ownership:** owned `Text` values carry allocation ownership; scope temp frames free temporary text at territorial/block scope; deterministic guards drop `Text`, `Cane` environments (refcounted closure environments), `List`/`Box`/`Bytes`/fixed-size `Array`, `Map`/`Set`/`Deque`/`Arena`/`Cell`/`RefCell`, and `Release` blueprints. Cross-set hidden region schemes are solved to a fixed point across canes and impl methods and are used to refine dependency tracking.
- **Task runtime:** stackful user-level coroutines on the work-stealing pool; `await` and async I/O await suspend tasks instead of blocking worker threads; a dedicated blocking pool handles synchronous file/TCP/stdio calls; async file/TCP/UDP waits use cooperative nonblocking/poll cancellation and hostname lookups run on an owned, joined resolver pool, so cancellation/deadlines return promptly and release helper ownership without detached threads; async job slot tables shrink and release backing storage when empty.
- **Unsafe surface:** `RawPtr`/`Ptr<T>` type, `ptr-null`/`from-int`/`to-int`/`add`/`sub`/`diff`/`eq?`/`read`/`write!`/`copy!`/`addr`/`cast`, manual `alloc`/`realloc`/`dealloc`, unchecked arithmetic/casts/indexing, `asm` templates with structured GCC/Clang `out`/`in`/`in-out` operand constraints and clobbers (literal `(asm "nop")` retained), popcount/clz/ctz/byte-swap/fence intrinsics (all gated by unsafe context).
- **Standard library:** compiler-native generic `Rc`/`Arc`/`Weak`/`Cell`/`RefCell`/`Arena`, fixed-size generic `Array<T, N>` (`array`/`Array` literals, `array-filled N value`, `array-new value` with type-inferred length or explicit `N value`, `len`/`array-len`/`empty?`/`array-is-empty?`, bounds-checked `at`/`set-at!`/`array-at`/`array-set-at!`, `for` iteration, clone/equality, and element-order cleanup), `Map`/`HashMap`/`OrderedMap`, `Set`/`HashSet`/`OrderedSet` (bucketed hash tables preserving deterministic insertion order with structural hashing/equality, growth/rehash, removal, and cleanup), `Deque`, `Iterator` contract with `for` over user iterators, `Strings` and `Parallel` sets, allocator-aware `BumpList`, condition variables/barriers, explicit atomic orderings (`Relaxed`, `Acquire`, `Release`, `AcqRel`, `SeqCst`), and 128-bit SIMD types `F32x4`/`F64x2`/`I32x4`/`I64x2`/`U8x16` plus 256-bit types `F32x8`/`F64x4`/`I32x8`/`I64x4`/`U8x32` with constructors, splat, lane access/set, arithmetic, min/max, abs/neg/sqrt, fma, dot and horizontal reductions (`simd-sqrt`/`simd-fma` are float-only).
- **Parity:** interpreter mirrors native behavior for all new language and standard-library surfaces covered by the conformance suite.

## Remaining nuances (not tracked blockers)

- SIMD coverage is the explicit 128-bit and 256-bit families above; exotic target-specific intrinsics are not exposed.
- Interpreter emulates a small integer instruction subset for inline `asm` (`nop`, `mov`, `add`, `sub`, `imul`, `xor`, `and`, `or`, shifts, `inc`, `dec`, `neg`) and rejects other templates as native-only; operand constraints are fully checked and lowered for native compilation.
- Async file/TCP/UDP helpers unwind promptly on cancellation/deadline; DNS (and hostname connect/UDP) lookups are refcounted requests on an owned resolver pool (`CRIPS_DNS_WORKERS`, default 4, max 16). Cancelled/timed-out lookups are abandoned, their results are discarded when the OS resolver returns, and resolver workers are joined at shutdown; numeric hosts bypass the pool. Scheduler workers are never blocked, and synchronous blocking syscalls run on the dedicated blocking pool.

## Notes that save time

- `progress.html` is gitignored and not part of committed history; do not rely on it.
- C compiler artifacts live under `.crips-build/` and `build/` (ignored).
- Selfhost tests live in `selfhost/tests/`; invalid cases are under `selfhost/tests/bad/` and expected outputs under `selfhost/tests/expected/`.
- Run `git status --short` before editing; keep generated temp files ignored.
