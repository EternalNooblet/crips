#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

BIN="${CRIPS_BIN:-./build/cripsc2}"
OUT="${CRIPS_TEST_OUT:-build/compiler-tests}"
mkdir -p "$OUT"

if [ ! -x "$BIN" ]; then
  echo "missing $BIN; run: bash compiler/build.sh" >&2
  exit 1
fi

fail=0
ok=0
bad=0

check_ok() {
  local name="$1" src="$2" expected="$3"
  if ! "$BIN" "$src" "$OUT/$name" >/dev/null; then
    echo "FAIL compile $src"
    fail=$((fail + 1))
    return
  fi
  local got
  got="$("$OUT/$name")"
  if [ "$got" != "$(cat "$expected")" ]; then
    echo "FAIL output $src"
    echo "expected:"
    cat "$expected"
    echo "got:"
    printf '%s\n' "$got"
    fail=$((fail + 1))
  else
    echo "ok $name"
    ok=$((ok + 1))
  fi
}

check_bad() {
  local file="$1" needle="$2" out rc
  set +e
  out="$("$BIN" "compiler/tests/bad/$file" "$OUT/bad" 2>&1)"
  rc=$?
  set -e
  if [ "$rc" -eq 0 ]; then
    echo "FAIL $file: compiler accepted bad program"
    fail=$((fail + 1))
  elif [[ "$out" != *"$needle"* ]]; then
    echo "FAIL $file: missing diagnostic '$needle'"
    echo "  got: $out"
    fail=$((fail + 1))
  else
    echo "ok reject $file"
    bad=$((bad + 1))
  fi
}

check_ok loops_demo compiler/tests/loops_demo.crips compiler/tests/expected/loops_demo.out
check_ok records_choices_demo compiler/tests/records_choices_demo.crips compiler/tests/expected/records_choices_demo.out
check_ok import_demo compiler/tests/import_demo.crips compiler/tests/expected/import_demo.out
check_ok prelude_demo compiler/tests/prelude_demo.crips compiler/tests/expected/prelude_demo.out
check_ok generics_contracts_demo compiler/tests/generics_contracts_demo.crips compiler/tests/expected/generics_contracts_demo.out
check_ok generic_impl_demo compiler/tests/generic_impl_demo.crips compiler/tests/expected/generic_impl_demo.out
check_ok closures_demo compiler/tests/closures_demo.crips compiler/tests/expected/closures_demo.out
check_ok mutable_closures_demo compiler/tests/mutable_closures_demo.crips compiler/tests/expected/mutable_closures_demo.out
check_ok closure_lifecycle_demo compiler/tests/closure_lifecycle_demo.crips compiler/tests/expected/closure_lifecycle_demo.out
check_ok closure_list_ops_demo compiler/tests/closure_list_ops_demo.crips compiler/tests/expected/closure_list_ops_demo.out
check_ok record_closure_demo compiler/tests/record_closure_demo.crips compiler/tests/expected/record_closure_demo.out
check_ok shared_tasks_demo compiler/tests/shared_tasks_demo.crips compiler/tests/expected/shared_tasks_demo.out
check_ok task_pool_demo compiler/tests/task_pool_demo.crips compiler/tests/expected/task_pool_demo.out
rm -f build/compiler-tests/auto_join_probe.txt
check_ok auto_join_demo compiler/tests/auto_join_demo.crips compiler/tests/expected/auto_join_demo.out
if [ ! -f build/compiler-tests/auto_join_probe.txt ] || [ "$(cat build/compiler-tests/auto_join_probe.txt)" != "ok" ]; then
  echo "FAIL auto_join_demo: pending task was not joined at cleanup"
  fail=$((fail + 1))
fi
check_ok path_move_demo compiler/tests/path_move_demo.crips compiler/tests/expected/path_move_demo.out
check_ok match_move_demo compiler/tests/match_move_demo.crips compiler/tests/expected/match_move_demo.out
check_ok loop_fixed_point_demo compiler/tests/loop_fixed_point_demo.crips compiler/tests/expected/loop_fixed_point_demo.out
check_ok unreachable_early_demo compiler/tests/unreachable_early_demo.crips compiler/tests/expected/unreachable_early_demo.out
check_ok nll_view_demo compiler/tests/nll_view_demo.crips compiler/tests/expected/nll_view_demo.out
check_ok view_origin_demo compiler/tests/view_origin_demo.crips compiler/tests/expected/view_origin_demo.out
check_ok closure_view_demo compiler/tests/closure_view_demo.crips compiler/tests/expected/closure_view_demo.out
check_ok copy_ownership_demo compiler/tests/copy_ownership_demo.crips compiler/tests/expected/copy_ownership_demo.out
check_ok macros_demo compiler/tests/macros_demo.crips compiler/tests/expected/macros_demo.out

check_bad bad_type.crips "type mismatch in binding x"
check_bad bad_name.crips "unknown name 'missing-variable'"
check_bad bad_call.crips "unknown name: no-such-cane"
check_bad bad_arity.crips "expects 1 argument(s), got 2"
check_bad bad_arith.crips "arithmetic expects numbers"
check_bad bad_match_bool.crips "non-exhaustive match on Bool"
check_bad bad_match_choice.crips "non-exhaustive match: missing B"
check_bad bad_field.crips "unknown field: z"
check_bad bad_break.crips "break outside loop"
check_bad bad_type_name.crips "unknown type: NoSuchType"
check_bad bad_generic.crips "missing type argument for generic blueprint: Maybe"
check_bad bad_immutable.crips "put! target is immutable"
check_bad bad_missing_contract.crips "missing method 'show'"
check_bad bad_use_after_move.crips "was moved"
check_bad bad_double_move.crips "was moved"
check_bad bad_move_let.crips "was moved"
check_bad bad_move_put.crips "was moved"
check_bad bad_move_constructor.crips "was moved"
check_bad bad_double_move_call.crips "was moved"
check_bad bad_take_param_reuse.crips "was moved"
check_bad bad_move_view_into_take.crips "cannot move a view into take parameter: p"
check_bad bad_return_view_local.crips "cannot return a view of local: p"
check_bad bad_return_view_take.crips "cannot return a view of take parameter: p"
check_bad bad_copy_noncopy_field.crips "Copy blueprint 'Boxed' has a non-Copy field"
check_bad bad_edit_conflict_live_view.crips "cannot edit p while view v is live"
check_bad bad_put_conflict_live_view.crips "cannot edit p while view v is live"
check_bad bad_path_move_branch.crips "was moved"
check_bad bad_loop_move_no_reinit.crips "was moved"
check_bad bad_loop_break_move.crips "was moved"
check_bad bad_loop_continue_move.crips "was moved"
check_bad bad_loop_read_move.crips "was moved"
check_bad bad_loop_continue_carrier.crips "was moved"
check_bad bad_loop_nested_carrier.crips "was moved"
check_bad bad_unreachable_return.crips "unreachable code after terminator"
check_bad bad_unreachable_break.crips "unreachable code after terminator"
check_bad bad_unreachable_panic.crips "unreachable code after terminator"
check_bad bad_unreachable_match_return.crips "unreachable code after terminator"
check_bad bad_match_move_arm.crips "was moved"
check_bad bad_match_guard_move.crips "was moved"
check_bad bad_view_alias_return.crips "cannot return a view of local: p"
check_bad bad_view_expr_return.crips "cannot return a view of local: p"
check_bad bad_view_onward_alias.crips "cannot edit p while view v2 is live"
check_bad bad_view_stored_field.crips "cannot edit p while view v is live"
check_bad bad_view_conditional.crips "cannot edit p while view v is live"
check_bad bad_view_closure_alias_return.crips "cannot return a view of local: p"
check_bad bad_view_helper_local_return.crips "cannot return a view of local: p"
check_bad bad_view_closure_stored_conflict.crips "cannot edit p while view h is live"
check_bad bad_view_region_mismatch.crips "cannot return a view of local: local"

conf_ok=0
check_conf() {
  local name="$1" file="$2" out rc
  set +e
  out="$("$BIN" test "$file" "$OUT/conf_$name" 2>&1)"
  rc=$?
  set -e
  if [ "$rc" -ne 0 ]; then
    echo "FAIL conformance $file"
    printf '%s\n' "$out" | tail -n 5
    fail=$((fail + 1))
  elif [[ "$out" != *"0 failed"* && "$out" != *"no tests"* ]]; then
    echo "FAIL conformance $file: missing passing summary"
    printf '%s\n' "$out" | tail -n 5
    fail=$((fail + 1))
  else
    echo "ok conf $name"
    conf_ok=$((conf_ok + 1))
  fi
}

check_conf AnyContractArgs tests/conformance/AnyContractArgs.crips
check_conf AnyGeneric tests/conformance/AnyGeneric.crips
check_conf ContractsAdvanced tests/conformance/ContractsAdvanced.crips
check_conf BorrowPrecisionContractDynamic tests/conformance/BorrowPrecisionContractDynamic.crips
check_conf BorrowPrecisionNll tests/conformance/BorrowPrecisionNll.crips
check_conf BorrowPrecisionFixedPoint tests/conformance/BorrowPrecisionFixedPoint.crips
check_conf RegionInference tests/conformance/RegionInference.crips
check_conf SimdTests tests/conformance/SimdTests.crips
check_conf StringsAllocator tests/conformance/StringsAllocator.crips
check_conf TransferShare tests/conformance/TransferShare.crips
check_conf Unsafe tests/conformance/Unsafe.crips
check_conf ConstStatic tests/conformance/ConstStatic.crips
check_conf MacroHygieneTests tests/conformance/MacroHygieneTests.crips
check_conf ConcurrencyInterp tests/conformance/ConcurrencyInterp.crips
check_conf AsyncIOTests tests/conformance/AsyncIOTests.crips
check_conf Stdlib tests/conformance/Stdlib.crips
check_conf StdlibExtra tests/conformance/StdlibExtra.crips
check_conf ViewClosureFields tests/conformance/ViewClosureFields.crips
check_conf ErrorFrom tests/conformance/ErrorFrom.crips
check_conf ContractViewSchemes tests/conformance/ContractViewSchemes.crips

check_cf() {
  local dir="$1" file="tests/compile_fail/$1/input.crips" expected out rc
  expected="$(head -n 1 "tests/compile_fail/$dir/expected.txt")"
  set +e
  out="$("$BIN" "check" "$file" 2>&1)"
  rc=$?
  set -e
  if [ "$rc" -eq 0 ]; then
    echo "FAIL compile_fail/$dir: accepted"
    fail=$((fail + 1))
  elif [[ "$out" != *"$expected"* ]]; then
    echo "FAIL compile_fail/$dir: missing '$expected'"
    fail=$((fail + 1))
  else
    echo "ok reject compile_fail/$dir"
    bad=$((bad + 1))
  fi
}

for d in tests/compile_fail/*/; do
  [ -f "$d/input.crips" ] || continue
  check_cf "$(basename "$d")"
done

echo "compiler tests: $ok run, $conf_ok conformance, $bad rejected, $fail failed"
[ "$fail" -eq 0 ]
