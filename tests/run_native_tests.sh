#!/usr/bin/env bash
# Native-only semantic conformance: dynamic dispatch, deterministic Release drops,
# structured task auto-join, Copy blueprints, and first-class generic canes.
set -euo pipefail
cd "$(dirname "$0")/.."

CRIPS="${CRIPS_BIN:-./compiler/target/debug/crips}"
if [ ! -x "$CRIPS" ]; then
  CRIPS="./compiler/target/release/crips"
fi
if [ ! -x "$CRIPS" ]; then
  cargo build --manifest-path compiler/Cargo.toml -q
  CRIPS="./compiler/target/debug/crips"
fi

mkdir -p .crips-build
fail=0
pass=0
for f in tests/native/*.crips; do
  name="$(basename "$f")"
  expected="${f%.crips}.expected"
  echo -n "native $name ... "
  leakopt="detect_leaks=1"
  if out="$(ASAN_OPTIONS=$leakopt:abort_on_error=1 "$CRIPS" run "$f" 2>&1)"; then
    if [ -f "$expected" ] && ! diff -u "$expected" <(printf '%s\n' "$out") >/dev/null; then
      echo "FAILED (output mismatch)"
      diff -u "$expected" <(printf '%s\n' "$out") || true
      fail=$((fail + 1))
    else
      echo "ok"
      pass=$((pass + 1))
    fi
  else
    echo "FAILED"
    printf '%s\n' "$out"
    fail=$((fail + 1))
  fi
done
for f in tests/native/WorkStealing.crips tests/native/AsyncIOCompletes.crips; do
  if [ ! -f "$f" ]; then continue; fi
  expected="${f%.crips}.expected"
  base="$(basename "$f")"
  for workers in 1 2; do
    echo -n "native $base (CRIPS_WORKERS=$workers) ... "
    if out="$(CRIPS_WORKERS=$workers "$CRIPS" run "$f" 2>&1)" && diff -u "$expected" <(printf '%s\n' "$out") >/dev/null; then
      echo "ok"
    else
      echo "FAILED"
      printf '%s\n' "$out"
      fail=$((fail + 1))
    fi
  done
done
if [ -f tests/native/AsyncIOCompletes.crips ]; then
  f="tests/native/AsyncIOCompletes.crips"
  expected="${f%.crips}.expected"
  echo -n "native AsyncIOCompletes.crips (CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2) ... "
  if out="$(CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2 "$CRIPS" run "$f" 2>&1)" && diff -u "$expected" <(printf '%s\n' "$out") >/dev/null; then
    echo "ok"
  else
    echo "FAILED"
    printf '%s\n' "$out"
    fail=$((fail + 1))
  fi
fi
if [ -f tests/native/AsyncCancelStress.crips ]; then
  f="tests/native/AsyncCancelStress.crips"
  expected="${f%.crips}.expected"
  echo -n "native AsyncCancelStress.crips (CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1) ... "
  if out="$(CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1 timeout 30 "$CRIPS" run "$f" 2>&1)" && diff -u "$expected" <(printf '%s\n' "$out") >/dev/null; then
    echo "ok"
  else
    echo "FAILED"
    printf '%s\n' "$out"
    fail=$((fail + 1))
  fi
fi
for f in tests/native_fail/*.crips; do
  [ -f "$f" ] || continue
  name="$(basename "$f")"
  expected_file="${f%.crips}.expected"
  expected=""
  if [ -f "$expected_file" ]; then
    IFS= read -r expected < "$expected_file" || true
  fi
  for mode in native interp; do
    echo -n "reject $name ($mode) ... "
    if [ "$mode" = "native" ]; then
      out="$("$CRIPS" run "$f" 2>&1)" && status=0 || status=$?
    else
      out="$("$CRIPS" run --interp "$f" 2>&1)" && status=0 || status=$?
    fi
    if [ "$status" -eq 0 ]; then
      echo "FAILED (unexpected success)"
      fail=$((fail + 1))
    elif [ -n "$expected" ] && [[ "$out" != *"$expected"* ]]; then
      echo "FAILED (missing expected diagnostic)"
      printf '%s\n' "$out"
      fail=$((fail + 1))
    else
      echo "ok"
      pass=$((pass + 1))
    fi
  done
done
echo "native conformance: $pass passed, $fail failed"
if [ "$fail" -ne 0 ]; then exit 1; fi
