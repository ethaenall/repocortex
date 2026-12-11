# RepoCortex benchmarks

Latency of every RepoCortex surface against the committed store
`data/relate-repo.rl` (the Relate monorepo, 22.3 MB single-file `.rl` bundle,
embedded Relate 1.6). Harness: [`examples/bench.rs`](../examples/bench.rs),
no extra dependencies.

## Repeated agent reviews

The [stdio benchmark](../scripts/bench-reviews.py) starts the release binary and submits 13 JSON-RPC reviews, alternating among three files in Relate. The first timing includes startup, opening the store and fitting the model. Each remaining timing includes serialization, the stdio round trip and parsing. We measure each request independently.

| Build, in run order | First request | Median of next 12 | Maximum of next 12 |
|---|---:|---:|---:|
| 48b3200 | 580.6 ms | 205.7 ms | 239.5 ms |
| Cached | 534.4 ms | 4.5 ms | 5.5 ms |
| Cached | 536.4 ms | 3.4 ms | 4.2 ms |
| 48b3200 | 465.8 ms | 194.2 ms | 222.8 ms |

Local measurements on one Apple Silicon Mac. Startup remains around half a second. A path-backed MCP server now retains the projection, Git statistics and fitted weights for the lifetime of a read-only database handle. Both rankings share a candidate pass. Every call still computes a new review and reads active lessons. Writer acquisition invalidates the cache. Writer-held reads and shared embedded handles skip reuse. These timings do not apply to a fresh process per request.

Run `cargo build --release --locked` and `python3 scripts/bench-reviews.py`. To compare with an earlier release, provide its executable as the script's first argument. Older benchmark sections below describe their original builds.

## Reproduce

```sh
cargo build --release            # end-to-end rows spawn target/release/repocortex
cargo run --release --example bench -- [--db data/relate-repo.rl] [--iters 200] [--json]
```

## Method

- **In-process** rows share one `open_read_only` handle and connection (warm
  caches), run `clamp(iters/10, 3, 20)` warm-up calls (3 for the heavier queries),
  then up to `--iters` timed calls (a row stops early after 15 s, keeping ≥ 5
  samples). Percentiles are nearest-rank over the sorted samples.
- **blast_radius parts** time each Cypher sub-query of `blast_radius` alone.
- **MCP** sends a JSON-RPC `tools/call blast_radius` through `McpServer::handle`
  (dispatch + result serialization, no stdio).
- **COLD** = 10 × (fresh `open_read_only` + connect + one `File.path` point read).
  The OS page cache is warm; this is the cost of a new *process-level* handle.
- **Write** copies the store to `/tmp/bench/` and records 20 lessons on the
  same `(file, slot)`; every timed write closes the previous lesson and links
  `SUPERSEDES` in one transaction (the harness asserts 20/20 supersessions).
  The source store is never opened for writing.
- **End-to-end** spawns the release binary: `repocortex hook` with a PreToolUse
  `Edit .../relate-storage/src/wal.rs` event on stdin (15 runs, checks that
  `additionalContext` comes back) and `repocortex query --json blast-radius` (10 runs).

## Results

`--iters 100`, git `8b444b3`, Intel Xeon @ 2.30GHz (4 logical cores, x86_64),
Ubuntu 24.04.5 LTS, cloud VM, single run:

```
benchmark                                                 n        p50        p95        p99       mean
--------------------------------------------------------------------------------------------------------
[in-process]
point read File.path                                    100      22 µs      26 µs      42 µs      23 µs
1-hop memory read Lesson-APPLIES_TO->File               100      32 µs      67 µs      94 µs      37 µs
blast_radius(scope/mod.rs, depth 2)                     100   53.46 ms   61.28 ms   71.03 ms   54.99 ms
[blast_radius parts]
  └ IMPORTS*1..2 importers                              100   49.26 ms   54.43 ms   57.35 ms   50.00 ms
  └ 1-hop callers                                       100     408 µs     457 µs     494 µs     407 µs
  └ 2-hop callers                                       100     721 µs     851 µs    1.21 ms     724 µs
  └ CO_CHANGED_WITH                                     100     194 µs     230 µs     245 µs     200 µs
  └ outgoing deps (UNION)                               100     221 µs     265 µs     307 µs     231 µs
[in-process]
recall_lessons(WAL question)                            100     480 µs     546 µs     728 µs     488 µs
risk_hotspots(10)                                       100   48.43 ms   71.27 ms   75.62 ms   51.54 ms
why_coupled(scope/mod.rs, names.rs)                     100    1.43 ms    1.59 ms    1.63 ms    1.43 ms
search_symbols(group commit fsync)                      100    1.52 ms    2.24 ms    2.54 ms    1.60 ms
review(1 file)                                          100    6.75 ms   10.61 ms   10.80 ms    7.65 ms
review(5 files)                                         100    9.99 ms   17.61 ms   18.44 ms   11.25 ms
MCP tools/call blast_radius (JSON-RPC)                  100   58.75 ms   83.40 ms   89.43 ms   64.52 ms
[cold]
COLD open_read_only + first point read                   10     789 ms     859 ms     859 ms     783 ms
[write (/tmp copy)]
record_lesson (same slot => supersession, 20 writes)     20    2.45 ms    2.95 ms    3.05 ms    2.53 ms
[end-to-end process]
`repocortex hook` (PreToolUse Edit wal.rs)               15     893 ms     935 ms     935 ms     888 ms
`repocortex query blast-radius scope/mod.rs`             10     843 ms     953 ms     953 ms     852 ms
```

## Notes

- **In-process vs end-to-end.** Warm queries are µs to tens of ms, but a CLI or
  hook call takes ~0.85–0.9 s, and ~0.78 s of that is opening the store (the COLD
  row): hook ≈ cold open + blast_radius. The MCP server opens its handle once and
  keeps it, so agents using MCP pay the in-process numbers after the first call.
  Cutting the per-process open cost is the biggest win for the hook.
- **What dominates blast_radius.** The variable-length `IMPORTS*1..2` importer
  expansion takes ~49 of ~53 ms. The caller, co-change, dependency and lesson
  lookups together take under 2 ms. `risk_hotspots` (~48 ms) is a whole-graph
  aggregation. The MCP row adds ~5 ms of JSON-RPC wrapping and pretty-printing.
- **Point and 1-hop reads** (~20–35 µs) go through the unique `File.path`
  constraint index. The 1-hop read targets the file with the most active lessons.
- **Writes** include the transaction commit on a copy in `/tmp`. They do not
  include a `checkpoint`, which the CLI and MCP run once per write session.
- **Variance.** These numbers come from one run on a shared 4-vCPU VM. A second
  run (`--iters 200`) matched within about 10% for most rows, but some moved a lot:
  `why_coupled` p50 went from 1.43 to 0.65 ms, `review(1 file)` from 6.75 to 5.27 ms,
  and the `blast_radius` p95 went from 61 to 80 ms. Rows with n = 10–20 report p99 as their
  maximum. Compare medians from several runs on the same machine, not single
  numbers across machines.
