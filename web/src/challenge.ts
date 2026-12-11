import { RelateDb } from "@relate/relate-wasm";
import { parseEnvelope } from "@relate/relate-wasm/envelope.js";
import { $, esc, icon, plural, short } from "./ui";
import query from "./challenge.cypher?raw";
import testSource from "../../examples/flask/test_plain_template.py?raw";
import "./challenge.css";

type Row = {
  file: string;
  failed: number[];
  status: "caught" | "survived" | "inconclusive";
  reason?: string;
};
type Report = {
  format: string;
  head: string;
  base: string;
  tests: string[][];
  skipped: number;
  experiments: Row[];
  minimum: number[];
  caught: number;
};
type Link = { id: number; file: string };

function check(r: Report) {
  const valid = (i: number) =>
    Number.isInteger(i) && i >= 0 && i < r.tests.length;
  const ids = (v: number[]) =>
    Array.isArray(v) && v.every(valid) && new Set(v).size === v.length;
  if (
    r?.format !== "repocortex.challenge.v1" ||
    ![r.head, r.base].every(
      (h) => typeof h === "string" && /^[a-f0-9]{40,64}$/.test(h),
    ) ||
    !Array.isArray(r.tests) ||
    !r.tests.length ||
    r.tests.length > 10000 ||
    !r.tests.every(
      (t) =>
        Array.isArray(t) &&
        t.length === 4 &&
        t.every((s) => typeof s === "string") &&
        t[3],
    ) ||
    new Set(r.tests.map((t) => JSON.stringify(t))).size !== r.tests.length ||
    !Array.isArray(r.experiments) ||
    !r.experiments.length ||
    r.experiments.length > 12 ||
    !r.experiments.every(
      (e) =>
        typeof e.file === "string" &&
        e.file.length &&
        ids(e.failed) &&
        (e.failed.length
          ? e.status === "caught"
          : e.status === "survived" || e.status === "inconclusive"),
    ) ||
    new Set(r.experiments.map((e) => e.file)).size !== r.experiments.length ||
    !Number.isInteger(r.skipped) ||
    r.skipped < 0 ||
    !ids(r.minimum) ||
    r.caught !== r.experiments.filter((e) => e.failed.length).length
  )
    throw Error("Choose a JSON report from repocortex challenge.");
}

// Compute a minimum set of checks from the *queried* edges. At most 12 files.
function minimum(rows: Row[], links: Link[]) {
  const masks = new Map<number, number>();
  for (const { id, file } of links) {
    const idx = rows.findIndex((e) => e.file === file);
    if (idx < 0) throw Error("Unknown rollback.");
    masks.set(id, (masks.get(id) ?? 0) | (1 << idx));
  }
  const best = new Map<number, number[]>([[0, []]]);
  const seen = new Set<number>();
  let all = 0;
  for (const [id, mask] of masks) {
    if (seen.has(mask)) continue;
    seen.add(mask);
    all |= mask;
    for (const [prior, picks] of [...best]) {
      const next = prior | mask;
      if ((best.get(next)?.length ?? Infinity) > picks.length + 1)
        best.set(next, [...picks, id]);
    }
  }
  return best.get(all)!;
}

function project(report: Report) {
  check(report);
  const db = new RelateDb();
  function run(sql: string, params: object) {
    const env = parseEnvelope(db.execute(sql, JSON.stringify(params)));
    if (env.error !== null) throw Error(env.error);
    return env.rows as Link[];
  }
  try {
    const files = report.experiments;
    const checks = report.tests.map((t, id) => ({
      id,
      name: t[3],
      paths: [] as string[],
    }));
    for (const e of files)
      for (const id of e.failed) checks[id].paths.push(e.file);
    run(
      "UNWIND $rows AS r CREATE (:Omission {status:r.status})-[:REVERTS]->(:File {path:r.file})",
      { rows: files.map(({ file, status }) => ({ file, status })) },
    );
    run(
      "UNWIND $rows AS r CREATE (t:Check {id:r.id,name:r.name}) WITH t,r UNWIND r.paths AS path MATCH (o:Omission)-[:REVERTS]->(f:File {path:path}) CREATE (t)-[:DETECTS]->(o)",
      { rows: checks.filter((t) => t.paths.length) },
    );
    const select = (active: number[]) => run(query, { active });
    const ids = checks.map((t) => t.id);
    const links = select(ids);
    const picks = minimum(files, links);
    const found = new Map(
      files.map((f) => [
        f.file,
        new Set(links.filter((l) => l.file === f.file).map((l) => l.id)),
      ]),
    );
    if (
      links.length !== files.reduce((n, f) => n + f.failed.length, 0) ||
      picks.length !== report.minimum.length ||
      files.some(
        (f) =>
          f.failed.some((id) => !found.get(f.file)!.has(id)) ||
          (f.failed.length &&
            !f.failed.some((i) => report.minimum.includes(i))),
      )
    )
      throw Error("Graph and report disagree.");
    return { report, select, ids, picks, close: () => db.free() };
  } catch (e) {
    db.free();
    throw e;
  }
}

export async function challenge(
  main: HTMLElement,
  open: (title: string, body: string) => void,
  signal: AbortSignal,
) {
  const reports: Report[] = await Promise.all(
    ["original", "probe", "pair"].map(async (key) => {
      const res = await fetch(
        import.meta.env.BASE_URL + "challenge/flask-" + key + ".json",
        { signal },
      );
      if (!res.ok) throw Error("Could not read the Flask experiment.");
      return res.json();
    }),
  );
  if (signal.aborted) return;
  // The pair must be the computed minimum and its independent rerun must
  // reproduce every selected edge. Never substitute inferred test outcomes.
  const expanded = project(reports[1]);
  try {
    const pair = reports[2];
    check(pair);
    const selected = expanded.picks.map((id) => reports[1].tests[id]);
    const expected = reports[1].experiments.map((e) => ({
      file: e.file,
      failed: expanded.picks.flatMap((id, i) =>
        e.failed.includes(id) ? [i] : [],
      ),
    }));
    if (
      reports.some((r) => r.head !== pair.head || r.base !== pair.base) ||
      JSON.stringify(pair.tests) !== JSON.stringify(selected) ||
      JSON.stringify(
        pair.experiments.map(({ file, failed }) => ({ file, failed })),
      ) !== JSON.stringify(expected)
    )
      throw Error("The independent test run does not match the graph.");
  } finally {
    expanded.close();
  }
  let graph = project(reports[0]),
    step = 0,
    chosen = 3,
    active = graph.ids;
  signal.addEventListener("abort", () => graph.close(), { once: true });
  main.innerHTML = `<div class="labBody">
    <div class="labTools"><div class="eyebrow" id="sourceLab"></div>
    <div><a id="toWitness" class="plain" href="#witness">${icon("ArrowRight",14)} Find a regression</a><button class="plain" id="labMethod">${icon("CodeXml")} View Cypher</button><button class="outline" id="customLab">${icon("Upload", 15)} Try your repo</button></div></div>
    <div id="introLab"></div>
    <div class="labGrid">
    <section><div class="labStrip"><h2>Rollback results</h2><div class="toggle" id="labModes"></div></div>
    <div id="rollbacks"></div><div class="labKey"><span>Passed</span><span>Failed</span><small id="labNote"></small></div></section>
    <section id="labDetail"></section></div>
    <div class="labFoot"><span id="labDisclosure"></span><div><a href="#proof">${icon("Play", 14)} Run a live Ky test</a><a href="#review">Explore the impact map ${icon("ArrowRight", 15)}</a></div></div>
  </div>`;
  function switchTo(i: number, r = reports[i]) {
    const next = project(r);
    graph.close();
    graph = next;
    step = i;
    active = graph.ids;
    chosen =
      i < 0
        ? Math.max(
            0,
            r.experiments.findIndex((e) => e.status !== "caught"),
          )
        : 3;
    draw();
  }
  function draw() {
    const { report: r, select, picks, ids } = graph;
    const sample = step >= 0;
    const edges = select(active);
    const hits = r.experiments.map(
      (e) => new Set(edges.filter((l) => l.file === e.file).map((l) => l.id)),
    );
    const count = hits.filter((s) => s.size).length;
    const row = r.experiments[chosen];
    const fails = hits[chosen];
    const unknown = row.status === "inconclusive";
    const focus = sample && chosen === 3;
    const tests = plural(active.length, "test");
    $("repo").innerHTML =
      icon("GitBranch") +
      (sample ? "pallets / flask" : "Local report") +
      icon("ChevronDown", 14);
    $("engine").innerHTML = "<i></i>Relate WASM <span>/</span> Test lab";
    $("counts").textContent =
      plural(edges.length, "detection") +
      " · " +
      plural(r.experiments.length, "rollback") +
      " · " +
      plural(r.skipped, "skip");
    $("sourceLab").innerHTML =
      icon("GitCommitHorizontal", 16) +
      (sample
        ? `Flask · <a href="https://github.com/pallets/flask/commit/${r.head}" target="_blank" rel="noopener noreferrer">${r.head.slice(0, 8)} ${icon("ArrowUpRight", 13)}</a>`
        : "Local · " + r.head.slice(0, 8)) +
      " <span>/</span> Recorded runs";
    const title =
      step === 2 && active.length === 1
        ? "One test left.<br><em>" +
          (r.experiments.length - count) +
          " rollback missed.</em>"
        : step === 0
          ? "162 tests passed.<br><em>One edit was missing.</em>"
          : step === 1
            ? 'One new test caught<br><em class="ok">the missing change.</em>'
            : step === 2
              ? 'Two tests caught<br><em class="ok">all four rollbacks.</em>'
              : `${count} of ${r.experiments.length} rollbacks detected`;
    $("introLab").innerHTML =
      `<h1>${title}</h1><p>${step === 0 ? "We rolled back four files in a Flask commit, one at a time. The tests caught three rollbacks. What did they miss?" : step === 1 ? "The complete change passes all 163 tests. Put the old template code back and the new test fails." : step === 2 ? "Relate connected each rollback to the tests that failed. We found the smallest set that caught all four, then ran it separately." : "The full change passed twice. Select a rollback to inspect the tests that detected it."}</p>`;
    $("labModes").innerHTML = sample
      ? ["Original", "+1 test", "Best pair"]
          .map(
            (s, i) =>
              `<button data-mode="${i}" aria-pressed="${i === step}">${s}</button>`,
          )
          .join("")
      : `<button id="backFlask">Flask example</button>`;
    $("labModes")
      .querySelectorAll<HTMLButtonElement>("button")
      .forEach(
        (b) =>
          (b.onclick = () => {
            const i = Number(b.dataset.mode ?? 0);
            switchTo(i);
            document
              .querySelector<HTMLElement>(`[data-mode="${i}"]`)
              ?.focus({ preventScroll: true });
          }),
      );
    const limit = 540;
    $("rollbacks").innerHTML = r.experiments
      .map((e, i) => {
        const fail = hits[i],
          unclear = e.status === "inconclusive";
        const blocks =
          active.length <= limit
            ? active.map((id) => fail.has(id))
            : Array.from({ length: limit }, (_, j) =>
                active
                  .slice(
                    Math.floor((j * active.length) / limit),
                    Math.floor(((j + 1) * active.length) / limit),
                  )
                  .some((id) => fail.has(id)),
              );
        const verdict = unclear
          ? "Inconclusive"
          : fail.size
            ? fail.size + " failed"
            : "All passed";
        return `<button class="rollback ${unclear ? "unclear" : fail.size ? "detected" : "missed"}" data-row="${i}" aria-pressed="${chosen === i}" aria-label="${esc(e.file)}, ${verdict}">
        <span class="rollbackName">${icon("RotateCcw", 15)}<b title="${esc(e.file)}">${esc(sample ? short(e.file) : e.file)}</b></span>
        <span aria-hidden="true" class="pixels ${blocks.length < 10 ? "few" : ""}">${unclear ? "" : blocks.map((bad, j) => `<i class="${bad ? "bad" : ""}" ${active.length <= limit ? 'title="' + esc(r.tests[active[j]][3]) + '"' : ""}></i>`).join("")}</span>
        <span class="verdict">${verdict}</span>${icon("ChevronRight", 16)}</button>`;
      })
      .join("");
    $("rollbacks")
      .querySelectorAll<HTMLButtonElement>("button")
      .forEach(
        (b, i) =>
          (b.onclick = () => {
            chosen = i;
            draw();
            document
              .querySelector<HTMLElement>(`[data-row="${i}"]`)
              ?.focus({ preventScroll: true });
          }),
      );
    $("labNote").textContent =
      active.length > limit ? tests + " · grouped" : tests + " per rollback";
    const info = unknown
      ? esc(row.reason ?? "Could not compare results.")
      : focus
        ? "The page just says “Hello”. The old template code read the session anyway, telling caches to vary the response by cookie."
        : fails.size
          ? `Rolling this file back caused ${plural(fails.size, "failure")} in the selected checks. The complete change passed.`
          : "No selected test detected this rollback. Check for a missing assertion or an equivalent change.";
    const detail = focus
      ? `<div class="packet"><div><span>Complete</span><code>200 OK</code><b>No Vary header</b></div><div><span>Rolled back</span><code>200 OK</code><b>Vary: Cookie</b></div></div>`
      : "";
    const pair = step === 2 || !sample;
    const witnesses = pair
      ? `<div class="witness">${picks.map((id) => `<button data-check="${id}" aria-pressed="${active.includes(id)}">${icon(active.includes(id) ? "Check" : "Plus", 15)}<span>${esc(r.tests[id][3])}</span></button>`).join("")}</div>`
      : "";
    $("labDetail").innerHTML =
      `<div class="labStrip"><div class="eyebrow">${icon("Scan")} ${pair ? "Minimum test set" : "Test sensitivity"}</div><b id="scoreLab" role="status">${count} / ${r.experiments.length} caught</b></div>
      <h2>${pair ? (sample ? "Try removing a test" : plural(picks.length, "test") + " needed") : esc(short(row.file))}</h2>
      <p>${pair ? (picks.length ? "Toggle a test to see which rollbacks would go unnoticed." : "No tests detected a rollback.") : info}</p>
      ${pair ? witnesses : detail}
      ${pair ? `<p class="pairHint">${esc(short(row.file))} · ${unknown ? "Inconclusive" : fails.size ? plural(fails.size, "failure") : "Undetected"}</p>` : ""}
      <div class="labActions">${sample ? `<button id="labNext" class="solid">${step === 0 ? icon("Plus") + "Add the missing test" : step === 1 ? "Find the smallest set " + icon("ArrowRight") : icon("RotateCcw") + "Reset experiment"}</button>` : `<button id="labSubset" class="solid" ${picks.length && !(picks.length === ids.length && active.length === ids.length) ? "" : "disabled"}>${picks.length === ids.length && active.length === ids.length ? "All tests needed" : active.length === ids.length ? "Use minimum set" : "Restore all tests"}</button>`}
      <button id="labInspect" class="plain">${icon("CodeXml")}${focus && !pair ? "Inspect the new test" : "Inspect rollback"}</button></div>`;
    const toggle = (id: number) => {
      if (active.length === 1 && active[0] === id) return;
      active = active.includes(id)
        ? active.filter((i) => i !== id)
        : [...active, id].sort((a, b) => a - b);
      if (sample)
        chosen = hits.findIndex((set) => set.has(id) && set.size === 1);
      if (chosen < 0) chosen = 3;
      draw();
      document
        .querySelector<HTMLElement>(`[data-check="${id}"]`)
        ?.focus({ preventScroll: true });
    };
    $("labDetail")
      .querySelectorAll<HTMLButtonElement>("[data-check]")
      .forEach((b) => {
        const id = Number(b.dataset.check);
        b.disabled = active.length === 1 && active.includes(id);
        b.onclick = () => toggle(id);
      });
    if (sample)
      $("labNext").onclick = () => {
        switchTo((step + 1) % 3);
        $("labNext").focus({ preventScroll: true });
      };
    else
      $("labSubset").onclick = () => {
        active = active.length === ids.length ? picks : ids;
        draw();
      };
    $("labInspect").onclick = () =>
      open(
        "Rollback evidence",
        `<h3>${esc(row.file)}</h3><p>${info}</p>${focus ? `<h3>Our added regression test</h3><pre>${esc(testSource)}</pre><a class="plain" href="https://github.com/pallets/flask/commit/${r.head}" target="_blank" rel="noopener">See the Flask diff ${icon("ArrowUpRight", 14)}</a>` : ""}${fails.size ? `<h3>${plural(fails.size, "failing test")}</h3><pre>${[...fails].map((id) => esc(r.tests[id].filter(Boolean).join(" · "))).join("\n")}</pre>` : ""}`,
      );
    $("labDisclosure").textContent = sample
      ? "Controlled rollbacks · pytest ran in fresh clones · Cypher runs here"
      : "Local results · test selection updates here · no source uploaded";
  }
  $("labMethod").onclick = () =>
    open(
      "How Test lab works",
      `<p>The CLI runs the complete change twice and reverts each selected file to its merge-base version in fresh clones. Only stable JUnit results with matching tests count. Setup errors and inconsistent results stay inconclusive.</p>
  <h3>Live Relate query</h3><pre>${esc(query)}</pre>
  <p>Each edge records a test that passed on the complete change and failed twice on the rollback. The smallest set covers every detected rollback. It only describes these experiments.</p>
  ${step >= 0 ? `<h3>Flask · selected example</h3><p>We ran test_basic.py and test_templating.py, added our own test, then ran the two-test subset separately. The original Flask commit includes all four edits. We deliberately omitted each file in turn.</p><a class="plain" download href="${import.meta.env.BASE_URL}challenge/flask-${["original", "probe", "pair"][step]}.json">${icon("Download")} Download this run</a>` : ""}`,
    );
  $("customLab").onclick = () => {
    open(
      "Test your own change",
      `<p>Install RepoCortex with <code>cargo install --path . --locked</code> from the project root. In a trusted project, choose a test command that writes JUnit XML. This example uses pytest.</p>
    <pre>repocortex challenge --base origin/main --out lab.json -- python -m pytest --junitxml={junit}</pre><p>Each run executes code in a temporary clone with your account’s permissions. Use a disposable environment and external dependencies. The browser reads test names and paths locally.</p><h3>Remember the result</h3><p>To save evidence for future agent reviews, add these options before the command separator. Use an existing index that includes the commit.</p><pre>--remember repo.rl --suite unit</pre>
    <label class="source">${icon("Upload")}Open lab.json<input type="file" accept=".json" id="labFile"></label><p id="labError" role="alert"></p>`,
    );
    const input = $("labFile") as HTMLInputElement;
    input.onchange = async () => {
      const file = input.files?.[0],
        status = $("labError");
      if (!file) return;
      try {
        if (file.size > 8 * 1024 * 1024)
          throw Error("Use a report smaller than 8 MiB.");
        const r = JSON.parse(await file.text());
        if (signal.aborted || !input.isConnected) return;
        switchTo(-1, r);
        ($("dialog") as HTMLDialogElement).close();
      } catch (e) {
        status.textContent = String(e);
      }
    };
  };
  draw();
}
