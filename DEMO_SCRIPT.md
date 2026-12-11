# RepoCortex walkthrough

[Watch the 114-second video](docs/RepoCortex-demo.mp4) or run `cd web && npm ci && npm run dev`. This silent walkthrough uses real browser captures with edited camera movement, a cursor and captions.

| Time | Action | What to look for |
|---|---|---|
| 0–10 s | Open the impact map and choose Code only | An agent edits the query-plan producer. There are 47 direct importers. |
| 10–21 s | Restore Git and open Evidence | Five hidden partners appear. The decoder changed alongside the producer in 13 commits. |
| 21–28 s | Inspect Cypher | Relate joins the two files through commits inside the browser. |
| 28–42 s | Rewind 27 hours and reveal the follow-up | On the parent graph the model ranks a file 58th. The independent Git-only rule includes it among six alerts. |
| 42–48 s | Inspect the actual fix | Four files changed. One matches a Git-only alert. This case was selected retrospectively. |
| 48–63 s | Validate across four repositories | Rerun the top five in the browser. The model finds 247 hidden paths out of 505. Git alone finds 227 and imports find 107. |
| 63–73 s | Select Ky and filter to new files | Git alone won on two projects. New files count as misses. |
| 73–83 s | Try a blind Relate replay | This separate benchmark uses earlier Git signals with a current code graph. |
| 83–99 s | Record a lesson | Add advice for future reviews. Correct it later without losing the original. |
| 99–114 s | Check tests and copy the review | Open the repository menu to bring a local change or a pull request. |
