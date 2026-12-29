#!/bin/sh
# Run every cross-built macOS test executable from a Cargo JSON message stream
# in the emulated guest. Usage: run-darwin-tests.sh ARTIFACTS.jsonl
set -eu

artifacts=${1:?usage: run-darwin-tests.sh ARTIFACTS.jsonl}
macos27=${MACOS27:-macos27}
root=$(pwd -P)

executables=$(python3 - "$artifacts" <<'PYEOF'
import json, sys
for line in open(sys.argv[1]):
    try:
        msg = json.loads(line)
    except ValueError:
        continue
    if msg.get("reason") == "compiler-artifact" and msg.get("profile", {}).get("test"):
        exe = msg.get("executable")
        if exe:
            print(exe)
PYEOF
)

failed=0
count=0
for exe in $executables; do
    count=$((count + 1))
    rel=${exe#"$root"/}
    echo "=== $rel"
    if ! "$macos27" run --timeout 600 -- "$rel"; then
        failed=$((failed + 1))
    fi
done
echo "darwin guest tests: $count binaries, $failed failed"
[ "$count" -gt 0 ] && [ "$failed" -eq 0 ]
