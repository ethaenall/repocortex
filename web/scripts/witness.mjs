// Differential regression test generator for trusted JS repositories.
import { execFileSync, spawnSync } from "node:child_process";
import {
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
  mkdirSync,
  existsSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { resolve, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs, isDeepStrictEqual } from "node:util";
import ts from "typescript";
import init from "@relate/relate-wasm";
import { plan, compare, generate } from "../src/witness.ts";

const options = Object.fromEntries(
  [
    "repo",
    "base",
    "head",
    "module",
    "tests",
    "callee",
    "export",
    "check",
    "out",
  ].map((k) => [k, { type: "string" }]),
);
const { values: v } = parseArgs({
  options: {
    ...options,
    strict: { type: "boolean" },
    help: { type: "boolean" },
  },
});
const usage =
  "npm run witness -- --repo PATH --base REF --module index.js --tests test.js --callee transform --out NEW_DIR [--head HEAD] [--export default] [--check REF] [--strict]";
if (v.help) {
  console.log(usage);
  process.exit(0);
}
for (const k of ["repo", "base", "module", "tests", "callee", "out"])
  if (!v[k]) throw Error(usage);
const repo = resolve(v.repo),
  out = resolve(v.out),
  name = v.export ?? "default";
if (existsSync(out)) throw Error("Choose an unused output directory");
const git = (cwd, ...args) =>
  execFileSync("git", args, {
    cwd,
    encoding: "utf8",
    timeout: 30000,
    maxBuffer: 5 * 1024 * 1024,
  });
const commit = (ref) =>
  git(
    repo,
    "rev-parse",
    "--verify",
    "--end-of-options",
    ref + "^{commit}",
  ).trim();
const head = commit(v.head ?? "HEAD"),
  base = git(repo, "merge-base", commit(v.base), head).trim();
for (const file of [v.module, v.tests]) {
  if (
    !file ||
    file.split("/").some((x) => ["", ".", ".."].includes(x)) ||
    file.includes("\\")
  )
    throw Error("Use repository-relative file names");
}
const text = git(repo, "show", head + ":" + v.tests);
const ast = ts.createSourceFile(v.tests, text, ts.ScriptTarget.Latest, true);
if (ast.parseDiagnostics.length) throw Error("Could not parse the test source");
const examples = [];
function visit(n) {
  if (
    ts.isCallExpression(n) &&
    ts.isIdentifier(n.expression) &&
    n.expression.text === v.callee &&
    n.arguments.length === 1 &&
    ts.isStringLiteralLike(n.arguments[0])
  ) {
    const value = n.arguments[0].text;
    if (value.length <= 512)
      examples.push({
        value,
        line: ast.getLineAndCharacterOfPosition(n.getStart()).line + 1,
      });
  }
  ts.forEachChild(n, visit);
}
visit(ast);
if (examples.length > 5000 || !examples.length)
  throw Error("Expected 1–5,000 direct single-string test calls");
await init({
  module_or_path: readFileSync(
    new URL(import.meta.resolve("@relate/relate-wasm/relate_bg.wasm")),
  ),
});
const search = plan(examples);
const worker = fileURLToPath(new URL("./witness-worker.mjs", import.meta.url));
function inClone(sha, task) {
  const tmp = mkdtempSync(join(tmpdir(), "repocortex-"));
  try {
    git(
      tmp,
      "clone",
      "--quiet",
      "--no-checkout",
      "--shared",
      "--",
      repo,
      "tree",
    );
    const cwd = join(tmp, "tree");
    git(cwd, "checkout", "--quiet", "--detach", sha);
    return task(cwd);
  } finally {
    rmSync(tmp, { force: true, recursive: true });
  }
}
function run(sha, inputs) {
  const once = () =>
    inClone(sha, (cwd) => {
      const child = spawnSync(
        process.execPath,
        ["--experimental-strip-types", worker],
        {
          cwd,
          timeout: 15000,
          killSignal: "SIGKILL",
          maxBuffer: 24 * 1024 * 1024,
          input: JSON.stringify({ module: v.module, name, inputs }),
          encoding: "utf8",
          stdio: ["pipe", "ignore", "pipe", "pipe"],
        },
      );
      if (child.status !== 0)
        throw Error(
          "Execution failed at " +
            sha +
            " (check dependencies, export and timeout)",
        );
      return JSON.parse(child.output[3]);
    });
  const values = once();
  if (!isDeepStrictEqual(values, once()))
    throw Error("Unstable outputs at " + sha);
  return values;
}
function validate(sha, source, pass) {
  for (let repeat = 0; repeat < 2; repeat++)
    inClone(sha, (cwd) => {
      const file = "repocortex.generated.test.mjs";
      writeFileSync(join(cwd, file), source, { flag: "wx" });
      const run = spawnSync(
        process.execPath,
        ["--test", "--test-reporter=tap", file],
        {
          cwd,
          env: { ...process.env, NODE_TEST_CONTEXT: undefined },
          timeout: 15000,
          killSignal: "SIGKILL",
          encoding: "utf8",
        },
      );
      const ok = pass
        ? run.status === 0 && /^# pass 1$/m.test(run.stdout)
        : run.status === 1 &&
          /^# fail 1$/m.test(run.stdout) &&
          /code: ['"]ERR_ASSERTION['"]/.test(run.stdout);
      if (!ok) throw Error("Generated test did not reproduce at " + sha);
    });
}
const { differences, excluded } = compare(
  search,
  run(base, search.inputs),
  run(head, search.inputs),
);
// Freeze the first counterexample per boundary before resolving an optional follow-up.
const selected = [...new Set(differences.map((d) => d.left + " " + d.right))]
  .map((key) => differences.find((d) => d.left + " " + d.right === key))
  .slice(0, 8);
const generated = selected.map((d) => ({
  ...d,
  file: "regression-" + d.left + "-" + d.right + ".test.mjs",
  source: generate(v.module, name, d.input, d.before),
}));
for (const d of generated) {
  validate(base, d.source, true);
  validate(head, d.source, false);
}
const check = v.check ? commit(v.check) : null;
if (check && generated.length) {
  const later = run(
    check,
    generated.map((d) => d.input),
  );
  for (const [i, d] of generated.entries()) {
    d.check = later[i];
    if ("value" in d.check) {
      d.restored = d.check.value === d.before;
      validate(check, d.source, d.restored);
    }
  }
}
const receipt = {
  format: "repocortex.witness.v1",
  base,
  head,
  check,
  module: v.module,
  export: name,
  tests: v.tests,
  callee: v.callee,
  examples: examples.length,
  kinds: search.kinds,
  gaps: search.gaps,
  probes: search.probes.length,
  excluded,
  changed: differences.length,
  cases: generated.map(({ source, ...row }) => row),
};
mkdirSync(out);
for (const d of generated)
  writeFileSync(join(out, d.file), d.source, { flag: "wx" });
writeFileSync(
  join(out, "report.json"),
  JSON.stringify(receipt, null, 2) + "\n",
  { flag: "wx" },
);
console.log(JSON.stringify(receipt, null, 2));
if (v.strict && (excluded > 0 || !search.probes.length || differences.length))
  process.exitCode = 1;
