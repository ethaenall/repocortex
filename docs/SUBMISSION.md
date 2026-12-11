# RepoCortex

**A pre-commit review for coding agents that finds the files a diff left behind.**

## Why build it?

Changing the producer of a query plan can leave a decoder in another crate out of sync. The compiler may have no reason to complain. In Relate’s own history, the producer and decoder changed together 13 times without a direct import or call between them.

RepoCortex uses those relationships to suggest what to inspect, show the commits behind each suggestion, surface corrections from prior work and choose tests. Developers can take a local snapshot of a real diff. An agent can request the review through MCP or receive context before editing through a Claude Code hook.

## What makes this testable?

Commit replay hides a file from a real commit and asks where the model ranks it. Anyone can inspect hits and misses. Across 532 trials from 60 eligible Relate commits, the frozen model put the missing file in its first five suggestions 276 times, versus 115 for imports alone. Git signals stop before the commit. Code links and paths come from the present-day index, which gives the experiment some hindsight. These are file-recovery results on one project.

## What runs where?

- **Relate 1.6** powers the embedded graph, parameterized Cypher traversals, transactions, temporal corrections, filtered vector search and browser-side evidence queries. The repository includes a real [.rl store](../data/relate-repo.rl).
- **Rust** handles indexing, Git mining, the 18-feature boosted model, the MCP server and the test planner. The same ranking source compiles to WebAssembly with wasm-bindgen.
- **TypeScript and Vite** power the interface. The map uses SVG, with Canvas in the graph explorer. Lucide supplies icons and Fontsource supplies Geist and Geist Mono. Playwright, Chromium and FFmpeg were used for verification and the edited walkthrough.
- **Data** comes from the open-source [relatedb/relate](https://github.com/relatedb/relate) project. The 106 Git-mined lessons and 16 illustrative seed lessons have separate provenance. The simulated notes are not statements from maintainers. Dependencies are listed in [Cargo.lock](../Cargo.lock), [the WebAssembly lockfile](../rank-wasm/Cargo.lock) and [the web lockfile](../web/package-lock.json).
- **AI assistance** was substantial. Claude Opus generated the original implementation. OpenAI Codex developed the expanded review and replay workflows, shared Rust/WebAssembly implementation, visual design, verification, documentation and edited demo. Runtime inference uses local decision trees and deterministic feature hashing. No external model, subscription or API key is required.

[Setup and verification](../README.md) · [Demo video](RepoCortex-demo.mp4) · [Detailed data flow](WORKSPACE.md)
