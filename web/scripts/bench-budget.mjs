// Replay every held-out target and all 95 pytest omissions from their parent snapshots.
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { Ranker, initSync } from "../src/wasm/ranker.js";
const raw = (path) => readFileSync(new URL(path, import.meta.url));
const read = (path) => JSON.parse(raw(path));
initSync({ module: raw("../src/wasm/ranker_bg.wasm") });
const held = [],
  omissions = [];
for (const p of ["axum", "httpx", "got", "cobra", "flask"]) {
  const { cases } = read("../public/validation/" + p + ".json");
  const evidence = ["httpx", "flask"].includes(p)
    ? read("../../docs/evidence/" + p + "-omissions.json").filter(
        (r) => r.source,
      )
    : [];
  for (const c of cases) {
    const m = new Ranker(JSON.stringify(c.snapshot));
    try {
      for (const t of c.trials) {
        const changed = c.trials
          .filter((x) => x !== t && !x.new)
          .map((x) => x.file);
        const top = JSON.parse(m.local(JSON.stringify(changed))).top;
        const rank = top.findIndex((x) => x.file === t.file) + 1;
        assert.equal(
          rank,
          t.local ?? 0,
          "rank mismatch " + c.sha + " " + t.file,
        );
        if (p !== "flask") held.push(t);
        const r = evidence.find((x) => x.sha === c.sha && x.source === t.file);
        if (r) omissions.push({ ...t, status: r.status });
      }
    } finally {
      m.free();
    }
  }
}
const hit = (r, k, n) => r[k] > 0 && r[k] <= n;
const count = (rows, k, n) => rows.filter((r) => hit(r, k, n)).length;
function score(label, rows) {
  const counts = Object.fromEntries(
    ["imports", "git", "model", "local"].map((k) => [
      k,
      [1, 2, 3, 4, 5].map((n) => count(rows, k, n)),
    ]),
  );
  const additional = rows.filter(
    (t) => hit(t, "local", 5) && !hit(t, "git", 5) && !hit(t, "imports", 5),
  ).length;
  console.log(
    label,
    rows.length,
    "trials, hits at budgets 1–5",
    counts,
    "additional hits over both baselines",
    additional,
  );
  return counts;
}
assert.equal(held.length, 477);
assert.equal(omissions.length, 95);
const h = score("Held out", held);
assert.deepEqual(h, {
  imports: [30, 56, 86, 110, 119],
  git: [108, 148, 170, 187, 210],
  model: [110, 166, 200, 220, 233],
  local: [143, 192, 218, 238, 247],
});
score("All omissions", omissions);
for (const status of ["pass", "error", "fail"]) {
  const rows = omissions.filter((r) => r.status === status);
  const s = score(status, rows);
  if (status === "fail") {
    assert.equal(rows.length, 30);
    assert.deepEqual([s.imports[4], s.git[4], s.local[4]], [10, 16, 24]);
  }
}
