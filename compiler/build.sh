#!/usr/bin/env bash
set -euo pipefail

cd "$(dirname "$0")/.."

if [ ! -x compiler-rust/target/release/crips ] || \
   [ -n "$(find compiler-rust/src compiler-rust/Cargo.toml -newer compiler-rust/target/release/crips -print -quit 2>/dev/null)" ]; then
  echo "building Rust seed compiler..."
  (cd compiler-rust && cargo build --release)
fi

mkdir -p build

echo "stage0: seed -> build/cripsc1"
./compiler-rust/target/release/crips build compiler/compiler.crips -o build/cripsc1

echo "stage1: cripsc1 -> build/cripsc2"
./build/cripsc1 compiler/compiler.crips build/cripsc2

echo "stage2: cripsc2 -> build/cripsc3"
./build/cripsc2 compiler/compiler.crips build/cripsc3

echo "checking fixed point: build/cripsc2.c == build/cripsc3.c"
cmp build/cripsc2.c build/cripsc3.c

echo "benchmark: cripsc2 compiler/compiler.crips -> build/bench"
bench_start=$(date +%s%N)
./build/cripsc2 compiler/compiler.crips build/bench
bench_end=$(date +%s%N)
bench_ms=$(( (bench_end - bench_start) / 1000000 ))
echo "benchmark: ${bench_ms} ms (output: build/bench)"

echo "FIXED POINT OK: build/cripsc2.c and build/cripsc3.c are byte-identical"
