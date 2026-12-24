#!/usr/bin/env bash
# Build and run examples and selected workloads with AddressSanitizer + UBSan,
# including leak detection now that deterministic/tracked cleanup lands.
set -euo pipefail
cd "$(dirname "$0")/.."
CRIPS=./compiler/target/debug/crips
fail=0
for f in examples/hello.crips examples/bank.crips examples/word_count.crips examples/shapes.crips examples/macros.crips examples/stacks.crips examples/ffi_abs.crips examples/tasks.crips; do
  echo -n "sanitize $f ... "
  if ASAN_OPTIONS=detect_leaks=1:abort_on_error=1 CRIPS_SANITIZE=1 "$CRIPS" run "$f" >/dev/null 2>".crips-build/san.err"; then
    if grep -q "ERROR: AddressSanitizer\|runtime error:" .crips-build/san.err; then
      echo "SANITIZER REPORT"
      cat .crips-build/san.err
      fail=1
    else
      echo "ok"
    fi
  else
    echo "FAILED"
    cat .crips-build/san.err
    fail=1
  fi
done
for f in tests/compile_fail/use_after_move_take/input.crips tests/compile_fail/return_view_of_local/input.crips; do
  echo -n "sanitize-check $f ... "
  if "$CRIPS" check "$f" >/dev/null 2>&1; then
    echo "UNEXPECTED PASS"; fail=1
  else
    echo "rejected as expected"
  fi
done
if [ "$fail" -ne 0 ]; then echo "SANITIZE FAILED"; exit 1; fi
echo "sanitize: all clean"
