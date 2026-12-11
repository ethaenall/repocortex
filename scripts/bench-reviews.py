"""Measure actual stdio round trips on the bundled Relate graph. No code is edited."""
from pathlib import Path
import json
import statistics
import subprocess
import sys
import time

base = Path(__file__).resolve().parents[1]
binary = sys.argv[1] if len(sys.argv) > 1 else base / "target/release/repocortex"
paths = ["relate/relate/src/plan_node/mod.rs", "relate/relate-model/src/plan_wire.rs", "relate/relate-model/src/plan_keys.rs"]
server = subprocess.Popen([binary, "mcp", "--db", base / "data/relate-repo.rl"],
                          text=True, stdin=subprocess.PIPE, stdout=subprocess.PIPE)
times = []
try:
    for i in range(13):
        start = time.perf_counter()
        q = {"jsonrpc": "2.0", "id": i, "method": "tools/call",
             "params": {"name": "review_changes", "arguments": {"files": [paths[i % 3]]}}}
        print(json.dumps(q), file=server.stdin, flush=True)
        result = json.loads(server.stdout.readline())["result"]
        times.append((time.perf_counter() - start) * 1000)
        assert not result["isError"] and result["structuredContent"]["files"] == [paths[i % 3]]
finally:
    server.stdin.close()
    server.wait()
print(f"Cold {times[0]:.1f} ms. Next 12 median {statistics.median(times[1:]):.1f} ms, max {max(times[1:]):.1f} ms.")
