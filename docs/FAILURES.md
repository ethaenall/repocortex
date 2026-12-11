# Can a test failure help you find the missing change?

## Try a single omission

Open **Run a failing test** on the impact map. Ky rounds to 100% after just 1,024 of 8,192 bytes. The compressed size in the header and the decoded size of the stream measure different things.

![Ky’s download callbacks before restoring the omitted file](img/ky-test.png)

This is a controlled reconstruction of [Ky d89c8c8d](https://github.com/sindresorhus/ky/commit/d89c8c8d700544deda79c2c7cc13f17171cfb398). We deliberately restored one file to its parent version. Both builds run Ky's public API with a simulated fetch. The checks adapt [Ky's upstream test](https://github.com/sindresorhus/ky/blob/d89c8c8d700544deda79c2c7cc13f17171cfb398/test/stream.ts#L1325) and add an uncompressed multi-chunk control. Scrub through callback events and change the input size. Restoring the file swaps the compiled implementations and reruns both tests entirely in the browser.

The model sees the other nine indexed changed files. Imports put `source/utils/body.ts` 19th, local fit puts it third. Of those five candidates, it shares the most prior commits with the failing test. Select its row to inspect all 11. Ky belongs to the development cohort. This example was selected after the fact.

## Try your own CI results

Give RepoCortex test **file paths** or JUnit XML. Only project tests are run by your own runner. RepoCortex reads the results. Use the merge base of the proposed branch to keep its changes out of the training history.

```sh
repocortex pr . --base origin/main --junit before.xml
repocortex pr . --base origin/main --junit before.xml --rerun after.xml --json
repocortex query --db .repocortex/cortex.rl review --failed-test tests/test_parser.py src/parser.py
```

For pytest, generate each report with `python -m pytest -o junit_family=xunit1 --junitxml=before.xml` and repeat after your change with a new output file. In the browser, load a snapshot of the corresponding repository and choose **Tests → Load JUnit XML**. Compare a rerun before clearing the report or switching repositories. Reports stay in this tab. The review export includes aggregate counts, matched paths and evidence. Raw XML, stdout and stack traces are excluded from exported reviews and snapshots.

For MCP, pass `{"files":["src/parser.py"],"failed_tests":["tests/test_parser.py"]}` to `review_changes`. An agent supplies paths, never a filesystem location to open on the server.

### How to read the report

- `junit` counts passed, failed, skipped and unmatched failures. A testcase's file attribute takes priority over its suite's. An absolute CI path must have exactly one indexed suffix. Labels alone cannot establish a file match. We reject duplicate identities instead of conflating two results. A rerun matches suite, file, class and case name. A skipped or absent failure stays unverified. The parser accepts up to 8 MiB and 200,000 nodes per report.
- `diagnosis.top` reorders the local top five by the number of distinct previous non-sweep commits shared with any failing test. One commit counts once across tests. Equal counts retain model order. In the browser a Cypher query independently verifies the commit IDs. Inspect `local.top` for the original ordering.
- `import_paths` records shortest directed paths up to four edges from a failed test to a candidate. Calls in the portable graph lack direction, so these routes use only directed imports. Cycles are visited once.
- `inspect` is the smallest subset covering every reachable failed file through either earlier commits or directed imports. The Rust engine checks at most 32 subsets and breaks equal-size ties by the lowest bitmask in diagnostic order. These are investigation leads. `unexplained` lists matched tests without any such connection. A failure can also be caused by code already in the diff.
- The tool does not verify that reports correspond to the branch. Compare the same suite on the same branch and retain the build identifiers in your CI system.

[Shared Rust implementation](../src/review/failure.rs) · [Browser query and export](../web/src/failures.ts) · [Branch review](../src/history.rs)

## 95 controlled omissions on two Python projects

We asked a narrower question than [file recovery](VALIDATION.md). When a test actually fails after removing one part of a change, does the missing file show up near the top?

| Project | Clean changes | Omissions | Still pass | Errors | Test failures | Top five | First by local fit | First with failing tests |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| [Flask](evidence/flask-omissions.json) | 17 | 41 | 19 | 9 | 13 | 10 | 6 | 8 |
| [HTTPX](evidence/httpx-omissions.json) | 20 | 54 | 25 | 12 | 17 | 14 | 10 | 9 |
| Total | 37 | 95 | 44 | 21 | 30 | 24 | 16 | 17 |

**24 of the 30 omissions with cleanly executed failing suites appeared in the first five suggestions.** First-place recovery improved on Flask and regressed on HTTPX. That is why failure evidence is an additional view. It never changes the default ranking or the independent validation scores.

1. Start with the existing 30 pinned changes per repository. Keep changes with an existing changed Python test under `tests/` matching `/test_*.py` and an existing changed source file under `src/flask/` or `httpx/`. Use all qualifying changes.
2. Check out each complete change into a disposable directory. Run just those changed test files, then repeat in a fresh tree with one changed source file at its parent contents. Tests run serially within each project. All 37 complete baselines passed. This is a selected subset of each project's suite.
3. Count an omission as a test failure only when pytest exits 1 with at least one JUnit failure and no JUnit errors. Import failures, collection failures and setup or teardown errors are separate, including mixed runs with errors and failures. A pass only means these tests did not detect the omission.
4. Predict from the parent graph and other indexed changes. The failure-aware comparison adds only file paths of tests that failed. The 30 failing omissions yielded 150 failing cases that passed in the corresponding complete runs. The unit of analysis is an omitted file, not a testcase. Several omissions come from the same change.
5. This is retrospective on two previously inspected projects. Results do not measure escaped production defects, developer adoption, or statistical significance. Ky is excluded from these totals.

### Reproduce

Re-score the sanitized outcomes without executing third-party tests. Node 22 suffices.

```sh
cd web
node scripts/omissions.mjs
```

To rerun the actual tests, use a disposable environment with Python 3.12, Git, local loopback ports available and full clones of [Flask](https://github.com/pallets/flask) and [HTTPX](https://github.com/encode/httpx). This step executes upstream Python code. Run from the repository root. Output directories must be new. Do not publish raw reports, which may contain local machine names and paths.

```sh
python3.12 -m venv /tmp/rc-eval
/tmp/rc-eval/bin/python -m pip install -r scripts/omission-requirements.txt
/tmp/rc-eval/bin/python scripts/omissions.py flask /path/to/flask /tmp/runs/flask
/tmp/rc-eval/bin/python scripts/omissions.py httpx /path/to/httpx /tmp/runs/httpx
(cd web && node scripts/omissions.mjs /tmp/runs)
```

The runner uses Flask's own revision metadata to supply its version in each temporary checkout. The scoring script checks assignment, parent-based ranking and, when raw XML is supplied, rerun comparisons. It does not run during ordinary review.

To check the two [MIT-licensed](../web/public/licenses/ky.txt) Ky fixtures, run `cd web && npm ci && node scripts/build-ky.mjs /path/to/ky --check` with a clone of Ky containing the pinned commit and its parent. The build reads TypeScript directly from Git and bundles it using esbuild. Omit `--check` to regenerate the checked-in fixtures.
