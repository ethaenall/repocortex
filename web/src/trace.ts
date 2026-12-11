import type { Engine, Candidate } from "./engine";
import type { ImpactMap } from "./map";
import { $, esc, icon, date, plural, short } from "./ui";

// Re-query the graph for both the sequence and the touched files. A current
// code neighbor lights up only when the selected revision also contains it.
export function trace(
  engine: Engine,
  map: ImpactMap,
  c: Candidate,
  commit: (sha: string) => string,
  open: (title: string, body: string) => void,
) {
  const from = c.evidence[0].file;
  const revisions = engine.evidence(from, c.file).reverse();
  if (!revisions.length) return;
  const panel = $("trace");
  const ids = new Map(engine.seed.snapshot.paths.map((p, i) => [p, i]));
  const graph = $("map");
  let timer = 0;
  let index = revisions.length - 1;
  panel.hidden = false;
  panel.innerHTML = `<div class="trace-head"><b>${icon("GitCommitHorizontal")} ${esc(short(from))} + ${esc(short(c.file))}</b><button id="dismissTrace" aria-label="Close timeline">${icon("X")}</button></div>
 <div class="scrub"><button id="playTrace" aria-label="Play commits">${icon("Play")}</button>
 <div class="track"><div id="ticks"></div><input type="range" min="0" max="${index}" value="${index}" aria-label="Shared commit" id="traceRange"/></div>
 <span id="counter"></span></div>
 <div id="commitInfo"></div>`;
  const range = $("traceRange") as HTMLInputElement;
  const play = $("playTrace");
  const ticks = $("ticks");
  const points = revisions
    .map(
      (r, i) =>
        `<i style="left:${(100 * i) / Math.max(1, revisions.length - 1)}%" title="${esc(r.sha)}"></i>`,
    )
    .join("");
  ticks.innerHTML = points;
  const info = $("commitInfo");
  function pause() {
    clearInterval(timer);
    timer = 0;
    play.innerHTML = icon("Play");
    play.setAttribute("aria-label", "Play commits");
  }
  function show(i: number) {
    index = i;
    const r = revisions[i];
    const touched = engine
      .query<{ file: string }>(
        "MATCH (c:Commit {sha:$sha})-[:MODIFIED]->(f:File) RETURN f.path AS file ORDER BY file",
        { sha: r.sha },
      )
      .map((v) => v.file);
    map.highlight(touched);
    range.value = String(i);
    range.setAttribute(
      "aria-valuetext",
      `${i + 1} of ${revisions.length} · ${r.sha.slice(0, 8)}`,
    );
    for (const [j, t] of [...ticks.children].entries())
      t.classList.toggle("past", j <= i);
    $("counter").textContent = `${i + 1} / ${revisions.length}`;
    info.innerHTML = `${commit(r.sha)} <time>${date(r.date)}</time> <span title="${esc(r.message ?? "")}">${esc(r.message || "Indexed paths in this commit")}</span><button class="plain" id="traceFiles">${plural(touched.length, "file")}${icon("ChevronRight", 14)}</button>`;
    $("traceFiles").onclick = () => {
      pause();
      open(
        "Changed together",
        `<h3>${commit(r.sha)}</h3><p>${esc(r.message || "")} · ${plural(touched.length, "indexed file")}</p>${touched.map((p) => `<div class="revision"><code class="full">${esc(p)}</code>${p === from || p === c.file ? "<b>Selected pair</b>" : `<button class="plain" data-add="${ids.get(p)}">Add to review ${icon("Plus", 14)}</button>`}</div>`).join("")}`,
      );
    };
  }
  function stop() {
    pause();
    map.highlight(null);
    panel.hidden = true;
    panel.replaceChildren();
    document.removeEventListener("keydown", key);
  }
  function key(e: KeyboardEvent) {
    if (e.key === "Escape" && !document.querySelector("dialog[open]")) stop();
  }
  document.addEventListener("keydown", key);
  $("dismissTrace").onclick = stop;
  range.oninput = () => {
    pause();
    show(range.valueAsNumber);
  };
  play.onclick = () => {
    if (timer) {
      pause();
      return;
    }
    if (index === revisions.length - 1) show(0);
    play.innerHTML = icon("Pause");
    play.setAttribute("aria-label", "Pause commits");
    timer = window.setInterval(() => {
      if (index >= revisions.length - 1) pause();
      else show(index + 1);
    }, 1250);
  };
  show(index);
  graph.scrollIntoView({ block: "nearest" });
  range.focus({ preventScroll: true });
  return stop;
}
