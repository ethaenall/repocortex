# From a diff to a review

## Follow one agent edit

The root opens a five-chapter presentation. Its graph illustrates the three files in the recorded replay. Choose **Open workspace** or open `#review` directly to load the interactive change review and its WebAssembly modules.

In Change review, **Agent inspector** reads a one-file review from the current graph. **PreToolUse** displays the shared Rust renderer’s text or JSON. **MCP** shows the structured review and the full tool result with an example request ID. **Recall** runs an active-only Relate vector scan. Select an earlier lesson to query the timestamp interval on that same graph. [Follow the native round trip](AGENT.md).

**Replay agent test** shows a recorded two-file omission from PR #1400. The current graph checks both suggestions against the shipped commit. The capture uses the parent graph, so joint commit counts differ from the newer impact map. The browser never executes Cargo or writes to a native store on its own.

## Follow one warning

1. Open Change review with the bundled project. The selected file produces query plans. **Code only** hides the orange overlay on the map, leaving import and call links. The rest of the review, including the exported report, uses all signals.
2. Turn on **With Git**. The strongest hidden partner is `relate/relate-model/src/plan_wire.rs`. The file never enters the no-history candidate set. Its original rank with history is #9. Hidden sorts by coupling strength. Ranked shows the local top five alongside their original ranks. Choose Original to see the previous ordering.
3. Open **Evidence**. The browser sends the two paths as parameters to Relate. It joins the files through commits, excludes sweeps over 40 indexed files and returns 13 revisions. The native report includes five recent SHAs for each relationship. The browser lists every supporting commit. **Trace 13 joint commits on map** opens a timeline. Arrow keys step through the revisions. Selecting a point runs a second Cypher query for indexed files touched by that commit and highlights the visible ones. The file count opens the full list.
4. **Memory** returns active lessons for the change, the first ten review suggestions, local picks and hidden partners. The wire-format warning is a simulated example. The separate missed-partner lesson connects [the earlier commit](https://github.com/relatedb/relate/commit/e0b6ad7ff8a541774173d89f60a7e9ad479254e6) to [a follow-up](https://github.com/relatedb/relate/commit/33809c47e0d73821c92d01245579e6222967c917) on the same ticket. The association is a clue for a reviewer, not proof of intent.
5. **Add to change** recalculates the review without changing any source files. **Copy for agent** and **Export review** include suggested checks, commit IDs, test links, unmatched files and active lessons.

## How the browser works

| Layer | Data and computation |
|---|---|
| Native Relate | The persisted [store](../data/relate-repo.rl) contains files, symbols, commits, authors, episodes and lessons. [Corpus::load](../src/review.rs) uses Cypher to project the full paths, directed imports, file-level calls and ordered commit membership. |
| Review | [Engine](../web/src/engine.ts) rebuilds files, commits, episodes, temporal lesson chains, a filtered vector index and measured test links in an in-memory Relate database. Parameterized Cypher powers the evidence and memory views. |
| Rust WebAssembly | [The binding](../rank-wasm/src/lib.rs) compiles the same features, frozen trees, local fit, pair evidence, test selection and replay as native. It reads a compact projection with sorted path IDs and undirected file-level calls. No ranking service runs behind the UI. |
| Graph explorer | A separate Relate instance hydrates the smaller symbol graph, vector index and lesson timeline. Its query editor and quick review operate on that projection. It always displays the bundled repository. |
| Replay | The export includes an ordered ledger of native model and import ranks. Selecting a trial rebuilds its earlier history and runs inference again. The answer is excluded from the input. A mismatch is surfaced on reveal. The outcomes matrix includes misses, so use a random trial for a blind exercise. |

**Test selection.** The planner considers ranked test files outside the diff, using path conventions to identify tests. Direct imports, calls, matching implementation and test names, or strong historical pairing can link a test to a changed implementation. At each step the planner selects the test linked to the most remaining files, breaking ties by model rank. It stops at five picks or when no new files are reached. This is a heuristic. It neither runs the tests nor measures coverage.

**Interpreting the map.** The center groups selected files. Blue nodes are sampled from direct and second-hop code links. Orange nodes are the first eight hidden partners, with all reported partners available in the list. Disabling Git only affects the map. The file detail shows a separate model run with no history. This sensitivity check differs from the import-only baseline in Commit replay.

## Rebuild and verify

Use the pinned toolchain from the checkout root. The checked-in WebAssembly module lets someone run the app without a Rust installation.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.108 --locked
./scripts/build-ranker.sh
cargo build --release --locked
./target/release/repocortex export-web --db data/relate-repo.rl --out web/public/relate-repo.seed.json
cd web
npm ci
npm run build
npm run test:ranker
npm run test:embed
npx playwright install chromium
npm run test:browser
```

`npm run test:ranker` checks the bundled fixture. Keep custom snapshots separate. The test asserts native review parity for single, multiple and unknown files, including local ranking, evidence and test selection. The browser tests also recompute the 477 held-out and 505 development results for both models. It also runs all 532 replay cases through WebAssembly. Both crates pin the same math library because small platform-specific rounding differences at tree thresholds can change ranks.

## From one review to the next

**Memory → Record lesson** adds one reviewer note per file alongside any mined and agent lessons. On correction, the browser creates a new Lesson connected to its file, closes the old revision and adds SUPERSEDES in the same Relate transaction. The active warning query filters out closed notes. The review includes the latest advice and a high-priority note raises the verdict. **History & corrections** shows prior revisions.

The bundled project saves reviewer changes to local storage on this browser origin, scoped by its latest indexed SHA. Other snapshots use tab memory. **Save snapshot** writes a portable JSON file containing the full review projection, current selection and note history. Opening it replays the transactions in sequence. **Clear my lessons** removes reviewer notes from the open graph, including their history. It does not modify exported files or native stores.

**Rewind 27 hours** loads a separate parent projection. **Review the original PR** opens its caller report. The bundled historical projections intentionally omit author metadata, commit subjects and lesson content. [Validation](VALIDATION.md) explains the other projects and how to check the benchmark.

## Privacy and limits

A local export is loaded through the browser file picker for this tab. Reloading returns to the bundled repository. The snapshot command uses a disposable database, does not edit agent settings, and includes Git-mined lessons only. To include your own saved lessons, export an existing store. Review the contents before sharing a snapshot or sending a copied report to another tool.

Git history is limited to indexed files and non-merge commits. The current code graph and path vocabulary can contain information from after a historical trial. Test results on Relate do not establish accuracy on other projects. The original frozen weights remain unchanged. See [ranking notes](RANKING.md) for the refit caveat.
