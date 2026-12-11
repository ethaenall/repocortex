import "@fontsource-variable/geist";
import "@fontsource-variable/geist-mono";
import {createElement,Orbit,Link2Off,Flame,History} from "lucide";
import init, { RelateDb } from "@relate/relate-wasm";
import wasmUrl from "@relate/relate-wasm/relate_bg.wasm?url";
import { parseEnvelope, type SuccessEnvelope } from "@relate/relate-wasm/envelope.js";
import { embed, tokenize } from "./embed.ts";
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
  cochanges: { a: string; b: string; count: number; confidence: number; hidden: boolean }[];
  episodes: { id: string; agent_id: string; session: string; task: string; recordedAt: string; file: string | null }[];
  lessons: { id: string; slot: string; summary: string; error_type: string; severity: string; validFrom: string; validTo: string | null; recordedAt: string; closedAt: string | null; file: string; episode: string; embedding: number[];
    /** Optional provenance (newer seeds): hand-written seed vs mined from git history. */
    source?: "seed" | "git-mined" | string; commits?: string[]; author?: string;
    kind?: string; commit_dates?: string[]; authors?: string[]; evidence?: string; link?: string }[];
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
  /** 0..1 highlight level, eased toward its target every frame. */
  vis: number;
  /** Lessons: 0..1 presence at the current as-of instant (pops in, strikes out). */
  born: number;
  /** Files: risk normalised to 0..1, drives the halo. */
  halo: number;
  /** Intro flight: start point, stagger, and this frame's drawn position. */
  ix: number;
  iy: number;
  delay: number;
  px: number;
  py: number;
  appear: number;
}
interface GEdge {
  a: GNode;
  b: GNode;
  kind: "imports" | "cochange" | "applies" | "supersedes";
  w: number;
  hidden?: boolean;
  count?: number;
  /** Particle phase offset. */
  seed: number;
}

const $ = <T extends HTMLElement>(id: string) => document.getElementById(id) as T;
const bootEl = $("boot");
const editor = $<HTMLTextAreaElement>("cypher");
const timingEl = $("timing");
const resultsEl = $("results");
const explainEl = $("explain");
const titleEl = $("result-title");
const resultMetaEl = $("result-meta");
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
      ["UNWIND $rows AS r MATCH (a:File {path: r.a}) MATCH (b:File {path: r.b}) CREATE (a)-[:CO_CHANGED_WITH {count: r.count, confidence: toFloat(r.confidence), hidden: r.hidden}]->(b)", seed.cochanges],
      ["UNWIND $rows AS r CREATE (e:Episode {id: r.id, agent_id: r.agent_id, session: r.session, task: r.task, recordedAt: datetime(r.recordedAt)}) WITH e, r MATCH (f:File {path: r.file}) CREATE (e)-[:TOUCHED]->(f)", seed.episodes],
      ["UNWIND $rows AS r MATCH (f:File {path: r.file}) MATCH (e:Episode {id: r.episode}) CREATE (l:Lesson {id: r.id, slot: r.slot, summary: r.summary, error_type: r.error_type, severity: r.severity, file_path: r.file, validFrom: datetime(r.validFrom), validTo: CASE WHEN r.validTo IS NULL THEN null ELSE datetime(r.validTo) END, recordedAt: datetime(r.recordedAt), closedAt: CASE WHEN r.closedAt IS NULL THEN null ELSE datetime(r.closedAt) END, embedding: vector(r.embedding, 256, FLOAT32), source: r.source, commits: r.commits, author: r.author, kind: r.kind, commit_dates: r.commit_dates, authors: r.authors, evidence: r.evidence, link: r.link}) CREATE (l)-[:APPLIES_TO]->(f) CREATE (l)-[:FROM]->(e)", seed.lessons],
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

const BLAST_TARGET = "relate/relate/src/plan_node/mod.rs";

const PRESETS: Record<string, { title: string; explain: string; query: string; edges?: GEdge["kind"][] }> = {
  blast: {
    title: "Blast Radius (query-plan producer)",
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
    title: "Hidden Co-Change Traps",
    explain: "Files that git says change <b>together</b> but that have <b>no IMPORTS and no CALLS</b> between them. Static analysis can't see these; agents get burned by them.",
    query: `MATCH (a:File)-[r:CO_CHANGED_WITH]->(b:File)
WHERE r.hidden
RETURN a.path AS file, b.path AS coupled_with, r.count AS commits, r.confidence AS confidence
ORDER BY commits DESC, confidence DESC
LIMIT 15`,
  },
  hotspots: {
    title: "Risk Hotspots",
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
    title: "Bi-Temporal Agent Lessons",
    explain: "Every lesson in memory, <b>active</b> vs <b>superseded</b>: agent corrections and <span class=\"badge MINED\">⛏ mined from git</span> lessons from Relate's real reverts and fix-ups, each linked to its commits. A correction closes the old belief (<code>closedAt</code>, <code>validTo</code>) and links <code>(new)-[:SUPERSEDES]->(old)</code> in one transaction. Correction chains first, agent and git-mined in turn.",
    query: `MATCH (l:Lesson)-[:APPLIES_TO]->(f:File)
OPTIONAL MATCH (newer:Lesson)-[:SUPERSEDES]->(l)
MATCH (sib:Lesson)-[:APPLIES_TO]->(f) WHERE sib.slot = l.slot
WITH l, f, newer, count(sib) AS chain, min(sib.validFrom) AS since
WITH l, f, newer, chain, since,
     COUNT { (o:Lesson) WHERE o.source = l.source AND o.closedAt IS NOT NULL
             AND coalesce(o.kind, '') <> 'churn' AND o.validFrom < since } AS turn
RETURN CASE WHEN l.closedAt IS NULL THEN 'ACTIVE' ELSE 'SUPERSEDED' END AS status,
       l.slot AS slot, l.summary AS lesson,
       toString(date(l.validFrom)) AS valid_from, toString(date(l.closedAt)) AS closed_at,
       newer.id AS superseded_by, f.path AS file, l.id AS id,
       l.source AS source, l.commits AS commits, coalesce(l.author, head(l.authors)) AS author
ORDER BY CASE WHEN chain > 1 THEN 0 ELSE 1 END, CASE WHEN l.kind = 'churn' THEN 1 ELSE 0 END,
         turn, l.source DESC, since, f.path, l.slot, l.recordedAt`,
    edges: ["supersedes", "applies"],
  },
};

// ------------------------------------------------------------------ graph

const nodes: GNode[] = [];
const edges: GEdge[] = [];
const byId = new Map<string, GNode>();
/** Seven cool-to-neutral hues for the largest crates (kept clear of the warm "signal" colours:
 *  amber co-change, pink trap, red lessons, gold mined); every small crate shares one quiet slate. */
const CRATE_COLORS = ["#5aa9ff", "#2fd6b5", "#a48bff", "#9fdc6a", "#7fe3f5", "#e28df0", "#ffb38a"];
const CRATE_NEUTRAL = "#6f8199";
const crateColor = new Map<string, string>();
let highlight: Set<string> | null = null;
/** Highlighted nodes that are context, not the answer: drawn half-lit. */
let soft: Set<string> | null = null;
let highlightEdges: Set<GEdge> | null = null;
/** When each hot edge starts drawing itself in (performance.now clock). */
const edgeStart = new Map<GEdge, number>();
const edgeFired = new Set<GEdge>();
let asOf: string | null = null; // ISO date for time travel
let believedAt: Set<string> | null = null;
let view = { x: 0, y: 0, k: 1 };
let viewTarget: { x: number; y: number; k: number } | null = null;
let pulse: Set<string> = new Set();
let frame = 0;
let hover: GNode | null = null;
/** Hovered file + its direct neighbours: the rest of the graph steps back a little. */
let hoverNb: Set<string> | null = null;
let hoverAt = 0;
function setHover(n: GNode | null) {
  if (n === hover) return;
  hover = n;
  hoverAt = performance.now();
  if (!n) { hoverNb = null; canvas.classList.remove("over-node"); return; }
  canvas.classList.add("over-node");
  const nb = new Set([n.id]);
  for (const e of edges) if (e.a === n || e.b === n) { nb.add(e.a.id); nb.add(e.b.id); }
  hoverNb = nb;
}
/** Screen-space dust drawn behind the graph, drifting at a fraction of the camera pan (parallax depth). */
const dust = Array.from({ length: 140 }, () => ({ x: Math.random(), y: Math.random(), z: 0.08 + Math.random() * 0.22, r: Math.random() < 0.12 ? 1.3 : 0.7, a: 0.12 + Math.random() * 0.3 }));
/** File hovered in the results table: ringed on the canvas. */
let rowHover: string | null = null;
let alpha = 1;
/** What the camera was last asked to frame, so it can re-fit while the layout settles and on resize. */
let lastFocus: { ids: string[] | null; pad: number; kMax?: number } | null = null;
/** True once the user pans/zooms by hand: stop auto-fitting until code asks for a new focus. */
let userMoved = false;
const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
const motion = () => !reduceMotion.matches;
/** Opening "assembly" animation: nodes fly in from the core. */
let introStart = -1;
const INTRO_MS = 2900;
/** Expanding rings (world space) fired when a hidden coupling lights up. */
const bursts: { id: string; t0: number; color: string }[] = [];
/** Dotted "no import, no call" hint drawn between two nodes before a reveal. */
let gapHint: { a: string; b: string; until: number } | null = null;
/** Canvas-anchored callout card. */
let callout: { id: string; html: string; at: number; tone?: "gold" } | null = null;
let now = 0;
/** Wide shots with many lit nodes: only pulsed nodes get labels. */
let quietLabels = false;
let heroUp = false;
let heroClearAt = 0;

const clamp01 = (x: number) => (x < 0 ? 0 : x > 1 ? 1 : x);
const easeOut = (t: number) => 1 - Math.pow(1 - t, 3);
const easeBack = (t: number) => { const c = 1.9; return 1 + (c + 1) * Math.pow(t - 1, 3) + c * Math.pow(t - 1, 2); };
function rgb(hex: string): [number, number, number] {
  const v = parseInt(hex.slice(1, 7), 16);
  return [(v >> 16) & 255, (v >> 8) & 255, v & 255];
}
function rgba(hex: string, a: number) { const [r, g, b] = rgb(hex); return `rgba(${r},${g},${b},${a})`; }
function mix(hex: string, to: string, t: number) {
  const a = rgb(hex), b = rgb(to);
  return `rgb(${a.map((x, i) => Math.round(x + (b[i] - x) * t)).join(",")})`;
}

function risk(f: Seed["files"][number]) {
  return 10 * Math.log1p(f.churn_count) + 6 * Math.log1p(f.fan_in) + 4 * Math.log1p(f.call_in);
}

const crateList: string[] = [];
function crateName(c: string) { return c.replace(/_/g, "-"); }

function buildGraph() {
  const crates = [...new Set(seed.files.map((f) => f.crate))];
  crateList.push(...crates);
  const size = new Map<string, number>();
  for (const f of seed.files) size.set(f.crate, (size.get(f.crate) ?? 0) + 1);
  const ranked = [...crates].sort((a, b) => size.get(b)! - size.get(a)! || a.localeCompare(b));
  ranked.forEach((c, i) => crateColor.set(c, i < CRATE_COLORS.length ? CRATE_COLORS[i] : CRATE_NEUTRAL));
  const maxRisk = Math.max(...seed.files.map(risk));
  seed.files.forEach((f) => {
    const ci = crates.indexOf(f.crate);
    const ang = (ci / crates.length) * Math.PI * 2;
    const n: GNode = {
      id: f.path, kind: "file", label: f.path.split("/").slice(-2).join("/"),
      x: Math.cos(ang) * 260 + (Math.random() - 0.5) * 80, y: Math.sin(ang) * 260 + (Math.random() - 0.5) * 80,
      vx: 0, vy: 0, r: 3 + Math.sqrt(risk(f)) * 0.9, color: crateColor.get(f.crate)!, crate: f.crate, meta: f,
      vis: 1, born: 1, halo: risk(f) / maxRisk, ix: 0, iy: 0, delay: 0, px: 0, py: 0, appear: 1,
    };
    nodes.push(n);
    byId.set(n.id, n);
  });
  for (const l of seed.lessons) {
    const f = byId.get(l.file)!;
    const n: GNode = {
      id: l.id, kind: "lesson", label: l.source === "git-mined" && l.kind ? `⛏ ${l.kind}` : l.slot, x: f.x + (Math.random() - 0.5) * 30, y: f.y + (Math.random() - 0.5) * 30,
      vx: 0, vy: 0, r: 6, color: l.severity === "critical" ? "#ff5c7a" : "#ff8f5c", meta: l, closed: !!l.closedAt,
      vis: 1, born: 1, halo: 0, ix: 0, iy: 0, delay: 0, px: 0, py: 0, appear: 1,
    };
    nodes.push(n);
    byId.set(n.id, n);
    edges.push({ a: n, b: f, kind: "applies", w: 0.9, seed: Math.random() });
  }
  for (const e of seed.imports) edges.push({ a: byId.get(e.a)!, b: byId.get(e.b)!, kind: "imports", w: 0.25, seed: Math.random() });
  for (const e of seed.cochanges) edges.push({ a: byId.get(e.a)!, b: byId.get(e.b)!, kind: "cochange", w: 0.4 * e.confidence, hidden: e.hidden, count: e.count, seed: Math.random() });
  for (const e of seed.supersedes) edges.push({ a: byId.get(e.new)!, b: byId.get(e.old)!, kind: "supersedes", w: 0.6, seed: Math.random() });
}

/** Arm the opening animation: every node starts near the core and flies to its settled spot. */
function armIntro() {
  for (const n of nodes) {
    const ci = n.crate ? crateList.indexOf(n.crate) : crateList.length;
    const a = Math.random() * Math.PI * 2, rr = 8 + Math.random() * 30;
    n.ix = Math.cos(a) * rr;
    n.iy = Math.sin(a) * rr;
    n.delay = (n.kind === "lesson" ? 1500 : 0) + ci * 28 + Math.random() * 420;
  }
  introStart = performance.now();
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

/** Replace the set of "hot" edges; newly hot ones draw themselves in (optionally after a delay). */
function setHot(es: Set<GEdge> | null, delay: (e: GEdge) => number = () => 0) {
  const prev = highlightEdges;
  highlightEdges = es;
  const t = performance.now();
  const next = new Map<GEdge, number>();
  let i = 0;
  if (es) for (const e of es) {
    const d = delay(e);
    const keep = prev?.has(e) && d === 0 ? edgeStart.get(e) : undefined;
    next.set(e, keep ?? t + d + Math.min(i++ * 22, 600));
  }
  edgeStart.clear();
  next.forEach((v, k) => edgeStart.set(k, v));
  for (const e of [...edgeFired]) if (!next.has(e) || !prev?.has(e)) edgeFired.delete(e);
}

// ---- sprites: pre-rendered glows and orbs, so a frame is mostly drawImage (no WebGL needed)
const sprites = new Map<string, HTMLCanvasElement>();
function sprite(kind: "glow" | "orb", color: string) {
  const key = kind + color;
  let c = sprites.get(key);
  if (c) return c;
  c = document.createElement("canvas");
  c.width = c.height = 96;
  const g = c.getContext("2d")!;
  if (kind === "glow") {
    const grd = g.createRadialGradient(48, 48, 0, 48, 48, 48);
    grd.addColorStop(0, rgba(color, 0.85));
    grd.addColorStop(0.22, rgba(color, 0.38));
    grd.addColorStop(0.55, rgba(color, 0.1));
    grd.addColorStop(1, rgba(color, 0));
    g.fillStyle = grd;
    g.fillRect(0, 0, 96, 96);
  } else {
    const grd = g.createRadialGradient(36, 32, 2, 48, 48, 46);
    grd.addColorStop(0, mix(color, "#ffffff", 0.7));
    grd.addColorStop(0.35, mix(color, "#ffffff", 0.12));
    grd.addColorStop(0.85, color);
    grd.addColorStop(1, mix(color, "#000000", 0.35));
    g.fillStyle = grd;
    g.beginPath(); g.arc(48, 48, 46, 0, Math.PI * 2); g.fill();
    g.strokeStyle = "rgba(255,255,255,0.35)"; g.lineWidth = 2.5;
    g.beginPath(); g.arc(48, 48, 44.5, 0, Math.PI * 2); g.stroke();
  }
  sprites.set(key, c);
  return c;
}

/** Control point of the gentle arc used for co-change and supersedes edges. */
function ctrl(e: GEdge) {
  const ax = e.a.px, ay = e.a.py, bx = e.b.px, by = e.b.py;
  const mx = (ax + bx) / 2, my = (ay + by) / 2;
  const bend = e.kind === "cochange" ? (e.hidden ? 0.22 : 0.14) : 0.25;
  return { x: mx - (by - ay) * bend, y: my + (bx - ax) * bend };
}
function qpt(ax: number, ay: number, cx: number, cy: number, bx: number, by: number, t: number) {
  const u = 1 - t;
  return { x: u * u * ax + 2 * u * t * cx + t * t * bx, y: u * u * ay + 2 * u * t * cy + t * t * by };
}
/** Stroke the first `p` (0..1) of an edge: straight for IMPORTS/APPLIES, arced otherwise. */
function edgePath(e: GEdge, p = 1) {
  const ax = e.a.px, ay = e.a.py, bx = e.b.px, by = e.b.py;
  ctx.beginPath();
  ctx.moveTo(ax, ay);
  if (e.kind === "imports" || e.kind === "applies") { ctx.lineTo(ax + (bx - ax) * p, ay + (by - ay) * p); return; }
  const c = ctrl(e);
  if (p >= 1) { ctx.quadraticCurveTo(c.x, c.y, bx, by); return; }
  const c1x = ax + (c.x - ax) * p, c1y = ay + (c.y - ay) * p;
  const end = qpt(ax, ay, c.x, c.y, bx, by, p);
  ctx.quadraticCurveTo(c1x, c1y, end.x, end.y);
}

const EDGE_COLOR: Record<GEdge["kind"], string> = { imports: "#7d93ad", cochange: "#ffb020", applies: "#ff5c7a", supersedes: "#ff5c7a" };
const HIDDEN_HOT = "#ff4fa3";

function draw() {
  now = performance.now();
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  const w = canvas.clientWidth, h = canvas.clientHeight;
  if (canvas.width !== Math.round(w * dpr) || canvas.height !== Math.round(h * dpr)) {
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
  }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const intro = introStart < 0 || !motion() ? 1e9 : now - introStart;
  const introEdges = clamp01((intro - 900) / 1100);
  const lerp = motion() ? 0.14 : 1;
  const breathe = motion() && intro > INTRO_MS + 1400 ? clamp01((1 - alpha * 8)) : 0;

  // parallax dust: screen-space specks that move slower than the graph when the camera pans/zooms
  {
    const W = w + 80, H = h + 80;
    ctx.fillStyle = "#9fb6d1";
    for (const d of dust) {
      let x = (d.x * W + view.x * d.z + (motion() ? now * 0.004 * d.z : 0)) % W; if (x < 0) x += W;
      let y = (d.y * H + view.y * d.z) % H; if (y < 0) y += H;
      ctx.globalAlpha = d.a * (motion() ? 0.75 + 0.25 * Math.sin(now / 1700 + d.x * 40) : 1);
      ctx.fillRect(x - 40, y - 40, d.r, d.r);
    }
    ctx.globalAlpha = 1;
  }

  // per-frame node state: intro flight, highlight fade, lesson birth / supersession
  for (const n of nodes) {
    const t = intro > INTRO_MS + 1400 ? 1 : easeOut(clamp01((intro - n.delay) / 1150));
    n.appear = t;
    n.px = n.ix + (n.x - n.ix) * t;
    n.py = n.iy + (n.y - n.iy) * t;
    if (breathe) {
      // idle "breathing": each node drifts on its own slow, tiny orbit once the layout has settled
      const ph = n.r * 1.7 + n.x * 0.013;
      n.px += Math.sin(now / 2300 + ph) * 0.9 * breathe;
      n.py += Math.cos(now / 2900 + ph * 1.3) * 0.9 * breathe;
    }
    let target = highlight ? (highlight.has(n.id) ? (soft?.has(n.id) ? 0.42 : 1) : 0.09) : 1;
    if (hoverNb && !hoverNb.has(n.id)) target *= highlight ? 0.7 : 0.38;
    n.vis += (target - n.vis) * lerp;
    if (n.kind === "lesson") {
      const tb = lessonVisible(n) ? 1 : 0;
      n.born += (tb - n.born) * (motion() ? 0.09 : 1);
      if (Math.abs(tb - n.born) < 0.004) n.born = tb;
    }
  }

  ctx.translate(w / 2 + view.x, h / 2 + view.y);
  ctx.scale(view.k, view.k);
  const k = view.k;

  // crate nebulae: soft colour clouds that make the crates read as regions
  ctx.globalCompositeOperation = "lighter";
  const cl = crateClusters();
  for (const c of cl) {
    if (c.n < 3 || c.color === CRATE_NEUTRAL) continue;
    const a = (highlight ? 0.035 : 0.085) * introEdges;
    if (a <= 0.001) continue;
    const g = sprite("glow", c.color);
    const s = c.rad * 3.2 + 60;
    ctx.globalAlpha = a;
    ctx.drawImage(g, c.x - s / 2, c.y - s / 2, s, s);
  }
  ctx.globalCompositeOperation = "source-over";

  // ---- edges
  const hotGlow: GEdge[] = [];
  for (const e of edges) {
    let la = 1;
    if (e.kind === "applies" || e.kind === "supersedes") {
      const lesson = e.a.kind === "lesson" ? e.a : e.b;
      la = lesson.born;
      if (e.kind === "supersedes") la = Math.min(e.a.born, e.b.born);
      if (la < 0.02) continue;
    }
    const start = highlightEdges?.has(e) ? edgeStart.get(e) ?? 0 : undefined;
    const p = start === undefined ? -1 : motion() ? clamp01((now - start) / 750) : 1;
    if (p > 0) { hotGlow.push(e); if (e.kind !== "imports") continue; }
    const f = Math.min(e.a.vis, e.b.vis);
    const touch = !!hover && (e.a === hover || e.b === hover);
    const base = (e.kind === "imports" ? 0.13 : e.kind === "cochange" ? (e.hidden ? 0.42 : 0.3) : 0.55) * (touch ? 3.4 : 1);
    const a = Math.min(0.9, base * Math.pow(f, 1.4) * la * introEdges * Math.min(e.a.appear, e.b.appear));
    if (a < 0.008) continue;
    ctx.globalAlpha = a;
    ctx.lineWidth = (e.kind === "imports" ? 0.8 : 1) / k;
    ctx.setLineDash(e.kind === "cochange" ? [4 / k, 3 / k] : []);
    ctx.strokeStyle = EDGE_COLOR[e.kind];
    edgePath(e);
    ctx.stroke();
  }
  ctx.setLineDash([]);
  // hot edges: glow underlay (additive), bright core, flowing particles along co-change
  for (const e of hotGlow) {
    const start = edgeStart.get(e) ?? 0;
    const p = motion() ? easeOut(clamp01((now - start) / 750)) : 1;
    const la = e.kind === "applies" ? (e.a.kind === "lesson" ? e.a.born : e.b.born) : e.kind === "supersedes" ? Math.min(e.a.born, e.b.born) : 1;
    const trap = e.kind === "cochange" && !!e.hidden;
    const col = trap ? HIDDEN_HOT : e.kind === "imports" ? "#9fc4ff" : EDGE_COLOR[e.kind];
    const width = e.kind === "imports" ? 1.3 : e.kind === "cochange" ? 1.4 + Math.min(3, (e.count ?? 4) / 4) : 1.6;
    ctx.globalCompositeOperation = "lighter";
    if (e.kind !== "imports") {
      ctx.globalAlpha = (trap ? 0.28 : 0.16) * la;
      ctx.strokeStyle = col;
      ctx.lineWidth = (width * 4.5) / k;
      ctx.lineCap = "round";
      edgePath(e, p);
      ctx.stroke();
    }
    ctx.globalCompositeOperation = "source-over";
    ctx.globalAlpha = (e.kind === "imports" ? 0.7 : 0.95) * la;
    ctx.strokeStyle = trap ? "#ffc2e0" : col;
    ctx.lineWidth = width / k;
    edgePath(e, p);
    ctx.stroke();
    if (trap && p >= 1 && !edgeFired.has(e)) {
      edgeFired.add(e);
      if (motion()) {
        bursts.push({ id: e.a.id, t0: now, color: HIDDEN_HOT }, { id: e.b.id, t0: now, color: HIDDEN_HOT });
      }
    }
    // flowing particles: git keeps pulling these files into the same commit
    if (e.kind === "cochange" && p >= 1 && motion()) {
      const c = ctrl(e);
      const np = 2 + Math.min(4, Math.round((e.count ?? 4) / 4));
      ctx.globalCompositeOperation = "lighter";
      const g = sprite("glow", trap ? HIDDEN_HOT : "#ffb020");
      for (let i = 0; i < np; i++) {
        const t = (now / 1900 + e.seed + i / np) % 1;
        const q = qpt(e.a.px, e.a.py, c.x, c.y, e.b.px, e.b.py, t);
        const s = (trap ? 16 : 12) / Math.sqrt(k);
        ctx.globalAlpha = 0.9 * Math.sin(Math.PI * t);
        ctx.drawImage(g, q.x - s / 2, q.y - s / 2, s, s);
      }
      ctx.globalCompositeOperation = "source-over";
    }
  }
  ctx.lineCap = "butt";

  // "no import, no call" gap hint before a reveal
  if (gapHint && now < gapHint.until) {
    const a = byId.get(gapHint.a), b = byId.get(gapHint.b);
    if (a && b) {
      ctx.globalAlpha = 0.7 * clamp01((gapHint.until - now) / 300);
      ctx.strokeStyle = "#8b9bb0";
      ctx.lineWidth = 1.8 / k;
      ctx.setLineDash([2 / k, 5 / k]);
      ctx.beginPath(); ctx.moveTo(a.px, a.py); ctx.lineTo(b.px, b.py); ctx.stroke();
      ctx.setLineDash([]);
    }
  }

  // ---- node glow pass (additive): halo grows with risk
  ctx.globalCompositeOperation = "lighter";
  for (const n of nodes) {
    if (n.appear <= 0) continue;
    if (n.kind === "lesson") {
      if (n.born < 0.02 || !lessonVisible(n)) continue;
      const closed = believedAt ? false : n.closed;
      if (closed) continue;
      const s = (n.r * 5.5 * n.born) * (n.meta.severity === "critical" && motion() ? 1 + 0.12 * Math.sin(now / 260) : 1);
      ctx.globalAlpha = 0.55 * n.vis * n.appear;
      ctx.drawImage(sprite("glow", n.color), n.px - s / 2, n.py - s / 2, s, s);
      continue;
    }
    const hot = highlight?.has(n.id) && !soft?.has(n.id);
    const s = n.r * (2.4 + 3 * n.halo) * (hot ? 1.3 : 1);
    const a = (0.1 + 0.4 * n.halo * n.halo + (hot ? 0.12 : 0)) * n.vis * n.appear * (highlight ? 0.8 : 1);
    if (a < 0.01) continue;
    ctx.globalAlpha = a;
    ctx.drawImage(sprite("glow", n.color), n.px - s, n.py - s, s * 2, s * 2);
  }
  ctx.globalCompositeOperation = "source-over";

  // ---- node bodies
  for (const n of nodes) {
    if (n.appear <= 0) continue;
    if (n.kind === "file") {
      ctx.globalAlpha = Math.max(0.16, n.vis) * Math.min(1, n.appear * 1.6);
      const r = n.r * (0.4 + 0.6 * n.appear);
      ctx.drawImage(sprite("orb", n.color), n.px - r, n.py - r, r * 2, r * 2);
      if (highlight?.has(n.id) && !soft?.has(n.id)) {
        ctx.globalAlpha = 0.85 * n.vis;
        ctx.strokeStyle = "#ffffff";
        ctx.lineWidth = 1.6 / k;
        ctx.beginPath(); ctx.arc(n.px, n.py, r + 2.5 / k, 0, Math.PI * 2); ctx.stroke();
      }
    } else {
      if (n.born < 0.02) continue;
      const vis = lessonVisible(n);
      const closed = !vis || (believedAt ? false : n.closed);
      const sc = vis ? (motion() ? easeBack(clamp01(n.born)) : 1) : 1 + (1 - n.born) * 0.8;
      const r = (n.r / 1.4) * sc;
      ctx.save();
      ctx.translate(n.px, n.py);
      ctx.globalAlpha = (vis ? Math.max(0.16, n.vis) : n.born * 0.9) * n.appear;
      ctx.rotate(Math.PI / 4);
      ctx.fillStyle = closed ? "#5b6878" : n.color;
      ctx.fillRect(-r, -r, r * 2, r * 2);
      ctx.strokeStyle = closed ? "#8592a3" : "#ffd0da";
      ctx.lineWidth = 1 / k;
      ctx.strokeRect(-r, -r, r * 2, r * 2);
      ctx.restore();
      if (!vis) {
        // superseded while you watch: struck out, then gone
        ctx.globalAlpha = n.born;
        ctx.strokeStyle = "#ff5c7a";
        ctx.lineWidth = 2 / k;
        const s = r * 1.6;
        ctx.beginPath(); ctx.moveTo(n.px - s, n.py - s); ctx.lineTo(n.px + s, n.py + s); ctx.moveTo(n.px + s, n.py - s); ctx.lineTo(n.px - s, n.py + s); ctx.stroke();
      }
    }
  }

  // pulsing rings on the node(s) the story is about
  const ring = (n: GNode, t: number, color: string, width = 2) => {
    ctx.globalAlpha = 1 - t;
    ctx.strokeStyle = color;
    ctx.lineWidth = width / k;
    ctx.beginPath();
    ctx.arc(n.px, n.py, n.r + (6 + 22 * t) / k, 0, Math.PI * 2);
    ctx.stroke();
  };
  for (const id of pulse) {
    const n = byId.get(id);
    if (!n) continue;
    const t = motion() ? ((now / 1500) % 1) : 0.25;
    ring(n, t, n.kind === "lesson" ? "#ff5c7a" : "#ffffff");
    if (motion()) ring(n, (t + 0.5) % 1, n.kind === "lesson" ? "#ff5c7a" : "#ffffff", 1.2);
  }
  for (let i = bursts.length - 1; i >= 0; i--) {
    const b = bursts[i], n = byId.get(b.id);
    const t = (now - b.t0) / 1100;
    if (!n || t >= 1) { bursts.splice(i, 1); continue; }
    if (t < 0) continue; // scheduled for later
    ctx.globalAlpha = (1 - t) * 0.9;
    ctx.strokeStyle = b.color;
    ctx.lineWidth = (3 * (1 - t) + 0.5) / k;
    ctx.beginPath(); ctx.arc(n.px, n.py, n.r + (4 + 60 * easeOut(t)) / k, 0, Math.PI * 2); ctx.stroke();
  }
  if (hover && hover.appear > 0.5) {
    const n = hover;
    const t = motion() ? easeOut(clamp01((now - hoverAt) / 260)) : 1;
    const r = n.r * (n.kind === "lesson" ? 0.75 : 1) + (3 + 3 * t) / k;
    ctx.globalCompositeOperation = "lighter";
    ctx.globalAlpha = 0.5 * t;
    const g = sprite("glow", n.kind === "lesson" ? "#ff5c7a" : n.color);
    const s = r * 5;
    ctx.drawImage(g, n.px - s / 2, n.py - s / 2, s, s);
    ctx.globalCompositeOperation = "source-over";
    ctx.globalAlpha = 0.95 * t;
    ctx.strokeStyle = "#ffffff";
    ctx.lineWidth = 1.5 / k;
    ctx.beginPath(); ctx.arc(n.px, n.py, r, 0, Math.PI * 2); ctx.stroke();
  }
  if (rowHover) {
    const n = byId.get(rowHover);
    if (n) {
      ctx.globalAlpha = 1;
      ctx.strokeStyle = "#ffffff";
      ctx.lineWidth = 2 / k;
      ctx.setLineDash([3 / k, 3 / k]);
      ctx.beginPath(); ctx.arc(n.px, n.py, n.r + 7 / k, 0, Math.PI * 2); ctx.stroke();
      ctx.setLineDash([]);
    }
  }
  ctx.globalAlpha = 1;
  drawLabels(w, h, cl, intro);
  drawGapLabel(w, h);
  placeCallout(w, h);
}

/** Crate centroids in world space, for nebulae and region labels. */
function crateClusters() {
  const acc = new Map<string, { x: number; y: number; n: number; d: number }>();
  for (const n of nodes) {
    if (n.kind !== "file" || !n.crate) continue;
    const a = acc.get(n.crate) ?? { x: 0, y: 0, n: 0, d: 0 };
    a.x += n.px; a.y += n.py; a.n++;
    acc.set(n.crate, a);
  }
  const out: { crate: string; color: string; x: number; y: number; n: number; rad: number }[] = [];
  for (const [crate, a] of acc) out.push({ crate, color: crateColor.get(crate)!, x: a.x / a.n, y: a.y / a.n, n: a.n, rad: 0 });
  for (const n of nodes) {
    if (n.kind !== "file" || !n.crate) continue;
    const c = out.find((o) => o.crate === n.crate)!;
    c.rad += Math.hypot(n.px - c.x, n.py - c.y) / c.n;
  }
  return out;
}

/** Screen-space labels, highest priority first; each tries four spots before giving up. */
function drawLabels(w: number, h: number, cl: ReturnType<typeof crateClusters>, intro: number) {
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  // labels wait for the title card to clear, then fade in
  if (heroUp) heroClearAt = now;
  const fade = Math.min(clamp01((intro - 1900) / 700), heroClearAt ? clamp01((now - heroClearAt) / 500) : 1);
  if (fade <= 0) return;
  const cand: { n: GNode; p: number }[] = [];
  for (const n of nodes) {
    if (n.kind === "lesson" && (!lessonVisible(n) || n.born < 0.5)) continue;
    let p = -1;
    if (n === hover || n.id === rowHover) p = 1e6;
    else if (pulse.has(n.id)) p = 1e5;
    else if (highlight) { if (highlight.has(n.id)) p = (soft?.has(n.id) ? 0 : 20) + n.r + (n.kind === "lesson" ? 4 : 0); }
    else if (n.kind === "file" && n.r > 9.5) p = n.r;
    if (p >= 0) cand.push({ n, p });
  }
  cand.sort((a, b) => b.p - a.p);
  const boxes: [number, number, number, number][] = [];
  const overlaps = (bx: [number, number, number, number]) => boxes.some((b) => !(bx[2] < b[0] || bx[0] > b[2] || bx[3] < b[1] || bx[1] > b[3]));
  // node discs are obstacles too, so labels don't sit on top of other highlighted nodes
  const max = quietLabels ? 0 : highlight ? 24 : 14;
  ctx.textBaseline = "middle";
  let shown = 0;
  for (const { n, p } of cand) {
    if (shown >= max && p < 1e5) break;
    const sx = w / 2 + view.x + n.px * view.k, sy = h / 2 + view.y + n.py * view.k;
    if (sx < -40 || sy < 0 || sx > w || sy > h) continue;
    const big = p >= 1e5;
    ctx.font = big ? "700 12.5px Inter, system-ui, sans-serif" : "600 11.5px Inter, system-ui, sans-serif";
    const text = n.label;
    const tw = ctx.measureText(text).width + (n.kind === "file" ? 12 : 0);
    const rr = n.r * view.k + 7;
    const hh = big ? 11 : 10;
    const spots: [number, number][] = [[sx + rr, sy], [sx - rr - tw, sy], [sx - tw / 2, sy - rr - hh], [sx - tw / 2, sy + rr + hh]];
    // the callout's leader line leaves its node to the right: put that node's label elsewhere
    if (callout && n.id === callout.id && now >= callout.at && calloutSide(w)) spots.push(spots.shift()!);
    let placed: [number, number, number, number] | null = null, at: [number, number] = spots[0];
    for (const s of spots) {
      const box: [number, number, number, number] = [s[0] - 5, s[1] - hh, s[0] + tw + 5, s[1] + hh];
      if (box[0] < 2 || box[2] > w - 2) continue;
      if (!overlaps(box)) { placed = box; at = s; break; }
    }
    if (!placed) {
      if (!big) continue;
      at = spots[0];
      placed = [at[0] - 5, at[1] - hh, at[0] + tw + 5, at[1] + hh];
    }
    boxes.push(placed);
    shown++;
    const dimmed = highlight && !highlight.has(n.id) && !big;
    ctx.globalAlpha = fade * (dimmed ? 0.5 : 1) * (soft?.has(n.id) && !big ? 0.7 : 1);
    ctx.fillStyle = big ? "rgba(11,15,20,0.92)" : "rgba(11,15,20,0.78)";
    ctx.beginPath();
    ctx.roundRect(placed[0], placed[1], placed[2] - placed[0], placed[3] - placed[1], hh);
    ctx.fill();
    if (big) {
      ctx.strokeStyle = n.kind === "lesson" ? "rgba(255,92,122,0.7)" : rgba(n.color, 0.75);
      ctx.lineWidth = 1;
      ctx.stroke();
    }
    let tx = at[0];
    if (n.kind === "file") {
      ctx.fillStyle = n.color;
      ctx.beginPath(); ctx.arc(tx + 3, at[1], 3, 0, Math.PI * 2); ctx.fill();
      tx += 12;
    }
    ctx.fillStyle = big ? "#ffffff" : n.kind === "lesson" ? "#ffb3c2" : "#d5e1ee";
    ctx.fillText(text, tx, at[1] + 0.5);
  }
  // crate region names, quietly, where they don't fight node labels
  if (!highlight) {
    ctx.font = "700 10px Inter, system-ui, sans-serif";
    for (const c of cl) {
      if (c.n < 4 || c.color === CRATE_NEUTRAL) continue;
      const name = crateName(c.crate).toUpperCase();
      const tw = ctx.measureText(name).width * 1.12;
      const sx = w / 2 + view.x + c.x * view.k - tw / 2, sy = h / 2 + view.y + (c.y - c.rad - 14) * view.k;
      const box: [number, number, number, number] = [sx - 4, sy - 7, sx + tw + 4, sy + 7];
      if (box[0] < 0 || box[2] > w || box[1] < 40 || box[3] > h || overlaps(box)) continue;
      boxes.push(box);
      ctx.globalAlpha = 0.55 * fade;
      ctx.fillStyle = c.color;
      ctx.letterSpacing = "1.2px";
      ctx.fillText(name, sx, sy);
      ctx.letterSpacing = "0px";
    }
  }
  ctx.globalAlpha = 1;
}

/** The "no IMPORTS · no CALLS" pill, in screen space so node labels can't cover it. */
function drawGapLabel(w: number, h: number) {
  if (!gapHint || now >= gapHint.until) return;
  const a = byId.get(gapHint.a), b = byId.get(gapHint.b);
  if (!a || !b) return;
  const mx = w / 2 + view.x + ((a.px + b.px) / 2) * view.k, my = h / 2 + view.y + ((a.py + b.py) / 2) * view.k;
  const txt = "no IMPORTS · no CALLS";
  ctx.globalAlpha = clamp01((gapHint.until - now) / 300);
  ctx.font = "700 11.5px Inter, system-ui, sans-serif";
  const tw = ctx.measureText(txt).width;
  ctx.fillStyle = "rgba(11,15,20,0.95)";
  ctx.beginPath(); ctx.roundRect(mx - tw / 2 - 10, my - 12, tw + 20, 24, 12); ctx.fill();
  ctx.strokeStyle = "#8b9bb0"; ctx.lineWidth = 1; ctx.setLineDash([3, 3]); ctx.stroke(); ctx.setLineDash([]);
  ctx.fillStyle = "#e6edf3"; ctx.textAlign = "center"; ctx.textBaseline = "middle";
  ctx.fillText(txt, mx, my + 0.5);
  ctx.textAlign = "start";
  ctx.globalAlpha = 1;
}

const calloutEl = $("callout");
/** Wide stages pin the callout in a reserved right-hand column; narrow ones float it by the node. */
function calloutSide(w: number) { return callout && w >= 640 ? Math.min(296, w * 0.36) : 0; }
function placeCallout(w: number, h: number) {
  if (!callout || now < callout.at) { if (!calloutEl.hidden) calloutEl.hidden = true; return; }
  const n = byId.get(callout.id);
  if (!n) return;
  if (calloutEl.hidden || calloutEl.dataset.id !== callout.id + callout.html.length) {
    calloutEl.innerHTML = callout.html;
    calloutEl.className = `callout${callout.tone ? " " + callout.tone : ""}`;
    calloutEl.style.animation = "none"; void calloutEl.offsetWidth; calloutEl.style.animation = "";
    calloutEl.dataset.id = callout.id + callout.html.length;
    calloutEl.hidden = false;
  }
  const sx = w / 2 + view.x + n.px * view.k, sy = h / 2 + view.y + n.py * view.k;
  const cw = calloutEl.offsetWidth, ch = calloutEl.offsetHeight;
  const side = calloutSide(w);
  const card = document.getElementById("story");
  const floor = card && !card.hidden && getComputedStyle(card).position === "absolute" ? h - card.offsetHeight - 66 : h - 10;
  let x: number, y: number;
  if (side) {
    x = w - cw - 14;
    y = Math.min(Math.max(56, sy - ch / 2), floor - ch);
  } else {
    x = Math.min(Math.max(10, sx - cw / 2), w - cw - 10);
    y = sy + n.r * view.k + 18 + ch < h - 10 ? sy + n.r * view.k + 18 : Math.max(10, sy - n.r * view.k - 18 - ch);
  }
  calloutEl.style.transform = `translate(${x.toFixed(1)}px, ${y.toFixed(1)}px)`;
  // leader line from the node to the card
  const ex = side ? x : Math.min(Math.max(sx, x + 16), x + cw - 16), ey = side ? y + ch / 2 : (y > sy ? y : y + ch);
  const t = clamp01((now - callout.at) / 500);
  ctx.globalAlpha = 0.9 * t;
  const tone = callout.tone === "gold" ? "#ffd166" : HIDDEN_HOT;
  ctx.strokeStyle = tone;
  ctx.lineWidth = 1.5;
  ctx.setLineDash([]);
  ctx.beginPath();
  ctx.moveTo(sx, sy);
  const mx = side ? sx + (ex - sx) * 0.6 : sx;
  ctx.bezierCurveTo(mx, sy, mx, ey, sx + (ex - sx) * t, sy + (ey - sy) * t);
  ctx.stroke();
  ctx.fillStyle = tone;
  ctx.beginPath(); ctx.arc(sx, sy, 3, 0, Math.PI * 2); ctx.fill();
  ctx.globalAlpha = 1;
}

/** Animate the camera so that every node in `ids` (or the whole graph) is in view. */
function focusOn(ids: Iterable<string> | null, pad = 70, kMax = 2.6) {
  lastFocus = { ids: ids ? [...ids] : null, pad, kMax };
  userMoved = false;
  fit(lastFocus.ids, pad, kMax);
}

function fit(ids: string[] | null, padIn: number, kMax = 2.6) {
  let list = ids ? ids.map((i) => byId.get(i)).filter((n): n is GNode => !!n) : nodes;
  if (!list.length) return;
  if (list.length > 24) {
    // a few nodes flung far out by the layout must not shrink the whole picture: frame the body
    const med = (a: number[]) => a.slice().sort((p, q) => p - q)[a.length >> 1];
    const cx = med(list.map((n) => n.x)), cy = med(list.map((n) => n.y));
    const cut = 2.2 * med(list.map((n) => Math.hypot(n.x - cx, n.y - cy))) + 30;
    list = list.filter((n) => Math.hypot(n.x - cx, n.y - cy) <= cut);
  }
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const n of list) { x0 = Math.min(x0, n.x - n.r); y0 = Math.min(y0, n.y - n.r); x1 = Math.max(x1, n.x + n.r); y1 = Math.max(y1, n.y + n.r); }
  const w = canvas.clientWidth, h = canvas.clientHeight;
  if (!w || !h) return;
  const pad = Math.min(padIn, w * 0.1, h * 0.1);
  const card = document.getElementById("story");
  const overlay = card && !card.hidden && getComputedStyle(card).position === "absolute";
  const legend = document.querySelector<HTMLElement>(".legend");
  // keep clear of the caption card (or the legend) along the bottom edge
  const legendOver = !!legend && !!legend.offsetParent && getComputedStyle(legend).position === "absolute";
  const bottom = overlay ? card.offsetHeight + 40 : legendOver ? legend.offsetHeight + 16 : 16;
  const top = 46; // the stats badge
  const side = calloutSide(w); // room on the right for a pinned callout card
  const labelRoom = Math.min(110, w * 0.18); // labels hang off the right of each node
  const k = Math.min(kMax, Math.max(0.3, Math.min((w - 2 * pad - labelRoom - side) / Math.max(x1 - x0, 1), (h - 2 * pad - bottom - top) / Math.max(y1 - y0, 1))));
  viewTarget = { k, x: -((x0 + x1) / 2) * k - (labelRoom + side) / 2, y: -((y0 + y1) / 2) * k - (bottom - top) / 2 };
}

function loop() {
  frame++;
  // keep the framing honest while the force layout is still moving
  if (!userMoved && lastFocus && alpha > 0.02 && frame % 10 === 0) fit(lastFocus.ids, lastFocus.pad, lastFocus.kMax);
  if (viewTarget && !motion()) { view = { ...viewTarget }; viewTarget = null; }
  if (viewTarget) {
    // critically-damped-ish glide: zoom slightly lags pan, which reads as a camera move
    const e = 0.085;
    view.x += (viewTarget.x - view.x) * e;
    view.y += (viewTarget.y - view.y) * e;
    view.k *= Math.pow(viewTarget.k / view.k, 0.075);
    if (Math.abs(viewTarget.k - view.k) < 0.002 && Math.abs(viewTarget.x - view.x) < 0.5 && Math.abs(viewTarget.y - view.y) < 0.5) viewTarget = null;
  }
  tick();
  draw();
  requestAnimationFrame(loop);
}

type Pt = { clientX: number; clientY: number };

function toWorld(ev: Pt) {
  const rect = canvas.getBoundingClientRect();
  return {
    x: (ev.clientX - rect.left - rect.width / 2 - view.x) / view.k,
    y: (ev.clientY - rect.top - rect.height / 2 - view.y) / view.k,
  };
}

function pick(ev: Pt, slop = 4): GNode | null {
  const p = toWorld(ev);
  let best: GNode | null = null, bd = Infinity;
  for (const n of nodes) {
    if (n.kind === "lesson" && !lessonVisible(n)) continue;
    const d = Math.hypot(n.x - p.x, n.y - p.y);
    if (d < Math.max(n.r + slop / view.k, (slop * 2) / view.k) && d < bd) { best = n; bd = d; }
  }
  return best;
}

function showTip(n: GNode | null, ev: Pt) {
  if (!n) { tooltip.hidden = true; return; }
  const m = n.meta as Record<string, unknown>;
  tooltip.innerHTML = n.kind === "file"
    ? `<div class="t">${esc(n.id)}</div><div class="m">${esc(String(m.crate))} · ${m.loc} loc · churn ${m.churn_count} · fan-in ${m.fan_in} · call-in ${m.call_in}</div>`
    : `<div class="t">${esc(String(m.slot))} · ${m.closedAt ? "SUPERSEDED" : "ACTIVE"} · ${esc(String(m.severity))}</div><div>${esc(String(m.summary))}</div><div class="m">${esc(String(m.file))}</div>${m.source ? `<div class="m">${fmt("source", m.source)}${Array.isArray(m.commits) ? " " + fmt("commits", m.commits) : ""}${m.author ? ` · ${esc(String(m.author))}` : ""}</div>` : ""}`;
  tooltip.hidden = false;
  const rect = canvas.getBoundingClientRect();
  const x = ev.clientX - rect.left, y = ev.clientY - rect.top;
  const tw = tooltip.offsetWidth, th = tooltip.offsetHeight;
  tooltip.style.left = `${Math.max(8, x + 14 + tw > rect.width - 8 ? x - tw - 14 : x + 14)}px`;
  tooltip.style.top = `${Math.max(8, y + 14 + th > rect.height - 8 ? y - th - 14 : y + 14)}px`;
}

function clickNode(n: GNode | null, shift: boolean) {
  if (shift && n?.kind === "file") { addToChange(n.id); reviewChange(); return; }
  if (!n) { highlight = null; setHot(null); pulse = new Set(); return; }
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
    setHot(es);
    pulse = new Set([n.id]);
    focusOn(nb);
  }
}

/** Mouse + touch via pointer events: tap/click selects, one pointer pans, two pointers pinch-zoom. */
function wireCanvas() {
  const pts = new Map<number, { x: number; y: number }>();
  let drag: { x: number; y: number; vx: number; vy: number; moved: boolean } | null = null;
  let pinch: { d: number; k: number; wx: number; wy: number } | null = null;
  const local = (x: number, y: number) => {
    const r = canvas.getBoundingClientRect();
    return { x: x - r.left - r.width / 2, y: y - r.top - r.height / 2 };
  };
  const two = () => { const [a, b] = [...pts.values()]; return { a, b, d: Math.hypot(a.x - b.x, a.y - b.y) || 1, m: local((a.x + b.x) / 2, (a.y + b.y) / 2) }; };

  canvas.addEventListener("pointerdown", (e) => {
    if (e.pointerType === "mouse" && e.button !== 0) return;
    canvas.setPointerCapture(e.pointerId);
    pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (pts.size === 1) drag = { x: e.clientX, y: e.clientY, vx: view.x, vy: view.y, moved: false };
    else if (pts.size === 2) {
      const { d, m } = two();
      viewTarget = null;
      pinch = { d, k: view.k, wx: (m.x - view.x) / view.k, wy: (m.y - view.y) / view.k };
      drag = null;
      tooltip.hidden = true;
    }
  });
  canvas.addEventListener("pointermove", (e) => {
    if (pts.has(e.pointerId)) pts.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (pinch && pts.size >= 2) {
      const { d, m } = two();
      const k = Math.min(4, Math.max(0.25, (pinch.k * d) / pinch.d));
      view = { k, x: m.x - pinch.wx * k, y: m.y - pinch.wy * k };
      userMoved = true;
      return;
    }
    if (drag) {
      const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
      if (!drag.moved && Math.hypot(dx, dy) > (e.pointerType === "mouse" ? 3 : 8)) {
        drag.moved = true;
        userMoved = true;
        viewTarget = null;
        tooltip.hidden = true;
        canvas.classList.add("dragging");
      }
      if (drag.moved) { view.x = drag.vx + dx; view.y = drag.vy + dy; }
      return;
    }
    if (e.pointerType === "mouse") { setHover(pick(e)); showTip(hover, e); }
  });
  const end = (e: PointerEvent, cancelled: boolean) => {
    if (!pts.delete(e.pointerId)) return;
    canvas.classList.remove("dragging");
    if (pinch) {
      if (pts.size < 2) {
        pinch = null;
        const rest = [...pts.values()][0];
        drag = rest ? { x: rest.x, y: rest.y, vx: view.x, vy: view.y, moved: true } : null;
      }
      return;
    }
    const d = drag;
    drag = null;
    if (!d || d.moved || cancelled) return;
    const touch = e.pointerType !== "mouse";
    const n = pick(e, touch ? 12 : 4);
    if (touch) { setHover(n); showTip(n, e); }
    clickNode(n, e.shiftKey);
  };
  canvas.addEventListener("pointerup", (e) => end(e, false));
  canvas.addEventListener("pointercancel", (e) => end(e, true));
  canvas.addEventListener("pointerleave", (e) => { if (e.pointerType === "mouse" && !drag) { setHover(null); tooltip.hidden = true; } });
  canvas.addEventListener("wheel", (e) => {
    e.preventDefault();
    viewTarget = null;
    userMoved = true;
    const k = Math.min(4, Math.max(0.25, view.k * Math.exp(-Math.max(-60, Math.min(60, e.deltaY)) * 0.0022)));
    const { x: mx, y: my } = local(e.clientX, e.clientY);
    view.x = mx - ((mx - view.x) * k) / view.k;
    view.y = my - ((my - view.y) * k) / view.k;
    view.k = k;
  }, { passive: false });
  // re-frame when the canvas changes size (window resize, breakpoint switch, story card on mobile)
  new ResizeObserver(() => { if (!userMoved && lastFocus) fit(lastFocus.ids, lastFocus.pad, lastFocus.kMax); }).observe(canvas);
}

// ------------------------------------------------------------------ results

function esc(s: string) {
  return s.replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" })[c]!);
}

const CODE_PATH = /\/[^/]+\.(rs|py|tsx?|jsx?|toml|md)$/;

function cell(v: unknown): string {
  if (v === null || v === undefined) return '<span class="nil">—</span>';
  if (Array.isArray(v)) {
    if (v.length > 12 && v.every((x) => typeof x === "number")) return `[${v.length} floats]`;
    const items = v.filter((x) => x !== null && x !== "");
    if (!items.length) return '<span class="nil">—</span>';
    return items.map((x) => cell(x)).join('<span class="sep">, </span>');
  }
  if (typeof v === "object") return esc(JSON.stringify(v));
  const s = String(v);
  if (CODE_PATH.test(s) && !s.includes(" ")) {
    // relate/relate-executor/src/exec/scope/mod.rs -> relate-executor/…/scope/mod.rs, breakable after the crate
    const segs = s.split("/");
    const dir = segs.length > 3 ? `${segs[1]}/…/` : segs.length === 3 ? `${segs[0]}/` : "";
    const base = segs.slice(-2).join("/");
    const col = byId.get(s)?.color;
    return `<span class="path" title="${esc(s)}">${col ? `<i class="cd" style="--c:${col}"></i>` : ""}${dir ? `<span class="dir">${esc(dir)}</span><wbr>` : ""}<span class="base">${esc(base)}</span></span>`;
  }
  // dotted identifiers (lesson slots) may break after a dot when space is tight
  return breakIds && !s.includes(" ") && s.length > 14 ? esc(s).replace(/\.(?=[A-Za-z])/g, ".<wbr>") : esc(s);
}

const GH = "https://github.com/relatedb/relate/commit/";
/** Column-aware formatting: provenance badges and commit shas for lessons mined from git. */
function fmt(c: string, v: unknown): string {
  if (c === "source" && typeof v === "string") {
    return v === "git-mined" ? `<span class="badge MINED" title="Lesson mined from git history">⛏ mined from git</span>` : `<span class="badge SRC">${esc(v)}</span>`;
  }
  if (c === "commits" && Array.isArray(v)) {
    const shas = v.filter((x): x is string => typeof x === "string" && /^[0-9a-f]{7,40}$/i.test(x));
    if (!shas.length) return cell(v);
    return `<span class="shas">${shas.slice(0, 6).map((x) => `<a class="sha" href="${GH}${esc(x)}" target="_blank" rel="noopener" title="${esc(x)}">${esc(x.slice(0, 7))}</a>`).join("")}${shas.length > 6 ? `<span class="nil">+${shas.length - 6}</span>` : ""}</span>`;
  }
  if (c === "status" && typeof v === "string") return `<span class="badge ${esc(v)}">${esc(v)}</span>`;
  return cell(v);
}

/** Provenance columns only appear once the seed actually carries them. */
/** Set while laying out a table that is too wide: lets dotted identifiers wrap after a dot. */
let breakIds = false;

const OPTIONAL_COLS = new Set(["source", "commits", "author"]);

function isPresent(v: unknown) {
  return v !== null && v !== undefined && v !== "" && !(Array.isArray(v) && !v.some((x) => x !== null && x !== ""));
}

function isLongText(v: unknown) {
  if (typeof v === "string") return v.length > 40 && v.includes(" ");
  if (Array.isArray(v)) return v.filter((x) => x !== null).join(", ").length > 40;
  return false;
}

let lastResult: Result | null = null;
let tableWidth = 0;

let lastRender = { title: "", t: 0 };
function render(r: Result) {
  lastResult = r;
  // rapid re-renders of the same view (slider scrubbing) skip the row entrance animation
  const t = performance.now(), title = titleEl.textContent ?? "";
  resultsEl.classList.toggle("no-anim", title.slice(0, 12) === lastRender.title.slice(0, 12) && t - lastRender.t < 900);
  lastRender = { title, t };
  resultsEl.scrollTop = 0;
  (resultsEl.closest(".panel") as HTMLElement | null)?.scrollTo({ top: 0 });
  if (r.error) {
    timingEl.className = "timing err";
    timingEl.textContent = "error";
    resultMetaEl.innerHTML = `<span class="rm-err">query error</span>`;
    resultsEl.innerHTML = `<div class="error" role="alert">${esc(r.error)}</div>`;
    announce("result", `Query error: ${r.error.split("\n")[0]}`);
    return;
  }
  resultMetaEl.innerHTML = `<span class="rm-rows"><b data-to="${r.rows.length}">${r.rows.length}</b> ${r.rows.length === 1 ? "row" : "rows"}</span><span class="rm-ms" title="wall-clock time of db.execute() in this tab">⚡ <b data-to="${r.ms}" data-dp="2">${r.ms.toFixed(2)}</b> ms in WASM</span>`;
  tickTo(resultMetaEl, 520);
  resultMetaEl.classList.remove("flash"); void resultMetaEl.offsetWidth; resultMetaEl.classList.add("flash");
  timingEl.className = "timing";
  timingEl.textContent = `${r.rows.length} rows · ${r.ms.toFixed(2)} ms${r.engineMs !== undefined ? ` (engine ${r.engineMs.toFixed(2)} ms)` : ""}`;
  announce("result", `${titleEl.textContent?.replace(/^\P{L}+/u, "") ?? "Results"}: ${r.rows.length} ${r.rows.length === 1 ? "row" : "rows"} in ${r.ms.toFixed(1)} milliseconds`);
  if (!r.rows.length) {
    resultsEl.innerHTML = `<div class="empty"><div class="empty-ic" aria-hidden="true">∅</div><b>No rows matched</b><span>The query ran fine in ${r.ms.toFixed(2)} ms but returned nothing. Try a preset, drag the time slider, or loosen the <code>WHERE</code> clause.</span></div>`;
    return;
  }
  layoutTable(r);
}

/**
 * Lay the result out so it never needs horizontal scrolling:
 * long prose columns are stacked under their row, then trailing columns
 * fold into a key/value line, and only as a last resort cells may break anywhere.
 */
function layoutTable(r: Result) {
  // `id` columns exist so the graph can highlight rows; they are noise in the table
  const cols = (r.columns.length > 1 ? r.columns.filter((c) => c !== "id") : r.columns)
    .filter((c) => !OPTIONAL_COLS.has(c) || r.rows.some((row) => isPresent(row[c])));
  let long = cols.filter((c) => r.rows.some((row) => isLongText(row[c])));
  let main = cols.filter((c) => !long.includes(c));
  if (!main.length) { main = cols; long = []; }
  const meta: string[] = [];
  const paint = () => {
    resultsEl.innerHTML = tableHtml(r, main, long, meta);
    return resultsEl.querySelector("table")!;
  };
  let t = paint();
  const avail = resultsEl.clientWidth;
  tableWidth = avail;
  if (!avail) return;
  // fold trailing text columns into the key/value line first, then secondary numbers;
  // the first column (the subject) and the last numeric column (usually the score) always stay
  const numeric = (c: string) => r.rows.every((row) => typeof row[c] === "number" || row[c] == null);
  const foldable = () => {
    for (let i = main.length - 1; i >= 1; i--) if (!numeric(main[i])) return i;
    for (let i = 1; i < main.length - 1; i++) if (numeric(main[i])) return i;
    return -1;
  };
  while (t.offsetWidth > avail + 1 && main.length > 2) {
    const i = foldable();
    if (i < 0) break;
    const [c] = main.splice(i, 1);
    if (numeric(c)) meta.push(c); else meta.unshift(c);
    t = paint();
  }
  // first let identifiers break at their dots, only then anywhere
  if (t.offsetWidth > avail + 1) {
    breakIds = true;
    t = paint();
    breakIds = false;
    t.classList.add("loose");
  }
  if (t.offsetWidth > avail + 1) t.classList.add("squeeze");
}

function tdHtml(c: string, v: unknown, max?: number) {
  if ((c === "status" || c === "source") && typeof v === "string") return `<td class="nowrap">${fmt(c, v)}</td>`;
  if (typeof v === "number" && max && max > 0 && v >= 0) {
    // the score column gets a small meter, scaled to the column max
    return `<td class="num score"><span class="meter" aria-hidden="true"><i style="width:${Math.max(6, (v / max) * 100).toFixed(1)}%"></i></span>${cell(v)}</td>`;
  }
  const cls = typeof v === "number" ? "num" : typeof v === "string" && v.length <= 12 && v.includes(" ") ? "nowrap keep" : typeof v === "string" && v.length <= 28 && !v.includes(" ") && !CODE_PATH.test(v) ? "nowrap" : "";
  return `<td${cls ? ` class="${cls}"` : ""}>${fmt(c, v)}</td>`;
}

function tableHtml(r: Result, main: string[], long: string[], meta: string[]) {
  const head = main.map((c) => `<th scope="col"${r.rows.every((row) => typeof row[c] === "number" || row[c] == null) ? ' class="num"' : ""}>${esc(c).replace(/_/g, "_<wbr>")}</th>`).join("");
  const max: Record<string, number> = {};
  for (const c of [...main].reverse()) {
    const nums = r.rows.map((row) => row[c]).filter((v): v is number => typeof v === "number");
    if (nums.length > 1 && nums.length === r.rows.length) { max[c] = Math.max(...nums); break; }
  }
  const body = r.rows.map((row, i) => {
    const tds = main.map((c) => tdHtml(c, row[c], max[c])).join("");
    const longHtml = long.filter((c) => isPresent(row[c]))
      .map((c) => `<div class="long"><span class="k">${esc(c.replace(/_/g, " "))}</span>${fmt(c, row[c])}</div>`).join("");
    const metaHtml = meta.filter((c) => isPresent(row[c]))
      .map((c) => `<span class="kv"><span class="k">${esc(c.replace(/_/g, " "))}</span>${fmt(c, row[c])}</span>`).join("");
    const sub = longHtml || metaHtml
      ? `<tr class="sub"><td colspan="${main.length}">${longHtml}${metaHtml ? `<div class="meta">${metaHtml}</div>` : ""}</td></tr>`
      : "";
    // the file this row is about, so hovering the row rings it on the canvas
    const node = Object.values(row).find((v): v is string => typeof v === "string" && byId.get(v)?.kind === "file");
    const cls = [sub ? "has-sub" : "", row.status === "HIDDEN" ? "trap" : ""].filter(Boolean).join(" ");
    return `<tbody${cls ? ` class="${cls}"` : ""} style="--i:${Math.min(i, 14)}"${node ? ` data-node="${esc(node)}"` : ""}><tr>${tds}</tr>${sub}</tbody>`;
  }).join("");
  return `<table><thead><tr>${head}</tr></thead>${body}</table>`;
}

// ------------------------------------------------------------------ a11y helpers

const srEl = $("sr-status");
const pendingAnnounce = new Map<string, string>();
let announceTimer: number | undefined;
/** Polite screen-reader announcements, coalesced so slider drags and story steps don't flood. */
function announce(channel: "story" | "result", msg: string) {
  pendingAnnounce.set(channel, msg);
  window.clearTimeout(announceTimer);
  announceTimer = window.setTimeout(() => {
    srEl.textContent = [pendingAnnounce.get("story"), pendingAnnounce.get("result")].filter(Boolean).join(". ");
    pendingAnnounce.clear();
  }, 500);
}

/** Highlight every graph node whose id appears in the result rows. */
function highlightFrom(r: Result, kinds?: GEdge["kind"][]) {
  pulse = new Set();
  if (r.error || !r.rows.length) { highlight = null; setHot(null); return; }
  const ids = new Set<string>();
  const visit = (v: unknown) => {
    if (typeof v === "string" && byId.has(v)) ids.add(v);
    else if (Array.isArray(v)) v.forEach(visit);
  };
  r.rows.forEach((row) => Object.values(row).forEach(visit));
  if (!ids.size) { highlight = null; setHot(null); focusOn(null); return; }
  const es = new Set<GEdge>();
  for (const e of edges) {
    if (ids.has(e.a.id) && ids.has(e.b.id) && (!kinds || kinds.includes(e.kind))) es.add(e);
  }
  highlight = ids;
  setHot(es);
  focusOn(ids);
}

function runInEditor(query: string, title: string, explain: string, kinds?: GEdge["kind"][], p: Record<string, unknown> = {}) {
  callout = null;
  quietLabels = false;
  gapHint = null;
  soft = null;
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

function stopScrub() { ttSpot = null; if (asOfPlay.classList.contains("on")) setScrubbing(false); }

function runPreset(name: string) {
  stopScrub();
  const p = PRESETS[name];
  setPreset(name);
  believedAt = null;
  asOfInput.value = asOfInput.max;
  updateAsOfLabel();
  const r = runInEditor(p.query, p.title, p.explain, p.edges);
  if (name === "blast" && !r.error) highlight?.add(BLAST_TARGET);
  if (name === "blast" && highlight) {
    const t = byId.get(BLAST_TARGET)!;
    setHot(new Set(edges.filter((e) => (e.a === t || e.b === t) && highlight!.has(e.a.id) && highlight!.has(e.b.id))));
    pulse = new Set([BLAST_TARGET]);
    focusOn(highlight);
  }
}

// ------------------------------------------------------------------ time travel

const asOfInput = $<HTMLInputElement>("asof");
const DAY0 = Date.UTC(2026, 10, 10); // 2026-11-10, a few days before the first lesson

const dayOf = (iso: string) => Math.floor((Date.parse(iso.slice(0, 10)) - DAY0) / 86400000);

function updateAsOfLabel() {
  const d = new Date(DAY0 + Number(asOfInput.value) * 86400000);
  asOf = d.toISOString().slice(0, 10);
  $("asof-label").textContent = Number(asOfInput.value) === Number(asOfInput.max) ? `${asOf} (now)` : asOf;
  asOfInput.style.setProperty("--fill", `${((Number(asOfInput.value) / Number(asOfInput.max)) * 100).toFixed(1)}%`);
  const cur = document.getElementById("spark-cur");
  if (cur) {
    const x = ((Number(asOfInput.value) + 0.5) / (Number(asOfInput.max) + 1)) * 320;
    cur.setAttribute("transform", `translate(${x.toFixed(1)},0)`);
    document.getElementById("spark-future")?.setAttribute("x", (x + 5).toFixed(1));
  }
}

/** Lessons recorded / closed per day, straight from Cypher, drawn as a strip above the slider. */
function buildSpark() {
  const rec = must("MATCH (l:Lesson) RETURN toString(date(l.recordedAt)) AS day, count(*) AS n ORDER BY day").rows;
  const clo = must("MATCH (l:Lesson) WHERE l.closedAt IS NOT NULL RETURN toString(date(l.closedAt)) AS day, count(*) AS n ORDER BY day").rows;
  const days = Number(asOfInput.max) + 1, bw = 320 / days;
  const max = Math.max(1, ...rec.map((r) => Number(r.n)));
  const bars = rec.map((r) => {
    const d = dayOf(String(r.day)), hgt = 4 + (Number(r.n) / max) * 18;
    return d < 0 || d >= days ? "" : `<rect class="sp-rec" x="${(d * bw + 1.5).toFixed(1)}" y="${(26 - hgt).toFixed(1)}" width="${(bw - 3).toFixed(1)}" height="${hgt.toFixed(1)}" rx="1.5"><title>${r.day}: ${r.n} lesson(s) recorded</title></rect>`;
  }).join("");
  const closes = clo.map((r) => {
    const d = dayOf(String(r.day));
    return d < 0 || d >= days ? "" : `<rect class="sp-clo" x="${(d * bw + 1.5).toFixed(1)}" y="29" width="${(bw - 3).toFixed(1)}" height="${(3 + 4 * Number(r.n)).toFixed(1)}" rx="1.5"><title>${r.day}: ${r.n} belief(s) superseded</title></rect>`;
  }).join("");
  $("asof-spark").innerHTML = `<svg viewBox="0 0 320 42" preserveAspectRatio="none" aria-hidden="true">
    <line class="sp-base" x1="0" x2="320" y1="27.5" y2="27.5"/>${bars}${closes}
    <rect id="spark-future" class="sp-future" x="320" y="0" width="320" height="42"/>
    <g id="spark-cur"><line class="sp-cur" x1="0" x2="0" y1="0" y2="42"/></g></svg>`;
  updateAsOfLabel();
}

type Lesson = Seed["lessons"][number];
const lessonOf = (id: string) => (byId.get(id)?.kind === "lesson" ? (byId.get(id)!.meta as unknown as Lesson) : undefined);
const baseName = (p: string) => p.split("/").pop()!;
/** Short, human label for a lesson: "fixup · route.rs" for mined lessons, the slot for the rest. */
const lessonTag = (l: Lesson) => (l.kind ? `${l.kind} · ${baseName(l.file)}` : l.slot);
/** "26 d", "27 h", "87 min" between two ISO instants. */
function span(a: string, b: string) {
  const m = (Date.parse(b) - Date.parse(a)) / 60000;
  return m >= 2 * 1440 ? `${Math.round(m / 1440)} d` : m >= 120 ? `${Math.round(m / 60)} h` : `${Math.max(1, Math.round(m))} min`;
}
const shaLink = (sha: string) => `<a class="sha" href="${GH}${esc(sha)}" target="_blank" rel="noopener" title="${esc(sha)}">${esc(sha.slice(0, 7))}</a>`;
const clip = (s: string, n: number) => (s.length > n ? s.slice(0, n - 1).trimEnd() + "…" : s);

interface TTEv { day: string; kind: "new" | "gone" | "fix"; ids: string[]; by?: string; seq: number }
let ttPrev: { day: number; at: string } | null = null;
let ttLog: TTEv[] = [];
let ttSeq = 0;
let lastBeliefCount = 0;
/**
 * Story mode for the replay: the files whose beliefs get superseded are framed and lit,
 * and the most telling supersession of a mined lesson so far is pinned in a callout.
 */
let ttSpot: { files: string[]; ids: Set<string>; best: { rank: number; id: string; html: string } | null } | null = null;

/** Everything recorded or closed in (from, to]: catches same-day fix-up chains the day-end as-of view never sees. */
const TT_EVENTS = `MATCH (l:Lesson)
WHERE (l.recordedAt > datetime($from) AND l.recordedAt <= datetime($to))
   OR (l.closedAt > datetime($from) AND l.closedAt <= datetime($to))
OPTIONAL MATCH (n:Lesson)-[:SUPERSEDES]->(l)
RETURN l.id AS id, n.id AS by,
       l.closedAt IS NOT NULL AND l.closedAt > datetime($from) AND l.closedAt <= datetime($to) AS closed
ORDER BY l.recordedAt`;

function ttEvents(from: string, to: string, day: string) {
  const rows = must(TT_EVENTS, { from, to }).rows;
  const closed = rows.filter((x) => x.closed === true);
  const closedIds = new Set(closed.map((x) => String(x.id)));
  const byIds = new Set(closed.map((x) => x.by).filter(Boolean).map(String));
  const out: TTEv[] = [];
  // one chip per (verb, lesson tag): a same-day fix-up chain on one file is one event
  const groups = new Map<string, TTEv>();
  for (const x of closed) {
    const l = lessonOf(String(x.id));
    if (!l) continue;
    const kind = x.by ? "fix" : "gone";
    const key = kind + lessonTag(l);
    const g = groups.get(key);
    if (g) g.ids.push(l.id);
    else { const e: TTEv = { day, kind, ids: [l.id], by: x.by ? String(x.by) : undefined, seq: 0 }; groups.set(key, e); out.push(e); }
  }
  const learned = rows.filter((x) => !closedIds.has(String(x.id)) && !byIds.has(String(x.id))).map((x) => String(x.id));
  if (learned.length) out.push({ day, kind: "new", ids: learned, seq: 0 });
  // corrections last, so they are the newest in the feed
  out.sort((p, q) => (p.kind === "new" ? 0 : 1) - (q.kind === "new" ? 0 : 1));
  out.forEach((e) => (e.seq = ++ttSeq));
  return out;
}

function evHtml(e: TTEv, fresh: boolean) {
  const l = lessonOf(e.ids[0]);
  if (!l) return "";
  const mined = e.kind !== "new" && l.source === "git-mined";
  let body: string;
  if (e.kind === "new") {
    if (e.ids.length === 1) body = `learned <b>${esc(lessonTag(l))}</b>`;
    else {
      const by = new Map<string, number>();
      e.ids.forEach((id) => { const m = lessonOf(id); const k = m?.kind ?? "seed"; by.set(k, (by.get(k) ?? 0) + 1); });
      const top = [...by].sort((p, q) => q[1] - p[1]).slice(0, 2).map(([k, n]) => `${n} ${k}`).join(", ");
      body = by.size === 1 ? `learned <b>${e.ids.length} ${esc([...by.keys()][0])}</b>` : `learned <b>${e.ids.length}</b> <span class="ev-s">· ${esc(top)}</span>`;
    }
  } else {
    const verb = e.kind === "gone" ? "closed" : l.source === "git-mined" ? "superseded" : "corrected";
    const held = l.closedAt ? `<span class="ev-s">after ${span(l.validFrom, l.closedAt)}</span>` : "";
    body = `${mined ? '<span class="ev-m" title="mined from git">⛏</span>' : ""}${verb} <b>${esc(lessonTag(l))}</b>${e.ids.length > 1 ? ` ×${e.ids.length}` : ""} ${held}`;
  }
  return `<span class="ev ${e.kind}${mined ? " mined" : ""}${fresh ? " fresh" : ""}"><i>${e.day.slice(5)}</i>${body}</span>`;
}

/** Feed shows corrections first (up to 4), topped up with the latest "learned" batch; newest first. */
function feedHtml(freshFrom: number) {
  const corr = ttLog.filter((e) => e.kind !== "new");
  const learn = ttLog.filter((e) => e.kind === "new");
  const last = <T,>(a: T[], n: number) => (n > 0 ? a.slice(-n) : []);
  const nCorr = Math.min(corr.length, learn.length ? 3 : 4);
  const pick = [...last(corr, nCorr), ...last(learn, 4 - nCorr)];
  const show = pick.sort((p, q) => q.seq - p.seq).slice(0, 4);
  return show.length ? `<div class="tt-feed" aria-hidden="true">${show.map((e) => evHtml(e, e.seq > freshFrom)).join("")}</div>` : "";
}

function supersessionCallout(e: TTEv) {
  const l = lessonOf(e.ids[e.ids.length - 1])!, n = e.by ? lessonOf(e.by) : undefined;
  const sha = n?.commits?.[n.commits.length - 1];
  return `<div class="co-k">⛏ mined from git · superseded</div>
    <div class="co-t">${esc(baseName(l.file))} <span>·</span> ${esc(l.slot.startsWith("git.missed-partner:") ? `missed partner ${baseName(l.slot)}` : l.slot)}</div>
    <div class="co-stats"><span>believed <b>${l.validFrom.slice(5, 10)}</b> → closed <b>${l.closedAt!.slice(5, 10)}</b></span><span>held <b>${span(l.validFrom, l.closedAt!)}</b></span></div>
    ${n ? `<div class="co-w"><span class="co-wk">closed by later history</span> ${sha ? shaLink(sha) + " " : ""}${esc(clip(n.summary, 150))}</div>` : ""}`;
}

function timeTravel() {
  updateAsOfLabel();
  setPreset(null);
  const q = `MATCH (l:Lesson)-[:APPLIES_TO]->(f:File)
WHERE l.recordedAt <= datetime($asOf)
  AND (l.closedAt IS NULL OR l.closedAt > datetime($asOf))
RETURN l.slot AS slot, l.summary AS belief, f.path AS file, l.id AS lesson
ORDER BY slot`;
  const at = `${asOf}T23:59:59Z`;
  const r = runInEditor(q, `🕰️ Beliefs as of ${asOf}`, `Bi-temporal <b>as-of</b> query: lessons recorded on or before <b>${asOf}</b> and not yet closed at that instant. Press ▶ or drag the slider to watch later history close earlier beliefs.`, ["applies"], { asOf: at });
  believedAt = new Set(r.rows.map((x) => String(x.lesson)));
  // what changed since the previous instant we looked at (a real Cypher query over both timelines)
  const day = Number(asOfInput.value);
  const freshFrom = ttSeq;
  let evs: TTEv[] = [];
  if (!ttPrev || day < ttPrev.day) ttLog = [];
  else if (day > ttPrev.day) {
    evs = ttEvents(ttPrev.at, at, asOf!);
    ttLog.push(...evs);
    ttLog = ttLog.slice(-40);
  }
  ttPrev = { day, at };
  if (ttSpot) {
    const spot = ttSpot;
    highlight = new Set([...spot.files, ...[...believedAt].filter((id) => spot.ids.has(id))]);
    setHot(new Set(edges.filter((e) => e.kind === "applies" && highlight!.has(e.a.id) && highlight!.has(e.b.id))));
    for (const e of evs) {
      if (e.kind !== "fix") continue;
      const l = lessonOf(e.ids[0]);
      if (!l || l.source !== "git-mined" || !spot.ids.has(l.id)) continue;
      const rank = l.kind === "churn" ? 1 : 2;
      if (!spot.best || rank >= spot.best.rank) spot.best = { rank, id: l.file, html: supersessionCallout(e) };
    }
    const hit = evs.filter((e) => e.kind !== "new").map((e) => lessonOf(e.ids[0])?.file).filter((f): f is string => !!f);
    if (hit.length) { pulse = new Set(hit); if (motion()) hit.forEach((f) => bursts.push({ id: f, t0: performance.now(), color: "#ffd166" })); }
    callout = spot.best ? { id: spot.best.id, html: spot.best.html, at: 0, tone: "gold" } : { id: spot.files[0], html: "", at: Infinity };
    if (!userMoved) focusOn(spot.files.concat([...spot.ids]), 50);
  } else if (!userMoved) {
    // keep the camera still while the month plays: frame every lesson that ever exists, not just today's
    focusOn(seed.lessons.map((l) => l.id).concat(seed.lessons.map((l) => l.file)));
  }
  explainEl.insertAdjacentHTML("beforeend", feedHtml(freshFrom));
  const countEl = $("asof-count");
  countEl.textContent = `${believedAt.size} beliefs`;
  if (believedAt.size !== lastBeliefCount) { countEl.classList.remove("bump"); void countEl.offsetWidth; countEl.classList.add("bump"); }
  lastBeliefCount = believedAt.size;
}

/** Story step: frame the files where later history closed a belief, then replay the month. */
function replayMonth(tok: number) {
  const files = must(`MATCH (:Lesson)-[:SUPERSEDES]->(o:Lesson)-[:APPLIES_TO]->(f:File) RETURN DISTINCT f.path AS file`).rows.map((x) => String(x.file));
  const ids = new Set(seed.lessons.filter((l) => files.includes(l.file)).map((l) => l.id));
  ttSpot = { files, ids, best: null };
  pulse = new Set();
  scrub(true, 180, () => tok === storyToken);
}

let scrubTimer: number | undefined;
const asOfPlay = $<HTMLButtonElement>("asof-play");
function setScrubbing(on: boolean) {
  window.clearTimeout(scrubTimer);
  asOfPlay.classList.toggle("on", on);
  asOfPlay.setAttribute("aria-pressed", String(on));
  asOfPlay.innerHTML = on ? '<span aria-hidden="true">❚❚</span>' : '<span aria-hidden="true">▶</span>';
  asOfPlay.setAttribute("aria-label", on ? "Pause time travel" : "Play time travel through the month");
}
/** Auto-scrub the as-of date one day at a time (the ▶ next to the slider, and story step 6). */
function scrub(fromStart: boolean, stepMs = 260, guard: () => boolean = () => true) {
  if (fromStart || Number(asOfInput.value) >= Number(asOfInput.max)) { asOfInput.value = "0"; ttPrev = null; }
  setScrubbing(true);
  timeTravel();
  const stepDay = () => {
    if (!guard()) { setScrubbing(false); return; }
    asOfInput.value = String(Number(asOfInput.value) + 1);
    timeTravel();
    if (Number(asOfInput.value) < Number(asOfInput.max)) scrubTimer = window.setTimeout(stepDay, stepMs);
    else setScrubbing(false);
  };
  scrubTimer = window.setTimeout(stepDay, stepMs * 2);
}

// ------------------------------------------------------------------ review a change

const REVIEW_QUERY = `MATCH (f:File)-[r:CO_CHANGED_WITH]-(o:File)
WHERE f.path IN $changed AND NOT o.path IN $changed
WITH o, sum(r.confidence) AS score, max(r.count) AS together, collect(r.hidden) AS hs
WITH o, score, together, all(h IN hs WHERE h) AS hidden,
     COUNT { (o)-[:IMPORTS]-(x:File) WHERE x.path IN $changed }
   + COUNT { (o)-[:CONTAINS]->(:Symbol)-[:CALLS]-(:Symbol)<-[:CONTAINS]-(x:File)
             WHERE x.path IN $changed } AS code_links
OPTIONAL MATCH (l:Lesson)-[:APPLIES_TO]->(o) WHERE l.closedAt IS NULL
RETURN CASE WHEN hidden AND code_links = 0 THEN 'HIDDEN' ELSE 'linked' END AS status,
       o.path AS forgot, l.summary AS agent_warning, l.id AS id
ORDER BY status, score DESC, forgot LIMIT 15`;

const changeSet: string[] = [BLAST_TARGET];

function renderChips() {
  $("chips").innerHTML = changeSet.map((p, i) => `<span class="chip" title="${esc(p)}"><span>${esc(p.split("/").slice(-2).join("/"))}</span><button data-i="${i}" title="Remove" aria-label="Remove ${esc(p)} from the change">✕</button></span>`).join("");
  $("chips").querySelectorAll<HTMLButtonElement>("button").forEach((b) => b.addEventListener("click", () => { changeSet.splice(Number(b.dataset.i), 1); renderChips(); }));
}

function addToChange(path: string) {
  if (byId.get(path)?.kind === "file" && !changeSet.includes(path)) changeSet.push(path);
  renderChips();
}

function reviewChange() {
  if (!changeSet.length) return;
  stopScrub();
  setPreset(null);
  const r = runInEditor(REVIEW_QUERY, "What did this change forget?",
    `Co-change partners of your <b>${changeSet.length}</b> changed file(s) that are <b>not</b> in the change. <b>HIDDEN</b> ones have no IMPORTS or CALLS to any changed file: no compiler or static analysis will point you to them. This Cypher preset uses the core subgraph. <a href="./">Run the full Rust review</a> for ranked suggestions and tests.`,
    ["cochange", "applies"], { changed: changeSet });
  if (!r.error) {
    changeSet.forEach((p) => highlight?.add(p));
    setHot(new Set(edges.filter((e) => highlight!.has(e.a.id) && highlight!.has(e.b.id) && (e.kind === "applies" || changeSet.includes(e.a.id) || changeSet.includes(e.b.id)))));
    pulse = new Set(r.rows.filter((x) => x.status === "HIDDEN").map((x) => String(x.forgot)));
    focusOn(highlight!);
  }
  return r;
}

// ------------------------------------------------------------------ story mode

interface Step { title: string; text: string | (() => string); ms: number; run: (token: number) => void }

const TRAP_QUERY = `MATCH (t:File {path: $target})-[r:CO_CHANGED_WITH]-(o:File)
WHERE r.hidden
OPTIONAL MATCH (l:Lesson)-[:APPLIES_TO]->(o) WHERE l.closedAt IS NULL
RETURN o.path AS hidden_trap, r.count AS commits, l.summary AS agent_warning,
       l.id AS id
ORDER BY r.confidence DESC, r.count DESC`;

/**
 * The hidden-trap "moment": first what the import graph sees around the target,
 * then the invisible co-change coupling ignites, then a callout pins the evidence.
 * Everything drawn comes from the TRAP_QUERY result and the hydrated graph.
 */
function revealTraps(tok: number) {
  setPreset(null);
  const r = runInEditor(TRAP_QUERY, "Hidden traps around plan_node/mod.rs", "Co-change edges with <b>no IMPORTS and no CALLS</b> behind them (checked on the full 159k-edge graph and stored on the edge as <code>r.hidden</code>), joined to active agent lessons on the far side.", ["cochange", "applies"], { target: BLAST_TARGET });
  if (r.error || !highlight) return;
  const t = byId.get(BLAST_TARGET)!;
  const traps = new Set(r.rows.map((x) => String(x.hidden_trap)));
  const imp = edges.filter((e) => e.kind === "imports" && (e.a === t || e.b === t));
  const impNb = imp.map((e) => (e.a === t ? e.b.id : e.a.id)).filter((id) => !traps.has(id));
  highlight.add(BLAST_TARGET);
  impNb.forEach((id) => highlight!.add(id));
  const trapEdges = edges.filter((e) => e.kind === "cochange" && e.hidden && (e.a === t || e.b === t) && traps.has(e.a === t ? e.b.id : e.a.id));
  const applies = edges.filter((e) => e.kind === "applies" && highlight!.has(e.a.id) && highlight!.has(e.b.id));
  const REVEAL = motion() ? 2300 : 0;
  setHot(new Set([...imp, ...trapEdges, ...applies]), (e) => (e.kind === "imports" ? 0 : e.kind === "cochange" ? REVEAL : REVEAL + 900));
  pulse = new Set([BLAST_TARGET]);
  const wire = r.rows.find((x) => String(x.hidden_trap).endsWith("/plan_wire.rs")) ?? r.rows[0];
  const at = performance.now();
  gapHint = { a: BLAST_TARGET, b: String(wire.hidden_trap), until: at + REVEAL };
  const ignite = () => {
    if (tok !== storyToken) return;
    soft = new Set(impNb); // the import neighbourhood steps back; the traps step forward
    pulse = new Set(r.rows.filter((x) => x.id).map((x) => String(x.hidden_trap)));
  };
  if (REVEAL) window.setTimeout(ignite, REVEAL); else ignite();
  const warn = wire.agent_warning ? String(wire.agent_warning) : "";
  callout = {
    id: String(wire.hidden_trap),
    at: REVEAL ? at + REVEAL + 900 : at,
    html: `<div class="co-k">Hidden trap · invisible to static analysis</div>
      <div class="co-t">${esc(String(wire.hidden_trap).split("/").pop()!)} <span aria-hidden="true">⇄</span> ${esc(BLAST_TARGET.split("/").slice(-2).join("/"))}</div>
      <div class="co-stats"><span><b>${esc(String(wire.commits))}</b> commits together</span><span><b>0</b> IMPORTS</span><span><b>0</b> CALLS</span></div>
      ${warn ? `<div class="co-w"><span class="co-wk">⚠ agent warning</span> ${esc(warn.length > 150 ? warn.slice(0, 147) + "…" : warn)}</div>` : ""}`,
  };
  focusOn(highlight);
}

const RECALL_QUERY = `MATCH (l:Lesson)
SEARCH l IN (VECTOR INDEX lesson_embedding FOR vector($q, 256, FLOAT32)
             WHERE l.closedAt IS NULL LIMIT 20)
SCORE AS score
WITH l, score WHERE score >= $min
MATCH (l)-[:APPLIES_TO]->(f:File)
RETURN round(score * 1000) / 1000 AS score, l.slot AS slot,
       l.summary AS lesson, f.path AS file, l.id AS id
ORDER BY score DESC`;
const RECALL_TEXT = "is it safe to delete old WAL segments to save disk space?";
/** Same floor and lexical gate as the Rust recall (src/queries.rs MIN_SCORE / LEXICAL_GATE_BELOW). */
const RECALL_MIN = 0.575;
const RECALL_GATE_BELOW = 0.66;
const RECALL_LIMIT = 5;

/** A mid-score hit must share a word (or its first four letters) with the question: hashed 3-gram collisions don't. */
function sharesTerm(qTerms: string[], l: Lesson) {
  if (!qTerms.length) return true;
  const terms = new Set(tokenize(`${l.summary} ${l.slot} ${l.error_type} ${l.file}`));
  const stem = (t: string) => Array.from(t).slice(0, 4).join("");
  const stems = new Set([...terms].filter((t) => Array.from(t).length >= 4).map(stem));
  return qTerms.some((q) => terms.has(q) || (Array.from(q).length >= 4 && stems.has(stem(q))));
}

function recall(text: string) {
  stopScrub();
  setPreset(null);
  const q = embed(text);
  const qTerms = tokenize(text.trim()).filter((t) => Array.from(t).length >= 3);
  callout = null; gapHint = null; soft = null; quietLabels = false;
  editor.value = RECALL_QUERY;
  params = { q, min: RECALL_MIN };
  titleEl.textContent = "Semantic recall (active lessons only)";
  const r = run(RECALL_QUERY, params);
  let gated = 0;
  if (!r.error) {
    const keep = r.rows.filter((x) => {
      const l = lessonOf(String(x.id));
      const ok = Number(x.score) >= RECALL_GATE_BELOW || !l || sharesTerm(qTerms, l);
      if (!ok) gated++;
      return ok;
    });
    r.rows = keep.slice(0, RECALL_LIMIT);
  }
  explainEl.innerHTML = `<code>$q</code> = 256-dim embedding of “${esc(text)}”, computed in your browser by the same pure embedder as the Rust CLI. Superseded lessons are filtered <b>inside</b> the vector index scan (<code>WITH [l.closedAt]</code>). Like the CLI, hits need score ≥ ${RECALL_MIN}, and below ${RECALL_GATE_BELOW} must share a word with the question${gated ? `: <b>${gated}</b> hash-collision ${gated === 1 ? "hit" : "hits"} dropped` : ""}.`;
  render(r);
  if (!r.error && !r.rows.length) {
    resultsEl.innerHTML = `<div class="empty"><div class="empty-ic" aria-hidden="true">∅</div><b>Nothing in memory about that</b><span>No active lesson is close enough to “${esc(text)}”${gated ? `: the ${gated} nearest ${gated === 1 ? "vector was a hash collision" : "vectors were hash collisions"} sharing no word with the question` : ""}. Recall stays quiet instead of guessing.</span></div>`;
  }
  highlightFrom(r, ["applies"]);
  return r;
}

const MINED_KINDS_QUERY = `MATCH (l:Lesson) WHERE l.source = 'git-mined'
RETURN l.kind AS kind, count(*) AS lessons ORDER BY lessons DESC, kind`;
const MINED_QUERY = `MATCH (l:Lesson)-[:APPLIES_TO]->(f:File {path: $target})
WHERE l.source = 'git-mined' AND l.kind = 'missed-partner'
MATCH (p:File) WHERE l.slot = 'git.missed-partner:' + p.path
RETURN l.source AS source, l.kind AS kind, p.path AS forgot,
       l.commits AS commits, l.summary AS lesson, l.link AS evidence,
       f.path AS file, l.id AS id`;
const KIND_NAME: Record<string, string> = { fixup: "fix-ups", churn: "churn bursts", ticket: "ticket trails", "missed-partner": "missed partners", revert: "reverts" };

/** Mined-lesson counts by kind, straight from Cypher. */
function minedKinds() {
  const r = run(MINED_KINDS_QUERY);
  const rows = r.error ? [] : r.rows.map((x) => ({ kind: String(x.kind), n: Number(x.lessons) }));
  return { rows, total: rows.reduce((a, x) => a + x.n, 0) };
}
function minedSentence() {
  const { rows, total } = minedKinds();
  return { total, list: rows.map((x) => `${x.n} ${KIND_NAME[x.kind] ?? x.kind}`).join(", ") };
}
/** The mined lesson that backs the hero trap, with the facts the story tells about it. */
function heroMined() {
  const r = run(MINED_QUERY, { target: BLAST_TARGET });
  const row = r.error ? undefined : r.rows[0];
  const l = row ? lessonOf(String(row.id)) : undefined;
  if (!row || !l?.commits || l.commits.length < 2) return null;
  const dates = l.commit_dates ?? [];
  const ticket = /same ticket ([A-Z][A-Z0-9]*-\d+)/.exec(l.link ?? "")?.[1];
  return { r, l, partner: String(row.forgot), first: l.commits[0], fix: l.commits[l.commits.length - 1], lag: dates.length >= 2 ? span(dates[0], dates[dates.length - 1]) : "", day: (dates[0] ?? l.validFrom).slice(5, 10), ticket };
}

/**
 * "This memory is real": a wide shot of every lesson mined from git, then the camera
 * closes in on the one that backs the hero trap, with its commits as links.
 */
function showMined(tok: number) {
  stopScrub();
  setPreset(null);
  believedAt = null;
  const h = heroMined();
  const { rows, total } = minedKinds();
  const r = runInEditor(MINED_QUERY, "⛏ This memory is real", `<b>${total}</b> lessons mined from Relate's own <code>git log</code> by <code>repocortex mine</code>: no LLM, every one tied to its commits. Counted live:<div class="mined-kinds">${rows.map((x) => `<span><b>${x.n}</b>${esc(KIND_NAME[x.kind] ?? x.kind)}</span>`).join("")}</div>`, ["applies"], { target: BLAST_TARGET });
  if (r.error || !h) return;
  const mined = seed.lessons.filter((l) => l.source === "git-mined");
  // wide shot: every mined lesson lights up on its file
  const wide = new Set([...mined.map((l) => l.id), ...mined.map((l) => l.file)]);
  highlight = wide;
  soft = new Set(mined.map((l) => l.file));
  setHot(new Set(edges.filter((e) => e.kind === "applies" && wide.has(e.a.id) && wide.has(e.b.id))), () => 0);
  pulse = new Set();
  quietLabels = true;
  focusOn(wide, 40);
  const close = () => {
    if (tok !== storyToken) return;
    quietLabels = false;
    const t = byId.get(BLAST_TARGET)!, p = byId.get(h.partner);
    const spot = new Set([BLAST_TARGET, h.partner, h.l.id]);
    highlight = new Set([...spot, ...mined.map((l) => l.id), ...mined.map((l) => l.file)]);
    soft = new Set([...highlight].filter((id) => !spot.has(id)));
    setHot(new Set(edges.filter((e) => (e.kind === "applies" && e.a.id === h.l.id) || (e.kind === "cochange" && ((e.a === t && e.b === p) || (e.b === t && e.a === p))))));
    pulse = new Set([h.l.id, h.partner]);
    if (motion() && p) bursts.push({ id: h.partner, t0: performance.now() + 600, color: "#ffd166" });
    const ev = (h.l.evidence ?? "").split(" -> ");
    callout = {
      id: h.partner, tone: "gold", at: performance.now() + (motion() ? 700 : 0),
      html: `<div class="co-k">⛏ mined from git · missed partner</div>
        <div class="co-t">${esc(BLAST_TARGET.split("/").slice(-2).join("/"))} <span>⇄</span> ${esc(baseName(h.partner))}</div>
        <div class="co-chain"><span class="row">${shaLink(h.first)}<em>${h.day}</em><span>changed mod.rs only</span></span><span class="row">${shaLink(h.fix)}<em class="lag">+${esc(h.lag)}</em><span>fixed ${esc(baseName(h.partner))}</span></span></div>
        ${ev.length === 2 ? `<div class="co-ev">${h.ticket ? `<span class="co-wk">same ticket ${esc(h.ticket)}</span><br/>` : ""}<b>${esc(clip(ev[0], 70))}</b><br/>→ <b>${esc(clip(ev[1], 80))}</b></div>` : ""}`,
    };
    focusOn(spot, 60, 1.7);
  };
  if (motion()) window.setTimeout(close, 2400); else close();
}

let storyToken = 0;
let storyIdx = -1;
let storyPaused = false;
let storyTimer: number | undefined;
/** Which story control had focus, so keyboard users keep their place when the card re-renders. */
let storyFocus: string | null = null;
const storyEl = $("story");

const STEPS: Step[] = [
  {
    title: "relatedb/relate, as one living graph",
    text: "RepoCortex parsed every file, symbol, call and commit of <b>relatedb/relate</b> into a single 24 MB Relate file: <b>46k nodes, 159k edges</b> from 1,479 commits. What you see is its riskiest slice, running <b>inside your browser</b> on Relate WebAssembly. Every panel is a real Cypher query.",
    ms: 7000,
    run: () => { setPreset(null); believedAt = null; highlight = null; setHot(null); pulse = new Set(); focusOn(null, 40); },
  },
  {
    title: "Where will the next change hurt?",
    text: "Risk = git churn × import fan-in × call fan-in × co-change × open agent warnings, computed live in WASM. Bigger circles are more dangerous files.",
    ms: 6500,
    run: () => runPreset("hotspots"),
  },
  {
    title: "An agent is about to edit plan_node/mod.rs",
    text: "Before touching the code that produces every EXPLAIN/PROFILE plan, it asks for the <b>blast radius</b>: one query unions IMPORTS (2 hops), CALLS into its symbols and git co-change. That's everything that could break.",
    ms: 7000,
    run: () => runPreset("blast"),
  },
  {
    title: "…but the import graph lies",
    text: "<b>plan_wire.rs</b> and <b>plan_keys.rs</b> live in another crate (relate-model) and neither is imported or called by plan_node/mod.rs, yet <b>13 commits</b> had to change both: they decode the plan it produces. Static analysis can't see this trap. An agent already got burned here, and its warning surfaces <b>before</b> the edit.",
    ms: 11000,
    run: (tok) => revealTraps(tok),
  },
  {
    title: "This memory is real",
    text: () => {
      const m = minedSentence(), h = heroMined();
      return `<span class="gold">⛏ ${m.total} lessons</span> were mined from Relate's own git history, no LLM involved: ${m.list}.${h ? ` That trap is one of them: <b>${h.first.slice(0, 7)}</b> changed plan_node/mod.rs but not ${esc(baseName(h.partner))}; <b>${h.lag}</b> later <b>${h.fix.slice(0, 7)}</b>${h.ticket ? ` (${h.ticket})` : ""} had to fix it.` : ""}`;
    },
    ms: 9500,
    run: (tok) => showMined(tok),
  },
  {
    title: "Before committing: what did I forget?",
    text: "The same check runs on a whole change set, here just plan_node/mod.rs. <b>HIDDEN</b> partners have no import or call to anything you touched, so no compiler, test or static analysis will point at them. Shift-click files to build your own change.",
    ms: 7000,
    run: () => { changeSet.splice(0, changeSet.length, BLAST_TARGET); renderChips(); reviewChange(); },
  },
  {
    title: "Memory that knows when it was wrong",
    text: "Every lesson has <b>valid time</b> and <b>transaction time</b>. Replaying the month: when later commits contradict a lesson, it is <b>closed</b> at that commit's date and linked by <code>SUPERSEDES</code>, atomically, in one transaction. Old beliefs stay queryable as-of any day.",
    ms: 9000,
    run: (tok) => replayMonth(tok),
  },
  {
    title: "Ask in plain English",
    text: "Your question is embedded <b>in the browser</b> (a bit-exact TS port of the Rust embedder) and sent to <code>SEARCH … VECTOR INDEX</code>. The old advice to <i>delete WAL segments</i> was superseded, so it is filtered <b>inside the index scan</b> and can never come back.",
    ms: 8500,
    run: () => {
      $<HTMLInputElement>("recall").value = RECALL_TEXT;
      const r = recall(RECALL_TEXT);
      const hit = r.rows.find((x) => x.slot === "checkpoint.compaction") ?? r.rows[0];
      if (!r.error && hit) pulse = new Set([String(hit.id)]);
    },
  },
  {
    title: "Your turn",
    text: () => `Full audit trail of what every agent believed and who corrected it, including <b>${minedSentence().total} lessons mined from Relate's own reverts and fix-ups</b>, each linked to its commits. The same graph powers an <b>MCP server</b> and a <b>Claude Code hook</b> that warns before every edit. Backtested on Relate's last 60 commits, its learned ranker puts the file you forgot in the top 5 <b>52%</b> of the time, <b>2.4×</b> the import graph. Now edit the Cypher, click a file, or drag the slider.`,
    ms: 0,
    run: () => runPreset("lessons"),
  },
];

const CHAPTERS = ["The graph", "Hotspots", "Blast radius", "Hidden trap", "Mined memory", "Review", "Time travel", "Recall", "Your turn"];
function renderStory() {
  if (storyIdx < 0) { storyEl.hidden = true; return; }
  const s = STEPS[storyIdx];
  storyEl.hidden = false;
  storyEl.innerHTML = `<div class="story-head"><span class="story-n"><b>${String(storyIdx + 1).padStart(2, "0")}</b><span class="story-of"> / ${String(STEPS.length).padStart(2, "0")}</span></span><span class="story-ch">${CHAPTERS[storyIdx] ?? ""}</span>
    <span class="story-ctl"><button data-s="prev" title="Back (←)" aria-label="Previous step"${storyIdx === 0 ? " disabled" : ""}>◀</button><button data-s="pause" title="${storyPaused ? "Resume" : "Pause"}" aria-label="${storyPaused ? "Resume story" : "Pause story"}" aria-pressed="${storyPaused}"${s.ms ? "" : " disabled"}>${storyPaused ? "▶" : "❚❚"}</button><button data-s="next" title="Next (→)" aria-label="Next step"${storyIdx === STEPS.length - 1 ? " disabled" : ""}>▶▶</button><button data-s="close" title="Close (Esc)" aria-label="Close story">✕</button></span></div>
    <h3>${s.title}</h3><p>${typeof s.text === "function" ? s.text() : s.text}</p>
    <div class="story-bar" aria-hidden="true">${STEPS.map((_, j) => j < storyIdx ? '<span class="done"></span>' : j > storyIdx ? "<span></span>" : `<span class="cur"><i style="animation-duration:${s.ms}ms;${storyPaused || !s.ms ? "animation-play-state:paused;" : ""}${s.ms ? "" : "width:100%;animation:none"}"></i></span>`).join("")}</div>
    <div class="story-keys" aria-hidden="true"><span><kbd>←</kbd><kbd>→</kbd> step</span>${s.ms ? `<span><kbd>Space</kbd> ${storyPaused ? "resume" : "pause"}</span>` : ""}<span><kbd>Esc</kbd> close</span></div>`;
  storyEl.querySelectorAll<HTMLButtonElement>("[data-s]").forEach((b) => b.addEventListener("click", () => {
    const a = b.dataset.s;
    storyFocus = a ?? null;
    if (a === "prev") goStep(Math.max(0, storyIdx - 1));
    else if (a === "next") goStep(Math.min(STEPS.length - 1, storyIdx + 1));
    else if (a === "pause") { storyPaused = !storyPaused; goStep(storyIdx, !storyPaused); }
    else stopStory();
  }));
}

function goStep(i: number, rerun = true) {
  window.clearTimeout(storyTimer);
  storyToken++;
  storyIdx = i;
  ttSpot = null;
  quietLabels = false;
  const s = STEPS[i];
  renderStory();
  if (rerun) s.run(storyToken);
  announce("story", `Story step ${i + 1} of ${STEPS.length}: ${s.title}`);
  if (storyFocus) {
    const b = storyEl.querySelector<HTMLButtonElement>(`[data-s="${storyFocus}"]`);
    (b && !b.disabled ? b : storyEl.querySelector<HTMLButtonElement>('[data-s="pause"]'))?.focus();
    storyFocus = null;
  }
  if (!storyPaused && s.ms && i < STEPS.length - 1) storyTimer = window.setTimeout(() => goStep(i + 1), s.ms);
}

function playStory() { hideHero(); storyPaused = false; goStep(0); }
function stopStory() {
  const had = storyEl.contains(document.activeElement);
  window.clearTimeout(storyTimer); storyToken++; storyIdx = -1; quietLabels = false; renderStory();
  if (had) $("play").focus();
  if (lastFocus && !userMoved) fit(lastFocus.ids, lastFocus.pad, lastFocus.kMax); // card gone: reclaim the space
}

// ------------------------------------------------------------------ opening

const HERO_MS = 4400;
const heroEl = $("hero");
let heroTimer: number | undefined;

/** Title card over the assembling graph: the real store numbers tick up, then it gets out of the way. */
function showHero(fs: Seed["meta"]["full_store"]) {
  const commits = fs.labels.find((l) => l.label === "Commit")?.count;
  heroEl.querySelector<HTMLElement>("[data-k=nodes]")!.dataset.count = String(fs.nodes);
  heroEl.querySelector<HTMLElement>("[data-k=edges]")!.dataset.count = String(fs.edges);
  const c = heroEl.querySelector<HTMLElement>("[data-k=commits]")!;
  if (commits) c.dataset.count = String(commits); else c.parentElement!.remove();
  heroEl.hidden = false;
  heroUp = true;
  countUp(heroEl, 1700, 350);
  heroTimer = window.setTimeout(hideHero, motion() ? HERO_MS : 2600);
}
function hideHero() {
  window.clearTimeout(heroTimer);
  if (heroEl.hidden || heroEl.classList.contains("out")) return;
  heroUp = false;
  heroEl.classList.add("out");
  window.setTimeout(() => { heroEl.hidden = true; }, motion() ? 650 : 0);
}

/** Quick count-up for small result numbers (`[data-to]`, optional `data-dp` decimals). */
function tickTo(root: HTMLElement, ms: number) {
  if (!motion()) return;
  const els = [...root.querySelectorAll<HTMLElement>("[data-to]")];
  const t0 = performance.now();
  const step = () => {
    const t = clamp01((performance.now() - t0) / ms), k = 1 - Math.pow(1 - t, 3);
    for (const e of els) { const v = Number(e.dataset.to) * k, dp = Number(e.dataset.dp ?? 0); e.textContent = dp ? v.toFixed(dp) : String(Math.round(v)); }
    if (t < 1) requestAnimationFrame(step);
  };
  step();
}

/** A small toast at the bottom of the screen. */
let toastTimer: number | undefined;
function toast(msg: string) {
  let el = document.getElementById("toast");
  if (!el) { el = document.createElement("div"); el.id = "toast"; el.className = "toast"; el.setAttribute("role", "status"); document.body.appendChild(el); }
  el.innerHTML = msg;
  el.classList.remove("show"); void el.offsetWidth; el.classList.add("show");
  window.clearTimeout(toastTimer);
  toastTimer = window.setTimeout(() => el!.classList.remove("show"), 1900);
}

/** Tick every `[data-count]` inside `root` from 0 to its value. */
function countUp(root: HTMLElement, ms = 1400, delay = 0) {
  const els = [...root.querySelectorAll<HTMLElement>("[data-count]")];
  const fmtN = (v: number) => Math.round(v).toLocaleString("en-US");
  if (!motion()) { els.forEach((e) => (e.textContent = fmtN(Number(e.dataset.count)))); return; }
  els.forEach((e) => (e.textContent = "0"));
  const t0 = performance.now() + delay;
  const step = () => {
    const t = clamp01((performance.now() - t0) / ms);
    const k = 1 - Math.pow(1 - t, 4);
    els.forEach((e) => (e.textContent = fmtN(Number(e.dataset.count) * k)));
    if (t < 1) requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}

// ------------------------------------------------------------------ boot

async function main() {
  try {
    document.querySelectorAll(".pi").forEach((el,i)=>el.replaceChildren(createElement([Orbit,Link2Off,Flame,History][i],{width:16,height:16})));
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
    document.body.classList.add("ready");
    const fs = seed.meta.full_store;
    statsEl.innerHTML = `<span class="st-live"><i aria-hidden="true"></i>live in this tab</span> <b data-count="${nodesN}">${nodesN}</b> nodes · <b data-count="${edgesN}">${edgesN}</b> edges<br/><span class="st-full">full <code>data/relate-repo.rl</code>: <b data-count="${fs.nodes}">${fs.nodes.toLocaleString()}</b> nodes · <b data-count="${fs.edges}">${fs.edges.toLocaleString()}</b> edges</span>`;
    buildGraph();
    // settle most of the layout before the first frame, so the first view is already framed
    for (let i = 0; i < (reduceMotion.matches ? 420 : 200); i++) tick();
    wireCanvas();
    buildSpark();
    armIntro();
    if (new URLSearchParams(location.search).has("story")) showHero(fs);
    countUp(statsEl);
    loop();
    document.querySelectorAll<HTMLButtonElement>("[data-preset]").forEach((b) => b.addEventListener("click", () => runPreset(b.dataset.preset!)));
    asOfInput.addEventListener("input", () => { stopScrub(); timeTravel(); });
    asOfPlay.addEventListener("click", () => { ttSpot = null; if (asOfPlay.classList.contains("on")) setScrubbing(false); else { hideHero(); scrub(false); } });
    resultsEl.addEventListener("mouseover", (e) => { rowHover = (e.target as HTMLElement).closest<HTMLElement>("tbody[data-node]")?.dataset.node ?? null; });
    resultsEl.addEventListener("mouseleave", () => { rowHover = null; });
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
      if ((e.metaKey || e.ctrlKey) && e.key === "Enter") { e.preventDefault(); $("run").click(); }
    });
    const copyBtn = $<HTMLButtonElement>("copy");
    let copyTimer: number | undefined;
    copyBtn.addEventListener("click", () => {
      const done = (label: string) => {
        copyBtn.textContent = label;
        copyBtn.classList.add("done");
        if (label.startsWith("Copied")) toast(`<i aria-hidden="true">✓</i> Cypher copied to clipboard`);
        window.clearTimeout(copyTimer);
        copyTimer = window.setTimeout(() => { copyBtn.textContent = "Copy"; copyBtn.classList.remove("done"); }, 1600);
      };
      const fallback = () => {
        editor.focus();
        editor.select();
        try { done(document.execCommand("copy") ? "Copied ✓" : "Press ⌘C"); } catch { done("Press ⌘C"); }
      };
      try {
        if (!navigator.clipboard) { fallback(); return; }
        navigator.clipboard.writeText(editor.value).then(() => done("Copied ✓"), fallback);
      } catch { fallback(); }
    });
    $("recall-form").addEventListener("submit", (e) => {
      e.preventDefault();
      recall($<HTMLInputElement>("recall").value);
    });
    $("play").addEventListener("click", playStory);
    $("file-list").innerHTML = seed.files.map((f) => `<option value="${esc(f.path)}"></option>`).join("");
    renderChips();
    $("review-form").addEventListener("submit", (e) => {
      e.preventDefault();
      const inp = $<HTMLInputElement>("review-input");
      const v = inp.value.trim();
      const matches = seed.files.map((f) => f.path).filter((p) => v && p.endsWith(v));
      const hit = byId.get(v)?.kind === "file" ? v : matches.length === 1 ? matches[0] : undefined;
      if (!hit) {
        inp.setCustomValidity(matches.length > 1 ? "Choose a full path to distinguish these files." : "Choose an indexed file from the list.");
        inp.reportValidity();
        inp.oninput = () => inp.setCustomValidity("");
        return;
      }
      if (hit) { addToChange(hit); inp.value = ""; }
    });
    $("review-run").addEventListener("click", reviewChange);
    const helpBtn = $<HTMLButtonElement>("help-btn"), help = $("help");
    const setHelp = (open: boolean) => {
      help.hidden = !open;
      helpBtn.setAttribute("aria-expanded", String(open));
    };
    helpBtn.addEventListener("click", (e) => { e.stopPropagation(); setHelp(help.hidden); });
    document.addEventListener("click", (e) => { if (!help.hidden && !help.contains(e.target as Node)) setHelp(false); });
    document.addEventListener("pointerdown", () => hideHero(), { once: true });
    document.addEventListener("keydown", (e) => {
      hideHero();
      const typing = !!(e.target as HTMLElement).closest("textarea, input");
      if (e.key === "Escape" && !help.hidden) { setHelp(false); helpBtn.focus(); return; }
      if (typing) return;
      if (e.key === "?") { setHelp(help.hidden); return; }
      if (storyIdx < 0 || e.metaKey || e.ctrlKey || e.altKey) return;
      if (e.key === "ArrowRight") goStep(Math.min(STEPS.length - 1, storyIdx + 1));
      else if (e.key === "ArrowLeft") goStep(Math.max(0, storyIdx - 1));
      else if (e.key === "Escape") stopStory();
      else if (e.key === " " && STEPS[storyIdx].ms && !(e.target as HTMLElement).closest("button")) { e.preventDefault(); storyPaused = !storyPaused; goStep(storyIdx, !storyPaused); }
    });
    // re-lay the table when its column width changes (resize, breakpoint), without re-running the query
    let relayout = 0;
    new ResizeObserver(() => {
      cancelAnimationFrame(relayout);
      relayout = requestAnimationFrame(() => {
        if (lastResult && !lastResult.error && lastResult.rows.length && resultsEl.clientWidth && Math.abs(resultsEl.clientWidth - tableWidth) > 1) layoutTable(lastResult);
      });
    }).observe(resultsEl);
    runPreset("traps");
    if (new URLSearchParams(location.search).has("story")) window.setTimeout(() => { if (storyIdx < 0) playStory(); }, motion() ? HERO_MS + 200 : 1200);
    else $("play").classList.add("glow");
  } catch (e) {
    bootEl.textContent = "boot failed";
    bootEl.className = "boot err";
    document.body.classList.add("ready");
    resultsEl.innerHTML = `<div class="error">${esc(String(e instanceof Error ? e.message : e))}</div>`;
    console.error(e);
  }
}

main();
