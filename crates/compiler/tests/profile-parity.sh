#!/usr/bin/env bash
# Run from any directory. Compare full deliveries, including the compiler report and all pack hashes.
set -euo pipefail
cd "$(dirname "$0")/../../.."
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
for profile in dev release; do
    compiler=(cargo run --locked --quiet --profile "$profile" --bin tickstage-compile --)
    for project in prism-choir paper-party-ai; do
        "${compiler[@]}" compile "examples/projects/$project" --targets studio-combat --out "$tmp/$profile" >/dev/null
        "${compiler[@]}" verify "$tmp/$profile/$project/studio-combat" >/dev/null
    done
done
diff -rq "$tmp/dev" "$tmp/release"
