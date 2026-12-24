#!/usr/bin/env bash
# Deterministic package manifest/lockfile + LSP JSON-RPC framing fuzzer.
# Usage: bash tests/fuzz/run_registry_fuzz.sh [--seed N] [--count N]
#                                             [--timeout-ms N] [--keep] [--verbose]
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
BIN="${CRIPS_BIN:-$ROOT/compiler/target/debug/crips}"
if [ ! -x "$BIN" ]; then
  echo "run_registry_fuzz.sh: missing compiler binary $BIN" >&2
  echo "build it with: cargo build --manifest-path compiler/Cargo.toml" >&2
  exit 1
fi
if ! command -v node >/dev/null 2>&1; then
  echo "run_registry_fuzz.sh: node is required" >&2
  exit 1
fi
export CRIPS_BIN="$BIN"
exec node "$ROOT/tests/fuzz/registry_fuzz.mjs" "$@"
