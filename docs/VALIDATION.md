# Can RepoCortex find a missing file on an unfamiliar project?

Open **Validation**. Select a project, pick a stripe or filter to misses. Open any graph and add or remove files to test a different change. **Verify all 505 trials** runs the Rust model in the browser on the 120 saved parent graphs. It checks the exact rank for hits and membership outside the top five for misses. Git and import baseline ranks come from the native evaluator.

![Top-five recall and a live ranking in the validation workspace](img/validation.png)

## Results

The table counts hidden paths recovered in five guesses. Each link pins a repository tip. The frozen model was trained on Relate. We used the same weights across all four projects.

| Project | Paths | Added | Imports | Git alone | Model | Review order |
|---|---:|---:|---:|---:|---:|---:|
| [serde-rs/json](https://github.com/serde-rs/json/tree/fb0e0849a5f39efdf2847519d762fd130ec9f290) · Rust | 86 | 1 | 35 | 38 | 51 | 49 |
| [pallets/flask](https://github.com/pallets/flask/tree/49943b5a94413a530761350f04e896f76e8d620e) · Python | 104 | 0 | 21 | 26 | 48 | 38 |
| [go-chi/chi](https://github.com/go-chi/chi/tree/7a71d40988a63728d8a700c0667325ed29fd3933) · Go | 85 | 6 | 0 | 56 | 55 | 56 |
| [sindresorhus/ky](https://github.com/sindresorhus/ky/tree/1feef4d0774c3704a5bf1e36f3c9f4e10367b72a) · TypeScript | 230 | 10 | 51 | 107 | 93 | 93 |
| **Pooled** | **505** | **17** | **107** | **227** | **247** | **236** |
| **Recall** | | | **21.2%** | **45.0%** | **48.9%** | **46.7%** |

The model gained 20 hits over Git alone. Git alone won on Ky and Chi. Ky contributes 230 trials, so commit size matters. Chi's zero measures the import links resolved by our indexer, which does not model all package-level relationships. Each project's language label describes the main project. The evaluator includes every supported source language in the checkout.

### Protocol

1. Walk non-merge commits with one parent in Git topological order from each pin. Stop at 30 eligible commits. Filter to supported source paths, excluding skipped and hidden directories, declarations ending in `.d.ts` and minified JavaScript. Keep changes with 2–40 such paths and at least two paths indexed at the parent. A rename is a deletion plus an addition.
2. In a temporary local clone, detach at the **parent**. Build a fresh Relate database with up to 250 earlier non-merge commits, code links, file names and symbols. Only commits touching indexed paths enter the ranking snapshot. The graph construction never reads the target tree.
3. Hide each changed source path in turn. Supply the other indexed changed paths. A newly added target is absent from the candidate universe and scores a miss. We exclude changes with fewer than two existing paths, including changes consisting entirely of new files. Those excluded changes are outside the claim. The remaining 17 additions are in the denominator.
4. Count one hit when the target ranks 1–5. Imports ranks positive direct file links in either direction. Git sums each pair's joint count divided by the larger individual churn, using positive scores. Ties use path order. The model uses 18 features. Review order promotes strong Git-only partners within the model's first 25. The independent hidden alert list can also contain paths below that cutoff.
5. Pool by hidden file. Trials from one commit share evidence. No independence assumption or statistical significance claim is made. A file in a commit is an observable target. Whether a change was necessary, whether a warning would prevent a defect and how often users accept suggestions need separate evaluation.

The [Relate replay](RANKING.md) is a different experiment with a current path vocabulary and static code links. We keep its 532 cases out of these numbers.

## The 27-hour case

The [refactor](https://github.com/relatedb/relate/commit/e0b6ad7ff8a541774173d89f60a7e9ad479254e6) changed 36 paths. At its [parent](https://github.com/relatedb/relate/commit/5d65d8941552f02272c3dd9fd0f530d9022a19fb), 30 were indexed. The other six included two new Rust paths and four Cargo files. The case uses a 1,500-commit limit to include all available history. Of the 364 earlier non-merge commits, 286 touched indexed paths.

The model puts `plan_keys.rs` at #58. The independent Git rule flags it among six candidates. Two commits ([cad49481](https://github.com/relatedb/relate/commit/cad49481a0ce21fe623f7f805a1e9c7bd84d8037) and [2f46d9a9](https://github.com/relatedb/relate/commit/2f46d9a93117307ca7505c0c05ea309da0e96f0c)) touched it alongside `plan_node/mod.rs`. Relate's browser engine traverses MODIFIED relationships to recover that evidence. The [follow-up](https://github.com/relatedb/relate/commit/33809c47e0d73821c92d01245579e6222967c917) touched four paths including that one. The ticket and timing connect the changes. We cannot tell whether the authors intended to split them.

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
