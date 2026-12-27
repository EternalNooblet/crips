# crips

The native Crips compiler.

## Synopsis

```text
crips [build|check|run|link|ar|lib|embed-stdlib] [options] <input>
```

If the first argument is not a command name, `build` is used. With no arguments, the compiler prints usage to standard error and exits with status 2. `-h` or `--help` prints usage and exits 0; `--version` prints `crips 0.1.0` and exits 0.

## Commands

### build

The default command. Compiles one `<file.crips>` source file and its imported modules into an output file.

### check

Loads, type-checks, and ownership-checks the input without emitting output. Exits nonzero on errors.

### run

Compiles the input to `.crips-build/<basename-without-.crips>` under the current directory, executes it, and exits with the child's exit status (or 1 if it did not exit normally). The child receives no extra arguments. `run` is not available when `--target windows` is selected.

### link

Links Crips ELF64 relocatable objects and static archives into an executable. Accepts up to 256 input objects. Default output is `a.out`. The flags `--start-group`, `--end-group`, and literal `(` / `)` are accepted and ignored while archives are rescanned to a fixed point.

### ar

Creates a native static archive from ELF64 object inputs. Accepts up to 256 inputs; default output is `lib.a`.

### lib

Packages Crips module source files into a `.cripslib` archive. Accepts up to 256 source inputs; default output is `library.cripslib`.

### embed-stdlib

Takes a `.cripslib` archive as its input and emits a C include file embedding the archive. Default output is `stdlib_embed.inc`.

## Options

- `-o <path>`: output path. Without it, defaults are:
  - `build`: input path without `.crips`, adding `.exe`, `.o`, `.so`, or `.dll` when `--target windows`, `--emit-object`, `--emit-shared`, or `--emit-dll` applies; non-`.crips` inputs get `.out` appended.
  - `run`: `.crips-build/<basename-without-.crips>`.
  - `link`: `a.out`. `ar`: `lib.a`. `lib`: `library.cripslib`. `embed-stdlib`: `stdlib_embed.inc`.
- `--lib <dir>`: adds a module search directory. Up to 32 directories are used; excess `--lib` pairs are consumed and ignored.
- `--library <file>`: adds a `.cripslib` archive. Up to 64 archives are used; excess pairs are consumed and ignored.
- `--target <os>`: `linux` (default) or `windows`. Other values are rejected. Windows output is unverified.
- `--emit-elf`: accepted as the default Linux ELF output selector.
- `--emit-object`: emits a relocatable ELF64 object (`.o`). Linux only; mutually exclusive with `--emit-shared` and `--emit-dll`.
- `--emit-shared`: emits a Linux ELF64 shared library (`.so`) with Crips metadata. Not supported with `--target windows`; mutually exclusive with the other emit modes.
- `--emit-dll`: emits a PE32+ DLL with Crips exports. Requires `--target windows`; mutually exclusive with the other emit modes.
- `--module <name>` or `--module=<name>`: with `--emit-object`, emits only the named module object (the runtime stays in the main object). Requires `--emit-object`.
- `--mode <name>` or `--mode=<name>`: build mode `dev`, `fast`, `small`, or `hardened`. `default` is also accepted and selects the baseline settings. An unknown mode is rejected.
- `--debug`: emits ELF debug symbol information. `dev` mode enables this as well.

## Build modes

- `default`: optimizer level 1, frameless functions enabled, fast-entry clones enabled, normal immediates, hardened checks off.
- `dev`: debug symbols on, optimizer level 0, frameless functions off, fast-entry clones off.
- `fast`: optimizer level 2, fast-entry clones on; frameless functions remain enabled.
- `small`: optimizer level 2, fast-entry clones off, compact immediates on.
- `hardened`: hardened runtime bounds and arithmetic checks on, optimizer level 1.

## Input rules and failures

- General compilation commands accept exactly one input file; a second input is an error.
- `link`, `ar`, and `lib` accept one or more inputs.
- `embed-stdlib` requires one input archive.
- Unknown options and illegal emit/target/mode combinations terminate with an error.
- Compiler diagnostics and option errors are written to standard error and return a nonzero status.

## Examples

```text
./build/crips build examples/hello.crips -o build/hello
./build/crips run examples/hello.crips
./build/crips check --mode hardened examples/hello.crips
./build/crips build --emit-object --module Helper lib/Helper.crips -o helper.o
./build/crips link main.o helper.o -o app
./build/crips lib lib/*.crips -o build/stdlib.cripslib
```

Source: `compiler/crips.c`.
