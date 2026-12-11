import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import "./workspace.css";
import { agentInspector } from "./agent";
import {
  Engine,
  boot,
  type Review,
  type Candidate,
  type Entry,
  type Seed,
  PROOF_QUERY,
  WARNING_QUERY,
  CORRECT_QUERY,
} from "./engine";
import { incident, samplePR } from "./incident";
import { validate, openCase } from "./validation";
import { TestReports } from "./failures";
import { trace } from "./trace";
import { ImpactMap } from "./map";
import {
  $,
  base,
  date,
  esc,
  fileName,
  icon,
  num,
  plural,
  rank,
  short,
} from "./ui";

const main = $("main");
const dialog = $("dialog") as HTMLDialogElement;
const demo = "relate/relate/src/plan_node/mod.rs";
const hash = () => new URLSearchParams(location.hash.slice(1));
let engine: Engine, report: Review, map: ImpactMap | undefined;
let files: string[] = [],
  selected = 0,
  panel = "hidden",
  codeOnly = false,
  local = false;
let repo = "relatedb / relate",
  ms = 0;
let entryIndex = 0,
  filter = "all",
  revealed = false,
  guess = -1;
let caseController: AbortController | undefined;
let fieldRepo = "";
let results = new TestReports();
let fitMode = true;
let closeTrace: (() => void) | undefined;
function stopTrace() {
  closeTrace?.();
  closeTrace = undefined;
}
let guide = -1;
let alertTimer = 0;
const paths = () => engine.seed.snapshot.paths;
const fmt = (path: string) => `<code class="full">${esc(path)}</code>`;
function notify(s: string) {
  $("notice").textContent = s;
  clearTimeout(alertTimer);
  alertTimer = window.setTimeout(() => ($("notice").textContent = ""), 2800);
}
function open(title: string, body: string) {
  dialog.innerHTML = `<div class="modal-head"><h2 id="dialogTitle">${title}</h2><button data-act="close" aria-label="Close">${icon("X", 20)}</button></div><div class="modal-body">${body}</div>`;
  if (!dialog.open) dialog.showModal();
  dialog.scrollTop = 0;
}
function commit(sha: string) {
  const id = esc(sha.slice(0, 8));
  return (local && !fieldRepo) || !/^[0-9a-f]{7,40}$/.test(sha)
    ? `<code>${id}</code>`
    : `<a class="sha" target="_blank" rel="noopener noreferrer" href="https://github.com/${fieldRepo || "relatedb/relate"}/commit/${sha}">${id} ${icon("ArrowUpRight", 13)}</a>`;
}
function bindHeader() {
  $("repo").innerHTML = icon("GitBranch") + esc(repo) + icon("ChevronDown", 14);
  $("guide").setAttribute("aria-label", "Guided demo");
  $("guide").innerHTML = icon("Play", 14) + "Guided demo";
  $("reviewLink").innerHTML =
    icon("GitPullRequest") +
    "<span><span class=nav-long>Change </span>Review</span>";
  $("replayLink").innerHTML =
    icon("History") + "<span><span class=nav-long>Commit </span>Replay</span>";
  $("exploreLink").innerHTML =
    icon("Orbit") + "<span><span class=nav-long>Graph </span>Explorer</span>";
  $("labLink").setAttribute("href", "#witness");
  $("labLink").innerHTML = icon("Scan") + "Test lab";
  $("validationLink").innerHTML = icon("FlaskConical") + "Validation";
  $("about").innerHTML = icon("CircleHelp", 14) + "How it works";
  $("counts").textContent =
    `${plural(paths().length, "file")}  ·  ${plural(engine.seed.snapshot.commits.length, "commit")} with indexed files  ·  ${plural(engine.seed.lessons.length + engine.notes.length, "lesson")}`;
}
function activeNav(replay: boolean) {
  $("labLink").classList.remove("current");
  $("validationLink").classList.remove("current");
  $("reviewLink").classList.toggle("current", !replay);
  $("replayLink").classList.toggle("current", replay);
  document.title =
    "RepoCortex · " + (replay ? "Commit replay" : "Change review");
  $("engine").innerHTML =
    `<i></i>Relate WASM <span>/</span> Rust ranker <span>·</span> ${ms.toFixed(1)} ms`;
}
function setRoute(view: string) {
  const q = new URLSearchParams();
  if (!local) {
    if (view === "review") {
      for (const f of files) q.append("file", f);
      if (codeOnly) q.set("code", "1");
      if (panel !== "hidden") q.set("tab", panel);
      if (selected) q.set("pick", String(selected));
    } else q.set("trial", String(entryIndex + 1));
  }
  const suffix = q.size ? "&" + q : "";
  history.replaceState(null, "", "#" + view + suffix);
}
function route() {
  if (!engine) return;
  dialog.close();
  main.scrollTop = 0;
  guide = -1;
  const q = hash();
  caseController?.abort();
  const witness = q.has("witness");
  if (q.has("lab") || witness) {
    stopTrace();
    map?.destroy();
    map = undefined;
    bindHeader();
    caseController = new AbortController();
    const { signal } = caseController;
    main.className = "testLab";
    main.innerHTML =
      '<div class="load" role="status">Opening test results…</div>';
    document.title = "RepoCortex · Test lab";
    for (const link of document.querySelectorAll("nav a"))
      link.classList.toggle("current", link.id === "labLink");
    const load = witness
      ? import("./discovery").then((mod) => mod.discovery)
      : import("./challenge").then((mod) => mod.challenge);
    void load
      .then((show) => {
        if (!signal.aborted) return show(main, open, signal);
      })
      .catch((e) => {
        if (!signal.aborted)
          main.innerHTML =
            '<div class="load" role="alert">' +
            esc(String(e)) +
            '<a href="#review">Open change review</a></div>';
      });
    return;
  }
  if (q.has("proof")) {
    stopTrace();
    map?.destroy();
    map = undefined;
    caseController = new AbortController();
    const { signal } = caseController;
    main.className = "proof";
    main.innerHTML =
      '<div class="load" role="status">Running the Ky test…</div>';
    document.title = "RepoCortex · Run a failing test";
    for (const link of document.querySelectorAll("nav a"))
      link.classList.remove("current");
    $("repo").innerHTML =
      icon("GitBranch") + "sindresorhus / ky" + icon("ChevronDown", 14);
    void import("./proof")
      .then((mod) => {
        if (!signal.aborted) return mod.proof(main, open, signal);
      })
      .catch((e) => {
        if (!signal.aborted)
          main.innerHTML =
            '<div class="load" role="alert">' +
            esc(String(e)) +
            '<a href="#review">Return to review</a></div>';
      });
    return;
  }
  bindHeader();
  if (q.has("incident")) {
    stopTrace();
    map?.destroy();
    map = undefined;
    caseController = new AbortController();
    const { signal } = caseController;
    document.title = "RepoCortex · 27 hours later";
    for (const link of document.querySelectorAll("nav a"))
      link.classList.remove("current");
    void incident(main, open, signal).catch((e) => {
      if (!signal.aborted)
        main.innerHTML =
          '<div class="load" role="alert">' +
          esc(String(e)) +
          '<a href="#review">Return to review</a></div>';
    });
    return;
  }
  if (q.has("validation")) {
    stopTrace();
    map?.destroy();
    map = undefined;
    for (const link of document.querySelectorAll("nav a"))
      link.classList.toggle("current", link.id === "validationLink");
    document.title = "RepoCortex · Cross-project validation";
    $("engine").innerHTML =
      "<i></i> Rust ranker <span>/</span> Historical graphs";
    $("counts").textContent = "8 projects · 240 parent graphs · 982 trials";
    void validate(main);
    return;
  }
  if (q.has("replay")) {
    const i = Number(q.get("trial")) - 1;
    if (i >= 0 && engine.seed.trials[i]) entryIndex = i;
    filter = "all";
    revealed = false;
    guess = -1;
    replay();
  } else {
    const incoming = q.getAll("file").filter((p) => paths().includes(p));
    if (incoming.length && !local) files = [...new Set(incoming)];
    panel = ["ranked", "tests", "memory"].includes(q.get("tab") ?? "")
      ? q.get("tab")!
      : "hidden";
    selected = Number(q.get("pick")) || 0;
    codeOnly = q.has("code");
    review();
    if (q.has("agent"))
      inspectAgent(q.get("target") ?? "", q.get("agent") ?? "hook");
  }
}
function updateFiles(next: string[]) {
  if (matchMedia("(max-width:960px)").matches) window.scrollTo(0, 0);
  if (!next.length) {
    search(true);
    return;
  }
  files = [...new Set(next)];
  panel = "hidden";
  selected = 0;
  codeOnly = false;
  dialog.close();
  review();
}
function inspectAgent(path: string, initial: string) {
  stopTrace();
  agentInspector({
    engine,
    path: paths().includes(path) ? path : files[0],
    initial,
    open,
    commit,
    bundled: !local,
    save: () => download(true),
    refresh() {
      bindHeader();
      review();
    },
  });
}
function review() {
  stopTrace();
  map?.destroy();
  const start = performance.now();
  report = engine.review(files);
  ms = performance.now() - start;
  if (!report.hidden_partners.length && panel === "hidden") panel = "ranked";
  if (!report.hidden_partners[selected]) selected = 0;
  activeNav(false);
  main.className = "workspace";
  main.innerHTML = `<section class="visual" aria-labelledby="maptitle">
    <div class="maphead">
      <div><h1 id="maptitle">Impact map</h1><p>Find files your change might be missing.</p></div>
      <div class="mapControls"><button data-act="agent" class="solid" id="agentButton" aria-label="Agent inspector">${icon("Terminal", 16)}<span>Agent<span> inspector</span></span></button><div class="toggle"><button data-act="code" aria-pressed="${codeOnly}">Code only</button><button data-act="git" aria-pressed="${!codeOnly}">${icon("GitBranch", 14)}With Git</button></div></div>
    </div>
    <div class="changes">${engine.seed.meta.range ? `<button class="branch" data-act="range">${icon("GitPullRequest")}PR · ${plural(engine.seed.meta.range.impacts.length, "declaration")}</button>` : ""}${files.map((f, i) => `<span class="chip"><button data-act="replace" data-i="${i}">${icon("FileCode2", 15)}${fileName(f)}</button>${files.length > 1 ? `<button data-remove="${i}" aria-label="Remove ${esc(f)}">${icon("X", 14)}</button>` : ""}</span>`).join("")}
    <button class="add" data-act="search">${icon("Plus", 15)}Add file</button>
    ${!local && files.length === 1 && files[0] === demo ? `<a class="rewind" href="#incident">${icon("History", 14)}Rewind 27 hours</a><a class="liveProof" href="#proof">${icon("Play", 14)} Run a failing test</a>` : ""}
    ${!local && (files.length > 1 || files[0] !== demo) ? `<button data-act="reset" class="reset">${icon("RotateCcw", 14)}Reset</button>` : ""}</div>
    <div id="map">
      <svg role="img" aria-label="Impact graph. Blue files are linked by imports or calls. Orange files changed together without a code link. Select a file in the review list for details."></svg>
      ${!local && files.length === 1 && files[0] === demo ? `<button class="agentReplay" data-act="agent" data-view="trial">${icon("Play", 14)}<span>Replay agent test</span><small>PR #1400</small></button>` : ""}
      <div class="maptools"><button data-act="minus" aria-label="Zoom out">${icon("Minus")}</button><span class="zoom">100%</span><button data-act="plus" aria-label="Zoom in">${icon("Plus")}</button><button data-act="fit" aria-label="Fit map">${icon("Scan")}</button></div>
    </div>
    <div id="trace" hidden></div>
    <div class="legend"><span><i></i>Changed</span><span><i></i>Code link</span><span><i></i>Hidden link</span><button data-act="neighbors">View files ${icon("ChevronRight", 14)}</button></div>
    <div id="coach"></div>
  </section>
  <aside aria-label="Change review"><div id="summary" aria-live="polite"></div><div id="tabs"></div><div id="list"></div><div class="export"><button class="outline" data-act="export">${icon("Download")}Export review</button><button class="solid" data-act="copy">${icon("Copy")}Copy for agent</button></div></aside>`;
  map = new ImpactMap(
    $("map"),
    engine.seed.snapshot,
    report,
    report.hidden_partners[selected]?.file ?? "",
    codeOnly,
  );
  inspector();
  coach();
}
function links() {
  return report.hidden_partners;
}
function inspector() {
  stopTrace();
  const n = links().length;
  const verdict = results.needsReview
    ? "Test results need review"
    : codeOnly
      ? "Viewing code only"
      : report.verdict === "REVIEW"
        ? "Review suggested"
        : report.verdict === "CHECK"
          ? "Check partners"
          : "No strong alerts";
  $("summary").innerHTML =
    `<div class="eyebrow ${report.verdict === "OK" && !results.needsReview ? "ok" : ""}">${icon("CircleDot", 14)}${verdict}</div>
    <h2>${codeOnly ? "Code links" : plural(n, "hidden link")}</h2>
    <p>${codeOnly ? `${plural(report.direct_dependents, "file")} directly import your change. Switch on Git to check for missing partners.` : n ? "These files changed together in Git, yet no import or call connects them to your edit." : "No strong Git-only pairs found. Check the ranking and suggested tests before committing."}</p>`;
  $("tabs").innerHTML = [
    ["hidden", "Hidden", n],
    ["ranked", "Ranked", ""],
    ["tests", "Tests", report.test_plan.tests.length],
    ["memory", "Memory", report.warnings.length],
  ]
    .map(
      ([id, label, count]) =>
        `<button data-tab="${id}" aria-pressed="${panel === id}">${label}${count !== "" ? ` <small>${count}</small>` : ""}</button>`,
    )
    .join("");
  let content = "";
  if (panel === "hidden") {
    if (codeOnly)
      content = `<div class="empty">${icon("Link2Off", 32)}<h3>Git history is off</h3><p>The map shows imports and calls. Ranked results and exports still include history.</p><button class="solid" data-act="git">Reveal ${plural(n, "hidden link")}${icon("ArrowRight")}</button></div>`;
    else if (!n)
      content = '<p class="quiet">No hidden links for this change.</p>';
    else {
      const pick = links()[selected];
      content =
        `<div class="partners">${links()
          .map(
            (c, i) => `
        <button class="partner-row" data-pick="${i}" aria-pressed="${selected === i}"><span>${icon("FileCode2", 17)}${fileName(c.file)}</span><span class="meter"><i style="width:${(100 * c.commits) / Math.max(...links().map((l) => l.commits))}%"></i></span><b>${c.commits}×</b>${icon("ChevronRight", 15)}</button>`,
          )
          .join("")}</div>` + detail(pick);
    }
  } else if (panel === "ranked") {
    const fit = report.local;
    const active = fitMode && fit.fitted;
    content = `<div class="fit-toggle toggle"><button data-act="localRank" aria-pressed="${active}" ${fit.fitted ? "" : "disabled"}>Local fit</button><button data-act="oldRank" aria-pressed="${!active}">Original</button></div>`;
    if (active) {
      content +=
        `<p class="quiet">Learned from ${plural(fit.samples, "example")} across ${plural(fit.commits, "earlier commit")}. Compare the original rank and strongest local signals.</p>` +
        fit.top
          .map(
            (t, i) =>
              `<button class="rankrow local-row" data-local-rank="${i}"><b>#${i + 1}</b><span>${fileName(t.file)}<small>${esc(t.drivers.join(" · ") || "Original model signals")}</small></span><em>was #${t.rank}</em>${icon("ChevronRight", 14)}</button>`,
          )
          .join("");
      if (!fit.top.length)
        content += '<p class="quiet">No ranked candidates for this change.</p>';
    } else {
      if (!fit.fitted)
        content +=
          '<p class="quiet">Fewer than 12 usable examples. Using the original model.</p>';
      const rows = [...report.likely_missing].sort((a, b) => a.rank - b.rank);
      content +=
        `<p class="quiet">${num(report.candidates_scored)} candidates scored by 200 trees. Showing the top ${rows.length} with Git history.</p>` +
        rows
          .map(
            (c, i) =>
              `<button class="rankrow" data-rank="${i}"><b>#${c.rank}</b><span>${fileName(c.file)}<small>${esc(c.why.join(" · ") || "Path and activity signals")}</small></span>${icon("ChevronRight")}</button>`,
          )
          .join("");
    }
  } else if (panel === "tests") {
    const plan = report.test_plan;
    content =
      results.panel(engine, report) +
      (plan.observations ?? [])
        .map(
          (o) =>
            `<section class="note"><div class="eyebrow">Recorded · ${esc(o.kind)} · ${commit(o.sha)}</div><h3>${fileName(o.file)}</h3><p>${esc(o.summary)}</p>${o.test ? fmt(o.test) : ""}</section>`,
        )
        .join("") +
      `<p class="quiet">Tests selected to reach the most changed files in five picks or fewer. Graph links suggest what to run. They don’t measure test coverage.</p>` +
      plan.tests
        .map(
          (t) =>
            `<section class="note"><h3>${icon("FlaskConical")}${fileName(t.file)}</h3>${fmt(t.file)}${t.links.map((l) => `<p>${esc(short(l.file))} · ${esc(l.via.join(", "))}${l.count ? " · " + plural(l.count, "joint commit") : ""}</p>`).join("")}</section>`,
        )
        .join("") +
      (plan.unmatched.length
        ? `<div class="note"><h3>Needs manual testing</h3>${plan.unmatched.map(fmt).join("")}</div>`
        : "") +
      (!plan.tests.length && !plan.unmatched.length
        ? '<p class="quiet">Only test files selected.</p>'
        : "");
  } else {
    content =
      report.warnings
        .map(
          (w) =>
            `<section class="note"><div class="eyebrow">${esc(w.severity)} · ${w.source === "reviewer" ? "Your lesson" : w.source === "seed" ? "Demo lesson" : w.source === "witness" ? "Generated test" : w.source === "challenge" ? "Test lab" : w.source === "git-mined" ? "Mined from Git" : "Agent lesson"}</div>${fmt(w.file)}<p>${esc(w.summary)}</p>${(w.commits ?? []).map(commit).join(" ")}${w.source === "reviewer" ? `<button class="plain" data-act="learn" data-path="${esc(w.file)}">History &amp; corrections ${icon("History")}</button>` : ""}</section>`,
        )
        .join("") ||
      '<p class="quiet">No active lessons for this change and the partners on its watch list.</p>';
    content =
      `<div class="memory-actions"><button class="outline" data-act="learn">${icon("Plus")}Record lesson</button>${engine.notes.length ? `<button class="plain" data-act="snapshot">${icon("Download")}Save snapshot</button>` : ""}</div>` +
      content;
    if (engine.notes.length)
      content +=
        '<button class="plain" data-act="erase">Clear my lessons</button>';
    content +=
      '<button class="plain" data-act="query">Inspect Cypher ' +
      icon("CodeXml") +
      "</button>";
  }
  $("list").innerHTML = content;
  if (panel === "tests")
    results.bind(
      engine,
      report,
      () => {
        inspector();
        $("loadJUnit").focus();
      },
      commit,
      open,
    );
  setRoute("review");
  map?.select(links()[selected]?.file || "", codeOnly);
}
function detail(c: Candidate) {
  const pair = c.evidence[0];
  const warning = report.warnings.find((w) => w.file === c.file);
  return `<section class="detail"><h3>${esc(short(c.file))}</h3>${fmt(c.file)}
    <div class="facts"><div><b>${c.commits}</b>Joint commits</div><div><b>${c.import_links + c.call_links}</b>Code links</div><div><b>${rank(c.rank)}</b>Model rank</div></div>
    <p>${pair && files.length > 1 ? `Most joint commits with <strong>${esc(short(pair.file))}</strong>. ` : ""}Without Git history, this file ${c.without_history_rank ? "ranks " + rank(c.without_history_rank) : "drops out of the ranking"}.</p>
    ${warning ? `<button class="warn" data-tab="memory">${icon("BookOpen", 15)}${warning.source === "reviewer" ? "Your lesson" : warning.source === "seed" ? "Demo lesson" : warning.source === "witness" ? "Generated test" : warning.source === "challenge" ? "Test lab" : warning.source === "git-mined" ? "Git lesson" : "Agent lesson"} · ${esc(warning.severity)} priority ${icon("ChevronRight", 15)}</button>` : ""}
    ${pair?.count ? `<button class="traceLink plain" data-act="trace">${icon("History", 15)}Trace ${plural(pair.count, "joint commit")} on map ${icon("ArrowRight", 14)}</button>` : ""}
    <div class="actions"><button data-act="agent" data-path="${esc(c.file)}" aria-label="Inspect agent hook for ${esc(c.file)}">${icon("Terminal", 16)}Hook</button><button data-evidence="${paths().indexOf(c.file)}">${icon("GitCommitHorizontal", 17)}Evidence</button><button data-add="${paths().indexOf(c.file)}">${icon("Plus")}Add to change</button></div></section>`;
}
function evidence(c: Candidate, fitRank?: number) {
  const picked = paths().indexOf(c.file);
  const groups = c.evidence
    .map((pair) => {
      const rows = engine.evidence(pair.file, c.file);
      return `<h3>${esc(short(pair.file))} → ${esc(short(c.file))}</h3><p>${plural(rows.length, "joint commit")} · ${esc(pair.via.join(" + "))}</p>${rows.map((r) => `<div class="revision"><div>${commit(r.sha)} <time>${date(r.date)}</time></div>${r.message ? `<p>${esc(r.message)}</p>` : ""}</div>`).join("")}`;
    })
    .join("");
  open(
    "Review evidence",
    `${fmt(c.file)}<div class="actions"><button class="solid" data-add="${picked}">${icon("Plus")}Add to change</button><button data-act="query">${icon("CodeXml")}View Cypher</button></div>
    ${fitRank ? `<p>Model rank <strong>#${c.rank}</strong> before fitting · <strong>#${fitRank}</strong> after learning from ${report.local.samples} earlier examples. The largest positive local terms are shown in Ranked.</p>` : `<p>Model rank <strong>${rank(c.rank)}</strong> with Git · <strong>${rank(c.without_history_rank)}</strong> without Git. This reruns the same ranker with an empty history.</p>`}
    ${groups || "<p>No direct links. The model also considers paths, recency and two-hop relationships.</p>"}`,
  );
}
function search(replace = false, index = 0) {
  open(
    replace ? "Replace changed file" : "Add changed files",
    `<label class="input">${icon("Search", 18)}<input id="search" name="file" placeholder="Search ${num(paths().length)} paths…" autocomplete="off" spellcheck="false"></label>
    <div id="options"></div>
    <details><summary>Paste file paths from git diff</summary><p>One repository-relative path per line. Only indexed files can be reviewed.</p><textarea id="batch" rows="4" aria-label="Changed file paths" placeholder="src/lib.rs…" spellcheck="false"></textarea><p id="mismatch" role="status"></p><button class="solid" data-act="batch">Review these files</button></details>`,
  );
  const input = $("search") as HTMLInputElement;
  function fill() {
    const q = input.value.trim().toLowerCase();
    const hits = paths()
      .map((path, id) => ({ path, id }))
      .filter(
        ({ path }) => path.toLowerCase().includes(q) && !files.includes(path),
      );
    if (q)
      hits.sort(
        (a, b) =>
          Number(!base(a.path).toLowerCase().startsWith(q)) -
            Number(!base(b.path).toLowerCase().startsWith(q)) ||
          a.path.length - b.path.length,
      );
    $("options").innerHTML =
      hits
        .slice(0, 50)
        .map(
          ({ path, id }) =>
            `<button data-add="${id}" ${replace ? 'data-replace="' + index + '"' : ""}>${icon("FileCode2")}${fmt(path)}</button>`,
        )
        .join("") || "<p>No matching files. Try a shorter path.</p>";
  }
  input.oninput = fill;
  input.onkeydown = (e) => {
    if (e.key === "Enter") $("options").querySelector("button")?.click();
  };
  fill();
  input.focus();
}
function learn(path?: string) {
  const choices = [...new Set([...files, ...report.watch])];
  open(
    "Review memory",
    `<form id="lessonForm">
    <label>File<select id="lessonFile">${choices.map((p) => `<option ${p === path ? "selected" : ""} value="${esc(p)}">${esc(p)}</option>`).join("")}</select></label>
    <label>Priority<select id="priority"><option value="medium">Medium</option><option value="high">High · flag for review</option><option value="low">Low</option></select></label>
    <label>What should the next reviewer check?<textarea rows="4" maxlength="800" id="lessonText" required placeholder="Check the decoder when changing a plan field."></textarea></label>
    <p>${engine.storage ? "Saved in this browser for the bundled project." : "Kept in this tab. Save a snapshot to reopen your lessons later."} Each file has one active reviewer lesson. Corrections keep the original in history.</p>
    <button class="solid" id="record" type="submit"></button>
    <p role="alert" id="noteError"></p><div id="timeline"></div>
  </form>`,
  );
  const select = $("lessonFile") as HTMLSelectElement;
  const text = $("lessonText") as HTMLTextAreaElement;
  const priority = $("priority") as HTMLSelectElement;
  const edit = () => {
    const file = select.value;
    const last =
      [...engine.notes].reverse().find((n) => n.file === file) ??
      engine.seed.lessons.find(
        (l) => l.file === file && l.slot === "review.followup" && !l.closedAt,
      );
    text.value = last?.summary ?? "";
    priority.value = last?.severity ?? "medium";
    $("record").textContent = last ? "Save correction" : "Record lesson";
    $("timeline").innerHTML = engine
      .timeline(file)
      .map(
        (n) =>
          `<div class="note"><div class="eyebrow ${n.closed ? "" : "ok"}">${n.closed ? "Superseded" : "Active"} · ${esc(new Date(n.at).toLocaleString())}</div><p>${esc(n.summary)}</p></div>`,
      )
      .join("");
  };
  select.onchange = edit;
  edit();
  text.focus();
  $("lessonForm").onsubmit = (e) => {
    e.preventDefault();
    if (!text.value.trim()) {
      $("noteError").textContent = "Write a lesson first.";
      return;
    }
    try {
      engine.remember(select.value, text.value, priority.value);
      dialog.close();
      panel = "memory";
      codeOnly = false;
      bindHeader();
      review();
      notify(
        engine.storage
          ? "Lesson saved on this device"
          : "Lesson saved for this tab",
      );
    } catch (err) {
      $("noteError").textContent = String(err);
    }
  };
}
function rangeInfo() {
  const range = engine.seed.meta.range!;
  open(
    "Pull request",
    `<div class="eyebrow ok">Merge base ${esc(range.base.slice(0, 8))} → ${esc(range.head.slice(0, 8))}</div>
 <p>${plural(range.impacts.length, "edited declaration")} with resolved calls. The index found ${range.impacts.flatMap((s) => s.callers).filter((a) => !a.included).length} caller links outside this diff. Line numbers refer to the base. A caller may still be compatible.</p>
 ${engine.seed.meta.skipped?.length ? `<details><summary>${engine.seed.meta.skipped.length} paths outside the base index</summary>${engine.seed.meta.skipped.map(fmt).join("")}</details>` : ""}
 ${range.impacts.map((s) => `<section class="note"><h3>${esc(s.name)}</h3>${fmt(s.file + " · L" + s.line)}${s.callers.map((a) => `<p>${esc(a.name)} · ${a.included ? "In original diff" : "Outside original diff"}</p>${fmt(a.file + " · L" + a.line)}${!files.includes(a.file) && paths().includes(a.file) ? `<button class="plain" data-add="${paths().indexOf(a.file)}">${icon("Plus")}Add caller to review</button>` : ""}`).join("")}</section>`).join("") || "<p>No calls resolved to edited declaration lines.</p>"}
 <button class="outline" data-act="original">Restore original changes</button>`,
  );
}

function markdown() {
  const rows = [
    ...links(),
    ...report.likely_missing.filter((c) => !c.hidden).slice(0, 5),
  ];
  return [
    "# RepoCortex review · " +
      (results.needsReview ? "REVIEW" : report.verdict),
    "",
    ...(engine.seed.meta.range
      ? [
          "Original pull request · " +
            engine.seed.meta.range.base +
            " → " +
            engine.seed.meta.range.head,
          ...engine.seed.meta.range.impacts.flatMap((s) =>
            s.callers.map(
              (a) =>
                "- " +
                s.name +
                " in " +
                s.file +
                " L" +
                s.line +
                " ← " +
                a.name +
                " in " +
                a.file +
                " L" +
                a.line +
                (a.included ? " · in original diff" : " · check caller"),
            ),
          ),
          "",
        ]
      : []),
    ...(engine.seed.meta.skipped ?? []).map(
      (p) => "Outside the original index · " + p,
    ),
    "Changed files",
    ...files.map((p) => "- " + p),
    "",
    ...(report.local.fitted
      ? [
          "Repository fit · " + report.local.samples + " training examples",
          ...report.local.top.map(
            (t, i) =>
              i +
              1 +
              ". " +
              t.file +
              " · original #" +
              t.rank +
              " · " +
              t.drivers.join(", "),
          ),
          "",
        ]
      : []),
    "Check these partners before committing. Verify each suggestion against the diff.",
    ...rows.map(
      (c) =>
        "- [ ] " +
        c.file +
        " · " +
        rank(c.rank) +
        (c.hidden ? " · hidden link" : "") +
        " · " +
        c.why.join(", ") +
        c.evidence
          .map(
            (l) =>
              "\n  - " +
              l.file +
              " · " +
              l.via.join(" + ") +
              " · " +
              l.recent_commits.join(", "),
          )
          .join(""),
    ),
    "",
    ...results.lines(engine, report),
    "Suggested tests (inferred from graph links)",
    ...report.test_plan.tests.map(
      (t) =>
        "- [ ] " +
        t.file +
        " → " +
        t.links.map((l) => l.file + " (" + l.via.join(", ") + ")").join(", "),
    ),
    ...report.test_plan.unmatched.map((p) => "- [ ] Manual check · " + p),
    "",
    "Active lessons",
    ...report.warnings.map(
      (w) => "- " + w.file + " [" + w.source + "] " + w.summary,
    ),
    "",
    "Full model with Git · " +
      num(report.candidates_scored) +
      " candidates · " +
      num(report.direct_dependents) +
      " direct dependents",
  ].join("\n");
}
function download(snapshot = false) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(
    new Blob(
      [
        snapshot
          ? JSON.stringify({
              ...engine.seed,
              notes: engine.notes,
              meta: { ...engine.seed.meta, changed: files },
            })
          : markdown(),
      ],
      { type: snapshot ? "application/json" : "text/markdown" },
    ),
  );
  a.download = snapshot ? "review-with-lessons.json" : "repocortex-review.md";
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 5000);
  notify(
    snapshot
      ? "Snapshot includes lesson history. Keep it private."
      : "Review exported",
  );
}
async function copy() {
  try {
    await navigator.clipboard.writeText(markdown());
    notify("Review copied for your agent");
  } catch {
    open(
      "Copy review",
      '<textarea id="manual" aria-label="Review text" rows="12" readonly></textarea>',
    );
    const field = $("manual") as HTMLTextAreaElement;
    field.value = markdown();
    field.select();
  }
}
function matches(t: Entry) {
  return (
    filter === "all" ||
    (filter === "wins" ? t[2] && t[2] <= 5 && !t[3] : !t[2] || t[2] > 5)
  );
}
function replay() {
  stopTrace();
  map?.destroy();
  map = undefined;
  const trials = engine.seed.trials;
  main.className = "replay";
  if (!trials.length) {
    ms = 0;
    activeNav(true);
    main.innerHTML =
      '<div class="load">No commits with 2–40 indexed files to replay.<a href="#review">Return to review</a></div>';
    return;
  }
  const start = performance.now();
  const t = engine.replay(trials[entryIndex]);
  ms = performance.now() - start;
  activeNav(true);
  setRoute("replay");
  const metric = (col: 2 | 3) =>
    (100 * trials.filter((r) => r[col] && r[col]! <= 5).length) / trials.length;
  const numbers = [metric(2), metric(3)];
  const hits = trials.filter(matches).length;
  const ok = t.rank && t.rank <= 5;
  const consistent =
    t.rank === trials[entryIndex][2] &&
    t.imports_rank === trials[entryIndex][3];
  main.innerHTML = `<div class="bench">
    <section class="game">
      <div class="eyebrow ok">${icon("History")}Commit replay · Trial ${entryIndex + 1} of ${trials.length}</div>
      <h1>Which file is missing?</h1>
      <p>We hid one file from a real commit. Pick a prediction or reveal the answer.</p>
      <div class="given"><div class="eyebrow">Known changes · ${t.given.length}</div>${t.given.map(fmt).join("")}</div>
      <div class="subhead"><h3>RepoCortex predictions</h3><span>${num(t.earlier)} earlier commits</span></div>
      <div class="choices">${
        t.top
          .map(
            (
              g,
              i,
            ) => `<button data-guess="${i}" ${revealed ? "disabled" : ""} class="${revealed && g.file === t.answer ? "correct" : i === guess ? "wrong" : ""}">
        <b>0${i + 1}</b><span>${fmt(g.file)}<small>${esc(g.why.join(" · ") || "Path and activity signals")}</small></span>${icon(revealed && g.file === t.answer ? "Check" : "ChevronRight")}</button>`,
          )
          .join("") || "<p>No candidate found.</p>"
      }</div>
      ${
        revealed
          ? `<section class="answer" role="status"><div class="eyebrow ${ok ? "ok" : ""}">${guess >= 0 ? (t.top[guess].file === t.answer ? "You found it" : "Your pick missed") + " · " : ""}${ok ? "Top-five hit" : "Top-five miss"} · ${commit(t.sha)}</div>${fmt(t.answer)}
        <p>RepoCortex <b>${rank(t.rank)}</b> · Imports only <b>${rank(t.imports_rank)}</b>.${!t.existing ? " This file had no prior commit in the index." : ""}</p>
        ${consistent ? "" : "<strong>Recomputed rank differs from the export.</strong>"}</section>`
          : ""
      }
      <div class="actions"><button class="solid" data-act="${revealed ? "next" : "reveal"}">${revealed ? "Next trial" : "Reveal answer"}${icon("ArrowRight")}</button><button data-act="random">${icon("Shuffle")}Random trial</button><button data-act="select">Browse trials</button></div>
    </section>
    <section class="benchmark"><div class="eyebrow">Top-five recall</div>
      <h2>${numbers[0].toFixed(1)}<small>%</small></h2>
      <p>How often the hidden file appears in the first five suggestions.</p>
      ${numbers.map((v, i) => `<div class="bar"><div>${i ? "Imports only" : "RepoCortex"}<b>${v.toFixed(1)}%</b></div><span><i style="width:${v}%"></i></span></div>`).join("")}
      <p>${plural(trials.length, "trial")} across the newest ${new Set(trials.map((t) => t[0])).size} eligible commits. ${local ? "Using the frozen Relate model." : "Fitted on 240 older commits. This replay uses today’s code graph."}</p>
      <a class="plain" href="#validation">Check eight other projects ${icon("ArrowRight", 14)}</a><div class="eyebrow">Filter trials</div>
      <div class="filters">${[
        ["all", "All trials"],
        ["wins", "Hits without imports"],
        ["miss", "Top-five misses"],
      ]
        .map(
          ([key, label]) =>
            `<button data-filter="${key}" aria-pressed="${filter === key}">${label}</button>`,
        )
        .join("")}</div>
      <div class="matrix" role="group" aria-label="Trial outcomes. Use Browse trials to select by number.">${trials.map((r, i) => `<button tabindex="-1" data-trial="${i}" ${matches(r) ? "" : "disabled"} aria-label="Trial ${i + 1}" class="${r[2] && r[2] <= 5 ? "hit" : ""} ${i === entryIndex ? "here" : ""}"></button>`).join("")}</div>
      <p class="caption">${hits} trials in filter · Mint marks a top-five hit.</p>
      <details><summary>How the replay works</summary><p>Each prediction is recomputed by the Rust model in this tab. Git signals stop before the commit. Imports, calls and path vocabulary use the current snapshot, so this measures historical reconstruction with partial hindsight. Each trial hides one indexed file from a 2–40 file commit. Model order here precedes the review’s hidden-link priority.</p></details>
    </section>
  </div>`;
}
function trial(i: number) {
  entryIndex = i;
  revealed = false;
  guess = -1;
  dialog.close();
  replay();
  main.scrollTop = 0;
  window.scrollTo(0, 0);
}
function browse() {
  open(
    "Choose a trial",
    '<label class="input">' +
      icon("Search") +
      '<input id="find" autocomplete="off" aria-label="Find trial by number or commit" placeholder="Trial number or commit SHA…"></label><div id="trials"></div>',
  );
  const input = $("find") as HTMLInputElement;
  function draw() {
    const q = input.value.toLowerCase().trim();
    $("trials").innerHTML =
      engine.seed.trials
        .map((t, i) => {
          const sha = engine.seed.snapshot.commits[t[0]][0];
          return matches(t) && (!q || sha.startsWith(q) || String(i + 1) === q)
            ? `<button data-trial="${i}">Trial ${i + 1} <code>${esc(sha.slice(0, 8))}</code>${icon("ChevronRight")}</button>`
            : "";
        })
        .join("") || "<p>No trial matches your search and filter.</p>";
  }
  draw();
  input.oninput = draw;
}
function coach() {
  if (guide < 0 || !$("coach")) return;
  const steps = [
    [
      "Start with code alone",
      "An agent is editing the query plan. Imports and calls show plenty of neighbours. What did they miss?",
      "Add Git history",
    ],
    [
      "Five hidden links",
      "The decoder changed alongside this file 13 times. Without history the ranker never considers it.",
      "See the lesson",
    ],
    [
      "Remember a real fix",
      "Look for the Git lesson. A later fix touched the missing partner 27 hours after the first change.",
      "Test the ranker",
    ],
  ];
  const [title, body, next] = steps[guide];
  $("coach").innerHTML =
    `<div class="guidebox" role="status"><button class="close" aria-label="Close guide" data-act="end">${icon("X")}</button><div class="eyebrow ok">Guided demo · ${guide + 1} / 3</div><h3>${title}</h3><p>${body}</p><button class="solid" data-act="step">${next}${icon("ArrowRight")}</button></div>`;
}
function start(seed: Engine, name?: string) {
  engine?.close();
  caseController?.abort();
  results = new TestReports();
  engine = seed;
  local = !!name;
  fieldRepo = "";
  repo = name || "relatedb / relate";
  const diff =
    engine.seed.meta.changed?.filter((p) => paths().includes(p)) ?? [];
  files = local
    ? diff.length
      ? diff
      : [paths().find((p) => p === engine.seed.files?.[0]?.path) ?? paths()[0]]
    : [demo];
  entryIndex = Math.max(
    0,
    engine.seed.trials.findIndex(
      ([i, , r, k]) =>
        r === 1 && !k && engine.seed.snapshot.commits[i][1].length <= 4,
    ),
  );
  bindHeader();
  route();
  document.body.classList.add("ready");
}
function openRepo() {
  open(
    "Open a repository",
    `<h3>Review your own project</h3>
    <p>From a local checkout of RepoCortex, create a snapshot. The browser reads it on this device. Paths, commit subjects and lessons are included, so keep private exports local.</p>
    <pre>cargo install --path . --locked
cd /path/to/your/repo
repocortex snapshot --out review.json</pre>
    <details><summary>Review an entire pull request</summary><p>Use the committed branch and its merge base. This includes callers of edited declarations.</p><pre>repocortex pr --base origin/main --head HEAD --snapshot pr.json</pre><a class="plain" href="./?pr=382#review" target="_blank" rel="noopener">Try Relate PR #382 ${icon("ArrowUpRight", 14)}</a></details>
    <label class="source">${icon("Upload")}Open review.json<input type="file" accept=".json" id="upload"></label><p id="importError" role="alert"></p>
    <p>Custom snapshots support change review and replay. Graph explorer and the guided demo use the bundled Relate project.</p><a class="plain" href="./#review">Open relatedb / relate ${icon("ArrowRight")}</a>`,
  );
  const input = $("upload") as HTMLInputElement;
  input.onchange = async () => {
    const f = input.files?.[0];
    if (!f) return;
    const status = $("importError");
    try {
      status.textContent = "Opening snapshot…";
      const seed = JSON.parse(await f.text()) as Seed;
      const next = new Engine(seed);
      history.replaceState(null, "", "#review");
      if (location.search)
        history.replaceState(null, "", location.pathname + "#review");
      start(next, f.name);
      const skipped = seed.meta.skipped ?? [];
      if (skipped.length || !seed.meta.changed?.length) {
        open(
          "Local snapshot opened",
          `<p>${seed.meta.changed?.length ? plural(seed.meta.changed.length, "indexed change") + " selected." : "No tracked, indexed changes found. Showing a sample file. Choose a file to replace it."}</p>${skipped.length ? `<h3>Outside this index</h3>${skipped.map(fmt).join("")}` : ""}<button class="solid" data-act="close">View review</button>`,
        );
      } else notify("Local snapshot opened");
    } catch (e) {
      status.textContent = "Could not open snapshot. " + String(e);
    }
  };
}
function about() {
  const full = engine.seed.meta.full_store;
  open(
    "How RepoCortex works",
    `<h3>What else should change?</h3><p>RepoCortex connects code paths, Git history and agent lessons in a local Relate database. The original store has ${num(full.nodes)} nodes and ${num(full.edges)} relationships.</p>
  <h3>Two WebAssembly modules</h3><p>The Rust ranker chooses candidates from ${num(paths().length)} indexed paths and scores them using 18 signals. Relate runs Cypher in this tab to find active lessons and commits that touched both files. The browser uses a projection of the store.</p>
  <h3>Reading the impact map</h3><p>The center is your change set. Blue points show up to 110 direct import or call neighbours and a sample of their neighbours. Orange points show up to eight partners with no direct code links and at least two joint commits covering 25% of both histories. Commits touching over 40 indexed files don’t create pairs.</p>
  <p>Inspect each suggestion before editing. A shared commit shows an association. It cannot prove a defect.</p><button data-act="query">See live queries ${icon("CodeXml")}</button>`,
  );
}
function neighbors() {
  const ids = new Set(files.map((f) => paths().indexOf(f)));
  const connected = new Set<number>();
  for (const [a, b] of [
    ...engine.seed.snapshot.imports,
    ...engine.seed.snapshot.calls,
  ]) {
    if (ids.has(a) && !ids.has(b)) connected.add(b);
    if (ids.has(b) && !ids.has(a)) connected.add(a);
  }
  const indirect = new Set<number>();
  for (const [a, b] of [
    ...engine.seed.snapshot.imports,
    ...engine.seed.snapshot.calls,
  ]) {
    if (connected.has(a) && !ids.has(b) && !connected.has(b)) indirect.add(b);
    if (connected.has(b) && !ids.has(a) && !connected.has(a)) indirect.add(a);
  }
  open(
    "Code links",
    `<p>${plural(connected.size, "file")} linked by imports or calls in either direction. Select a file to add it to the change.</p><div id="options">${[...connected].map((i) => `<button data-add="${i}">${icon("Plus")}${fmt(paths()[i])}</button>`).join("")}</div><details><summary>Two steps away · ${num(indirect.size)}</summary><div class="indirect">${[...indirect].map((i) => `<button data-add="${i}">${icon("Plus")}${fmt(paths()[i])}</button>`).join("")}</div></details>`,
  );
}
function action(a: string, b: HTMLElement) {
  switch (a) {
    case "agent":
      inspectAgent(b.dataset.path ?? files[0], b.dataset.view ?? "hook");
      break;
    case "trace":
      stopTrace();
      if (map) closeTrace = trace(engine, map, links()[selected], commit, open);
      break;
    case "localRank":
    case "oldRank":
      fitMode = a === "localRank";
      inspector();
      document
        .querySelector<HTMLElement>(".fit-toggle [aria-pressed=true]")
        ?.focus({ preventScroll: true });
      break;
    case "learn":
      learn(b.dataset.path);
      break;
    case "snapshot":
      download(true);
      break;
    case "erase":
      open(
        "Clear reviewer lessons?",
        '<p>This removes your notes and their corrections for this snapshot. The original lessons stay in place.</p><button class="outline" data-act="confirm-erase">Clear lessons</button>',
      );
      break;
    case "confirm-erase":
      engine.clearNotes();
      dialog.close();
      bindHeader();
      review();
      notify("Reviewer lessons cleared");
      break;
    case "range":
      rangeInfo();
      break;
    case "original":
      updateFiles(
        engine.seed.meta.original_changes ?? engine.seed.meta.changed ?? [],
      );
      break;
    case "repo":
      openRepo();
      break;
    case "about":
      if (main.classList.contains("testLab")) {
        $("labMethod")?.click();
        break;
      }
      if (main.classList.contains("proof")) {
        $("explainTest")?.click();
        break;
      }
      if (main.classList.contains("validation")) {
        const details = main.querySelector("details");
        if (details) {
          details.open = true;
          details.scrollIntoView({ block: "nearest" });
        }
        break;
      }
      if (main.classList.contains("incident")) {
        open(
          "How the case study works",
          "<p>We ran the PR command against the refactor’s parent. The browser reruns the model and finds joint commits through Relate. The follow-up is a separate change used only to check the outcome. The case was selected after the fact.</p><pre>" +
            esc(PROOF_QUERY) +
            "</pre>",
        );
        break;
      }
      about();
      break;
    case "query":
      open(
        "Live Cypher",
        `<h3>Shared commit evidence</h3><pre>${esc(PROOF_QUERY)}</pre><h3>Active lessons</h3><pre>${esc(WARNING_QUERY)}</pre><h3>Correct a lesson</h3><pre>${esc(CORRECT_QUERY)}</pre><p>These queries run against the review projection. The agent inspector runs vector recall and reads episode history on this same graph.</p>`,
      );
      break;
    case "guide":
      if (!local) {
        caseController?.abort();
        bindHeader();
      }
      if (local) {
        window.open("./?guide=1", "_blank", "noopener");
        return;
      }
      guide = 0;
      files = [demo];
      panel = "hidden";
      selected = 0;
      codeOnly = true;
      review();
      main.scrollTop = 0;
      break;
    case "step":
      if (++guide === 3) {
        guide = -1;
        location.hash = "replay";
        return;
      }
      codeOnly = false;
      if (guide === 2) panel = "memory";
      inspector();
      coach();
      break;
    case "end":
      guide = -1;
      $("coach").innerHTML = "";
      break;
    case "close":
      dialog.close();
      break;
    case "neighbors":
      neighbors();
      break;
    case "code":
    case "git":
      codeOnly = a === "code";
      panel = "hidden";
      inspector();
      break;
    case "search":
      search();
      break;
    case "replace":
      search(true, Number(b.dataset.i));
      break;
    case "batch": {
      const incoming = ($("batch") as HTMLTextAreaElement).value
        .split(/\r?\n/)
        .map((s) => s.trim())
        .filter(Boolean);
      const unknown = incoming.filter((f) => !paths().includes(f));
      if (unknown.length || !incoming.length) {
        $("mismatch").textContent = unknown.length
          ? "Unindexed paths: " + unknown.join(", ")
          : "Enter at least one file.";
        return;
      }
      updateFiles(incoming);
      break;
    }
    case "reset":
      updateFiles([demo]);
      break;
    case "copy":
      void copy();
      break;
    case "export":
      download();
      break;
    case "fit":
      map?.scale(0);
      break;
    case "plus":
      map?.scale(1);
      break;
    case "minus":
      map?.scale(-1);
      break;
    case "reveal":
      revealed = true;
      replay();
      document.querySelector(".answer")?.scrollIntoView({ block: "nearest" });
      break;
    case "select":
      browse();
      break;
    case "random":
    case "next": {
      const ids = engine.seed.trials.flatMap((t, i) =>
        matches(t) && i !== entryIndex ? [i] : [],
      );
      trial(
        (a === "random"
          ? ids[Math.floor(Math.random() * ids.length)]
          : ids.find((i) => i > entryIndex)) ??
          ids[0] ??
          entryIndex,
      );
      break;
    }
  }
}
function wire() {
  $("repo").removeAttribute("disabled");
  $("guide").removeAttribute("disabled");
  $("exploreLink").onclick = (e) => {
    if (local) {
      e.preventDefault();
      open(
        "Open bundled graph?",
        '<p>Graph explorer uses relatedb/relate. Your local review will stay open in this tab.</p><a class="plain" href="./explorer.html" target="_blank" rel="noopener">Open explorer in a new tab ↗</a>',
      );
    }
  };
  $("reviewLink").onclick = (e) => {
    if (
      main.classList.contains("workspace") &&
      !main.classList.contains("incident")
    ) {
      e.preventDefault();
      main.scrollTop = 0;
    }
  };
  $("replayLink").onclick = (e) => {
    if (main.classList.contains("replay")) {
      e.preventDefault();
      main.scrollTop = 0;
    }
  };
  document.addEventListener("click", (e) => {
    const b = (e.target as Element).closest<HTMLElement>(
      "button,[data-node],[data-pick],[data-act]",
    );
    if (!b) return;
    const d = b.dataset;
    if (
      guide >= 0 &&
      !["step", "end", "guide"].includes(d.act ?? "") &&
      $("coach")
    )
      action("end", b);
    if (d.act) action(d.act, b);
    else if (d.pick != null) {
      selected = +d.pick;
      panel = "hidden";
      codeOnly = false;
      inspector();
      if (b.tagName === "BUTTON")
        document
          .querySelector<HTMLElement>(".partner-row[aria-pressed=true]")
          ?.focus({ preventScroll: true });
      if (matchMedia("(max-width:960px)").matches)
        document.querySelector(".detail")?.scrollIntoView({ block: "nearest" });
    } else if (d.tab) {
      panel = d.tab;
      if (panel === "hidden") codeOnly = false;
      inspector();
      $("list").scrollTop = 0;
      document
        .querySelector<HTMLElement>("[data-tab=" + panel + "]")
        ?.focus({ preventScroll: true });
    } else if (d.node) {
      const i = +d.node;
      open(
        "Connected file",
        `${fmt(paths()[i])}<p>Connected to the change by one or two import or call steps.</p><button class="outline" data-act="agent" data-path="${esc(paths()[i])}">Inspect agent hook</button> <button data-add="${i}" class="solid">${icon("Plus")}Add to change</button>`,
      );
    } else if (d.add) {
      const f = paths()[+d.add],
        next = [...files];
      if (d.replace != null) next[+d.replace] = f;
      else next.push(f);
      updateFiles(next);
      notify("Recomputed with " + short(f));
    } else if (d.remove)
      updateFiles(files.filter((_, i) => i !== Number(d.remove)));
    else if (d.evidence)
      evidence(links().find((c) => c.file === paths()[Number(d.evidence)])!);
    else if (d.localRank != null)
      evidence(report.local.top[+d.localRank], +d.localRank + 1);
    else if (d.rank)
      evidence(
        [...report.likely_missing].sort((a, b) => a.rank - b.rank)[+d.rank],
      );
    else if (d.guess) {
      guess = +d.guess;
      revealed = true;
      replay();
      document.querySelector(".answer")?.scrollIntoView({ block: "nearest" });
    } else if (d.filter) {
      filter = d.filter;
      const i = engine.seed.trials.findIndex(matches);
      if (i < 0) {
        filter = "all";
        notify("No matching trials");
        replay();
      } else trial(i);
    } else if (d.trial != null) trial(+d.trial);
  });
  document.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && guide >= 0 && !dialog.open) action("end", main);
  });
  window.onhashchange = route;
}
if (new URLSearchParams(location.search).has("story"))
  location.replace("./explorer.html?story=1");
else
  boot()
    .then(async (e) => {
      wire();
      if (new URLSearchParams(location.search).get("pr") === "382") {
        const pr = await samplePR();
        e.close();
        start(pr, "relate · PR #382");
        fieldRepo = "relatedb/relate";
        rangeInfo();
        return;
      }
      const id = new URLSearchParams(location.search).get("case");
      if (id !== null) {
        const result = await openCase(Number(id));
        e.close();
        start(result.engine, result.repo + " · " + result.parent.slice(0, 7));
        fieldRepo = result.repo;
        return;
      }
      start(e);
      if (new URLSearchParams(location.search).has("guide"))
        action("guide", main);
    })
    .catch((e) => {
      console.error(e);
      main.innerHTML =
        '<div class="load" role="alert">Could not open the review. ' +
        esc(String(e)) +
        '<a href="./">Retry</a><a href="./explorer.html">Open graph explorer</a></div>';
    });
