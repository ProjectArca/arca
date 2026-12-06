#!/bin/bash
# Runs the test programs of the standard library (tests/std/*.arca).
# The exit status is 1 when one of them fails.
set -uo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"

cargo build -q -p arca-cli || exit 1

failed=0
total=0
for f in tests/std/*.arca; do
  name=$(basename "$f" .arca)
  total=$((total + 1))
  out=$(./target/debug/arca-cli run "$f" 2>&1)
  code=$?
  if [ $code -eq 0 ]; then
    printf '  %-16s pass\n' "$name"
  else
    printf '  %-16s FAIL (exit %s)\n' "$name" "$code"
    printf '%s\n' "$out" | sed 's/^/      /'
    failed=$((failed + 1))
  fi
done

echo "  $((total - failed)) of $total passed"
[ $failed -eq 0 ]
