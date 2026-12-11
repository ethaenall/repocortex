# RepoCortex walkthrough

[Watch the 117.6-second demo](docs/RepoCortex-demo.mp4) or run `cd web && npm ci && npm run dev`. The edited walkthrough uses browser captures, a tracked cursor, captions and locally generated [stock narration](docs/SUBMISSION.md). Query and verification waits have been shortened. [Narration captions](docs/RepoCortex-demo.vtt).

| Time | Action | What to look for |
|---|---|---|
| 0–12 s | Open Test lab | We deliberately removed one Flask edit. All 162 selected tests passed. |
| 12–24 s | Inspect and add our new test | A plain template introduced an unexpected Vary header. The new check catches it. |
| 24–34 s | Open Cypher and find the smallest set | Two tests caught all four rollbacks when rerun separately. |
| 34–46 s | Disable one check and try your own repo | A rollback slips through. The CLI can save this evidence for future reviews. |
| 46–63 s | Run a live Ky test | The download reports 100% after one of eight chunks. A failing test and 11 shared commits move the missing file from third to first. |
| 63–68 s | Restore body.ts | Both checks pass in the browser. |
| 68–90 s | Explore the impact map | Git history reveals five more partners. Trace 13 commits connecting the producer and decoder. |
| 90–110 s | Rerun validation | The local model found 247 of 477 hidden files. Git found 210 and imports found 119. Inspect the losses too. |
| 110–118 s | Copy a review | Hand the evidence to an agent. |

The Flask examples use recorded pytest runs with live Relate queries. Ky executes locally in the browser. [Reproduce Test lab](docs/TEST-LAB.md).
