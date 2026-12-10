import init, { RelateDb } from "@relate/relate-wasm";
import wasmUrl from "@relate/relate-wasm/relate_bg.wasm?url";
import { parseEnvelope, type SuccessEnvelope } from "@relate/relate-wasm/envelope.js";
import { embed } from "./embed.ts";
import "./style.css";

// ------------------------------------------------------------------ types

type Row = Record<string, unknown>;
interface Seed {
  meta: {
    source: string;
    full_store: { nodes: number; edges: number; labels: { label: string; count: number }[] };
    exported: Record<string, number>;
  };
  files: { path: string; language: string; loc: number; crate: string; churn_count: number; fan_in: number; call_in: number; symbols: number; last_modified: string | null }[];
  symbols: { id: string; name: string; kind: string; file_path: string; line: number; signature: string; callers: number }[];
  calls: { a: string; b: string }[];
  imports: { a: string; b: string }[];
  cochanges: { a: string; b: string; count: number; confidence: number }[];
  episodes: { id: string; agent_id: string; session: string; task: string; recordedAt: string; file: string | null }[];
  lessons: { id: string; slot: string; summary: string; error_type: string; severity: string; validFrom: string; validTo: string | null; recordedAt: string; closedAt: string | null; file: string; episode: string; embedding: number[] }[];
  supersedes: { new: string; old: string }[];
}
interface Result {
  columns: string[];
  rows: Row[];
  ms: number;
  engineMs?: number;
  error: string | null;
}
interface GNode {
  id: string;
  kind: "file" | "lesson";
  label: string;
  x: number;
  y: number;
  vx: number;
  vy: number;
  r: number;
  color: string;
  crate?: string;
  meta: Record<string, unknown>;
  closed?: boolean;
}
interface GEdge {
  a: GNode;
  b: GNode;
  kind: "imports" | "cochange" | "applies" | "supersedes";
  w: number;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const bootEl = $("boot");
const editor = $<HTMLTextAreaElement>("cypher");
const timingEl = $("timing");
const resultsEl = $("results");
const explainEl = $("explain");
const titleEl = $("result-title");
const statsEl = $("stats");
const tooltip = $("tooltip");
const canvas = $<HTMLCanvasElement>("graph");
const ctx = canvas.getContext("2d")!;

let db: RelateDb;
let seed: Seed;
let params: Record<string, unknown> = {};

// ------------------------------------------------------------------ engine

function run(query: string, p: Record<string, unknown> = {}): Result {
  const t = performance.now();
  const env = parseEnvelope(db.execute(query, JSON.stringify(p)));
  const ms = performance.now() - t;
  if (env.error !== null) return { columns: [], rows: [], ms, error: env.error };
  const ok = env as SuccessEnvelope;
  return {
    columns: env.columns,
    rows: env.rows as Row[],
    ms,
    engineMs: typeof ok.elapsed_ms === "number" ? ok.elapsed_ms : undefined,
    error: null,
  };
}

function must(query: string, p: Record<string, unknown> = {}): Result {
  const r = run(query, p);
  if (r.error) throw new Error(`${r.error}\n${query}`);
  return r;
}

async function hydrate(): Promise<number> {
  const t = performance.now();
  for (const s of [
    "CREATE CONSTRAINT file_path IF NOT EXISTS FOR (f:File) REQUIRE f.path IS UNIQUE",
    "CREATE CONSTRAINT symbol_id IF NOT EXISTS FOR (s:Symbol) REQUIRE s.id IS UNIQUE",
    "CREATE CONSTRAINT episode_id IF NOT EXISTS FOR (e:Episode) REQUIRE e.id IS UNIQUE",
    "CREATE CONSTRAINT lesson_id IF NOT EXISTS FOR (l:Lesson) REQUIRE l.id IS UNIQUE",
    "CREATE INDEX lesson_slot IF NOT EXISTS FOR (l:Lesson) ON (l.slot)",
    "CREATE VECTOR INDEX lesson_embedding IF NOT EXISTS FOR (l:Lesson) ON (l.embedding) WITH [l.closedAt] OPTIONS {indexConfig: {`vector.dimensions`: 256, `vector.similarity_function`: 'cosine'}}",
  ]) must(s);

  db.begin();
  try {
    const load: [string, unknown[]][] = [
      ["UNWIND $rows AS r CREATE (:File {path: r.path, language: r.language, loc: r.loc, crate: r.crate, churn_count: r.churn_count, fan_in: r.fan_in, call_in: r.call_in, symbols: r.symbols, last_modified: CASE WHEN r.last_modified IS NULL THEN null ELSE datetime(r.last_modified) END})", seed.files],
      ["UNWIND $rows AS r MATCH (f:File {path: r.file_path}) CREATE (f)-[:CONTAINS]->(:Symbol {id: r.id, name: r.name, kind: r.kind, file_path: r.file_path, line: r.line, signature: r.signature, callers: r.callers})", seed.symbols],
      ["UNWIND $rows AS r MATCH (a:Symbol {id: r.a}) MATCH (b:Symbol {id: r.b}) CREATE (a)-[:CALLS]->(b)", seed.calls],
      ["UNWIND $rows AS r MATCH (a:File {path: r.a}) MATCH (b:File {path: r.b}) CREATE (a)-[:IMPORTS]->(b)", seed.imports],
      ["UNWIND $rows AS r MATCH (a:File {path: r.a}) MATCH (b:File {path: r.b}) CREATE (a)-[:CO_CHANGED_WITH {count: r.count, confidence: toFloat(r.confidence)}]->(b)", seed.cochanges],
      ["UNWIND $rows AS r CREATE (e:Episode {id: r.id, agent_id: r.agent_id, session: r.session, task: r.task, recordedAt: datetime(r.recordedAt)}) WITH e, r MATCH (f:File {path: r.file}) CREATE (e)-[:TOUCHED]->(f)", seed.episodes],
      ["UNWIND $rows AS r MATCH (f:File {path: r.file}) MATCH (e:Episode {id: r.episode}) CREATE (l:Lesson {id: r.id, slot: r.slot, summary: r.summary, error_type: r.error_type, severity: r.severity, file_path: r.file, validFrom: datetime(r.validFrom), validTo: CASE WHEN r.validTo IS NULL THEN null ELSE datetime(r.validTo) END, recordedAt: datetime(r.recordedAt), closedAt: CASE WHEN r.closedAt IS NULL THEN null ELSE datetime(r.closedAt) END, embedding: vector(r.embedding, 256, FLOAT32)}) CREATE (l)-[:APPLIES_TO]->(f) CREATE (l)-[:FROM]->(e)", seed.lessons],
      ["UNWIND $rows AS r MATCH (n:Lesson {id: r.new}) MATCH (o:Lesson {id: r.old}) CREATE (n)-[:SUPERSEDES]->(o)", seed.supersedes],
    ];
    for (const [q, rows] of load) must(q, { rows });
    db.commit();
  } catch (e) {
    db.rollback();
    throw e;
  }
  return performance.now() - t;
}

// ------------------------------------------------------------------ presets

const BLAST_TARGET = "relate/relate-executor/src/exec/scope/mod.rs";

const PRESETS: Record<string, { title: string; explain: string; query: string; edges?: GEdge["kind"][] }> = {
  blast: {
    title: "💥 Blast Radius (Core Engine)",
    explain: `Who breaks if <b>${BLAST_TARGET}</b> changes? Structural (IMPORTS up to 2 hops) ∪ behavioural (CALLS into its symbols) ∪ historical (git CO_CHANGED_WITH) — plus any active agent warnings.`,
    query: `MATCH (t:File {path: '${BLAST_TARGET}'})
MATCH (d:File)-[:IMPORTS*1..2]->(t) WHERE d <> t
RETURN DISTINCT d.path AS file, 'imports' AS via, '≤ 2 hops' AS detail
UNION
MATCH (t:File {path: '${BLAST_TARGET}'})-[:CONTAINS]->(s:Symbol)<-[:CALLS]-(:Symbol)<-[:CONTAINS]-(c:File)
WHERE c <> t
RETURN DISTINCT c.path AS file, 'calls' AS via, s.name AS detail
UNION
MATCH (t:File {path: '${BLAST_TARGET}'})-[r:CO_CHANGED_WITH]-(o:File)
RETURN o.path AS file, 'co-change' AS via, toString(r.count) + 'x @ ' + toString(r.confidence) AS detail`,
  },
  traps: {
    title: "🪤 Hidden Co-Change Traps",
    explain: "Files that git says change <b>together</b> but that have <b>no IMPORTS and no CALLS</b> between them. Static analysis can't see these; agents get burned by them.",
    query: `MATCH (a:File)-[r:CO_CHANGED_WITH]->(b:File)
WHERE NOT (a)-[:IMPORTS]-(b)
  AND NOT EXISTS { (a)-[:CONTAINS]->(:Symbol)-[:CALLS]-(:Symbol)<-[:CONTAINS]-(b) }
RETURN a.path AS file, b.path AS coupled_with, r.count AS commits, r.confidence AS confidence
ORDER BY confidence DESC, commits DESC
LIMIT 15`,
  },
  hotspots: {
    title: "🔥 Risk Hotspots",
    explain: "Composite risk = git churn + IMPORTS fan-in + cross-file CALLS fan-in + CO_CHANGED_WITH degree + active agent lessons (log-scaled, computed live in WASM).",
    query: `MATCH (f:File)
WITH f, COUNT { (f)-[:CO_CHANGED_WITH]-(:File) } AS cochange,
     COUNT { (l:Lesson)-[:APPLIES_TO]->(f) WHERE l.closedAt IS NULL } AS lessons
WITH f, cochange, lessons,
     10 * log(1 + f.churn_count) + 6 * log(1 + f.fan_in)
     + 4 * log(1 + f.call_in) + 2 * cochange + 8 * lessons AS risk
RETURN f.path AS file, f.churn_count AS churn, f.fan_in AS fan_in,
       cochange, lessons, round(risk * 10) / 10 AS risk
ORDER BY risk DESC LIMIT 12`,
  },
  lessons: {
    title: "🧠 Bi-Temporal Agent Lessons",
    explain: "Every lesson agents recorded, <b>active</b> vs <b>superseded</b>. A correction closes the old belief (<code>closedAt</code>, <code>validTo</code>) and links <code>(new)-[:SUPERSEDES]->(old)</code> in one transaction.",
    query: `MATCH (l:Lesson)-[:APPLIES_TO]->(f:File)
OPTIONAL MATCH (newer:Lesson)-[:SUPERSEDES]->(l)
RETURN CASE WHEN l.closedAt IS NULL THEN 'ACTIVE' ELSE 'SUPERSEDED' END AS status,
       l.slot AS slot, l.summary AS lesson,
       toString(date(l.validFrom)) AS valid_from, toString(date(l.closedAt)) AS closed_at,
       newer.id AS superseded_by, f.path AS file, l.id AS id
ORDER BY slot, l.recordedAt`,
    edges: ["supersedes", "applies"],
  },
};

// ------------------------------------------------------------------ graph

const nodes: GNode[] = [];
const edges: GEdge[] = [];
const byId = new Map<string, GNode>();
const CRATE_COLORS = ["#4da3ff", "#00d1b2", "#b18cff", "#ffd166", "#ff8fab", "#7bdff2", "#c3f584", "#f4a261", "#90a4ff", "#e9c46a"];
const crateColor = new Map<string, string>();
let highlight: Set<string> | null = null;
let highlightEdges: Set<GEdge> | null = null;
let asOf: string | null = null; // ISO date for time travel
let believedAt: Set<string> | null = null;
let view = { x: 0, y: 0, k: 1 };
let hover: GNode | null = null;
let alpha = 1;

function risk(f: Seed["files"][number]) {
  return 10 * Math.log1p(f.churn_count) + 6 * Math.log1p(f.fan_in) + 4 * Math.log1p(f.call_in);
}

function buildGraph() {
  const crates = [...new Set(seed.files.map((f) => f.crate))];
  crates.forEach((c, i) => crateColor.set(c, CRATE_COLORS[i % CRATE_COLORS.length]));
  seed.files.forEach((f) => {
    const ci = crates.indexOf(f.crate);
    const ang = (ci / crates.length) * Math.PI * 2;
    const n: GNode = {
      id: f.path, kind: "file", label: f.path.split("/").slice(-2).join("/"),
      x: Math.cos(ang) * 260 + (Math.random() - 0.5) * 80, y: Math.sin(ang) * 260 + (Math.random() - 0.5) * 80,
      vx: 0, vy: 0, r: 3 + Math.sqrt(risk(f)) * 0.9, color: crateColor.get(f.crate)!, crate: f.crate, meta: f,
    };
    nodes.push(n);
    byId.set(n.id, n);
  });
  for (const l of seed.lessons) {
    const f = byId.get(l.file)!;
    const n: GNode = {
      id: l.id, kind: "lesson", label: l.slot, x: f.x + (Math.random() - 0.5) * 30, y: f.y + (Math.random() - 0.5) * 30,
      vx: 0, vy: 0, r: 6, color: "#ff5c7a", meta: l, closed: !!l.closedAt,
    };
    nodes.push(n);
    byId.set(n.id, n);
    edges.push({ a: n, b: f, kind: "applies", w: 0.9 });
  }
  for (const e of seed.imports) edges.push({ a: byId.get(e.a)!, b: byId.get(e.b)!, kind: "imports", w: 0.25 });
  for (const e of seed.cochanges) edges.push({ a: byId.get(e.a)!, b: byId.get(e.b)!, kind: "cochange", w: 0.4 * e.confidence });
  for (const e of seed.supersedes) edges.push({ a: byId.get(e.new)!, b: byId.get(e.old)!, kind: "supersedes", w: 0.6 });
}

function tick() {
  if (alpha < 0.005) return;
  const rep = 900;
  for (let i = 0; i < nodes.length; i++) {
    const a = nodes[i];
    for (let j = i + 1; j < nodes.length; j++) {
      const b = nodes[j];
      let dx = a.x - b.x, dy = a.y - b.y;
      let d2 = dx * dx + dy * dy + 0.01;
      if (d2 > 160000) continue;
      const f = (rep / d2) * alpha;
      const d = Math.sqrt(d2);
      dx /= d; dy /= d;
      a.vx += dx * f; a.vy += dy * f;
      b.vx -= dx * f; b.vy -= dy * f;
    }
  }
  for (const e of edges) {
    const dx = e.b.x - e.a.x, dy = e.b.y - e.a.y;
    const d = Math.sqrt(dx * dx + dy * dy) || 1;
    const target = e.kind === "applies" ? 22 : e.kind === "supersedes" ? 26 : 90;
    const f = (d - target) * 0.02 * e.w * alpha;
    e.a.vx += (dx / d) * f; e.a.vy += (dy / d) * f;
    e.b.vx -= (dx / d) * f; e.b.vy -= (dy / d) * f;
  }
  for (const n of nodes) {
    n.vx -= n.x * 0.004 * alpha;
    n.vy -= n.y * 0.004 * alpha;
    n.x += n.vx; n.y += n.vy;
    n.vx *= 0.82; n.vy *= 0.82;
  }
  alpha *= 0.985;
}

function lessonVisible(n: GNode) {
  if (!believedAt) return true;
  return believedAt.has(n.id);
}

function draw() {
  const dpr = window.devicePixelRatio || 1;
  const w = canvas.clientWidth, h = canvas.clientHeight;
  if (canvas.width !== w * dpr || canvas.height !== h * dpr) {
    canvas.width = w * dpr;
    canvas.height = h * dpr;
  }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  ctx.translate(w / 2 + view.x, h / 2 + view.y);
  ctx.scale(view.k, view.k);
  const dim = (id: string) => highlight !== null && !highlight.has(id);

  for (const e of edges) {
    if (e.kind === "applies" || e.kind === "supersedes") {
      const lesson = e.a.kind === "lesson" ? e.a : e.b;
      if (!lessonVisible(lesson)) continue;
    }
    const hot = highlightEdges?.has(e) ?? false;
    const faded = highlight !== null && !hot && (dim(e.a.id) || dim(e.b.id));
    ctx.globalAlpha = faded ? 0.05 : hot ? 0.95 : e.kind === "imports" ? 0.22 : 0.5;
    ctx.lineWidth = (hot ? 2 : 1) / view.k;
    ctx.setLineDash(e.kind === "cochange" ? [4 / view.k, 3 / view.k] : []);
    ctx.strokeStyle = e.kind === "imports" ? "#5a6f88" : e.kind === "cochange" ? "#ffb020" : e.kind === "supersedes" ? "#ff5c7a" : "#ff5c7a88";
    ctx.beginPath();
    ctx.moveTo(e.a.x, e.a.y);
    ctx.lineTo(e.b.x, e.b.y);
    ctx.stroke();
  }
  ctx.setLineDash([]);
  for (const n of nodes) {
    if (n.kind === "lesson" && !lessonVisible(n)) continue;
    ctx.globalAlpha = dim(n.id) ? 0.12 : 1;
    if (n.kind === "file") {
      ctx.fillStyle = n.color;
      ctx.beginPath();
      ctx.arc(n.x, n.y, n.r, 0, Math.PI * 2);
      ctx.fill();
      if (highlight?.has(n.id)) {
        ctx.strokeStyle = "#fff";
        ctx.lineWidth = 2 / view.k;
        ctx.stroke();
      }
    } else {
      const closed = believedAt ? false : n.closed;
      ctx.fillStyle = closed ? "#5b6878" : (n.meta.severity === "critical" ? "#ff5c7a" : "#ff8f5c");
      ctx.save();
      ctx.translate(n.x, n.y);
      ctx.rotate(Math.PI / 4);
      ctx.fillRect(-n.r / 1.4, -n.r / 1.4, (n.r * 2) / 1.4, (n.r * 2) / 1.4);
      ctx.restore();
    }
  }
  ctx.globalAlpha = 1;
  ctx.font = `${11 / view.k}px Inter, system-ui, sans-serif`;
  ctx.fillStyle = "#c9d6e3";
  for (const n of nodes) {
    const show = n === hover || (highlight?.has(n.id) && (n.kind === "file" || highlight.size < 40)) || (highlight === null && n.kind === "file" && n.r > 9.5);
    if (!show || (n.kind === "lesson" && !lessonVisible(n))) continue;
    ctx.fillText(n.label, n.x + n.r + 3 / view.k, n.y + 3 / view.k);
  }
}

function loop() {
  tick();
  draw();
  requestAnimationFrame(loop);
}

function toWorld(ev: MouseEvent) {
  const rect = canvas.getBoundingClientRect();
  return {
    x: (ev.clientX - rect.left - rect.width / 2 - view.x) / view.k,
    y: (ev.clientY - rect.top - rect.height / 2 - view.y) / view.k,
  };
}

function pick(ev: MouseEvent): GNode | null {
  const p = toWorld(ev);
  let best: GNode | null = null, bd = Infinity;
  for (const n of nodes) {
    if (n.kind === "lesson" && !lessonVisible(n)) continue;
    const d = Math.hypot(n.x - p.x, n.y - p.y);
    if (d < Math.max(n.r + 4 / view.k, 8 / view.k) && d < bd) { best = n; bd = d; }
  }
  return best;
}

function wireCanvas() {
  let drag: { x: number; y: number; vx: number; vy: number } | null = null;
  canvas.addEventListener("mousedown", (e) => (drag = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y }));
  window.addEventListener("mouseup", () => (drag = null));
  canvas.addEventListener("mousemove", (e) => {
    if (drag) {
      view.x = drag.vx + e.clientX - drag.x;
      view.y = drag.vy + e.clientY - drag.y;
      return;
    }
    hover = pick(e);
    if (hover) {
      const m = hover.meta as Record<string, unknown>;
      tooltip.hidden = false;
      tooltip.style.left = `${e.offsetX + 14}px`;
      tooltip.style.top = `${e.offsetY + 14}px`;
      tooltip.innerHTML = hover.kind === "file"
        ? `<div class="t">${esc(hover.id)}</div><div class="m">${esc(String(m.crate))} · ${m.loc} loc · churn ${m.churn_count} · fan-in ${m.fan_in} · call-in ${m.call_in}</div>`
        : `<div class="t">${esc(String(m.slot))} · ${m.closedAt ? "SUPERSEDED" : "ACTIVE"} · ${esc(String(m.severity))}</div><div>${esc(String(m.summary))}</div><div class="m">${esc(String(m.file))}</div>`;
    } else tooltip.hidden = true;
  });
  canvas.addEventListener("mouseleave", () => { hover = null; tooltip.hidden = true; });
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    const k = Math.min(4, Math.max(0.25, view.k * (e.deltaY < 0 ? 1.12 : 1 / 1.12)));
    const rect = canvas.getBoundingClientRect();
    const mx = e.clientX - rect.left - rect.width / 2, my = e.clientY - rect.top - rect.height / 2;
    view.x = mx - ((mx - view.x) * k) / view.k;
    view.y = my - ((my - view.y) * k) / view.k;
    view.k = k;
  }, { passive: false });
  canvas.addEventListener("click", (e) => {
    const n = pick(e);
    if (!n) { highlight = null; highlightEdges = null; return; }
    if (n.kind === "file") {
      setPreset(null);
      runInEditor(`MATCH (f:File {path: '${n.id}'})
OPTIONAL MATCH (f)-[:CONTAINS]->(s:Symbol)
OPTIONAL MATCH (l:Lesson)-[:APPLIES_TO]->(f) WHERE l.closedAt IS NULL
RETURN f.path AS file, f.churn_count AS churn, f.fan_in AS fan_in,
       collect(DISTINCT s.kind + ' ' + s.name) AS top_symbols,
       collect(DISTINCT l.summary) AS active_lessons`, `📄 ${n.label}`, "Clicked file: its top symbols (by callers) and active agent lessons, straight from WASM.");
      const nb = new Set([n.id]);
      const es = new Set<GEdge>();
      for (const e of edges) if (e.a === n || e.b === n) { nb.add(e.a.id); nb.add(e.b.id); es.add(e); }
      highlight = nb;
      highlightEdges = es;
    }
  });
}

// ------------------------------------------------------------------ results

function esc(s: string) {
  return s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);
}

function cell(v: unknown): string {
  if (v === null || v === undefined) return '<span style="color:#4b5b6e">null</span>';
  if (Array.isArray(v)) {
    if (v.length > 12 && v.every((x) => typeof x === "number")) return `[${v.length} floats]`;
    return esc(v.filter((x) => x !== null).join(", "));
  }
  if (typeof v === "object") return esc(JSON.stringify(v));
  const s = String(v);
  const segs = s.split("/");
  if (segs.length > 3 && /\.(rs|py|tsx?|jsx?)$/.test(s)) {
    return `<span class="path" title="${esc(s)}">${esc(segs[1])}/…/${esc(segs.slice(-2).join("/"))}</span>`;
  }
  return esc(s);
}

function render(r: Result) {
  if (r.error) {
    timingEl.className = "timing err";
    timingEl.textContent = "error";
    resultsEl.innerHTML = `<div class="error">${esc(r.error)}</div>`;
    return;
  }
  timingEl.className = "timing";
  timingEl.textContent = `${r.rows.length} rows · ${r.ms.toFixed(2)} ms${r.engineMs !== undefined ? ` (engine ${r.engineMs.toFixed(2)} ms)` : ""}`;
  if (!r.rows.length) {
    resultsEl.innerHTML = '<div class="explain">No rows.</div>';
    return;
  }
  const head = r.columns.map((c) => `<th>${esc(c)}</th>`).join("");
  const body = r.rows.map((row) => "<tr>" + r.columns.map((c) => {
    const v = row[c];
    if (c === "status" && typeof v === "string") return `<td><span class="badge ${v}">${v}</span></td>`;
    const short = typeof v === "string" && v.length <= 28 && !v.includes(" ");
    const long = typeof v === "string" && v.length > 40 && v.includes(" ");
    return `<td class="${typeof v === "number" ? "num" : short ? "nowrap" : long ? "long" : ""}">${cell(v)}</td>`;
  }).join("") + "</tr>").join("");
  resultsEl.innerHTML = `<table><thead><tr>${head}</tr></thead><tbody>${body}</tbody></table>`;
}

/** Highlight every graph node whose id appears in the result rows. */
function highlightFrom(r: Result, kinds?: GEdge["kind"][]) {
  if (r.error || !r.rows.length) { highlight = null; highlightEdges = null; return; }
  const ids = new Set<string>();
  const visit = (v: unknown) => {
    if (typeof v === "string" && byId.has(v)) ids.add(v);
    else if (Array.isArray(v)) v.forEach(visit);
  };
  r.rows.forEach((row) => Object.values(row).forEach(visit));
  if (!ids.size) { highlight = null; highlightEdges = null; return; }
  const es = new Set<GEdge>();
  for (const e of edges) {
    if (ids.has(e.a.id) && ids.has(e.b.id) && (!kinds || kinds.includes(e.kind))) es.add(e);
  }
  highlight = ids;
  highlightEdges = es;
}

function runInEditor(query: string, title: string, explain: string, kinds?: GEdge["kind"][], p: Record<string, unknown> = {}) {
  editor.value = query;
  params = p;
  titleEl.textContent = title;
  explainEl.innerHTML = explain;
  const r = run(query, p);
  render(r);
  highlightFrom(r, kinds);
  return r;
}

function setPreset(name: string | null) {
  document.querySelectorAll<HTMLButtonElement>("[data-preset]").forEach((b) => b.classList.toggle("active", b.dataset.preset === name));
}

function runPreset(name: string) {
  const p = PRESETS[name];
  setPreset(name);
  believedAt = null;
  asOfInput.value = asOfInput.max;
  updateAsOfLabel();
  const r = runInEditor(p.query, p.title, p.explain, p.edges);
  if (name === "blast" && !r.error) highlight?.add(BLAST_TARGET);
  if (name === "blast" && highlight) {
    const t = byId.get(BLAST_TARGET)!;
    highlightEdges = new Set(edges.filter((e) => (e.a === t || e.b === t) && highlight!.has(e.a.id) && highlight!.has(e.b.id)));
  }
}

// ------------------------------------------------------------------ time travel

const asOfInput = $<HTMLInputElement>("asof");
const DAY0 = Date.UTC(2026, 9, 31); // 2026-10-31

function updateAsOfLabel() {
  const d = new Date(DAY0 + Number(asOfInput.value) * 86400000);
  asOf = d.toISOString().slice(0, 10);
  $("asof-label").textContent = Number(asOfInput.value) === Number(asOfInput.max) ? `${asOf} (now)` : asOf;
}

function timeTravel() {
  updateAsOfLabel();
  setPreset(null);
  const q = `MATCH (l:Lesson)-[:APPLIES_TO]->(f:File)
WHERE l.recordedAt <= datetime($asOf)
  AND (l.closedAt IS NULL OR l.closedAt > datetime($asOf))
RETURN l.slot AS slot, l.summary AS belief, f.path AS file, l.id AS lesson
ORDER BY slot`;
  const r = runInEditor(q, `🕰️ Beliefs as of ${asOf}`, `Bi-temporal <b>as-of</b> query: lessons recorded on or before <b>${asOf}</b> and not yet closed at that instant. Drag the slider to watch corrections replace earlier beliefs.`, ["applies"], { asOf: `${asOf}T23:59:59Z` });
  believedAt = new Set(r.rows.map((x) => String(x.lesson)));
  $("asof-count").textContent = `${believedAt.size} beliefs`;
}

// ------------------------------------------------------------------ boot

async function main() {
  try {
    const t0 = performance.now();
    await init({ module_or_path: wasmUrl });
    db = new RelateDb();
    const tInit = performance.now() - t0;
    seed = await (await fetch(`${import.meta.env.BASE_URL}relate-repo.seed.json`)).json();
    const tHydrate = await hydrate();
    const nodesN = Number(must("MATCH (n) RETURN count(n) AS n").rows[0].n);
    const edgesN = Number(must("MATCH ()-[r]->() RETURN count(r) AS n").rows[0].n);
    bootEl.textContent = `WASM ready · ${tInit.toFixed(0)} ms init · ${tHydrate.toFixed(0)} ms hydrate`;
    bootEl.className = "boot ok";
    const fs = seed.meta.full_store;
    statsEl.innerHTML = `in-browser graph: <b>${nodesN}</b> nodes · <b>${edgesN}</b> edges<br/>full <code>data/relate-repo.rl</code>: <b>${fs.nodes.toLocaleString()}</b> nodes · <b>${fs.edges.toLocaleString()}</b> edges`;
    buildGraph();
    wireCanvas();
    loop();
    document.querySelectorAll<HTMLButtonElement>("[data-preset]").forEach((b) => b.addEventListener("click", () => runPreset(b.dataset.preset!)));
    asOfInput.addEventListener("input", timeTravel);
    updateAsOfLabel();
    $("run").addEventListener("click", () => {
      setPreset(null);
      titleEl.textContent = "Custom Cypher";
      explainEl.innerHTML = Object.keys(params).length ? `Parameters in scope: <code>${Object.keys(params).map((k) => "$" + k).join(", ")}</code>` : "";
      const r = run(editor.value, params);
      render(r);
      highlightFrom(r);
    });
    editor.addEventListener("keydown", (e) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "Enter") $("run").click();
    });
    $("recall-form").addEventListener("submit", (e) => {
      e.preventDefault();
      const text = $<HTMLInputElement>("recall").value;
      setPreset(null);
      runInEditor(`MATCH (l:Lesson)
SEARCH l IN (VECTOR INDEX lesson_embedding FOR vector($q, 256, FLOAT32)
             WHERE l.closedAt IS NULL LIMIT 5)
SCORE AS score
MATCH (l)-[:APPLIES_TO]->(f:File)
RETURN round(score * 1000) / 1000 AS score, l.slot AS slot,
       l.summary AS lesson, f.path AS file, l.id AS id
ORDER BY score DESC`, "🔎 Semantic recall (active lessons only)", `<code>$q</code> = 256-dim embedding of “${esc(text)}”, computed in your browser by the same pure embedder as the Rust CLI. Superseded lessons are filtered <b>inside</b> the vector index scan (<code>WITH [l.closedAt]</code>).`, ["applies"], { q: embed(text) });
    });
    runPreset("lessons");
  } catch (e) {
    bootEl.textContent = "boot failed";
    bootEl.className = "boot err";
    resultsEl.innerHTML = `<div class="error">${esc(String(e instanceof Error ? e.message : e))}</div>`;
    console.error(e);
  }
}

main();
