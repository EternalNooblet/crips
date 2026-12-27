# crips-fuzz

A small compiler smoke fuzzer. It generates source cases, runs `crips check` on each, and fails only when the compiler exits with an unexpected status.

## Synopsis

```text
crips-fuzz [--iterations=N] [--seed=N] [compiler]
```

- `--iterations=N`: number of cases; default `25`. Invalid or negative values fall back to the default.
- `--seed=N`: generator seed; default `1`. Invalid or negative values fall back to the default.
- `compiler`: path to the compiler; default `./build/crips`. Any unrecognized argument (including an unknown option) is treated as the compiler path, and the last such argument wins.
- `-h` or `--help`: prints usage and returns without generating cases.

## Behavior

- Creates `build/fuzz/` under the current directory and writes each case to `build/fuzz/case.crips` and the compiler output to `build/fuzz/case.log`.
- Alternates random token soups and six template shapes, including valid programs, unresolved names, conditionals, and extern calls.
- Runs `<compiler> check build/fuzz/case.crips` through `timeout 2` and the shell.
- Exit status 0 counts as accepted; status 1 counts as rejected. Any other result (including a timeout status) prints `FUZZ FAIL` with the index, exit code, seed, source, and compiler output, then aborts.
- On success prints `FUZZ OK iterations=<n> accepted=<n> rejected=<n> seed=<n>`.

This is not a coverage-guided fuzzer and does not execute generated programs.

## Example

```text
./build/crips-fuzz --iterations=100 --seed=1
```

Source: `tools/fuzz.crips`.
