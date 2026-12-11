#!/usr/bin/env bash
# Reconstruct the exact four public datasets in a disposable directory.
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --release --locked
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
while read -r project revision; do
    id=${project##*/}
    git clone -q --no-checkout "https://github.com/$project.git" "$work/$id"
    target/release/repocortex validate "$work/$id" --rev "$revision" --limit 30 --max-commits 250 --out "$work/$id.json"
    cmp "$work/$id.json" "web/public/validation/$id.json"
    echo "Verified $project"
done <<'REVISIONS'
serde-rs/json fb0e0849a5f39efdf2847519d762fd130ec9f290
pallets/flask 49943b5a94413a530761350f04e896f76e8d620e
go-chi/chi 7a71d40988a63728d8a700c0667325ed29fd3933
sindresorhus/ky 1feef4d0774c3704a5bf1e36f3c9f4e10367b72a
REVISIONS
