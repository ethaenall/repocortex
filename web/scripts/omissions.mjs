// Run from web/. Score sanitized pytest results against the saved parent graphs.
// Optional argument: directory containing fresh flask/ and httpx/ output directories.
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";
import { initSync, Ranker } from "../src/wasm/ranker.js";
initSync({ module: readFileSync("src/wasm/ranker_bg.wasm") });
const read = (path) => JSON.parse(readFileSync(path, "utf8"));
for (const project of ["flask", "httpx"]) {
  const data = read("public/validation/" + project + ".json");
  const dir = process.argv[2] ? process.argv[2] + "/" + project : "";
  const runs = read(
    dir
      ? dir + "/results.json"
      : "../docs/evidence/" + project + "-omissions.json",
  );
  const summary = {
    complete: 0,
    omitted: 0,
    error: 0,
    pass: 0,
    fail: 0,
    first: 0,
    withTest: 0,
    topFive: 0,
    inspect: 0,
  };
  for (const [i, c] of data.cases.entries()) {
    const group = runs.filter((r) => r.case === i);
    const paths = c.trials.filter((t) => !t.new).map((t) => t.file);
    const tests = paths.filter(
      (p) =>
        p.startsWith("tests/") && p.includes("/test_") && p.endsWith(".py"),
    );
    const sources = paths.filter(
      (p) =>
        p.startsWith(project === "flask" ? "src/flask/" : "httpx/") &&
        p.endsWith(".py"),
    );
    if (!tests.length || !sources.length) {
      assert.equal(group.length, 0);
      continue;
    }
    assert.deepEqual(
      group.map((r) => r.source),
      [null, ...sources],
    );
    assert.equal(group[0].status, "pass", "Incomplete baseline " + i);
    summary.complete++;
    const ranker = new Ranker(JSON.stringify(c.snapshot));
    try {
      for (const [j, r] of group.entries()) {
        assert.equal(r.sha, c.sha);
        if (j === 0) continue;
        summary.omitted++;
        summary[r.status]++;
        if (r.status !== "fail") continue;
        assert(r.failures > 0);
        assert(r.failed_files.every((t) => tests.includes(t)));
        if (dir) {
          const xml = (n) =>
            readFileSync(dir + "/" + i + "-" + n + ".xml", "utf8");
          const before = JSON.parse(ranker.junit(xml(j)));
          assert.deepEqual(before.failed_tests, r.failed_files);
          const rerun = JSON.parse(ranker.junit(xml(j), xml(0)));
          assert.equal(rerun.comparison.fixed, r.failures);
        }
        const input = paths.filter((p) => p !== r.source);
        const model = JSON.parse(ranker.local(JSON.stringify(input)));
        const picks = model.top.map((t) => t.file);
        assert.equal(
          picks.indexOf(r.source) + 1,
          c.trials.find((t) => t.file === r.source).local ?? 0,
        );
        const diagnostic = JSON.parse(
          ranker.diagnose(
            JSON.stringify(picks),
            JSON.stringify(r.failed_files),
          ),
        );
        summary.first += Number(picks[0] === r.source);
        summary.withTest += Number(diagnostic.top[0]?.file === r.source);
        summary.topFive += Number(picks.includes(r.source));
        summary.inspect += Number(diagnostic.inspect.includes(r.source));
        console.log(
          project,
          i,
          r.source,
          "model",
          picks.indexOf(r.source) + 1,
          "with test",
          diagnostic.top.findIndex((t) => t.file === r.source) + 1,
        );
      }
    } finally {
      ranker.free();
    }
  }
  console.log(project, JSON.stringify(summary));
}
