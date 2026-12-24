#!/usr/bin/env bash
# Adversarial hidden-region/concurrency fixture gate.
#
# Runs tests/ub/adversarial/valid/*.crips through:
#   crips check
#   crips test (interpreter)
#   crips run --interp with exact .expected output diff
#   crips run native under ASan/UBSan (unless a .interp_only sidecar applies)
#     ASan leak detection is disabled for all fixtures except those with an
#     explicit .leakfree sidecar (the leak-free containers/Release fixture).
# Runs tests/ub/adversarial/invalid/*.crips through check+test rejection and
# checks the expected diagnostic substring in .expected.txt.
# Uses only repo-local work/build directories.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
cd "$ROOT"

BIN="${CRIPS_BIN:-$ROOT/compiler/target/debug/crips}"
if [ ! -x "$BIN" ]; then
  BIN="$ROOT/compiler/target/release/crips"
fi
if [ ! -x "$BIN" ]; then
  echo "run_adversarial.sh: no compiler binary found; build with cargo build --manifest-path compiler/Cargo.toml" >&2
  exit 1
fi

WORK="$ROOT/tests/ub/.work-adversarial"
rm -rf "$WORK"
mkdir -p "$WORK"
cleanup() {
  rm -rf "$WORK"
  rm -f "$ROOT"/.crips-build/adv_autojoin_a.txt \
        "$ROOT"/.crips-build/adv_autojoin_b.txt \
        "$ROOT"/.crips-build/adv_autojoin_c.txt \
        "$ROOT"/.crips-build/adv_autojoin_main.txt
}
trap cleanup EXIT

ASAN_ENV=(
  "UBSAN_OPTIONS=halt_on_error=1:print_stacktrace=1"
  "CRIPS_SANITIZE=1"
)

sanitizer_report() {
  local file="$1"
  grep -Eq 'ERROR: AddressSanitizer|SUMMARY: AddressSanitizer|runtime error:|UndefinedBehaviorSanitizer|AddressSanitizer: CHECK failed' "$file"
}

has_crash_text() {
  local file="$1"
  grep -Eq "panicked at|thread 'main' panicked|RUST_BACKTRACE" "$file"
}

clean_autojoin_probes() {
  rm -f "$ROOT"/.crips-build/adv_autojoin_a.txt \
        "$ROOT"/.crips-build/adv_autojoin_b.txt \
        "$ROOT"/.crips-build/adv_autojoin_c.txt \
        "$ROOT"/.crips-build/adv_autojoin_main.txt
}

fail=0
valid_count=0
valid_pass=0
interp_only_count=0
native_count=0
native_pass=0
leakfree_count=0
invalid_count=0
invalid_pass=0
doc_checks=0
doc_pass=0

echo "== valid adversarial fixtures =="
for f in tests/ub/adversarial/valid/*.crips; do
  [ -f "$f" ] || continue
  valid_count=$((valid_count + 1))
  name="$(basename "$f")"
  stem="${f%.crips}"
  expected_file="$stem.expected"
  phase_ok=1
  detail=""

  if [ ! -f "$expected_file" ]; then
    echo "valid $name ... FAILED (missing .expected)"
    fail=1
    continue
  fi

  out="$WORK/valid.out"
  err="$WORK/valid.err"

  # check
  echo -n "valid $name ... "
  set +e
  timeout 60 "$BIN" check "$f" >"$out" 2>"$err"
  st=$?
  set -e
  if [ "$st" -ne 0 ] || has_crash_text "$err" || has_crash_text "$out" || ! grep -q '^ok:' "$out"; then
    phase_ok=0
    detail="check failed (exit $st)"
  fi

  # interpreter tests
  echo -n ""
  if [ "$phase_ok" -eq 1 ]; then
    clean_autojoin_probes
    set +e
    timeout 60 "$BIN" test "$f" >"$out" 2>"$err"
    st=$?
    set -e
    summary="$(tail -n 1 "$out" 2>/dev/null || true)"
    if [ "$st" -ne 0 ] || has_crash_text "$err" || has_crash_text "$out"; then
      phase_ok=0
      detail="test failed (exit $st)"
    elif ! [[ "$summary" =~ ^([0-9]+[[:space:]]+passed\;\ 0[[:space:]]+failed|no\ tests)$ ]]; then
      phase_ok=0
      detail="test summary unexpected: $summary"
    fi
  fi

  # interpreter run
  if [ "$phase_ok" -eq 1 ]; then
    clean_autojoin_probes
    set +e
    timeout 60 "$BIN" run --interp "$f" >"$out" 2>"$err"
    st=$?
    set -e
    if [ "$st" -ne 0 ] || has_crash_text "$err" || has_crash_text "$out"; then
      phase_ok=0
      detail="run --interp failed (exit $st)"
    elif ! diff -u "$expected_file" "$out" >"$WORK/diff.out"; then
      phase_ok=0
      detail="interp output mismatch"
    fi
  fi

  # hidden region scheme visibility for the multiple-origin fixture
  if [ "$phase_ok" -eq 1 ] && [ "$name" = "multi_return_origins.crips" ]; then
    doc_checks=$((doc_checks + 1))
    set +e
    timeout 60 "$BIN" doc "$f" >"$WORK/doc.out" 2>"$WORK/doc.err"
    st=$?
    set -e
    count="$(grep -cF 'Region scheme (`view deps`): a, b' "$WORK/doc.out" || true)"
    if [ "$st" -eq 0 ] && [ "$count" -ge 3 ]; then
      doc_pass=$((doc_pass + 1))
    else
      phase_ok=0
      detail="doc region scheme missing a,b for pick/pick-early/pick-stored (count=$count)"
    fi
  fi

  native_note=""
  if [ "$phase_ok" -eq 1 ]; then
    if [ -f "$stem.interp_only" ]; then
      interp_only_count=$((interp_only_count + 1))
      native_note="native skipped (.interp_only)"
    else
      native_count=$((native_count + 1))
      clean_autojoin_probes
      leakopt="detect_leaks=0"
      if [ -f "$stem.leakfree" ]; then
        leakopt="detect_leaks=1"
        leakfree_count=$((leakfree_count + 1))
      fi
      set +e
      timeout 90 env "ASAN_OPTIONS=${leakopt}:abort_on_error=1:halt_on_error=1" "${ASAN_ENV[@]}" \
        "$BIN" run "$f" >"$out" 2>"$err"
      st=$?
      set -e
      if [ "$st" -ne 0 ] || has_crash_text "$err" || has_crash_text "$out"; then
        phase_ok=0
        detail="native sanitized run failed (exit $st)"
      elif sanitizer_report "$err" || sanitizer_report "$out"; then
        phase_ok=0
        detail="sanitizer report in native run"
      elif ! diff -u "$expected_file" "$out" >"$WORK/diff.out"; then
        phase_ok=0
        detail="native output mismatch"
      else
        native_pass=$((native_pass + 1))
        native_note="native sanitized ok, ${leakopt}"
      fi
    fi
  fi

  if [ "$phase_ok" -eq 1 ]; then
    valid_pass=$((valid_pass + 1))
    echo "ok (check/test/interp; $native_note)"
  else
    echo "FAILED ($detail)"
    if [ -s "$WORK/diff.out" ]; then sed -n '1,80p' "$WORK/diff.out"; fi
    if [ -s "$err" ]; then sed -n '1,80p' "$err"; fi
    if [ -s "$out" ]; then sed -n '1,80p' "$out"; fi
    fail=1
  fi
done

echo "== invalid adversarial fixtures =="
for f in tests/ub/adversarial/invalid/*.crips; do
  [ -f "$f" ] || continue
  invalid_count=$((invalid_count + 1))
  name="$(basename "$f")"
  stem="${f%.crips}"
  expected_file="$stem.expected.txt"
  echo -n "invalid $name ... "
  if [ ! -f "$expected_file" ]; then
    echo "FAILED (missing .expected.txt)"
    fail=1
    continue
  fi
  expected="$(head -n 1 "$expected_file")"
  out="$WORK/invalid.out"
  err="$WORK/invalid.err"
  set +e
  timeout 60 "$BIN" check "$f" >"$out" 2>"$err"
  st=$?
  set -e
  if [ "$st" -eq 0 ]; then
    echo "FAILED (check unexpectedly succeeded)"
    fail=1
    continue
  fi
  if has_crash_text "$err" || has_crash_text "$out"; then
    echo "FAILED (compiler panic text)"
    sed -n '1,80p' "$err"
    fail=1
    continue
  fi
  if ! cat "$err" "$out" | grep -qF -- "$expected"; then
    echo "FAILED (missing diagnostic substring: $expected)"
    sed -n '1,80p' "$err"
    fail=1
    continue
  fi
  set +e
  timeout 60 "$BIN" test "$f" >"$out" 2>"$err"
  st=$?
  set -e
  if [ "$st" -eq 0 ] || has_crash_text "$err" || has_crash_text "$out"; then
    echo "FAILED (test should reject cleanly, exit $st)"
    sed -n '1,80p' "$err"
    fail=1
    continue
  fi
  echo "rejected as expected"
  invalid_pass=$((invalid_pass + 1))
done

if [ "$fail" -eq 0 ]; then
  echo "adversarial: OK (valid=${valid_pass}/${valid_count}, native=${native_pass}/${native_count}, interp_only=${interp_only_count}, leakfree=${leakfree_count}, invalid=${invalid_pass}/${invalid_count}, doc=${doc_pass}/${doc_checks})"
  exit 0
fi
echo "adversarial: FAILED (valid=${valid_pass}/${valid_count}, native=${native_pass}/${native_count}, interp_only=${interp_only_count}, leakfree=${leakfree_count}, invalid=${invalid_pass}/${invalid_count}, doc=${doc_pass}/${doc_checks})"
exit 1
