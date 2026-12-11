import { Engine, type Seed } from "./engine";
import { Ranker } from "./wasm/ranker.js";
import { esc, icon, rank, plural } from "./ui";
import "./validation.css";

const projects = [
  ["serde-rs/json", "Rust"],
  ["pallets/flask", "Python"],
  ["go-chi/chi", "Go"],
  ["sindresorhus/ky", "TypeScript"],
];
interface Result {
  file: string;
  new?: boolean;
  model: number | null;
  git: number | null;
  imports: number | null;
  review: number | null;
}
interface Parent {
  sha: string;
  parent: string;
  trials: Result[];
  snapshot: Seed["snapshot"];
  nodes: number;
  edges: number;
}
interface Case {
  index: number;
  project: number;
  parent: Parent;
  target: Result;
  given: string[];
}
const hit = (n: number | null) => n !== null && n > 0 && n <= 5;
let data: Case[] = [];
async function load() {
  if (data.length) return data;
  const rows = await Promise.all(
    projects.map(async ([repo], project) => {
      const r = await fetch(
        import.meta.env.BASE_URL + "validation/" + repo.split("/")[1] + ".json",
      );
      if (!r.ok) throw Error("Unable to load " + repo);
      const file = (await r.json()) as { cases: Parent[] };
      return file.cases.flatMap((parent) =>
        parent.trials.map((target) => ({
          project,
          parent,
          target,
          given: parent.trials
            .filter((t) => !t.new && t !== target)
            .map((t) => t.file),
        })),
      );
    }),
  );
  data = rows.flat().map((row, index) => ({ ...row, index }));
  return data;
}
function seed({ parent, given }: Case): Seed {
  const { snapshot, nodes, edges } = parent;
  return {
    snapshot,
    trials: [],
    lessons: [],
    revisions: snapshot.commits.map(([sha]) => ({
      sha,
      date: "",
      message: "",
    })),
    meta: { changed: given, full_store: { nodes, edges } },
  };
}
export async function openCase(id: number) {
  const row = (await load())[id];
  if (!row) throw Error("Unknown trial");
  return {
    engine: new Engine(seed(row)),
    repo: projects[row.project][0],
    parent: row.parent.parent,
  };
}
function pct(
  rows: Case[],
  key: "model" | "git" | "imports" | "review" = "model",
) {
  return (
    (
      (rows.filter((r) => hit(r.target[key])).length / rows.length) *
      100
    ).toFixed(1) + "%"
  );
}
const file = (s: string) => `<code class="full">${esc(s)}</code>`;
export async function validate(main: HTMLElement) {
  main.className = "validation";
  main.innerHTML =
    '<div class="load" role="status">Loading parent graphs…</div>';
  let rows: Case[];
  try {
    rows = await load();
  } catch (e) {
    if (main.className === "validation")
      main.innerHTML =
        '<div class="load">' +
        esc(String(e)) +
        '<a href="./">Return to review</a></div>';
    return;
  }
  if (main.className !== "validation") return;
  const initial = Number(new URLSearchParams(location.hash.slice(1)).get("id"));
  let active = rows[initial] ?? rows[0],
    project = -1,
    filter = "all";
  const keys = ["model", "git", "imports"] as const;
  const labels = ["RepoCortex", "Git alone", "Imports alone"];
  const known = ["All files", "Hits", "Misses", "New files"];
  let verified = false;
  const link = (sha: string) =>
    `<a class="sha" target="_blank" rel="noopener noreferrer" href="https://github.com/${projects[active.project][0]}/commit/${sha}">${sha.slice(0, 8)}${icon("ArrowUpRight", 12)}</a>`;
  function render(focus?: string) {
    const pool = rows.filter((r) => project < 0 || r.project === project);
    const filtered = pool.filter(
      (r) =>
        filter === "all" ||
        (filter === "miss" && !hit(r.target.model)) ||
        (filter === "hit" && hit(r.target.model)) ||
        (filter === "new" && r.target.new),
    );
    if (!filtered.includes(active)) active = filtered[0];
    const { target, parent, index, given } = active;
    const model = new Ranker(JSON.stringify(parent.snapshot));
    const review = JSON.parse(model.review(JSON.stringify(given)));
    model.free();
    const top = (
      review.likely_missing as { file: string; rank: number; why: string[] }[]
    )
      .filter((r) => r.rank <= 5)
      .sort((a, b) => a.rank - b.rank);
    const match =
      top.find((r) => r.file === target.file)?.rank ===
      (hit(target.model) ? target.model : undefined);
    const i = filtered.indexOf(active);
    const hits = pool.filter((r) => hit(r.target.model)).length;
    const newCount = pool.filter((r) => r.target.new).length;
    history.replaceState(null, "", "#validation&id=" + index);
    main.innerHTML = `<div class="lab">
  <section class="study"><div class="eyebrow ok">${icon("FlaskConical")} Cross-project validation</div>
  <h1>Can it find the missing file?</h1>
  <p>We hid one file at a time and rebuilt the graph before each commit. The same frozen model gets five guesses.</p>
  <div class="results"><div class="headline"><strong>${pct(pool)}</strong><span>${hits} of ${pool.length} found</span></div>
  <div class="measures">${keys.map((k, j) => `<div><b>${labels[j]}</b><span><i style="width:${pct(pool, k)}"></i></span><em>${pct(pool, k)}</em></div>`).join("")}</div></div>
  <div class="studytitle"><h3>Top-five recall</h3><button class="plain" data-project="-1" aria-pressed="${project < 0}">All projects ${icon("RotateCcw", 13)}</button></div>
  <div class="projects">${projects
    .map(([name, lang], id) => {
      const part = rows.filter((r) => r.project === id);
      return `<button data-project="${id}" aria-pressed="${project === id}"><span>${name}<small>${lang} · ${part.length} trials</small></span>
   <span class="stripes" aria-hidden="true">${part.map((row) => `<i data-index="${row.index}" title="Trial ${row.index + 1} · ${esc(row.target.file)}" class="${row.target.new ? "added" : hit(row.target.model) ? "found" : "lost"} ${row === active ? "point" : ""}"></i>`).join("")}</span>
   <b>${pct(part)}</b></button>`;
    })
    .join("")}</div>
  <div class="key"><span>Found</span><span>Missed</span><span>New file</span><span>One mark per trial</span></div>
  <div class="run"><button class="outline" id="runAll">${icon(verified ? "Check" : "Play", 14)}${verified ? "Run again" : "Verify all " + rows.length + " trials"}</button><span id="runStatus" role="status">${verified ? "All top-five results matched." : "Run the Rust ranker on this device."}</span></div>
  <details><summary>Method and limits</summary>
  <p>30 qualifying non-merge commits per project with 2–40 source paths and at least two files indexed at the parent. Each graph reads up to 250 previous non-merge commits. Added files count as misses (${newCount} here). A rename counts as deletion plus addition.</p>
  <p>The scores pool individual files. Larger commits contribute more trials. Git alone ranks positive co-change scores. Imports alone counts direct links. Both break ties by path. RepoCortex uses raw model order. Moving hidden links first in review yields ${pct(pool, "review")}. Git alone performs better on Ky and Chi. These are file matches, not confirmed defects.</p>
  <p>The separate Relate replay shares a current code graph. These four projects use historical graphs. Rebuild with <code>scripts/validate.sh</code>.</p></details>
  </section>
  <section class="experiment"><div class="studytitle"><div class="eyebrow">Inspect a prediction</div><span>${i + 1} / ${filtered.length}</span></div>
  <div class="pickers">${["all", "hit", "miss", "new"].map((v, j) => `<button data-mode="${v}" aria-pressed="${filter === v}" ${v === "new" && !newCount ? "disabled" : ""}>${known[j]}</button>`).join("")}</div>
  <div class="commitline"><strong>${projects[active.project][0]}</strong> ${link(parent.parent)} ${icon("ArrowRight", 14)} ${link(parent.sha)}</div>
  <div class="eyebrow">Visible changes · ${given.length}</div>
  <div class="clues">${given.map(file).join("")}</div>
  <div class="eyebrow">Live top five · ${plural(parent.snapshot.paths.length, "file")} in parent</div>
  <div class="liveorder">${top.map((r) => `<div class="${r.file === target.file ? "found" : ""}"><span>#${r.rank}</span>${file(r.file)}${r.file === target.file ? icon("Check", 16) : ""}</div>`).join("") || "<p>No candidates</p>"}</div>
  <div class="outcome ${hit(target.model) ? "win" : ""}" role="status"><div class="eyebrow">${match ? (target.new ? "New file · counted as a miss" : hit(target.model) ? "Top-five hit" : "Top-five miss") : "Browser result differs from export"}</div>
  ${file(target.file)}
  <p>Model ${rank(target.model)} · Git ${rank(target.git)} · Imports ${rank(target.imports)}</p></div>
  <div class="run"><button class="outline" data-prev aria-label="Previous prediction">${icon("ArrowRight")}</button><button class="solid" data-next>Next trial ${icon("ArrowRight")}</button>
  <a class="plain" target="_blank" rel="noopener" href="./?case=${index}#review">Open graph ${icon("ArrowUpRight", 15)}</a></div>
  </section></div>`;
    if (focus)
      main.querySelector<HTMLElement>(focus)?.focus({ preventScroll: true });
    main.querySelectorAll<HTMLButtonElement>("[data-project]").forEach(
      (b) =>
        (b.onclick = (e) => {
          project = Number(b.dataset.project);
          const index = (e.target as HTMLElement).dataset.index;
          if (index) active = rows[Number(index)];
          filter = "all";
          render('[data-project="' + project + '"]');
        }),
    );
    main.querySelectorAll<HTMLButtonElement>("[data-mode]").forEach(
      (b) =>
        (b.onclick = () => {
          filter = b.dataset.mode!;
          render('[data-mode="' + filter + '"]');
        }),
    );
    main.querySelectorAll<HTMLButtonElement>("[data-prev],[data-next]").forEach(
      (b) =>
        (b.onclick = () => {
          const next = b.hasAttribute("data-next");
          active =
            filtered[(i + (next ? 1 : -1) + filtered.length) % filtered.length];
          render(next ? "[data-next]" : "[data-prev]");
        }),
    );
    const run = main.querySelector<HTMLButtonElement>("#runAll")!,
      status = main.querySelector<HTMLElement>("#runStatus")!;
    run.onclick = async () => {
      run.disabled = true;
      let count = 0,
        mismatches = 0;
      try {
        const parents = new Set(rows.map((r) => r.parent));
        for (const p of parents) {
          const m = new Ranker(JSON.stringify(p.snapshot));
          try {
            for (const r of rows.filter((t) => t.parent === p)) {
              const result = JSON.parse(m.review(JSON.stringify(r.given)));
              const found = result.likely_missing.find(
                (s: Result) => s.file === r.target.file,
              )?.rank;
              if (
                (found <= 5 ? found : null) !==
                (hit(r.target.model) ? r.target.model : null)
              )
                mismatches++;
              count++;
            }
          } finally {
            m.free();
          }
          if (!run.isConnected) return;
          status.textContent = count + " / " + rows.length + " checked";
          if (count % 5 === 0)
            await new Promise((resolve) => requestAnimationFrame(resolve));
        }
        verified = !mismatches;
        status.textContent = verified
          ? "All " + count + " top-five results matched."
          : mismatches + " mismatches detected.";
        run.innerHTML = icon(verified ? "Check" : "RotateCcw") + "Run again";
      } catch {
        status.textContent = "Verification stopped before completion.";
      } finally {
        run.disabled = false;
      }
    };
  }
  render();
}
