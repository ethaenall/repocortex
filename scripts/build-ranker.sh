#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
cargo build --manifest-path rank-wasm/Cargo.toml --locked --target wasm32-unknown-unknown --release
wasm-bindgen --target web --out-dir web/src/wasm --out-name ranker rank-wasm/target/wasm32-unknown-unknown/release/repocortex_ranker.wasm
