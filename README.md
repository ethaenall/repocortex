# RepoCortex

**Catch the files a coding agent forgot. Leave the next agent a tested correction.**

RepoCortex reads the code and Git history of a repository into one embedded [Relate](https://github.com/relatedb/relate) graph. Before an edit it tells an agent which files to inspect, which commits link them and which tests to try. An agent can correct a lesson and find it again after the next index refresh.

[Watch the 110-second walkthrough](docs/RepoCortex-demo.mp4) · [Reproduce the agent replay](docs/AGENT.md) · [Inspect the native trace](web/src/agent-trace.json) · [Check the evaluation](docs/VALIDATION.md)

**One guess per commit.** We asked Qwen 3.5 9B to find a hidden file in 120 historical changes. With the full path list it got 26 right. With five RepoCortex suggestions it got **43 right using 91.9% fewer input tokens**. Git’s five suggestions tied on this sample. Across all 477 file trials, Qwen chose correctly **147 times with RepoCortex versus 119 with Git**, given five paths each. On 30 controlled omissions that broke tests, Qwen found 9 with the full list, 11 with Git and 16 with RepoCortex. [Inspect the prompts, failures and equal-budget comparison](docs/PICKS.md) or open **Validation → Compare Qwen**.

![RepoCortex finds five partners of plan_node/mod.rs that have no import or call link.](docs/img/impact-map.png)

## Did the advice change an outcome?

We held back two file edits from [Relate PR #1400](https://github.com/relatedb/relate/commit/9edd933296467f554d6493b40bdba965b79fa4e9). On the **parent** graph, a review of `plan_node/mod.rs` picked `plan_wire.rs` and `plan_keys.rs` as the first two hidden partners. Neither had a direct import or call link.

| Edits restored from Git | What actually ran |
|---|---|
| Neither | Rust rejected a three-entry table with four values, E0308. |
| Only `plan_keys.rs` | Compilation succeeded. The decoder rejected `shortest-route`. |
| Both recommendations | Our decoder check and Relate’s upstream PROFILE integration test passed. |

The [replay](scripts/agent-trace.py) uses a fixed selection rule and the actual hook and MCP processes. Git supplies the original edits. We then wrote a correction, rebuilt the index and started another MCP process. Vector recall returned the correction first. This is one deliberately selected historical case. [The separate held-out evaluation](docs/VALIDATION.md) measures file recovery on 477 trials.

## Try it in a minute

From the repository root with Node 22 and npm, run

```sh
cd web
npm ci
npm run dev
```

Open the printed address. No database installation, API key or hosted model is needed. The exported data and Rust WebAssembly module are checked in.

1. Choose **Replay agent test** on the impact map to inspect both failures, the recorded parent hook and the upstream test names.
2. Choose **Try this lesson in the live graph** and **Record lesson**. The edit hook now includes it. Choose **Use revision** and **Save correction**.
3. Open **Recall**. Search active lessons or click a previous version to query what was known at that time. Open **MCP** for the structured result or full JSON-RPC example. Use the path selector to try another file.

![The live PreToolUse inspector with a local reviewer lesson and its provenance.](docs/img/agent-inspector.png)

## Can a passing suite miss a real regression?

**Choose Test lab.** Your browser runs the original JavaScript from [camelcase 5.3.0](https://github.com/sindresorhus/camelcase/releases/tag/v5.3.0). All 95 assertions in its test file pass. Yet a field named `account2Id` became `account2id`.

1. Open **Explore the graph**. None of the 41 direct single-string calls pairs a digit with an uppercase letter. Relate finds the unused transition and supplies a `6` from line 50 and an `F` from line 11. The old version returns `6F`. The release returns `6f`.
2. Choose **Test the upstream fix**. Only now does the browser load the actual fix committed about 50 hours later. It returns `6F`. Choose **?F** to see a second difference the fix left alone. A developer still decides which behavior to keep.
3. Download the Node test or type your own example. [Run the CLI](docs/WITNESS.md) to generate tests on a trusted JavaScript project and verify them in fresh Git clones. We selected this example retrospectively. [All 17 release comparisons](web/fixtures/witness-history.json) include the runs that found no qualifying changes.

## Would the tests catch an incomplete pull request?

![A matrix of recorded Flask results. All 162 checks stayed green when the template change was removed.](docs/img/test-lab.png)

**Select Test Flask rollbacks.** We deliberately rolled back each of four source files in [a Flask commit](https://github.com/pallets/flask/commit/c17f379390731543eea33a570a47bd4ef76a54fa). With the old template code, a plain “Hello” page told caches to vary the response by cookie. All 162 selected checks still passed.

1. Choose **Add the missing test**. We wrote a regression test for the unexpected header. It passes on the complete change and fails on the rollback.
2. Choose **Find the smallest set**. Two tests caught all four omissions. We ran that pair separately twice on each version. Remove either check to see which change slips through.
3. Open **View Cypher** to see the query and download the evidence. The browser queries recorded results. The [CLI runs real tests on your own committed changes](docs/TEST-LAB.md).

**Choose Run a live Ky test.** The progress bar reads 100% after just one of eight chunks. We deliberately omitted one file from a real Ky change. The import graph ranks it 19th. The local model puts it third. A failing test and 11 earlier joint commits move it to first. Choose **Restore body.ts & rerun** to execute both checks on the complete version of Ky.

![A live Ky regression with the five candidates ranked by earlier test relationships](docs/img/ky-test.png)

## What might your agent have forgotten?

Choose **Review** to open the impact map. A single embedded database connects source code, Git history and lessons from previous changes.

1. Pick **Code only** and then **With Git**. An agent is changing `plan_node/mod.rs`. The importer list misses a decoder in a different crate.
2. Click **Trace 13 joint commits on map** and scrub through the changes. Open **Evidence** on `plan_wire.rs`. A live Cypher query finds **13 commits** that touched both. Use **Add to change** to rerank the remaining files, then reset. **Tests** names what to check, and **Copy for agent** includes the supporting commit IDs.
3. Choose **Rewind 27 hours** on the default map. The graph rolls back to the parent of a real pull request. Pick which of six files changed in the next linked fix, then **Reveal the follow-up**.
4. **Validation** lets you rerun both rankers. Filter to the 39 paths gained or 25 lost on held-out projects. Open any trial in **Ranked** and switch between **Local fit** and **Original**.
5. Back in **Change review**, record a lesson in **Memory**. Correct it and check the history. **Graph explorer** lets you run Cypher and search lessons by meaning.

## What happens when leaving a file out actually breaks tests?

We ran the changed tests in 37 complete Flask and HTTPX revisions. All passed. Next we rolled back one source file at a time in 95 isolated copies. **30 omissions produced test failures. RepoCortex ranked the missing file in the top five for 24 of them.** Another 44 still passed and 21 had execution or setup errors. Adding the failing test moved first-place hits from 16 to 17 overall, with a loss on HTTPX.

[Inspect every outcome and rerun the experiment](docs/FAILURES.md). These are controlled omissions, not a production bug detection rate.

For your own project, load JUnit XML in **Tests**, use `repocortex pr . --base origin/main --junit before.xml --rerun after.xml` or pass `failed_tests` to the MCP tool `review_changes`. The same Rust engine traces directed imports and shared revisions, finds a minimum inspection set among the top five and keeps skipped or absent tests unverified. [Review latency measurements](docs/BENCHMARKS.md#repeated-agent-reviews) include cold startup and warm requests.

## The file the model ranked 58th

The [original refactor](https://github.com/relatedb/relate/commit/e0b6ad7ff8a541774173d89f60a7e9ad479254e6) changed 36 files. On the parent graph the model put `plan_keys.rs` at #58, well below the 25 suggestions shown in review. A separate graph rule surfaced it among six Git-only alerts. Two earlier commits linked it to the query-plan producer. The [follow-up](https://github.com/relatedb/relate/commit/33809c47e0d73821c92d01245579e6222967c917) changed that file 27 hours later.

![The original diff reviewed against its parent graph, with the linked follow-up revealed](docs/img/rewind.png)

We chose this example retrospectively. The original model was fitted later. The six alerts come directly from earlier Git history.

## Can a repository teach an agent what to check?

**Local fit** hides files in older commits and learns which clues recover them. It runs on your machine. Compare the top five against the original ranking, then step through the commits that support each warning.

![The timeline highlights files touched together in each shared commit](docs/img/commit-trace.png)

We developed the algorithm on serde_json, Flask, Chi and Ky. Then we froze it and rebuilt **120 historical graphs** for four fresh projects, Axum, HTTPX, Got and Cobra. Each graph stops at the parent commit. Hide one changed path and give the model the other indexed changes.

| Five guesses per hidden path | Held out, 477 paths | Development, 505 paths |
|---|---:|---:|
| Imports alone | 119 (24.9%) | 107 (21.2%) |
| Git alone | 210 (44.0%) | 227 (45.0%) |
| Original boosted trees | 233 (48.8%) | 247 (48.9%) |
| **Local fit** | **247 (51.8%)** | **293 (58.0%)** |

Local fit gained 14 hits on balance across the four held-out projects. It improved three and lost four hits on HTTPX. All 20 newly added paths in that set count as misses. The browser can rerun each prediction. [Inspect the data, limitations and reproduction commands](docs/VALIDATION.md).

## A separate blind replay on Relate

Choose **Commit replay** and guess a missing file. Filter to **Top-five misses** to see where the model struggles.

![Blind leave-one-out replay with a prediction and import-only comparison](docs/img/commit-replay.png)

**276 of 532** hidden files appeared in the model’s top five, compared with **115** using imports alone. That’s **51.9% vs 21.6%** on 60 eligible commits from one repository. Fourteen of those hits had no direct import link. Git features use only earlier commits. The code graph and paths come from the current index, so the experiment has partial hindsight. This measures file recovery, not bugs prevented. The hidden-first review ordering scores 50.4%.

## Bring a real diff

With Git and Rust installed, run these commands from the root of this checkout. The pinned toolchain uses Rust 1.99.1.

```sh
cargo build --release --locked
./target/release/repocortex snapshot /path/to/a/git/repo --out review.json
```

Open the repository menu in the browser and choose **Open review.json**. The snapshot command builds a temporary Relate store, mines Git history and selects tracked changes against HEAD. It reports unindexed paths separately. Untracked files are outside the default diff. For a clean checkout, replace the sample file or paste paths from `git diff --name-only A..B`. The command refuses to overwrite an existing export. Private snapshots can contain paths, signatures, authors, commit subjects and lesson text. Keep them local.

For persistent integration, run `cargo install --path . --locked` here, then `repocortex init` at your Git root. This mines history into `.repocortex/cortex.rl` and merges the Claude Code hook and MCP settings. Use `--no-config` to skip configuration. Both `index` and `init` stage a fresh graph and retain non-demo memory. **Index now defaults to the project store.** Use an explicit `--db` for a different bundle. [Export a review and apply its corrections back to the matching native graph](docs/AGENT.md#use-your-own-store).

### Review a pull request

```sh
./target/release/repocortex pr /path/to/repo --base origin/main --head HEAD --snapshot pr.json > review.md
```

The two committed refs must exist locally. The command finds their merge base, builds a temporary Relate store there and compares the branch to that base. It prints Markdown, or structured output with `--json`. No checkout changes, PR comments or network service are needed. Open `pr.json` from the repository menu and select **PR** to see callers of edited declarations. Try the bundled example under **Review an entire pull request**.

The caller check matches the first line of an indexed declaration to removed or replaced lines, then follows incoming CALLS edges. It can miss body-only edits and changes to later lines in multiline signatures. It suggests places to check, without claiming a caller is broken. New and unsupported paths are listed separately.

### Take the browser demo offline

After `npm ci` and `npm run build` in `web`, run these from the repository root. The first command packages the browser app, both WebAssembly modules, source licenses and the bundled datasets. The resulting file needs Python 3 and a browser. It serves the app only on loopback. Stop with Ctrl+C. Keep using the same port to retain browser-local lessons.

```sh
python3 scripts/package-demo.py RepoCortex.pyz
python3 RepoCortex.pyz --port 4198
```

## Reproduce the result

```sh
# Run from this checkout after the release build
./target/release/repocortex query stats
./target/release/repocortex query review relate/relate/src/plan_node/mod.rs
./target/release/repocortex query backtest
cargo test --release --locked

cd web
npm ci
npm run build
npm run test:embed
npm run test:ranker
npx playwright install chromium
npm run test:browser
```

The parity test compares native and browser reviews and checks **every trial** against the exported native ranks for the model and import baseline. See [the browser architecture](docs/WORKSPACE.md) for rebuilding WebAssembly, interpreting test suggestions and tracing the evidence. [Submission notes](docs/SUBMISSION.md) cover tools and AI assistance.


---

## The moment it pays off

An agent is about to change `relate/src/plan_node/mod.rs`, the code that produces Relate's EXPLAIN/PROFILE plans in [relatedb/relate](https://github.com/relatedb/relate). The graph identifies 47 direct importers. It does **not** show that `relate-model/src/plan_wire.rs` and `plan_keys.rs`, in another crate with no import or call between them, had to change in the same commit **13 and 12 times** over the last month: they decode and key the plan wire format that `plan_node` emits. RepoCortex mines that from git, flags both as **hidden traps**, and attaches a hand-written demo lesson:

<p align="center">
  <img src="docs/img/shot-trap.png" width="900" alt="Web explorer, story step 4: the hidden trap plan_wire.rs ⇄ plan_node/mod.rs, 13 commits together, 0 IMPORTS, 0 CALLS, with the agent warning attached">
</p>

```text
$ repocortex query blast-radius relate/relate/src/plan_node/mod.rs
💥 Blast radius of relate/relate/src/plan_node/mod.rs
  221 impacted files · 5 hidden co-change traps · 4 active agent warnings
  ...
  ⚠ Hidden traps: no IMPORTS or CALLS, but git says they change together
    relate/relate-model/src/plan_wire.rs  co-changed 13x (confidence 0.619)
    relate/relate-model/src/plan_keys.rs  co-changed 12x (confidence 0.571)
    ...
  🧠 Active agent warnings on impacted files
    HIGH     plan.wire-format  relate/relate-model/src/plan_wire.rs
             The EXPLAIN/PROFILE plan wire form is produced in relate/src/plan_node
             (PlanNode::to_value) but decoded here and keyed in plan_keys.rs. plan_node/mod.rs
             imports neither, yet 13 commits had to change both. Adding a plan field or metric?
             Update plan_keys + this decoder in the same change, or clients silently drop it.
  ⏱  ~100–170 ms on Relate
```

The warning's wording is illustrative. [The separate Git lesson](#this-memory-is-real) is backed by a real follow-up.

---

## Proof it works: a backtest on Relate's own history

For each of the last 60 real commits, hide one changed file and ask "what did I forget?" from the rest. Co-change statistics are rebuilt only from commits *before* the one being tested. The ranker is 200 LambdaRank boosted trees over 18 features (import share, degree-normalised import walk, calls, co-change share and Jaccard, path topic and name overlap, directory proximity, recent churn, test pairing, ...), trained by a small dependency-free trainer in [`src/review/boost.rs`](src/review/boost.rs) **only on commits 61–300**, then frozen. The newest 60 eligible commits are outside that training window. The measured model is frozen. A fresh fit with the portable math implementation can produce different tree thresholds.

```text
$ repocortex query backtest
🎯 Backtest: "which file did I forget?" 60 commits · 532 leave-one-out trials · held-out window

                               top-1  top-5 top-10    MRR   top-5
  same directory                7.3%  14.8%  20.5%  0.118   ██████
  import graph only             5.6%  21.6%  35.0%  0.144   █████████
  git co-change only           11.3%  25.0%  36.7%  0.189   ██████████
  v1: 4·co-change + imports    15.8%  34.0%  47.4%  0.255   ██████████████
  v2: linear, 13 features      22.0%  46.6%  56.8%  0.335   ███████████████████
  as shipped in review         19.7%  50.4%  66.5%  0.329   ████████████████████
  RepoCortex boosted ranker    24.1%  51.9%  66.5%  0.368   █████████████████████

  2.40× the import graph alone at top-5, +17.9 pts over the v1 ranker, +5.3 pts over the v2 linear ranker.
```

> **51.9% top-5 and 66.5% top-10 on held-out commits: 2.40× the import graph, +17.9 points over v1.** It beats the linear v2 in all five older held-out windows on the other side of the fit data (`--skip 300`).

### Shouldn't it be higher? The ceiling

- **12% of forgotten files are brand-new**, created in that very commit. No history can predict a file that does not exist yet. (Its hits lean on today's import graph, so the honest number for existing files is **51.3% top-5**.)
- **The hidden file is in the candidate set 99.2% of the time**, so recall is not capped by search. What remains is ordering among many equally plausible siblings: half the trials come from 11–20-file commits that sweep a whole subsystem, where the clues point at dozens of neighbours.
- Ideas that would push the number up by peeking (a "no history" flag, future commits, the commit message that may name the file) were measured and rejected. Full write-up: [docs/RANKING.md](docs/RANKING.md). Remaining caveats: the import graph and path vocabulary come from the current index (shared by every baseline), the history covers one month, and the shipped model is Relate's default for other repos (`--fit` retrains it).

<details>
<summary><b>The ceiling table</b>: the same command measures what history could possibly know</summary>

```text
  How high can it go? Every trial of the first window, by what history could know
  class                                          trials  share   in cands  top-1  top-5  top-10  MRR  
  brand-new file (first commit it appears in)        62  11.7%   98.4%     29.0%  56.5%  69.4%   0.399
  existed, but no co-change / import / call tie      13  2.4%    76.9%     0.0%   0.0%   0.0%    0.007
  predictable: co-change or import/call tie         457  85.9%   100.0%    24.1%  52.7%  68.1%   0.375
  all trials                                        532  100.0%  99.2%     24.1%  51.9%  66.5%   0.368
  99.2% of hidden files are in the candidate set at all: the ceiling on recall@any-k. Candidate coverage is not the bottleneck; ordering is.
  Existing files only (what review can ever suggest): top-5 51.3%, MRR 0.364; with only files that existed before the commit as candidates: top-5 51.3%, MRR 0.368.
  Hits on brand-new files lean on today's import graph, which already knows the file.
```

</details>

---

## This memory is real

`repocortex mine` read Relate's own history and found a follow-up that supports the warning above: commit `e0b6ad7f` changed `plan_node/mod.rs` but not `plan_keys.rs`, and 27 hours later `33809c47` (LABS-401) also changed `plan_keys.rs`. The store holds **106 lessons mined from real git history** (reverts, fix-ups that followed a change, missed partners, ticket arcs, churn), each with commit shas, dates, authors and the release note it rests on, plus 16 hand-written demo lessons marked `source: "seed"`. No LLM writes them; see [docs/MEMORY.md](docs/MEMORY.md).

When that agent later learns something better, it records a correction. Relate closes the old belief and links `SUPERSEDES` in the same transaction, and the filtered vector index makes sure the outdated advice never comes back in recall.

<table>
  <tr>
    <td width="50%"><img src="docs/img/shot-mined.png" alt="Story step 5, This memory is real: 106 lessons mined from git with their commits, including the missed partner e0b6ad7 / 33809c4"></td>
    <td width="50%"><img src="docs/img/shot-timetravel.png" alt="Story step 7, time travel: beliefs as of a date, with lessons closed by later history and linked by SUPERSEDES"></td>
  </tr>
  <tr>
    <td align="center"><sub><b>Mined, not generated:</b> every lesson links to the commits behind it.</sub></td>
    <td align="center"><sub><b>Time travel:</b> what did agents believe on any day, and what corrected it.</sub></td>
  </tr>
</table>

### What it answers before an agent touches a file

Coding agents (Claude Code, Cursor, Codex, ...) work on large repositories with almost no memory and very little sense of structure. They edit a file without knowing which files depend on it, or that a file in another crate has changed together with it every time even though neither imports the other. They also repeat mistakes another agent already found and wrote up, or keep acting on a note that was later corrected.

1. **What breaks?** (`blast_radius`) is a multi-hop walk over static `IMPORTS`, behavioural `CALLS`, and historical `CO_CHANGED_WITH` coupling mined from git. It flags **hidden traps**: files that repeatedly change together but have no static edge between them.
2. **What do we already know?** (`recall_lessons`) is semantic recall over the lessons agents have recorded. It runs as Relate's native filtered vector search, so superseded beliefs are dropped inside the index scan. Results are re-ranked by graph distance to the file being edited.
3. **What changed in our understanding?** (`record_lesson`, `lesson_history`) is bi-temporal memory. A new lesson in the same `(file, slot)` closes the old one (`closedAt`, `validTo`) and links `(new)-[:SUPERSEDES]->(old)` in **one transaction**. Agents always see the current belief, and the full audit trail stays queryable, including "what did we believe on Nov 25?" (`--as-of 2026-11-25`).

There is also `risk_hotspots` (churn × fan-in × call-in × coupling × active warnings), `why_coupled` (the commits behind a co-change edge), `search_symbols` (semantic code search) and `timeline`.

---

## How it uses Relate

- **Mode: single file**: `Database::open("data/relate-repo.rl")`, the Relate `.rl` bundle, for the CLI, the MCP server and the concurrency harness. Two projections of the store are hydrated into **`@relate/relate-wasm`** in the browser.
- **Why this mode:**
  - **The memory lives with the code.** The `.rl` is one 24 MB file committed next to the source, so `git clone` gives every agent and every judge the same topology and the same memory. There is no database server to provision and no connection string.
  - **Durable and transactional.** Writes go through Relate's fsynced WAL with Parquet checkpoints. After bulk indexing, RepoCortex compacts the bundle with `Database::clone` (snapshot + empty WAL). That took the store from 96 MB to about 24 MB.
  - **Multi-agent, one process.** Agent threads share one `Arc<Database>`, each with its own `db.connect()`. Reads are MVCC snapshots. Writes are optimistic and serialize at WAL append. A write-write race comes back as the typed `Error::Conflict` (`error_info(e).retryable`), which RepoCortex rolls back and retries with exponential backoff.
  - **Interoperable.** The official `relate` CLI and `relate serve --mcp stdio --read-only` open the exact same file (see `.mcp.json`).
- **Bi-temporal lessons.** `validFrom`/`validTo` record when a lesson was true of the code. `recordedAt`/`closedAt` record when agents believed it. Supersession runs in one transaction. The `File` node doubles as a **conflict anchor** (`memory_version += 1`), so two agents racing on the same file get a retryable conflict instead of a write skew that would leave two "active" beliefs. The swarm bench checks this: at most 1 active lesson per `(file, slot)`.
- **Filtered vector index.** `CREATE VECTOR INDEX lesson_embedding FOR (l:Lesson) ON (l.embedding) WITH [l.closedAt]` declares `closedAt` as a filterable property. Recall then runs `SEARCH l IN (VECTOR INDEX lesson_embedding FOR vector($q, 256, FLOAT32) WHERE l.closedAt IS NULL LIMIT $k) SCORE AS score`, which filters *inside* the top-k scan, so superseded beliefs can't push active ones out of the window. A second index on `Symbol.embedding WITH [s.kind]` powers semantic symbol search.
- **Constraints and indexes.** Uniqueness on `File.path`, `Symbol.id` (`path::name::line`), `Commit.sha`, `Author.name`, `Episode.id`, `Lesson.id`. Range indexes on `Lesson.slot` and `Symbol.name`.
- **Embeddings without API keys.** [`src/embed.rs`](src/embed.rs) is a pure-Rust, deterministic, 256-dim L2-normalized code-aware embedder: camelCase/snake_case tokenization, a code-jargon synonym map, character 3-grams and signed FNV-1a feature hashing. It has no ONNX and no C++. [`web/src/embed.ts`](web/src/embed.ts) is a bit-for-bit port (parity check: cosine ≥ 0.9999999 against the Rust binary), so the browser can run real vector search against the exported FLOAT32 vectors.

### At a glance

The committed store [`data/relate-repo.rl`](data/relate-repo.rl) indexes **relatedb/relate itself** (its full history: 1,479 commits, Nov 6 to Dec 10 2026):

| | |
|---|---|
| Store | **24.5 MB**, single file, Relate `.rl` bundle (Parquet snapshot + empty WAL) |
| Nodes | **46,589**: 41,590 `Symbol` · 3,265 `File` · 1,479 `Commit` · 122 `Episode` · 122 `Lesson` (106 mined from git, 16 seed) · 11 `Author` |
| Relationships | **159,477**: 76,150 `CALLS` · 41,590 `CONTAINS` · 22,587 `IMPORTS` · 14,380 `MODIFIED` · 2,902 `CO_CHANGED_WITH` · 1,479 `AUTHORED` · 133 `APPLIES_TO` · 122 `FROM` · 122 `TOUCHED` · 12 `SUPERSEDES` |
| Full re-index | 3,265 files parsed (2,897 with `syn`) + git log + batched transactions in **~12–18 s** |
| Point read (in-process) | **p50 21 µs · p95 31 µs** on the 46k-node store |
| 1-hop memory read | **p50 38 µs · p95 66 µs** |
| `recall_lessons` (filtered vector search + graph re-rank) | **1.5–7 ms** |
| `blast_radius` (imports ∪ calls ∪ co-change ∪ warnings) | **~55–170 ms** over 159k edges |
| 4-agent swarm | 40/40 transactions committed, **typically 6–15 write-write conflicts retried, 0 lost writes** |
| End to end | Cold CLI and warmed MCP timings depend on the build and machine. See [docs/BENCHMARKS.md](docs/BENCHMARKS.md) |
| Browser | 9.5 MB Relate WASM boots in **~90 ms** and loads the 504-node core subgraph in **~230 ms**. All Cypher runs client-side in 1–35 ms |

<details>
<summary><b>The graph model</b>: labels, relationships and properties</summary>

**Relationships modeled:** `(:File)-[:CONTAINS]->(:Symbol)`, `(:File)-[:IMPORTS]->(:File)`, `(:Symbol)-[:CALLS]->(:Symbol)`, `(:File)-[:CO_CHANGED_WITH {count, confidence}]->(:File)`, `(:Commit)-[:MODIFIED]->(:File)`, `(:Author)-[:AUTHORED]->(:Commit)`, `(:Episode)-[:TOUCHED]->(:File)`, `(:Lesson)-[:FROM]->(:Episode)`, `(:Lesson)-[:APPLIES_TO]->(:File|:Symbol)`, `(:Lesson)-[:SUPERSEDES]->(:Lesson)`.

```text
(:Author)-[:AUTHORED]->(:Commit)-[:MODIFIED]->(:File)<-[:CO_CHANGED_WITH {count, confidence}]-(:File)
                                                 │  ▲
                                       CONTAINS  │  │ IMPORTS
                                                 ▼  │
                     (:Symbol {embedding: VECTOR<FLOAT32>(256)})-[:CALLS]->(:Symbol)
                                                 ▲
                                  APPLIES_TO     │
(:Episode {agent_id, session})<-[:FROM]-(:Lesson {slot, validFrom, validTo, recordedAt, closedAt,
     │                                            embedding: VECTOR<FLOAT32>(256)})
     └─[:TOUCHED]->(:File)                          │  ▲
                                                    └──┘ SUPERSEDES (new → old)
```

</details>

---

## Three ways it reaches an agent

- **Before an edit** the Claude Code hook runs the same review as MCP. It shows up to five Git-only partners, local or fallback rankings, commit IDs, suggested tests, measured checks and active warnings. Unknown paths or an unavailable store leave the edit unblocked. See the [settings example](examples/claude-code-settings.json).
- **Before a commit: `repocortex query review`.** It diffs the working tree (or `--git A..B`, or explicit files) and lists co-change partners missing from the change, hidden ones first, plus warnings and a verdict (`OK` / `CHECK` / `REVIEW`, or `UNASSESSED` when there are no known changes). The same check is the MCP tool `review_changes`.
- **Any time, on demand: 8 MCP tools** over stdio (below).

You need Rust (the pinned `rust-toolchain.toml` makes `rustup` fetch 1.99.1, which `relate` 1.6 requires), git and Node 22. Everything runs offline after the first `cargo build`/`npm install`.

### CLI on the committed store

```bash
git clone https://github.com/ethaenall/repocortex.git && cd repocortex
cargo build --release
./target/release/repocortex demo                                   # narrated 7-step tour
./target/release/repocortex query review relate/relate/src/plan_node/mod.rs   # what would this change forget?
./target/release/repocortex query backtest                         # held-out accuracy on real history
# every query prints readable tables; add --json for the raw structured result
./target/release/repocortex query blast-radius relate/relate-storage/src/wal.rs
./target/release/repocortex query recall "is it safe to delete old WAL segments to save disk space?"
./target/release/repocortex query history relate/relate-storage/src/vfs/bundle.rs
./target/release/repocortex query hotspots --limit 10
./target/release/repocortex query symbols "group commit fsync batch"
./target/release/repocortex query why-coupled relate/relate-core/src/error.rs surfaces/relate-cli/src/errors.rs
./target/release/repocortex query cypher "MATCH (n:Lesson)-[:SUPERSEDES]->(o:Lesson) RETURN o.summary AS before, n.summary AS now"
```

### MCP: plug it into Claude Code or any MCP host

`.mcp.json` at the repo root registers both servers:

```json
{ "mcpServers": {
    "repocortex":      { "command": "./target/release/repocortex", "args": ["mcp", "--db", "./data/relate-repo.rl"] },
    "relate-readonly": { "command": "relate", "args": ["serve", "--mcp", "stdio", "--database", "./data/relate-repo.rl", "--read-only"] } } }
```

`repocortex` exposes `blast_radius`, `recall_lessons`, `record_lesson`, `review_changes`, `risk_hotspots`, `lesson_history`, `why_coupled` and `search_symbols`: JSON-RPC 2.0 over stdio, `structuredContent` results, all logs on stderr. `relate-readonly` gives raw `read_cypher`/`get_schema` over the same file. Both read through read-only opens, so they run side by side. A `.rl` bundle allows only one writer and no concurrent readers, so `record_lesson` takes the writer lease for that one call. If another process holds the file, the tool returns a clear `isError` result explaining it.

```bash
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}}' \
  '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"blast_radius","arguments":{"target_file":"relate/relate-storage/src/wal.rs"}}}' \
  | ./target/release/repocortex mcp --db data/relate-repo.rl
```

### Multi-agent concurrency bench (scratch store, keeps `data/` clean)

```bash
./target/release/repocortex bench-swarm --db /tmp/swarm-test.rl --agents 4 --writes-per-agent 10
```

### Browser explorer (`@relate/relate-wasm`, zero server)

```bash
cd web && npm install && npm run dev        # or: npm run build && npx vite preview
```

Choose **Graph explorer** and press **Play graph tour** (or open `/?story=1`): a captioned, auto-advancing tour that runs each query live and zooms the graph to its result. Arrow keys step through it, Esc closes it. The page boots Relate in WebAssembly and hydrates the exported subgraph. It also offers four one-click presets (**Blast Radius**, **Hidden Co-Change Traps**, **Risk Hotspots**, **Bi-Temporal Agent Lessons**), a **review a change** panel (type files or shift-click nodes, then *What did I forget?*), a **time-travel slider** ("what did agents believe on date X", an as-of query on the bi-temporal fields), **semantic recall** (embedded in the browser, then `SEARCH … VECTOR INDEX` in WASM), and a free Cypher editor with timings. Click any file node for its symbols and active warnings; the camera zooms to its neighbourhood. `web/dist/` is a static site that deploys to GitHub Pages as-is (relative `base`).

### Inspect the store with the official Relate CLI

```bash
relate --database data/relate-repo.rl "MATCH (n) RETURN labels(n), count(*) ORDER BY count(*) DESC"
relate info --database data/relate-repo.rl
```

(Install: `curl -sSfL https://relatedb.ai/install.sh | bash`, or build `surfaces/relate-cli` from the Relate repo.)

---

## Architecture

<details>
<summary><b>File map</b>: what each module does</summary>

| Path | Role |
|---|---|
| `src/db.rs` | `Database` wrapper: `.rl` open / read-only open, schema, `with_tx_retry` (typed `retryable` conflicts, rollback, exponential backoff + jitter), `compact` via `Database::clone` |
| `src/embed.rs` | Pure-Rust 256-dim code-semantic embedder |
| `src/indexer/parse.rs` | `syn` AST for Rust (fns, methods with `impl` container, structs, enums, traits, `use`/`mod`, calls incl. inside macros), regex fallback, Python and TS/JS extractors |
| `src/indexer/mod.rs` | Parallel parse, Rust module resolution (`crate::`/`super::`/`self::`/workspace crate names → files), Python/JS import resolution, call resolution (qualifier → same file → imported file → globally unique), batched `UNWIND` writes in explicit transactions |
| `src/indexer/git.rs` | `git log` → commits, authors, churn, `CO_CHANGED_WITH` (count ≥ 2, confidence = count / max(churn) ≥ 0.25, sweeping commits > 40 files ignored) |
| `src/memory.rs` | Bi-temporal `record_lesson` / `lesson_history` |
| `src/setup.rs` | `init`: merge the MCP server and the pre-edit hook into `.mcp.json` / `.claude/settings.json` |
| `src/review.rs` | `review` (missing co-change partners of a change set) and the leave-one-out `backtest` |
| `src/queries.rs` | `blast_radius`, `recall_lessons`, `risk_hotspots`, `why_coupled`, `timeline`, `search_symbols` |
| `src/mcp.rs` | MCP server (protocol 2025-06-18, also accepts 2025-03-26 / 2024-11-05) |
| `src/swarm.rs` | N-thread transactional writer bench + Cypher verification + latency percentiles |
| `src/mine.rs` | Mines lessons from git history: reverts, fix-ups, missed partners, ticket arcs, churn, with provenance and real-time supersession |
| `src/seed.rs` | Deterministic demo memory: 16 lessons by 4 simulated agents about real relatedb/relate files and symbols, with 4 later corrections (these are illustrative RepoCortex demo notes, not statements by the Relate maintainers) |
| `src/history.rs` | Git merge-base reviews, declaration and caller checks, isolated historical evaluations |
| `src/export.rs` | Core-subgraph JSON export for the browser |
| `tests/integration.rs` | 13 end-to-end tests on temp `.rl` files: real git fixture (Rust + Python + TS), supersession atomicity + rollback, all queries, MCP handler + stdio transport + shared-file lease behaviour, 4-thread swarm, export/compaction, review + backtest + the Claude Code hook binary |
| `web/` | TypeScript, Vite, Lucide, Geist, Relate WASM and a second WASM module compiled from the Rust ranker |

</details>

<details>
<summary><b>Where the data lives</b></summary>

- **`data/relate-repo.rl`**: the single-file Relate store. It holds the whole topology, git history, agent memory, constraints and both vector indexes. Every CLI command, the MCP server and `relate` itself open this file.
- **`web/public/relate-repo.seed.json`** holds the ranker inputs for 3,265 paths and 1,249 commits with indexed file changes. The graph explorer also has a 184-file projection, 522 symbols and all 122 lessons. The original store contains 1,479 commits including those with no indexed changes.

</details>

<details>
<summary><b>Notes and limits</b></summary>

- Call resolution is name-based with import and qualifier hints, not type inference. Very generic method names (`new`, `get`, `iter`, ...) are only linked within a file or through an explicit `Type::` qualifier, which trades recall for precision.
- The `.rl` bundle allows one process at a time when one of them writes (Relate ADR-0136). Run `relate-readonly` and RepoCortex's read tools together freely. Stop other holders before `record_lesson`, or point both at a directory store.
- Re-indexing is fully deterministic in content. The bytes of the `.rl` differ between runs because of commit timestamps inside the WAL/manifest.

</details>

---

## Rebuild everything from scratch

For an experiment on the latest upstream history, run the script below **in a disposable checkout**. It replaces the store and browser export. Use the committed store and the commands above to reproduce the published benchmark.

```bash
./scripts/verify.sh
```
