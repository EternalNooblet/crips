#!/usr/bin/env bash
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

BIN="${CRIPS_BIN:-$ROOT/build/cripsc2}"
if [ ! -x "$BIN" ]; then
  BIN="$ROOT/compiler-rust/target/debug/crips"
fi
if [ ! -x "$BIN" ]; then
  BIN="$ROOT/compiler-rust/target/release/crips"
fi
if [ ! -x "$BIN" ]; then
  cargo build --manifest-path "$ROOT/compiler-rust/Cargo.toml" -q || exit 1
  BIN="$ROOT/compiler-rust/target/debug/crips"
fi

conf_pass=0
conf_fail=0
conf_files=0
conf_ok_files=0

for f in tests/conformance/*.crips; do
  [ -f "$f" ] || continue
  conf_files=$((conf_files + 1))
  out="$("$BIN" test "$f" 2>&1)"
  status=$?
  summary="$(printf '%s\n' "$out" | tail -n 1)"
  if [[ "$summary" == "no tests" ]] && [ "$status" -eq 0 ]; then
    conf_ok_files=$((conf_ok_files + 1))
    continue
  fi
  if [[ "$summary" =~ ([0-9]+)[[:space:]]+passed\;\ ([0-9]+)[[:space:]]+failed ]]; then
    passed="${BASH_REMATCH[1]}"
    failed="${BASH_REMATCH[2]}"
    conf_pass=$((conf_pass + passed))
    conf_fail=$((conf_fail + failed))
    if [ "$status" -eq 0 ] && [ "$failed" -eq 0 ]; then
      conf_ok_files=$((conf_ok_files + 1))
    else
      printf 'FAIL conformance %s\n%s\n' "$f" "$out"
    fi
  else
    conf_fail=$((conf_fail + 1))
    printf 'FAIL conformance %s (exit %s)\n%s\n' "$f" "$status" "$out"
  fi
done

cf_pass=0
cf_fail=0
cf_cases=0

for d in tests/compile_fail/*/; do
  [ -d "$d" ] || continue
  input="$d/input.crips"
  expfile="$d/expected.txt"
  [ -f "$input" ] || continue
  cf_cases=$((cf_cases + 1))
  name="$(basename "$d")"
  if [ ! -f "$expfile" ]; then
    cf_fail=$((cf_fail + 1))
    printf 'FAIL compile-fail %s: missing expected.txt\n' "$name"
    continue
  fi
  IFS= read -r expected < "$expfile" || true
  err="$("$BIN" check "$input" 2>&1 >/dev/null)"
  status=$?
  if [ "$status" -eq 0 ]; then
    cf_fail=$((cf_fail + 1))
    printf 'FAIL compile-fail %s: check unexpectedly succeeded\n' "$name"
  elif [[ "$err" != *"$expected"* ]]; then
    cf_fail=$((cf_fail + 1))
    printf 'FAIL compile-fail %s: missing expected diagnostic\n  expected: %s\n  actual: %s\n' "$name" "$expected" "$err"
  else
    cf_pass=$((cf_pass + 1))
  fi
done

total_pass=$((conf_pass + cf_pass))
total_fail=$((conf_fail + cf_fail))

printf 'conformance: %d/%d files ok, %d tests passed, %d failed\n' "$conf_ok_files" "$conf_files" "$conf_pass" "$conf_fail"
printf 'compile-fail: %d/%d cases passed\n' "$cf_pass" "$cf_cases"
printf 'TOTAL: %d passed, %d failed\n' "$total_pass" "$total_fail"

if [ "$total_fail" -gt 0 ]; then
  exit 1
fi
exit 0
