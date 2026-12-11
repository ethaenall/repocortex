import initRelate, { RelateDb } from "@relate/relate-wasm";
import wasmUrl from "@relate/relate-wasm/relate_bg.wasm?url";
import { parseEnvelope } from "@relate/relate-wasm/envelope.js";
import initModel, { Ranker } from "./wasm/ranker.js";

export interface Proof {
  file: string;
  via: string[];
  count: number;
  recent_commits: string[];
}
export interface Candidate {
  file: string;
  rank: number;
  without_history_rank: number | null;
  hidden: boolean;
  import_links: number;
  call_links: number;
  why: string[];
  evidence: Proof[];
  commits: number;
}
export interface Fit {
  fitted: boolean;
  samples: number;
  commits: number;
  top: (Candidate & { drivers: string[] })[];
}
export interface Review {
  local: Fit;
  files: string[];
  hidden_partners: Candidate[];
  likely_missing: Candidate[];
  candidates_scored: number;
  direct_dependents: number;
  verdict: string;
  watch: string[];
  test_plan: { tests: { file: string; links: Proof[] }[]; unmatched: string[] };
  warnings: Warning[];
}
export interface Impact {
  file: string;
  name: string;
  line: number;
  callers: { file: string; name: string; line: number; included: boolean }[];
}
export interface Note {
  file: string;
  summary: string;
  severity: string;
  id: string;
  at: string;
}
interface Warning {
  file: string;
  summary: string;
  source: string;
  severity: string;
  commits: string[];
}
export interface Trial {
  sha: string;
  answer: string;
  earlier: number;
  rank: number | null;
  imports_rank: number | null;
  top: { file: string; why: string[] }[];
  given: string[];
  existing: boolean;
}
export type Entry = [number, number, number | null, number | null];
export interface Revision {
  sha: string;
  message: string;
  date: string;
}
export interface Seed {
  snapshot: {
    paths: string[];
    imports: [number, number][];
    calls: [number, number][];
    commits: [string, number[]][];
  };
  files?: { path: string }[];
  revisions: Revision[];
  lessons: (Warning & { id: string; closedAt: string | null })[];
  notes?: Note[];
  trials: Entry[];
  meta: {
    range?: { base: string; head: string; impacts: Impact[] };
    original_changes?: string[];
    changed?: string[];
    skipped?: string[];
    full_store: { nodes: number; edges: number };
  };
}

export const PROOF_QUERY = `MATCH (a:File {path:$a})<-[:MODIFIED]-(c:Commit)-[:MODIFIED]->(b:File {path:$b})
WHERE c.size <= 40
RETURN c.sha AS sha, c.message AS message, c.date AS date
ORDER BY c.seq DESC`;

export const CORRECT_QUERY = `MATCH (n:Lesson {id:$id}),(old:Lesson {id:$old})
SET old.closedAt=$at
CREATE (n)-[:SUPERSEDES]->(old)`;

export const WARNING_QUERY = `MATCH (l:Lesson)-[:APPLIES_TO]->(f:File)
WHERE f.path IN $files AND l.closedAt IS NULL
RETURN f.path AS file, l.summary AS summary, l.severity AS severity,
       l.source AS source, l.commits AS commits
ORDER BY CASE l.source WHEN 'reviewer' THEN 0 ELSE 1 END, severity, file`;

export async function boot() {
  const [seed] = await Promise.all([
    fetch(import.meta.env.BASE_URL + "relate-repo.seed.json").then((r) => {
      if (!r.ok) throw Error("Cannot load the bundled snapshot");
      return r.json() as Promise<Seed>;
    }),
    initModel(),
    initRelate({ module_or_path: wasmUrl }),
  ]);
  const engine = new Engine(seed);
  engine.storage = "repocortex.notes.1." + seed.snapshot.commits.at(-1)?.[0];
  try {
    const saved = JSON.parse(localStorage.getItem(engine.storage) ?? "[]");
    if (Array.isArray(saved)) for (const n of saved) engine.record(n);
  } catch {
    engine.storage = "";
  }
  return engine;
}

export class Engine {
  storage = "";
  notes: Note[] = [];
  db: RelateDb;
  model: Ranker;
  constructor(public seed: Seed) {
    const { snapshot, lessons, revisions } = seed;
    const invalid = () => {
      throw Error("Select a current RepoCortex export with indexed files.");
    };
    if (
      !snapshot?.paths?.length ||
      !Array.isArray(seed.trials) ||
      !Array.isArray(revisions) ||
      !Array.isArray(lessons) ||
      !seed.meta?.full_store
    )
      invalid();
    if (
      !snapshot.paths.every((p) => typeof p === "string" && p.length) ||
      !seed.trials.every(([i, f]) => snapshot.commits[i]?.[1]?.includes(f)) ||
      !lessons.every(
        (l) =>
          typeof l.summary === "string" &&
          (!l.commits || Array.isArray(l.commits)),
      )
    )
      invalid();
    this.model = new Ranker(JSON.stringify(snapshot));
    this.db = new RelateDb();
    const metadata = new Map(revisions.map((r) => [r.sha, r]));
    this.query(
      "CREATE CONSTRAINT file_path FOR (f:File) REQUIRE f.path IS UNIQUE",
    );
    this.query(
      "CREATE CONSTRAINT commit_sha FOR (c:Commit) REQUIRE c.sha IS UNIQUE",
    );
    this.query(
      "CREATE CONSTRAINT lesson_id FOR (l:Lesson) REQUIRE l.id IS UNIQUE",
    );
    this.db.begin();
    try {
      this.query("UNWIND $rows AS path CREATE (:File {path:path})", {
        rows: snapshot.paths,
      });
      const rows = snapshot.commits.map(([sha, ids], seq) => ({
        ...metadata.get(sha),
        sha,
        seq,
        size: ids.length,
        files: ids.map((i) => snapshot.paths[i]),
      }));
      this.query(
        `UNWIND $rows AS r CREATE (c:Commit {sha:r.sha, message:r.message, date:r.date, seq:r.seq, size:r.size})
        WITH c,r UNWIND r.files AS path MATCH (f:File {path:path}) CREATE (c)-[:MODIFIED]->(f)`,
        { rows },
      );
      this.query(
        `UNWIND $rows AS l MATCH (f:File {path:l.file})
        CREATE (:Lesson {id:l.id,summary:l.summary,severity:l.severity,source:l.source,commits:l.commits,closedAt:l.closedAt})-[:APPLIES_TO]->(f)`,
        { rows: lessons },
      );
      this.db.commit();
    } catch (e) {
      this.db.rollback();
      this.close();
      throw e;
    }
    try {
      for (const n of seed.notes ?? []) this.record(n);
    } catch (e) {
      this.close();
      throw e;
    }
  }
  record(note: Note) {
    if (
      !this.seed.snapshot.paths.includes(note.file) ||
      typeof note.summary !== "string" ||
      !note.summary.trim() ||
      note.summary.length > 800 ||
      !["high", "medium", "low"].includes(note.severity) ||
      typeof note.id !== "string" ||
      !note.id.startsWith("reviewer-") ||
      !Number.isFinite(Date.parse(note.at))
    )
      throw Error("Invalid review note");
    const old = [...this.notes].reverse().find((n) => n.file === note.file);
    this.db.begin();
    try {
      this.query(
        `MATCH (f:File {path:$file})
        CREATE (:Lesson {id:$id,source:'reviewer',severity:$severity,summary:$summary,recordedAt:$at,commits:[]})-[:APPLIES_TO]->(f)`,
        note,
      );
      if (old)
        this.query(CORRECT_QUERY, { id: note.id, old: old.id, at: note.at });
      this.db.commit();
      this.notes.push(note);
    } catch (e) {
      this.db.rollback();
      throw e;
    }
  }
  remember(file: string, summary: string, severity: string) {
    this.record({
      file,
      summary: summary.trim(),
      severity,
      at: new Date().toISOString(),
      id: "reviewer-" + crypto.randomUUID(),
    });
    if (this.storage)
      try {
        localStorage.setItem(this.storage, JSON.stringify(this.notes));
      } catch {
        this.storage = "";
      }
  }
  clearNotes() {
    this.query("MATCH (l:Lesson {source:'reviewer'}) DETACH DELETE l");
    this.notes = [];
    if (this.storage)
      try {
        localStorage.removeItem(this.storage);
      } catch {
        this.storage = "";
      }
  }
  timeline(file: string) {
    return this.query<{ at: string; summary: string; closed: string | null }>(
      `MATCH (n:Lesson {source:'reviewer'})-[:APPLIES_TO]->(f:File {path:$file})
      RETURN n.summary AS summary,n.recordedAt AS at,n.closedAt AS closed ORDER BY at DESC`,
      { file },
    );
  }
  query<T>(cypher: string, params: object = {}): T[] {
    const env = parseEnvelope(this.db.execute(cypher, JSON.stringify(params)));
    if (env.error !== null) throw Error(env.error);
    return env.rows as T[];
  }
  review(files: string[]): Review {
    const result: Review = JSON.parse(this.model.review(JSON.stringify(files)));
    result.local = JSON.parse(this.model.local(JSON.stringify(files)));
    result.watch = [
      ...new Set([...result.watch, ...result.local.top.map((t) => t.file)]),
    ];
    result.warnings = this.query(WARNING_QUERY, { files: result.watch });
    if (result.warnings.some((w) => ["critical", "high"].includes(w.severity)))
      result.verdict = "REVIEW";
    if (
      result.verdict === "OK" &&
      (this.seed.meta.skipped?.length ||
        this.seed.meta.range?.impacts.some((i) =>
          i.callers.some((c) => !files.includes(c.file)),
        ))
    )
      result.verdict = "CHECK";
    return result;
  }
  evidence(a: string, b: string) {
    return this.query<Revision>(PROOF_QUERY, { a, b });
  }
  replay(entry: Entry): Trial {
    return JSON.parse(this.model.replay(entry[0], entry[1]));
  }
  close() {
    this.model.free();
    this.db.free();
  }
}
