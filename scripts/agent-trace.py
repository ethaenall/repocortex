#!/usr/bin/env python3
"""Replay two omissions from relatedb/relate#1400 with actual Rust, MCP and Git.

Run against a trusted local clone. Only the temporary checkout is modified.
The policy picks the first two Git-only partners *before* seeing the patch.
Git supplies the original edits, never a generated repair or an LLM score.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
RC = ROOT / "target/release/repocortex"
OUT = ROOT / "web/src/agent-trace.json"
CHANGE = "9edd933296467f554d6493b40bdba965b79fa4e9"
PARENT = "8febebd1cb62163f5324c672beec8700446fa3fd"
EDIT = "relate/relate/src/plan_node/mod.rs"
KEYS = "relate/relate-model/src/plan_keys.rs"
WIRE = "relate/relate-model/src/plan_wire.rs"
PROBE = "relate/relate-model/tests/shortest_route.rs"
TEST = "profile_kernel_rung::profile_names_the_shortest_route_rung_and_not_for_a_decline"
NOTE = "A new PROFILE rung needs a decoder arm in plan_wire.rs and matching KERNEL_RUNGS in plan_keys.rs. Verify shortest-route decoding."


def require(condition, failure):
    if not condition:
        raise RuntimeError(failure)


def replay(source, tmp):
    repo = tmp / "relate"
    subprocess.run(["git", "clone", "-q", "--no-checkout", "--no-local", source, repo], check=True)
    db = repo / ".repocortex/cortex.rl"

    def run(*cmd, stdin="", failure=None):
        p = subprocess.run(cmd, cwd=repo, input=stdin, text=True, capture_output=True,
                           env={**os.environ, "CARGO_PROFILE_DEV_DEBUG": "0", "CARGO_TERM_COLOR": "never"})
        log = p.stdout + p.stderr
        if failure:
            require(p.returncode and failure in log, log[-2500:])
            return log
        require(p.returncode == 0, log[-2500:])
        return p.stdout

    def rpc(*calls):
        msgs = [{"id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18",
                 "capabilities": {}, "clientInfo": {"name": "repo-trace", "version": "1"}}},
                {"method": "notifications/initialized"}]
        for i, (name, args) in enumerate(calls, 1):
            msgs.append({"id": i, "method": "tools/call", "params": {"name": name, "arguments": args}})
        raw = run(RC, "mcp", "--db", db, stdin="".join(json.dumps({"jsonrpc": "2.0", **m})+"\n" for m in msgs))
        answers = [json.loads(line)["result"] for line in raw.splitlines()][1:]
        require(len(answers) == len(calls) and not any(a["isError"] for a in answers), answers)
        return [a["structuredContent"] for a in answers]

    def hook():
        event = {"hook_event_name": "PreToolUse", "tool_name": "Edit", "tool_input": {"file_path": str(repo / EDIT)}}
        return json.loads(run(RC, "hook", "--db", db, stdin=json.dumps(event)))["hookSpecificOutput"]["additionalContext"]

    run("git", "checkout", "-q", "--detach", PARENT)
    require(run("git", "rev-parse", CHANGE+"^").strip() == PARENT, "wrong parent")
    require(int(run("git", "rev-list", "--no-merges", "--count", "HEAD")) >= 1000, "Need 1000 parent commits")
    print("Indexing the unmodified parent and mining only its history…", flush=True)
    init = run(RC, "init", ".", "--no-config", "--max-commits", "1000")
    require("1000 commits" in init, init)
    context = hook()
    review, = rpc(("review_changes", {"files": [EDIT]}))
    picks = review["hidden_partners"][:2]
    paths = [r["file"] for r in picks]
    require(len(paths) == 2 and all(f in context for f in paths), "hook disagrees with review_changes")
    checks = rpc(*[("why_coupled", {"a": EDIT, "b": f}) for f in paths])
    links = []
    for candidate, check in zip(picks, checks):
        sha = candidate["evidence"][0]["recent_commits"][0]
        require(sha[:12] in context and sha in [r["sha"] for r in check["shared_commits"]], "missing SHA")
        run("git", "merge-base", "--is-ancestor", sha, PARENT)
        require(candidate["call_links"] == candidate["import_links"] == 0, "unexpected code link")
        links.append({"file": candidate["file"], "commits": candidate["commits"], "sha": sha})
    print("Hook and MCP chose", paths, flush=True)
    require(set(paths) == {KEYS, WIRE}, "First two suggestions missed an omission")
    # Apply the Rust part of the historical change, withholding exactly two edits.
    changed = run("git", "diff", "--name-only", PARENT, CHANGE, "--", "relate").splitlines()
    require({EDIT, KEYS, WIRE} <= set(changed), "unexpected diff")
    run("git", "restore", "--source="+CHANGE, "--", *[f for f in changed if f not in {KEYS, WIRE}])
    shutil.copyfile(ROOT/"scripts/trace/shortest_route.rs", repo/PROBE)
    probe = ["cargo", "test", "--locked", "-p", "relate-model", "--test", "shortest_route"]
    control = run(*probe, failure="error[E0308]")
    require("plan_keys.rs" in control and "size of 3" in control and "size of 4" in control, control[-1300:])
    print("Both edits omitted → E0308", flush=True)
    run("git", "restore", "--source="+CHANGE, "--", KEYS)
    partial = run(*probe, failure='got "shortest-route"')
    require("plan_wire.rs" in partial and "0 passed; 1 failed" in partial, partial[-1300:])
    print("Keys alone → decoder rejected shortest-route", flush=True)
    # Return to the same incomplete patch as the control. Apply only the picks.
    run("git", "restore", "--source="+PARENT, "--", KEYS)
    run("git", "restore", "--source="+CHANGE, "--", *paths)
    require("1 passed; 0 failed" in run(*probe), "decoder probe failed")
    print("Both picks → decoder passed. Running upstream integration test…", flush=True)
    upstream = run("cargo", "test", "--locked", "-p", "relate", "--test", "integration", TEST)
    require("1 passed; 0 failed" in upstream and TEST in upstream, upstream[-1200:])
    args = {"agent_id":"reviewer-A", "file_path":EDIT, "slot":"profile.rung", "severity":"high"}
    first, revised = rpc(("record_lesson", {**args, "summary":"Check the PROFILE key count."}),
                         ("record_lesson", {**args, "summary":NOTE}))
    require(revised["superseded"] == first["lesson_id"], "missing supersession")
    # Re-index the edited tree. A new MCP process has no session cache.
    refreshed = json.loads(run(RC, "index", ".", "--db", db, "--max-commits", "1000"))
    recalled, = rpc(("recall_lessons", {"query":"shortest route PROFILE rung decoder plan_wire KERNEL_RUNGS",
                                       "target_file":EDIT, "limit":5}))
    ids = [r["id"] for r in recalled["results"]]
    require(revised["lesson_id"] in ids and first["lesson_id"] not in ids, "wrong lesson recalled")
    require(NOTE in hook(), "new edit did not receive the lesson")
    return {"change":CHANGE, "parent":PARENT, "file":EDIT, "history":1000, "picks":links,
            "hook":context, "control":"E0308", "partial":'got "shortest-route"',
            "passed":["decode_shortest_route", TEST], "restored": refreshed["restored_lessons"],
            "lesson":NOTE, "recallRank":ids.index(revised["lesson_id"])+1}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("clone", type=Path, help="Trusted full local relatedb/relate clone with PR #1400")
    parser.add_argument("--write", action="store_true", help="Replace the checked-in capture after all assertions pass")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="rc-agent-") as directory:
        result = replay(args.clone.resolve(), Path(directory))
    if args.write:
        OUT.write_text(json.dumps(result, indent=2, ensure_ascii=False)+"\n")
    else:
        require(result == json.loads(OUT.read_text()), "Capture differs. Inspect the upstream clone and local binary.")
    print("Two checks passed. A new MCP process recalled the correction at rank", result["recallRank"])
