# RepoCortex: 100-second demo script

Setup before recording: `cargo build --release` already done, `web/` built and served (`cd web && npx vite preview`), and a terminal at 110×32 with a large font. Two windows: the terminal on the left, the browser on the right.

---

**0:00–0:12 · Hook** (terminal)

```bash
ls -lh data/relate-repo.rl
relate --database data/relate-repo.rl "MATCH (n) RETURN labels(n), count(*) ORDER BY count(*) DESC"
```

> "Coding agents edit files blind. RepoCortex gives them a brain: the whole relatedb/relate codebase, its git history and what agents have learned, in one 22-megabyte Relate file. That's the official relate CLI reading it: 44 thousand nodes, 132 thousand edges, no server."

**0:12–0:30 · Blast radius**

```bash
./target/release/repocortex demo | head -14
```

> "Before touching the executor's scope module, an agent asks what breaks. RepoCortex walks IMPORTS and CALLS, unions them with git co-change, and flags hidden traps: files that always change together but have no static link. Two hundred impacted files in about 50 milliseconds."

**0:30–0:48 · Bi-temporal memory**

```bash
./target/release/repocortex query recall "is it safe to delete WAL files to save space?" --file relate/relate-storage/src/wal.rs | head -30
```

> "An agent wants to free disk space by deleting WAL files. An earlier agent believed that was fine and was later corrected. Recall runs Relate's native filtered vector search, `WHERE l.closedAt IS NULL` inside the index scan, so the agent only gets the correction: never hand-delete WAL, compact with clone."

```bash
./target/release/repocortex query history relate/relate/src/checkpoint.rs | head -25
```

> "The old belief isn't lost. It's closed bi-temporally and linked with SUPERSEDES, all in one transaction."

**0:48–1:02 · Multi-agent concurrency**

```bash
./target/release/repocortex bench-swarm --db /tmp/swarm-test.rl --agents 4 --writes-per-agent 10
```

> "Four agent threads hammer the same hot files. Relate returns typed write-write conflicts. We roll back and retry: zero lost writes, never more than one active belief per slot, and 20-microsecond reads."

**1:02–1:12 · MCP** (show `.mcp.json`, then Claude Code calling `blast_radius`)

> "It's an MCP server: blast_radius, recall_lessons, record_lesson and four more. Relate's own read-only MCP server shares the same file."

**1:12–1:35 · Browser** (switch to the browser tab)

1. Click **💥 Blast Radius**. The graph lights up. *"This is Relate compiled to WebAssembly, running these Cypher queries live in the tab."*
2. Click **🪤 Hidden Co-Change Traps**. *"error.rs, classification.rs and the CLI's errors.rs: change one, change all three, with no import between them."*
3. Drag the **time-travel** slider from Nov 8 to now. *"What did agents believe on November 8? Watch the corrections replace the wrong beliefs."*
4. Type `is it safe to delete WAL files?` → **Recall**. *"The same embedder runs in the browser and drives a vector index search in WASM."*

**1:35–1:40 · Close**

> "One file, zero API keys, from Rust to MCP to the browser. RepoCortex, built on Relate."
