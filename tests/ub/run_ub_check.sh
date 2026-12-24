#!/usr/bin/env bash
# Runnable wrapper for the deterministic Miri-style UB/contract checker.
# Usage: bash tests/ub/run_ub_check.sh
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"
if ! command -v node >/dev/null 2>&1; then
  echo "run_ub_check.sh: node is required" >&2
  exit 1
fi
exec node "$ROOT/tests/ub/ub_check.mjs"
