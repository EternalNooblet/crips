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

WORK="$ROOT/.crips-build/https-registry-test-$$"
REG="$WORK/registry"
mkdir -p "$REG" "$WORK/mathlib/src" "$WORK/mathlib/lib" "$WORK/calc/src"
cleanup() {
  if [ -n "${SERVER_PID:-}" ]; then kill "$SERVER_PID" 2>/dev/null || true; fi
  rm -rf "$WORK"
}
trap cleanup EXIT

openssl req -x509 -newkey rsa:2048 -nodes \
  -keyout "$WORK/key.pem" -out "$WORK/cert.pem" -days 2 \
  -subj "/CN=localhost" \
  -addext "subjectAltName=DNS:localhost,IP:127.0.0.1" >/dev/null 2>&1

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
  (export quadruple)
  (cane quadruple ((x Int)) -> Int (* x 4)))
EOF

"$BIN" serve-registry "$REG" --port 0 --tls-cert "$WORK/cert.pem" --tls-key "$WORK/key.pem" > "$WORK/server.log" 2>&1 &
SERVER_PID=$!
URL=""
for _ in $(seq 1 100); do
  URL="$(sed -n 's/.*at \(https:\/\/[^ ]*\).*/\1/p' "$WORK/server.log" | head -1)"
  [ -n "$URL" ] && break
  sleep 0.05
done
[ -n "$URL" ] || { echo "registry HTTPS test FAILED: server did not start"; cat "$WORK/server.log"; exit 1; }
echo "serving $URL"

# Self-signed certificate must be rejected unless explicitly trusted.
if env -u CRIPS_CAFILE "$BIN" publish "$WORK/mathlib" --registry "$URL" >/dev/null 2>&1; then
  echo "registry HTTPS test FAILED: untrusted certificate was accepted"
  exit 1
fi

export CRIPS_CAFILE="$WORK/cert.pem"
PUB="$("$BIN" publish "$WORK/mathlib" --registry "$URL")"
echo "$PUB"
[[ "$PUB" == published\ mathlib\ 1.0.0\ * ]] || { echo "registry HTTPS test FAILED: publish output"; exit 1; }

SEARCH="$("$BIN" search mathlib --registry "$URL")"
echo "$SEARCH"
[[ "$SEARCH" == *"mathlib 1.0.0"* ]] || { echo "registry HTTPS test FAILED: search"; exit 1; }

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
  (use MathLib (quadruple))
  (cane main () -> ()
    (println (format "quad=~a" (quadruple 11)))))
EOF

(cd "$WORK/calc" && "$BIN" add mathlib --registry "$URL" >/dev/null)
OUT="$(cd "$WORK/calc" && "$BIN" run .)"
echo "$OUT"
[[ "$OUT" == "quad=44" ]] || { echo "registry HTTPS test FAILED: run output"; exit 1; }
echo "registry HTTPS test: PASS"
