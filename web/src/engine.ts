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
export interface Review {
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
  trials: Entry[];
  meta: {
    changed?: string[];
    skipped?: string[];
    full_store: { nodes: number; edges: number };
  };
}

export const PROOF_QUERY = `MATCH (a:File {path:$a})<-[:MODIFIED]-(c:Commit)-[:MODIFIED]->(b:File {path:$b})
WHERE c.size <= 40
RETURN c.sha AS sha, c.message AS message, c.date AS date
ORDER BY c.seq DESC`;

export const WARNING_QUERY = `MATCH (l:Lesson)-[:APPLIES_TO]->(f:File)
WHERE f.path IN $files AND l.closedAt IS NULL
RETURN f.path AS file, l.summary AS summary, l.severity AS severity,
       l.source AS source, l.commits AS commits
ORDER BY severity, file`;

export async function boot() {
  const [seed] = await Promise.all([
    fetch(import.meta.env.BASE_URL + "relate-repo.seed.json").then((r) => {
      if (!r.ok) throw Error("Cannot load the bundled snapshot");
      return r.json() as Promise<Seed>;
    }),
    initModel(),
    initRelate({ module_or_path: wasmUrl }),
  ]);
  return new Engine(seed);
}

export class Engine {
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
  }
  query<T>(cypher: string, params: object = {}): T[] {
    const env = parseEnvelope(this.db.execute(cypher, JSON.stringify(params)));
    if (env.error !== null) throw Error(env.error);
    return env.rows as T[];
  }
  review(files: string[]): Review {
    const result: Review = JSON.parse(this.model.review(JSON.stringify(files)));
    result.warnings = this.query(WARNING_QUERY, { files: result.watch });
    if (result.warnings.some((w) => ["critical", "high"].includes(w.severity)))
      result.verdict = "REVIEW";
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
