# crips-prof

A simple wall-clock benchmark wrapper that runs a shell command repeatedly and reports microsecond timings.

## Synopsis

```text
crips-prof [--runs=N] [--warmup=N] [--label=name] [--] <command...>
```

## Options

Options are recognized only before the command starts; the first non-option argument (or everything after `--`) is the command and its arguments.

- `--runs=N`: measured runs; default `5`. Must be greater than zero.
- `--warmup=N`: unmeasured runs before timing; default `1`.
- `--label=name`: label printed in the result line; default `command`.
- `--`: ends option parsing and starts the command.
- `-h` or `--help`: prints usage and exits without running a command.

`N` values are trimmed decimal integers; invalid or negative values fall back to the default. An explicit `--runs=0` is rejected.

## Behavior

Each run executes the command through the shell with stdout and stderr redirected to `/dev/null`. The command is timed in microseconds around the shell invocation, so shell and redirection overhead are included. If any warmup or measured run returns nonzero, the tool prints the failing command and exits with an error.

Output is a single line:

```text
PROFILE label=<label> runs=<N> warmup=<N> min_us=<n> avg_us=<n> max_us=<n>
```

Averages are integer microseconds.

## Example

```text
./build/crips-prof --warmup=1 --runs=5 --label=hello ./build/hello
```

Source: `tools/prof.crips`.
