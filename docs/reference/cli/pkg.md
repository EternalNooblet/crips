# crips-pkg

A small manifest and lockfile front end that drives the `crips` compiler and emits a directory-level dependency lock.

## Synopsis

```text
crips-pkg <init|build|check|run|lock|deps|help> [options]
crips-pkg [options]
```

If no command is given, `build` is used. `help`, `-h`, and `--help` print usage.

## Options

- `--manifest=path`: manifest path; default `crips.pkg`.
- `--target=linux|windows`: override the manifest `target` for compiler commands.
- `--compiler=path`: compiler executable. Otherwise `CRIPS_COMPILER` is used, then `./build/crips`.
- `--name=name`: project name used by `init`; default `app`.

Options may appear before or after the command. Any argument not recognized as a command or option is an error. Paths and names are inserted into compiler shell commands without quoting, so whitespace and shell metacharacters are unsafe.

## Manifest

The manifest is a line-oriented text file. Blank lines and lines starting with `#` are ignored; fields are split on spaces. Recognized keys:

- `name <name>` (default `app`)
- `version <version>` (default `0.1.0`)
- `entry <path>` (default `src/main.crips`)
- `output <path>` (default `build/app`)
- `target <linux|windows>` (default `linux`)
- `lib <path>` (one or more; `lib` is used if none are listed)
- `dep <name> <version> <path>` (zero or more dependency records)

Unknown keys and malformed short lines are ignored.

## Commands

- `init`: writes a manifest if none exists, creating a default `name`, version, entry, output, target, and `lib lib`. If the entry file is missing, creates `src/main.crips` with a hello-world program. An existing manifest is left untouched.
- `build`: verifies or creates `crips.lock` (see below), then runs `crips build <entry> -o <output> --target <target> --lib ...` for each manifest `lib` and each dependency path and `<path>/lib`. For a Windows target, `.exe` is appended to the compiler output path if not already present. Prints a `PKG name=... version=... target=... entry=...` line.
- `run`: requires the effective target to be `linux`; builds and then executes the output path (prefixing `./` unless it starts with `/`, `./`, or `../`). The program receives no arguments.
- `check`: runs `crips check <entry> --target <target> --lib ...` without checking or creating the lockfile.
- `lock`: writes `crips.lock` for the manifest without invoking the compiler.
- `deps`: prints the computed lockfile text to standard output without writing it or invoking the compiler.

## Lockfile

`crips.lock` starts with `# crips lockfile v1`, followed by one line per dependency:

```text
dep <name> <version> <path> <hash>
```

The hash is the SHA-256 of `<path>/crips.pkg` when that file can be read. Otherwise it is the SHA-256 of the direct directory entry names of `<path>`, sorted by byte-wise comparison and joined with newlines. It does not hash dependency source contents.

`build` and `run` create the lockfile when it is missing; when it exists with different content they print `lockfile is stale; run: crips-pkg lock` and abort.

## Examples

```text
./build/crips-pkg init --name=myapp
./build/crips-pkg build --manifest=crips.pkg
./build/crips-pkg run
./build/crips-pkg lock
```

Source: `tools/pkg.crips`.
