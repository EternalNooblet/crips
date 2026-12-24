#!/usr/bin/env bash
# Extended ASan/UBSan audit for the native backend and runtime.
#
# - Runs every examples/*.crips and every new tests/ub/programs/*.crips under
#   CRIPS_SANITIZE=1 (clang -fsanitize=address,undefined) with leak detection
#   disabled because leaks are safe by design in crips v0.1.
# - Runs tests/ub/panics/*.crips and requires a deterministic panic, with no
#   sanitizer report (checked overflow/division/bounds/assert paths).
# - Runs compile-fail ownership/unsafe cases in tests/ub/compile_fail/*/ and
#   requires the expected diagnostic substring.
# - Uses only repo-local work/build directories (.crips-build, tests/ub/.work).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

BIN="${CRIPS_BIN:-$ROOT/compiler/target/debug/crips}"
if [ ! -x "$BIN" ]; then
  BIN="$ROOT/compiler/target/release/crips"
fi
if [ ! -x "$BIN" ]; then
  echo "run_ub_audit.sh: no compiler binary found; build with cargo build --manifest-path compiler/Cargo.toml" >&2
  exit 1
fi

WORK="$ROOT/tests/ub/.work"
rm -rf "$WORK"
mkdir -p "$WORK"

ASAN_ENV=(
  "ASAN_OPTIONS=detect_leaks=0:abort_on_error=1:halt_on_error=1"
  "UBSAN_OPTIONS=halt_on_error=1:print_stacktrace=1"
  "CRIPS_SANITIZE=1"
)

fail=0
normal_pass=0
panic_pass=0
compile_fail_pass=0
normal_count=0
panic_count=0
compile_fail_count=0

sanitizer_report() {
  local file="$1"
  grep -Eq 'ERROR: AddressSanitizer|SUMMARY: AddressSanitizer|runtime error:|UndefinedBehaviorSanitizer|AddressSanitizer: CHECK failed' "$file"
}

echo "== native ASan/UBSan runs (leak detection disabled) =="
for f in examples/*.crips tests/ub/programs/*.crips; do
  [ -f "$f" ] || continue
  normal_count=$((normal_count + 1))
  out="$WORK/normal.out"
  err="$WORK/normal.err"
  echo -n "sanitize $f ... "
  set +e
  timeout 60 env "${ASAN_ENV[@]}" "$BIN" run "$f" >"$out" 2>"$err"
  st=$?
  set -e
  if [ "$st" -ne 0 ]; then
    echo "FAILED (exit $st)"
    sed -n '1,120p' "$err"
    fail=1
  elif sanitizer_report "$err" || sanitizer_report "$out"; then
    echo "SANITIZER REPORT"
    cat "$err"
    fail=1
  else
    echo "ok"
    normal_pass=$((normal_pass + 1))
  fi
done

echo "== expected-native-panic runs (no sanitizer report allowed) =="
for f in tests/ub/panics/*.crips; do
  [ -f "$f" ] || continue
  panic_count=$((panic_count + 1))
  out="$WORK/panic.out"
  err="$WORK/panic.err"
  echo -n "panic-case $f ... "
  set +e
  timeout 60 env "${ASAN_ENV[@]}" "$BIN" run "$f" >"$out" 2>"$err"
  st=$?
  set -e
  if sanitizer_report "$err" || sanitizer_report "$out"; then
    echo "SANITIZER REPORT ON PANIC PATH"
    cat "$err"
    fail=1
  elif [ "$st" -eq 0 ]; then
    echo "FAILED (expected nonzero panic exit, got 0)"
    fail=1
  elif ! grep -q 'panic:' "$err"; then
    echo "FAILED (no panic diagnostic)"
    sed -n '1,80p' "$err"
    fail=1
  else
    echo "ok ($(grep -m1 'panic:' "$err"))"
    panic_pass=$((panic_pass + 1))
  fi
done

echo "== compile-fail ownership/unsafe checks =="
for d in tests/ub/compile_fail/*/; do
  [ -d "$d" ] || continue
  input="$d/input.crips"
  expfile="$d/expected.txt"
  [ -f "$input" ] || continue
  compile_fail_count=$((compile_fail_count + 1))
  name="$(basename "$d")"
  if [ ! -f "$expfile" ]; then
    echo "compile-fail $name ... FAILED (missing expected.txt)"
    fail=1
    continue
  fi
  expected="$(head -n 1 "$expfile")"
  err="$WORK/compile_fail.err"
  echo -n "compile-fail $name ... "
  set +e
  "$BIN" check "$input" >/dev/null 2>"$err"
  st=$?
  set -e
  if [ "$st" -eq 0 ]; then
    echo "FAILED (check unexpectedly succeeded)"
    fail=1
  elif grep -qF -- "$expected" "$err"; then
    echo "rejected as expected"
    compile_fail_pass=$((compile_fail_pass + 1))
  else
    echo "FAILED (missing diagnostic substring: $expected)"
    sed -n '1,60p' "$err"
    fail=1
  fi
done

if [ "$fail" -eq 0 ]; then
  rm -rf "$WORK"
  echo "ub audit: OK (sanitized=${normal_pass}/${normal_count}, panic=${panic_pass}/${panic_count}, compile-fail=${compile_fail_pass}/${compile_fail_count})"
  exit 0
fi
echo "ub audit: FAILED (sanitized=${normal_pass}/${normal_count}, panic=${panic_pass}/${panic_count}, compile-fail=${compile_fail_pass}/${compile_fail_count})"
exit 1
