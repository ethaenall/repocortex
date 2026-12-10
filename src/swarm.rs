//! Multi-agent concurrency harness: N OS threads share one `Arc<Database>`,
//! each with its own `db.connect()`, racing explicit transactions onto the
//! SAME hot files (overlapping write sets) and recovering from Relate's typed
//! write-write conflicts with rollback + exponential backoff.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{ensure, Result};
use relate::Database;
use serde::Serialize;

use crate::db::{self, params, s};
use crate::memory::{self, LessonInput};

#[derive(Debug, Serialize)]
pub struct SwarmReport {
    pub agents: usize,
    pub writes_per_agent: usize,
    pub hot_files: usize,
    pub commits_attempted: u64,
    pub commits_succeeded: u64,
    pub conflicts_retried: u64,
    pub failed: u64,
    pub lost_or_corrupt_writes: i64,
    pub episodes_verified: i64,
    pub lessons_verified: i64,
    pub active_per_slot_max: i64,
    pub supersedes_edges: i64,
    pub final_node_count: i64,
    pub write_elapsed_ms: f64,
    pub commits_per_sec: f64,
    pub read_p50_us: f64,
    pub read_p95_us: f64,
    pub read_p99_us: f64,
    pub hop_read_p50_us: f64,
    pub hop_read_p95_us: f64,
}

const SYNTHETIC_FILES: &[&str] = &[
    "src/wal.rs", "src/commit.rs", "src/planner.rs", "src/executor.rs",
    "src/parser.rs", "src/storage.rs", "src/txn.rs", "src/vector.rs",
];

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    (sorted[idx] * 10.0).round() / 10.0
}

/// Prepare the bench store: schema + a handful of hot files. When the store
/// already holds an indexed repo, the hottest real files are reused.
fn hot_files(db: &Database, n: usize) -> Result<Vec<String>> {
    let mut c = db.connect()?;
    db::init_schema(&mut c)?;
    let existing = db::rows(
        &mut c,
        "MATCH (f:File) RETURN f.path AS p ORDER BY f.churn_count DESC, f.path LIMIT $n",
        params(vec![("n", db::i(n as i64))]),
    )?;
    if existing.len() >= 2 {
        return Ok(existing.iter().filter_map(|r| r["p"].as_str().map(String::from)).collect());
    }
    c.begin()?;
    for p in SYNTHETIC_FILES.iter().take(n.max(2)) {
        c.query_with_params(
            "MERGE (f:File {path: $p}) ON CREATE SET f.language = 'rust', f.loc = 100, f.churn_count = 1",
            params(vec![("p", s(*p))]),
        )?;
    }
    c.commit()?;
    Ok(SYNTHETIC_FILES.iter().take(n.max(2)).map(|s| s.to_string()).collect())
}

pub fn run(db: Arc<Database>, agents: usize, writes_per_agent: usize) -> Result<SwarmReport> {
    let files = hot_files(&db, 4)?; // few hot files => heavy write-set overlap
    let mut c = db.connect()?;
    let base_nodes = db::scalar_i64(&mut c, "MATCH (n) RETURN count(n)")?;
    let base_eps = db::scalar_i64(&mut c, "MATCH (e:Episode) WHERE e.session STARTS WITH 'swarm-' RETURN count(e)")?;
    let base_counter = db::scalar_i64(&mut c, "MATCH (f:File) RETURN coalesce(sum(f.swarm_writes), 0)")?;
    let run_tag = format!("{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis());
    drop(c);

    let attempted = Arc::new(AtomicU64::new(0));
    let retried = Arc::new(AtomicU64::new(0));
    let ok = Arc::new(AtomicU64::new(0));
    let failed = Arc::new(AtomicU64::new(0));
    let t = Instant::now();
    std::thread::scope(|sc| {
        for a in 0..agents {
            let db = Arc::clone(&db);
            let files = files.clone();
            let (attempted, retried, ok, failed) = (attempted.clone(), retried.clone(), ok.clone(), failed.clone());
            let run_tag = run_tag.clone();
            sc.spawn(move || {
                let mut conn = match db.connect() {
                    Ok(c) => c,
                    Err(e) => {
                        eprintln!("[swarm] agent {a} connect failed: {e}");
                        failed.fetch_add(writes_per_agent as u64, Ordering::Relaxed);
                        return;
                    }
                };
                for w in 0..writes_per_agent {
                    let file = &files[(a + w) % files.len()];
                    let input = LessonInput {
                        agent_id: format!("swarm-agent-{a}"),
                        file_path: file.clone(),
                        slot: format!("swarm.{}", w % 3),
                        error_type: "concurrency".into(),
                        severity: "medium".into(),
                        summary: format!("agent {a} write {w}: contention observed on {file}"),
                        session: Some(format!("swarm-{run_tag}")),
                        task: Some("bench-swarm".into()),
                        at: None,
                        lesson_id: None,
                        episode_id: None,
                        symbol: None,
                    };
                    let mut local_retries = 0u64;
                    let res = db::with_tx_retry(&mut conn, 32, |c| {
                        attempted.fetch_add(1, Ordering::Relaxed);
                        // the counter increment is a classic lost-update probe
                        c.query_with_params(
                            "MATCH (f:File {path: $p}) SET f.swarm_writes = coalesce(f.swarm_writes, 0) + 1",
                            params(vec![("p", s(file))]),
                        )?;
                        memory::record_in_tx(c, &input)
                    });
                    match res {
                        Ok((_, r)) => {
                            local_retries += r as u64;
                            ok.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(e) => {
                            eprintln!("[swarm] agent {a} write {w} failed: {e:#}");
                            failed.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    retried.fetch_add(local_retries, Ordering::Relaxed);
                }
            });
        }
    });
    let write_elapsed = t.elapsed().as_secs_f64();

    // ---- verification via Cypher
    let mut c = db.connect()?;
    let expected = (agents * writes_per_agent) as i64;
    let counter = db::scalar_i64(&mut c, "MATCH (f:File) RETURN coalesce(sum(f.swarm_writes), 0)")? - base_counter;
    let eps = db::scalar_i64(&mut c, "MATCH (e:Episode) WHERE e.session STARTS WITH 'swarm-' RETURN count(e)")? - base_eps;
    let lessons = db::scalar_i64(
        &mut c,
        &format!("MATCH (l:Lesson)-[:FROM]->(e:Episode {{session: 'swarm-{run_tag}'}}) RETURN count(l)"),
    )?;
    let active_max = db::scalar_i64(
        &mut c,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File) WHERE l.closedAt IS NULL \
         WITH f.path AS f, l.slot AS slot, count(*) AS n RETURN coalesce(max(n), 0)",
    )?;
    let sup = db::scalar_i64(
        &mut c,
        &format!("MATCH (l:Lesson)-[:FROM]->(:Episode {{session: 'swarm-{run_tag}'}}) MATCH (l)-[:SUPERSEDES]->() RETURN count(*)"),
    )?;
    let final_nodes = db::scalar_i64(&mut c, "MATCH (n) RETURN count(n)")?;
    let succeeded = ok.load(Ordering::Relaxed) as i64;
    let lost = (succeeded - counter).abs() + (succeeded - eps).abs() + (succeeded - lessons).abs();
    ensure!(final_nodes == base_nodes + 2 * succeeded, "node count mismatch: {final_nodes} != {base_nodes} + 2*{succeeded}");

    // ---- in-process read latency
    let mut lat = Vec::with_capacity(2000);
    let mut hop = Vec::with_capacity(500);
    for k in 0..2000 {
        let p = params(vec![("p", s(&files[k % files.len()]))]);
        let t = Instant::now();
        let r = c.query_with_params("MATCH (f:File {path: $p}) RETURN f.churn_count AS churn, f.memory_version AS v", p)?;
        lat.push(t.elapsed().as_secs_f64() * 1e6);
        ensure!(r.rows.len() == 1, "point read returned {} rows", r.rows.len());
    }
    for k in 0..500 {
        let p = params(vec![("p", s(&files[k % files.len()]))]);
        let t = Instant::now();
        c.query_with_params(
            "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File {path: $p}) WHERE l.closedAt IS NULL RETURN l.slot AS slot, l.summary AS summary",
            p,
        )?;
        hop.push(t.elapsed().as_secs_f64() * 1e6);
    }
    lat.sort_by(|a, b| a.partial_cmp(b).unwrap());
    hop.sort_by(|a, b| a.partial_cmp(b).unwrap());

    Ok(SwarmReport {
        agents,
        writes_per_agent,
        hot_files: files.len(),
        commits_attempted: attempted.load(Ordering::Relaxed),
        commits_succeeded: succeeded as u64,
        conflicts_retried: retried.load(Ordering::Relaxed),
        failed: failed.load(Ordering::Relaxed),
        lost_or_corrupt_writes: lost + (expected - succeeded),
        episodes_verified: eps,
        lessons_verified: lessons,
        active_per_slot_max: active_max,
        supersedes_edges: sup,
        final_node_count: final_nodes,
        write_elapsed_ms: (write_elapsed * 1e5).round() / 100.0,
        commits_per_sec: (succeeded as f64 / write_elapsed).round(),
        read_p50_us: percentile(&lat, 0.50),
        read_p95_us: percentile(&lat, 0.95),
        read_p99_us: percentile(&lat, 0.99),
        hop_read_p50_us: percentile(&hop, 0.50),
        hop_read_p95_us: percentile(&hop, 0.95),
    })
}

pub fn print_table(r: &SwarmReport) {
    let rows: Vec<(&str, String)> = vec![
        ("agent threads (Arc<Database>, 1 conn each)", r.agents.to_string()),
        ("hot files contended", r.hot_files.to_string()),
        ("transactions attempted", r.commits_attempted.to_string()),
        ("transactions committed", r.commits_succeeded.to_string()),
        ("write-write conflicts retried cleanly", r.conflicts_retried.to_string()),
        ("failed after retries", r.failed.to_string()),
        ("lost / corrupted writes", r.lost_or_corrupt_writes.to_string()),
        ("episodes verified via Cypher", r.episodes_verified.to_string()),
        ("lessons verified via Cypher", r.lessons_verified.to_string()),
        ("max active lessons per (file, slot)", r.active_per_slot_max.to_string()),
        ("SUPERSEDES edges created", r.supersedes_edges.to_string()),
        ("final node count (Cypher)", r.final_node_count.to_string()),
        ("write phase", format!("{:.1} ms ({} commits/s)", r.write_elapsed_ms, r.commits_per_sec)),
        ("point read p50 / p95 / p99", format!("{} / {} / {} µs", r.read_p50_us, r.read_p95_us, r.read_p99_us)),
        ("1-hop lesson read p50 / p95", format!("{} / {} µs", r.hop_read_p50_us, r.hop_read_p95_us)),
    ];
    let w = rows.iter().map(|(k, _)| k.chars().count()).max().unwrap_or(10);
    let v = rows.iter().map(|(_, v)| v.chars().count()).max().unwrap_or(10);
    println!("┌{}┬{}┐", "─".repeat(w + 2), "─".repeat(v + 2));
    println!("│ {:<w$} │ {:<v$} │", "RepoCortex bench-swarm", "result");
    println!("├{}┼{}┤", "─".repeat(w + 2), "─".repeat(v + 2));
    for (k, val) in rows {
        println!("│ {:<w$} │ {:>v$} │", k, val);
    }
    println!("└{}┴{}┘", "─".repeat(w + 2), "─".repeat(v + 2));
}
