#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

BIN=./build/cripsc2
OUT=build/selfhost-tests-sanitized
mkdir -p "$OUT"

if [ ! -x "$BIN" ]; then
  echo "missing $BIN; run: bash selfhost/build.sh" >&2
  exit 1
fi

tests=(mutable_closures_demo closure_lifecycle_demo closure_list_ops_demo record_closure_demo shared_tasks_demo task_pool_demo)
for t in "${tests[@]}"; do
  CRIPS_SANITIZE=1 "$BIN" "selfhost/tests/$t.crips" "$OUT/$t" >/dev/null
  for w in 1 2; do
    got="$(ASAN_OPTIONS=detect_leaks=1:abort_on_error=1 CRIPS_WORKERS=$w "$OUT/$t")"
    if [ "$got" != "$(cat "selfhost/tests/expected/$t.out")" ]; then
      echo "FAIL sanitized $t (workers=$w)" >&2
      exit 1
    fi
    echo "ok sanitized $t (workers=$w)"
  done
done

if [ "${SELFHOST_TSAN:-0}" = "1" ]; then
  tsan_tests=(shared_tasks_demo task_pool_demo)
  for t in "${tsan_tests[@]}"; do
    CRIPS_SANITIZE=xthread "$BIN" "selfhost/tests/$t.crips" "$OUT/${t}_tsan" >/dev/null
    for w in 1 2; do
      got="$(TSAN_OPTIONS=halt_on_error=1 CRIPS_WORKERS=$w "$OUT/${t}_tsan")"
      if [ "$got" != "$(cat "selfhost/tests/expected/$t.out")" ]; then
        echo "FAIL tsan $t (workers=$w)" >&2
        exit 1
      fi
      echo "ok tsan $t (workers=$w)"
    done
  done
fi

echo "selfhost sanitized tests: ok"
