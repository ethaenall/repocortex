# A regression test from two existing examples

**Who benefits?** A maintainer reviewing a change to a string utility can see a concrete input that changes output even when the existing assertions pass. The maintainer can keep the generated test, change the expectation for an intentional change, or discard it. A test that freezes old behavior needs review.

## An actual release

The [change](https://github.com/sindresorhus/camelcase/commit/bba938e76f8208ebbf851b0a519f6466d40ecd14) shipped in [camelcase 5.3.0](https://github.com/sindresorhus/camelcase/releases/tag/v5.3.0). The browser runs that code and all three original [test bodies](https://github.com/sindresorhus/camelcase/blob/75014061a127d6e2c35503059605c4f655fe66db/test.js). A small [adapter](../web/src/camel.ts) implements the two AVA assertions used here. It checks 94 equalities and one expected exception. No cases are omitted from that replay.

1. Keep only the 41 direct, single-string calls for generating new examples. These include repetitions. Calls with options or array arguments are outside the generator's scope.
2. Group characters by Unicode decimal digit, lowercase, uppercase, other letter, whitespace, separator or other symbol. Six groups occur in the example. Each original call can supply characters to the graph. Each observed transition between different groups creates a NEXT edge.
3. The [shared Cypher query and generator](../web/src/witness.ts) find pairs that have no NEXT edge and follow SUPPLIES edges back to the examples. Fifteen missing transitions produce 194 new inputs. The search keeps the first 12 distinct characters per class and skips inputs already present.
4. Run each candidate on both versions. Exclude exceptions, unsupported returns and examples whose empty or one-character controls disagree. For the remaining differences, removing either character eliminates the difference. The CLI selects one example per changed transition, up to eight transitions in deterministic query order. Multiple inputs can expose the same behavior.
5. Only after the tests are fixed do we compare against the [later upstream fix](https://github.com/sindresorhus/camelcase/commit/81cc16a0c72aba836976ab226167a140c27d7897). We selected the project retrospectively, with knowledge of its history. Neither the later tests nor the later implementation supply examples.

| Input | Previous | Release | Later fix |
|---|---|---|---|
| `6F` from lines 50 and 11 | `6F` | `6f` | `6F` |
| `?F` from lines 42 and 11 | `?F` | `?f` | `?f` |

There were **77 changed outputs in two groups**. Only the first example returned to the prior behavior in the later patch, about 50 hours after release. That distinction matters. A changed result might be intentional. The replay demonstrates a historical regression, not discovery of an unknown issue or a claim that RepoCortex prevented this release.

## Reproduce it locally

Use Node 22.23, npm, Git and a trusted clone of [camelcase](https://github.com/sindresorhus/camelcase). The generator executes code from the revisions you supply. Use a disposable environment. Fresh clones isolate working files, but child processes inherit your account permissions and environment. Nothing is installed in those clones.

From the RepoCortex root, choose a new output directory.

```sh
cd web
npm ci
node scripts/build-camel.mjs /path/to/camelcase --check
npm run witness -- --repo /path/to/camelcase \
  --base 1f43e8afa9a92f94ddf61bf69a28b29c1ed44aa7 \
  --head bba938e76f8208ebbf851b0a519f6466d40ecd14 \
  --module index.js --tests test.js --callee camelCase \
  --out /tmp/camel-report \
  --check 81cc16a0c72aba836976ab226167a140c27d7897
```

Omit `--check` to reproduce generation without any follow-up. The builder checks the three MIT-licensed fixtures against Git, including equality of the changed code and tests with the release tag. [Upstream license](../web/public/licenses/camelcase.txt).

The CLI runs the search twice per revision in fresh clones, compares the readings and writes a standalone Node test for each selected change. It executes each generated test twice on the base and twice on the head before accepting it. The base must pass. The head must fail with an assertion. Optional follow-up runs are checked separately. A startup failure cannot serve as a passing reproduction. Inspect [the recorded report](evidence/camelcase-witness.json). The browser runs the functions directly and downloads the same assertion as a Node test, without spawning Node or loading user code.

## Use your own branch

```sh
npm run witness -- --repo /path/to/project --base origin/main \
  --module src/format.js --tests test/format.test.js \
  --callee format --export format --out /tmp/format-report
```

- The CLI uses the merge base and committed HEAD unless `--head` is specified. File paths are repository-relative. Use a pure synchronous export in an ordinary dependency-free JavaScript module. Relative modules inside the clone work. Use `--export` for a named export. The default is `default`.
- `--callee` is the identifier used in the test file. The TypeScript parser extracts direct single-argument string literals up to 512 characters, including no-substitution templates. It does not resolve aliases, determine whether every call ran or infer user intent. Choose a file containing 1–5,000 such calls and at least two character classes. The general CLI does not run the project's original test suite. Run that suite separately.
- Supported observations are strings up to 2,048 code units, booleans, null and finite numbers other than negative zero. The tool excludes unsupported results. Each worker and generated test has a 15-second limit. Two matching runs do not prove determinism.
- The output includes literal examples, source file names and observed values. Review it before sharing. To adopt a test, copy its `.test.mjs` file to the target repository root and run `node --test <filename>` there. Only adopt an expectation you intend to maintain.
- For a CI review gate on **trusted** changes, `--strict` returns nonzero on differences, excluded probes, an empty search or execution failure. A clean run only covers the generated class pairs. Keep the regular suite.

## Keep the evidence for agents

After installing the Rust CLI, use an existing project index containing the head commit, module and test file. You can also create a **new** index from the corresponding checkout. From your project root:

```sh
repocortex index . --db /tmp/review.rl
repocortex remember-tests --db /tmp/review.rl /tmp/format-report/report.json
repocortex query review --db /tmp/review.rl src/format.js
```

The [importer](../src/witness.rs) records a lesson with APPLIES_TO, OBSERVED_AT and DERIVED_FROM edges. The latter includes both source lines. The next review or MCP request on that store can retrieve the example. Import only reports you trust. This step checks structure and index references, and never executes the report or authenticates its claims. Re-importing the same input, module, export and head supersedes the prior observation. An unknown file or commit rolls the transaction back.

## Check the wider sample

[17 consecutive release comparisons](../web/fixtures/witness-history.json) cover camelcase 5.2.0 through 10.0.0 and decamelize 4.0.0 through 7.0.0. Across 7,606 generated inputs, 51 were excluded. Only the featured comparison yielded qualifying differences. A quiet result can miss longer inputs, changes within a character class, options or changes already visible on single characters. This is a retrospective scope check, not an accuracy estimate.

To repeat from the web directory with both trusted repositories and their tags:

```sh
node scripts/witness-history.mjs /path/to/camelcase /path/to/decamelize > /tmp/history.json
diff fixtures/witness-history.json /tmp/history.json
npm run test:witness
```
