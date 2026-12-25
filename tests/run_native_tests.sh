#!/usr/bin/env bash
# Native-only semantic conformance: dynamic dispatch, deterministic Release drops,
# structured task auto-join, Copy blueprints, and first-class generic canes.
set -euo pipefail
cd "$(dirname "$0")/.."

CRIPS="${CRIPS_BIN:-./build/cripsc2}"
if [ ! -x "$CRIPS" ]; then
  CRIPS="./compiler-rust/target/debug/crips"
fi
if [ ! -x "$CRIPS" ]; then
  CRIPS="./compiler-rust/target/release/crips"
fi
if [ ! -x "$CRIPS" ]; then
  cargo build --manifest-path compiler-rust/Cargo.toml -q
  CRIPS="./compiler-rust/target/debug/crips"
fi

# Default to ASan+UBSan instrumentation. Override with CRIPS_SANITIZE=thread
# for a TSan run, or CRIPS_SANITIZE=none for an uninstrumented run.
SANITIZE="${CRIPS_SANITIZE:-address,undefined}"
export CRIPS_SANITIZE="$SANITIZE"
case "${SANITIZE,,}" in
  0|off|none|no|false) sanitize_mode=off ;;
  tsan|thread|*thread*|*tsan*) sanitize_mode=tsan ;;
  *) sanitize_mode=asan ;;
esac
if [ "$sanitize_mode" = asan ]; then
  export ASAN_OPTIONS="${ASAN_OPTIONS:-detect_leaks=1:abort_on_error=1}"
  export UBSAN_OPTIONS="${UBSAN_OPTIONS:-halt_on_error=1:abort_on_error=1:print_stacktrace=1}"
elif [ "$sanitize_mode" = tsan ]; then
  export TSAN_OPTIONS="${TSAN_OPTIONS:-halt_on_error=1}"
fi
strip_sanitizer_warnings() {
  printf '%s\n' "$1" | grep -v -E "^==[0-9]+==WARNING: ASan doesn't fully support makecontext/swapcontext functions and may produce false positives in some cases!$" || true
}

mkdir -p .crips-build
echo "native sanitizer: $SANITIZE"
fail=0
pass=0
for f in tests/native/*.crips; do
  name="$(basename "$f")"
  expected="${f%.crips}.expected"
  echo -n "native $name ... "
  if out="$("$CRIPS" run "$f" 2>&1)"; then
    cleaned="$(strip_sanitizer_warnings "$out")"
    if [ -f "$expected" ] && ! diff -u "$expected" <(printf '%s\n' "$cleaned") >/dev/null; then
      echo "FAILED (output mismatch)"
      diff -u "$expected" <(printf '%s\n' "$cleaned") || true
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
for f in tests/native/WorkStealing.crips tests/native/AsyncIOCompletes.crips tests/native/CancellationNative.crips tests/native/CancellationAsync.crips tests/native/MutexRwLockNative.crips tests/native/MutexCoopNative.crips; do
  if [ ! -f "$f" ]; then continue; fi
  expected="${f%.crips}.expected"
  base="$(basename "$f")"
  for workers in 1 2; do
    echo -n "native $base (CRIPS_WORKERS=$workers) ... "
    if out="$(CRIPS_WORKERS=$workers "$CRIPS" run "$f" 2>&1)"; then
      cleaned="$(strip_sanitizer_warnings "$out")"
      if diff -u "$expected" <(printf '%s\n' "$cleaned") >/dev/null; then
        echo "ok"
      else
        echo "FAILED"
        diff -u "$expected" <(printf '%s\n' "$cleaned") || true
        fail=$((fail + 1))
      fi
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
  if out="$(CRIPS_WORKERS=1 CRIPS_IO_WORKERS=2 "$CRIPS" run "$f" 2>&1)"; then
    cleaned="$(strip_sanitizer_warnings "$out")"
    if diff -u "$expected" <(printf '%s\n' "$cleaned") >/dev/null; then
      echo "ok"
    else
      echo "FAILED"
      diff -u "$expected" <(printf '%s\n' "$cleaned") || true
      fail=$((fail + 1))
    fi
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
  if out="$(CRIPS_WORKERS=1 CRIPS_IO_WORKERS=1 CRIPS_DNS_WORKERS=1 timeout 30 "$CRIPS" run "$f" 2>&1)"; then
    cleaned="$(strip_sanitizer_warnings "$out")"
    if diff -u "$expected" <(printf '%s\n' "$cleaned") >/dev/null; then
      echo "ok"
    else
      echo "FAILED"
      diff -u "$expected" <(printf '%s\n' "$cleaned") || true
      fail=$((fail + 1))
    fi
  else
    echo "FAILED"
    printf '%s\n' "$out"
    fail=$((fail + 1))
  fi
fi
if [ -f tests/native/CancellationStress.crips ]; then
  f="tests/native/CancellationStress.crips"
  expected="${f%.crips}.expected"
  for workers in 1 2 4; do
    echo -n "native CancellationStress.crips (CRIPS_WORKERS=$workers) ... "
    if out="$(CRIPS_WORKERS=$workers timeout 30 "$CRIPS" run "$f" 2>&1)"; then
      cleaned="$(strip_sanitizer_warnings "$out")"
      if diff -u "$expected" <(printf '%s\n' "$cleaned") >/dev/null; then
        echo "ok"
      else
        echo "FAILED"
        diff -u "$expected" <(printf '%s\n' "$cleaned") || true
        fail=$((fail + 1))
      fi
    else
      echo "FAILED"
      printf '%s\n' "$out"
      fail=$((fail + 1))
    fi
  done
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
