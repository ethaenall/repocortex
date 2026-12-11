//! The core Cypher 25 queries, shared by the CLI and the MCP server.

use std::collections::BTreeMap;
use std::time::Instant;

use anyhow::{anyhow, bail, Result};
use relate::Connection;
use serde_json::{json, Value as Json};

use crate::db::{self, floats, i, params, s, Params};
use crate::embed;
use crate::memory;

fn ms(t: Instant) -> f64 {
    (t.elapsed().as_secs_f64() * 1e6).round() / 1e3
}

/// Normalize a user-supplied repo-relative path: trim whitespace, turn
/// Windows separators into `/` and strip any leading `./`.
pub fn normalize_path(path: &str) -> String {
    let mut p = path.trim().replace('\\', "/");
    while let Some(rest) = p.strip_prefix("./") {
        p = rest.trim_start_matches('/').to_string();
    }
    p
}

/// Resolve a file argument to an indexed `File` path (normalized), or fail
/// with up to 5 suggestions whose path ends with the same file name.
fn require_file(conn: &mut Connection, path: &str) -> Result<String> {
    let path = normalize_path(path);
    let r = conn.query_with_params("MATCH (f:File {path: $p}) RETURN count(f) AS n", params(vec![("p", s(&path))]))?;
    if r.rows.first().and_then(|r| r[0].as_int()).unwrap_or(0) == 0 {
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let hint = if name.is_empty() {
            Vec::new()
        } else {
            db::rows(
                conn,
                "MATCH (f:File) WHERE f.path = $name OR f.path ENDS WITH $suffix \
                 RETURN f.path AS path ORDER BY f.churn_count DESC, path LIMIT 5",
                params(vec![("name", s(&name)), ("suffix", s(format!("/{name}")))]),
            )?
        };
        let hint: Vec<&str> = hint.iter().filter_map(|h| h["path"].as_str()).collect();
        if hint.is_empty() {
            bail!("unknown file '{path}' (not in the indexed topology)");
        }
        bail!("unknown file '{path}'. Did you mean: {}", hint.join(", "));
    }
    Ok(path)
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
    let target = &require_file(conn, target)?;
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

/// Relevance floor for [`recall_lessons`]: hits whose raw vector score is
/// below this are dropped before graph re-ranking.
///
/// Relate's cosine vector index reports `score = (1 + cos) / 2` in `[0, 1]`
/// (an unrelated query still scores ~0.5), so the floor lives on that scale:
/// 0.575 is cosine 0.15. Measured on the RepoCortex store, the best hit for
/// every on-topic question scores >= 0.60 while off-topic queries ("banana
/// smoothie recipe", "kubernetes helm chart", "the quick brown fox") top out
/// at 0.556. A floor of 0.35 on this scale would be cosine -0.30 and filter
/// nothing; 0.35 on the cosine scale would drop legitimate answers (0.335).
pub const MIN_SCORE: f64 = 0.575;

/// Below this vector score a recall hit must also share a term with the
/// query (same word, or the same first four letters: `hangs` ~ `hang`).
///
/// The hashed 256-dim embedder has a noise floor: with ~120 lessons in the
/// store, the best hit for an off-topic query ("how to bake sourdough bread")
/// reaches 0.61 through 3-gram bucket collisions alone. A lexical check on
/// those mid-score hits removes the collisions without touching real
/// answers, which always name the thing they are about. Applies with the
/// default floor only: an explicit `min_score` ranks by vector score alone.
pub const LEXICAL_GATE_BELOW: f64 = 0.66;

fn shares_term(q_terms: &[String], hit: &Json) -> bool {
    if q_terms.is_empty() {
        return true;
    }
    let text = format!(
        "{} {} {} {}",
        hit["summary"].as_str().unwrap_or(""),
        hit["slot"].as_str().unwrap_or(""),
        hit["error_type"].as_str().unwrap_or(""),
        hit["file"].as_str().unwrap_or("")
    );
    let terms: std::collections::HashSet<String> = embed::tokenize(&text).into_iter().collect();
    let stem = |t: &str| t.chars().take(4).collect::<String>();
    let stems: std::collections::HashSet<String> = terms.iter().filter(|t| t.chars().count() >= 4).map(|t| stem(t)).collect();
    q_terms.iter().any(|q| terms.contains(q) || (q.chars().count() >= 4 && stems.contains(&stem(q))))
}

/// Queries shorter than this (after trimming) are refused by recall.
pub const MIN_QUERY_CHARS: usize = 3;

/// Parse and validate an `as_of` instant (ISO date `2025-06-01`, meaning
/// 00:00:00Z that day, or an ISO datetime with optional offset). Returns the
/// canonical ISO string as Relate's `datetime()` prints it.
pub fn parse_as_of(conn: &mut Connection, as_of: &str) -> Result<String> {
    let a = as_of.trim();
    let shape = a.len() >= 10
        && a.as_bytes()[..10].iter().enumerate().all(|(i, b)| if i == 4 || i == 7 { *b == b'-' } else { b.is_ascii_digit() })
        && (a.len() == 10 || matches!(a.as_bytes()[10], b'T' | b't' | b' '));
    if !shape {
        bail!("invalid as_of '{as_of}': expected an ISO date (2025-06-01) or datetime (2025-06-01T12:00:00Z)");
    }
    let a = a.replacen(' ', "T", 1);
    let r = db::rows(conn, "RETURN toString(datetime($a)) AS t", params(vec![("a", s(&a))]))
        .map_err(|e| anyhow!("invalid as_of '{as_of}': {e:#}"))?;
    r.first()
        .and_then(|r| r["t"].as_str().map(String::from))
        .ok_or_else(|| anyhow!("invalid as_of '{as_of}'"))
}

/// recall_lessons (core query 2): native filtered vector search over ACTIVE lessons
/// (`WHERE l.closedAt IS NULL` inside the index scan), re-ranked by graph
/// proximity to `target_file`. Hits scoring below [`MIN_SCORE`] are dropped.
pub fn recall_lessons(conn: &mut Connection, query: &str, target_file: Option<&str>, limit: usize) -> Result<Json> {
    recall_lessons_as_of(conn, query, target_file, limit, None, None)
}

/// [`recall_lessons`] with bi-temporal time travel and an optional floor.
///
/// * `as_of = None`: the lessons active now. The `closedAt IS NULL` filter
///   runs inside the vector index scan (superseded beliefs never consume k).
/// * `as_of = Some(t)`: the lessons an agent would have recalled at `t`:
///   `recordedAt <= t AND (closedAt IS NULL OR closedAt > t)`. That predicate
///   cannot be pushed into the index (the index pre-filter only takes the
///   indexed `closedAt` column with simple comparisons), so the scan runs
///   unfiltered with k = every lesson in the store (exact, up to 5000) and
///   the transaction-time filter is applied in Cypher right after `SEARCH`.
/// * `min_score = None` uses [`MIN_SCORE`] plus the [`LEXICAL_GATE_BELOW`]
///   term check; an explicit floor ranks by vector score alone.
pub fn recall_lessons_as_of(
    conn: &mut Connection,
    query: &str,
    target_file: Option<&str>,
    limit: usize,
    as_of: Option<&str>,
    min_score: Option<f64>,
) -> Result<Json> {
    let t = Instant::now();
    let limit = limit.clamp(1, 50);
    // an explicit floor means "rank by vector score only": no lexical gate
    let gate = min_score.is_none();
    let min_score = min_score.unwrap_or(MIN_SCORE);
    let trimmed = query.trim();
    if trimmed.chars().count() < MIN_QUERY_CHARS {
        bail!("recall query too short: give at least {MIN_QUERY_CHARS} characters describing the task or problem");
    }
    let q = embed::embed(trimmed);
    if q.iter().all(|x| *x == 0.0) || q == embed::embed("") {
        bail!("recall query '{trimmed}' has no searchable words (its embedding is constant); describe the task or problem in words");
    }
    let target_file = target_file.map(normalize_path).filter(|f| !f.is_empty());
    let as_of = as_of.map(str::trim).filter(|a| !a.is_empty()).map(|a| parse_as_of(conn, a)).transpose()?;
    const RETURN: &str = "MATCH (l)-[:APPLIES_TO]->(f:File) \
         OPTIONAL MATCH (l)-[:FROM]->(e:Episode) \
         RETURN l.id AS id, l.slot AS slot, l.summary AS summary, l.severity AS severity, \
                l.error_type AS error_type, f.path AS file, e.agent_id AS agent, \
                toString(l.recordedAt) AS recordedAt, toString(l.closedAt) AS closedAt, \
                coalesce(l.source, 'agent') AS source, l.kind AS kind, l.commits AS commits, \
                l.commit_dates AS commit_dates, l.authors AS authors, score \
         ORDER BY score DESC";
    let hits = match &as_of {
        None => db::rows(
            conn,
            &format!(
                "MATCH (l:Lesson) \
                 SEARCH l IN (VECTOR INDEX lesson_embedding FOR vector($q, 256, FLOAT32) WHERE l.closedAt IS NULL LIMIT $k) \
                 SCORE AS score WITH l, score WHERE score >= $min {RETURN}"
            ),
            params(vec![("q", floats(&q)), ("k", i((limit * 4) as i64)), ("min", db::f(min_score))]),
        )?,
        Some(at) => {
            let total = db::scalar_i64(conn, "MATCH (l:Lesson) RETURN count(l) AS n")?;
            let k = (total.clamp(1, 5000) as usize).max(limit * 4);
            db::rows(
                conn,
                &format!(
                    "MATCH (l:Lesson) \
                     SEARCH l IN (VECTOR INDEX lesson_embedding FOR vector($q, 256, FLOAT32) LIMIT $k) \
                     SCORE AS score \
                     WITH l, score WHERE score >= $min AND l.recordedAt <= datetime($at) \
                          AND (l.closedAt IS NULL OR l.closedAt > datetime($at)) {RETURN}"
                ),
                params(vec![
                    ("q", floats(&q)),
                    ("k", i(k as i64)),
                    ("min", db::f(min_score)),
                    ("at", s(at)),
                ]),
            )?
        }
    };
    let q_terms: Vec<String> = embed::tokenize(trimmed).into_iter().filter(|t| t.chars().count() >= 3).collect();
    let mut out = Vec::new();
    for mut h in hits {
        let score = h["score"].as_f64().unwrap_or(0.0);
        if gate && score < LEXICAL_GATE_BELOW && !shares_term(&q_terms, &h) {
            continue;
        }
        let mut hops: Option<i64> = None;
        if let Some(tf) = target_file.as_deref() {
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
        if let Some(o) = h.as_object_mut() {
            for k in ["kind", "commits", "commit_dates", "authors"] {
                if o.get(k).is_some_and(Json::is_null) {
                    o.remove(k);
                }
            }
        }
        h["graph_hops"] = json!(hops);
        h["final_score"] = json!(((score + boost) * 1e4).round() / 1e4);
        if as_of.is_none() {
            if let Some(o) = h.as_object_mut() {
                o.remove("closedAt");
            }
        }
        out.push(h);
    }
    out.sort_by(|a, b| {
        b["final_score"].as_f64().partial_cmp(&a["final_score"].as_f64()).unwrap_or(std::cmp::Ordering::Equal)
    });
    out.truncate(limit);
    Ok(json!({
        "query": query,
        "target_file": target_file,
        "as_of": as_of,
        "min_score": min_score,
        "results": out,
        "elapsed_ms": ms(t),
    }))
}

/// risk_hotspots (core query 4): composite of churn, structural + behavioural fan-in,
/// co-change coupling and active agent warnings.
pub fn risk_hotspots(conn: &mut Connection, limit: usize) -> Result<Json> {
    let t = Instant::now();
    if limit == 0 {
        return Ok(json!({"hotspots": [], "elapsed_ms": ms(t)}));
    }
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

/// why_coupled: the commits that explain a co-change edge. Both files must
/// be indexed; an uncoupled pair answers with `edge: null` and a `note`.
pub fn why_coupled(conn: &mut Connection, a: &str, b: &str) -> Result<Json> {
    let t = Instant::now();
    let a = &require_file(conn, a)?;
    let b = &require_file(conn, b)?;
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
    let mut out = json!({"a": a, "b": b, "edge": edge.first(), "shared_commits": commits, "elapsed_ms": ms(t)});
    if edge.is_empty() {
        out["note"] = json!(if a == b {
            "Both arguments name the same file".to_string()
        } else if commits.is_empty() {
            "No CO_CHANGED_WITH edge between these files: no indexed commit modified both".to_string()
        } else {
            format!(
                "No CO_CHANGED_WITH edge between these files: {} shared commit(s) fall below the coupling threshold",
                commits.len()
            )
        });
    }
    Ok(out)
}

/// timeline: recent commits + agent episodes touching a file.
pub fn timeline(conn: &mut Connection, path: &str, limit: usize) -> Result<Json> {
    let t = Instant::now();
    let path = &require_file(conn, path)?;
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

/// Bi-temporal lesson history of a file (every version, grouped by slot).
pub fn lesson_history(conn: &mut Connection, path: &str) -> Result<Json> {
    lesson_history_as_of(conn, path, None)
}

/// [`lesson_history`] as the store knew it at `as_of` (transaction time):
/// only versions with `recordedAt <= as_of`; a version counts as `active`
/// when it was not yet closed at `as_of` (`closedAt IS NULL OR closedAt >
/// as_of`), and closures / supersessions recorded later are hidden
/// (`closedAt`, `validTo`, `superseded_by` read as they did then).
/// `active_now` still reports today's state.
pub fn lesson_history_as_of(conn: &mut Connection, path: &str, as_of: Option<&str>) -> Result<Json> {
    let t = Instant::now();
    let path = require_file(conn, path)?;
    let as_of = as_of.map(str::trim).filter(|a| !a.is_empty()).map(|a| parse_as_of(conn, a)).transpose()?;
    let mut h = match &as_of {
        None => memory::lesson_history(conn, &path)?,
        Some(at) => history_at(conn, &path, at)?,
    };
    if as_of.is_some() {
        h["as_of"] = json!(as_of);
    }
    h["elapsed_ms"] = json!(ms(t));
    Ok(h)
}

fn history_at(conn: &mut Connection, path: &str, at: &str) -> Result<Json> {
    let rows = db::rows(
        conn,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File {path: $path}) WHERE l.recordedAt <= datetime($at) \
         OPTIONAL MATCH (l)-[:FROM]->(e:Episode) \
         OPTIONAL MATCH (l)-[:SUPERSEDES]->(old:Lesson) \
         OPTIONAL MATCH (newer:Lesson)-[:SUPERSEDES]->(l) \
         WITH l, e, old, CASE WHEN newer.recordedAt <= datetime($at) THEN newer.id END AS newer_id, \
              l.closedAt IS NOT NULL AND l.closedAt <= datetime($at) AS closed_then \
         RETURN l.slot AS slot, l.id AS id, l.summary AS summary, l.error_type AS error_type, \
                l.severity AS severity, e.agent_id AS agent, e.session AS session, \
                toString(l.validFrom) AS validFrom, \
                CASE WHEN l.validTo <= datetime($at) THEN toString(l.validTo) END AS validTo, \
                toString(l.recordedAt) AS recordedAt, \
                CASE WHEN closed_then THEN toString(l.closedAt) END AS closedAt, \
                NOT closed_then AS active, l.closedAt IS NULL AS active_now, \
                old.id AS supersedes, newer_id AS superseded_by, \
                coalesce(l.source, 'agent') AS source, l.kind AS kind, l.commits AS commits, \
                l.commit_dates AS commit_dates, l.authors AS authors \
         ORDER BY slot, l.recordedAt DESC",
        params(vec![("path", s(path)), ("at", s(at))]),
    )?;
    let mut slots: Vec<(String, Vec<Json>)> = Vec::new();
    for r in rows {
        let slot = r["slot"].as_str().unwrap_or("").to_string();
        match slots.last_mut() {
            Some((s0, v)) if *s0 == slot => v.push(r),
            _ => slots.push((slot, vec![r])),
        }
    }
    let chains: Vec<Json> = slots
        .into_iter()
        .map(|(slot, versions)| {
            let current = versions.iter().find(|v| v["active"] == json!(true)).cloned();
            json!({"slot": slot, "current": current, "versions": versions.len(), "chain": versions})
        })
        .collect();
    Ok(json!({"file": path, "slots": chains}))
}
