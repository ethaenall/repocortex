import { esc, icon, num } from "./ui";
import { Ranker } from "./wasm/ranker.js";
import { pickMessages, gitPicks } from "./pickPrompt";
import type { Case } from "./validation";
import ledger from "../../docs/evidence/picks.jsonl?raw";
import flask from "../../docs/evidence/flask-omissions.json";
import httpx from "../../docs/evidence/httpx-omissions.json";
import "./picks.css";

type Arm = "full" | "short" | "history";
interface Answer {
  id: number;
  tokens: number;
  out: number;
}
interface RecordPair {
  key: string;
  full: Answer;
  history: Answer;
  short: Answer;
}
const records: RecordPair[] = ledger
  .trim()
  .split("\n")
  .map((line) => JSON.parse(line));
const outcomes = ["Gained", "Lost", "Both hit", "Both missed"];
const percentage = (v: number) => (v * 100).toFixed(1) + "%";
const color = ["up", "down", "same", "miss"];
function compare(
  rows: Case[],
  projects: string[],
  pytest: boolean,
  all: boolean,
  control: "full" | "history",
) {
  const lookup = new Map(
    rows.map((t) => [
      projects[t.project].split("/")[1] +
        ":" +
        t.parent.sha +
        ":" +
        t.target.file,
      t,
    ]),
  );
  return records
    .filter((r) =>
      all
        ? !r.key.startsWith("pytest:")
        : r.key.startsWith(pytest ? "pytest:" : "commit:"),
    )
    .map((r) => {
      const trial = lookup.get(r.key.slice(r.key.indexOf(":") + 1))!;
      const { given, target, parent } = trial;
      const files =
        control === "history"
          ? gitPicks(parent.snapshot, given).map((x) => x.path)
          : parent.snapshot.paths.filter((p) => !given.includes(p)).sort();
      const baseline = files[r[control].id - 1] === target.file;
      const short = target.local !== null && target.local === r.short.id;
      const result = short ? (baseline ? 2 : 0) : baseline ? 1 : 3;
      return { r, trial, files, baseline, short, result };
    })
    .sort((a, b) => a.trial.index - b.trial.index);
}
export function showPicks(
  main: HTMLElement,
  rows: Case[],
  projects: string[],
  params: URLSearchParams,
) {
  const pytest = params.has("pytest");
  const all = !pytest && params.has("all");
  const control = all || params.has("git") ? "history" : "full";
  const git = control === "history";
  const title = git ? "Git only" : "Full file list";
  const pairs = compare(rows, projects, pytest, all, control);
  const n = pairs.length;
  const total = (arm: Arm) => pairs.reduce((s, t) => s + t.r[arm].tokens, 0);
  const hits = (arm: Arm) =>
    pairs.filter((t) => (arm === "short" ? t.short : t.baseline)).length;
  const direct = pairs.filter((t) => t.trial.target.local === 1).length;
  // Start with the first gain in commit order. The matrix includes every outcome.
  const first = Math.max(
    0,
    pairs.findIndex((t) =>
      params.has("case")
        ? t.trial.index === Number(params.get("case"))
        : t.result === 0,
    ),
  );
  const filters = [-1, 0, 1, 2, 3];
  const counts = filters.map(
    (k) => pairs.filter((p) => k === -1 || p.result === k).length,
  );
  const projectIDs = [...new Set(pairs.map((t) => t.trial.project))];
  const arms: Arm[] = [control, "short"];
  const more = total("short") > total(control);
  const maxTokens = Math.max(total(control), total("short"));
  const cohort = "#validation&picks" + (pytest ? "&pytest" : all ? "&all" : "");
  main.scrollTop = 0;
  main.innerHTML = `<div class="lab pickstudy ${all ? "many" : ""}">
 <section class="study">
 <a href="#validation" class="plain">${icon("ArrowRight", 14)} All ranking trials</a>
 <div class="cohorts"><a href="#validation&picks${git && !all ? "&git" : ""}" ${!pytest && !all ? 'aria-current="page"' : ""}>120 commits</a><a href="#validation&picks&all" ${all ? 'aria-current="page"' : ""}>477 files</a><a href="#validation&picks&pytest${git && !all ? "&git" : ""}" ${pytest ? 'aria-current="page"' : ""}>30 failing cases</a></div>
 <h1>Which file did Qwen pick?</h1>
 <p>Qwen 3.5 9B got one guess ${git ? "per shortlist. Each contained five paths." : "with the full file list and one with up to five ranked paths."} ${pytest ? "Both prompts included the failing test paths from Flask and HTTPX." : all ? "Each changed path took a turn as the hidden file across the same 120 commits." : "We hid one file per commit across four held-out projects."}</p>
 ${all ? "" : `<div class="compare-controls"><span>Compare against</span><a href="${cohort}" ${!git ? 'aria-current="page"' : ""}>Full list</a><a href="${cohort}&git" ${git ? 'aria-current="page"' : ""}>Git top five</a></div>`}
 <div class="paired">
 <div><span>Correct picks</span><span>Input tokens</span></div>
 ${arms
   .map(
     (
       a,
     ) => `<div class="arm pick-${a}"><b>${a === control ? title : "RepoCortex"}</b><span>${hits(a)}<small> / ${n}</small></span><span>${num(total(a))}</span></div>
 <div class="pick-meter pick-${a}" aria-hidden="true"><span><i style="width:${percentage(hits(a) / n)}"></i></span><span><i style="width:${percentage(total(a) / maxTokens)}"></i></span></div>`,
   )
   .join("")}
 <div class="saving"><b>${percentage(Math.abs(1 - total("short") / total(control)))} ${more ? "more" : "fewer"} input tokens</b><span>RepoCortex alone got ${direct} right.</span></div>
 </div>
 <div class="pick-breakdown"><h2>Every pair</h2><span>${git ? "Git only" : "Full list"} → RepoCortex</span></div>
 ${projectIDs
   .map((i) => {
     const group = pairs.filter((p) => p.trial.project === i);
     return `<div class="pick-row"><b>${esc(projects[i].split("/")[1])}</b><div role="group" aria-label="${esc(projects[i])} trials">${group.map((p, k) => `<button class="${color[p.result]}" tabindex="${k === 0 ? 0 : -1}" aria-label="${esc(p.trial.target.file)} · ${outcomes[p.result]}" title="${esc(p.trial.target.file)} · ${outcomes[p.result]}" data-position="${p.trial.index}"></button>`).join("")}</div><span>${group.filter((p) => p.baseline).length} → ${group.filter((p) => p.short).length} / ${group.length}</span></div>`;
   })
   .join("")}
 <div class="pick-filter" aria-label="Inspect matching pairs">${filters.map((v, i) => `<button data-kind="${v}" ${!counts[i] ? "disabled" : ""}>${v === -1 ? "" : `<i class="${color[v]}"></i>`}${outcomes[v] ?? "All"} ${counts[i]}</button>`).join("")}</div>
 <details><summary>Method and limits</summary>
 <p>${pytest ? "We rolled back one file at a time. Of 95 omissions, 44 passed, 21 errored and 30 produced test failures. This subset overlaps the historical projects." : all ? "These include the 120 sampled targets. Files from the same commit share evidence. The full-list prompt was only run for the sample." : "Each target has the lowest SHA-256 of the commit ID, a newline and a changed path. Additions count as misses. The graph stops at the parent commit."}</p>
 <p>Each side got the same changed paths and one choice. The full list uses alphabetical order. Git ranks earlier joint changes. RepoCortex combines Git and code links. All three use the same local model, temperature zero and a 16-token output limit. We added Git as a follow-up control, then alternated the two shortlist prompts on the remaining files. Tokens include all prompt text. Graph construction is separate.</p>
 <p>These are recorded file selections. The model saw paths only and never wrote code. The browser rebuilds the RepoCortex shortlist with Rust. Run <code>node --experimental-strip-types web/scripts/bench-picks.mjs verify</code> to check the requests. See <code>docs/PICKS.md</code>.</p>
 </details>
 </section>
 <section class="experiment" id="pick-trial" aria-label="Recorded model choices"></section></div>`;
  let current = pairs[first],
    filter = -1;
  const panel = main.querySelector<HTMLElement>("#pick-trial")!;
  const buttons = main.querySelectorAll<HTMLButtonElement>("[data-kind]");
  function inspect(focus?: string) {
    const group = pairs.filter((t) => filter === -1 || t.result === filter);
    const j = group.indexOf(current);
    const { r, trial, files, result } = current;
    const { parent, target, index, given } = trial;
    const project = projects[trial.project].split("/")[1];
    const failed = pytest
      ? (project === "flask" ? flask : httpx).find(
          (x) => x.sha === parent.sha && x.source === target.file,
        )?.failed_files
      : undefined;
    const ranker = new Ranker(JSON.stringify(parent.snapshot));
    let picks: string[];
    try {
      picks = JSON.parse(ranker.local(JSON.stringify(given))).top.map(
        (p: { file: string }) => p.file,
      );
    } finally {
      ranker.free();
    }
    const matches = picks.indexOf(target.file) + 1 === (target.local ?? 0);
    history.replaceState(
      null,
      "",
      cohort + (git && !all ? "&git" : "") + "&case=" + index,
    );
    buttons.forEach((b) =>
      b.setAttribute("aria-pressed", String(Number(b.dataset.kind) === filter)),
    );
    main
      .querySelectorAll<HTMLElement>("[data-position]")
      .forEach((el) =>
        el.classList.toggle("selected", Number(el.dataset.position) === index),
      );
    panel.innerHTML = `
   <div class="studytitle"><div class="eyebrow">Recorded pair</div><span>${outcomes[filter] ?? "All"} · ${j + 1} / ${group.length}</span></div>
   <div class="commitline"><strong>${esc(projects[trial.project])}</strong><a class="sha" target="_blank" rel="noopener" href="https://github.com/${projects[trial.project]}/commit/${parent.sha}">${parent.sha.slice(0, 8)} ${icon("ArrowUpRight", 13)}</a></div>
   <div class="eyebrow">Hidden file${target.new ? " · New file" : ""}</div>
   <h2 aria-live="polite">${esc(target.file)}</h2>
   ${arms
     .map((a) => {
       const paths = a === control ? files : picks;
       const ans = paths[r[a].id - 1];
       return `<details class="pick-answer"><summary><span>${a === control ? title : "RepoCortex"} · ${paths.length} paths · ${num(r[a].tokens)} tokens</span>
        <code class="${(a === control ? current.baseline : current.short) ? "correct" : ""}">${icon((a === control ? current.baseline : current.short) ? "Check" : "X", 16)}<span>${esc(ans ?? "Invalid choice")}</span></code></summary>
        <pre tabindex="0">${esc(
          pickMessages(project, given, failed, a, paths)
            .map((m) => m.content)
            .join("\n\n"),
        )}</pre>
        <p>Returned ID ${r[a].id} · ${r[a].out} output tokens</p></details>`;
     })
     .join("")}
   <div class="pair-caption"><b>${outcomes[result]}</b> · ${matches ? "Shortlist checked in WebAssembly" : "Rank mismatch"}</div>
   <div class="run"><button class="outline" data-prev aria-label="Previous pair">${icon("ArrowRight")}</button><button class="solid" data-next>Next pair ${icon("ArrowRight")}</button>
   <a class="plain" href="#validation&id=${index}">Inspect ranks ${icon("ArrowRight", 14)}</a></div>`;
    for (const sel of ["[data-next]", "[data-prev]"])
      panel.querySelector<HTMLButtonElement>(sel)!.onclick = () => {
        current =
          group[
            (j + (sel === "[data-next]" ? 1 : -1) + group.length) % group.length
          ];
        inspect(sel);
      };
    if (focus)
      panel.querySelector<HTMLElement>(focus)?.focus({ preventScroll: true });
  }
  const cells = main.querySelectorAll<HTMLButtonElement>("[data-position]");
  cells.forEach((cell) => {
    cell.onclick = () => {
      current = pairs.find(
        (t) => t.trial.index === Number(cell.dataset.position),
      )!;
      filter = -1;
      inspect();
      if (matchMedia("(max-width:960px)").matches)
        panel.scrollIntoView({ block: "nearest" });
    };
    cell.onkeydown = (e) => {
      if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
      e.preventDefault();
      const next = (
        e.key === "ArrowRight"
          ? cell.nextElementSibling
          : cell.previousElementSibling
      ) as HTMLButtonElement | null;
      if (next) {
        cell.tabIndex = -1;
        next.tabIndex = 0;
        next.focus();
        next.click();
      }
    };
  });
  buttons.forEach(
    (b) =>
      (b.onclick = () => {
        filter = Number(b.dataset.kind);
        current = pairs.find((t) => filter === -1 || t.result === filter)!;
        inspect();
        if (matchMedia("(max-width:960px)").matches)
          panel.scrollIntoView({ block: "nearest" });
      }),
  );
  inspect();
}
