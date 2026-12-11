import initRelate, { RelateDb } from "@relate/relate-wasm";
import wasmUrl from "@relate/relate-wasm/relate_bg.wasm?url";
import { parseEnvelope } from "@relate/relate-wasm/envelope.js";
import observations from "./observations.cypher?raw";
import { embed } from "./embed";
import initModel, { Ranker, agent_payloads } from "./wasm/ranker.js";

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
interface Observation {
  id: string;
  file: string;
  source: string;
  kind: string;
  sha: string;
  test: string | null;
  name: string | null;
  firstLine: number | null;
  secondLine: number | null;
  summary: string;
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
  test_plan: {
    observations?: Observation[];
    tests: { file: string; links: Proof[] }[];
    unmatched: string[];
  };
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
  slot: string;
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
  observations?: Observation[];
  episodes?: {
    id: string;
    file: string | null;
    agent_id: string;
    recordedAt: string;
  }[];
  supersedes?: { new: string; old: string }[];
  lessons: (Warning & {
    id: string;
    closedAt: string | null;
    embedding: number[];
    episode: string;
    recordedAt: string;
  })[];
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
SET old.closedAt=datetime($at),old.validTo=datetime($at)
CREATE (n)-[:SUPERSEDES]->(old)`;

export const WARNING_QUERY = `MATCH (l:Lesson)-[:APPLIES_TO]->(f:File)
WHERE f.path IN $files AND l.closedAt IS NULL
RETURN f.path AS file, l.summary AS summary, l.severity AS severity,
       l.slot AS slot,l.source AS source, l.commits AS commits
ORDER BY CASE l.severity WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END, file, slot`;

export const RECALL_QUERY = `MATCH (l:Lesson)
SEARCH l IN (VECTOR INDEX lesson_embedding FOR vector($q,256,FLOAT32)
             WHERE l.closedAt IS NULL LIMIT 20) SCORE AS score
WITH l,score WHERE score >= 0.575
MATCH (l)-[:APPLIES_TO]->(f:File)
RETURN l.id AS id,f.path AS file,l.summary AS summary,l.slot AS slot,score
ORDER BY score DESC LIMIT 5`;

export const REVIEW_SLOT = "review.followup";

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
  private agentCache = false;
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
    this.query(
      "CREATE CONSTRAINT episode_id FOR (e:Episode) REQUIRE e.id IS UNIQUE",
    );
    this.query(
      "CREATE VECTOR INDEX lesson_embedding FOR (l:Lesson) ON (l.embedding) WITH [l.closedAt] OPTIONS {indexConfig: {`vector.dimensions`: 256, `vector.similarity_function`: 'cosine'}}",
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
        `UNWIND $rows AS r CREATE (e:Episode {id:r.id, agent_id:r.agent_id, session:r.session,task:r.task,recordedAt:datetime(r.recordedAt)})
        WITH e,r MATCH (f:File {path:r.file}) CREATE (e)-[:TOUCHED]->(f)`,
        { rows: seed.episodes ?? [] },
      );
      this.query(
        `UNWIND $rows AS l MATCH (f:File {path:l.file})
        CREATE (n:Lesson {id:l.id,slot:l.slot,summary:l.summary,severity:l.severity,source:l.source,commits:l.commits,
        recordedAt:datetime(l.recordedAt), validFrom:datetime(l.validFrom), embedding:vector(l.embedding,256,FLOAT32),
        validTo:CASE WHEN l.validTo IS NULL THEN null ELSE datetime(l.validTo) END,
        closedAt:CASE WHEN l.closedAt IS NULL THEN null ELSE datetime(l.closedAt) END})-[:APPLIES_TO]->(f)
        WITH n,l MATCH (e:Episode {id:l.episode}) CREATE (n)-[:FROM]->(e)`,
        { rows: lessons },
      );
      this.query(
        `UNWIND $rows AS r MATCH (n:Lesson {id:r.new}),(o:Lesson {id:r.old}) CREATE (n)-[:SUPERSEDES]->(o)`,
        { rows: seed.supersedes ?? [] },
      );
      if (seed.observations?.length) {
        this.query(
          `UNWIND $rows AS r MATCH (l:Lesson {id:r.id}),(c:Commit {sha:r.sha})
           SET l.kind=r.kind,l.checkName=r.name CREATE (l)-[:OBSERVED_AT]->(c)
           WITH l,r MATCH (t:File {path:r.test})
           CREATE (l)-[:DERIVED_FROM {firstLine:r.firstLine,secondLine:r.secondLine}]->(t)`,
          { rows: seed.observations },
        );
      }
      // Preserve commit provenance in the same graph used for the edit review.
      this.query(
        `UNWIND $rows AS r MATCH (l:Lesson {id:r.id})
        WITH l,r UNWIND r.commits AS sha MATCH (c:Commit {sha:sha}) CREATE (l)-[:CITES]->(c)`,
        {
          rows: lessons.map(({ id, commits }) => ({
            id,
            commits: commits ?? [],
          })),
        },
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
    this.db.begin();
    try {
      const [old] = this.query<{ id: string }>(
        `MATCH (l:Lesson {slot:$slot})-[:APPLIES_TO]->(:File {path:$file}) WHERE l.closedAt IS NULL RETURN l.id AS id`,
        { file: note.file, slot: REVIEW_SLOT },
      );
      const vector = embed(
        `${REVIEW_SLOT} invariant ${note.summary} ${note.file}`,
      );
      this.query(
        `MATCH (f:File {path:$file})
        CREATE (e:Episode {id:$episode,origin:'reviewer',agent_id:'browser-reviewer',session:'review',task:$summary,recordedAt:datetime($at)})-[:TOUCHED]->(f)
        CREATE (n:Lesson {id:$id,slot:$slot,source:'reviewer',severity:$severity,summary:$summary,
          embedding:vector($vector,256,FLOAT32),validFrom:datetime($at),recordedAt:datetime($at),commits:[]})-[:APPLIES_TO]->(f)
        CREATE (n)-[:FROM]->(e)`,
        { ...note, episode: "ep-" + note.id, slot: REVIEW_SLOT, vector },
      );
      if (old)
        this.query(CORRECT_QUERY, { id: note.id, old: old.id, at: note.at });
      this.db.commit();
      this.agentCache = false;
      this.notes.push(note);
    } catch (e) {
      this.db.rollback();
      throw e;
    }
  }
  remember(file: string, summary: string, severity: string) {
    const latest = this.timeline(file).find((v) => !v.closed);
    const at = Math.max(Date.now(), latest ? Date.parse(latest.at) + 1 : 0);
    this.record({
      file,
      summary: summary.trim(),
      severity,
      at: new Date(at).toISOString(),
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
    this.db.begin();
    try {
      this.query(
        "MATCH (:Lesson {source:'reviewer'})-[:SUPERSEDES]->(old:Lesson) WHERE old.source <> 'reviewer' SET old.closedAt=null,old.validTo=null",
      );
      this.query("MATCH (l:Lesson {source:'reviewer'}) DETACH DELETE l");
      this.query("MATCH (e:Episode {origin:'reviewer'}) DETACH DELETE e");
      this.db.commit();
    } catch (e) {
      this.db.rollback();
      throw e;
    }
    this.agentCache = false;
    this.notes = [];
    if (this.storage)
      try {
        localStorage.removeItem(this.storage);
      } catch {
        this.storage = "";
      }
  }
  timeline(file: string) {
    return this.query<{
      id: string;
      at: string;
      summary: string;
      closed: string | null;
      supersedes: string | null;
      agent: string;
    }>(
      `MATCH (n:Lesson {slot:$slot})-[:APPLIES_TO]->(f:File {path:$file})
      MATCH (n)-[:FROM]->(e:Episode)
      OPTIONAL MATCH (n)-[:SUPERSEDES]->(old:Lesson)
      RETURN n.id AS id,n.summary AS summary,toString(n.recordedAt) AS at,toString(n.closedAt) AS closed,old.id AS supersedes,e.agent_id AS agent ORDER BY at DESC`,
      { file, slot: REVIEW_SLOT },
    );
  }
  query<T>(cypher: string, params: object = {}): T[] {
    const env = parseEnvelope(this.db.execute(cypher, JSON.stringify(params)));
    if (env.error !== null) throw Error(env.error);
    return env.rows as T[];
  }
  recall(question: string) {
    return this.query<{
      id: string;
      file: string;
      summary: string;
      slot: string;
      score: number;
    }>(RECALL_QUERY, { q: embed(question) });
  }
  asOf(file: string, at: string) {
    return this.query<{ id: string; summary: string }>(
      `MATCH (l:Lesson)-[:APPLIES_TO]->(:File {path:$file})
       WHERE l.recordedAt <= datetime($at) AND (l.closedAt IS NULL OR l.closedAt > datetime($at))
       RETURN l.id AS id,l.summary AS summary ORDER BY l.recordedAt DESC`,
      { file, at },
    );
  }
  private plan(files: string[]): Review {
    const result: Review = JSON.parse(this.model.review(JSON.stringify(files)));
    result.watch = [
      ...new Set([...result.watch, ...result.local.top.map((t) => t.file)]),
    ];
    const measured = this.query<Observation>(observations, {
      all: false,
      files: result.files,
    });
    if (measured.length) result.test_plan.observations = measured;
    result.warnings = this.query(WARNING_QUERY, { files: result.watch });
    if (result.warnings.some((w) => ["critical", "high"].includes(w.severity)))
      result.verdict = "REVIEW";
    return result;
  }
  agent(file: string) {
    const start = performance.now();
    const { watch: _, warnings, ...report } = this.plan([file]);
    const input = {
      ...report,
      reused_index: this.agentCache,
      warnings: warnings.map(({ file, source, slot, summary, severity }) => ({
        file,
        slot,
        summary,
        severity,
        source: source === "reviewer" ? "agent" : source,
        in_change: report.files.includes(file),
      })),
      compute_ms: Math.round((performance.now() - start) * 100) / 100,
    };
    this.agentCache = true;
    return JSON.parse(agent_payloads(JSON.stringify(input))) as {
      hook: null | {
        hookSpecificOutput: {
          additionalContext: string;
          hookEventName: string;
        };
      };
      mcp: {
        structuredContent: Omit<Review, "watch">;
        content: { text: string; type: string }[];
        isError: boolean;
      };
    };
  }
  review(files: string[]): Review {
    const result = this.plan(files);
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
