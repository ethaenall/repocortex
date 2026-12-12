# Contributing to RepoCortex

Start with a specific change that an agent could miss. A tiny Git history showing the failure makes a good regression test. For browser issues, include the route, viewport, expected result, and what happened.

## Find the right layer

| Change | Start here | Check |
| --- | --- | --- |
| Code and Git relationships | [Indexer](src/indexer/mod.rs) | [Integration tests](tests/integration.rs) |
| Corrections and recall | [Memory](src/memory.rs) | [Agent round trip](web/tests/agent.spec.ts) |
| Candidate ranking | [Ranking notes](docs/RANKING.md) | [Native and browser parity](web/scripts/ranker.parity.mjs) |
| Replay or impact map | [Workspace](web/src/workspace.ts) | [Browser tests](web/tests) |

## Run the checks

Use Git, rustup and Node.js 22.18 or later in the 22.x series. Start at the repository root. The Rust toolchain is pinned in [rust-toolchain.toml](rust-toolchain.toml).

```sh
cargo build --release --locked
cargo test --release --locked
cd web
npm ci
npm run build
npm run test:embed
npm run test:ranker
npm run test:witness
npx playwright install chromium
REPOCORTEX_BIN=../target/release/repocortex npm run test:browser
```

For a web-only change, run the commands from `cd web` onward, skipping the two parity checks and using `npm run test:browser` without the native binary. Use `npm run dev` while iterating. [Rebuild the WebAssembly module](docs/WORKSPACE.md#rebuild-and-verify) when changing shared Rust ranking code.

## Keep experiments reproducible

- Use temporary stores for write tests. Leave the committed Relate bundle and browser projections unchanged unless you intend to update the fixture. Keep snapshots of private projects out of commits and issues.
- Build each historical graph at the parent of the commit under test. Keep development and held-out results separate. Report both gains and losses, the denominator, and the baseline.
- For changes to prompts or file selection, run `node --experimental-strip-types web/scripts/bench-picks.mjs verify` from the repository root. A changed request hash means the recorded answer belongs to a different prompt. Document a new experiment separately using the [protocol](docs/PICKS.md#reproduce).

In your pull request, describe the behavior change and list the checks you ran. Include a phone and desktop screenshot for visible changes. If a ranking changes, include one concrete case with the old and new suggestions.
