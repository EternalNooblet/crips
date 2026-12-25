#!/usr/bin/env bash
# Self-hosted compiler parity harness.
#
# Builds build/cripsc2 (unless CRIPS_PARITY_SKIP_BUILD=1), compiles each fixture
# with the self-hosted compiler, runs the resulting binary, and compares output
# and exit status with the Rust seed compiler. Categories can be selected as
# arguments: conformance native native-fail compile-fail examples lib (default all).
set -u

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

SELF="$ROOT/build/cripsc2"
RUST="${CRIPS_RUST_BIN:-$ROOT/compiler-rust/target/release/crips}"
WORK="$ROOT/.crips-build/parity"
mkdir -p "$WORK"

if [ "${CRIPS_PARITY_SKIP_BUILD:-0}" != "1" ]; then
  bash compiler/build.sh || exit 1
fi
if [ ! -x "$SELF" ]; then
  echo "missing $SELF; run: bash compiler/build.sh" >&2
  exit 1
fi
if [ ! -x "$RUST" ]; then
  (cd compiler-rust && cargo build --release -q) || exit 1
fi

export CRIPS_SANITIZE="${CRIPS_SANITIZE:-off}"
export CRIPS_PARITY_SKIP_BUILD=1

if [ "$#" -eq 0 ]; then
  set -- conformance native native-fail compile-fail examples lib
fi

pass=0
fail=0
declare -a failed_cases=()

record() {
  local ok="$1" label="$2" detail="${3:-}"
  if [ "$ok" -eq 1 ]; then
    pass=$((pass + 1))
    printf 'ok   %s\n' "$label"
  else
    fail=$((fail + 1))
    failed_cases+=("$label")
    printf 'FAIL %s\n' "$label"
    if [ -n "$detail" ]; then
      printf '%s\n' "$detail" | sed 's/^/     /' | head -n 40
    fi
  fi
}

trim_output() {
  # Drop trailing blank lines and sanitizer's ucontext notice; keep content.
  printf '%s\n' "$1" | grep -v -E "^==[0-9]+==WARNING: ASan doesn't fully support makecontext/swapcontext functions and may produce false positives in some cases!$" || true
}

run_program_case() {
  local label="$1" file="$2" rust_mode="$3"
  local rust_out rust_rc self_out self_rc bin
  bin="$WORK/prog_$(printf '%s' "$label" | tr '/ .' '___')"
  rm -f "$bin" "$bin.c"

  rust_out="$(timeout 90 "$RUST" "$rust_mode" "$file" 2>&1)"
  rust_rc=$?
  rust_out="$(trim_output "$rust_out")"

  "$SELF" "$file" "$bin" >"$WORK/build.log" 2>&1
  self_rc=$?
  if [ "$self_rc" -ne 0 ]; then
    self_out="$(cat "$WORK/build.log")"
  else
    self_out="$(timeout 90 "$bin" 2>&1)"
    self_rc=$?
    self_out="$(trim_output "$self_out")"
  fi

  if [ "$rust_rc" -eq "$self_rc" ] && [ "$rust_out" = "$self_out" ]; then
    record 1 "$label"
  else
    local detail
    detail="$(printf 'rust (exit %s):\n%s\nself (exit %s):\n%s' "$rust_rc" "$rust_out" "$self_rc" "$self_out")"
    record 0 "$label" "$detail"
  fi
}

run_conformance() {
  local f name label
  for f in tests/conformance/*.crips; do
    [ -f "$f" ] || continue
    name="$(basename "$f" .crips)"
    label="conformance/$name"
    local bin="$WORK/test_$name"
    rm -f "$bin" "$bin.c"
    local rust_out rust_rc self_out self_rc
    rust_out="$(timeout 90 "$RUST" test "$f" 2>&1)"
    rust_rc=$?
    rust_out="$(trim_output "$rust_out")"
    self_out="$(timeout 120 "$SELF" test "$f" "$bin" 2>&1)"
    self_rc=$?
    self_out="$(trim_output "$self_out")"
    if [ "$rust_rc" -eq "$self_rc" ] && [ "$rust_out" = "$self_out" ]; then
      record 1 "$label"
    else
      local detail
      detail="$(printf 'rust (exit %s):\n%s\nself (exit %s):\n%s' "$rust_rc" "$rust_out" "$self_rc" "$self_out")"
      record 0 "$label" "$detail"
    fi
  done
}

run_examples() {
  local f name
  for f in examples/*.crips; do
    [ -f "$f" ] || continue
    name="$(basename "$f" .crips)"
    run_program_case "examples/$name" "$f" run
  done
}

run_native() {
  local f name
  for f in tests/native/*.crips; do
    [ -f "$f" ] || continue
    name="$(basename "$f" .crips)"
    run_program_case "native/$name" "$f" run
  done
}

run_native_fail() {
  local f name label expected expected_file bin self_out self_rc
  for f in tests/native_fail/*.crips; do
    [ -f "$f" ] || continue
    name="$(basename "$f" .crips)"
    label="native-fail/$name"
    expected_file="${f%.crips}.expected"
    expected=""
    if [ -f "$expected_file" ]; then
      IFS= read -r expected < "$expected_file" || true
    fi
    bin="$WORK/fail_$name"
    rm -f "$bin" "$bin.c"
    "$SELF" "$f" "$bin" >"$WORK/build.log" 2>&1
    self_rc=$?
    if [ "$self_rc" -ne 0 ]; then
      self_out="$(cat "$WORK/build.log")"
    else
      self_out="$(timeout 90 "$bin" 2>&1)"
      self_rc=$?
    fi
    self_out="$(trim_output "$self_out")"
    if [ "$self_rc" -eq 0 ]; then
      record 0 "$label" "self-hosted program unexpectedly succeeded"
    elif [ -n "$expected" ] && [[ "$self_out" != *"$expected"* ]]; then
      record 0 "$label" "$(printf 'missing expected diagnostic: %s\nself (exit %s):\n%s' "$expected" "$self_rc" "$self_out")"
    else
      record 1 "$label"
    fi
  done
}

run_compile_fail() {
  local d input expfile expected name label bin self_out self_rc
  for d in tests/compile_fail/*/; do
    [ -d "$d" ] || continue
    input="$d/input.crips"
    expfile="$d/expected.txt"
    [ -f "$input" ] || continue
    name="$(basename "$d")"
    label="compile-fail/$name"
    expected=""
    if [ -f "$expfile" ]; then
      IFS= read -r expected < "$expfile" || true
    fi
    bin="$WORK/cf_$name"
    rm -f "$bin" "$bin.c"
    self_out="$("$SELF" "$input" "$bin" 2>&1)"
    self_rc=$?
    if [ "$self_rc" -eq 0 ]; then
      record 0 "$label" "self-hosted compiler unexpectedly accepted program"
    elif [ -n "$expected" ] && [[ "$self_out" != *"$expected"* ]]; then
      record 0 "$label" "$(printf 'missing expected diagnostic: %s\nself (exit %s):\n%s' "$expected" "$self_rc" "$self_out")"
    else
      record 1 "$label"
    fi
  done
}

run_lib() {
  local f setname driver label bin self_out self_rc rust_out rust_rc
  for f in lib/*.crips; do
    [ -f "$f" ] || continue
    setname="$(basename "$f" .crips)"
    label="lib/$setname"
    driver="$WORK/lib_${setname}_driver.crips"
    printf '(set LibParity%s\n  (use %s)\n  (cane main () -> () ()))\n' "$setname" "$setname" > "$driver"
    bin="$WORK/lib_$setname"
    rm -f "$bin" "$bin.c"
    rust_out="$(timeout 90 "$RUST" run "$driver" 2>&1)"
    rust_rc=$?
    rust_out="$(trim_output "$rust_out")"
    "$SELF" "$driver" "$bin" >"$WORK/build.log" 2>&1
    self_rc=$?
    if [ "$self_rc" -ne 0 ]; then
      self_out="$(cat "$WORK/build.log")"
    else
      self_out="$(timeout 90 "$bin" 2>&1)"
      self_rc=$?
      self_out="$(trim_output "$self_out")"
    fi
    if [ "$rust_rc" -eq "$self_rc" ] && [ "$rust_out" = "$self_out" ]; then
      record 1 "$label"
    else
      local detail
      detail="$(printf 'rust (exit %s):\n%s\nself (exit %s):\n%s' "$rust_rc" "$rust_out" "$self_rc" "$self_out")"
      record 0 "$label" "$detail"
    fi
  done
}

for category in "$@"; do
  case "$category" in
    conformance) run_conformance ;;
    native) run_native ;;
    native-fail|native_fail) run_native_fail ;;
    compile-fail|compile_fail) run_compile_fail ;;
    examples) run_examples ;;
    lib) run_lib ;;
    all)
      run_conformance
      run_examples
      run_native
      run_native_fail
      run_compile_fail
      run_lib
      ;;
    *)
      echo "unknown category: $category" >&2
      exit 2
      ;;
  esac
done

printf '\nselfhost parity: %d passed, %d failed\n' "$pass" "$fail"
if [ "$fail" -ne 0 ]; then
  printf 'failed cases:\n'
  for c in "${failed_cases[@]}"; do printf '  %s\n' "$c"; done
  exit 1
fi
exit 0
