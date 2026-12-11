#!/usr/bin/env bash
# Phase 4 end-to-end: rebuild data/relate-repo.rl from relatedb/relate, seed
# agent memory, mine real lessons from the git history, export the WASM seed,
# run the swarm bench, every test, the official relate CLI against the store,
# and the web build.
set -euo pipefail
cd "$(dirname "$0")/.."

SRC="${RELATE_SRC:-/tmp/relate-src}"
BIN=./target/release/repocortex
step() { printf '\n\033[1;36m== %s\033[0m\n' "$*"; }

step "build"
cargo build --release

if [ ! -d "$SRC/.git" ]; then
  step "clone relatedb/relate (full history)"
  git clone https://github.com/relatedb/relate "$SRC"
fi
echo "relate source: $SRC @ $(git -C "$SRC" rev-parse --short HEAD)"

step "index"
$BIN index "$SRC" --db data/relate-repo.rl --max-commits 2000
step "seed-memory"
$BIN seed-memory --db data/relate-repo.rl
step "mine (real lessons from the relate git history; idempotent)"
$BIN mine --repo "$SRC" --db data/relate-repo.rl > /tmp/repocortex-mine.json
python3 -c "import json; d=json.load(open('/tmp/repocortex-mine.json')); print(d['by_kind'], 'written', d['written'], 'store', d['store'])" 2>/dev/null || head -c 600 /tmp/repocortex-mine.json
step "export-web"
$BIN export-web --db data/relate-repo.rl --out web/public/relate-repo.seed.json

step "bench-swarm (scratch store, keeps data/ clean)"
rm -f /tmp/swarm-test.rl
$BIN bench-swarm --db /tmp/swarm-test.rl --agents 4 --writes-per-agent 10

step "cargo test --release"
cargo test --release

step "store size (< 40 MB)"
ls -lh data/relate-repo.rl
bytes=$(wc -c < data/relate-repo.rl)
[ "$bytes" -gt 0 ] && [ "$bytes" -lt $((40 * 1024 * 1024)) ] || { echo "store size $bytes out of bounds"; exit 1; }

if command -v relate >/dev/null; then
  step "official relate CLI reads the store"
  relate --database data/relate-repo.rl "MATCH (n) RETURN labels(n), count(*) ORDER BY count(*) DESC"
else
  echo "relate CLI not installed; skipping (curl -sSfL https://relatedb.ai/install.sh | bash)"
fi

step "web build"
(cd web && npm install --no-audit --no-fund && npm run test:embed && npm run build)
ls -la web/dist web/dist/assets
step "all green"
