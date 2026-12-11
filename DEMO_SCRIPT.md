# RepoCortex walkthrough

[Watch the narrated demo](docs/RepoCortex-demo.mp4) or run `cd web && npm ci && npm run dev`. The 116.7-second video uses actual browser captures with edited camera movement, cursor, captions and locally generated [stock narration](docs/SUBMISSION.md). Query and verification waits have been shortened. [Download the narration captions](docs/RepoCortex-demo.vtt).

| Time | Action | What to look for |
|---|---|---|
| 0–9 s | Choose Code only | An agent edits the query-plan producer. There are 47 direct importers. |
| 9–18 s | Restore Git and trace the pair | Five hidden partners appear. Scrub through 13 commits and watch which files light up. |
| 18–32 s | Open Evidence and inspect Cypher | Relate joins the producer and decoder through commits in the browser. |
| 32–43 s | Rewind 27 hours and reveal the follow-up | The original model ranked a file 58th. A separate graph rule flagged it among six paths. |
| 43–49 s | Inspect the follow-up | Four files changed. One matches a Git-only alert. We selected this case retrospectively. |
| 49–64 s | Verify 477 held-out predictions | Five guesses per hidden path. Local fit finds 247 paths, Git finds 210 and imports find 119. |
| 64–83 s | Filter to gains, losses and new files | Inspect 39 gains and 25 losses against the original model. The development set is separate. |
| 83–93 s | Open Ranked | Compare local and original ranks. The local model learns from earlier commits. |
| 93–103 s | Record a lesson | Remind future reviewers to check decoder tests. Corrections preserve history. |
| 103–117 s | Check tests and copy the review | Take evidence back to the agent. The repository menu accepts a local snapshot of your own changes. |
