"""Rebuild or check the parent graph, changed paths and linked follow-up from Git."""
import json
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parents[1]
original = "e0b6ad7ff8a541774173d89f60a7e9ad479254e6"
fix = "33809c47e0d73821c92d01245579e6222967c917"
out = root / "web/public/validation/relate-case.json"

with tempfile.TemporaryDirectory() as tmp:
    repo = Path(tmp) / "relate"
    subprocess.run(["git", "clone", "-q", "--no-checkout", "https://github.com/relatedb/relate.git", repo], check=True)
    def git(*args):
        return subprocess.check_output(["git", "-C", repo, *args], text=True).strip()

    def change(sha):
        files = git("diff", "--name-only", "--no-renames", sha + "^", sha, "--").splitlines()
        return dict(sha=sha, date=git("show", "-s", "--format=%ct", sha), files=files)

    artifact = Path(tmp) / "run.json"
    parent = git("rev-parse", original + "^")
    subprocess.run([root / "target/release/repocortex", "pr", repo, "--base", parent,
                    "--head", original, "--max-commits", "1500", "--snapshot", artifact],
                   stdout=subprocess.DEVNULL, check=True)
    export = json.loads(artifact.read_text())
    meta = export["meta"]
    case = dict(snapshot=export["snapshot"], parent=parent, nodes=meta["full_store"]["nodes"],
                edges=meta["full_store"]["edges"], original=change(original), followup=change(fix),
                branch=meta["range"], inputs=meta["changed"], skipped=meta["skipped"])
    content = json.dumps(case, separators=(",", ":")) + "\n"
    if out.exists():
        assert content == out.read_text(), "Case study differs from the pinned data"
        print("Verified the historical graph and both changes.")
    else:
        out.write_text(content)
