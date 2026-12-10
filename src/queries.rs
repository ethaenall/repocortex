//! The core Cypher 25 queries, shared by the CLI and the MCP server.

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::{bail, Result};
use relate::Connection;
use serde_json::{json, Value as Json};

use crate::db::{self, floats, i, params, s, Params};
use crate::embed;
use crate::memory;

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e6).round() / 1e3
}

fn require_file(conn: &mut Connection, path: &str) -> Result<()> {
    let r = conn.query_with_params("MATCH (f:File {path: $p}) RETURN count(f) AS n", params(vec![("p", s(path))]))?;
    if r.rows.first().and_then(|r| r[0].as_int()).unwrap_or(0) == 0 {
        let hint = db::rows(
            conn,
            "MATCH (f:File) WHERE f.path ENDS WITH $p RETURN f.path AS path ORDER BY f.churn_count DESC LIMIT 5",
            params(vec![("p", s(path.rsplit('/').next().unwrap_or(path)))]),
        )?;
        bail!("unknown file '{path}'. Did you mean: {}", hint.iter().filter_map(|h| h["path"].as_str()).collect::<Vec<_>>().join(", "));
    }
    Ok(())
}

/// blast_radius (core query 1): who breaks if `target` changes?
///
/// * structural: files reaching `target` over 1..depth `IMPORTS` hops
/// * behavioural: files whose symbols CALL symbols defined in `target`
///   (direct callers, plus callers-of-callers when depth >= 2)
/// * historical: files with high-confidence `CO_CHANGED_WITH` coupling
/// * memory: active `Lesson` warnings on any impacted file
pub fn blast_radius(conn: &mut Connection, target: &str, depth: u32) -> Result<Json> {
    let t = Instant::now();
    require_file(conn, target)?;
    let depth = depth.clamp(1, 4);
    let p = || params(vec![("path", s(target))]);

    let importers = db::rows(
        conn,
        &format!(
            "MATCH path = (d:File)-[:IMPORTS*1..{depth}]->(t:File {{path: $path}}) WHERE d <> t \
             RETURN d.path AS file, min(length(path)) AS hops ORDER BY hops, file LIMIT 200"
        ),
        p(),
    )?;
    // Explicit fixed-length hops (1, then 2) instead of a bound variable-length
    // path: each hop is a cheap index-backed expansion.
    let mut callers: Vec<Json> = db::rows(
        conn,
        "MATCH (t:File {path: $path})-[:CONTAINS]->(s:Symbol)<-[:CALLS]-(c:Symbol)<-[:CONTAINS]-(cf:File) WHERE cf <> t \
         RETURN cf.path AS file, 1 AS hops, count(DISTINCT c) AS calling_symbols, collect(DISTINCT s.name)[0..5] AS called \
         ORDER BY calling_symbols DESC, file LIMIT 200",
        p(),
    )?;
    if depth >= 2 {
        let direct: std::collections::HashSet<String> =
            callers.iter().filter_map(|r| r["file"].as_str().map(String::from)).collect();
        let second = db::rows(
            conn,
            "MATCH (t:File {path: $path})-[:CONTAINS]->(s:Symbol)<-[:CALLS]-(:Symbol)<-[:CALLS]-(c:Symbol)<-[:CONTAINS]-(cf:File) \
             WHERE cf <> t RETURN cf.path AS file, 2 AS hops, count(DISTINCT c) AS calling_symbols, \
             collect(DISTINCT s.name)[0..5] AS called ORDER BY calling_symbols DESC, file LIMIT 200",
            p(),
        )?;
        callers.extend(second.into_iter().filter(|r| !direct.contains(r["file"].as_str().unwrap_or_default())));
    }
    let co_changed = db::rows(
        conn,
        "MATCH (t:File {path: $path})-[r:CO_CHANGED_WITH]-(o:File) \
         RETURN o.path AS file, r.count AS count, r.confidence AS confidence \
         ORDER BY confidence DESC, count DESC LIMIT 50",
        p(),
    )?;

    // Files the target itself depends on (outgoing IMPORTS / CALLS). A co-change
    // partner linked either way is explained by code; only the rest are traps.
    let deps: std::collections::HashSet<String> = db::rows(
        conn,
        "MATCH (t:File {path: $path})-[:IMPORTS]->(d:File) RETURN d.path AS file \
         UNION MATCH (t:File {path: $path})-[:CONTAINS]->(:Symbol)-[:CALLS]->(:Symbol)<-[:CONTAINS]-(d:File) WHERE d <> t RETURN d.path AS file",
        p(),
    )?
    .into_iter()
    .filter_map(|r| r["file"].as_str().map(String::from))
    .collect();

    // merge into one ranked impact set
    let mut impact: BTreeMap<String, Json> = BTreeMap::new();
    fn entry<'a>(m: &'a mut BTreeMap<String, Json>, f: &str) -> &'a mut Json {
        m.entry(f.to_string()).or_insert_with(|| json!({"file": f, "via": [], "score": 0.0, "hidden_coupling": false}))
    }
    for r in &importers {
        let f = r["file"].as_str().unwrap_or_default();
        let hops = r["hops"].as_f64().unwrap_or(1.0);
        let e = entry(&mut impact, f);
        e["via"].as_array_mut().unwrap().push(json!(format!("imports ({hops} hop)")));
        e["score"] = json!(e["score"].as_f64().unwrap() + 1.0 / hops);
    }
    for r in &callers {
        let f = r["file"].as_str().unwrap_or_default();
        let hops = r["hops"].as_f64().unwrap_or(1.0);
        let n = r["calling_symbols"].as_f64().unwrap_or(1.0);
        let e = entry(&mut impact, f);
        e["via"].as_array_mut().unwrap().push(json!(format!("calls {} ({hops} hop)", r["called"])));
        e["score"] = json!(e["score"].as_f64().unwrap() + (1.0 + n).ln() / hops);
    }
    for r in &co_changed {
        let f = r["file"].as_str().unwrap_or_default();
        let c = r["confidence"].as_f64().unwrap_or(0.0);
        let e = entry(&mut impact, f);
        e["via"].as_array_mut().unwrap().push(json!(format!("co-changed {}x (confidence {c})", r["count"])));
        e["score"] = json!(e["score"].as_f64().unwrap() + 2.0 * c);
        e["hidden_coupling"] = json!(!deps.contains(f) && importers.iter().chain(callers.iter()).all(|x| x["file"] != r["file"]));
    }
    let mut ranked: Vec<Json> = impact.into_values().collect();
    for r in ranked.iter_mut() {
        r["score"] = json!((r["score"].as_f64().unwrap() * 1000.0).round() / 1000.0);
    }
    ranked.sort_by(|a, b| b["score"].as_f64().partial_cmp(&a["score"].as_f64()).unwrap().then(a["file"].as_str().cmp(&b["file"].as_str())));

    let impacted: Vec<relate::Value> = std::iter::once(target.to_string())
        .chain(ranked.iter().filter_map(|r| r["file"].as_str().map(String::from)))
        .map(s)
        .collect();
    let lessons = db::rows(
        conn,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File) WHERE f.path IN $paths AND l.closedAt IS NULL \
         RETURN f.path AS file, l.id AS id, l.slot AS slot, l.severity AS severity, l.summary AS summary \
         ORDER BY CASE l.severity WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END, file",
        params(vec![("paths", db::list(impacted))]),
    )?;
    let traps: Vec<Json> = ranked.iter().filter(|r| r["hidden_coupling"] == json!(true)).cloned().collect();
    let hidden = traps.len();
    Ok(json!({
        "target": target,
        "depth": depth,
        "impacted_files": ranked.len(),
        "hidden_co_change_traps": hidden,
        "active_warnings": lessons.len(),
        "impact": ranked.into_iter().take(40).collect::<Vec<_>>(),
        "hidden_traps": traps,
        "warnings": lessons,
        "elapsed_ms": ms(t),
    }))
}

/// recall_lessons (core query 2): native filtered vector search over ACTIVE lessons
/// (`WHERE l.closedAt IS NULL` inside the index scan), re-ranked by graph
/// proximity to `target_file`.
pub fn recall_lessons(conn: &mut Connection, query: &str, target_file: Option<&str>, limit: usize) -> Result<Json> {
    let t = Instant::now();
    let limit = limit.clamp(1, 50);
    let q = embed::embed(query);
    let hits = db::rows(
        conn,
        "MATCH (l:Lesson) \
         SEARCH l IN (VECTOR INDEX lesson_embedding FOR vector($q, 256, FLOAT32) WHERE l.closedAt IS NULL LIMIT $k) \
         SCORE AS score \
         MATCH (l)-[:APPLIES_TO]->(f:File) \
         OPTIONAL MATCH (l)-[:FROM]->(e:Episode) \
         RETURN l.id AS id, l.slot AS slot, l.summary AS summary, l.severity AS severity, \
                l.error_type AS error_type, f.path AS file, e.agent_id AS agent, \
                toString(l.recordedAt) AS recordedAt, score \
         ORDER BY score DESC",
        params(vec![("q", floats(&q)), ("k", i((limit * 4) as i64))]),
    )?;
    let mut out = Vec::new();
    for mut h in hits {
        let score = h["score"].as_f64().unwrap_or(0.0);
        let mut hops: Option<i64> = None;
        if let Some(tf) = target_file {
            let file = h["file"].as_str().unwrap_or_default().to_string();
            if file == tf {
                hops = Some(0);
            } else {
                let r = db::rows(
                    conn,
                    "MATCH (a:File {path: $a}), (b:File {path: $b}) \
                     MATCH p = shortestPath((a)-[:IMPORTS|CO_CHANGED_WITH*..4]-(b)) RETURN length(p) AS hops",
                    params(vec![("a", s(&file)), ("b", s(tf))]),
                )?;
                hops = r.first().and_then(|r| r["hops"].as_i64());
            }
        }
        let boost = match hops {
            Some(h) => 0.12 / (1.0 + h as f64),
            None => 0.0,
        };
        h["graph_hops"] = json!(hops);
        h["final_score"] = json!(((score + boost) * 1e4).round() / 1e4);
        out.push(h);
    }
    out.sort_by(|a, b| b["final_score"].as_f64().partial_cmp(&a["final_score"].as_f64()).unwrap());
    out.truncate(limit);
    Ok(json!({"query": query, "target_file": target_file, "results": out, "elapsed_ms": ms(t)}))
}

/// risk_hotspots (core query 4): composite of churn, structural + behavioural fan-in,
/// co-change coupling and active agent warnings.
pub fn risk_hotspots(conn: &mut Connection, limit: usize) -> Result<Json> {
    let t = Instant::now();
    let rows = db::rows(
        conn,
        "MATCH (f:File) \
         WITH f, COUNT { (f)-[:CO_CHANGED_WITH]-(:File) } AS cochange, \
              COUNT { (l:Lesson)-[:APPLIES_TO]->(f) WHERE l.closedAt IS NULL } AS lessons \
         WITH f, cochange, lessons, \
              10.0 * log(1.0 + f.churn_count) + 6.0 * log(1.0 + coalesce(f.fan_in, 0)) \
              + 4.0 * log(1.0 + coalesce(f.call_in, 0)) + 2.0 * cochange + 8.0 * lessons AS risk \
         WHERE risk > 0 \
         RETURN f.path AS file, f.crate AS crate, f.loc AS loc, f.churn_count AS churn, f.fan_in AS fan_in, \
                f.call_in AS call_in, cochange AS co_changed, lessons AS active_lessons, round(risk * 100) / 100 AS risk \
         ORDER BY risk DESC, file LIMIT $limit",
        params(vec![("limit", i(limit.clamp(1, 200) as i64))]),
    )?;
    Ok(json!({"hotspots": rows, "elapsed_ms": ms(t)}))
}

/// why_coupled: the commits that explain a co-change edge.
pub fn why_coupled(conn: &mut Connection, a: &str, b: &str) -> Result<Json> {
    let t = Instant::now();
    let edge = db::rows(
        conn,
        "MATCH (:File {path: $a})-[r:CO_CHANGED_WITH]-(:File {path: $b}) RETURN r.count AS count, r.confidence AS confidence",
        params(vec![("a", s(a)), ("b", s(b))]),
    )?;
    let commits = db::rows(
        conn,
        "MATCH (au:Author)-[:AUTHORED]->(c:Commit)-[:MODIFIED]->(:File {path: $a}) \
         MATCH (c)-[:MODIFIED]->(:File {path: $b}) \
         WHERE COUNT { (c)-[:MODIFIED]->(:File) } <= 40 \
         RETURN c.sha AS sha, au.name AS author, toString(c.timestamp) AS timestamp, c.message AS message \
         ORDER BY timestamp DESC LIMIT 20",
        params(vec![("a", s(a)), ("b", s(b))]),
    )?;
    Ok(json!({"a": a, "b": b, "edge": edge.first(), "shared_commits": commits, "elapsed_ms": ms(t)}))
}

/// timeline: recent commits + agent episodes touching a file.
pub fn timeline(conn: &mut Connection, path: &str, limit: usize) -> Result<Json> {
    let t = Instant::now();
    require_file(conn, path)?;
    let commits = db::rows(
        conn,
        "MATCH (a:Author)-[:AUTHORED]->(c:Commit)-[:MODIFIED]->(:File {path: $p}) \
         RETURN 'commit' AS kind, toString(c.timestamp) AS at, a.name AS who, c.message AS what \
         ORDER BY at DESC LIMIT $n",
        params(vec![("p", s(path)), ("n", i(limit as i64))]),
    )?;
    let episodes = db::rows(
        conn,
        "MATCH (e:Episode)-[:TOUCHED]->(:File {path: $p}) \
         RETURN 'episode' AS kind, toString(e.recordedAt) AS at, e.agent_id AS who, e.task AS what \
         ORDER BY at DESC LIMIT $n",
        params(vec![("p", s(path)), ("n", i(limit as i64))]),
    )?;
    let mut all: Vec<Json> = commits.into_iter().chain(episodes).collect();
    all.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
    all.truncate(limit);
    Ok(json!({"file": path, "events": all, "elapsed_ms": ms(t)}))
}

/// search_symbols: semantic symbol discovery over the Symbol vector index.
pub fn search_symbols(conn: &mut Connection, query: &str, kind: Option<&str>, limit: usize) -> Result<Json> {
    let t = Instant::now();
    let q = embed::embed(query);
    let mut p: Params = params(vec![("q", floats(&q)), ("k", i(limit.clamp(1, 50) as i64))]);
    let filter = match kind {
        Some(k) => {
            p.insert("kind".into(), s(k));
            "WHERE s.kind = $kind "
        }
        None => "",
    };
    let rows = db::rows(
        conn,
        &format!(
            "MATCH (s:Symbol) SEARCH s IN (VECTOR INDEX symbol_embedding FOR vector($q, 256, FLOAT32) {filter}LIMIT $k) \
             SCORE AS score RETURN s.name AS name, s.kind AS kind, s.file_path AS file, s.line AS line, \
             s.signature AS signature, score ORDER BY score DESC"
        ),
        p,
    )?;
    Ok(json!({"query": query, "results": rows, "elapsed_ms": ms(t)}))
}

pub fn lesson_history(conn: &mut Connection, path: &str) -> Result<Json> {
    let t = Instant::now();
    require_file(conn, path)?;
    let mut h = memory::lesson_history(conn, path)?;
    h["elapsed_ms"] = json!(ms(t));
    Ok(h)
}
