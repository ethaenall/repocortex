import { Engine, type Seed } from "./engine";
import { Ranker } from "./wasm/ranker.js";
import { esc, icon, rank } from "./ui";
import "./validation.css";
import { showPicks } from "./picks";

const projects = [
  ["serde-rs/json", "Rust"],
  ["pallets/flask", "Python"],
  ["go-chi/chi", "Go"],
  ["sindresorhus/ky", "TypeScript"],
  ["tokio-rs/axum", "Rust"],
  ["encode/httpx", "Python"],
  ["sindresorhus/got", "TypeScript"],
  ["spf13/cobra", "Go"],
];
interface Result {
  file: string;
  new?: boolean;
  model: number | null;
  local: number | null;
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
export interface Case {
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
  key: "local" | "model" | "git" | "imports" | "review" = "local",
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
  const params = new URLSearchParams(location.hash.slice(1));
  if (params.has("picks")) {
    showPicks(
      main,
      rows,
      projects.map(([name]) => name),
      params,
    );
    return;
  }
  const id = params.get("id");
  let active =
    (id === null ? null : rows[Number(id)]) ??
    rows.find((r) => r.project === 4)!;
  let test = active.project >= 4,
    project = -1,
    filter = "all";
  const keys = ["local", "model", "git", "imports"] as const;
  const labels = ["Local fit", "Original", "Git alone", "Imports alone"];
  const known = ["All", "Hits", "Misses", "New files"];
  const verified = new Set<boolean>();
  const gain = (r: Case) => hit(r.target.local) && !hit(r.target.model);
  const loss = (r: Case) => !hit(r.target.local) && hit(r.target.model);
  const link = (sha: string) =>
    `<a class="sha" target="_blank" rel="noopener noreferrer" href="https://github.com/${projects[active.project][0]}/commit/${sha}">${sha.slice(0, 8)}${icon("ArrowUpRight", 12)}</a>`;
  function render(focus?: string) {
    const group = rows.filter((r) => r.project >= 4 === test);
    const pool = group.filter((r) => project < 0 || r.project === project);
    const filtered = pool.filter(
      (r) =>
        filter === "all" ||
        (filter === "gain" && gain(r)) ||
        (filter === "loss" && loss(r)) ||
        (filter === "miss" && !hit(r.target.local)) ||
        (filter === "hit" && hit(r.target.local)) ||
        (filter === "new" && r.target.new),
    );
    if (!filtered.includes(active)) active = filtered[0];
    const { target, parent, index, given } = active;
    const model = new Ranker(JSON.stringify(parent.snapshot));
    const review = JSON.parse(model.local(JSON.stringify(given)));
    model.free();
    const top = review.top as {
      file: string;
      rank: number;
      drivers: string[];
    }[];
    const match =
      top.findIndex((r) => r.file === target.file) + 1 === (target.local ?? 0);
    const i = filtered.indexOf(active);
    const hits = pool.filter((r) => hit(r.target.local)).length;
    const newCount = pool.filter((r) => r.target.new).length;
    history.replaceState(null, "", "#validation&id=" + index);
    main.innerHTML = `<div class="lab">
  <section class="study"><div class="cohorts"><button data-cohort="test" aria-pressed="${test}">Held out · 477</button><button data-cohort="dev" aria-pressed="${!test}">Development · 505</button></div>
  <a class="compare-picks" href="#validation&picks">Compare Qwen with and without RepoCortex ${icon("ArrowRight", 15)}</a>
  <h1>Can it find the missing file?</h1>
  <p>${test ? "Four unseen projects. We rebuilt the parent graph and learned from earlier commits before each prediction." : "We used these projects to develop the ranking method. Check Held out for the independent results."}</p>
  <div class="results"><div class="headline"><strong>${pct(pool)}</strong><span>${hits} of ${pool.length} found</span></div>
  <div class="measures">${keys.map((k, j) => `<div><b>${labels[j]}</b><span><i style="width:${pct(pool, k)}"></i></span><em>${pct(pool, k)}</em></div>`).join("")}</div></div>
  <div class="studytitle"><h3>Top-five recall</h3><button class="plain" data-project="-1" aria-pressed="${project < 0}">All projects ${icon("RotateCcw", 13)}</button></div>
  <div class="projects">${projects
    .map(([name, lang], id) => {
      const part = group.filter((r) => r.project === id);
      if (!part.length) return "";
      return `<button data-project="${id}" aria-pressed="${project === id}"><span>${name}<small>${lang} · ${part.length} trials</small></span>
   <span class="stripes" aria-hidden="true">${part.map((row) => `<i data-index="${row.index}" title="Trial ${row.index + 1} · ${esc(row.target.file)}" class="${row.target.new ? "added" : hit(row.target.local) ? "found" : "lost"} ${row === active ? "point" : ""}"></i>`).join("")}</span>
   <b>${pct(part)}</b></button>`;
    })
    .join("")}</div>
  <div class="key"><span>Found</span><span>Missed</span><span>New file</span><span>One mark per trial</span></div>
  <div class="run"><button class="outline" id="runAll">${icon(verified.has(test) ? "Check" : "Play", 14)}${verified.has(test) ? "Run again" : "Verify all " + group.length + " trials"}</button><span id="runStatus" role="status">${verified.has(test) ? "All top-five results matched." : "Run the Rust ranker on this device."}</span></div>
  <details><summary>Method and limits</summary>
  <p>30 qualifying non-merge commits per project with 2–40 source paths and at least two files indexed at the parent. Each graph reads up to 250 previous non-merge commits. Added files count as misses (${newCount} here). A rename counts as deletion plus addition.</p>
  <p>The scores pool individual files. Larger commits contribute more trials. Git alone ranks positive co-change scores. Imports alone counts direct links. Both break ties by path. The original model is frozen. Local fit adds a ranking learned on masked files from this parent’s history. It trailed the original on HTTPX. These are file matches, not confirmed defects.</p>
  <p>The separate Relate replay shares a current code graph. These four projects use historical graphs. Rebuild with <code>scripts/validate.sh</code>.</p></details>
  </section>
  <section class="experiment"><div class="studytitle"><div class="eyebrow">Inspect a prediction</div><span>${i + 1} / ${filtered.length}</span></div>
  <div class="pickers">${["all", "hit", "miss", "new"].map((v, j) => `<button data-mode="${v}" aria-pressed="${filter === v}" ${v === "new" && !newCount ? "disabled" : ""}>${known[j]}</button>`).join("")}</div>
  <div class="deltas">${["gain", "loss"].map((name, j) => `<button data-mode="${name}" ${pool.some(j ? loss : gain) ? "" : "disabled"} aria-pressed="${filter === name}">${icon(j ? "Minus" : "Plus", 14)}${pool.filter(j ? loss : gain).length} ${j ? "lost" : "gained"} vs original</button>`).join("")}</div>
  <div class="commitline"><strong>${projects[active.project][0]}</strong> ${link(parent.parent)} ${icon("ArrowRight", 14)} ${link(parent.sha)}</div>
  <div class="eyebrow">Visible changes · ${given.length}</div>
  <div class="clues">${given.map(file).join("")}</div>
  <div class="eyebrow">Local top five · ${review.samples} fit examples</div>
  <div class="liveorder">${top.map((r, j) => `<div class="${r.file === target.file ? "found" : ""}"><span>#${j + 1}</span>${file(r.file)}${r.file === target.file ? icon("Check", 16) : ""}<small title="Original rank">was #${r.rank}</small></div>`).join("") || "<p>No candidates</p>"}</div>
  <div class="outcome ${hit(target.local) ? "win" : ""}" role="status"><div class="eyebrow">${match ? (target.new ? "New file · counted as a miss" : hit(target.local) ? "Top-five hit" : "Top-five miss") : "Browser result differs from export"}</div>
  ${file(target.file)}
  <p>Local ${target.local ? rank(target.local) : "outside five"} · Original ${rank(target.model)} · Git ${rank(target.git)} · Imports ${rank(target.imports)}</p></div>
  <div class="run"><button class="outline" data-prev aria-label="Previous prediction">${icon("ArrowRight")}</button><button class="solid" data-next>Next trial ${icon("ArrowRight")}</button>
  <a class="plain" target="_blank" rel="noopener" href="./?case=${index}#review&amp;tab=ranked">Open graph ${icon("ArrowUpRight", 15)}</a></div>
  </section></div>`;
    main.querySelectorAll<HTMLButtonElement>("[data-cohort]").forEach(
      (b) =>
        (b.onclick = () => {
          test = b.dataset.cohort === "test";
          project = -1;
          filter = "all";
          render('[data-cohort="' + b.dataset.cohort + '"]');
        }),
    );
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
      let checkpoint = performance.now();
      try {
        const parents = new Set(group.map((r) => r.parent));
        for (const p of parents) {
          const m = new Ranker(JSON.stringify(p.snapshot));
          try {
            for (const r of group.filter((t) => t.parent === p)) {
              const result = JSON.parse(m.review(JSON.stringify(r.given)));
              const local = result.local;
              const adjusted =
                local.top.findIndex((s: Result) => s.file === r.target.file) +
                1;
              const found = result.likely_missing.find(
                (s: Result) => s.file === r.target.file,
              )?.rank;
              if (
                adjusted !== (r.target.local ?? 0) ||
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
          status.textContent = count + " / " + group.length + " checked";
          if (performance.now() - checkpoint > 35) {
            await new Promise((resolve) => requestAnimationFrame(resolve));
            if (!run.isConnected) return;
            checkpoint = performance.now();
          }
        }
        if (!mismatches) verified.add(test);
        else verified.delete(test);
        status.textContent = verified.has(test)
          ? "All " + count + " top-five results matched."
          : mismatches + " mismatches detected.";
        run.innerHTML =
          icon(verified.has(test) ? "Check" : "RotateCcw") + "Run again";
      } catch {
        status.textContent = "Verification stopped before completion.";
      } finally {
        run.disabled = false;
      }
    };
  }
  render();
}
