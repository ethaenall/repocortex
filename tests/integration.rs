//! End-to-end tests on throwaway `.rl` files: indexing a real git fixture,
//! bi-temporal supersession, the five core queries, the MCP JSON-RPC surface
//! (in-process and over a piped stdio transport), multi-agent concurrency,
//! export and single-file persistence.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use relate::Database;
use repocortex::{db, export, indexer, mcp, memory, queries, swarm};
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

/// A tiny Rust+Python+TS repo with real git history:
/// commit.rs imports and calls wal.rs; wal.rs and checkpoint.rs co-change
/// three times WITHOUT any static dependency (a hidden trap).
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
    write(r, "web/app.ts", "import { boot } from './boot';\nexport function start() {\n  boot();\n}\n");
    write(r, "web/boot.ts", "export function boot() {\n  return 1;\n}\n");
    git(r, &["add", "."]);
    git(r, &["commit", "-q", "-m", "initial import"]);
    for i in 0..3 {
        write(r, "src/wal.rs", &format!("/// Append a record to the write-ahead log.\npub fn append(rec: &str) -> usize {{ rec.len() + {i} }}\n/// fsync the WAL segment.\npub fn sync() {{}}\n"));
        write(r, "src/checkpoint.rs", &format!("pub struct Checkpoint;\nimpl Checkpoint {{\n    pub fn publish(&self) -> bool {{ {i} >= 0 }}\n}}\n"));
        git(r, &["commit", "-q", "-am", &format!("wal format v{i} + checkpoint layout")]);
    }
    write(r, "src/commit.rs", "use crate::wal;\n\npub fn commit(rec: &str) -> usize {\n    let n = wal::append(rec);\n    wal::sync();\n    n + 0\n}\n");
    git(r, &["commit", "-q", "-am", "commit tweak"]);
    dir
}

fn indexed() -> (tempfile::TempDir, tempfile::TempDir, String) {
    let repo = fixture();
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("store.rl").to_string_lossy().to_string();
    let s = indexer::index_repo(repo.path(), &path, &indexer::IndexOptions::default()).unwrap();
    assert_eq!(s.files, 8, "{s:?}");
    (repo, out, path)
}

fn rows(conn: &mut relate::Connection, q: &str) -> Vec<Json> {
    db::rows(conn, q, Default::default()).unwrap()
}

fn lesson(agent: &str, file: &str, slot: &str, summary: &str) -> memory::LessonInput {
    memory::LessonInput {
        agent_id: agent.into(),
        file_path: file.into(),
        slot: slot.into(),
        error_type: "invariant".into(),
        severity: "high".into(),
        summary: summary.into(),
        session: None,
        task: None,
        at: None,
        lesson_id: None,
        episode_id: None,
        symbol: None,
    }
}

// ------------------------------------------------------------------ tests

#[test]
fn indexes_topology_and_history_into_single_file() {
    let (_repo, _out, path) = indexed();
    assert!(path.ends_with(".rl") && Path::new(&path).is_file(), "single-file bundle expected");
    let database = db::open_read_only(&path).unwrap();
    let mut c = database.connect().unwrap();

    let imports = rows(&mut c, "MATCH (a:File)-[:IMPORTS]->(b:File) RETURN a.path AS a, b.path AS b ORDER BY a, b");
    let pairs: Vec<(String, String)> = imports.iter().map(|r| (r["a"].as_str().unwrap().into(), r["b"].as_str().unwrap().into())).collect();
    for (a, b) in [
        ("src/commit.rs", "src/wal.rs"),       // use crate::wal
        ("src/lib.rs", "src/wal.rs"),          // mod wal;
        ("src/lib.rs", "src/checkpoint.rs"),   // mod checkpoint;
        ("tools/report.py", "tools/helpers.py"), // from .helpers import
        ("web/app.ts", "web/boot.ts"),         // import './boot'
    ] {
        assert!(pairs.contains(&(a.into(), b.into())), "missing IMPORTS {a} -> {b}: {pairs:?}");
    }

    let calls = rows(&mut c, "MATCH (a:Symbol)-[:CALLS]->(b:Symbol) RETURN a.name AS a, b.name AS b ORDER BY a, b");
    let calls: Vec<(String, String)> = calls.iter().map(|r| (r["a"].as_str().unwrap().into(), r["b"].as_str().unwrap().into())).collect();
    for (a, b) in [("commit", "append"), ("commit", "sync"), ("report", "pretty"), ("start", "boot")] {
        assert!(calls.contains(&(a.into(), b.into())), "missing CALLS {a} -> {b}: {calls:?}");
    }

    let sym = rows(&mut c, "MATCH (s:Symbol {name: 'publish'}) RETURN s.id AS id, s.kind AS kind, valueType(s.embedding) AS t");
    assert_eq!(sym[0]["kind"], "method");
    assert_eq!(sym[0]["id"], "src/checkpoint.rs::publish::3");
    assert_eq!(sym[0]["t"], "VECTOR<FLOAT32 NOT NULL>(256) NOT NULL");

    let co = rows(&mut c, "MATCH (a:File)-[r:CO_CHANGED_WITH]-(b:File) WHERE a.path < b.path RETURN a.path AS a, b.path AS b, r.count AS n, r.confidence AS c");
    assert_eq!(co.len(), 1, "{co:?}");
    assert_eq!((co[0]["a"].as_str().unwrap(), co[0]["b"].as_str().unwrap()), ("src/checkpoint.rs", "src/wal.rs"));
    assert_eq!(co[0]["n"], 4);
    assert_eq!(co[0]["c"], 1.0);

    let churn = rows(&mut c, "MATCH (f:File {path: 'src/wal.rs'}) RETURN f.churn_count AS churn, f.fan_in AS fan_in, f.call_in AS call_in, f.crate AS krate");
    assert_eq!(churn[0]["churn"], 4);
    assert_eq!(churn[0]["krate"], "mini_db");
    assert!(churn[0]["fan_in"].as_i64().unwrap() >= 2);
    assert!(churn[0]["call_in"].as_i64().unwrap() >= 2);
    let commits = rows(&mut c, "MATCH (a:Author)-[:AUTHORED]->(c:Commit)-[:MODIFIED]->(:File) RETURN count(DISTINCT c) AS n, collect(DISTINCT a.name) AS who");
    assert_eq!(commits[0]["n"], 5);
    assert_eq!(commits[0]["who"], json!(["Ada Lovelace"]));
}

#[test]
fn bi_temporal_supersession_is_atomic_and_filtered_from_vector_recall() {
    let (_repo, _out, path) = indexed();
    let database = db::open(&path).unwrap();
    let mut c = database.connect().unwrap();

    let first = memory::record_lesson(&mut c, &lesson("agent-a", "src/wal.rs", "wal.sync", "fsync the WAL before acknowledging commit")).unwrap();
    assert_eq!(first.superseded, None);
    let other = memory::record_lesson(&mut c, &lesson("agent-a", "src/wal.rs", "wal.format", "record format is length prefixed")).unwrap();
    assert_eq!(other.superseded, None, "different slot must not supersede");
    let second = memory::record_lesson(&mut c, &lesson("agent-b", "src/wal.rs", "wal.sync", "durability: only Full mode fsyncs before the commit ack")).unwrap();
    assert_eq!(second.superseded.as_deref(), Some(first.lesson_id.as_str()));

    let old = rows(&mut c, &format!("MATCH (o:Lesson {{id: '{}'}}) RETURN o.closedAt IS NOT NULL AS closed, o.validTo IS NOT NULL AS ended, toString(o.closedAt) = toString(o.validTo) AS same", first.lesson_id));
    assert_eq!(old[0], json!({"closed": true, "ended": true, "same": true}));
    let link = rows(&mut c, "MATCH (n:Lesson)-[:SUPERSEDES]->(o:Lesson) RETURN n.id AS n, o.id AS o");
    assert_eq!(link, vec![json!({"n": second.lesson_id, "o": first.lesson_id})]);
    let active = rows(&mut c, "MATCH (l:Lesson {slot: 'wal.sync'}) WHERE l.closedAt IS NULL RETURN count(l) AS n");
    assert_eq!(active[0]["n"], 1);
    let ep = rows(&mut c, &format!("MATCH (l:Lesson {{id: '{}'}})-[:FROM]->(e:Episode)-[:TOUCHED]->(f:File) RETURN e.agent_id AS a, f.path AS f", second.lesson_id));
    assert_eq!(ep[0], json!({"a": "agent-b", "f": "src/wal.rs"}));

    // native filtered vector search never returns the superseded belief
    let rec = queries::recall_lessons(&mut c, "fsync before commit acknowledgement", Some("src/commit.rs"), 10).unwrap();
    let ids: Vec<&str> = rec["results"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&second.lesson_id.as_str()), "{rec}");
    assert!(!ids.contains(&first.lesson_id.as_str()), "superseded lesson leaked into recall: {rec}");
    assert_eq!(rec["results"][0]["id"], second.lesson_id, "{rec}");
    assert_eq!(rec["results"][0]["graph_hops"], 1, "wal.rs is one IMPORTS hop from commit.rs");

    // the audit trail keeps both versions
    let hist = queries::lesson_history(&mut c, "src/wal.rs").unwrap();
    let sync = hist["slots"].as_array().unwrap().iter().find(|s| s["slot"] == "wal.sync").unwrap();
    assert_eq!(sync["versions"], 2);
    assert_eq!(sync["current"]["id"], second.lesson_id);
    assert_eq!(sync["chain"][1]["superseded_by"], second.lesson_id);

    // a failed write rolls back completely
    let bad = memory::record_lesson(&mut c, &lesson("agent-c", "src/does_not_exist.rs", "x", "nope"));
    assert!(bad.is_err());
    assert!(!c.in_transaction());
    let n = rows(&mut c, "MATCH (e:Episode) RETURN count(e) AS n");
    assert_eq!(n[0]["n"], 3);
}

#[test]
fn core_queries_answer_on_the_fixture() {
    let (_repo, _out, path) = indexed();
    let database = db::open(&path).unwrap();
    let mut c = database.connect().unwrap();
    memory::record_lesson(&mut c, &lesson("agent-a", "src/checkpoint.rs", "ckpt.layout", "checkpoint layout must match the WAL format version")).unwrap();

    let br = queries::blast_radius(&mut c, "src/wal.rs", 2).unwrap();
    let impact = br["impact"].as_array().unwrap();
    let commit = impact.iter().find(|r| r["file"] == "src/commit.rs").expect("commit.rs impacted");
    let via = commit["via"].to_string();
    assert!(via.contains("imports") && via.contains("calls"), "{via}");
    let ckpt = impact.iter().find(|r| r["file"] == "src/checkpoint.rs").expect("checkpoint.rs impacted");
    assert_eq!(ckpt["hidden_coupling"], true, "co-change with no static edge is a hidden trap");
    assert_eq!(br["hidden_co_change_traps"], 1);
    assert_eq!(br["warnings"][0]["slot"], "ckpt.layout");
    assert!(queries::blast_radius(&mut c, "src/nope.rs", 2).is_err());

    // the active agent warning lifts checkpoint.rs above the structurally hotter wal.rs
    let hot = queries::risk_hotspots(&mut c, 3).unwrap();
    assert_eq!(hot["hotspots"][0]["file"], "src/checkpoint.rs", "{hot}");
    assert_eq!(hot["hotspots"][0]["active_lessons"], 1);
    assert_eq!(hot["hotspots"][1]["file"], "src/wal.rs", "{hot}");

    let why = queries::why_coupled(&mut c, "src/wal.rs", "src/checkpoint.rs").unwrap();
    assert_eq!(why["shared_commits"].as_array().unwrap().len(), 4);

    let sym = queries::search_symbols(&mut c, "fsync the write ahead log segment", None, 3).unwrap();
    assert_eq!(sym["results"][0]["name"], "sync", "{sym}");
    let tl = queries::timeline(&mut c, "src/checkpoint.rs", 10).unwrap();
    assert!(tl["events"].as_array().unwrap().iter().any(|e| e["kind"] == "episode"));
}

#[test]
fn mcp_jsonrpc_handler_and_stdio_transport() {
    let (_repo, _out, path) = indexed();
    let database = db::open(&path).unwrap();
    let mut server = mcp::McpServer::new(mcp::Store::Shared(Arc::clone(&database)));

    let init = server.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "0"}}})).unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(init["result"]["serverInfo"]["name"], "repocortex");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(server.handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());

    let list = server.handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
    let tools = list["result"]["tools"].as_array().unwrap();
    let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
    for required in ["blast_radius", "recall_lessons", "record_lesson", "risk_hotspots", "lesson_history"] {
        assert!(names.contains(&required), "{names:?}");
    }
    for t in tools {
        assert_eq!(t["inputSchema"]["type"], "object", "{t}");
        assert!(t["description"].as_str().unwrap().len() > 40);
        for r in t["inputSchema"].get("required").and_then(Json::as_array).into_iter().flatten() {
            assert!(t["inputSchema"]["properties"].get(r.as_str().unwrap()).is_some(), "required arg not declared: {t}");
        }
    }

    let call = |server: &mut mcp::McpServer, id: i64, name: &str, args: Json| {
        let r = server.handle(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap();
        assert_eq!(r["id"], id);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let text: Json = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(text, r["result"]["structuredContent"]);
        r["result"]["structuredContent"].clone()
    };
    let br = call(&mut server, 3, "blast_radius", json!({"target_file": "src/wal.rs", "depth": 2}));
    assert!(br["impacted_files"].as_u64().unwrap() >= 2);
    let rec = call(&mut server, 4, "record_lesson", json!({"agent_id": "mcp", "file_path": "src/wal.rs", "slot": "wal.sync", "error_type": "invariant", "severity": "critical", "summary": "never ack before fsync"}));
    assert!(rec["lesson_id"].as_str().unwrap().starts_with("lesson-mcp-"));
    let rec2 = call(&mut server, 5, "record_lesson", json!({"agent_id": "mcp", "file_path": "src/wal.rs", "slot": "wal.sync", "error_type": "invariant", "severity": "high", "summary": "ack after fsync only in Full durability mode"}));
    assert_eq!(rec2["superseded"], rec["lesson_id"]);
    let recall = call(&mut server, 6, "recall_lessons", json!({"query": "fsync ack", "limit": 3}));
    assert_eq!(recall["results"].as_array().unwrap().len(), 1);
    let hot = call(&mut server, 7, "risk_hotspots", json!({"limit": 2}));
    assert_eq!(hot["hotspots"].as_array().unwrap().len(), 2);
    let hist = call(&mut server, 8, "lesson_history", json!({"file_path": "src/wal.rs"}));
    assert_eq!(hist["slots"][0]["versions"], 2);

    // tool-level failures are results with isError, protocol failures are JSON-RPC errors
    let bad = server.handle(&json!({"jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": {"name": "blast_radius", "arguments": {"target_file": "nope.rs"}}})).unwrap();
    assert_eq!(bad["result"]["isError"], true);
    let unknown = server.handle(&json!({"jsonrpc": "2.0", "id": 10, "method": "tools/call", "params": {"name": "rm_rf", "arguments": {}}})).unwrap();
    assert_eq!(unknown["error"]["code"], -32602);
    let nomethod = server.handle(&json!({"jsonrpc": "2.0", "id": 11, "method": "bogus"})).unwrap();
    assert_eq!(nomethod["error"]["code"], -32601);

    // newline-delimited stdio transport: one response per request, none for notifications
    let input = [
        json!({"jsonrpc": "2.0", "id": "a", "method": "initialize", "params": {}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": "b", "method": "tools/call", "params": {"name": "risk_hotspots", "arguments": {"limit": 1}}}),
    ]
    .iter()
    .map(|m| m.to_string())
    .collect::<Vec<_>>()
    .join("\n")
        + "\nnot json\n";
    let mut out = Vec::new();
    server.serve(std::io::Cursor::new(input), &mut out).unwrap();
    let lines: Vec<Json> = String::from_utf8(out).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(lines[0]["id"], "a");
    assert_eq!(lines[1]["id"], "b");
    assert_eq!(lines[1]["result"]["structuredContent"]["hotspots"][0]["file"], "src/wal.rs");
    assert_eq!(lines[2]["error"]["code"], -32700);
}

#[test]
fn mcp_path_mode_shares_the_rl_file_and_takes_the_writer_lease_for_writes() {
    let (_repo, _out, path) = indexed();
    let mut server = mcp::McpServer::new(mcp::Store::Path(path.clone()));
    let call = |server: &mut mcp::McpServer, name: &str, args: Json| {
        server.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap()["result"].clone()
    };
    assert_eq!(call(&mut server, "risk_hotspots", json!({"limit": 1}))["isError"], false);
    // a second read-only opener (like `relate serve --read-only`) coexists
    let other = db::open_read_only(&path).unwrap();
    assert_eq!(call(&mut server, "risk_hotspots", json!({"limit": 1}))["isError"], false);
    // ...but blocks the writer lease, which surfaces as a tool error, not a crash
    let blocked = call(&mut server, "record_lesson", json!({"agent_id": "x", "file_path": "src/wal.rs", "slot": "s", "error_type": "e", "severity": "low", "summary": "blocked"}));
    assert_eq!(blocked["isError"], true, "{blocked}");
    drop(other);
    let ok = call(&mut server, "record_lesson", json!({"agent_id": "x", "file_path": "src/wal.rs", "slot": "s", "error_type": "e", "severity": "low", "summary": "persisted"}));
    assert_eq!(ok["isError"], false, "{ok}");
    let recall = call(&mut server, "recall_lessons", json!({"query": "persisted"}));
    assert_eq!(recall["structuredContent"]["results"][0]["summary"], "persisted");
    drop(server);
    // durable in the single file
    let reopened = db::open_read_only(&path).unwrap();
    let mut c = reopened.connect().unwrap();
    assert_eq!(rows(&mut c, "MATCH (l:Lesson) RETURN count(l) AS n")[0]["n"], 1);
}

#[test]
fn swarm_of_concurrent_agents_loses_no_writes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("swarm.rl").to_string_lossy().to_string();
    let database: Arc<Database> = db::open(&path).unwrap();
    let r = swarm::run(Arc::clone(&database), 4, 8).unwrap();
    assert_eq!(r.commits_succeeded, 32);
    assert_eq!(r.failed, 0);
    assert_eq!(r.lost_or_corrupt_writes, 0);
    assert_eq!(r.episodes_verified, 32);
    assert_eq!(r.lessons_verified, 32);
    assert_eq!(r.active_per_slot_max, 1, "bi-temporal invariant: one active belief per (file, slot)");
    assert_eq!(r.commits_attempted, r.commits_succeeded + r.conflicts_retried);
    // 4 hot files x 3 slots: every other write superseded something
    assert_eq!(r.supersedes_edges, 32 - 12);
    assert!(r.read_p50_us > 0.0 && r.read_p50_us < 5_000.0);
    drop(database);
    let reopened = db::open(&path).unwrap();
    let mut c = reopened.connect().unwrap();
    assert_eq!(rows(&mut c, "MATCH (e:Episode) RETURN count(e) AS n")[0]["n"], 32);
}

#[test]
fn export_and_compaction_roundtrip() {
    let (_repo, _out, path) = indexed();
    {
        let database = db::open(&path).unwrap();
        let mut c = database.connect().unwrap();
        memory::record_lesson(&mut c, &lesson("a", "src/wal.rs", "s", "first")).unwrap();
        memory::record_lesson(&mut c, &lesson("a", "src/wal.rs", "s", "second")).unwrap();
    }
    let before = indexer::file_size(&path);
    db::compact(&path).unwrap();
    assert!(indexer::file_size(&path) <= before);
    let database = db::open_read_only(&path).unwrap();
    let mut c = database.connect().unwrap();
    let seed = export::export(&mut c, &export::ExportOptions::default()).unwrap();
    assert_eq!(seed["files"].as_array().unwrap().len(), 8);
    assert_eq!(seed["lessons"].as_array().unwrap().len(), 2);
    assert_eq!(seed["supersedes"].as_array().unwrap().len(), 1);
    assert_eq!(seed["lessons"][0]["embedding"].as_array().unwrap().len(), 256);
    assert!(seed["imports"].as_array().unwrap().iter().any(|e| e["a"] == "src/commit.rs" && e["b"] == "src/wal.rs"));
    assert!(seed["meta"]["full_store"]["nodes"].as_i64().unwrap() > 20);
}

#[test]
fn review_backtest_and_claude_code_hook() {
    let (repo, _out, path) = indexed();
    {
        let database = db::open(&path).unwrap();
        let mut c = database.connect().unwrap();
        memory::record_lesson(&mut c, &lesson("agent-a", "src/checkpoint.rs", "ckpt.layout", "checkpoint layout must match the WAL format version")).unwrap();

        // touching wal.rs alone forgets checkpoint.rs, which nothing in the code links to it
        let r = repocortex::review::review(&mut c, &["src/wal.rs".into(), "nope.txt".into()]).unwrap();
        assert_eq!(r["verdict"], "REVIEW", "{r}");
        assert_eq!(r["unknown_files"], json!(["nope.txt"]));
        let miss = &r["likely_missing"][0];
        assert_eq!(miss["file"], "src/checkpoint.rs");
        assert_eq!(miss["hidden"], true);
        assert_eq!(r["warnings"][0]["slot"], "ckpt.layout");
        assert_eq!(r["direct_dependents"], 2, "commit.rs and lib.rs import wal.rs: {r}");
        // changing both together leaves nothing hidden behind
        let ok = repocortex::review::review(&mut c, &["src/wal.rs".into(), "src/checkpoint.rs".into()]).unwrap();
        assert_eq!(ok["hidden_missing"], 0, "{ok}");

        let bt = repocortex::review::backtest(&mut c, 10, 5, 0).unwrap();
        assert!(bt["trials"].as_u64().unwrap() >= 4, "{bt}");
        assert!(bt["recall_at_k"]["repocortex"].as_f64().unwrap() > 0.0, "{bt}");
        database.checkpoint().unwrap();
    }

    let bin = env!("CARGO_BIN_EXE_repocortex");
    let run = |input: &str| {
        use std::io::Write;
        let mut child = Command::new(bin)
            .args(["hook", "--db", &path])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    let abs = repo.path().join("src/wal.rs");
    let out = run(&json!({"hook_event_name": "PreToolUse", "tool_name": "Edit", "tool_input": {"file_path": abs}}).to_string());
    let v: Json = serde_json::from_str(&out).unwrap();
    let ctx = v["hookSpecificOutput"]["additionalContext"].as_str().unwrap();
    assert_eq!(v["hookSpecificOutput"]["hookEventName"], "PreToolUse");
    assert!(ctx.contains("src/checkpoint.rs") && ctx.contains("checkpoint layout must match"), "{ctx}");
    // unknown file, or garbage input: silent success, never a broken agent
    assert_eq!(run(&json!({"tool_name": "Edit", "tool_input": {"file_path": "/elsewhere/README.md"}}).to_string()), "");
    assert_eq!(run("not json"), "");
}

#[test]
fn init_config_merges_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path();
    std::fs::create_dir_all(r.join(".claude")).unwrap();
    std::fs::write(r.join(".claude/settings.json"), r#"{"model":"x","hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"echo hi"}]}]}}"#).unwrap();
    std::fs::write(r.join(".mcp.json"), r#"{"mcpServers":{"other":{"command":"o"}}}"#).unwrap();
    for _ in 0..2 {
        repocortex::setup::install(r, ".repocortex/cortex.rl", "/bin/repocortex", true, true).unwrap();
    }
    let s: Json = serde_json::from_str(&std::fs::read_to_string(r.join(".claude/settings.json")).unwrap()).unwrap();
    assert_eq!(s["model"], "x");
    let pre = s["hooks"]["PreToolUse"].as_array().unwrap();
    assert_eq!(pre.len(), 2, "user hook kept, ours added once: {s}");
    assert_eq!(pre[0]["hooks"][0]["command"], "echo hi");
    assert!(pre[1]["hooks"][0]["command"].as_str().unwrap().contains("repocortex\" hook --db"));
    let m: Json = serde_json::from_str(&std::fs::read_to_string(r.join(".mcp.json")).unwrap()).unwrap();
    assert_eq!(m["mcpServers"]["other"]["command"], "o");
    assert_eq!(m["mcpServers"]["repocortex"]["args"], json!(["mcp", "--db", "./.repocortex/cortex.rl"]));
    // malformed config is reported, never overwritten
    std::fs::write(r.join(".mcp.json"), "{oops").unwrap();
    assert!(repocortex::setup::install(r, "x.rl", "/bin/repocortex", true, false).is_err());
    assert_eq!(std::fs::read_to_string(r.join(".mcp.json")).unwrap(), "{oops");
}

#[test]
fn snapshot_preserves_existing_memory_and_reports_tracked_changes() {
    let repo = fixture();
    let root = repo.path();
    write(root, ".repocortex/cortex.rl", "existing agent memory");
    write(root, "src/wal.rs", "pub fn sync() {}");
    write(root, "Cargo.toml", "# changed");
    let output = root.join("review.json");
    let run = || Command::new(env!("CARGO_BIN_EXE_repocortex"))
        .current_dir(root).args(["snapshot", "--out", "review.json"]).output().unwrap();
    let r = run();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let bytes = std::fs::read(&output).unwrap();
    let export: Json = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(export["meta"]["changed"], json!(["src/wal.rs"]));
    assert_eq!(export["meta"]["skipped"], json!(["Cargo.toml"]));
    assert!(!run().status.success());
    assert_eq!(std::fs::read(&output).unwrap(), bytes);
    assert_eq!(std::fs::read_to_string(root.join(".repocortex/cortex.rl")).unwrap(), "existing agent memory");
}

#[test]
fn refresh_preserves_memory_and_reattaches_evidence_after_absence() {
    let (repo, _out, path) = indexed();
    let name = "src/wal.rs";
    let note = "Append records only after checking the wal layout version";
    let stored = {
        let database = db::open(&path).unwrap();
        let mut c = database.connect().unwrap();
        let mut input = lesson("first", name, "wal.layout", "obsolete advice");
        input.at = Some("2026-01-01T00:00:00Z".into());
        memory::record_lesson(&mut c, &input).unwrap();
        input.summary = note.into();
        input.agent_id = "second".into();
        input.at = Some("2026-01-02T00:00:00Z".into());
        input.symbol = Some("append".into());
        memory::record_lesson(&mut c, &input).unwrap();
        c.query("MATCH (l:Lesson {agent_id:'second'}),(f:File {path:'src/checkpoint.rs'}),(c:Commit)
                 WITH l,f,c LIMIT 1 CREATE (l)-[:DERIVED_FROM {firstLine:3,secondLine:9}]->(f) CREATE (l)-[:OBSERVED_AT]->(c)").unwrap();
        rows(&mut c, "MATCH (l:Lesson)-[:FROM]->(e:Episode) RETURN l.id AS id,e.id AS ep,l.embedding AS v,l.validTo AS until,l.closedAt AS closed,l.recordedAt AS at ORDER BY id")
    };
    let run = |cmd:&str| {
        let o = Command::new(env!("CARGO_BIN_EXE_repocortex"))
            .current_dir(repo.path()).args([cmd,".","--db",&path])
            .args(if cmd=="init" {vec!["--no-config"]} else {vec![]})
            .output().unwrap();
        assert!(o.status.success(),"{}",String::from_utf8_lossy(&o.stderr));
    };
    let source = std::fs::read_to_string(repo.path().join(name)).unwrap();
    std::fs::remove_file(repo.path().join(name)).unwrap();
    run("index");
    {
        let mut c = db::open_read_only(&path).unwrap().connect().unwrap();
        assert_eq!(db::scalar_i64(&mut c,"MATCH (:Lesson)-[:SUPERSEDES]->(l:Lesson) RETURN count(l)").unwrap(),1);
        assert_eq!(db::scalar_i64(&mut c,"MATCH (f:File {path:'src/wal.rs'}) RETURN count(f)").unwrap(),0);
    }
    write(repo.path(),name,&format!("\n\n{source}"));
    run("init");
    run("index");
    let mut c = db::open_read_only(&path).unwrap().connect().unwrap();
    assert_eq!(stored,rows(&mut c,"MATCH (l:Lesson {source:'agent'})-[:FROM]->(e:Episode)-[:TOUCHED]->(:File)
        RETURN l.id AS id,e.id AS ep,l.embedding AS v,l.validTo AS until,l.closedAt AS closed,l.recordedAt AS at ORDER BY id"));
    assert_eq!(db::scalar_i64(&mut c,"MATCH (:Lesson)-[:APPLIES_TO]->(s:Symbol {name:'append'}) RETURN count(s)").unwrap(),1);
    assert_eq!(db::scalar_i64(&mut c,"MATCH (:Commit)<-[:OBSERVED_AT]-(l:Lesson)-[d:DERIVED_FROM]->(:File)
        WHERE d.firstLine=3 AND d.secondLine=9 RETURN count(l)").unwrap(),1);
    let answer = queries::recall_lessons(&mut c,note,Some(name),5).unwrap();
    assert_eq!(answer["results"][0]["summary"],note);
}

#[test]
fn refresh_never_replaces_an_unreadable_or_busy_store() {
    let (repo, _out, path) = indexed();
    let refresh = || indexer::index_repo(repo.path(),&path,&indexer::IndexOptions::default());
    {
        let db = db::open(&path).unwrap();
        let mut c = db.connect().unwrap();
        assert!(refresh().is_err());
        assert_eq!(db::scalar_i64(&mut c,"MATCH (f:File) RETURN count(f)").unwrap(),8);
    }
    std::fs::write(&path, b"preserve prior data").unwrap();
    assert!(refresh().is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"preserve prior data");
}

#[test]
fn browser_notes_reach_the_hook_once_and_reject_mismatched_snapshots_atomically() {
    let (_repo, out, path) = indexed();
    let file = out.path().join("browser.json");
    let mut snapshot = {
        let mut c=db::open_read_only(&path).unwrap().connect().unwrap();
        repocortex::export::export(&mut c,&Default::default()).unwrap()
    };
    let note = |i, summary:&str| json!({"id":format!("reviewer-{i}"),"file":"src/wal.rs",
        "summary":summary,"severity":"high","at":format!("2026-12-01T00:00:0{i}.010Z")});
    snapshot["notes"]=json!([note(1,"obsolete advice"),note(2,"check layout before appending")]);
    let apply=|data:&Json|{
        std::fs::write(&file,data.to_string()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_repocortex")).arg("apply-notes").arg(&file).args(["--db",&path]).output().unwrap()
    };
    let mut wrong=snapshot.clone();
    wrong["snapshot"]["commits"]=json!([]);
    assert!(!apply(&wrong).status.success());
    let mut invalid=snapshot.clone();
    invalid["notes"][1]["file"]=json!("unknown.rs");
    assert!(!apply(&invalid).status.success());
    for expected in [2,0] {
        let o=apply(&snapshot);
        assert!(o.status.success(),"{}",String::from_utf8_lossy(&o.stderr));
        assert_eq!(serde_json::from_slice::<Json>(&o.stdout).unwrap()["written"],expected);
    }
    let mut c=db::open_read_only(&path).unwrap().connect().unwrap();
    let r=repocortex::review::review(&mut c,&["src/wal.rs".into()]).unwrap();
    let context=repocortex::review::agent::hook(&r).unwrap().to_string();
    assert!(context.contains("check layout before appending") && !context.contains("obsolete advice"));
    assert_eq!(db::scalar_i64(&mut c,"MATCH (:Lesson)-[:SUPERSEDES]->(l:Lesson) RETURN count(l)").unwrap(),1);
}
