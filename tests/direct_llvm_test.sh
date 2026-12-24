#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

BIN="${CRIPS_BIN:-$ROOT/compiler/target/debug/crips}"
if [ ! -x "$BIN" ]; then
  BIN="$ROOT/compiler/target/release/crips"
fi
if [ ! -x "$BIN" ]; then
  cargo build --manifest-path "$ROOT/compiler/Cargo.toml" -q
  BIN="$ROOT/compiler/target/debug/crips"
fi

WORK="$ROOT/.crips-build/direct-llvm-test-$$"
mkdir -p "$WORK"
trap 'rm -rf "$WORK"' EXIT

expect_panic() {
  local name="$1"
  local src="$2"
  local expected="$3"
  printf '%s\n' "$src" > "$WORK/$name.crips"
  "$BIN" build "$WORK/$name.crips" -o "$WORK/$name" --backend llvm
  set +e
  exec 3>&2
  exec 2>/dev/null
  "$WORK/$name" >"$WORK/$name.out" 2>"$WORK/$name.err"
  local rc=$?
  exec 2>&3
  exec 3>&-
  set -e
  if [ "$rc" -eq 0 ]; then
    echo "direct LLVM test FAILED: $name did not panic"
    exit 1
  fi
  if ! grep -q "$expected" "$WORK/$name.err"; then
    echo "direct LLVM test FAILED: $name missing panic message"
    cat "$WORK/$name.err"
    exit 1
  fi
}

"$BIN" build tests/direct_llvm/basic.crips -o "$WORK/basic" --backend llvm --emit-llvm-ir "$WORK/basic.ll"
if ! grep -q 'llvm.sadd.with.overflow' "$WORK/basic.ll"; then
  echo "direct LLVM test FAILED: emitted IR lacks checked arithmetic intrinsics"
  exit 1
fi
if ! grep -q 'define i32 @main' "$WORK/basic.ll"; then
  echo "direct LLVM test FAILED: emitted IR lacks main wrapper"
  exit 1
fi
OUT="$("$WORK/basic")"
EXPECTED=$'direct-llvm-ok\n55\n55'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: basic output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/control.crips -o "$WORK/control" --backend llvm
OUT="$("$WORK/control")"
EXPECTED=$'5\ncontrol-ok'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: control output"; echo "$OUT"; exit 1; }

"$BIN" build examples/hello.crips -o "$WORK/hello" --backend llvm
OUT="$("$WORK/hello")"
[ "$OUT" = "hello crips 42" ] || { echo "direct LLVM test FAILED: hello example output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/text.crips -o "$WORK/text" --backend llvm
OUT="$("$WORK/text")"
EXPECTED=$'abcd/4/true/7\nutf8=5/true'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: text output"; echo "$OUT"; exit 1; }

cat > "$WORK/overflow.crips" <<'EOF'
(set DirectLLVMOverflow
  (export main)
  (cane main () -> ()
    (println (int->text (+ 9223372036854775807 1)))))
EOF
"$BIN" build "$WORK/overflow.crips" -o "$WORK/overflow" --backend llvm
set +e
exec 3>&2
exec 2>/dev/null
"$WORK/overflow" >"$WORK/out" 2>"$WORK/err"
RC=$?
exec 2>&3
set -e
if [ "$RC" -eq 0 ]; then
  echo "direct LLVM test FAILED: checked overflow did not panic"
  exit 1
fi
if ! grep -q 'panic: arithmetic error' "$WORK/err"; then
  echo "direct LLVM test FAILED: missing overflow panic message"
  cat "$WORK/err"
  exit 1
fi

"$BIN" build tests/direct_llvm/float.crips -o "$WORK/float" --backend llvm --emit-llvm-ir "$WORK/float.ll"
if ! grep -q 'fadd' "$WORK/float.ll" || ! grep -q 'fcmp' "$WORK/float.ll"; then
  echo "direct LLVM test FAILED: float IR lacks floating point ops"
  exit 1
fi
OUT="$("$WORK/float")"
EXPECTED=$'arith=4/1/3.75/1.66666666666667\ncmp=true/true/true/true/true/true\nabsmm=3.5/-1.5/2.5\nfn=7.5/-1\n3.5\nf32=1.5/1.5/2\nneg=-2.5 inf=true nan=true'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: float output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/match.crips -o "$WORK/match" --backend llvm
OUT="$("$WORK/match")"
EXPECTED=$'zero-or-three/one/two/zero-or-three\nnegative/other:9\ng=-1/5/55/-1\nb=1/0\nm=yes/10\nloop=8/20/4'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: match output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/ranges.crips -o "$WORK/ranges" --backend llvm
OUT="$("$WORK/ranges")"
EXPECTED=$'sum=10\nempty=0/-2\nevens=3\nbreak=5\nnested=20'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: ranges output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/char_text.crips -o "$WORK/char_text" --backend llvm
OUT="$("$WORK/char_text")"
EXPECTED=$'codes=65/233\nchars=A/é\nfrom=!/é/1\ntrim=[hi]/2\neq=true/true/false\ncharcmp=true/true\nempty=true/false'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: char/text output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/records.crips -o "$WORK/records" --backend llvm --emit-llvm-ir "$WORK/records.ll"
if ! grep -q '%crips_bp_DirectLLVMRecords_Point = type' "$WORK/records.ll"; then
  echo "direct LLVM test FAILED: record IR lacks named blueprint struct"
  exit 1
fi
OUT="$("$WORK/records")"
EXPECTED=$'point=3/4/37\nput=5/10/15\nline=1/4/10\nmoved=15/8/15\nmatch=true/false/10/true/false\neqline=true/false\nlabel=hi/true/false\nmarker=1'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: records output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/choices.crips -o "$WORK/choices" --backend llvm
OUT="$("$WORK/choices")"
EXPECTED=$'area=12/12/0\ndesc=circle:1.5/bad/square/dot\nkind=square/rect/circle:1/dot\nround=true/false\nnested=circle-in:2/rect-in:1/2/dot-in/two:9\nwrapped=9/-1\nsame=true/true/false\nnote=x/true/false\nvar=6\ntoggle=off\neven-sum=12'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: choices output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/lists.crips -o "$WORK/lists" --backend llvm --emit-llvm-ir "$WORK/lists.ll"
if ! grep -q '%crips_list_i64 = type' "$WORK/lists.ll"; then
  echo "direct LLVM test FAILED: list IR lacks monomorphized list type"
  exit 1
fi
OUT="$("$WORK/lists")"
EXPECTED=$'ints=24/4/5/false\ntexts=3/ccc/true\nchars=6\nloop=2\npoints=10/60\nclear=0/true\nreuse=1/99'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: lists output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/outcome.crips -o "$WORK/outcome" --backend llvm --emit-llvm-ir "$WORK/outcome.ll"
if ! grep -q '%crips_outcome_i64_Problem = type' "$WORK/outcome.ll"; then
  echo "direct LLVM test FAILED: outcome IR lacks monomorphized outcome type"
  exit 1
fi
OUT="$("$WORK/outcome")"
EXPECTED=$'ok=5\nerr=error/bad/0\nconv=error/boom/0\nctx=root/2/ctx/extra\ndefault=99\nunit=true\nvar=later\nunwrap=4/9/true'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: outcome output"; echo "$OUT"; exit 1; }

"$BIN" build tests/direct_llvm/outcome_main.crips -o "$WORK/outcome_main" --backend llvm
set +e
OUT="$("$WORK/outcome_main")"
RC=$?
set -e
if [ "$OUT" != "main-ok" ] || [ "$RC" -ne 7 ]; then
  echo "direct LLVM test FAILED: outcome main exit/output (rc=$RC)"
  echo "$OUT"
  exit 1
fi

"$BIN" build tests/direct_llvm/closures.crips -o "$WORK/closures" --backend llvm --emit-llvm-ir "$WORK/closures.ll"
if ! grep -q '%crips_closure = type' "$WORK/closures.ll" || ! grep -q 'crips_lambda_' "$WORK/closures.ll"; then
  echo "direct LLVM test FAILED: closure IR lacks closure type/thunks"
  exit 1
fi
OUT="$("$WORK/closures")"
EXPECTED=$'apply=6/10/3/9\nreturned=15/101/11/21\nnested=6/111\ntext=hi there\nrecord=7\nsnapshot=15\nlistsnap=2/99\nrecordfn=15/times5\nchoicefn=15/0\nlistfn=7/20\nmap=3/1/9'
[ "$OUT" = "$EXPECTED" ] || { echo "direct LLVM test FAILED: closures output"; echo "$OUT"; exit 1; }

expect_panic listat '(set DirectLLVMListAt
  (export main)
  (cane main () -> ()
    (var xs (list 1 2 3))
    (println (int->text (at xs 3)))))' 'panic: list index out of bounds'

expect_panic listatneg '(set DirectLLVMListAtNeg
  (export main)
  (cane main () -> ()
    (var xs (list 1 2 3))
    (println (int->text (at xs -1)))))' 'panic: list index out of bounds'

expect_panic listset '(set DirectLLVMListSet
  (export main)
  (cane main () -> ()
    (var xs (list 1 2 3))
    (set-at! xs 5 1)))' 'panic: list index out of bounds'

expect_panic listpop '(set DirectLLVMListPop
  (export main)
  (cane main () -> ()
    (var xs (list 1))
    (pop! xs)
    (pop! xs)
    ()))' 'panic: pop on empty list'

expect_panic outcomemainerr '(set DirectLLVMOutcomeMainErr
  (export main)
  (cane main () -> (Outcome Int Text)
    (Err "main boom")))' 'error: main boom'

expect_panic outcomemainprob '(set DirectLLVMOutcomeMainProb
  (export main)
  (cane main () -> (Outcome Int Problem)
    (Err (problem "bad-main" 4))))' 'error: bad-main'

expect_panic divzero '(set DirectLLVMDivZero
  (export main)
  (cane main () -> ()
    (println (int->text (/ 7 0)))))' 'panic: arithmetic error'

expect_panic modzero '(set DirectLLVMModZero
  (export main)
  (cane main () -> ()
    (println (int->text (% 7 0)))))' 'panic: arithmetic error'

expect_panic divoverflow '(set DirectLLVMDivOverflow
  (export main)
  (cane main () -> ()
    (println (int->text (/ -9223372036854775808 -1)))))' 'panic: arithmetic error'

echo "direct LLVM backend test: PASS"
