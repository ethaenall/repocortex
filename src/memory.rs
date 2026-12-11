//! Bi-temporal multi-agent memory: `Episode` → `Lesson`, with atomic
//! supersession.
//!
//! * valid time: `validFrom` / `validTo` — when the lesson was true about the code
//! * transaction time: `recordedAt` / `closedAt` — when the agent believed it
//!
//! Recording a lesson for a `(file, slot)` that already has an active lesson
//! closes the old one (`closedAt = validTo = now`) and links
//! `(new)-[:SUPERSEDES]->(old)` inside ONE Relate transaction, so no reader
//! ever sees two active beliefs for the same slot, even under concurrent writers.

use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{bail, Result};
use relate::Connection;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};

use crate::db::{self, floats, params, s};
use crate::embed;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LessonInput {
    pub agent_id: String,
    pub file_path: String,
    pub slot: String,
    pub error_type: String,
    pub severity: String,
    pub summary: String,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
    /// Explicit ISO-8601 timestamp (deterministic seeding); defaults to now.
    #[serde(default)]
    pub at: Option<String>,
    /// Explicit ids (deterministic seeding); generated when absent.
    #[serde(default)]
    pub lesson_id: Option<String>,
    #[serde(default)]
    pub episode_id: Option<String>,
    /// Optional symbol name in `file_path` the lesson also applies to.
    #[serde(default)]
    pub symbol: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Recorded {
    pub lesson_id: String,
    pub episode_id: String,
    pub superseded: Option<String>,
    pub recorded_at: String,
    pub retries: u32,
}

static SEQ: AtomicU64 = AtomicU64::new(0);

fn fresh_id(prefix: &str, agent: &str) -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let clean: String = agent.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(24).collect();
    format!("{prefix}-{clean}-{nanos:x}-{seq}")
}

pub const SEVERITIES: &[&str] = &["low", "medium", "high", "critical"];

/// The statements of one `record_lesson`, run on an already-open transaction.
pub fn record_in_tx(conn: &mut Connection, input: &LessonInput) -> Result<Recorded> {
    if !SEVERITIES.contains(&input.severity.as_str()) {
        bail!("severity must be one of {SEVERITIES:?}");
    }
    let at = input.at.clone().unwrap_or_else(db::now_iso);
    let lesson_id = input.lesson_id.clone().unwrap_or_else(|| fresh_id("lesson", &input.agent_id));
    let episode_id = input.episode_id.clone().unwrap_or_else(|| fresh_id("ep", &input.agent_id));
    let emb = embed::embed(&format!(
        "{} {} {} {} {}",
        input.slot, input.error_type, input.summary, input.file_path, input.symbol.clone().unwrap_or_default()
    ));

    // 1. the file must exist in the topology. Bumping `memory_version` makes
    //    the File node the conflict anchor: two agents racing on the same
    //    file write the same node, so Relate's optimistic concurrency turns a
    //    would-be write skew (two "active" lessons) into a retryable
    //    `Error::Conflict`.
    let found = conn.query_with_params(
        "MATCH (f:File {path: $path}) SET f.memory_version = coalesce(f.memory_version, 0) + 1 RETURN count(f) AS n",
        params(vec![("path", s(&input.file_path))]),
    )?;
    if found.rows.first().and_then(|r| r[0].as_int()).unwrap_or(0) == 0 {
        bail!("unknown file: {} (not in the indexed topology)", input.file_path);
    }

    // 2. the currently active belief for this (file, slot), if any
    let active = conn.query_with_params(
        "MATCH (old:Lesson {slot: $slot})-[:APPLIES_TO]->(:File {path: $path}) \
         WHERE old.closedAt IS NULL RETURN old.id AS id ORDER BY old.recordedAt DESC",
        params(vec![("slot", s(&input.slot)), ("path", s(&input.file_path))]),
    )?;
    let superseded: Vec<String> = active
        .rows
        .iter()
        .filter_map(|r| r[0].as_string().map(String::from))
        .collect();

    // 3. episode + lesson + edges
    let p = params(vec![
        ("eid", s(&episode_id)),
        ("lid", s(&lesson_id)),
        ("agent", s(&input.agent_id)),
        ("session", s(input.session.clone().unwrap_or_else(|| format!("{}-session", input.agent_id)))),
        ("task", s(input.task.clone().unwrap_or_else(|| input.summary.chars().take(80).collect()))),
        ("path", s(&input.file_path)),
        ("slot", s(&input.slot)),
        ("etype", s(&input.error_type)),
        ("sev", s(&input.severity)),
        ("summary", s(&input.summary)),
        ("at", s(&at)),
        ("emb", floats(&emb)),
    ]);
    conn.query_with_params(
        "MATCH (f:File {path: $path}) \
         CREATE (e:Episode {id: $eid, agent_id: $agent, session: $session, task: $task, recordedAt: datetime($at)}) \
         CREATE (e)-[:TOUCHED]->(f) \
         CREATE (l:Lesson {id: $lid, slot: $slot, summary: $summary, error_type: $etype, severity: $sev, \
                 agent_id: $agent, file_path: $path, validFrom: datetime($at), validTo: null, source: 'agent', \
                 recordedAt: datetime($at), closedAt: null, embedding: vector($emb, 256, FLOAT32)}) \
         CREATE (l)-[:FROM]->(e) \
         CREATE (l)-[:APPLIES_TO]->(f)",
        p,
    )?;
    if let Some(sym) = &input.symbol {
        conn.query_with_params(
            "MATCH (l:Lesson {id: $lid}) MATCH (f:File {path: $path})-[:CONTAINS]->(s:Symbol {name: $sym}) \
             WITH l, s ORDER BY s.line LIMIT 1 CREATE (l)-[:APPLIES_TO]->(s)",
            params(vec![("lid", s(&lesson_id)), ("path", s(&input.file_path)), ("sym", s(sym))]),
        )?;
    }

    // 4. bi-temporal supersession (same transaction)
    for old in &superseded {
        conn.query_with_params(
            "MATCH (new:Lesson {id: $lid}) MATCH (old:Lesson {id: $old}) \
             SET old.closedAt = datetime($at), old.validTo = datetime($at) \
             CREATE (new)-[:SUPERSEDES]->(old)",
            params(vec![("lid", s(&lesson_id)), ("old", s(old)), ("at", s(&at))]),
        )?;
    }
    Ok(Recorded { lesson_id, episode_id, superseded: superseded.into_iter().next(), recorded_at: at, retries: 0 })
}

/// Where a lesson came from, stored as plain properties on the `Lesson` node.
///
/// `source` is `"agent"` (default for every `record_lesson`), `"seed"` (the
/// hand-written demo memories) or `"git-mined"` (extracted from the
/// repository's own history by `mine`), `"challenge"` (test rollbacks) or `"witness"` (generated tests).
/// Mined lessons also carry the commits
/// they were derived from, so every claim can be checked with `git show`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Provenance {
    pub source: String,
    /// Mining rule that produced the lesson (`revert`, `fixup`, `missed-partner`, ...).
    #[serde(default)]
    pub kind: Option<String>,
    /// Full commit shas, oldest first.
    #[serde(default)]
    pub commits: Vec<String>,
    /// ISO-8601 author dates of `commits`, same order.
    #[serde(default)]
    pub commit_dates: Vec<String>,
    /// Author names of `commits`, same order.
    #[serde(default)]
    pub authors: Vec<String>,
    /// Verbatim excerpt of the commit message / release note the lesson rests on.
    #[serde(default)]
    pub evidence: Option<String>,
    /// Why the commits were linked (shared ticket, PR reference, shared words).
    #[serde(default)]
    pub link: Option<String>,
    /// Text to embed instead of the summary (shas, dates and template words
    /// in a long mined summary only add noise to the vector).
    #[serde(default)]
    pub embed_text: Option<String>,
}

/// [`record_in_tx`] plus the provenance properties, in the same transaction.
pub fn record_with_provenance_in_tx(conn: &mut Connection, input: &LessonInput, prov: &Provenance) -> Result<Recorded> {
    let rec = record_in_tx(conn, input)?;
    let strs = |v: &[String]| db::list(v.iter().map(s).collect());
    conn.query_with_params(
        "MATCH (l:Lesson {id: $lid}) SET l.source = $source, l.kind = $kind, l.commits = $commits, \
         l.commit_dates = $dates, l.authors = $authors, l.evidence = $evidence, l.link = $link",
        params(vec![
            ("lid", s(&rec.lesson_id)),
            ("source", s(&prov.source)),
            ("kind", prov.kind.as_deref().map(s).unwrap_or(relate::Value::Null)),
            ("commits", strs(&prov.commits)),
            ("dates", strs(&prov.commit_dates)),
            ("authors", strs(&prov.authors)),
            ("evidence", prov.evidence.as_deref().map(s).unwrap_or(relate::Value::Null)),
            ("link", prov.link.as_deref().map(s).unwrap_or(relate::Value::Null)),
        ]),
    )?;
    if let Some(text) = &prov.embed_text {
        let emb = embed::embed(&format!("{} {} {} {}", input.slot, input.error_type, text, input.file_path));
        conn.query_with_params(
            "MATCH (l:Lesson {id: $lid}) SET l.embedding = vector($emb, 256, FLOAT32)",
            params(vec![("lid", s(&rec.lesson_id)), ("emb", floats(&emb))]),
        )?;
    }
    Ok(rec)
}

/// [`record_lesson`] with [`Provenance`]: one transaction, conflict retry.
pub fn record_with_provenance(conn: &mut Connection, input: &LessonInput, prov: &Provenance) -> Result<Recorded> {
    let (mut rec, retries) = db::with_tx_retry(conn, 12, |c| record_with_provenance_in_tx(c, input, prov))?;
    rec.retries = retries;
    Ok(rec)
}

/// `record_lesson`: explicit transaction + conflict retry with backoff.
pub fn record_lesson(conn: &mut Connection, input: &LessonInput) -> Result<Recorded> {
    let (mut rec, retries) = db::with_tx_retry(conn, 12, |c| record_in_tx(c, input))?;
    rec.retries = retries;
    Ok(rec)
}

/// Full bi-temporal history for a file: every lesson ever recorded, grouped
/// by slot into supersession chains (newest first).
pub fn lesson_history(conn: &mut Connection, file_path: &str) -> Result<Json> {
    let rows = db::rows(
        conn,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File {path: $path}) \
         OPTIONAL MATCH (l)-[:FROM]->(e:Episode) \
         OPTIONAL MATCH (l)-[:SUPERSEDES]->(old:Lesson) \
         OPTIONAL MATCH (newer:Lesson)-[:SUPERSEDES]->(l) \
         RETURN l.slot AS slot, l.id AS id, l.summary AS summary, l.error_type AS error_type, \
                l.severity AS severity, e.agent_id AS agent, e.session AS session, \
                toString(l.validFrom) AS validFrom, toString(l.validTo) AS validTo, \
                toString(l.recordedAt) AS recordedAt, toString(l.closedAt) AS closedAt, \
                l.closedAt IS NULL AS active, old.id AS supersedes, newer.id AS superseded_by, \
                coalesce(l.source, 'agent') AS source, l.kind AS kind, l.commits AS commits, \
                l.commit_dates AS commit_dates, l.authors AS authors \
         ORDER BY slot, l.recordedAt DESC",
        params(vec![("path", s(file_path))]),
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
    Ok(json!({"file": file_path, "slots": chains}))
}

/// Value helper for callers building lesson rows by hand.
pub fn severity_weight(sev: &str) -> f64 {
    match sev {
        "critical" => 4.0,
        "high" => 3.0,
        "medium" => 2.0,
        _ => 1.0,
    }
}
