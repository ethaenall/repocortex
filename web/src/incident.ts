import { Engine, type Seed } from "./engine";
import { ImpactMap } from "./map";
import { $, esc, fileName, icon, num, short } from "./ui";
type Change = { sha: string; date: string; files: string[] };
type CaseData = {
  inputs: string[];
  skipped: string[];
  branch: Seed["meta"]["range"];
  parent: string;
  nodes: number;
  edges: number;
  snapshot: Seed["snapshot"];
  original: Change;
  followup: Change;
};
const commit = (sha: string) =>
  `<a class="sha" target="_blank" rel="noopener noreferrer" href="https://github.com/relatedb/relate/commit/${sha}">${sha.slice(0, 8)} ${icon("ArrowUpRight", 13)}</a>`;
const fmt = (p: string) => `<code class="full">${esc(p)}</code>`;
export async function samplePR() {
  const { snapshot, branch, nodes, edges, inputs, skipped } = (await (
    await fetch(import.meta.env.BASE_URL + "validation/relate-case.json")
  ).json()) as CaseData;
  return new Engine({
    snapshot,
    trials: [],
    lessons: [],
    revisions: [],
    meta: {
      changed: inputs,
      skipped,
      original_changes: inputs,
      range: branch,
      full_store: { nodes, edges },
    },
  });
}
export async function incident(
  main: HTMLElement,
  open: (title: string, body: string) => void,
  signal: AbortSignal,
) {
  main.className = "workspace incident";
  main.innerHTML =
    '<div class="load" role="status">Restoring the graph before the refactor…</div>';
  const response = await fetch(
    import.meta.env.BASE_URL + "validation/relate-case.json",
  );
  if (!response.ok) throw Error("Case study could not be opened");
  const { snapshot, original, followup, parent, nodes, edges } =
    (await response.json()) as CaseData;
  if (signal.aborted) return;
  const engine = new Engine({
    snapshot,
    lessons: [],
    trials: [],
    revisions: [],
    meta: { full_store: { nodes, edges } },
  });
  const t = performance.now();
  const report = engine.review(original.files);
  const candidates = report.hidden_partners;
  const hours = Math.floor((+followup.date - +original.date) / 3600);
  let selected = 0,
    revealed = false;
  $("engine").innerHTML =
    `<i></i> Parent review <span>/</span> ${(performance.now() - t).toFixed(1)} ms`;
  $("counts").textContent =
    num(snapshot.paths.length) +
    " files · " +
    num(nodes) +
    " nodes · " +
    num(edges) +
    " edges in base store";
  main.innerHTML = `<section class="visual">
 <div class="maphead"><div><div class="eyebrow ok">Relate · LABS-401</div><h1>What changed ${hours} hours later?</h1>
 <p>November 14, 2026. A refactor touched ${original.files.length} files. We rolled the graph back to its parent.</p></div></div>
 <div class="changes"><button class="branch" data-show="before">${icon("GitBranch")}${report.files.length} indexed changes ${icon("ChevronRight", 13)}</button>
 <a class="plain" href="#review">Exit case study ${icon("X", 14)}</a></div>
 <div id="map"><svg role="img" aria-label="Six hidden partners on the pre-change graph"></svg><div class="maptools"><button data-size="-1" aria-label="Zoom out">${icon("Minus")}</button><span class="zoom">100%</span><button data-size="1" aria-label="Zoom in">${icon("Plus")}</button><button data-size="0" aria-label="Fit map">${icon("Scan")}</button></div></div>
 <div class="timeaxis"><div><span>Parent graph</span>${commit(parent)}</div><i></i><div><span>Refactor</span>${commit(original.sha)}</div><i></i><div id="future"><span>+${hours} hours</span>Hidden</div></div></section>
 <aside aria-label="Case study"><div id="summary"></div><div id="list"></div><div class="export" id="decision"></div></aside>`;
  const map = new ImpactMap(
    $("map"),
    snapshot,
    report,
    candidates[0].file,
    false,
  );
  signal.addEventListener(
    "abort",
    () => {
      map.destroy();
      engine.close();
    },
    { once: true },
  );
  function render() {
    const c = candidates[selected];
    const match = candidates.find((x) => followup.files.includes(x.file))!;
    const pair =
      c.evidence.find((e) => e.file.endsWith("/plan_node/mod.rs")) ??
      c.evidence[0];
    const joint = engine.evidence(pair.file, c.file);
    $("summary").innerHTML =
      `<div class="eyebrow ${revealed ? "ok" : ""}">${icon(revealed ? "Check" : "History")}${revealed ? "Follow-up · November 16" : "Before the follow-up"}</div>
   <h2>${revealed ? esc(short(match.file)) : candidates.length + " hidden links"}</h2>
   <p>${revealed ? `The fix changed ${followup.files.length} files. This one ranked #${match.rank} in the model but appeared in the separate Git-only alert list. The graph caught a connection the top 25 missed.` : "No direct import or call links these files to the diff. Pick the one you think appeared in the follow-up."}</p>`;
    $("list").innerHTML =
      `<div class="partners">${candidates.map((p, i) => `<button class="partner-row" data-pick="${i}" aria-pressed="${selected === i}"><span>${icon("FileCode2")}${fileName(p.file)}</span><span></span><b title="Model rank">#${p.rank}</b>${icon(revealed && p === match ? "Check" : "ChevronRight", 14)}</button>`).join("")}</div>
   <section class="detail"><div class="eyebrow">Parent graph evidence</div><h3>${esc(short(c.file))}</h3>${fmt(c.file)}
   <p>Changed with <strong>${esc(short(pair.file))}</strong> in ${joint.length} earlier commits.</p>
   <div class="proof-links">${joint.map((r) => commit(r.sha)).join(" ")}</div>
   <a class="plain sample" href="./?pr=382#review" target="_blank" rel="noopener">Review the original PR ${icon("ArrowUpRight", 15)}</a><p class="caveat">Retrospective case. Git-only alerts use earlier pairs. The model was fitted later on Relate.</p></section>`;
    $("decision").innerHTML = revealed
      ? `<button class="outline" data-show="after">View fix ${icon("GitCommitHorizontal")}</button><a class="solid" href="#validation">Test other repos ${icon("ArrowRight")}</a>`
      : `<button class="solid" data-show="answer">Reveal the follow-up ${icon("ArrowRight")}</button>`;
    if (revealed)
      $("future").innerHTML =
        `<span>+${hours} hours</span>${commit(followup.sha)}`;
    map.select(c.file, false);
  }
  main.addEventListener(
    "click",
    (e) => {
      const target = (e.target as Element).closest<HTMLElement>(
        "button,[data-node],[data-pick],[data-act]",
      );
      if (!target) return;
      e.stopPropagation();
      const d = target.dataset;
      if (d.pick !== undefined) {
        selected = Number(d.pick);
        render();
        document
          .querySelector<HTMLElement>(".partner-row[aria-pressed=true]")
          ?.focus({ preventScroll: true });
      } else if (d.size) map.scale(Number(d.size));
      else if (d.node)
        open(
          "Connected file",
          fmt(snapshot.paths[+d.node]) +
            "<p>Within two import or call steps of the original diff.</p>",
        );
      else if (d.show === "answer") {
        const correct = followup.files.includes(candidates[selected].file);
        revealed = true;
        selected = candidates.findIndex((p) => followup.files.includes(p.file));
        render();
        $("summary").querySelector(".eyebrow")!.textContent = correct
          ? "Correct · November 16"
          : "Follow-up · November 16";
        $("summary").scrollIntoView({ block: "nearest" });
        $("list").scrollTop = 0;
        document
          .querySelector<HTMLElement>("[data-show=after]")
          ?.focus({ preventScroll: true });
      } else {
        const after = d.show === "after";
        const change = after ? followup : original;
        open(
          after ? "The follow-up" : "The original change",
          `<h3>${commit(change.sha)}</h3><p>${after ? "This later fix touched one of the six Git-only partners. Sharing a ticket and a file doesn’t prove an earlier mistake." : report.files.length + " of " + change.files.length + " paths were present in the parent graph. Only those paths were used as inputs."}</p>${change.files.map((f) => `<div class="revision">${fmt(f)}${after && candidates.some((c) => c.file === f) ? "<b>Git-only alert</b>" : !after && !report.files.includes(f) ? "Outside the parent index" : ""}</div>`).join("")}`,
        );
      }
    },
    { signal },
  );
  render();
}
