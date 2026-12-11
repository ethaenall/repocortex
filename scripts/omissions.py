"""Run only in a disposable environment. This executes the two pinned projects' tests."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import io
import json
from pathlib import Path
import subprocess
import sys
import tarfile
import tomllib
from tempfile import TemporaryDirectory
from xml.etree import ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("project", choices=["flask", "httpx"])
parser.add_argument("checkout", type=Path)
parser.add_argument("out", type=Path)
args = parser.parse_args()
args.out.mkdir(exist_ok=False)
cases = json.loads((ROOT / f"web/public/validation/{args.project}.json").read_text())["cases"]


def git(*argv):
    return subprocess.check_output(["git", "-C", args.checkout, *argv])


def exercise(pair):
    index, case = pair
    known = [t["file"] for t in case["trials"] if not t.get("new")]
    tests = [p for p in known if p.startswith("tests/") and "/test_" in p and p.endswith(".py")]
    prefix = "src/flask/" if args.project == "flask" else "httpx/"
    sources = [p for p in known if p.startswith(prefix) and p.endswith(".py")]
    if not tests or not sources:
        return []
    tree = git("archive", "--format=tar", case["sha"])
    results = []
    for j, path in enumerate([None] + sources):
        with TemporaryDirectory() as directory:
            work = Path(directory)
            with tarfile.open(fileobj=io.BytesIO(tree)) as archive:
                archive.extractall(work, filter="data")
            # Flask's CLI checks the installed version. Use the actual release
            # metadata from this exact revision without installing the library.
            if args.project == "flask":
                version = tomllib.loads((work / "pyproject.toml").read_text())["project"]["version"]
                info = work / "src" / f"flask-{version}.dist-info"
                info.mkdir()
                (info / "METADATA").write_text(f"Metadata-Version: 2.1\nName: Flask\nVersion: {version}\n")
            if path:
                (work / path).write_bytes(git("show", case["parent"] + ":" + path))
            env = dict(PATH=str(Path(sys.executable).parent) + ":/usr/bin:/bin",
                       HOME=directory, TMPDIR=directory, PYTHONDONTWRITEBYTECODE="1",
                       PYTHONPATH=str(work / "src") if args.project == "flask" else directory,
                       LC_ALL="en_US.UTF-8", PYTHONHASHSEED="0")
            command = [sys.executable, "-m", "pytest", "-q", "--tb=short",
                       "-o", "junit_family=xunit1", "-W", "default", "--junitxml=out.xml", *tests]
            run = args.out / f"{index}-{j}"
            with run.with_suffix(".log").open("wb") as log:
                try:
                    code = subprocess.run(command, cwd=directory, env=env, stdout=log,
                                          stderr=subprocess.STDOUT, timeout=60).returncode
                except subprocess.TimeoutExpired:
                    code = 124
            xml = work / "out.xml"
            rows = []
            if xml.exists():
                run.with_suffix(".xml").write_bytes(xml.read_bytes())
                rows = list(ET.parse(xml).iter("testcase"))
            failed = [r for r in rows if r.find("failure") is not None]
            passed = sum(not any(r.find(k) is not None for k in ("failure","error","skipped")) for r in rows)
            status = "error"
            if code == 0 and passed:
                status = "pass"
            elif code == 1 and failed and all(r.find("error") is None for r in rows):
                status = "fail"
            files = sorted({r.get("file","") for r in failed})
            results.append(dict(case=index, sha=case["sha"], source=path, status=status,
                                tests=len(rows), passed=passed, failures=len(failed), failed_files=files))
            print(index, j, status, len(rows), len(failed), path, flush=True)
    return results


with ThreadPoolExecutor(max_workers=1) as pool:
    data = [r for group in pool.map(exercise, enumerate(cases)) for r in group]
(args.out / "results.json").write_text(json.dumps(data, indent=2) + "\n")
