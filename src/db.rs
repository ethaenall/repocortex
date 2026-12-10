//! Relate `Database` wrapper: open single-file `.rl` stores, schema init,
//! typed parameter helpers, JSON conversion and conflict-aware retry.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use relate::{Connection, Database, OpenMode, OpenOptions, Value};
use serde_json::{json, Value as Json};

pub type Params = BTreeMap<String, Value>;

/// Every schema statement RepoCortex relies on. Idempotent (`IF NOT EXISTS`).
pub const SCHEMA: &[&str] = &[
    // uniqueness constraints
    "CREATE CONSTRAINT file_path IF NOT EXISTS FOR (f:File) REQUIRE f.path IS UNIQUE",
    "CREATE CONSTRAINT symbol_id IF NOT EXISTS FOR (s:Symbol) REQUIRE s.id IS UNIQUE",
    "CREATE CONSTRAINT commit_sha IF NOT EXISTS FOR (c:Commit) REQUIRE c.sha IS UNIQUE",
    "CREATE CONSTRAINT author_name IF NOT EXISTS FOR (a:Author) REQUIRE a.name IS UNIQUE",
    "CREATE CONSTRAINT episode_id IF NOT EXISTS FOR (e:Episode) REQUIRE e.id IS UNIQUE",
    "CREATE CONSTRAINT lesson_id IF NOT EXISTS FOR (l:Lesson) REQUIRE l.id IS UNIQUE",
    // range indexes
    "CREATE INDEX lesson_slot IF NOT EXISTS FOR (l:Lesson) ON (l.slot)",
    "CREATE INDEX symbol_name IF NOT EXISTS FOR (s:Symbol) ON (s.name)",
    // filtered vector index: superseded lessons are filtered INSIDE the scan
    "CREATE VECTOR INDEX lesson_embedding IF NOT EXISTS FOR (l:Lesson) ON (l.embedding) WITH [l.closedAt] \
     OPTIONS {indexConfig: {`vector.dimensions`: 256, `vector.similarity_function`: 'cosine'}}",
    // semantic symbol discovery
    "CREATE VECTOR INDEX symbol_embedding IF NOT EXISTS FOR (s:Symbol) ON (s.embedding) WITH [s.kind] \
     OPTIONS {indexConfig: {`vector.dimensions`: 256, `vector.similarity_function`: 'cosine'}}",
];

/// Open (or create) a store. Paths ending in `.rl` are Relate single-file bundles.
pub fn open(path: &str) -> Result<Arc<Database>> {
    let db = Database::open(path).with_context(|| format!("opening Relate store {path}"))?;
    Ok(Arc::new(db))
}

/// Open an existing store read-only (coexists with other read-only openers).
pub fn open_read_only(path: &str) -> Result<Arc<Database>> {
    let db = Database::open_with(path, OpenOptions::with_mode(OpenMode::ReadOnly))
        .with_context(|| format!("opening Relate store {path} read-only"))?;
    Ok(Arc::new(db))
}

/// Rewrite a store into a fresh, compacted copy (snapshot + empty WAL) via
/// Relate's `Database::clone`, then atomically replace the original. Used
/// after bulk writes so the committed `.rl` carries no WAL history.
pub fn compact(path: &str) -> Result<()> {
    let tmp = format!("{path}.compact.tmp.rl");
    let _ = std::fs::remove_file(&tmp);
    Database::clone(path, &tmp, relate::CloneOptions::default())
        .with_context(|| format!("compacting {path}"))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {path}"))?;
    Ok(())
}

pub fn init_schema(conn: &mut Connection) -> Result<()> {
    for stmt in SCHEMA {
        conn.query(stmt).with_context(|| format!("schema: {stmt}"))?;
    }
    Ok(())
}

/// Is this a transient error that a retry loop should handle
/// (write-write conflict or a retryable processing cap)?
pub fn is_retryable(e: &relate::Error) -> bool {
    relate::error_info(e).retryable || matches!(e.unlocated(), relate::Error::Conflict)
}

/// Find a typed Relate error anywhere in an anyhow chain.
pub fn relate_error(e: &anyhow::Error) -> Option<&relate::Error> {
    e.chain().find_map(|c| c.downcast_ref::<relate::Error>())
}

pub fn is_retryable_any(e: &anyhow::Error) -> bool {
    relate_error(e).map(is_retryable).unwrap_or(false)
}

/// Run `body` inside an explicit transaction; on a retryable conflict roll
/// back and retry with exponential backoff (+ deterministic jitter).
/// Returns `(value, retries)`.
pub fn with_tx_retry<T>(
    conn: &mut Connection,
    max_attempts: u32,
    mut body: impl FnMut(&mut Connection) -> Result<T>,
) -> Result<(T, u32)> {
    let mut retries = 0u32;
    let mut jitter_state: u64 = 0x9E3779B97F4A7C15 ^ (std::process::id() as u64);
    loop {
        conn.begin()?;
        let outcome = body(conn).and_then(|v| {
            conn.commit()?;
            Ok(v)
        });
        match outcome {
            Ok(v) => return Ok((v, retries)),
            Err(e) => {
                if conn.in_transaction() {
                    let _ = conn.rollback();
                }
                if is_retryable_any(&e) && retries + 1 < max_attempts {
                    retries += 1;
                    jitter_state ^= jitter_state << 13;
                    jitter_state ^= jitter_state >> 7;
                    jitter_state ^= jitter_state << 17;
                    let base = 200u64 << retries.min(8); // 400us .. 51ms
                    let jitter = jitter_state % (base / 2 + 1);
                    std::thread::sleep(Duration::from_micros(base + jitter));
                    continue;
                }
                return Err(e);
            }
        }
    }
}

// ---------------------------------------------------------------- values

pub fn s(v: impl AsRef<str>) -> Value {
    Value::String(v.as_ref().into())
}

pub fn i(v: i64) -> Value {
    Value::Int(v)
}

pub fn f(v: f64) -> Value {
    Value::Float(v)
}

pub fn list(v: Vec<Value>) -> Value {
    Value::List(Arc::new(v))
}

pub fn floats(v: &[f32]) -> Value {
    list(v.iter().map(|x| Value::Float(*x as f64)).collect())
}

pub fn map(entries: Vec<(&str, Value)>) -> Value {
    let m: BTreeMap<String, Value> = entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect();
    Value::map(m)
}

pub fn params(entries: Vec<(&str, Value)>) -> Params {
    entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect()
}

/// Convert a Relate value to plain JSON (temporals become ISO strings,
/// vectors become arrays).
pub fn to_json(v: &Value) -> Json {
    match v {
        Value::Temporal(t) => Json::String(t.iso_string()),
        Value::Vector { .. } => v.to_json_plain()["values"].clone(),
        Value::List(xs) => Json::Array(xs.iter().map(to_json).collect()),
        Value::Map(m) => Json::Object(m.iter().map(|(k, v)| (k.to_string(), to_json(v))).collect()),
        Value::Float(x) if x.is_finite() => json!((x * 1e6).round() / 1e6),
        _ => v.to_json_plain(),
    }
}

/// Run a query and return rows as JSON objects keyed by column name.
pub fn rows(conn: &mut Connection, cypher: &str, p: Params) -> Result<Vec<Json>> {
    let r = conn
        .query_with_params(cypher, p)
        .with_context(|| format!("query failed: {}", first_line(cypher)))?;
    let cols = r.header.columns.clone();
    Ok(r
        .rows
        .iter()
        .map(|row| {
            let mut o = serde_json::Map::new();
            for (c, v) in cols.iter().zip(row) {
                o.insert(c.clone(), to_json(v));
            }
            Json::Object(o)
        })
        .collect())
}

pub fn scalar_i64(conn: &mut Connection, cypher: &str) -> Result<i64> {
    let r = conn.query(cypher)?;
    Ok(r.rows.first().and_then(|r| r.first()).and_then(|v| v.as_int()).unwrap_or(0))
}

fn first_line(s: &str) -> String {
    s.split_whitespace().take(12).collect::<Vec<_>>().join(" ")
}

/// Node and relationship counts by label / type.
pub fn stats(conn: &mut Connection) -> Result<Json> {
    let labels = rows(
        conn,
        "MATCH (n) RETURN labels(n)[0] AS label, count(*) AS count ORDER BY count DESC",
        Params::new(),
    )?;
    let rels = rows(
        conn,
        "MATCH ()-[r]->() RETURN type(r) AS type, count(*) AS count ORDER BY count DESC",
        Params::new(),
    )?;
    let nodes: i64 = labels.iter().filter_map(|r| r["count"].as_i64()).sum();
    let edges: i64 = rels.iter().filter_map(|r| r["count"].as_i64()).sum();
    Ok(json!({"nodes": nodes, "edges": edges, "labels": labels, "relationships": rels}))
}

/// UTC ISO-8601 timestamp for "now" without pulling in chrono.
pub fn now_iso() -> String {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    iso_from_unix(d.as_secs() as i64, d.subsec_millis())
}

pub fn iso_from_unix(secs: i64, millis: u32) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // civil-from-days (Howard Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60,
        millis
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn iso() {
        assert_eq!(super::iso_from_unix(0, 0), "1970-01-01T00:00:00.000Z");
        assert_eq!(super::iso_from_unix(1_765_000_000, 5), "2025-12-06T05:46:40.005Z");
    }
}
