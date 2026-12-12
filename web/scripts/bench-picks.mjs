// Paired, single-choice file localization. No API keys, no remote inference.
import { readFileSync, appendFileSync, existsSync } from "node:fs";
import { createHash } from "node:crypto";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { Ranker, initSync } from "../src/wasm/ranker.js";
import { pickMessages, gitPicks } from "../src/pickPrompt.ts";
const base = fileURLToPath(new URL("../", import.meta.url));
const read = (file) => JSON.parse(readFileSync(base + file, "utf8"));
initSync({ module: readFileSync(base + "src/wasm/ranker_bg.wasm") });
const hash = (s) => createHash("sha256").update(s).digest("hex");
const url = "http://127.0.0.1:11434/api/";
const model = process.env.RC_MODEL || "ethan/qwen3.5-9b-codex:latest";
const options = { temperature: 0, seed: 42, num_predict: 16, num_ctx: 8192 };
const projects = ["axum", "httpx", "got", "cobra"];
const protocol = "picks-1";

function* tasks() {
  for (const project of [...projects, "flask"]) {
    const data = read("public/validation/" + project + ".json");
    const failures = ["flask", "httpx"].includes(project)
      ? read("../docs/evidence/" + project + "-omissions.json").filter(
          (r) => r.status === "fail",
        )
      : [];
    for (const c of data.cases) {
      const ranker = new Ranker(JSON.stringify(c.snapshot));
      try {
        // One target per commit, selected without consulting ranks. Include additions.
        const pick = [...c.trials].sort((a, b) =>
          Buffer.compare(
            Buffer.from(hash(c.sha + "\n" + a.file), "hex"),
            Buffer.from(hash(c.sha + "\n" + b.file), "hex"),
          ),
        )[0];
        const jobs = projects.includes(project)
          ? [{ kind: "commit", target: pick }]
          : [];
        for (const f of failures.filter((f) => f.sha === c.sha)) {
          jobs.push({
            kind: "pytest",
            target: c.trials.find((t) => t.file === f.source),
            failed: f.failed_files,
          });
        }
        if (projects.includes(project))
          for (const t of c.trials)
            if (t !== pick) jobs.push({ kind: "additional", target: t });
        for (const { kind, target, failed } of jobs) {
          const changed = c.trials
            .filter((t) => !t.new && t !== target)
            .map((t) => t.file);
          const full = c.snapshot.paths
            .filter((p) => !changed.includes(p))
            .sort();
          const short = JSON.parse(
            ranker.local(JSON.stringify(changed)),
          ).top.map((t) => t.file);
          assert.equal(short.indexOf(target.file) + 1, target.local ?? 0);
          assert(short.every((p) => full.includes(p)));
          assert.equal(short.length, 5, "RepoCortex budget");
          const git = gitPicks(c.snapshot, changed);
          assert.equal(
            git.findIndex((x) => x.path === target.file && x.score > 0) + 1,
            (target.git ?? 0) <= 5 ? (target.git ?? 0) : 0,
          );
          const history = git.map((x) => x.path);
          assert.equal(history.length, 5, "Git budget");
          const key = [kind, project, c.sha, target.file].join(":");
          const request = (arm) => {
            const paths =
              arm === "full" ? full : arm === "history" ? history : short;
            return {
              messages: pickMessages(project, changed, failed, arm, paths),
              stream: false,
              think: false,
              options,
              format: { type: "integer" },
            };
          };
          yield {
            key,
            kind,
            project,
            sha: c.sha,
            target,
            full,
            short,
            history,
            request,
          };
        }
      } finally {
        ranker.free();
      }
    }
  }
}
async function local(endpoint, body) {
  const r = await fetch(url + endpoint, {
    redirect: "error",
    signal: AbortSignal.timeout(180000),
    ...(body
      ? {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify(body),
        }
      : {}),
  });
  if (!r.ok) throw Error(await r.text());
  return r.json();
}
const [mode, file] = process.argv.slice(2);
const output = file || base + "../docs/evidence/picks.jsonl";
const records = existsSync(output)
  ? readFileSync(output, "utf8")
      .trim()
      .split("\n")
      .filter(Boolean)
      .map((line) => JSON.parse(line))
  : [];
const pairs = [...tasks()].sort(
  (a, b) => Number(a.kind === "additional") - Number(b.kind === "additional"),
);
function arms(t, i) {
  const list =
    t.kind === "additional"
      ? ["history", "short"]
      : ["full", "short", "history"];
  if (i % 2) [list[0], list[1]] = [list[1], list[0]];
  return list;
}
if (mode === "run") {
  assert(file, "Choose an explicit output path for inference");
  const tag = (await local("tags")).models.find((m) => m.name === model);
  assert(tag, "Install the local model or set RC_MODEL to a full Ollama tag");
  const version = (await local("version")).version;
  for (const [i, t] of pairs.entries()) {
    if (records[i]) {
      assert.equal(records[i].key, t.key);
      assert.equal(records[i].digest, tag.digest);
      assert.equal(records[i].version, version);
      for (const arm of arms(t, i))
        assert.equal(
          records[i][arm].hash,
          hash(JSON.stringify(t.request(arm))),
        );
      continue;
    }
    const row = { protocol, key: t.key, digest: tag.digest, version };
    for (const arm of arms(t, i)) {
      const body = t.request(arm);
      const r = await local("chat", { ...body, model });
      assert(r.done && r.done_reason === "stop", "incomplete output");
      const id = JSON.parse(r.message.content);
      assert(Number.isSafeInteger(id));
      assert(
        r.prompt_eval_count + r.eval_count < options.num_ctx,
        "context exhausted",
      );
      row[arm] = {
        id,
        tokens: r.prompt_eval_count,
        out: r.eval_count,
        hash: hash(JSON.stringify(body)),
      };
    }
    appendFileSync(output, JSON.stringify(row) + "\n");
    records.push(row);
    console.log(i + 1, t.kind, t.project, row.history.tokens, row.short.tokens);
  }
}
assert(
  ["verify", "run", "prompts"].includes(mode),
  "Use verify, run OUTPUT.jsonl or prompts",
);
if (mode === "prompts") {
  for (const [i, t] of pairs.entries())
    for (const arm of arms(t, i)) console.log(JSON.stringify(t.request(arm)));
  process.exit(0);
}
assert.equal(records.length, pairs.length, "missing or extra predictions");
assert.equal(new Set(records.map((r) => r.key)).size, pairs.length);
assert.equal(new Set(records.map((r) => r.digest)).size, 1);
assert.equal(new Set(records.map((r) => r.version)).size, 1);
const scored = pairs.map((t, i) => {
  const r = records[i];
  assert.equal(r.key, t.key);
  assert.equal(r.protocol, protocol);
  for (const arm of arms(t, i)) {
    const a = r[arm];
    assert.equal(
      a.hash,
      hash(JSON.stringify(t.request(arm))),
      "changed request " + t.key,
    );
    assert(Number.isSafeInteger(a.id));
    assert(
      Number.isSafeInteger(a.tokens) &&
        a.tokens > 0 &&
        a.tokens < options.num_ctx,
    );
    assert(
      Number.isSafeInteger(a.out) && a.out > 0 && a.out <= options.num_predict,
    );
  }
  return {
    kind: t.kind,
    project: t.project,
    added: !!t.target.new,
    full: r.full && t.full[r.full.id - 1] === t.target.file,
    short: t.short[r.short.id - 1] === t.target.file,
    invalid:
      Number(!t.history[r.history.id - 1]) +
      Number(!!r.full && !t.full[r.full.id - 1]) +
      Number(!t.short[r.short.id - 1]),
    history: t.history[r.history.id - 1] === t.target.file,
    historyTokens: r.history.tokens,
    git: t.target.git === 1,
    imports: t.target.imports === 1,
    first: t.short[0] === t.target.file,
    top5: t.short.includes(t.target.file),
    fullTokens: r.full?.tokens,
    shortTokens: r.short.tokens,
  };
});
function summary(name, rows) {
  const sum = (k) => rows.reduce((a, t) => a + Number(t[k]), 0);
  const gains = rows.filter((r) => r.short && !r.full).length,
    losses = rows.filter((r) => r.full && !r.short).length;
  const cols = [
    "full",
    "short",
    "history",
    "historyTokens",
    "git",
    "imports",
    "first",
    "top5",
    "added",
    "invalid",
    "fullTokens",
    "shortTokens",
  ];
  console.log(
    name,
    JSON.stringify({
      n: rows.length,
      ...Object.fromEntries(cols.map((k) => [k, sum(k)])),
      gains,
      losses,
      inputReduction: 100 * (1 - sum("shortTokens") / sum("fullTokens")),
    }),
  );
}
for (const kind of ["commit", "pytest"]) {
  const rows = scored.filter((r) => r.kind === kind);
  assert.equal(rows.length, kind === "commit" ? 120 : 30);
  summary(kind, rows);
  for (const p of new Set(rows.map((r) => r.project)))
    summary(
      "  " + p,
      rows.filter((r) => r.project === p),
    );
}

const all = scored.filter((r) => r.kind !== "pytest");
assert.equal(all.length, 477);
for (const project of ["ALL", ...projects]) {
  const rows = all.filter((r) => project === "ALL" || r.project === project);
  const count = (f) => rows.filter(f).length;
  console.log(
    "Five-file comparison",
    project,
    JSON.stringify({
      n: rows.length,
      history: count((r) => r.history),
      short: count((r) => r.short),
      gains: count((r) => r.short && !r.history),
      losses: count((r) => r.history && !r.short),
      invalid: count((r) => r.invalid),
      historyTokens: rows.reduce((s, r) => s + r.historyTokens, 0),
      shortTokens: rows.reduce((s, r) => s + r.shortTokens, 0),
    }),
  );
}
