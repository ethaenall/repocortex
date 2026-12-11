# Would the tests catch an incomplete change?

[Run the browser demo](../README.md#try-it-in-a-minute) · [Rust runner](../src/challenge.rs) · [Shared Cypher](../web/src/challenge.cypher) · [Browser replay](../web/src/challenge.ts)

## One controlled experiment on Flask

[Flask c17f3793](https://github.com/pallets/flask/commit/c17f379390731543eea33a570a47bd4ef76a54fa) moved session access tracking into the request context. The template processor also had to stop reading the session eagerly. We deliberately restored each of the four edited Python source files to its parent version while keeping the tests and all other changes fixed. We chose this case after studying the [95 single-file omissions](FAILURES.md).

The original selection combines `tests/test_basic.py` and `tests/test_templating.py`. We wrote [one extra test](../examples/flask/test_plain_template.py) that renders a constant string and checks the response. Without the template change, it still returns “Hello” but adds `Vary: Cookie`. A cache is now told to distinguish a response by cookie even though the template never asks for session data.

| File restored to parent | Failures in [162 checks](../web/public/challenge/flask-original.json) | With [one more test](../web/public/challenge/flask-probe.json) | [Two tests run separately](../web/public/challenge/flask-pair.json) |
|---|---:|---:|---:|
| None | 0 | 0 | 0 |
| app.py | 2 | 3 | 2 |
| ctx.py | 80 | 81 | 2 |
| sessions.py | 1 | 1 | 1 |
| templating.py | **0** | **1** | **1** |

Every cell represents two matching runs in separate clones. There were 30 invocations. The original Flask commit contained all four changes. This is a test of selected checks under controlled omissions. It says nothing about the full Flask suite or production incidents.

**Why two?** Of the 163 checks, only `test_session_accessed` detects the missing sessions edit. Only `test_plain_template` detects the missing template edit. Together they cover every measured rollback. We then ran those two checks alone on all five versions, twice. The replay validates the independent run against the set computed from the graph. Other changes may require different tests.

## Run it on a trusted project

Install with `cargo install --path . --locked` from the RepoCortex root. Start in your project's Git root with a committed branch and a test environment outside the checkout. Example for a Python project using the current directory as its import root, with pytest on PATH:

```sh
repocortex challenge --base origin/main --out lab.json -- \
  python -m pytest --junitxml={junit}
```

Open **Test lab → Try your repo → Open lab.json**. The browser projects your report into its own in-memory Relate database. It reads local files only. Use **Use minimum set** to filter detections. These are projections of your recorded outcomes. Check the subset independently with your test runner before relying on it. A missing detection can also mean the two versions are equivalent for the inputs used.

- The CLI compares `--head` (default HEAD) to the merge base with `--base`. Uncommitted work is outside this experiment. It selects supported source extensions, excluding common test paths. Use repeated `--file path` options to choose 1–12 changed files, especially for unusual test layouts. Additions and deletions are rolled back independently. Renames appear as two paths.
- Use only trusted code in a disposable environment. This command executes your program with your account's permissions and inherited environment. Fresh shared Git clones isolate working files, not processes, networks, global caches or external services. Ensure the program imports the temporary checkout and has its dependencies available. The browser and MCP server never launch the command.
- Write fresh JUnit XML to the path substituted for `{junit}` or supplied as `REPOCORTEX_JUNIT`. Use exit 0 for passing and 1 for failing assertions. Use stable, repository-relative testcase identities. Reports can include names, parameter values and paths. Inspect them before sharing. Runner output and assertion text are excluded.
- A full change must pass twice with the same identities and skipped tests. Each rollback needs two matching sets of failures. Errors, missing tests, new skips, malformed XML, mismatched statuses and timeouts remain inconclusive. A run can stop early on invalid evidence. Two repeats cannot rule out flakiness. The default per-command timeout is 120 seconds. Use `--timeout` to adjust. JUnit input is capped at 8 MiB and 10,000 passing checks. The browser accepts up to 8 MiB of JSON.
- `--strict` returns a nonzero status for any surviving or inconclusive rollback after writing the report. Choose a fresh output path. Existing reports are never overwritten.

## What Relate contributes

The CLI and the browser run the [same parameterized query](../web/src/challenge.cypher) over `(:Check)-[:DETECTS]->(:Omission)-[:REVERTS]->(:File)`. Changing the active test IDs recomputes the affected paths. Each check gets a bit mask of rollbacks it detected. An exact dynamic program keeps the shortest set for each reachable mask, at most 4,096 states. Identical masks need one representative. Uncaught and inconclusive files stay visible and never count toward the cover.

To pass the evidence to future reviews, index the current branch in a **new** store and opt into memory:

```sh
repocortex index . --db review.rl
repocortex challenge --base origin/main --out results.json \
  --remember review.rl --suite unit -- python -m pytest --junitxml={junit}
repocortex query review --db review.rl path/to/changed.py
```

The store must contain that head commit and its MODIFIED edges to all files being remembered. A transaction writes file-scoped lessons with the base and head SHAs, an OBSERVED_AT link to the commit and either a detecting test name or the number of checks that missed the rollback. Repeating the same file, suite and head supersedes the prior observation and preserves its history. Inconclusive runs leave prior evidence alone. Use the same store for MCP reviews.

## Reproduce the three Flask reports

Use a disposable environment with Git, Python 3.12 and a clone of Flask containing the pinned commit. Run from the RepoCortex root. The [adapter](../examples/flask/check.py) sets the checkout's import path and adds our test only inside the temporary copies.

```sh
cargo build --release --locked
python3.12 -m venv /tmp/rc-lab
/tmp/rc-lab/bin/python -m pip install -r scripts/omission-requirements.txt
flask=/path/to/flask
run_lab() {
  target/release/repocortex challenge "$flask" \
    --base 27be9338405382445a7cb01151e084559b98d602 \
    --head c17f379390731543eea33a570a47bd4ef76a54fa -- \
    /tmp/rc-lab/bin/python "$PWD/examples/flask/check.py" "$@"
}
run_lab > original.json
run_lab --probe > probe.json
run_lab --pair > pair.json
```

Compare the three JSON objects with the linked reports above. The replay, test toggles and local report import are covered by [Playwright](../web/tests/challenge.spec.ts).
