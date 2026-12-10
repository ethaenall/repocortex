//! Reproducible latency benchmark for RepoCortex.
//!
//! ```text
//! cargo build --release            # the end-to-end rows spawn target/release/repocortex
//! cargo run --release --example bench -- [--db data/relate-repo.rl] [--iters N] [--json]
//! ```
//!
//! In-process rows reuse one read-only handle (warm caches). The COLD row opens a
//! fresh handle each sample. The write row runs on a copy under /tmp/bench/ and
//! never touches the source store. The end-to-end rows spawn the CLI binary, so
//! they include process start, store open and JSON output.

use std::hint::black_box;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use relate::Connection;
use repocortex::db::{self, params, s};
use repocortex::mcp::{McpServer, Store};
use repocortex::memory::{self, LessonInput};
use repocortex::{queries, review};
use serde_json::{json, Value as Json};

const TARGET: &str = "relate/relate-executor/src/exec/scope/mod.rs";
const COUPLED_B: &str = "relate/relate-planner/src/names.rs";
const RECALL_Q: &str = "is it safe to delete WAL files to save space?";
const SYMBOL_Q: &str = "group commit fsync batch";
const HOOK_INPUT: &str = r#"{"tool_name":"Edit","tool_input":{"file_path":"/x/relate/relate-storage/src/wal.rs"}}"#;
/// Per-row wall-clock budget: a slow row stops early (but keeps >= 5 samples).
const ROW_BUDGET: Duration = Duration::from_secs(15);

struct Args {
    db: String,
    iters: usize,
    json: bool,
}

fn parse_args() -> Result<Args> {
    let mut a = Args { db: "data/relate-repo.rl".into(), iters: 200, json: false };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--db" => a.db = it.next().context("--db needs a path")?,
            "--iters" => a.iters = it.next().context("--iters needs a number")?.parse().context("--iters")?,
            "--json" => a.json = true,
            "-h" | "--help" => {
                println!("usage: bench [--db PATH] [--iters N] [--json]");
                std::process::exit(0);
            }
            other => bail!("unknown argument '{other}' (try --help)"),
        }
    }
    if a.iters == 0 {
        bail!("--iters must be >= 1");
    }
    Ok(a)
}

struct Row {
    group: &'static str,
    name: String,
    samples: Vec<Duration>,
}

impl Row {
    fn pct(&self, p: f64) -> Duration {
        // nearest-rank percentile on the sorted samples
        let n = self.samples.len();
        let rank = ((p / 100.0) * n as f64).ceil().max(1.0) as usize;
        self.samples[rank.min(n) - 1]
    }
    fn mean(&self) -> Duration {
        self.samples.iter().sum::<Duration>() / self.samples.len() as u32
    }
}

/// Warm up, then sample `f` up to `iters` times (stopping early past ROW_BUDGET).
fn measure<F: FnMut() -> Result<()>>(group: &'static str, name: &str, iters: usize, warmup: usize, mut f: F) -> Result<Row> {
    for _ in 0..warmup {
        f().with_context(|| format!("warm-up of '{name}'"))?;
    }
    let mut samples = Vec::with_capacity(iters);
    let start = Instant::now();
    for i in 0..iters {
        let t = Instant::now();
        f().with_context(|| format!("'{name}'"))?;
        samples.push(t.elapsed());
        if i >= 4 && start.elapsed() > ROW_BUDGET {
            break;
        }
    }
    samples.sort();
    eprintln!("[bench] {name}: {} samples", samples.len());
    Ok(Row { group, name: name.to_string(), samples })
}

fn first_line(conn: &mut Connection, cypher: &str, p: db::Params) -> Result<usize> {
    Ok(black_box(db::rows(conn, cypher, p)?).len())
}

fn fmt(d: Duration) -> String {
    let us = d.as_secs_f64() * 1e6;
    if us < 1000.0 {
        format!("{us:.0} µs")
    } else if us < 100_000.0 {
        format!("{:.2} ms", us / 1e3)
    } else {
        format!("{:.0} ms", us / 1e3)
    }
}

fn sh(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn machine(db_path: &str) -> Json {
    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|c| c.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split(':').nth(1)).map(|s| s.trim().to_string()))
        .unwrap_or_else(|| "unknown".into());
    let os = std::fs::read_to_string("/etc/os-release")
        .ok()
        .and_then(|c| c.lines().find(|l| l.starts_with("PRETTY_NAME=")).map(|l| l[12..].trim_matches('"').to_string()))
        .unwrap_or_else(|| std::env::consts::OS.into());
    let cores = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0);
    let sha = sh("git", &["rev-parse", "--short", "HEAD"]).unwrap_or_else(|| "unknown".into());
    let dirty = sh("git", &["status", "--porcelain", "--untracked-files=no"]).map(|s| !s.is_empty()).unwrap_or(false);
    let size = std::fs::metadata(db_path).map(|m| m.len()).unwrap_or(0);
    json!({
        "cpu": cpu, "logical_cores": cores, "os": os, "arch": std::env::consts::ARCH,
        "git_sha": sha, "git_dirty": dirty, "relate": "1.6", "db": db_path,
        "db_mb": (size as f64 / 1_048_576.0 * 10.0).round() / 10.0,
    })
}

fn main() -> Result<()> {
    let a = parse_args()?;
    if !Path::new(&a.db).exists() {
        bail!("store {} not found (run from the repo root or pass --db)", a.db);
    }
    let n = a.iters;
    let fast_warm = (n / 10).clamp(3, 20);
    let mut rows: Vec<Row> = Vec::new();

    // ---------------- in-process, warm read-only handle ----------------
    let database = db::open_read_only(&a.db)?;
    let mut c = database.connect()?;
    let stats = db::stats(&mut c).unwrap_or(json!(null));
    // The file with the most active lessons drives the 1-hop memory read.
    let lesson_file = db::rows(
        &mut c,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File) WHERE l.closedAt IS NULL \
         RETURN f.path AS p, count(l) AS n ORDER BY n DESC, p LIMIT 1",
        Default::default(),
    )?
    .first()
    .and_then(|r| r["p"].as_str().map(String::from))
    .unwrap_or_else(|| "relate/relate-storage/src/wal.rs".into());

    rows.push(measure("in-process", "point read File.path", n, fast_warm, || {
        first_line(&mut c, "MATCH (f:File {path: $p}) RETURN f.path AS p, f.loc AS loc", params(vec![("p", s(TARGET))]))?;
        Ok(())
    })?);
    rows.push(measure("in-process", "1-hop memory read Lesson-APPLIES_TO->File", n, fast_warm, || {
        first_line(
            &mut c,
            "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File {path: $p}) WHERE l.closedAt IS NULL \
             RETURN l.severity AS severity, l.slot AS slot, l.summary AS summary",
            params(vec![("p", s(lesson_file.as_str()))]),
        )?;
        Ok(())
    })?);
    rows.push(measure("in-process", "blast_radius(scope/mod.rs, depth 2)", n, 3, || {
        black_box(queries::blast_radius(&mut c, TARGET, 2)?);
        Ok(())
    })?);
    // Breakdown: the sub-queries blast_radius issues, timed alone.
    let p = || params(vec![("path", s(TARGET))]);
    for (label, q) in [
        ("  └ IMPORTS*1..2 importers", "MATCH path = (d:File)-[:IMPORTS*1..2]->(t:File {path: $path}) WHERE d <> t RETURN d.path AS file, min(length(path)) AS hops ORDER BY hops, file LIMIT 200"),
        ("  └ 1-hop callers", "MATCH (t:File {path: $path})-[:CONTAINS]->(s:Symbol)<-[:CALLS]-(c:Symbol)<-[:CONTAINS]-(cf:File) WHERE cf <> t RETURN cf.path AS file, count(DISTINCT c) AS n, collect(DISTINCT s.name)[0..5] AS called ORDER BY n DESC, file LIMIT 200"),
        ("  └ 2-hop callers", "MATCH (t:File {path: $path})-[:CONTAINS]->(s:Symbol)<-[:CALLS]-(:Symbol)<-[:CALLS]-(c:Symbol)<-[:CONTAINS]-(cf:File) WHERE cf <> t RETURN cf.path AS file, count(DISTINCT c) AS n, collect(DISTINCT s.name)[0..5] AS called ORDER BY n DESC, file LIMIT 200"),
        ("  └ CO_CHANGED_WITH", "MATCH (t:File {path: $path})-[r:CO_CHANGED_WITH]-(o:File) RETURN o.path AS file, r.count AS count, r.confidence AS confidence ORDER BY confidence DESC, count DESC LIMIT 50"),
        ("  └ outgoing deps (UNION)", "MATCH (t:File {path: $path})-[:IMPORTS]->(d:File) RETURN d.path AS file UNION MATCH (t:File {path: $path})-[:CONTAINS]->(:Symbol)-[:CALLS]->(:Symbol)<-[:CONTAINS]-(d:File) WHERE d <> t RETURN d.path AS file"),
    ] {
        rows.push(measure("blast_radius parts", label, n, 3, || {
            first_line(&mut c, q, p())?;
            Ok(())
        })?);
    }
    rows.push(measure("in-process", "recall_lessons(WAL question)", n, 3, || {
        black_box(queries::recall_lessons(&mut c, RECALL_Q, None, 5)?);
        Ok(())
    })?);
    rows.push(measure("in-process", "risk_hotspots(10)", n, 3, || {
        black_box(queries::risk_hotspots(&mut c, 10)?);
        Ok(())
    })?);
    rows.push(measure("in-process", "why_coupled(scope/mod.rs, names.rs)", n, 3, || {
        black_box(queries::why_coupled(&mut c, TARGET, COUPLED_B)?);
        Ok(())
    })?);
    rows.push(measure("in-process", "search_symbols(group commit fsync)", n, 3, || {
        black_box(queries::search_symbols(&mut c, SYMBOL_Q, None, 10)?);
        Ok(())
    })?);
    let one = vec![TARGET.to_string()];
    rows.push(measure("in-process", "review(1 file)", n, 3, || {
        black_box(review::review(&mut c, &one)?);
        Ok(())
    })?);
    let five: Vec<String> = [
        TARGET,
        COUPLED_B,
        "relate/relate-storage/src/wal.rs",
        "relate/relate-executor/src/exec/mod.rs",
        lesson_file.as_str(),
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    rows.push(measure("in-process", "review(5 files)", n, 3, || {
        black_box(review::review(&mut c, &five)?);
        Ok(())
    })?);
    drop(c);
    let mut server = McpServer::new(Store::Shared(database.clone()));
    let mut id = 0u64;
    rows.push(measure("in-process", "MCP tools/call blast_radius (JSON-RPC)", n, 3, || {
        id += 1;
        let msg = json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": "blast_radius", "arguments": {"target_file": TARGET, "depth": 2}}});
        let resp = server.handle(&msg).context("no response")?;
        if resp["result"]["isError"] != json!(false) {
            bail!("MCP error: {resp}");
        }
        black_box(resp);
        Ok(())
    })?);
    drop(server);
    drop(database);

    // ---------------- cold open ----------------
    rows.push(measure("cold", "COLD open_read_only + first point read", 10, 1, || {
        let d = db::open_read_only(&a.db)?;
        let mut c = d.connect()?;
        let hit = first_line(&mut c, "MATCH (f:File {path: $p}) RETURN f.path AS p", params(vec![("p", s(TARGET))]))?;
        if hit != 1 {
            bail!("point read missed");
        }
        Ok(())
    })?);

    // ---------------- writes on a /tmp copy ----------------
    std::fs::create_dir_all("/tmp/bench")?;
    let copy = "/tmp/bench/bench-write.rl";
    let _ = std::fs::remove_file(copy);
    std::fs::copy(&a.db, copy).with_context(|| format!("copying {} -> {copy}", a.db))?;
    {
        let wdb = db::open(copy)?;
        let mut wc = wdb.connect()?;
        let mut k = 0u32;
        let mut superseded = 0u32;
        let row = measure("write (/tmp copy)", "record_lesson (same slot => supersession, 20 writes)", 20, 1, || {
            k += 1;
            let input = LessonInput {
                agent_id: "bench".into(),
                file_path: TARGET.into(),
                slot: "bench-slot".into(),
                error_type: "invariant".into(),
                severity: "medium".into(),
                summary: format!("benchmark lesson #{k}: scope resolution must stay deterministic"),
                session: Some("bench".into()),
                task: None,
                at: None,
                lesson_id: None,
                episode_id: None,
                symbol: None,
            };
            if memory::record_lesson(&mut wc, &input)?.superseded.is_some() {
                superseded += 1;
            }
            Ok(())
        })?;
        if superseded < 20 {
            bail!("expected every timed write to supersede, got {superseded}/20");
        }
        rows.push(row);
        drop(wc);
        wdb.checkpoint()?;
    }
    let _ = std::fs::remove_file(copy);

    // ---------------- end-to-end processes ----------------
    let bin = "target/release/repocortex";
    if !Path::new(bin).exists() {
        eprintln!("[bench] {bin} missing; running cargo build --release --bin repocortex");
        let st = Command::new("cargo").args(["build", "--release", "--bin", "repocortex"]).status()?;
        if !st.success() {
            bail!("cargo build --release failed");
        }
    }
    let mut hook_ctx_ok = false;
    rows.push(measure("end-to-end process", "`repocortex hook` (PreToolUse Edit wal.rs)", 15, 2, || {
        let mut child = Command::new(bin)
            .args(["hook", "--db", &a.db])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        child.stdin.take().context("stdin")?.write_all(HOOK_INPUT.as_bytes())?;
        let out = child.wait_with_output()?;
        if !out.status.success() {
            bail!("hook exited with {}", out.status);
        }
        hook_ctx_ok = String::from_utf8_lossy(&out.stdout).contains("additionalContext");
        Ok(())
    })?);
    if !hook_ctx_ok {
        eprintln!("[bench] warning: hook produced no additionalContext");
    }
    rows.push(measure("end-to-end process", "`repocortex query blast-radius scope/mod.rs`", 10, 2, || {
        let out = Command::new(bin)
            .args(["query", "--db", &a.db, "--json", "blast-radius", TARGET])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        if !out.status.success() || out.stdout.is_empty() {
            bail!("query exited with {}", out.status);
        }
        Ok(())
    })?);

    // ---------------- report ----------------
    let info = machine(&a.db);
    if a.json {
        let results: Vec<Json> = rows
            .iter()
            .map(|r| {
                let us = |d: Duration| (d.as_secs_f64() * 1e7).round() / 10.0;
                json!({"group": r.group, "name": r.name.trim_start_matches("  └ "), "n": r.samples.len(),
                    "p50_us": us(r.pct(50.0)), "p95_us": us(r.pct(95.0)), "p99_us": us(r.pct(99.0)), "mean_us": us(r.mean())})
            })
            .collect();
        println!("{}", serde_json::to_string_pretty(&json!({"machine": info, "store": stats, "iters": n, "results": results}))?);
        return Ok(());
    }
    println!();
    println!("RepoCortex benchmark  (git {}{}, relate {})", info["git_sha"].as_str().unwrap_or(""),
        if info["git_dirty"] == json!(true) { "+dirty" } else { "" }, info["relate"].as_str().unwrap_or(""));
    println!("CPU: {}  ({} logical cores, {})", info["cpu"].as_str().unwrap_or(""), info["logical_cores"], info["arch"].as_str().unwrap_or(""));
    println!("OS:  {}", info["os"].as_str().unwrap_or(""));
    println!("DB:  {} ({} MB)   --iters {}", info["db"].as_str().unwrap_or(""), info["db_mb"], n);
    let w = rows.iter().map(|r| r.name.chars().count()).max().unwrap_or(10).max(9);
    let mut group = "";
    println!();
    println!("{:<w$}  {:>5}  {:>9}  {:>9}  {:>9}  {:>9}", "benchmark", "n", "p50", "p95", "p99", "mean");
    println!("{}", "-".repeat(w + 52));
    for r in &rows {
        if r.group != group {
            group = r.group;
            println!("[{group}]");
        }
        println!("{:<w$}  {:>5}  {:>9}  {:>9}  {:>9}  {:>9}", r.name, r.samples.len(),
            fmt(r.pct(50.0)), fmt(r.pct(95.0)), fmt(r.pct(99.0)), fmt(r.mean()));
    }
    Ok(())
}
