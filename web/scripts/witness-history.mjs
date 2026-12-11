// All consecutive tags in the two specified ranges. Requires local trusted clones.
import { execFileSync } from "node:child_process";
import { readFileSync, mkdtempSync, rmSync } from "node:fs";
import { join, resolve } from "node:path";
import { tmpdir } from "node:os";
const root = mkdtempSync(join(tmpdir(), "witness-history-"));
let summary = [];
try {
  for (const [project, dir, tags] of [
    [
      "camelcase",
      process.argv[2],
      "5.2.0 5.3.0 5.3.1 6.0.0 6.1.0 6.2.0 6.2.1 6.3.0 7.0.0 7.0.1 8.0.0 9.0.0 10.0.0",
    ],
    ["decamelize", process.argv[3], "4.0.0 5.0.0 5.0.1 6.0.0 6.0.1 7.0.0"],
  ]) {
    const refs = tags.split(" ").map((v) => "v" + v);
    for (const [i, head] of refs.entries()) {
      if (!i) continue;
      const out = join(root, project + head);
      const base = refs[i - 1],
        check = refs[i + 1];
      const args = [
        "--experimental-strip-types",
        "scripts/witness.mjs",
        "--repo",
        resolve(dir),
        "--tests",
        "test.js",
        "--module",
        "index.js",
        "--callee",
        project === "camelcase" ? "camelCase" : "decamelize",
        "--base",
        base,
        "--head",
        head,
        "--out",
        out,
      ];
      if (check) args.push("--check", check);
      execFileSync(process.execPath, args, {
        stdio: ["ignore", "ignore", "inherit"],
      });
      const r = JSON.parse(readFileSync(join(out, "report.json"), "utf8"));
      const { probes, excluded, changed, cases } = r;
      summary.push({
        project,
        base,
        head,
        check,
        baseSha: r.base,
        headSha: r.head,
        checkSha: r.check,
        probes,
        excluded,
        changed,
        examples: r.examples,
        tests: cases.map(({ input, before, after, restored }) => ({
          input,
          before,
          after,
          restored,
        })),
      });
      console.error(
        project,
        head,
        probes,
        excluded,
        changed,
        cases.map((c) => [c.input, c.restored]),
      );
    }
  }
  console.log(JSON.stringify(summary, null, 2));
} finally {
  rmSync(root, { recursive: true, force: true });
}
