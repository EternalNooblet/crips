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

WORK="$ROOT/.crips-build/registry-test-$$"
REG="$WORK/registry"
cleanup() {
  rm -rf "$WORK"
}
trap cleanup EXIT

mkdir -p "$WORK"
fail() {
  echo "registry test FAILED: $*" >&2
  exit 1
}

# 1. Create a package with `crips new`, turn it into a reusable library package.
"$BIN" new "$WORK/mathlib" >/dev/null
cat > "$WORK/mathlib/crips.pkg" <<'EOF'
(package
  (name "mathlib")
  (version "1.0.0")
  (entry "src/main.crips")
  (deps))
EOF
mkdir -p "$WORK/mathlib/lib"
cat > "$WORK/mathlib/lib/MathLib.crips" <<'EOF'
(set MathLib
  (export triple)
  (cane triple ((x Int)) -> Int (* x 3)))
EOF

# 2. Publish, and check content-addressed blob + metadata index exist.
PUB="$("$BIN" publish "$WORK/mathlib" --registry "$REG")"
echo "$PUB"
[[ "$PUB" == published\ mathlib\ 1.0.0\ * ]] || fail "unexpected publish output: $PUB"
HASH="$(printf '%s\n' "$PUB" | awk '{print $4}')"
[ -f "$REG/blobs/$HASH" ] || fail "missing content-addressed blob"
[ -f "$REG/index.sexpr" ] || fail "missing registry index"
[ -f "$REG/packages/mathlib/1.0.0.sexpr" ] || fail "missing version metadata"

# Immutability: republishing same version with changed content must fail.
echo "; changed" >> "$WORK/mathlib/lib/MathLib.crips"
if "$BIN" publish "$WORK/mathlib" --registry "$REG" >/dev/null 2>&1; then
  fail "republishing changed 1.0.0 should fail"
fi
# Restore original content, then publish a second immutable version.
cat > "$WORK/mathlib/lib/MathLib.crips" <<'EOF'
(set MathLib
  (export triple)
  (cane triple ((x Int)) -> Int (* x 3)))
EOF
cat > "$WORK/mathlib/crips.pkg" <<'EOF'
(package
  (name "mathlib")
  (version "1.1.0")
  (entry "src/main.crips")
  (deps))
EOF
"$BIN" publish "$WORK/mathlib" --registry "$REG" >/dev/null

# 3. Publish a package that depends on mathlib@1.0.0.
"$BIN" new "$WORK/calc" >/dev/null
cat > "$WORK/calc/crips.pkg" <<'EOF'
(package
  (name "calc")
  (version "0.2.0")
  (entry "src/main.crips")
  (deps
    (dep "mathlib" (version "1.0.0"))))
EOF
mkdir -p "$WORK/calc/lib"
cat > "$WORK/calc/lib/Calc.crips" <<'EOF'
(set Calc
  (export six)
  (use MathLib (triple))
  (cane six () -> Int (triple 2)))
EOF
"$BIN" publish "$WORK/calc" --registry "$REG" >/dev/null

# 4. Search lists entries (and uses CRIPS_REGISTRY env when no flag given).
SEARCH="$("$BIN" search mathlib --registry "$REG")"
echo "$SEARCH"
printf '%s\n' "$SEARCH" | grep -q '^mathlib 1.0.0 ' || fail "search missing mathlib 1.0.0"
printf '%s\n' "$SEARCH" | grep -q '^mathlib 1.1.0 ' || fail "search missing mathlib 1.1.0"
ENV_SEARCH="$(CRIPS_REGISTRY="$REG" "$BIN" search calc)"
printf '%s\n' "$ENV_SEARCH" | grep -q '^calc 0.2.0 ' || fail "env registry search failed"

# 5. `crips add` updates crips.pkg, installs vendor tree + lock, and runs.
"$BIN" new "$WORK/app" >/dev/null
ADD_OUT="$(cd "$WORK/app" && "$BIN" add calc@0.2.0 --registry "$REG")"
echo "$ADD_OUT"
grep -q '(dep "calc" (version "0.2.0"))' "$WORK/app/crips.pkg" || fail "add did not update manifest"
[ -d "$WORK/app/.crips/vendor/calc-0.2.0" ] || fail "calc not vendored"
[ -d "$WORK/app/.crips/vendor/mathlib-1.0.0" ] || fail "transitive mathlib dep not vendored"
grep -q '(dep "calc" "0.2.0" ' "$WORK/app/crips.lock" || fail "lock missing calc"
grep -q '(dep "mathlib" "1.0.0" ' "$WORK/app/crips.lock" || fail "lock missing transitive mathlib"
cat > "$WORK/app/src/main.crips" <<'EOF'
(set Main
  (export main)
  (use Calc (six))
  (cane main () -> ()
    (println (format "six=~a" (six)))))
EOF
OUT="$(cd "$WORK/app" && "$BIN" run "$WORK/app")"
echo "$OUT"
[ "$OUT" = "six=6" ] || fail "native run output: $OUT"
OUTI="$(cd "$WORK/app" && "$BIN" run --interp "$WORK/app")"
[ "$OUTI" = "six=6" ] || fail "interp run output: $OUTI"
(cd "$WORK/app" && "$BIN" check "$WORK/app" >/dev/null)

# 6. `crips install` without version picks newest (mathlib 1.1.0) and installs.
"$BIN" new "$WORK/app2" >/dev/null
INSTALL_OUT="$(cd "$WORK/app2" && "$BIN" install mathlib --registry "$REG")"
echo "$INSTALL_OUT"
printf '%s\n' "$INSTALL_OUT" | grep -q '^installed mathlib 1.1.0 ' || fail "install did not pick latest version"
[ -d "$WORK/app2/.crips/vendor/mathlib-1.1.0" ] || fail "mathlib 1.1.0 not vendored"
grep -q '(dep "mathlib" "1.1.0" ' "$WORK/app2/crips.lock" || fail "install lock missing dep"
cat > "$WORK/app2/src/main.crips" <<'EOF'
(set Main
  (export main)
  (use MathLib (triple))
  (cane main () -> ()
    (println (format "triple=~a" (triple 7)))))
EOF
OUT2="$(cd "$WORK/app2" && "$BIN" run "$WORK/app2")"
[ "$OUT2" = "triple=21" ] || fail "install run output: $OUT2"

# Hash verification: tampering with a vendored dependency is rejected.
echo "; tampered" >> "$WORK/app2/.crips/vendor/mathlib-1.1.0/lib/MathLib.crips"
if (cd "$WORK/app2" && "$BIN" check "$WORK/app2" >/dev/null 2>&1); then
  fail "tampered vendor hash was accepted"
fi
(cd "$WORK/app2" && "$BIN" install mathlib@1.1.0 --registry "$REG" >/dev/null)
(cd "$WORK/app2" && "$BIN" check "$WORK/app2" >/dev/null)

# 7. Tooling depth: doc --check and profile.
cat > "$WORK/good.md" <<'EOF'
# Example

```scheme
(set Example
  (export main)
  (cane main () -> ()
    (println "ok")))
```
EOF
cat > "$WORK/bad.md" <<'EOF'
# Broken

```scheme
(set Broken
  (export main)
  (cane main () -> ()
    (+ 1 "no")))
```
EOF
(cd "$WORK" && "$BIN" doc --check good.md >/dev/null)
if (cd "$WORK" && "$BIN" doc --check bad.md >/dev/null 2>&1); then
  fail "doc --check accepted invalid example"
fi
PROFILE_OUT="$(cd "$WORK" && "$BIN" profile "$WORK/app/src/main.crips" --runs 1)"
echo "$PROFILE_OUT"
printf '%s\n' "$PROFILE_OUT" | grep -q 'profile .*binary' || fail "profile binary report missing"
printf '%s\n' "$PROFILE_OUT" | grep -q 'median' || fail "profile timing missing"

echo "registry test: PASS"
