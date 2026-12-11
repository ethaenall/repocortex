# RepoCortex walkthrough

[Watch the narrated demo](docs/RepoCortex-demo.mp4) or run `cd web && npm ci && npm run dev` and choose **Run a failing test**. The 116.3-second walkthrough uses actual browser captures with edited camera movement, cursor, captions and locally generated [stock narration](docs/SUBMISSION.md). Query and verification waits have been shortened. [Narration captions](docs/RepoCortex-demo.vtt).

| Time | Action | What to look for |
|---|---|---|
| 0–13 s | Reproduce the Ky regression | A simulated download rounds to 100% at 12.5% delivered. We deliberately omitted one change from Ky. |
| 13–25 s | Inspect the first candidate | Imports rank body.ts 19th and local fit ranks it third. The failing test puts it first among those five. Relate finds 11 earlier joint commits. |
| 25–34 s | Restore body.ts, double the size and inspect the code | Both tests pass. Only the compiled version of body.ts changed. |
| 34–50 s | Switch between Code only and With Git | Trace the producer and decoder across 13 shared commits. |
| 50–64 s | Inspect evidence | Relate joins the files through commits in the browser. |
| 64–81 s | Rewind 27 hours | An independent graph rule flagged a file ranked 58th. A follow-up touched it. We chose this case retrospectively. |
| 81–101 s | Verify the held-out predictions | The local model found 247 of 477 files. Git found 210 and imports found 119. Inspect regressions. |
| 101–117 s | Open Tests and copy a review | Import JUnit results, compare reruns and hand the evidence to an agent. |
