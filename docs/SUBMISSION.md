# RepoCortex

**An agent edits one file. Which other files need to change, and how can the next agent remember why?**

## The two files we held back

In Relate, query plans cross a boundary between the producer, a table of legal keys and a decoder. No import or call connects the producer directly to those two files. A developer who follows code references alone can miss both.

Choose **Open workspace** and then **Replay agent test**. We took [a real PROFILE change](https://github.com/relatedb/relate/commit/9edd933296467f554d6493b40bdba965b79fa4e9) and withheld two edits. The incomplete patch failed to compile. Adding the key table fixed compilation, then the decoder rejected the new value at runtime.

Before applying the patch we built a graph on its parent. The first two hidden partners for `plan_node/mod.rs` were the two files we withheld. We restored their original edits from Git. Our decoder check and Relate’s upstream integration test passed.

[Replay this experiment](AGENT.md) with the actual PreToolUse hook, MCP server and Cargo. It measures a deterministic two-file selection rule in one historical case. It does not evaluate an LLM writing code.

## What did the next agent learn?

We recorded a lesson over MCP, corrected it, rebuilt the index and started another MCP process. The new process retrieved the correction first.

Try **Agent inspector** in the browser. Inspect the hook JSON, switch to MCP and check a commit. Record a lesson and revise it. Relate writes the episode, closes the previous version and links the correction in one transaction. Search active lessons, then select the old version and see what the graph knew at that moment.

The browser uses Relate WebAssembly and the same Rust ranking and hook renderer as the native tools. The historical Cargo results are recorded. You can export your own graph, review it offline, then apply the browser corrections to the matching native store.

## What about the tests?

A coding agent can run every test in a project and still miss a change that breaks a user’s code. In 2019, a release of camelcase started changing identifiers like `account2Id` to `account2id`. Its test file still passed.

Choose **Test lab**. The browser runs all 95 original assertions. Relate finds a missing connection between examples. One test contains a number. Another contains a capital letter. None of the 41 direct single-string examples puts the two together in that order.

RepoCortex takes a `6` from line 50 and an `F` from line 11. The prior version returns `6F`. The release returns `6f`. You can download the generated Node test. Choose **Test the upstream fix** and the browser loads the real patch committed about 50 hours later. The capital F comes back.

Now choose **?F**. That output stayed different. This is why a maintainer reviews the proposed expectation. The [generator](WITNESS.md) finds behavior changes and the CLI verifies them in fresh clones. We chose this historical example retrospectively. The later patch plays no role in finding the input.

## What else can I verify?

In a controlled experiment we removed a piece of a real Flask change. A page that just said “Hello” started telling caches to vary the response by cookie. All 162 selected tests passed.

RepoCortex tests a pull request by taking it apart. It rolls back one changed source file at a time, runs your tests twice in fresh clones and connects each missing edit to the checks that detected it in Relate. Save those results and your coding agent can see the gaps on the next review.

Changing the producer of a query plan can leave a decoder in another crate out of sync. The compiler may have no reason to complain. In Relate’s own history, the producer and decoder changed together 13 times without a direct import or call between them.

RepoCortex uses those relationships to suggest what to inspect, show the commits behind each suggestion, surface corrections from prior work and choose tests. Developers can take a local snapshot of a real diff. An agent can request the review through MCP or receive context before editing through a Claude Code hook.

Select **Test Flask rollbacks**. Add the regression test we wrote for that Flask example. Now the tests catch all four controlled rollbacks. Relate supplies the detection paths for an exact minimum set calculation. Two tests were enough. We ran that pair independently to check. Remove either one and watch what gets through. The browser queries recorded results. [Reproduce the experiment or run it on your branch](TEST-LAB.md).

Choose **Run a live Ky test**. We deliberately omitted one file from a real Ky change. Watch the client report nearly 100% with only 12.5% delivered. Follow the failing test through 11 earlier commits. Restore one file in the fixture and rerun the client in the browser.

We also tried 95 controlled omissions across Flask and HTTPX. Thirty produced test failures, 44 still passed and 21 produced setup or execution errors. RepoCortex recovered the omitted file in five guesses for 24 of the 30 failing changes. [Reproduce the experiment](FAILURES.md).

From **Review**, try **Rewind 27 hours**. We rebuilt the parent graph of Relate PR #382 and asked which files belonged in the review. The model ranked `plan_keys.rs` 58th. The independent Git-only rule flagged it in a list of six. A follow-up touched the file 27 hours later. Both commits and the older evidence are linked. We chose this example retrospectively.

Try **Ranked → Local fit**. RepoCortex hides files in earlier commits and learns which clues recover them. It can adjust to each team's habits without sending their code anywhere.

In **Validation**, rerun the held-out experiment. After developing the algorithm on four projects we tested four fresh ones, rebuilding the graph before each of 120 changes. With five guesses the local model found **247 of 477** hidden paths. The original model found 233, Git alone 210 and imports alone 119. It improved on three projects and lost four hits on HTTPX. You can inspect all 39 gains and 25 losses, including the commit that reveals each answer. We measure file recovery. A hit doesn't establish that the change was necessary.

For your own branch, `repocortex pr` resolves the merge base, inspects edited declaration lines and follows incoming calls to files outside your diff. Open the result in the browser, add a reviewer lesson, correct it and export the history for the next review.

## What runs where?

- **Relate 1.6** powers the embedded graph, parameterized Cypher traversals, transactions, temporal corrections, filtered vector search and browser-side evidence queries. The repository includes a real [.rl store](../data/relate-repo.rl).
- **Rust** handles indexing, Git mining, the boosted trees and 24-feature local model, the MCP server, test planner, JUnit parsing via roxmltree, shortest import paths and minimum inspection sets. The same ranking source compiles to WebAssembly with wasm-bindgen.
- **TypeScript and Vite** power the interface. The map uses SVG, with Canvas in the graph explorer. Lucide supplies icons and Fontsource supplies Geist and Geist Mono. The live search runs [camelcase](https://github.com/sindresorhus/camelcase) under its MIT license. The command line uses Node and the TypeScript parser. The release study includes [decamelize](https://github.com/sindresorhus/decamelize). A separate browser test runs esbuild bundles of [Ky](https://github.com/sindresorhus/ky) and adapts its MIT-licensed download test. Python and pytest run the separate omission experiment. Playwright, Chromium and FFmpeg were used for verification and the edited walkthrough.
- **Data** comes from the open-source [relatedb/relate](https://github.com/relatedb/relate) project and derived historical graphs for serde-rs/json, pallets/flask, go-chi/chi, sindresorhus/ky, tokio-rs/axum, encode/httpx, sindresorhus/got and spf13/cobra. The [validation notes](VALIDATION.md) link the exact commits and [licenses](../web/public/licenses). The 106 Git-mined lessons and 16 illustrative seed lessons have separate provenance. The simulated notes are not statements from maintainers. Dependencies are listed in [Cargo.lock](../Cargo.lock), [the WebAssembly lockfile](../rank-wasm/Cargo.lock) and [the web lockfile](../web/package-lock.json).
- **AI assistance** was substantial. Claude Opus generated the original implementation. OpenAI Codex developed the agent replay, durable refresh, inspector, regression test generator, Test lab, the Flask regression test, the expanded review, replay, memory, PR analysis and historical validation workflows, shared Rust/WebAssembly implementation, visual design, verification, documentation and edited demo. The edited demo uses browser captures, captions, and synthetic narration generated locally with [Kokoro-82M](https://huggingface.co/hexgrad/Kokoro-82M) via [kokoro-onnx](https://github.com/thewh1teagle/kokoro-onnx), using the stock af_heart voice. Runtime inference uses local decision trees, conditional ranking and deterministic feature hashing. No external model, subscription or API key is required.

[Setup and verification](../README.md) · [Demo video](RepoCortex-demo.mp4) · [Detailed data flow](WORKSPACE.md)
