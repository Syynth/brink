#!/usr/bin/env bash
# PROTOTYPE: score brink's ink JSON against inkjs over a tree of story.ink files.
#   npm ci   (once, in this directory)
#   ./compare-ink-json.sh ../../tests/tier1
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$1" && pwd)
[ -d "$here/node_modules/inkjs" ] || { echo "run npm ci in $here first" >&2; exit 1; }
out=$(mktemp -d)
cd "$here/../.."
cargo run --release -q -p brink-compiler --features test-util --example emit_corpus -- "$root" "$out"
cd "$here"
node compare-ink-json-layout.mjs "$out" "$root" 0
export root out
(cd "$root" && find . -name story.ink -printf '%h\n' | sed 's|^\./||' | sort) |
  xargs -P4 -I{} bash -c 'r=$(timeout 10 node compare-ink-json.mjs "$out" "$root" "{}" 2>/dev/null) || true; echo "${r:-{\"c\":\"{}\",\"k\":\"timeout\"\}}"' > "$out/scores.jsonl"
grep -o '"k":"[^"]*"' "$out/scores.jsonl" | sort | uniq -c
echo "details: $out/scores.jsonl"
