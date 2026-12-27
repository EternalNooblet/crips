# Crips command-line tools

The repository builds the `crips` compiler and several Crips-written tools. All commands below are run from the repository root unless noted.

## Tools

- [`crips`](crips.md): compile, check, run, link, archive, and package Crips code.
- [`crips-fmt`](fmt.md): whitespace formatter and formatting check.
- [`crips-doc`](doc.md): standard-library reference validator.
- [`crips-prof`](prof.md): wall-clock command benchmark runner.
- [`crips-pkg`](pkg.md): small manifest/lockfile front end for project builds.
- [`crips-fuzz`](fuzz.md): compiler smoke fuzzer.
- [Test harness](test-harness.md): repository conformance and toolchain runner.

## Building

`make` builds `build/crips`. `make tools` builds the tools, and `make apps` builds the sample applications. `make test` runs `docs-check` and the test harness. `make docs-check` validates the reference pages without writing, and `make fmt-check` checks formatting of `lib/`, `tools/`, `apps/`, and `examples/`.

## Platform note

Commands that describe Linux behavior rely on the tested Linux x86-64 platform. Windows output is generated but unverified in this repository.
