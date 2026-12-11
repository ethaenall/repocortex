# Ranking: "which file did I forget?"

`repocortex query review` and `query backtest` use the same ranker
(`src/review.rs`). Since this round that is a small **boosted ranker**: 200
LambdaRank regression trees (`src/review/boost.rs`, no dependencies) over 18
features. The previous **linear v2 ranker** (13 features, conditional logit) stays
in the backtest as a baseline, next to v1 (`4 · Σ co-change confidence + import
links`). Both models were fitted on older history and then frozen. The newest 60
commits, the reported test window, were never used to choose features,
parameters or weights.

## Local fit

**Ranked** starts with a second model when enough history is available. [Local::fit](../src/review/adapt.rs) learns from the current repository. The browser caches that fit for the life of one graph. The CLI and MCP return it under `local`. The original review order, independent hidden alerts and Relate replay stay available.

1. Use the latest 64 eligible changes, reduced to 16 for graphs above 800 indexed paths. Evenly sample up to four hidden paths per change. During fitting, Git features use only the prefix before each example. The static vocabulary and code links are those of the current graph. For historical validation that graph stops at the **parent** of the evaluated commit.
2. Keep a sample only when the generator finds the hidden path and at least one alternative. Retain up to 99 competitors, prioritizing joint history, import links and activity. Each example has one correct answer.
3. The 18 original features are rescaled where needed. Add shared commit count, churn, decayed recent joint work, similarity of change sizes, extension agreement and test status. Fit a conditional softmax with L2 regularization in 36 steps. With fewer than 12 examples keep the original order.
4. Add the learned linear score to 0.4 times the tree score. Sort descending and break ties by original order. In `local.top`, array order gives the local rank and `rank` records the original position. Drivers are the three largest positive local terms above 0.05. They explain part of a score and do not establish causation. The no-history comparison belongs to the original model.

See [historical validation](VALIDATION.md) for the development and held-out cohorts. We fixed the algorithm before running the second cohort. The numbers below describe the original Relate experiment.

## The Relate benchmark

For each eligible commit (2–40 indexed files), hide one changed file and rank
candidates from the rest. Co-change statistics are rebuilt only from commits
strictly before the test commit (no look-ahead). Commits with more than 40 files
count as churn but couple nothing. A trial scores when the hidden file is in the
top k. We report top-1/5/10 and MRR; a hidden file that is never ranked counts as
reciprocal rank 0.

Windows are counted in eligible commits from newest. "commits 1–60" is the newest
60 eligible commits (the held-out test window), "61–120" the 60 before them, and
so on. The data is the shipped Relate store: 1,479 commits (1,249 of them touch
an indexed file), 3,265 files, from 2026-11-06 to 2026-12-10. Only indexed source
files (`.rs .py .java .js .go .mjs .ts`) take part, so Relate's `.changes/*.md`
release notes are never hidden or suggested (see below).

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
| `commit_jaccard` *(new)* | max Jaccard overlap between the change set and one past commit (2–40 files) that touched the candidate |
| `confidence_max` *(new)* | max over changed files a of P(b\|a) = n(a,b) / churn(a) |
| `cochange_share` *(new)* | share of the changed files the candidate has ever co-changed with |
| `dir_share` *(new)* | share of the changed files in the candidate's own directory |
| `last_touch` *(new)* | exp(−age/10), age in commits since the candidate last changed |

The linear v2 model uses the first 13 (its weights for the new five are 0). A
file becomes a candidate if it has any of these ties: a co-change or 2-hop
partner, an import or call neighbour, or a file with history in the same or a
sibling directory, or one with the same stem. That set holds the hidden file in
99.2% of test trials (see "How high can it go?").

## How the rankers were fitted

Both use the same training data: the four windows of eligible commits 61–120,
121–180, 181–240 and 241–300 (2,268 trials). Each trial keeps the hidden file
plus 200 candidates sampled uniformly (deterministic xorshift).

* **Linear v2:** a conditional logit (softmax over each trial's candidates),
  maximising Σ log P(hidden) − ½·0.01·|w|² in standardised feature space with
  damped Newton steps (`review::fit_conditional_logit`). Weights unchanged from
  the previous round.
* **Boosted:** gradient-boosted regression trees with LambdaRank gradients
  (NDCG, pairs truncated at the top 20, |Δscore|-normalised, as LightGBM's
  `lambdarank`). Histogram splits (≤ 255 bins), leaf-wise growth to 15 leaves,
  at least 200 rows per leaf, learning rate 0.05, 200 rounds, no bagging and no
  feature sampling, so training is deterministic. The softmax scale behind
  review's "chance" (1.14) is fitted on out-of-fold scores.
* **How the choices were made.** An offline harness (numpy plus LightGBM, not
  shipped) dumped every candidate's features for the fit windows and judged each
  idea by leave-one-window-out (LOWO) over those four windows only. It tested 17
  extra features and several learners; the table under "How high can it go?"
  lists them. The five new features were picked from the extras by split gain,
  to keep the model small (base + 5: 47.2% LOWO top-5; base + all: 47.4%). The
  tree parameters were set in that harness. In the Rust trainer, three
  alternatives (7, 15 and 31 leaves, 200–300 rounds) agreed within 0.4 points of
  LOWO top-5. Before the test
  run the frozen model was checked once on the older windows 301–600, which no
  model is fitted on (results below).
* **Reproduce:** `repocortex query backtest --fit` refits both models on the
  same windows. It prints the linear weights, the in-sample and LOWO scores per
  window for both, and whether the boosted model is identical to the shipped
  `src/review/ranker_model.json`. The frozen model predates the switch to portable `libm` for native and
  WebAssembly feature calculations. A fresh fit on this build returned
  `matches_shipped: false`. Use the committed model and `query backtest`
  to reproduce inference. The training command does not replace the frozen model
  unless directed to do so. Use
  `--model-out PATH` to write it. Training five models (all windows plus four
  folds) takes about 60 s on 4 cores.

| linear v2 feature | weight | | feature | weight |
|---|---:|---|---|---:|
| cochange | +0.876 | | calls | +1.326 |
| cochange_2hop | −0.189 | | name_overlap | +1.562 |
| recent_churn | +0.960 | | topic | +1.837 |
| import_walk | +2.254 | | test_pair | +0.764 |
| import_share | +2.324 | | dir_proximity | +1.097 |
| imports_change | +0.424 | | same_component | −2.181 |
| import_degree | −0.189 | | | |

The three small or negative linear weights are corrections for correlated
features, not "evidence against". The trees need no such corrections. They can
learn "co-change matters when the change set is small, directory when it is
large" and "an import link from a hub means little", which a linear score cannot.

## Results (`repocortex query backtest`)

### Test window: commits 1–60, held out (532 trials, frozen model)

| method | top-1 | top-5 | top-10 | MRR |
|---|---:|---:|---:|---:|
| same directory | 7.3 | 14.8 | 20.5 | 0.118 |
| import graph only | 5.6 | 21.6 | 35.0 | 0.144 |
| git co-change only | 11.3 | 25.0 | 36.7 | 0.189 |
| v1: 4·co-change + imports | 15.8 | 34.0 | 47.4 | 0.255 |
| v2: linear, 13 features (previous) | 22.0 | 46.6 | 56.8 | 0.335 |
| as shipped in review | 19.7 | 50.4 | **66.5** | 0.329 |
| **RepoCortex boosted ranker** | **24.1** | **51.9** | **66.5** | **0.368** |

That is 2.40× the import graph and +17.9 points over v1 at top-5. Over the linear
v2 it gains +5.3 points top-5, +9.7 points top-10 and +0.033 MRR. About 2 of
those top-5 points come from brand-new files (see the leak note below). On files
that already existed, with strictly point-in-time candidates, the gain is +3.6
points top-5 (47.7% → 51.3%) and +0.022 MRR.

### Every window

Fit windows show LOWO for the boosted model: a model trained on the other three
windows, scored on this one. In-sample scores of trees are meaningless (59% top-5).
The older windows lie on the other side of the fit windows in time, and each has
less history behind it.

| window | role | trials | imports@5 | v1@5 | v2@5 | ours@1 | ours@5 | ours@10 | MRR |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|
| 1–60 | **held-out (test)** | 532 | 21.6 | 34.0 | 46.6 | 24.1 | **51.9** | 66.5 | 0.368 |
| 61–120 | fit, LOWO | 598 | 18.6 | 26.9 | 42.6* | 24.2 | 44.5 | 57.2 | 0.343 |
| 121–180 | fit, LOWO | 581 | 23.1 | 29.1 | 46.0* | 24.8 | 50.1 | 61.8 | 0.368 |
| 181–240 | fit, LOWO | 439 | 23.9 | 32.3 | 46.9* | 21.0 | 51.5 | 61.5 | 0.341 |
| 241–300 | fit, LOWO | 650 | 18.0 | 35.4 | 45.4* | 18.0 | 43.5 | 56.5 | 0.303 |
| *pooled fit LOWO* | | 2,268 | | | 45.1* | 22.0 | 47.0 | 59.0 | 0.338 |
| 301–360 | held-out (older) | 615 | 15.8 | 26.3 | 40.7 | 19.3 | 46.0 | 57.7 | 0.317 |
| 361–420 | held-out (older) | 441 | 20.6 | 28.8 | 43.1 | 22.2 | 47.6 | 59.2 | 0.342 |
| 421–480 | held-out (older) | 608 | 22.4 | 30.6 | 43.1 | 19.6 | 46.2 | 60.0 | 0.324 |
| 481–540 | held-out (older) | 438 | 22.4 | 33.8 | 42.7 | 17.4 | 47.9 | 61.9 | 0.318 |
| 541–600 | held-out (older) | 483 | 18.8 | 28.0 | 41.0 | 20.5 | 44.1 | 57.8 | 0.318 |

\* linear LOWO. `backtest --skip 300` reproduces the older rows and `--fit` the
LOWO rows. The boosted model beats the linear one in every held-out window: by
+3.1 to +5.5 points top-5. In pooled fit LOWO it wins
by +1.9 points top-5, +2.9 top-10 and +0.010 MRR. Three of the four fit windows
favour it, by +1.9 to +4.6 points. Window 241–300 favours the linear model
(43.5 vs 45.4). So expect +2 to +5 points, not a step change.

## How high can it go?

Short answer: not "way higher" with what a review knows. Recall@any-k is already
at 99%. Most of the remaining gap is files that history ties to the change no
more than a dozen equally plausible siblings, and about 14% of trials history
cannot know at all. The numbers come from the ceiling block of `query backtest`
(every window carries it in `--json`).

### What each trial's hidden file was

| class | test 1–60 | fit 61–300 | in candidate set (test) |
|---|---:|---:|---:|
| **brand-new file**: first appears in this very commit | 11.7% (62) | 12.4% (281) | 98.4% |
| **no tie**: existed, but never co-changed with the kept files and no import/call link | 2.4% (13) | 3.5% (80) | 76.9% |
| **predictable**: at least one earlier co-change or an import/call link with the kept files | 85.9% (457) | 84.1% (1,907) | 100% |
| all | 532 | 2,268 | **99.2%** (fit: 98.3%) |

* "Brand-new" and "never modified before" are the same class here. The store
  holds the full history from the repository's first commit, so a file's first
  appearance is its creation (or a rename, which `--no-renames` records as an
  add). The share varies by window, 8–18% in the older ones.
* **Coverage is not the bottleneck.** The candidate set holds the hidden file in
  99.2% of test trials, so 99.2% is the most any reordering could reach. The
  1% that is missing is no-tie files in distant directories.
* **Brand-new files and the index leak.** A file that did not exist before the
  commit has no history. It becomes a candidate only through today's import or
  call graph, which already contains it. The boosted ranker learned that "no
  history but an import link" marks a file just created, and puts 56.5% of them
  in its top 5 (linear v2: 38.7%). In the backtest that knowledge comes from
  the future. In real use it is the "created the file but never ran `git add`"
  case, if the index was built from the working tree. We did not add an explicit
  "no history" feature: it gained 1.5 points of LOWO, all from this leak. To keep
  the headline honest we also report existing files only:

| test window, existing files only (470 trials) | top-1 | top-5 | top-10 | MRR |
|---|---:|---:|---:|---:|
| linear v2 | 23.2 | 47.7 | 58.1 | 0.346 |
| boosted, candidates from today's index | 23.4 | 51.3 | 66.2 | 0.364 |
| boosted, **only files that existed before the commit** (strict point-in-time) | 23.6 | **51.3** | 66.2 | 0.368 |

* **No-tie files (2–5%) are hopeless by construction.** Neither ranker puts any
  of them in the top 10.
* **`.changes/*.md` release notes** come with many Relate commits: 560 of
  1,479 touch `.changes/`. They are not indexed (markdown is not a source
  language here), so they never appear in a trial: not a freebie, not a
  guaranteed miss. Had they been indexed, each note would be a brand-new file
  with a unique name. 571 notes were added and one was ever edited afterwards;
  the rest are deleted at release. So a ranker of existing files could never
  name one. At most a rule could say "this repository usually adds a release
  note".

### The predictable subset

| test window, predictable trials (457) | top-1 | top-5 | top-10 | MRR |
|---|---:|---:|---:|---:|
| linear v2 | 23.9 | 49.0 | 59.7 | 0.356 |
| boosted | 24.1 | 52.7 | 68.1 | 0.375 |

Even when history or the graph does tie the file to the change, it is in the top 5
only half the time. The failures look like this (fit window, 15-file commit in
`relate-core/src/temporal/`): the hidden `tests_year_width.rs` co-changed with the
module and sits in its directory. So do `tests_arith.rs`, `tests_civil_zoned.rs`,
`test_support.rs`, `zone/grammar.rs` and `mod.rs`, which outrank it. All of them
are equally plausible, and nothing that exists before the commit says which test
file this change needed.

### Commit size

| files in commit | share of trials | predictable | top-5 v2 → boosted | MRR v2 → boosted |
|---|---:|---:|---:|---:|
| 2 | 3.4% | 100% | 27.8 → 27.8 | 0.196 → 0.237 |
| 3–5 | 7.9% | 83% | 57.1 → 64.3 | 0.413 → 0.471 |
| 6–10 | 25.9% | 80% | 52.9 → 63.0 | 0.373 → 0.430 |
| 11–20 | 50.4% | 88% | 42.2 → 45.5 | 0.317 → 0.331 |
| 21–40 | 12.4% | 88% | 50.0 → 53.0 | 0.322 → 0.361 |

Hiding one of two files leaves a single clue: 2-file commits are the hardest.
But more files do not mean easier. 11–20-file commits are half of all trials and
the second-hardest, because those changes sweep a whole subsystem, and the clues
point at dozens of siblings equally. The sweet spot is 3–10 files (63–64% top-5).

### What else we tried, and why it is not higher

All numbers are pooled LOWO over the four fit windows (2,268 trials) from the
offline harness. The linear v2 baseline scores 45.1% top-5 and 0.327 MRR there.

| idea | top-5 | MRR | verdict |
|---|---:|---:|---|
| 17 extra features in the linear model (commit-kNN votes, confidence, recency, extension and directory shares, …, including the leaky "no history" indicator) | 45.6 | 0.333 | forward selection without the leaky ones stops after one (`commit_jaccard`, 45.3 / 0.334): linear is saturated |
| boosted trees, 13 base features | 46.2 | 0.336 | the learner is the gain |
| **boosted trees, base + 5 (shipped)** | **47.0** | **0.343** | deterministic; the Rust trainer gets 47.0 / 0.338 |
| boosted trees, base + 15 non-leaky extras (with bagging) | 47.4 | 0.353 | within noise of the shipped set, 10 more features |
| second-stage rerank of the linear top 50 with trees | 47.3 | 0.344 | same as one stage |
| trees with a softmax (conditional-logit) objective | 43.3 | 0.323 | LambdaRank is better |
| "no history" indicator | +1.5 pts | | **rejected: leak** (see brand-new files) |
| **clairvoyant history**: co-change counted over all 1,249 commits, past *and future*, minus the test commit | co-change only 24.8 → 28.9; v1 31.0 → 33.2; linear 45.5 → 45.0 | | 4× more history barely moves co-change and does not move the ranker. History length is not the limit |
| **diff content** (identifiers on the +/− lines of the kept files vs. each top-60 candidate's content at the parent commit, IDF-weighted; via `git`) | 46.5 | 0.350 | +1.4 top-5 / +0.023 MRR, mostly top-1. Real but small. It needs the repository at review time, so it is not shipped |
| ticket IDs from the commit message (`REL8-…`, `ADR-…`) linking to earlier commits | | | only 9% of trials have an earlier commit with the same ID, and the hidden file is in its files in 3% |

**Commit message: not used.** `review` runs on a staged change, and the message
usually does not exist yet. Also, `query review --git` reads only `git diff`.
Free text can name the hidden file, so it would leak in a backtest. The one
structured part, ticket IDs, carries almost no signal (above).

**So: ~52% top-5 / ~67% top-10 on this repository is close to what these signals
allow.** About 14% of trials (brand-new and no-tie files) cannot be predicted
from history, and most of the rest are lost to near-ties. The next real gain
would come from content: the diff itself, and which symbols it touches. Our quick
probe of that put the gain at a point or two.

## What carries the signal (linear v2)

This is a group ablation, pooled LOWO over the four fit windows, for the linear
model.

| model | top-1 | top-5 | top-10 | MRR |
|---|---:|---:|---:|---:|
| all 13 features | 21.1 | 45.3 | 55.9 | 0.328 |
| − imports (4) | 18.7 | 41.3 | 52.0 | 0.297 |
| − path names (3) | 19.2 | 41.5 | 52.1 | 0.302 |
| − co-change (2) | 20.4 | 42.8 | 54.2 | 0.316 |
| − calls | 20.2 | 43.7 | 55.2 | 0.317 |
| − location (2) | 21.3 | 44.3 | 55.9 | 0.324 |
| − recency | 21.5 | 44.4 | 55.1 | 0.326 |

The trees lean the same way. In the offline LightGBM model with all extras, the
features with the most total split gain are `import_walk` (far ahead),
`name_overlap`, `import_share`, `calls`, `topic`, `commit_jaccard` and
`cochange`.

### Ideas that did not help earlier (LOWO, fit windows only)

* **Recency-weighted co-change** (half-lives of 25, 50 and 100 commits) and other
  aggregations (confidence, noisy-OR, max, repeated pairs) added nothing over
  the conservative-confidence sum.
* **Feature interactions in the linear model**, within-trial rank features, a
  working-set feature and raw path-token Jaccard: all within noise. The trees
  now capture interactions directly.
* **Author signal** was not attempted: two authors account for 97% of commits.

## Review: ranking vs. alarms

`review` lists the ranker's top 25 (`likely_missing`, each with `rank` and a
softmax `score`, the "chance" shown). Within that list, hidden partners come
first: git ties them to the change under the stored-edge rule (≥ 2 commits,
confidence ≥ 0.25), and no import or call does. The backtest measures that exact
order as "as shipped in review": 50.4% top-5 and 66.5% top-10 on the test window.
That is 1.3 points below the pure ranker at top-5 and 0.04 below in MRR: promoting
hidden partners costs top-1, but they are shown separately as alarms anyway.

The verdict stays evidence-based. It is REVIEW when a hidden partner has
co-change ≥ 0.4 or a critical or high agent warning applies. Hidden partners are
collected into `hidden_partners` whatever their rank, because a ranking score is
not a calibrated alarm.

With the linear v2 ranker we measured the alternative: promoting every hidden
partner to the very top dropped top-5 to 25.0% (40.2% if only partners with
co-change ≥ 0.4 are promoted). Hidden coupling is a high-value warning, but it is
usually not the most likely forgotten file.

## Caveats

* **Mild leak, as in v1 and v2.** The import and call graphs, the path vocabulary
  (IDF) and the set of existing files come from the current index, not from the
  state at each test commit. Co-change, churn and recency are strictly
  point-in-time. The brand-new-file effect above is this leak, made visible.
  The strict point-in-time number for existing files is 51.3% top-5.
* **Short history.** One month of commits. Trials come in clusters: a 40-file
  commit contributes 40 correlated trials, so a window's top-5 has a standard
  error of a few points. Differences under about 2 points are noise, and a single
  window (like 241–300 above) can favour either model.
* **Fitted on one repository.** Both models are fitted on Relate and shipped as
  defaults for every repo. On a very different codebase, run
  `repocortex query backtest --fit` on your own store and compare its LOWO
  numbers, linear vs. boosted, against `backtest`.
* **Exploration hygiene.**
  * Previous round: two over-complete prototype linear models were frozen model on
    the test window (43.4% and 44.4% top-5).
  * This round: the ceiling classification (class shares, coverage, the v2
    ranker per class and per commit size) was computed on the test window before
    any modelling. The same picture holds in every fit window, and no model
    choice used the test numbers.
  * Features, learner and parameters were chosen on fit-window LOWO only. The
    frozen model was checked once on the older windows 301–600, then the test
    window was frozen model. Nothing was changed after that.
* **The hard cases.** Of the 69 test trials whose hidden file has no import link
  to the rest of the commit, the boosted ranker puts 14 in its top 5 (v2: 7).
* **Speed.** `backtest` replays five windows, one per thread: about 7 s on the
  demo store. `review` loads the history and graphs once per call: about 0.3 s.
