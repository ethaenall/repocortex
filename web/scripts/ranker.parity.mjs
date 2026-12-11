import { readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
import assert from "node:assert/strict";
import { initSync, Ranker } from "../src/wasm/ranker.js";

initSync({ module: readFileSync("src/wasm/ranker_bg.wasm") });
const { snapshot, trials } = JSON.parse(
  readFileSync("public/relate-repo.seed.json", "utf8"),
);
const ranker = new Ranker(JSON.stringify(snapshot));
const bin = process.env.REPOCORTEX_BIN ?? "../target/release/repocortex";
const target = "relate/relate/src/plan_node/mod.rs";
for (const files of [
  [target],
  [target, "relate/relate-model/src/plan_wire.rs"],
  [snapshot.paths[34], snapshot.paths[1055]],
  ["missing.rs"],
]) {
  const native = JSON.parse(
    execFileSync(
      bin,
      [
        "query",
        "--db",
        "../data/relate-repo.rl",
        "--json",
        "review",
        "--failed-test",
        "relate/relate/src/plan_node/subject_test.rs",
        ...files,
      ],
      { encoding: "utf8" },
    ),
  );
  const wasm = JSON.parse(ranker.review(JSON.stringify(files)));
  assert.deepEqual(
    JSON.parse(ranker.local(JSON.stringify(files))),
    native.local,
  );
  const picks = wasm.local.top.map((row) => row.file);
  assert.deepEqual(
    JSON.parse(
      ranker.diagnose(
        JSON.stringify(picks),
        JSON.stringify(["relate/relate/src/plan_node/subject_test.rs"]),
      ),
    ),
    native.diagnosis,
  );
  for (const key of [
    "local",
    "files",
    "likely_missing",
    "hidden_partners",
    "direct_dependents",
    "candidates_scored",
    "test_plan",
    "unknown_files",
  ]) {
    assert.deepEqual(
      wasm[key],
      native[key],
      key + " mismatch for " + files.join(", "),
    );
  }
}
let mismatches = [];
for (const [i, f, model, imports] of trials) {
  const result = JSON.parse(ranker.replay(i, f));
  if (result.rank !== model || result.imports_rank !== imports)
    mismatches.push({
      i,
      f,
      model,
      imports,
      actual: result.rank,
      im: result.imports_rank,
    });
  assert(!result.given.includes(result.answer));
}
assert.deepEqual(mismatches, []);
assert.equal(trials.length, 532);
assert.equal(trials.filter((t) => t[2] && t[2] <= 5).length, 276);
assert.equal(trials.filter((t) => t[3] && t[3] <= 5).length, 115);
ranker.free();
console.log(
  "Native/WASM review parity OK, including all " +
    trials.length +
    " replay ranks (model and imports).",
);
