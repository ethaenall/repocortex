# RepoCortex walkthrough

[Watch the 118-second demo](docs/RepoCortex-demo.mp4) or run `cd web && npm ci && npm run dev`. The edited walkthrough uses browser captures, a tracked cursor, captions and locally generated [stock narration](docs/SUBMISSION.md). Query and verification waits have been shortened. [Narration captions](docs/RepoCortex-demo.vtt).

| Time | Action | What to look for |
|---|---|---|
| 0–10 s | Type account2Id into the live example | An actual release changed the final capital I to lowercase. |
| 10–24 s | Inspect the 95 assertions and Cypher | The release tests pass. Relate finds 15 character transitions absent from 41 single-string examples. |
| 24–37 s | Examine the generated test | Combining the 6 from line 50 with the F from line 11 reproduces the change. |
| 37–51 s | Test the upstream fix, then select ?F | The later fix restores the output for 6F. The second input still behaves differently. |
| 51–57 s | Open Try your repo | Test a JavaScript module in temporary clones and save the results for agent reviews. |
| 57–72 s | Choose Test Flask rollbacks | All 162 selected checks missed a deliberate rollback. We wrote one additional check for the unexpected header. |
| 72–79 s | Find the smallest set | Two tests caught all four rollbacks in independent reruns. |
| 79–96 s | Explore the impact map | Git history reveals five more partners. Trace 13 commits connecting the producer and decoder. |
| 96–110 s | Rerun validation | The local model found 247 of 477 hidden files. Git found 210 and imports found 119. |
| 110–118 s | Copy a review | Hand the evidence to an agent. |

The [camelcase replay](docs/WITNESS.md) runs the JavaScript in the browser. The [Flask experiment](docs/TEST-LAB.md) uses recorded pytest results with live Cypher queries. Both cases were selected retrospectively.
