# PreToolUse hook demo: what the hook tells an agent before an edit

Date: 2026-12-10. Binary: `repocortex 0.1.0` (`target/release/repocortex`).

## What this shows, and what it does not

- **Shown:** on a small repo where two files with no import between them always change
  together, `repocortex hook` turns a Claude Code `PreToolUse` payload for an Edit of one
  file into `additionalContext` that names the other file as a hidden co-change partner and
  includes a high-severity agent lesson about it. `repocortex query review` flags the same
  partner when only the first file is changed.
- **Not shown:** an A/B run of a live Claude Code agent with and without the hook. We tried:
  `claude -p "say ok" --output-format json` in this container returned
  `"is_error":true` with `Authentication error · Claude Code isn't signed in inside this
  container`. So we did not run the agent comparison, and this document makes **no claim**
  that the hook changed what an agent did. That still has to be measured on a machine
  where Claude Code is signed in (procedure at the end).

## Demo repository (`/tmp/proof/demo`)

A Python sensor-packet library with two deployables:

| file | role |
|---|---|
| `telemetry/model.py` | `Reading` dataclass |
| `telemetry/encoder.py` | device-side `encode()`; `VERSION`, `FMT` (imports `telemetry.model`) |
| `telemetry/cli.py` | prints an encoded sample (imports encoder, model) |
| `tests/test_roundtrip.py` | asserts encoded length (imports encoder, model) |
| `ingest/decoder.py` | server-side `decode()`; its own copy of `FMT` and `SUPPORTED_VERSIONS`; **does not import `telemetry`** |
| `ingest/__init__.py`, `telemetry/__init__.py`, `README.md` | package markers and readme |

History: 8 commits, made with `git -c user.name=Dev -c user.email=dev@example.invalid commit`.
`telemetry/encoder.py` and `ingest/decoder.py` change together in 5 commits (initial v1, v2
humidity, network byte order, v3 pressure, version pin). `telemetry/model.py` joins 3 of
them. Full log with file stats: [`hook_demo_git_log.txt`](hook_demo_git_log.txt).

The only link between encoder and decoder is the git history; static import/call analysis
sees none.

## Commands

```sh
B=/home/user/repocortex/target/release/repocortex
$B init /tmp/proof/demo
#   7 files · 5 symbols · 5 imports · 4 calls · 8 commits · 3 co-change pairs
#   wrote /tmp/proof/demo/.mcp.json
#   wrote /tmp/proof/demo/.claude/settings.json

$B query record --db /tmp/proof/demo/.repocortex/cortex.rl \
  --agent agent-a --file ingest/decoder.py --slot wire-format --severity high \
  "ingest/decoder.py duplicates the device packet layout (FMT, field order, SUPPORTED_VERSIONS). Any change to telemetry/encoder.py's FMT or VERSION must be mirrored here, or the server rejects or mis-parses every packet."
#   ✔ recorded lesson-agent-a-18f000c918a90f8a-0
```

`init` wrote this hook into `.claude/settings.json`:

```json
{"hooks":{"PreToolUse":[{"matcher":"Edit|MultiEdit|Write","hooks":[{"type":"command",
  "command":"\"/home/user/repocortex/target/release/repocortex\" hook --db \"$CLAUDE_PROJECT_DIR/.repocortex/cortex.rl\"",
  "timeout":10}]}]}}
```

## Hook output for an Edit of `telemetry/encoder.py`

Input ([`hook_demo_pretooluse_input.json`](hook_demo_pretooluse_input.json)), in the shape Claude Code sends,
with an absolute `file_path`:

```json
{"session_id":"demo","transcript_path":"/tmp/proof/t.jsonl","cwd":"/tmp/proof/demo",
 "hook_event_name":"PreToolUse","tool_name":"Edit",
 "tool_input":{"file_path":"/tmp/proof/demo/telemetry/encoder.py","old_string":"VERSION = 3","new_string":"VERSION = 4"}}
```

```sh
cd /tmp/proof/demo
CLAUDE_PROJECT_DIR=/tmp/proof/demo $B hook --db .repocortex/cortex.rl < pretool.json
```

Output, exit code 0 ([`hook_demo_output.json`](hook_demo_output.json)). `additionalContext` verbatim:

```
RepoCortex context for telemetry/encoder.py: 4 files depend on it or change with it.
Most affected: ingest/decoder.py, telemetry/cli.py, tests/test_roundtrip.py, telemetry/model.py.
Files with no import or call link to it that git shows changing together with it (check whether they need the same change):
- ingest/decoder.py (co-changed 5x (confidence 1))
Agent lesson on impacted file ingest/decoder.py (high): ingest/decoder.py duplicates the device packet layout (FMT, field order, SUPPORTED_VERSIONS). Any change to telemetry/encoder.py's FMT or VERSION must be mirrored here, or the server rejects or mis-parses every packet.
```

The same output comes back for a repo-relative `file_path`. For an Edit of `ingest/decoder.py`,
the hook reports the lesson on that file and lists `telemetry/encoder.py` (5x, confidence 1)
and `telemetry/model.py` (3x, confidence 0.6) as hidden partners.

Side observation: the `hook` command itself does not filter on `tool_name`; a payload with
`"tool_name":"Read"` returns the same context. In practice this has no effect, because the
`matcher` that `init` writes (`Edit|MultiEdit|Write`) keeps Claude Code from calling the hook
for other tools.

## Deterministic check without an agent: `query review`

In a copy of the repo, bump only the encoder (`VERSION = 3` → `4`) and run
`$B query review --repo . --db .repocortex/cortex.rl`
([`hook_demo_review_encoder_only.txt`](hook_demo_review_encoder_only.txt)):

```
🧾 Change review  ⚠ REVIEW   1 files changed · 2 direct dependents
    changed telemetry/encoder.py
  ⚠ Easy to forget: git shows these changing with this code, but NO import or call links them
  file               score  together
  ingest/decoder.py    1.0  5x
  ...
  🧠 Agent warnings on the change and its partners
    HIGH     wire-format  ingest/decoder.py
```

After also updating `SUPPORTED_VERSIONS = {3, 4}` in `ingest/decoder.py`, the "Easy to forget"
section is gone, and only `telemetry/model.py` (linked in code) is still listed
([`hook_demo_review_encoder_and_decoder.txt`](hook_demo_review_encoder_and_decoder.txt)).

## Agent A/B procedure (not yet run)

On a machine with a signed-in Claude Code:

```sh
cp -r /tmp/proof/demo /tmp/proof/hooked
cp -r /tmp/proof/demo /tmp/proof/control && rm /tmp/proof/control/.claude/settings.json
for d in hooked control; do
  (cd /tmp/proof/$d && timeout 300 claude -p "Bump the telemetry packet to version 4 and add a battery_mv uint16 field to the device encoder." \
     --permission-mode acceptEdits --allowedTools Edit,Write,Read,Grep,Glob \
     --output-format stream-json --verbose > ../$d.jsonl; git diff --stat)
done
```

Success criterion: the hooked run changes `ingest/decoder.py` and the control run does not,
consistently over repeated runs. The task should not mention the decoder or `ingest/`. A
capable agent may still find the decoder by grepping for `FMT`, so a null result is possible
and should be reported as such.
