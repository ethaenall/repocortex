# Ranking: "which file did I forget?"

`repocortex query review` and `query backtest` use the same ranker
(`src/review.rs`). It replaces the v1 rule, `4 · Σ co-change confidence + import links`,
with a small learned linear model over 13 features. The weights were fitted on
older history and then frozen. The newest 60 commits, the reported test window,
were never used to choose features or weights.

## The benchmark

For each eligible commit (2–40 indexed files), hide one changed file and rank
candidates from the rest. Co-change statistics are rebuilt only from commits
strictly before the test commit (no look-ahead). Commits with more than 40 files
count as churn but couple nothing. A trial scores when the hidden file is in the
top k. We report top-1/5/10 and MRR; a hidden file that is never ranked counts as
reciprocal rank 0.

Windows are counted in eligible commits from newest. "commits 1–60" is the newest
60 eligible commits (the held-out test window), "61–120" the 60 before them, and
so on. The data is the shipped Relate store: 1,249 indexed commits, 3,265 files,
from 2026-11-06 to 2026-12-10.

## Features

| feature | what it measures |
|---|---|
| `cochange` | Σ over changed files a of n(a,b) / max(churn a, churn b), the v1 co-change signal |
| `cochange_2hop` | ln(1 + Σ P(x\|a)·P(b\|x)) through partners x with P(x\|a) ≥ 0.2 |
| `recent_churn` | ln(1 + Σ 2^(−age/50)) over the candidate's past commits (age in commits) |
| `import_walk` | Σ over changed files a with an IMPORTS link of 1 / import-degree(a) |
| `import_share` | share of the changed files linked to it by IMPORTS (either direction) |
| `imports_change` | how many changed files the candidate itself imports (capped at 3) |
| `import_degree` | ln(1 + import-degree): hubs are linked to everything |
| `calls` | ln(1 + changed files linked by a file-level CALLS edge) |
| `name_overlap` | ln(1 + best IDF-weighted path-token overlap with one changed file) |
| `topic` | IDF-weighted share of its path tokens that the change set uses |
| `test_pair` | `foo.rs` ↔ `tests/foo.rs`, `foo_test.go`, `App.test.tsx`, `test_foo.py` |
| `dir_proximity` | exp(−d/2), where d is the directory-tree distance to the nearest changed file |
| `same_component` | share of changed files with the same first two path components |

A file becomes a candidate if it has any of these ties: a co-change or 2-hop
partner, an import or call neighbour, or a file with history in the same or a
sibling directory, or one with the same stem.

## How the weights were fitted

* Model: a conditional logit (a softmax over each trial's candidates). It
  maximises Σ log P(hidden file) − ½·0.01·|w|² in standardised feature space,
  using damped Newton steps. The fitter samples 200 negatives per trial
  (deterministic). Uniform sampling of alternatives keeps conditional-logit
  estimates consistent. The fitter is `review::fit_conditional_logit`.
* Data: the four windows of eligible commits 61–120, 121–180, 181–240 and
  241–300 (2,268 trials). Commits 1–60 were never used.
* Feature selection: about 40 candidate features were explored offline. Each was
  judged by leave-one-window-out (LOWO) cross-validation over those four windows
  only: fit on three, score the fourth. Backward elimination on pooled LOWO MRR
  plateaued at about 12–16 features. The 13 above are that plateau plus two
  path features that helped LOWO.
* Reproduce: `repocortex query backtest --fit` refits on the same windows. It
  prints the weights and the in-sample and LOWO scores per window. Its output is
  exactly `review::WEIGHTS`.

| feature | weight | | feature | weight |
|---|---:|---|---|---:|
| cochange | +0.876 | | calls | +1.326 |
| cochange_2hop | −0.189 | | name_overlap | +1.562 |
| recent_churn | +0.960 | | topic | +1.837 |
| import_walk | +2.254 | | test_pair | +0.764 |
| import_share | +2.324 | | dir_proximity | +1.097 |
| imports_change | +0.424 | | same_component | −2.181 |
| import_degree | −0.189 | | | |

The three small or negative weights are corrections for correlated features, not
"evidence against". For example, sharing a top-level component adds nothing once
directory distance and path tokens are known, so `same_component` offsets the
double counting.

## Results (top-5 unless noted; `repocortex query backtest`)

### Test window: commits 1–60, held out (532 trials)

| method | top-1 | top-5 | top-10 | MRR |
|---|---:|---:|---:|---:|
| same directory | 7.3 | 14.8 | 20.5 | 0.118 |
| import graph only | 5.6 | 21.6 | 35.0 | 0.144 |
| git co-change only | 11.3 | 25.0 | 36.7 | 0.189 |
| v1: 4·co-change + imports | 15.8 | 34.0 | 47.4 | 0.255 |
| **as shipped in review** | 20.9 | **46.8** | 57.3 | 0.326 |
| **RepoCortex learned ranker** | **22.0** | 46.6 | 56.8 | **0.335** |

That is 2.16× the import graph and +12.6 points over v1 at top-5. MRR rises from
0.255 to 0.335.

### Every window

The "in-sample" numbers use the final weights. LOWO uses weights fitted without
that window. All numbers come from `backtest` and `backtest --fit`, except the
third table.

| window | role | trials | imports@5 | v1@5 | ours@1 | ours@5 | ours@10 | MRR | LOWO@5 / MRR |
|---|---|---:|---:|---:|---:|---:|---:|---:|---|
| 1–60 | **held-out (test)** | 532 | 21.6 | 34.0 | 22.0 | **46.6** | 56.8 | 0.335 | n/a |
| 61–120 | fit (`--skip 60`) | 598 | 18.6 | 26.9 | 19.9 | 42.8 | 53.7 | 0.313 | 42.6 / 0.306 |
| 121–180 | fit | 581 | 23.1 | 29.1 | 22.5 | 46.1 | 59.4 | 0.343 | 46.0 / 0.343 |
| 181–240 | fit | 439 | 23.9 | 32.3 | 23.5 | 47.6 | 57.6 | 0.348 | 46.9 / 0.345 |
| 241–300 | fit | 650 | 18.0 | 35.4 | 20.6 | 45.8 | 55.5 | 0.330 | 45.4 / 0.324 |
| 301–360 | **held-out (older)** | 615 | 15.8 | 26.3 | 15.6 | 40.7 | 52.7 | 0.275 | n/a |
| 361–420 | held-out (older) | 441 | 20.6 | 28.8 | 18.6 | 43.1 | 52.8 | 0.302 | n/a |
| 421–480 | held-out (older) | 608 | 22.4 | 30.6 | 16.8 | 43.1 | 55.4 | 0.291 | n/a |
| 481–540 | held-out (older) | 438 | 22.4 | 33.8 | 16.7 | 42.7 | 57.8 | 0.293 | n/a |
| 541–600 | held-out (older) | 483 | 18.8 | 28.0 | 21.7 | 41.0 | 53.8 | 0.314 | n/a |

`backtest --skip 300` reproduces the older rows. Those windows lie on the other
side of the fit windows in time, and each has less history behind it. The gain
over v1 holds in every window: between +9 and +17 points.

### What carries the signal

This is a group ablation, pooled LOWO over the four fit windows, from the
offline harness. That harness mirrors the Rust features to within about 0.2
points.

| model | top-1 | top-5 | top-10 | MRR |
|---|---:|---:|---:|---:|
| all 13 features | 21.1 | 45.3 | 55.9 | 0.328 |
| − imports (4) | 18.7 | 41.3 | 52.0 | 0.297 |
| − path names (3) | 19.2 | 41.5 | 52.1 | 0.302 |
| − co-change (2) | 20.4 | 42.8 | 54.2 | 0.316 |
| − calls | 20.2 | 43.7 | 55.2 | 0.317 |
| − location (2) | 21.3 | 44.3 | 55.9 | 0.324 |
| − recency | 21.5 | 44.4 | 55.1 | 0.326 |

No single source wins on its own. The jump comes from normalising each source
properly and combining them. The import graph is normalised by degree (a link
from a hub says little) and by the share of the change set. The path vocabulary
is weighted by IDF.

### Ideas that did not help (LOWO, fit windows only)

* **Recency-weighted co-change.** Exponential decay of pair counts, with
  half-lives of 25, 50 and 100 commits, tried as noisy-OR and as a sum. It was
  always eliminated, because the history is only one month long. Recency helps
  only as the candidate's own decayed churn.
* **Other aggregations of co-change.** Confidence P(b|a), noisy-OR, max, and
  "repeated" pairs (≥ 2 commits, the stored-edge rule) added nothing over the
  conservative-confidence sum (the repeated-pair weight fitted to −0.2).
* **Other features.** Feature interactions, within-trial normalised or rank
  features, a working-set feature ("changed in the last 3 or 10 commits") and
  raw Jaccard of path tokens all stayed within noise (under 1 point).
* **Author signal.** It was not attempted: two authors account for 97% of
  commits, so it cannot separate files.

## Review: ranking vs. alarms

`review` lists the ranker's top 25 (`likely_missing`, each with `rank` and a
softmax `score`, the "chance" shown). Within that list, hidden partners come
first: git ties them to the change under the stored-edge rule (≥ 2 commits,
confidence ≥ 0.25), and no import or call does. The backtest measures that exact
order as "as shipped in review": 46.8% top-5, the same as the pure ranker.

The verdict stays evidence-based. It is REVIEW when a hidden partner has
co-change ≥ 0.4 or a critical or high agent warning applies. Hidden partners are
collected into `hidden_partners` whatever their rank, because a ranking score is
not a calibrated alarm.

We measured the alternative. Promoting every hidden partner to the top drops
top-5 to 25.0% (40.2% if only partners with co-change ≥ 0.4 are promoted). Hidden
coupling is a high-value warning, but it is usually not the most likely
forgotten file.

## Caveats

* **Mild leak, as in v1.** The import and call graphs, the path vocabulary (IDF)
  and the set of existing files come from the current index, not from the state
  at each test commit. Co-change, churn and recency are strictly point-in-time.
* **Short history.** One month, 1,249 commits. Trials come in clusters: a
  40-file commit contributes 40 correlated trials, so a window's top-5 has a
  standard error of a few points. Differences under about 2 points between
  feature sets are noise.
* **Fitted on one repository.** The weights are fitted on Relate and shipped as
  defaults for every repo. On a very different codebase, run
  `repocortex query backtest --fit` on your own store and compare its LOWO
  numbers against `backtest`.
* **Exploration hygiene.** Early in exploration, two over-complete prototype
  models (19 and 29 features) were scored once on the test window (43.4% and
  44.4% top-5). After that, every choice used LOWO on the fit windows only. The
  final model's test number was computed once.
* **The hard cases.** Files with no import link to the rest of their commit
  remain hard. In the test window 69 trials had no such link, and the ranker
  recovers 7 of them in its top 5.
* **Speed.** `backtest` now replays five windows, one per thread: about 3 s on
  the demo store, previously 1.7 s for one window. `review` loads the history
  and graphs once per call: about 0.2–0.3 s.
