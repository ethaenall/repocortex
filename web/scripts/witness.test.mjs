import { test } from "node:test";
import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import init from "@relate/relate-wasm";
import { compare, plan, read } from "../src/witness.ts";
import { suite } from "../src/camel.ts";
import before from "../fixtures/camelcase/base.js";
import release from "../fixtures/camelcase/change.js";
import fix from "../fixtures/camelcase/fix.js";

await init({
  module_or_path: readFileSync(
    new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm")),
  ),
});
test("source lines, count and release outcomes reproduce", () => {
  const result = suite(readFileSync("fixtures/camelcase/suite.js", "utf8"));
  assert.equal(result.assertions, 95);
  assert.equal(result.examples.length, 41);
  const search = plan(result.examples);
  const values = (fn) => search.inputs.map((x) => read(fn, x));
  const { differences, excluded } = compare(
    search,
    values(before),
    values(release),
  );
  const rows = JSON.parse(
    readFileSync("fixtures/witness-history.json", "utf8"),
  );
  assert.equal(rows.length, 17);
  assert.equal(search.probes.length, 194);
  assert.equal(excluded, 0);
  assert.equal(differences.length, 77);
  assert.equal(differences[0].input, "6F");
  assert.deepEqual(
    [differences[0].from.line, differences[0].to.line],
    [50, 11],
  );
  for (const d of rows[0].tests) {
    assert.equal(before(d.input), d.before);
    assert.equal(release(d.input), d.after);
    assert.equal(fix(d.input) === d.before, d.restored);
  }
  assert.equal(
    rows.reduce((n, r) => n + r.probes, 0),
    7606,
  );
});
test("same-line examples stay distinct and singleton changes are excluded", () => {
  const p = plan([
    { line: 1, value: "X" },
    { line: 1, value: "8" },
  ]);
  assert.equal(p.probes.length, 2);
  const x = p.probes.find((d) => d.input === "8X");
  assert.equal(x.from.value, "8");
  assert.equal(x.to.value, "X");
  const result = compare(
    p,
    p.inputs.map((value) => ({ value })),
    p.inputs.map((value) => ({ value: value.toLowerCase() })),
  );
  assert.equal(result.excluded, 2);
  assert.equal(result.differences.length, 0);
  assert.deepEqual(
    read(() => {
      throw Error();
    }, "x"),
    { error: true },
  );
});
test("fresh clones, generated Node tests, review gate, later revision and no overwrite", () => {
  const repo = mkdtempSync(join(tmpdir(), "repocortex-js-"));
  const git = (...args) =>
    execFileSync("git", args, { cwd: repo, encoding: "utf8" }).trim();
  const save = (revision, body) => {
    writeFileSync(
      join(repo, "api.mjs"),
      "export const slug = input => " + body + ";\n",
    );
    git("add", "api.mjs", "check.js");
    git("commit", "-qm", revision);
    return git("rev-parse", "HEAD");
  };
  try {
    git("init", "-q");
    git("config", "user.name", "Test");
    git("config", "user.email", "test@example.org");
    writeFileSync(
      join(repo, "check.js"),
      "slug('A'); slug('2'); // slug('2A')\n",
    );
    const base = save("base", "input"),
      head = save("edit", "input==='2A'?'2a':input"),
      check = save("restore", "input");
    writeFileSync(join(repo, "api.mjs"), "// dirty\n");
    const run = (id, revision, extra = []) =>
      spawnSync(
        process.execPath,
        [
          "--experimental-strip-types",
          "scripts/witness.mjs",
          "--repo",
          repo,
          "--module",
          "api.mjs",
          "--export",
          "slug",
          "--tests",
          "check.js",
          "--callee",
          "slug",
          "--base",
          base,
          "--head",
          revision,
          "--out",
          join(repo, id),
          ...extra,
        ],
        { encoding: "utf8", timeout: 60000 },
      );
    const first = run("output", head, ["--check", check, "--strict"]);
    assert.ok(first.stdout, first.stderr);
    assert.equal(first.status, 1, first.stderr);
    const r = JSON.parse(first.stdout);
    assert.equal(r.cases.length, 1);
    assert.equal(r.cases[0].restored, true);
    assert.equal(r.cases[0].input, "2A");
    const other = run("nocheck", head);
    assert.equal(other.status, 0, other.stderr);
    const text = (id) => readFileSync(join(repo, id, r.cases[0].file), "utf8");
    assert.equal(text("output"), text("nocheck"));
    assert.match(run("output", head).stderr, /unused output directory/);
    const clean = run("clean", check, ["--strict"]);
    assert.equal(clean.status, 0, clean.stderr);
    assert.equal(JSON.parse(clean.stdout).changed, 0);
    assert.equal(readFileSync(join(repo, "api.mjs"), "utf8"), "// dirty\n");
  } finally {
    rmSync(repo, { recursive: true, force: true });
  }
});
