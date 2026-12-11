// Keep upstream bodies and test assertions intact. Only adapt module boundaries.
import { execFileSync } from "node:child_process";
import { writeFileSync, readFileSync, mkdirSync } from "node:fs";
import { strict as assert } from "node:assert";

const repo = process.argv[2];
if (!repo)
  throw Error(
    "From web/ run node scripts/build-camel.mjs /path/to/camelcase [--check]",
  );
const ids = {
  base: "1f43e8afa9a92f94ddf61bf69a28b29c1ed44aa7",
  change: "bba938e76f8208ebbf851b0a519f6466d40ecd14",
  release: "75014061a127d6e2c35503059605c4f655fe66db",
  fix: "81cc16a0c72aba836976ab226167a140c27d7897",
};
const get = (sha, path) =>
  execFileSync("git", ["-C", repo, "show", sha + ":" + path], {
    encoding: "utf8",
  });
const dir = "fixtures/camelcase/";
const check = process.argv.includes("--check");
if (!check) mkdirSync(dir, { recursive: true });
function save(path, text) {
  if (check) assert.equal(readFileSync(path, "utf8"), text, path);
  else writeFileSync(path, text);
}
const license = get(ids.change, "license");
save("public/licenses/camelcase.txt", license);
for (const f of ["index.js", "test.js"])
  assert.equal(get(ids.change, f), get(ids.release, f));
for (const [key, sha] of Object.entries(ids)) {
  if (key === "release") continue;
  assert.equal(get(sha, "license"), license);
  const header =
    "// sindresorhus/camelcase " +
    sha +
    " · MIT, see public/licenses/camelcase.txt\n";
  const text = get(sha, "index.js");
  const body = text.replace(
    /module\.exports = camelCase;[\s\S]*$/,
    "export default camelCase;\n",
  );
  assert.match(body, /export default camelCase/);
  save(dir + key + ".js", header + body);
  save(
    dir + key + ".d.ts",
    "export default function camelCase(input: string): string;\n",
  );
}
const suite = get(ids.change, "test.js");
const adapted = suite.replace(
  /^import test from 'ava';\nimport camelCase from '.';\n/,
  "export function run(test, camelCase) {\n",
);
assert.notEqual(adapted, suite);
save(
  dir + "suite.js",
  "// sindresorhus/camelcase " +
    ids.change +
    " · MIT, see public/licenses/camelcase.txt\n" +
    adapted +
    "}\n",
);
save(
  dir + "suite.d.ts",
  `export function run(test:(title:string, body:(t:{is(a:unknown,b:unknown):void;throws(fn:()=>unknown,pattern:RegExp):void})=>void)=>void, camelCase:(input:string)=>string):void;\n`,
);
save(dir + "revisions.json", JSON.stringify(ids, null, 2) + "\n");
