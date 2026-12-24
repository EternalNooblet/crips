#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."

BIN=./build/cripsc2
OUT=build/selfhost-tests
mkdir -p "$OUT"

if [ ! -x "$BIN" ]; then
  echo "missing $BIN; run: bash selfhost/build.sh" >&2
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
  out="$("$BIN" "selfhost/tests/bad/$file" "$OUT/bad" 2>&1)"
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

check_ok loops_demo selfhost/tests/loops_demo.crips selfhost/tests/expected/loops_demo.out
check_ok records_choices_demo selfhost/tests/records_choices_demo.crips selfhost/tests/expected/records_choices_demo.out
check_ok import_demo selfhost/tests/import_demo.crips selfhost/tests/expected/import_demo.out
check_ok prelude_demo selfhost/tests/prelude_demo.crips selfhost/tests/expected/prelude_demo.out
check_ok generics_contracts_demo selfhost/tests/generics_contracts_demo.crips selfhost/tests/expected/generics_contracts_demo.out
check_ok generic_impl_demo selfhost/tests/generic_impl_demo.crips selfhost/tests/expected/generic_impl_demo.out
check_ok closures_demo selfhost/tests/closures_demo.crips selfhost/tests/expected/closures_demo.out
check_ok mutable_closures_demo selfhost/tests/mutable_closures_demo.crips selfhost/tests/expected/mutable_closures_demo.out
check_ok closure_lifecycle_demo selfhost/tests/closure_lifecycle_demo.crips selfhost/tests/expected/closure_lifecycle_demo.out
check_ok closure_list_ops_demo selfhost/tests/closure_list_ops_demo.crips selfhost/tests/expected/closure_list_ops_demo.out
check_ok record_closure_demo selfhost/tests/record_closure_demo.crips selfhost/tests/expected/record_closure_demo.out
check_ok shared_tasks_demo selfhost/tests/shared_tasks_demo.crips selfhost/tests/expected/shared_tasks_demo.out
check_ok task_pool_demo selfhost/tests/task_pool_demo.crips selfhost/tests/expected/task_pool_demo.out
rm -f build/selfhost-tests/auto_join_probe.txt
check_ok auto_join_demo selfhost/tests/auto_join_demo.crips selfhost/tests/expected/auto_join_demo.out
if [ ! -f build/selfhost-tests/auto_join_probe.txt ] || [ "$(cat build/selfhost-tests/auto_join_probe.txt)" != "ok" ]; then
  echo "FAIL auto_join_demo: pending task was not joined at cleanup"
  fail=$((fail + 1))
fi
check_ok path_move_demo selfhost/tests/path_move_demo.crips selfhost/tests/expected/path_move_demo.out
check_ok match_move_demo selfhost/tests/match_move_demo.crips selfhost/tests/expected/match_move_demo.out
check_ok loop_fixed_point_demo selfhost/tests/loop_fixed_point_demo.crips selfhost/tests/expected/loop_fixed_point_demo.out
check_ok unreachable_early_demo selfhost/tests/unreachable_early_demo.crips selfhost/tests/expected/unreachable_early_demo.out
check_ok nll_view_demo selfhost/tests/nll_view_demo.crips selfhost/tests/expected/nll_view_demo.out
check_ok view_origin_demo selfhost/tests/view_origin_demo.crips selfhost/tests/expected/view_origin_demo.out
check_ok closure_view_demo selfhost/tests/closure_view_demo.crips selfhost/tests/expected/closure_view_demo.out
check_ok copy_ownership_demo selfhost/tests/copy_ownership_demo.crips selfhost/tests/expected/copy_ownership_demo.out
check_ok macros_demo selfhost/tests/macros_demo.crips selfhost/tests/expected/macros_demo.out
check_ok ffi_demo selfhost/tests/ffi_demo.crips selfhost/tests/expected/ffi_demo.out

check_bad bad_type.crips "type mismatch in binding x"
check_bad bad_name.crips "unknown variable: missing-variable"
check_bad bad_call.crips "unknown name: no-such-cane"
check_bad bad_arity.crips "wrong argument count for one"
check_bad bad_arith.crips "arithmetic expects numbers"
check_bad bad_match_bool.crips "non-exhaustive match on Bool"
check_bad bad_match_choice.crips "non-exhaustive match: missing B"
check_bad bad_field.crips "unknown field: z"
check_bad bad_break.crips "break outside loop"
check_bad bad_type_name.crips "unknown type: NoSuchType"
check_bad bad_generic.crips "missing type argument for generic blueprint: Maybe"
check_bad bad_immutable.crips "put! target is immutable"
check_bad bad_missing_contract.crips "missing method 'show'"
check_bad bad_use_after_move.crips "use of moved value: tok"
check_bad bad_double_move.crips "use of moved value: tok"
check_bad bad_move_let.crips "use of moved value: tok"
check_bad bad_move_put.crips "use of moved value: b"
check_bad bad_move_constructor.crips "use of moved value: tok"
check_bad bad_double_move_call.crips "use of moved value: tok"
check_bad bad_take_param_reuse.crips "use of moved value: t"
check_bad bad_move_view_into_take.crips "cannot move a view into take parameter: p"
check_bad bad_return_view_local.crips "cannot return a view of local: p"
check_bad bad_return_view_take.crips "cannot return a view of take parameter: p"
check_bad bad_copy_noncopy_field.crips "Copy blueprint 'Boxed' has a non-Copy field"
check_bad bad_edit_conflict_live_view.crips "cannot edit p while view v is live"
check_bad bad_put_conflict_live_view.crips "cannot edit p while view v is live"
check_bad bad_path_move_branch.crips "use of moved value: t"
check_bad bad_loop_move_no_reinit.crips "use of moved value: t"
check_bad bad_loop_break_move.crips "use of moved value: t"
check_bad bad_loop_continue_move.crips "use of moved value: t"
check_bad bad_loop_read_move.crips "use of moved value: t"
check_bad bad_loop_continue_carrier.crips "use of moved value: t"
check_bad bad_loop_nested_carrier.crips "use of moved value: t"
check_bad bad_unreachable_return.crips "unreachable code after terminator"
check_bad bad_unreachable_break.crips "unreachable code after terminator"
check_bad bad_unreachable_panic.crips "unreachable code after terminator"
check_bad bad_unreachable_match_return.crips "unreachable code after terminator"
check_bad bad_match_move_arm.crips "use of moved value: t"
check_bad bad_match_guard_move.crips "use of moved value: t"
check_bad bad_view_alias_return.crips "cannot return a view of local: p"
check_bad bad_view_expr_return.crips "cannot return a view of local: p"
check_bad bad_view_onward_alias.crips "cannot edit p while view v2 is live"
check_bad bad_view_stored_field.crips "cannot edit p while view v is live"
check_bad bad_view_conditional.crips "cannot edit p while view v is live"
check_bad bad_view_closure_alias_return.crips "cannot return a view of local: p"
check_bad bad_view_helper_local_return.crips "cannot return a view of local: p"
check_bad bad_view_closure_stored_conflict.crips "cannot edit p while view h is live"
check_bad bad_view_region_mismatch.crips "cannot return a view of local: local"

echo "selfhost tests: $ok run, $bad rejected, $fail failed"
[ "$fail" -eq 0 ]
