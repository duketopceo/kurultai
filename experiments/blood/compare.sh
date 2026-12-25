#!/usr/bin/env bash
# Side-by-side Blood vs Rust oracle. Blood stays off the product PATH.
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
HERE="$(cd "$(dirname "$0")" && pwd)"
if [[ -z "${BLOOD_BIN:-}" ]]; then
  for candidate in "$HOME/.local/blood/blood" "$HOME/.local/bin/blood" "$(command -v blood || true)"; do
    if [[ -x "$candidate" ]]; then
      BLOOD_BIN="$candidate"
      break
    fi
  done
fi
if [[ ! -x "${BLOOD_BIN:-}" ]]; then
  echo "Blood is not installed; set BLOOD_BIN to the blood executable" >&2
  exit 2
fi
export PATH="$(dirname "$BLOOD_BIN"):$PATH"
export KURULTAI_ENV="${KURULTAI_ENV:-dev}"

echo "== Rust unit tests for the six slices =="
(cd "$ROOT" && cargo test --locked --lib -- query::rrf eval::metrics ontology::extract ingest::dump memory::tier query::gaps)

echo "== Blood tests =="
(cd "$HERE" && blood test)

echo "== Oracle printers =="
RUST_OUT="$(mktemp)"
BLOOD_OUT="$(mktemp)"
(cd "$HERE/oracle" && cargo run --quiet) >"$RUST_OUT"
(cd "$HERE" && blood run compare.main --dev) >"$BLOOD_OUT"
python3 "$HERE/compare.py" "$RUST_OUT" "$BLOOD_OUT"
