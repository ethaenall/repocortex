//! Bi-temporal `as_of` recall / history, the recall relevance floor, MCP tool
//! annotations, `record_lesson` defaults, the MCP writer-lease lifecycle (file
//! size stays stable after writes) and CLI-facing query edge cases.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use repocortex::{db, indexer, mcp, memory, queries, render};
use serde_json::{json, Value as Json};

// ------------------------------------------------------------------ fixture

fn git(repo: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=Ada Lovelace", "-c", "user.email=ada@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git");
    assert!(st.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&st.stderr));
}

fn write(repo: &Path, rel: &str, body: &str) {
    let p = repo.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

/// commit.rs imports + calls wal.rs; wal.rs and checkpoint.rs co-change
/// without a static dependency; tools/*.py never co-change with src/.
fn fixture() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    git(r, &["init", "-q", "-b", "main"]);
    write(r, "Cargo.toml", "[package]\nname = \"mini-db\"\nversion = \"0.1.0\"\n");
    write(r, "src/lib.rs", "pub mod wal;\npub mod commit;\npub mod checkpoint;\npub use commit::commit;\n");
    write(r, "src/wal.rs", "/// Append a record to the write-ahead log.\npub fn append(rec: &str) -> usize { rec.len() }\n/// fsync the WAL segment.\npub fn sync() {}\n");
    write(r, "src/commit.rs", "use crate::wal;\n\npub fn commit(rec: &str) -> usize {\n    let n = wal::append(rec);\n    wal::sync();\n    n\n}\n");
    write(r, "src/checkpoint.rs", "pub struct Checkpoint;\nimpl Checkpoint {\n    pub fn publish(&self) -> bool { true }\n}\n");
    write(r, "tools/report.py", "from .helpers import pretty\n\ndef report(x):\n    return pretty(x)\n");
    write(r, "tools/helpers.py", "def pretty(x):\n    return str(x)\n");
    git(r, &["add", "."]);
    git(r, &["commit", "-q", "-m", "initial import"]);
    for i in 0..3 {
        write(r, "src/wal.rs", &format!("/// Append a record to the write-ahead log.\npub fn append(rec: &str) -> usize {{ rec.len() + {i} }}\n/// fsync the WAL segment.\npub fn sync() {{}}\n"));
        write(r, "src/checkpoint.rs", &format!("pub struct Checkpoint;\nimpl Checkpoint {{\n    pub fn publish(&self) -> bool {{ {i} >= 0 }}\n}}\n"));
        git(r, &["commit", "-q", "-am", &format!("wal format v{i} + checkpoint layout")]);
    }
    dir
}

fn indexed() -> (tempfile::TempDir, tempfile::TempDir, String) {
    let repo = fixture();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("store.rl").to_string_lossy().to_string();
    indexer::index_repo(repo.path(), &path, &indexer::IndexOptions::default()).unwrap();
    (repo, out, path)
}

fn lesson(file: &str, slot: &str, summary: &str, at: &str) -> memory::LessonInput {
    memory::LessonInput {
        agent_id: "agent-t".into(),
        file_path: file.into(),
        slot: slot.into(),
        error_type: "invariant".into(),
        severity: "high".into(),
        summary: summary.into(),
        session: None,
        task: None,
        at: Some(at.into()),
        lesson_id: None,
        episode_id: None,
        symbol: None,
    }
}

fn ids(v: &Json) -> Vec<String> {
    v["results"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap().to_string()).collect()
}

/// v1 recorded 2025-01-01, superseded by v2 on 2025-03-01.
fn two_versions(c: &mut relate::Connection) -> (String, String) {
    let v1 = memory::record_lesson(c, &lesson("src/wal.rs", "wal.sync", "fsync the WAL before acknowledging a commit", "2025-01-01T00:00:00Z")).unwrap();
    let v2 = memory::record_lesson(c, &lesson("src/wal.rs", "wal.sync", "only Full durability fsyncs the WAL before the commit acknowledgement", "2025-03-01T00:00:00Z")).unwrap();
    assert_eq!(v2.superseded.as_deref(), Some(v1.lesson_id.as_str()));
    (v1.lesson_id, v2.lesson_id)
}

// ------------------------------------------------------------------ as_of

#[test]
fn recall_as_of_time_travels_over_transaction_time() {
    let (_repo, _out, path) = indexed();
    let database = db::open(&path).unwrap();
    let mut c = database.connect().unwrap();
    let (v1, v2) = two_versions(&mut c);
    let q = "fsync the WAL before commit acknowledgement";

    let now = queries::recall_lessons(&mut c, q, None, 5).unwrap();
    assert_eq!(ids(&now), vec![v2.clone()], "{now}");
    assert!(now["as_of"].is_null());

    let feb = queries::recall_lessons_as_of(&mut c, q, None, 5, Some("2025-02-01"), None).unwrap();
    assert_eq!(ids(&feb), vec![v1.clone()], "only the then-active belief: {feb}");
    assert_eq!(feb["as_of"], "2025-02-01T00:00:00Z");
    assert!(feb["results"][0]["closedAt"].is_string(), "as_of hits carry today's closedAt: {feb}");

    // the closing instant itself: v1 closed AT 2025-03-01 (closedAt > as_of is false), v2 recorded AT it
    let edge = queries::recall_lessons_as_of(&mut c, q, None, 5, Some("2025-03-01T00:00:00Z"), None).unwrap();
    assert_eq!(ids(&edge), vec![v2.clone()], "{edge}");
    let after = queries::recall_lessons_as_of(&mut c, q, Some("./src/commit.rs"), 5, Some("2025-04-01T00:00:00+02:00"), None).unwrap();
    assert_eq!(ids(&after), vec![v2.clone()], "{after}");
    assert_eq!(after["target_file"], "src/commit.rs", "leading ./ normalized");
    assert_eq!(after["results"][0]["graph_hops"], 1);

    let before = queries::recall_lessons_as_of(&mut c, q, None, 5, Some("2024-12-31"), None).unwrap();
    assert!(ids(&before).is_empty(), "nothing recorded yet: {before}");

    for bad in ["yesterday", "2025-13-45", "2025/01/01"] {
        let e = queries::recall_lessons_as_of(&mut c, q, None, 5, Some(bad), None).unwrap_err();
        assert!(format!("{e:#}").contains("invalid as_of"), "{bad}: {e:#}");
    }
    // blank as_of means "now"
    let blank = queries::recall_lessons_as_of(&mut c, q, None, 5, Some("  "), None).unwrap();
    assert_eq!(ids(&blank), vec![v2]);
}

#[test]
fn lesson_history_as_of_shows_what_the_store_knew_then() {
    let (_repo, _out, path) = indexed();
    let database = db::open(&path).unwrap();
    let mut c = database.connect().unwrap();
    let (v1, v2) = two_versions(&mut c);

    let now = queries::lesson_history(&mut c, "./src/wal.rs").unwrap();
    assert_eq!(now["file"], "src/wal.rs");
    assert_eq!(now["slots"][0]["versions"], 2);
    assert_eq!(now["slots"][0]["current"]["id"], v2);
    assert!(now.get("as_of").is_none());

    let feb = queries::lesson_history_as_of(&mut c, "src/wal.rs", Some("2025-02-01")).unwrap();
    let slot = &feb["slots"][0];
    assert_eq!(slot["versions"], 1, "{feb}");
    assert_eq!(slot["current"]["id"], v1);
    assert_eq!(slot["chain"][0]["active"], true, "active as of February");
    assert_eq!(slot["chain"][0]["active_now"], false, "but superseded today");
    assert!(slot["chain"][0]["closedAt"].is_null(), "the closure was not known yet: {feb}");
    assert!(slot["chain"][0]["validTo"].is_null());
    assert!(slot["chain"][0]["superseded_by"].is_null());
    assert_eq!(feb["as_of"], "2025-02-01T00:00:00Z");

    let apr = queries::lesson_history_as_of(&mut c, "src/wal.rs", Some("2025-04-01")).unwrap();
    assert_eq!(apr["slots"][0]["versions"], 2);
    assert_eq!(apr["slots"][0]["current"]["id"], v2);
    assert_eq!(apr["slots"][0]["chain"][1]["superseded_by"], v2);
    assert!(apr["slots"][0]["chain"][1]["closedAt"].is_string());

    let empty = queries::lesson_history_as_of(&mut c, "src/wal.rs", Some("2024-01-01")).unwrap();
    assert_eq!(empty["slots"], json!([]));
    assert!(render::render("history", &empty).contains("No lessons recorded"));
    assert!(render::render("history", &feb).contains("as of 2025-02-01"));
}

// ------------------------------------------------------------------ floor

#[test]
fn recall_relevance_floor_and_degenerate_queries() {
    let (_repo, _out, path) = indexed();
    let database = db::open(&path).unwrap();
    let mut c = database.connect().unwrap();
    two_versions(&mut c);

    let on = queries::recall_lessons(&mut c, "fsync before the commit ack", None, 5).unwrap();
    assert_eq!(on["min_score"], queries::MIN_SCORE);
    assert_eq!(ids(&on).len(), 1);
    assert!(on["results"][0]["score"].as_f64().unwrap() >= queries::MIN_SCORE);

    let off = queries::recall_lessons(&mut c, "banana smoothie recipe", None, 5).unwrap();
    assert!(ids(&off).is_empty(), "off-topic query must not surface lessons: {off}");
    assert_eq!(off["min_score"], queries::MIN_SCORE);
    assert!(render::render("recall", &off).contains("No lesson is relevant enough"));

    // an explicit floor of 0 returns the best match regardless
    let any = queries::recall_lessons_as_of(&mut c, "banana smoothie recipe", None, 5, None, Some(0.0)).unwrap();
    assert_eq!(ids(&any).len(), 1);
    assert_eq!(any["min_score"], 0.0);

    for bad in ["", "  ", "ab", " x  "] {
        let e = queries::recall_lessons(&mut c, bad, None, 5).unwrap_err();
        assert!(format!("{e:#}").contains("too short"), "{bad:?}: {e:#}");
    }
    for bad in ["!!!", "a b c d", "--- ..."] {
        let e = queries::recall_lessons(&mut c, bad, None, 5).unwrap_err();
        assert!(format!("{e:#}").contains("no searchable words"), "{bad:?}: {e:#}");
    }
}

// ------------------------------------------------------------------ MCP

fn call(server: &mut mcp::McpServer, name: &str, args: Json) -> Json {
    let r = server
        .handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}}))
        .unwrap();
    r["result"].clone()
}

#[test]
fn mcp_tools_carry_annotations_and_as_of_args() {
    let tools = mcp::tool_definitions();
    let tools = tools.as_array().unwrap();
    for t in tools {
        let a = &t["annotations"];
        assert!(a.is_object(), "missing annotations: {t}");
        assert_eq!(a["openWorldHint"], false, "{t}");
        assert_eq!(a["title"], t["title"]);
        if t["name"] == "record_lesson" {
            assert_eq!(a["readOnlyHint"], false);
            assert_eq!(a["destructiveHint"], false);
            assert_eq!(a["idempotentHint"], false);
            let req: Vec<&str> = t["inputSchema"]["required"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
            assert!(!req.contains(&"error_type") && !req.contains(&"severity"), "{req:?}");
            assert_eq!(t["inputSchema"]["properties"]["severity"]["default"], "medium");
            assert_eq!(t["inputSchema"]["properties"]["error_type"]["default"], "invariant");
        } else {
            assert_eq!(a["readOnlyHint"], true, "{t}");
        }
    }
    for name in ["recall_lessons", "lesson_history"] {
        let t = tools.iter().find(|t| t["name"] == name).unwrap();
        assert_eq!(t["inputSchema"]["properties"]["as_of"]["type"], "string", "{t}");
    }

    // and they reach clients through tools/list
    let (_repo, _out, path) = indexed();
    let database = db::open(&path).unwrap();
    let mut server = mcp::McpServer::new(mcp::Store::Shared(Arc::clone(&database)));
    let list = server.handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
    for t in list["result"]["tools"].as_array().unwrap() {
        assert!(t["annotations"]["readOnlyHint"].is_boolean(), "{t}");
    }
}

#[test]
fn mcp_record_lesson_defaults_and_as_of_args() {
    let (_repo, _out, path) = indexed();
    let database = db::open(&path).unwrap();
    let mut server = mcp::McpServer::new(mcp::Store::Shared(Arc::clone(&database)));
    let rec = call(&mut server, "record_lesson", json!({"agent_id": "a", "file_path": "./src/wal.rs", "slot": "wal.sync", "summary": "never ack before fsync"}));
    assert_eq!(rec["isError"], false, "{rec}");
    let hist = call(&mut server, "lesson_history", json!({"file_path": "src/wal.rs"}));
    let v = &hist["structuredContent"]["slots"][0]["chain"][0];
    assert_eq!(v["severity"], "medium", "{hist}");
    assert_eq!(v["error_type"], "invariant", "{hist}");

    let bad = call(&mut server, "record_lesson", json!({"agent_id": "a", "file_path": "src/wal.rs", "slot": "s", "summary": "x", "severity": "urgent"}));
    assert_eq!(bad["isError"], true);
    let bad = call(&mut server, "record_lesson", json!({"agent_id": "a", "file_path": "src/wal.rs", "slot": "s", "summary": "x", "severity": 3}));
    assert_eq!(bad["isError"], true);

    let then = call(&mut server, "recall_lessons", json!({"query": "fsync before ack", "as_of": "2000-01-01"}));
    assert_eq!(then["isError"], false, "{then}");
    assert_eq!(then["structuredContent"]["results"], json!([]));
    let now = call(&mut server, "recall_lessons", json!({"query": "fsync before ack", "as_of": null}));
    assert_eq!(now["structuredContent"]["results"].as_array().unwrap().len(), 1, "{now}");
    let h = call(&mut server, "lesson_history", json!({"file_path": "src/wal.rs", "as_of": "2000-01-01"}));
    assert_eq!(h["structuredContent"]["slots"], json!([]));
    let short = call(&mut server, "recall_lessons", json!({"query": "ok"}));
    assert_eq!(short["isError"], true);
    let floor = call(&mut server, "recall_lessons", json!({"query": "fsync before ack", "min_score": 2}));
    assert_eq!(floor["isError"], true);
}

fn size(path: &str) -> u64 {
    std::fs::metadata(path).unwrap().len()
}

fn mcp_write(server: &mut mcp::McpServer, i: usize) {
    let r = call(server, "record_lesson", json!({"agent_id": "w", "file_path": "src/wal.rs", "slot": format!("slot-{}", i % 2), "summary": format!("lesson number {i} about fsync")}));
    assert_eq!(r["isError"], false, "{r}");
}

#[test]
fn mcp_writes_keep_the_rl_file_size_stable_and_durable() {
    let (_repo, _out, path) = indexed();
    let base = size(&path);
    let mut server = mcp::McpServer::new(mcp::Store::Path(path.clone())).with_writer_idle(Duration::from_millis(50));
    assert_eq!(call(&mut server, "risk_hotspots", json!({"limit": 1}))["isError"], false);

    mcp_write(&mut server, 0);
    assert!(server.holds_writer());
    // reads are served by the writer handle, with read-your-writes
    let recall = call(&mut server, "recall_lessons", json!({"query": "lesson number 0 about fsync"}));
    assert_eq!(recall["structuredContent"]["results"].as_array().unwrap().len(), 1, "{recall}");
    // the idle reaper hands the lease back (and compacts)
    let t = Instant::now();
    while server.holds_writer() && t.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(!server.holds_writer(), "writer lease not released after idle");
    let one = size(&path);
    // another process can open read-only again
    drop(db::open_read_only(&path).expect("store still locked after release"));

    for i in 1..=3 {
        mcp_write(&mut server, i);
    }
    server.release_writer();
    let three = size(&path);
    drop(server);
    let end = size(&path);
    eprintln!("sizes: base {base} after 1 write {one} after 4 writes {three} after drop {end}");
    assert!(one < base * 2, "one write doubled the store: {base} -> {one}");
    assert!(three < one * 2 && three * 2 > one, "size not stable: {one} -> {three}");
    assert!(end < base * 2);

    let reopened = db::open_read_only(&path).unwrap();
    let mut c = reopened.connect().unwrap();
    let n = db::rows(&mut c, "MATCH (l:Lesson) RETURN count(l) AS n", Default::default()).unwrap();
    assert_eq!(n[0]["n"], 4, "every write is durable after compaction");
    let active = db::rows(&mut c, "MATCH (l:Lesson) WHERE l.closedAt IS NULL RETURN count(l) AS n", Default::default()).unwrap();
    assert_eq!(active[0]["n"], 2, "two slots, one active belief each");
}

#[test]
fn mcp_drop_releases_writer_and_compacts() {
    let (_repo, _out, path) = indexed();
    let base = size(&path);
    // default idle (seconds): the lease is still held when the server goes away
    let mut server = mcp::McpServer::new(mcp::Store::Path(path.clone())).with_writer_idle(Duration::from_secs(600));
    for i in 0..3 {
        mcp_write(&mut server, i);
    }
    assert!(server.holds_writer());
    assert!(db::open_read_only(&path).is_err(), "a held writer lease excludes other openers");
    drop(server);
    assert!(size(&path) < base * 2);
    let reopened = db::open_read_only(&path).unwrap();
    let mut c = reopened.connect().unwrap();
    assert_eq!(db::rows(&mut c, "MATCH (l:Lesson) RETURN count(l) AS n", Default::default()).unwrap()[0]["n"], 3);
}

// ------------------------------------------------------------------ CLI edges

#[test]
fn query_edge_cases_for_the_cli() {
    let (_repo, _out, path) = indexed();
    let database = db::open_read_only(&path).unwrap();
    let mut c = database.connect().unwrap();

    let e = format!("{:#}", queries::blast_radius(&mut c, "src/nope.rs", 2).unwrap_err());
    assert!(e.contains("unknown file 'src/nope.rs'") && !e.contains("Did you mean"), "{e}");
    let e = format!("{:#}", queries::blast_radius(&mut c, "lib/wal.rs", 2).unwrap_err());
    assert!(e.contains("Did you mean: src/wal.rs"), "{e}");
    let e = format!("{:#}", queries::blast_radius(&mut c, "al.rs", 2).unwrap_err());
    assert!(!e.contains("Did you mean"), "suffix match is on whole file names: {e}");

    let br = queries::blast_radius(&mut c, "./src/wal.rs", 2).unwrap();
    assert_eq!(br["target"], "src/wal.rs");
    assert!(br["impacted_files"].as_u64().unwrap() >= 2);
    assert_eq!(queries::normalize_path(" ././src/wal.rs "), "src/wal.rs");
    assert_eq!(queries::timeline(&mut c, "./src/wal.rs", 5).unwrap()["file"], "src/wal.rs");

    let hot = queries::risk_hotspots(&mut c, 0).unwrap();
    assert_eq!(hot["hotspots"], json!([]));
    assert!(render::render("hotspots", &hot).contains("no rows"));
    assert_eq!(queries::risk_hotspots(&mut c, 1).unwrap()["hotspots"].as_array().unwrap().len(), 1);

    let why = queries::why_coupled(&mut c, "src/wal.rs", "./src/checkpoint.rs").unwrap();
    assert!(why["edge"].is_object() && why.get("note").is_none(), "{why}");
    let un = queries::why_coupled(&mut c, "src/wal.rs", "tools/helpers.py").unwrap();
    assert!(un["edge"].is_null());
    assert!(un["note"].as_str().unwrap().contains("No CO_CHANGED_WITH edge"), "{un}");
    assert!(render::render("why", &un).contains("No CO_CHANGED_WITH edge between these files"));
    assert!(queries::why_coupled(&mut c, "src/wal.rs", "nope.rs").is_err());

    // the generic (cypher) table keeps ~100 chars per cell and wraps the rest
    let long = "x".repeat(95);
    let out = render::render("cypher", &json!({"rows": [{"a": long.clone(), "b": 1}]}));
    assert!(out.contains(&long) && !out.contains('…'), "{out}");
    let words = "alpha beta gamma delta ".repeat(10);
    let out = render::render("cypher", &json!({"rows": [{"a": words.clone(), "b": 2}]}));
    assert!(!out.contains('…'), "{out}");
    let text: Vec<&str> = out.split_whitespace().collect();
    assert_eq!(text.iter().filter(|w| **w == "gamma").count(), 10, "every word survives the wrap: {out}");
    assert!(out.lines().all(|l| l.chars().count() <= 2 + 100 + 2 + 1), "{out}");
}

// ------------------------------------------------------------------ latency

/// Latency/size probe on a disposable copy of the real store:
/// `cargo test --release --test queries_extra -- --ignored --nocapture`.
#[test]
#[ignore]
fn mcp_latency_probe_on_real_store() {
    let src = "data/relate-repo.rl";
    if !Path::new(src).exists() {
        return;
    }
    let scratch = tempfile::tempdir().unwrap();
    let path = scratch.path().join("probe.rl").to_string_lossy().into_owned();
    std::fs::copy(src, &path).unwrap();
    let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
    let mut server = mcp::McpServer::new(mcp::Store::Path(path.clone())).with_writer_idle(Duration::from_millis(500));
    let file = {
        let d = db::open_read_only(&path).unwrap();
        let mut c = d.connect().unwrap();
        db::rows(&mut c, "MATCH (f:File) RETURN f.path AS p ORDER BY f.churn_count DESC LIMIT 1", Default::default()).unwrap()[0]["p"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let base = size(&path);
    let read = |s: &mut mcp::McpServer| {
        let t = Instant::now();
        assert_eq!(call(s, "recall_lessons", json!({"query": "is it safe to delete WAL files?"}))["isError"], false);
        ms(t)
    };
    eprintln!("first read (opens ro): {:.1} ms", read(&mut server));
    eprintln!("warm read: {:.1} ms", read(&mut server));
    for i in 0..3 {
        let t = Instant::now();
        let r = call(&mut server, "record_lesson", json!({"agent_id": "probe", "file_path": file, "slot": format!("probe-{i}"), "summary": "probe lesson"}));
        assert_eq!(r["isError"], false, "{r}");
        eprintln!("write {i}: {:.1} ms (size {} KB)", ms(t), size(&path) / 1024);
        eprintln!("read after write {i}: {:.1} ms", read(&mut server));
    }
    let t = Instant::now();
    server.release_writer();
    eprintln!("release (compact + reopen ro): {:.1} ms, size {} KB (base {} KB)", ms(t), size(&path) / 1024, base / 1024);
    eprintln!("read after release: {:.1} ms", read(&mut server));
    drop(server);
    eprintln!("final size {} KB", size(&path) / 1024);
}

#[test]
fn review_cache_obeys_the_store_lease_and_refreshes_lessons() {
    let (_repo, _out, path) = indexed();
    let mut server = mcp::McpServer::new(mcp::Store::Path(path)).with_writer_idle(Duration::from_secs(600));
    let review = |s: &mut mcp::McpServer| {
        let r = call(
            s,
            "review_changes",
            json!({"files":["src/wal.rs"],"failed_tests":["src/commit.rs"]}),
        );
        assert_eq!(r["isError"], false, "{r}");
        r["structuredContent"].clone()
    };
    let first = review(&mut server);
    let warm = review(&mut server);
    assert_eq!(first["reused_index"], false);
    assert_eq!(warm["reused_index"], true);
    assert_eq!(first["local"], warm["local"]);
    assert_eq!(warm["diagnosis"]["matched_files"], 1);
    assert_eq!(warm["verdict"], "REVIEW");
    mcp_write(&mut server, 0);
    let updated = review(&mut server);
    assert_eq!(updated["reused_index"], false);
    assert_eq!(updated["warnings"][0]["summary"], "lesson number 0 about fsync");
    mcp_write(&mut server, 2);
    server.release_writer();
    let reopened = review(&mut server);
    assert_eq!(reopened["reused_index"], false);
    assert_eq!(reopened["warnings"][0]["summary"], "lesson number 2 about fsync");
    assert_eq!(review(&mut server)["reused_index"], true);
    let bad = call(
        &mut server,
        "review_changes",
        json!({"files":["src/wal.rs"],"failed_tests":[1]}),
    );
    assert_eq!(bad["isError"], true);
}
