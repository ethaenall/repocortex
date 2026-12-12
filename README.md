[![RepoCortex — Catch the files your agent missed.](docs/img/repocortex.svg)](https://ethaenall.github.io/repocortex/)

<p align="center">
  <strong><a href="https://ethaenall.github.io/repocortex/">Replay a real pull request</a></strong> &nbsp; · &nbsp;
  <a href="https://ethaenall.github.io/repocortex/#review">Open the impact map</a> &nbsp; · &nbsp;
  <a href="https://ethaenall.github.io/repocortex/#validation&amp;picks">Inspect the prompts</a> &nbsp; · &nbsp;
  <a href="docs/GUIDE.md">Developer guide</a>
</p>

**RepoCortex helps coding agents find missing edits with up to 97% fewer prompt tokens.** Before an edit, it checks which files changed together in Git, shows the commits behind each suggestion, and brings back corrections from past reviews.

The biggest saving came from Axum. Across four projects, Qwen picked the right file **43 times instead of 26** while using **91.9% fewer prompt tokens**. [See the comparison](#what-we-measured).

## The build passed. The decoder broke.

We took [Relate PR #1400](https://github.com/relatedb/relate/commit/9edd933296467f554d6493b40bdba965b79fa4e9) and left out two edits. Neither file had a direct import or call linking it to `plan_node/mod.rs`. When we ran RepoCortex on the **parent commit**, its first two suggestions were the missing files. The decoder had changed alongside the producer 10 times and the key table nine times.

| Edits restored from Git | What happened |
| --- | --- |
| Neither | Rust rejected four values in a three-entry table (`E0308`). |
| Only `plan_keys.rs` | The build passed. The decoder rejected `shortest-route` at runtime. |
| Both `plan_keys.rs` and `plan_wire.rs` | The decoder check and Relate’s upstream PROFILE integration test passed. |

[![The impact map for the newer Relate snapshot shows five hidden connections. Select a file to inspect its shared commits.](docs/img/impact-map.png)](https://ethaenall.github.io/repocortex/#review)

[Replay the recorded checks](https://ethaenall.github.io/repocortex/?workspace#review&agent=trial) · [Read the native hook output](web/src/agent-trace.json) · [Reproduce with Cargo and MCP](docs/AGENT.md)

The replay used a fixed selection rule and restored the original edits from Git. Afterward we corrected a lesson, rebuilt the index, and started a new MCP process. The corrected advice came back first.

## What we measured

We rebuilt the graph before each of 120 commits across Axum, HTTPX, Got, and Cobra. We hid one changed path and gave local Qwen 3.5 9B one guess. The score counts exact file matches.

| Candidates in the prompt | Correct picks | Prompt tokens |
| --- | ---: | ---: |
| All eligible paths | 26 / 120 | 183,194 |
| Five from Git history | 43 / 120 | 14,434 |
| Five from RepoCortex | **43 / 120** | **14,773** |

On Axum, the prompt total fell from 131,693 to 4,304 across 30 commits, a **96.7% reduction**. These savings measure file selection against the full list. They don’t estimate the cost of an entire coding session.

**Why use a graph when Git tied?** We tried every eligible target from the same commits, one at a time. With five suggestions each, Qwen chose correctly **147 of 477** times with RepoCortex and **119** with Git alone. RepoCortex gained 55 correct picks and lost 27, using 2% more input tokens than Git.

[Compare all 477 cases](https://ethaenall.github.io/repocortex/#validation&picks&all) · [Read the methodology](docs/PICKS.md) · [Download the response ledger](docs/evidence/picks.jsonl)

## How it uses Relate

**Single file** · [`data/relate-repo.rl`](data/relate-repo.rl) · 24.5 MB

A single file gives every clone the same code graph, Git history, and review memory. The CLI and MCP server open it locally without a database server. The browser loads exported graph data into Relate WebAssembly and runs Cypher on your device.

- **Trace a warning.** The [indexer](src/indexer/mod.rs) connects 46,589 nodes and 159,477 relationships. A review can follow imports, calls, or files that changed together without referencing each other.
- **Correct a lesson.** [One transaction](src/memory.rs) closes the old version and links the correction with `SUPERSEDES`. Filtered vector search retrieves active advice. You can still inspect what a previous agent knew.
- **Test an omission.** [Test Lab](docs/TEST-LAB.md) rolls back one edit at a time and records which checks noticed. In Flask, all 162 selected tests passed despite an unexpected `Vary: Cookie` header.

[Explore the graph](https://ethaenall.github.io/repocortex/explorer.html) · [Inspect the schema and indexes](docs/GUIDE.md#how-it-uses-relate) · [See where the data came from](docs/SUBMISSION.md#what-runs-where)

## Try it in a minute

[Launch the browser demo](https://ethaenall.github.io/repocortex/) without an account or API key. Choose **Replay a real PR**, then restore the key table and decoder separately. To investigate a miss, open **Validation → Compare Qwen → 477 files → Lost**.

For the native CLI, install Git and Rust via rustup. The checkout pins Rust 1.99.1.

```sh
git clone https://github.com/ethaenall/repocortex.git
cd repocortex
cargo build --release --locked
./target/release/repocortex query stats
./target/release/repocortex query review relate/relate/src/plan_node/mod.rs
```

To run the browser locally, use Node.js 22.18+ and npm from the repository root.

```sh
cd web
npm ci
npm run dev
```

## Use it on your code

From the RepoCortex checkout, review a branch against its merge base without modifying the target checkout.

```sh
./target/release/repocortex pr /path/to/repo --base origin/main --head HEAD
```

[Review uncommitted changes](docs/GUIDE.md#bring-a-real-diff) · [Set up Claude Code and MCP](docs/AGENT.md#use-your-own-store) · [Take the demo offline](docs/GUIDE.md#take-the-browser-demo-offline)

## Verify the results

From the repository root, rerun the Rust tests and verify all 1,164 recorded model requests against the reconstructed prompts. The verifier uses the saved responses, so it works without downloading Qwen.

```sh
cargo test --release --locked
node --experimental-strip-types web/scripts/bench-picks.mjs verify
```

[Continuous integration](https://github.com/ethaenall/repocortex/actions/workflows/ci.yml) · [Browser tests](docs/GUIDE.md#reproduce-the-result) · [Historical validation](docs/VALIDATION.md) · [Latency](docs/BENCHMARKS.md) · [Contributing](CONTRIBUTING.md)

[Apache 2.0](LICENSE) · [Attribution](NOTICE) · [Data, tools and AI assistance](docs/SUBMISSION.md#what-runs-where)
