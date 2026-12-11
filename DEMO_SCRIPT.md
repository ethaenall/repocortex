# RepoCortex: 100-second demo script

> **Setup before recording**
> - `cargo build --release` already done.
> - `web/` built and served (`cd web && npx vite preview`).
> - A terminal at 110×32 with a large font.
> - Two windows: the terminal on the left, the browser on the right.

| Time | Beat | Where |
|---|---|---|
| 0:00–0:12 | Hook | terminal |
| 0:12–0:30 | Blast radius and the hidden trap | terminal |
| 0:30–0:48 | Bi-temporal memory | terminal |
| 0:48–1:02 | Multi-agent concurrency | terminal |
| 1:02–1:12 | It reaches the agent, and it works | terminal |
| 1:12–1:35 | Browser | browser |
| 1:35–1:40 | Close | browser |

---

## 0:00–0:12 · Hook <sub>(terminal)</sub>

```bash
ls -lh data/relate-repo.rl
relate --database data/relate-repo.rl "MATCH (n) RETURN labels(n), count(*) ORDER BY count(*) DESC"
```

> 🎙️ "Coding agents edit files blind. RepoCortex gives them a brain: the whole relatedb/relate codebase, its git history and what agents have learned, in one 24-megabyte Relate file. That's the official relate CLI reading it: 46 thousand nodes, 159 thousand edges, no server."

## 0:12–0:30 · Blast radius and the hidden trap

```bash
./target/release/repocortex query blast-radius relate/relate/src/plan_node/mod.rs | tail -20
```

> 🎙️ "Before touching the code that produces query plans, an agent asks what breaks. RepoCortex walks IMPORTS and CALLS, unions them with git co-change, and finds the trap: plan_wire.rs and plan_keys.rs in another crate, with no import or call between them, changed together with it 13 and 12 times. Another agent already left a warning there, and it shows up before the edit, not after the bug."

## 0:30–0:48 · Bi-temporal memory

```bash
./target/release/repocortex query recall "is it safe to delete old WAL segments to save disk space?" | head -30
```

> 🎙️ "An agent wants to free disk space by deleting WAL files. An earlier agent believed that was fine and was later corrected. Recall runs Relate's native filtered vector search, `WHERE l.closedAt IS NULL` inside the index scan, so the agent only gets the correction: never hand-delete WAL, compact with clone."

```bash
./target/release/repocortex query history relate/relate/src/checkpoint.rs | head -25
```

> 🎙️ "The old belief isn't lost. It's closed bi-temporally and linked with SUPERSEDES, all in one transaction."

## 0:48–1:02 · Multi-agent concurrency

```bash
./target/release/repocortex bench-swarm --db /tmp/swarm-test.rl --agents 4 --writes-per-agent 10
```

> 🎙️ "Four agent threads hammer the same hot files. Relate returns typed write-write conflicts. We roll back and retry: zero lost writes, never more than one active belief per slot, and 20-microsecond reads."

## 1:02–1:12 · It reaches the agent, and it works

```bash
./target/release/repocortex query backtest | head -9
```

> 🎙️ "It's an MCP server with eight tools, and a Claude Code hook that drops these warnings into the agent's context before every edit. Does it help? On Relate's last 60 real commits, hide one changed file: a learned ranker puts it in the top five 52 percent of the time, 2.4 times the import graph, with weights frozen on older history. And the warnings are real: 106 lessons mined from Relate's own reverts and fix-ups, each pointing to its commits."

## 1:12–1:35 · Browser <sub>(switch to the browser tab, press **▶ Play the guided story**)</sub>

The story mode runs each beat as a live query and zooms the graph to it, so you can just narrate over it (<kbd>→</kbd> to skip ahead):

1. **Hotspots, then blast radius.** *"This is Relate compiled to WebAssembly, running these Cypher queries live in the tab."*
2. **The hidden trap.** *"Same trap, same warning, now in the browser."*
3. **Time travel replays the last month.** *"What did agents believe on any date? Watch corrections close the wrong beliefs."*
4. **Recall.** *"The question is embedded in the browser by a bit-exact port of the Rust embedder and sent to a filtered vector index in WASM. The old advice can't come back."*

## 1:35–1:40 · Close

> 🎙️ "One file, zero API keys, from Rust to MCP to the browser. RepoCortex, built on Relate."
