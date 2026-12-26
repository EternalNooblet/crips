# Crips Benchmarks

The benchmark kernels measure loop/arithmetic throughput, function calls,
collection allocation, and startup on 64-bit Linux.

- Crips kernels: `*.crips`
- Blood comparison kernels: `blood/*.blood`
- Measurement runner (written in Crips): `runner.crips`

Build and run:

```
make benchmarks
```

The runner records compile time, runtime, executable size, stripped executable
size, and peak RSS for every Crips kernel. If a `blood` compiler is available on
`PATH`, it also builds the matching Blood kernel and applies the Linux release
gate (runtime, size, stripped size, peak RSS, and compile time no worse). If
`blood` is not available the runner prints `UNVERIFIED`; that is not a passed
gate. Windows benchmark runs are added only when a real Windows runner is
available and are never claimed from Linux.
