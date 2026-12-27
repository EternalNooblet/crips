# Repository test harness

The repository test harness is compiled from `tools/test.crips` to `build/test-harness` and run by `make test`.

## Synopsis

```text
./build/test-harness [compiler-path]
```

The optional argument is the compiler to test; it defaults to `./build/crips`. Run it from the repository root because it uses repository-relative paths. There are no other options.

## What it runs

- Good programs in `compiler/tests/`: compiles and runs them and compares output with the expected files; compiler/tests/Helper.crips is support code and is skipped as a standalone test.
- Rejection cases in `compiler/tests/bad/`: compilation must fail.
- `examples/`, `lib/`, `apps/`, and `tools/`: compile or check each `.crips` file as appropriate; tools and apps are also built into `build/`.
- Toolchain checks for object emission and linking, library archives, module objects and static archives, shared libraries, ELF debug/line information, Windows DLL emission, multi-module/shared linking, and build modes (`dev`, `fast`, `small`, `hardened`).
- Additional environment-dependent checks may invoke `openssl`, `timeout`, or Python `ctypes` where available.

The harness creates and uses `build/compiler-tests/` and `build/examples/`, including generated certificates and binaries. It prints `PASS`/`FAIL` lines, a final `passed=<n> failed=<n>` summary, and exits nonzero if any check failed.

`make test` first runs `make docs-check`, so stale or incomplete reference documentation fails the test target even if the program tests pass.

Source: `tools/test.crips`, `Makefile`.
