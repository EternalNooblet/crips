#!/usr/bin/env bash
# Machine-check the beginner fixture, expected output, canonical formatting,
# and the public diagnostic expectations documented in docs/LEARNABILITY.md.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

BIN="${CRIPS_BIN:-$ROOT/compiler/target/debug/crips}"
if [ ! -x "$BIN" ]; then
  BIN="$ROOT/compiler/target/release/crips"
fi
if [ ! -x "$BIN" ]; then
  echo "run_learnability.sh: no compiler binary found; build with cargo build --manifest-path compiler/Cargo.toml" >&2
  exit 1
fi

fixture="$ROOT/tests/learnability/beginner_program.crips"
expected_file="$ROOT/tests/learnability/expected_main_output.txt"

echo "check fixture ..."
"$BIN" check "$fixture" >/dev/null

echo "format fixture ..."
"$BIN" fmt --check "$fixture"

echo "test fixture ..."
test_out="$("$BIN" test "$fixture")"
if ! printf '%s\n' "$test_out" | grep -q '1 passed; 0 failed'; then
  echo "FAILED: expected 1 passed; 0 failed" >&2
  printf '%s\n' "$test_out" >&2
  exit 1
fi

echo "run fixture --interp ..."
actual="$("$BIN" run --interp "$fixture")"
expected="$(cat "$expected_file")"
if [ "$actual" != "$expected" ]; then
  echo "FAILED: interpreter output mismatch" >&2
  echo "expected:" >&2
  printf '%s\n' "$expected" >&2
  echo "actual:" >&2
  printf '%s\n' "$actual" >&2
  exit 1
fi

diag_count=0
for f in tests/learnability/diagnostics/*.crips; do
  [ -f "$f" ] || continue
  diag_count=$((diag_count + 1))
  expfile="${f%.crips}.expected"
  expected_msg="$(head -n 1 "$expfile")"
  echo -n "diagnostic $(basename "$f") ... "
  set +e
  err="$("$BIN" check "$f" 2>&1 >/dev/null)"
  st=$?
  set -e
  if [ "$st" -eq 0 ]; then
    echo "FAILED (unexpected success)"
    exit 1
  fi
  if ! printf '%s\n' "$err" | grep -qF -- "$expected_msg"; then
    echo "FAILED (missing: $expected_msg)"
    printf '%s\n' "$err" >&2
    exit 1
  fi
  echo "ok"
done

echo "learnability fixture: OK (fixture check/test/run/fmt + ${diag_count} diagnostics)"
