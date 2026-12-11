#!/usr/bin/env bash
# Reconstruct the exact eight public datasets in a disposable directory.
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
tokio-rs/axum 7b4c83c96fd596f61ca787d0b64cc79b542b5b59
encode/httpx e347fb5e93b91f7cf63a575f595f33db8d90fe20
sindresorhus/got 25cb4bfae8cee947865f508cf66bc3fd8ab86569
spf13/cobra adbc8813901bba65827259daa8e22ff94ec1f30e
REVISIONS
