# Can a smaller prompt find more missing files?

We gave a local Qwen 3.5 9B model one guess per change. With every eligible path listed, it got **26 of 120** right. With RepoCortex’s shortlist, it got **43 of 120** right using **91.9% fewer prompt tokens**. A five-file Git shortlist also scored 43. The three inputs used the same model, changed paths and output budget.

[Model responses and request hashes](evidence/picks.jsonl) · [Experiment code](../web/scripts/bench-picks.mjs) · [Prompt builder](../web/src/pickPrompt.ts) · [Parent graphs](VALIDATION.md)

![Recorded choices and per-project outcomes](img/picks.png)

Open **Validation → Compare Qwen** or use `/#validation&picks`. Pick a mark to see the hidden file and both answers. Expand either answer to read the exact system and user text. The page starts on the first gain in project order. Choose **Lost** to inspect every regression. **Inspect ranks** opens the underlying parent graph evaluation.

## One hidden path per commit

Each row contains 30 commits. Each score is an exact first-choice match. Parentheses show total input tokens for that project.

| Project | Full alphabetical list | Git top five | RepoCortex top five |
|---|---:|---:|---:|
| axum | 3 (131,693) | 8 (4,223) | 7 (4,304) |
| HTTPX | 4 (16,338) | 7 (3,782) | 9 (3,860) |
| Got | 6 (25,617) | 10 (3,332) | 8 (3,476) |
| Cobra | 13 (9,546) | 18 (3,097) | 19 (3,133) |
| **Total** | **26 (183,194)** | **43 (14,434)** | **43 (14,773)** |

The RepoCortex prompt gained 21 correct choices and lost four versus the full list. Both got 22 right and both missed 73. The percentage reduction uses summed tokens. Axum accounts for 72% of the original input. Per-project reductions range from 67.2% to 96.7%. Simply accepting the first RepoCortex suggestion without Qwen scored 36. The target was somewhere on its shortlist in 71 cases.

## Equal shortlist budget across every held-out path

With both methods limited to five candidates, Qwen selected the right file **147 times with RepoCortex versus 119 with Git**. That is a 23.5% relative increase in correct choices, or 30.8% versus 24.9% accuracy. RepoCortex used 2.0% more input tokens. We added this comparison after seeing the tie in the smaller sample.

| Project | Paths | Git + Qwen | RepoCortex + Qwen | Gained | Lost |
|---|---:|---:|---:|---:|---:|
| axum | 125 | 23 | 32 | 16 | 7 |
| HTTPX | 139 | 25 | 32 | 11 | 4 |
| Got | 128 | 27 | 37 | 18 | 8 |
| Cobra | 85 | 44 | 46 | 10 | 8 |
| **Total** | **477** | **119** | **147** | **55** | **27** |

We reused the 120 sampled pairs, then measured both shortlists on all 357 remaining targets. Combined totals were 65,487 input tokens for Git and 66,770 for RepoCortex. The model returned a valid ID on every call. A full alphabetical prompt was only tested on the sample and the separate failure cases.

Across both studies we made 1,164 local calls. The 477 file trials use the same 120 commits. Larger changes contribute more observations, so these results answer a different question from the one-vote-per-commit sample.

## When an omission broke tests

We reran file selection for every [controlled omission](FAILURES.md) that produced a clean pytest failure. The model saw failing test paths in all three prompts. Out of 95 omissions, 44 passed the selected tests, 21 produced errors and 30 produced failures. This is a retrospective slice from two previously inspected projects. HTTPX overlaps the study above.

| Correct on first choice | Full list | Git top five | RepoCortex top five |
|---|---:|---:|---:|
| Flask · 13 | 5 | 3 | 6 |
| HTTPX · 17 | 4 | 8 | 10 |
| **Total · 30** | **9** | **11** | **16** |
| Input tokens | 20,796 | 4,053 | 4,130 |

The RepoCortex shortlist included the answer in 24 of 30. Taking its first suggestion directly also got 16 right. Against the full list, Qwen gained ten correct choices and lost three.

## What the ranker can do alone

Each cell counts hits within the stated number of guesses across 477 held-out files. We ran the local Rust ranker in WebAssembly against each parent and checked the exported rank. The [native evaluator](../src/history.rs) supplied baseline ranks. There are 41 targets that RepoCortex included in five guesses and both Git and import baselines missed at five.

| Method | 1 | 2 | 3 | 4 | 5 |
|---|---:|---:|---:|---:|---:|
| Direct imports | 30 | 56 | 86 | 110 | 119 |
| Git co-change | 108 | 148 | 170 | 187 | 210 |
| Frozen model | 110 | 166 | 200 | 220 | 233 |
| Local fit | **143** | **192** | **218** | **238** | **247** |

## Protocol and limits

1. Use the [pinned historical cases](VALIDATION.md), with up to 250 earlier commits. The 120-case sample takes the lexicographically smallest SHA-256 of the commit SHA, newline and changed path per commit. The target and commit ID only enter selection and scoring. The ranking inputs exclude the hidden path from the visible changes. Four sample targets were brand new and count as misses.
2. The full list contains all other eligible indexed paths at the parent, sorted alphabetically, excluding visible edits. RepoCortex supplies the Rust local model’s first five. The Git control sums joint commits divided by the larger individual change count for each visible path. Commits touching over 40 paths only count toward individual totals. Ties use path order, including zero-score fillers to keep the same budget. The native Git-only ranking above stops at positive scores.
3. The [prompt](../web/src/pickPrompt.ts) identifies how candidates were ordered and asks for one integer ID. Separate calls share no conversation. We alternated full and RepoCortex order, then added Git as a follow-up after seeing the initial results. For the remaining 357 paths we alternated Git and RepoCortex. The browser rebuilds the selected shortlist on demand and shows recorded choices.
4. The local Ollama 0.40.22 model was Qwen 3.5 9B Q4_K_M, digest `430891c5b6214515ce888945f302fa0737f7b4893d2b8e81c9a20e9baacac78f`. Temperature 0, seed 42, thinking off, 8,192-token context and 16-token output cap. Tokens are Ollama's reported prompt counts. They exclude output, graph construction and inference outside this single choice. The comparison does not measure billing or end-to-end latency.
5. The model only chose a path. It never inspected source contents, wrote a patch or ran tests. Public repositories may occur in pretraining. The held-out label refers to ranker development. The benchmark measures a specific prompt and model. Changes in one repository and files from one commit share evidence. No claims about independent observations, general coding ability or bugs prevented follow from these numbers.

## Reproduce

From the repository root with Node 22.18 or later, verify the saved results without a network connection or model installation.

```sh
node web/scripts/bench-budget.mjs
node --experimental-strip-types web/scripts/bench-picks.mjs verify
```

Verification regenerates the candidates and request bodies, checks each request hash, and scores the recorded IDs. The digest identifies the model separately from each request hash. The hashes can detect changed inputs. They do not authenticate model outputs. To see the actual request bodies, use `prompts` in place of `verify`.

To collect a fresh run with an installed local Ollama model, set `RC_MODEL` to its full tag. The original tag was local to the recording machine. A different digest, runtime or hardware may change results. The runner writes one completed task per line and can resume the same output file.

```sh
RC_MODEL='qwen3.5:9b' node --experimental-strip-types web/scripts/bench-picks.mjs run my-run.jsonl
node --experimental-strip-types web/scripts/bench-picks.mjs verify my-run.jsonl
```
