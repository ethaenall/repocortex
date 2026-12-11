//! Export the architectural core of a `.rl` store as a compact JSON seed that
//! the browser explorer hydrates into `@relate/relate-wasm`.

use std::collections::BTreeSet;

use anyhow::Result;
use relate::Connection;
use serde_json::{json, Value as Json};

use crate::db::{self, i, list, params, s};
use crate::queries;

pub struct ExportOptions {
    pub max_files: usize,
    pub symbols_per_file: usize,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self { max_files: 120, symbols_per_file: 3 }
    }
}

pub fn export(conn: &mut Connection, opts: &ExportOptions) -> Result<Json> {
    // 1. core files: top risk + every file carrying agent memory
    let hot = queries::risk_hotspots(conn, opts.max_files)?;
    let mut paths: BTreeSet<String> = hot["hotspots"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|h| h["file"].as_str().map(String::from))
        .collect();
    for r in db::rows(conn, "MATCH (:Lesson)-[:APPLIES_TO]->(f:File) RETURN DISTINCT f.path AS p", Default::default())? {
        if let Some(p) = r["p"].as_str() {
            paths.insert(p.to_string());
        }
    }
    // ...and the strong co-change partners of the files carrying seed/agent
    // memory, so the browser can show the hidden traps the lessons talk about
    // (mined lessons name their partner files in the summary; expanding
    // around all ~90 of them would double the seed)
    let lesson_files: Vec<relate::Value> = paths.iter().map(s).collect();
    for r in db::rows(
        conn,
        "MATCH (f:File)-[r:CO_CHANGED_WITH]-(o:File) WHERE f.path IN $paths AND r.count >= 5 AND r.confidence >= 0.3 \
         AND EXISTS { (l:Lesson)-[:APPLIES_TO]->(f) WHERE coalesce(l.source, 'agent') <> 'git-mined' } \
         RETURN DISTINCT o.path AS p",
        params(vec![("paths", list(lesson_files))]),
    )? {
        if let Some(p) = r["p"].as_str() {
            paths.insert(p.to_string());
        }
    }
    let plist = || list(paths.iter().map(s).collect());

    let files = db::rows(
        conn,
        "MATCH (f:File) WHERE f.path IN $paths \
         RETURN f.path AS path, f.language AS language, f.loc AS loc, f.crate AS crate, \
                f.churn_count AS churn_count, coalesce(f.fan_in, 0) AS fan_in, coalesce(f.call_in, 0) AS call_in, \
                coalesce(f.symbols, 0) AS symbols, toString(f.last_modified) AS last_modified \
         ORDER BY path",
        params(vec![("paths", plist())]),
    )?;
    let symbols = db::rows(
        conn,
        "MATCH (f:File)-[:CONTAINS]->(s:Symbol) WHERE f.path IN $paths \
         WITH f, s, COUNT { (s)<-[:CALLS]-(:Symbol) } AS callers \
         ORDER BY f.path, callers DESC, s.line \
         WITH f, collect({id: s.id, name: s.name, kind: s.kind, file_path: s.file_path, line: s.line, \
                          signature: s.signature, callers: callers})[0..$k] AS top \
         UNWIND top AS t RETURN t.id AS id, t.name AS name, t.kind AS kind, t.file_path AS file_path, \
                t.line AS line, t.signature AS signature, t.callers AS callers",
        params(vec![("paths", plist()), ("k", i(opts.symbols_per_file as i64))]),
    )?;
    let sym_ids: Vec<relate::Value> = symbols.iter().filter_map(|r| r["id"].as_str()).map(s).collect();
    let calls = db::rows(
        conn,
        "MATCH (a:Symbol)-[:CALLS]->(b:Symbol) WHERE a.id IN $ids AND b.id IN $ids RETURN a.id AS a, b.id AS b ORDER BY a, b",
        params(vec![("ids", list(sym_ids))]),
    )?;
    let imports = db::rows(
        conn,
        "MATCH (a:File)-[:IMPORTS]->(b:File) WHERE a.path IN $paths AND b.path IN $paths RETURN a.path AS a, b.path AS b ORDER BY a, b",
        params(vec![("paths", plist())]),
    )?;
    let cochanges = db::rows(
        conn,
        "MATCH (a:File)-[r:CO_CHANGED_WITH]->(b:File) WHERE a.path IN $paths AND b.path IN $paths \
         RETURN a.path AS a, b.path AS b, r.count AS count, r.confidence AS confidence, \
                (NOT (a)-[:IMPORTS]-(b) AND NOT EXISTS { (a)-[:CONTAINS]->(:Symbol)-[:CALLS]-(:Symbol)<-[:CONTAINS]-(b) }) AS hidden \
         ORDER BY a, b",
        params(vec![("paths", plist())]),
    )?;
    let episodes = db::rows(
        conn,
        "MATCH (e:Episode) OPTIONAL MATCH (e)-[:TOUCHED]->(f:File) \
         RETURN e.id AS id, e.agent_id AS agent_id, e.session AS session, e.task AS task, \
                toString(e.recordedAt) AS recordedAt, f.path AS file ORDER BY id",
        Default::default(),
    )?;
    let lessons = db::rows(
        conn,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File) OPTIONAL MATCH (l)-[:FROM]->(e:Episode) \
         RETURN l.id AS id, l.slot AS slot, l.summary AS summary, l.error_type AS error_type, l.severity AS severity, \
                toString(l.validFrom) AS validFrom, toString(l.validTo) AS validTo, \
                toString(l.recordedAt) AS recordedAt, toString(l.closedAt) AS closedAt, \
                f.path AS file, e.id AS episode, l.embedding AS embedding, \
                coalesce(l.source, 'agent') AS source, l.kind AS kind, coalesce(l.commits, []) AS commits, \
                coalesce(l.commit_dates, []) AS commit_dates, coalesce(l.authors, []) AS authors, \
                l.evidence AS evidence, l.link AS link ORDER BY id",
        Default::default(),
    )?;
    // 4 decimals per coordinate keep cosine ranking intact at ~40% of the bytes
    let lessons: Vec<Json> = lessons
        .into_iter()
        .map(|mut l| {
            if let Some(v) = l["embedding"].as_array() {
                l["embedding"] = Json::Array(v.iter().map(|x| json!((x.as_f64().unwrap_or(0.0) * 1e4).round() / 1e4)).collect());
            }
            l
        })
        .collect();
    let by_source = |src: &str| lessons.iter().filter(|l| l["source"] == src).count();
    let (mined, seeded) = (by_source("git-mined"), by_source("seed"));
    let supersedes = db::rows(
        conn,
        "MATCH (n:Lesson)-[:SUPERSEDES]->(o:Lesson) RETURN n.id AS new, o.id AS old ORDER BY new",
        Default::default(),
    )?;
    let stats = db::stats(conn)?;
    let corpus = crate::review::Corpus::load(conn)?;
    let revisions = db::rows(conn,
        "MATCH (c:Commit) RETURN c.sha AS sha, c.message AS message, toString(c.timestamp) AS date ORDER BY sha",
        Default::default())?;
    let snapshot = crate::review::Snapshot::new(&corpus);
    let trials = crate::review::ledger(&corpus);
    Ok(json!({
        "snapshot": snapshot,
        "observations": crate::review::observations(conn,None)?,
        "revisions": revisions,
        "trials": trials,
        "meta": {
            "source": "https://github.com/relatedb/relate",
            "store": "data/relate-repo.rl",
            "generator": format!("repocortex {}", env!("CARGO_PKG_VERSION")),
            "full_store": stats,
            "exported": {
                "ranked_files": corpus.paths.len(), "trials": trials.len(), "files": files.len(), "symbols": symbols.len(), "calls": calls.len(), "imports": imports.len(),
                "co_changed": cochanges.len(), "episodes": episodes.len(), "lessons": lessons.len(),
                "mined_lessons": mined, "seed_lessons": seeded,
                "supersedes": supersedes.len()
            }
        },
        "files": files,
        "symbols": symbols,
        "calls": calls,
        "imports": imports,
        "cochanges": cochanges,
        "episodes": episodes,
        "lessons": lessons,
        "supersedes": supersedes,
    }))
}
