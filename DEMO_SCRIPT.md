# RepoCortex walkthrough

[Watch the 110-second walkthrough](docs/RepoCortex-demo.mp4) · [Captions](docs/RepoCortex-demo.vtt) · [Reproduce the experiment](docs/AGENT.md)

Start with `cd web && npm ci && npm run dev`. Open the printed address in a fresh browser profile and choose **Open workspace** to follow the recorded walkthrough.

| Time | Action | What to look for |
|---|---|---|
| 0–18 s | Toggle Code only and With Git | The producer has 47 direct importers. Git reveals five hidden partners. |
| 18–25 s | Trace the joint commits | The decoder changed with the producer 13 times on this snapshot. |
| 25–36 s | Open Agent inspector, then MCP | Check what the hook sends and inspect the full review. |
| 36–69 s | Open A/B replay | The first two Git-only suggestions at the parent match the missing files. Restore only the key table and compilation succeeds, but decoding fails. Restore both edits from Git and both checks pass. |
| 69–80 s | Try the lesson, record it and save a revision | One Relate transaction records the correction and closes the old version. |
| 80–92 s | Open Recall, then the earlier version | Active vector search and the time-specific query answer different questions. |
| 92–105 s | Rerun Validation | On four held-out projects, local fit recovered 247 of 477 files within five guesses. Imports found 119. |
| 105–110 s | Return to Review | Use `repocortex init` in a local Git project. |

This edited walkthrough uses real browser captures, a tracked cursor, captions and [locally generated narration](docs/SUBMISSION.md). The browser runs the interactive queries. The replay shows recorded CLI, MCP and Cargo results. Loading and verification waits are shortened.
