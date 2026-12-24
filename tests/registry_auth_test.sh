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

WORK="$ROOT/.crips-build/auth-registry-test-$$"
REG="$WORK/registry"
mkdir -p "$REG" "$WORK/mathlib/src" "$WORK/mathlib/lib" "$WORK/calc/src"
cleanup() {
  if [ -n "${SERVER_PID:-}" ]; then kill "$SERVER_PID" 2>/dev/null || true; fi
  rm -rf "$WORK"
}
trap cleanup EXIT

cat > "$WORK/mathlib/crips.pkg" <<'EOF'
(package
  (name "mathlib")
  (version "1.0.0")
  (entry "src/main.crips")
  (deps))
EOF
cat > "$WORK/mathlib/src/main.crips" <<'EOF'
(set Main
  (export main)
  (cane main () -> () (println "mathlib")))
EOF
cat > "$WORK/mathlib/lib/MathLib.crips" <<'EOF'
(set MathLib
  (export quintuple)
  (cane quintuple ((x Int)) -> Int (* x 5)))
EOF

TOKEN="s3cr3t-registry-token"
"$BIN" serve-registry "$REG" --port 0 --token "$TOKEN" > "$WORK/server.log" 2>&1 &
SERVER_PID=$!
URL=""
for _ in $(seq 1 100); do
  URL="$(sed -n 's/.*at \(http:\/\/[^ ]*\).*/\1/p' "$WORK/server.log" | head -1)"
  [ -n "$URL" ] && break
  sleep 0.05
done
[ -n "$URL" ] || { echo "registry auth test FAILED: server did not start"; cat "$WORK/server.log"; exit 1; }
echo "serving $URL (token protected)"

# Missing token must fail publish.
if env -u CRIPS_REGISTRY_TOKEN "$BIN" publish "$WORK/mathlib" --registry "$URL" >/dev/null 2>&1; then
  echo "registry auth test FAILED: publish without token succeeded"
  exit 1
fi
# Wrong token must fail publish.
if CRIPS_REGISTRY_TOKEN="wrong-token" "$BIN" publish "$WORK/mathlib" --registry "$URL" >/dev/null 2>&1; then
  echo "registry auth test FAILED: publish with wrong token succeeded"
  exit 1
fi
# Correct token succeeds.
PUB="$(CRIPS_REGISTRY_TOKEN="$TOKEN" "$BIN" publish "$WORK/mathlib" --registry "$URL")"
echo "$PUB"
[[ "$PUB" == published\ mathlib\ 1.0.0\ * ]] || { echo "registry auth test FAILED: publish output"; exit 1; }

# Reads remain public.
SEARCH="$("$BIN" search mathlib --registry "$URL")"
echo "$SEARCH"
[[ "$SEARCH" == *"mathlib 1.0.0"* ]] || { echo "registry auth test FAILED: public search"; exit 1; }

cat > "$WORK/calc/crips.pkg" <<'EOF'
(package
  (name "calc")
  (version "0.1.0")
  (entry "src/main.crips")
  (deps))
EOF
cat > "$WORK/calc/src/main.crips" <<'EOF'
(set Main
  (export main)
  (use MathLib (quintuple))
  (cane main () -> ()
    (println (format "quint=~a" (quintuple 9)))))
EOF

(cd "$WORK/calc" && CRIPS_REGISTRY_TOKEN="$TOKEN" "$BIN" add mathlib --registry "$URL" >/dev/null)
OUT="$(cd "$WORK/calc" && CRIPS_REGISTRY_TOKEN="$TOKEN" "$BIN" run .)"
echo "$OUT"
[[ "$OUT" == "quint=45" ]] || { echo "registry auth test FAILED: run output"; exit 1; }
echo "registry auth test: PASS"
