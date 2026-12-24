#!/usr/bin/env bash
# Bounded deterministic fuzzing + differential oracle harness.
# Usage: bash tests/fuzz/run_fuzz.sh [--seed N] [--count N]
#                                     [--timeout-ms N] [--keep] [--verbose]
# Defaults: seed=20261224, count=48, timeout=8000ms.
# Set CRIPS_BIN to override compiler/target/debug/crips.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
BIN="${CRIPS_BIN:-$ROOT/compiler/target/debug/crips}"
if [ ! -x "$BIN" ]; then
  echo "run_fuzz.sh: missing compiler binary $BIN" >&2
  echo "build it with: cargo build --manifest-path compiler/Cargo.toml" >&2
  exit 1
fi
if ! command -v node >/dev/null 2>&1; then
  echo "run_fuzz.sh: node is required" >&2
  exit 1
fi
export CRIPS_BIN="$BIN"
exec node "$ROOT/tests/fuzz/fuzz.mjs" "$@"
