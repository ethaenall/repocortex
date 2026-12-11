# Two omitted edits, one durable correction

[Native capture](../web/src/agent-trace.json) · [Replay driver](../scripts/agent-trace.py) · [Decoder check](../scripts/trace/shortest_route.rs)

![Three observed outcomes on Relate PR 1400](img/agent-replay.png)

## Reproduce the trace

Run these commands from the RepoCortex checkout. Use a trusted, full clone of Relate. The last command compiles and executes upstream code in a temporary clone. It needs Rust 1.99.1, Git, Python 3, several GB of working space and the dependencies in the upstream lockfile.

```sh
cargo build --release --locked
git clone https://github.com/relatedb/relate.git ../relate-trace
python3 scripts/agent-trace.py ../relate-trace
```

The driver checks its results against the capture. It only updates that file with an explicit `--write`. The source clone and the bundled store stay untouched.

1. Check out [8febebd1](https://github.com/relatedb/relate/commit/8febebd1cb62163f5324c672beec8700446fa3fd), the parent of [PR #1400](https://github.com/relatedb/relate/commit/9edd933296467f554d6493b40bdba965b79fa4e9), and run `init --no-config --max-commits 1000`. No seed lessons are loaded.
2. Send a pre-edit event for `relate/relate/src/plan_node/mod.rs` to the real CLI. Ask MCP for `review_changes`. Take the first two **hidden partners**, independent of the learned ranking. Require both in the hook and check their commit evidence through `why_coupled` and Git ancestry. The decoder appeared in ten earlier joint changes and the key table in nine.
3. Apply the upstream Rust diff except the two selected omissions. Run the same decoder probe with both edits missing, only the keys restored, and both recommendations restored from Git. Require E0308, a runtime rejection of `shortest-route`, then a pass. Run the upstream `profile_names_the_shortest_route_rung_and_not_for_a_decline` test on the repaired tree.
4. Use MCP to write and correct a lesson in one slot. Require the correction to link to the prior ID. Re-index the edited checkout, start another MCP process and look up “shortest route PROFILE rung decoder plan_wire KERNEL_RUNGS”. Verify the new ID ranks first, the closed one is absent and the next CLI hook includes the correction.

This experiment deliberately selects a historical example. The policy checks the first two Git-only suggestions. The withheld edits and the decoder assertion came from examining the change. Git supplies the edits. No autonomous coding model ran. The upstream integration test is independent of the decoder probe. Neither was chosen by the model’s test planner.

## Use your own store

After installing with `cargo install --path . --locked`, run the following in a Git project. Omit `--no-config` to install the Claude Code hook and MCP configuration.

```sh
repocortex init --no-config
repocortex export-web --db .repocortex/cortex.rl --out review.json
```

Open **Review → repository menu → Open review.json**. Select a file and open **Agent inspector**. Record and correct a lesson. Choose **Use in a native agent → Save snapshot**. Put the download beside your export and run the following from the project root.

```sh
repocortex apply-notes review-with-lessons.json --db .repocortex/cortex.rl
repocortex index .
repocortex query review path/to/edited-file --json
```

The import compares sorted paths, imports, calls and indexed Git history to the destination graph. It writes reviewer notes in one transaction and regenerates embeddings. An identical import skips previously applied IDs. A conflict, stale correction or unknown path aborts the batch. Graph equality checks consistency. Authorship remains unverified. Inspect the notes before applying someone else's file. Snapshots include paths, commit metadata and private lesson text.

## Refresh behavior

- Both commands default to `.repocortex/cortex.rl` inside the project. Use a different bundle per repository. Close active MCP handles before refreshing. A busy bundle fails closed. Both default to 500 commits. Use `--max-commits` to change the window.
- `init` scans for Git evidence, including reverts and linked fix-ups. A repo with no matching events can legitimately start with zero lessons. `index` refreshes topology and keeps existing memory. It does not mine new lessons.
- The replacement bundle is built in a sibling directory. Only after migration, mining where requested, checkpoint and compaction does it replace the old file. Demo seeds are excluded. Episodes, original IDs, vectors, validity intervals, supersession, source and test evidence survive. Missing files stay outside the current topology. Their lessons can reattach if the same paths return. A rename does not automatically transfer a lesson.
- Symbol links use the file, name, kind and container, with the first source line breaking ties. Recorded checks attach when the observed commit is indexed. The [same Cypher](../web/src/observations.cypher) feeds native and browser test plans. The [rollback runner](TEST-LAB.md) and [test generator](WITNESS.md) can save their evidence into the project's store. Independent sample projects keep separate histories.
