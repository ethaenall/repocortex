# Can RepoCortex find a missing file on an unfamiliar project?

[Compare one-shot Qwen file picks and inspect the inputs](PICKS.md). Open **Validation → Compare Qwen** for the recorded model calls. The ranking benchmarks below use the Rust engine directly.

Open **Validation**. Pick a project or filter to files gained or lost by fitting a model to this project's history. Open any graph and change the input. **Verify all 477 trials** runs both Rust ranking methods on the held-out graphs. Switch to **Development** to rerun another 505. Verification checks the hidden path’s exact rank when found and its absence from the top five otherwise. The native evaluator supplies Git and import ranks.

![Top-five recall and a live ranking in the validation workspace](img/validation.png)

## Results

We developed the local fit on four projects, then fixed the algorithm and tested four additional projects. Each test starts with the graph at the parent commit. The original trees are trained on Relate. The new method also learns from that project's earlier history. Neither method gets the hidden path or the target commit as training data.

Each cell counts hidden paths recovered in five guesses. Added files are included in Paths. Gained and Lost compare local fit with the original trees. Each project links to its pinned revision.

## Held-out projects

| Project | Paths | Added | Imports | Git | Original | Local | Gained | Lost |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| [tokio-rs/axum](https://github.com/tokio-rs/axum/tree/7b4c83c96fd596f61ca787d0b64cc79b542b5b59) · Rust | 125 | 14 | 33 | 49 | 53 | 57 | 7 | 3 |
| [encode/httpx](https://github.com/encode/httpx/tree/e347fb5e93b91f7cf63a575f595f33db8d90fe20) · Python | 139 | 1 | 59 | 54 | 75 | 71 | 9 | 13 |
| [sindresorhus/got](https://github.com/sindresorhus/got/tree/25cb4bfae8cee947865f508cf66bc3fd8ab86569) · TypeScript | 128 | 3 | 24 | 56 | 54 | 58 | 9 | 5 |
| [spf13/cobra](https://github.com/spf13/cobra/tree/adbc8813901bba65827259daa8e22ff94ec1f30e) · Go | 85 | 2 | 3 | 51 | 51 | 61 | 14 | 4 |
| **Total** | **477** | **20** | **119** | **210** | **233** | **247** | **39** | **25** |

Local fit found 51.8% of the hidden paths. The original found 48.8%, Git 44.0% and imports 24.9%. The net gain over the original was 14 paths. On HTTPX the local model gained nine hits and lost thirteen. On Cobra it gained fourteen and lost four.

## Development projects

| Project | Paths | Added | Imports | Git | Original | Local | Gained | Lost |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| [serde-rs/json](https://github.com/serde-rs/json/tree/fb0e0849a5f39efdf2847519d762fd130ec9f290) · Rust | 86 | 1 | 35 | 38 | 51 | 53 | 6 | 4 |
| [pallets/flask](https://github.com/pallets/flask/tree/49943b5a94413a530761350f04e896f76e8d620e) · Python | 104 | 0 | 21 | 26 | 48 | 52 | 8 | 4 |
| [go-chi/chi](https://github.com/go-chi/chi/tree/7a71d40988a63728d8a700c0667325ed29fd3933) · Go | 85 | 6 | 0 | 56 | 55 | 63 | 8 | 0 |
| [sindresorhus/ky](https://github.com/sindresorhus/ky/tree/1feef4d0774c3704a5bf1e36f3c9f4e10367b72a) · TypeScript | 230 | 10 | 51 | 107 | 93 | 125 | 43 | 11 |
| **Total** | **505** | **17** | **107** | **227** | **247** | **293** | **65** | **19** |

The original model found 247 paths and the local fit found 293. Ky accounts for 230 trials. Chi’s zero reflects the import links resolved by our indexer, which misses package-level relationships. Project labels describe the main language. We include all supported source languages.

## Protocol

1. Walk non-merge commits with one parent in Git topological order from each pin. Stop at 30 eligible commits. Filter to supported source paths, excluding skipped and hidden directories, declarations ending in `.d.ts` and minified JavaScript. Keep changes with 2–40 such paths and at least two paths indexed at the parent. A rename is a deletion plus an addition.
2. In a temporary local clone, detach at the **parent**. Build a fresh Relate database with up to 250 earlier non-merge commits, code links, file names and symbols. Only commits touching indexed paths enter the ranking snapshot. The graph construction never reads the target tree.
3. Hide each changed source path in turn. Supply the other indexed changed paths. A newly added target is absent from the candidate universe and scores a miss. We exclude changes with fewer than two existing paths, including changes consisting entirely of new files. Those excluded changes are outside the claim. The remaining 20 held-out and 17 development additions are in the denominator.
4. Count one hit when the target ranks 1–5. Imports ranks positive direct file links in either direction. Git sums each pair's joint count divided by the larger individual churn, using positive scores. Ties use path order. The original model uses 18 features. The [local model](RANKING.md#local-fit) fits 24 features inside each parent, with the same candidate set and a fallback to the original below 12 examples. All 240 parents cleared this threshold. Review order promotes strong Git-only partners within the model's first 25. The independent hidden alert list can also contain paths below that cutoff.
5. Pool by hidden file. Trials from one commit share evidence. No independence assumption or statistical significance claim is made. A file in a commit is an observable target. Whether a change was necessary, whether a warning would prevent a defect and how often users accept suggestions need separate evaluation.

The [Relate replay](RANKING.md) is a different experiment with a current path vocabulary and static code links. We keep its 532 cases out of these numbers.

## The 27-hour case

The [refactor](https://github.com/relatedb/relate/commit/e0b6ad7ff8a541774173d89f60a7e9ad479254e6) changed 36 paths. At its [parent](https://github.com/relatedb/relate/commit/5d65d8941552f02272c3dd9fd0f530d9022a19fb), 30 were indexed. The other six included two new Rust paths and four Cargo files. The case uses a 1,500-commit limit to include all available history. Of the 364 earlier non-merge commits, 286 touched indexed paths.

The original model puts `plan_keys.rs` at #58. The independent Git rule flags it among six candidates. Two commits ([cad49481](https://github.com/relatedb/relate/commit/cad49481a0ce21fe623f7f805a1e9c7bd84d8037) and [2f46d9a9](https://github.com/relatedb/relate/commit/2f46d9a93117307ca7505c0c05ea309da0e96f0c)) touched it alongside `plan_node/mod.rs`. Relate's browser engine traverses MODIFIED relationships to recover that evidence. The [follow-up](https://github.com/relatedb/relate/commit/33809c47e0d73821c92d01245579e6222967c917) touched four paths including that one. The ticket and timing connect the changes. We cannot tell whether the authors intended to split them.

This is a retrospective, hand-selected example. The frozen model was fitted later on Relate. The Git-only rule uses the parent graph and works independently of model rank. The smaller number of paths in the original browser replay reflects its restriction to files surviving in the current index.

## Reproduce

Use Git, Python 3 and the repository's pinned Rust toolchain. These commands fetch public repositories into temporary directories. The scripts compare regenerated data with the files in [web/public/validation](../web/public/validation). They leave the bundled store alone.

```sh
./scripts/validate.sh
python3 scripts/case-study.py

# Inspect one of your own projects. Choose a new output path.
./target/release/repocortex validate /path/to/repo --rev HEAD --limit 30 --max-commits 250 --out trials.json
```

Inspect the [native evaluator](../src/history.rs), [browser verifier](../web/src/validation.ts) and [case study](../web/src/incident.ts). The fixtures contain derived paths, graph connections and revision IDs. The case study also includes symbol locations. Source licenses are bundled in [web/public/licenses](../web/public/licenses).
