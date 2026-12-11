//! Spec-compliant MCP server (JSON-RPC 2.0, newline-delimited over stdio).
//! stdout carries protocol messages only; every log line goes to stderr.

use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use relate::{Connection, Database};
use serde_json::{json, Value as Json};

use crate::db;
use crate::memory::{self, LessonInput};
use crate::queries;

pub const PROTOCOL_VERSION: &str = "2025-06-18";
const SUPPORTED_VERSIONS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

/// Where the server's graph lives.
pub enum Store {
    /// A store path. Reads use a cached read-only handle (so the official
    /// `relate serve --read-only` MCP server and the edit hook can share the
    /// same `.rl`); `record_lesson` takes the writer lease, keeps it for
    /// bursts of writes (reads are served from it meanwhile) and hands it
    /// back after [`WRITER_IDLE`] of write inactivity, compacting the `.rl`.
    Path(String),
    /// An already-open database (tests, embedding).
    Shared(Arc<Database>),
}

/// How long the writer lease is kept after the last write before the
/// server releases it, compacts the `.rl` and reopens read-only. Override
/// with `REPOCORTEX_MCP_WRITER_IDLE_MS`.
pub const WRITER_IDLE: Duration = Duration::from_secs(2);

/// Handles for a path store. At most one of `ro` / `rw` is open: a `.rl`
/// bundle admits one process, and a writer excludes readers.
struct PathState {
    path: String,
    ro: Option<Arc<Database>>,
    rw: Option<Arc<Database>>,
    last_write: Instant,
    // Valid only for the lifetime of this read-only handle. A writer, even
    // one launched between two reads, must acquire the exclusive store lease.
    review: Option<crate::review::Session>,
}

impl PathState {
    /// Give the writer lease back: close the writable handle without the
    /// persist-on-drop checkpoint (every commit is already durable in the
    /// bundle's WAL under the default `DurabilityMode::Full`), then compact
    /// a `.rl` with `Database::clone` (snapshot + replayed WAL into a fresh
    /// bundle). A checkpoint inside a `.rl` appends a whole new snapshot and
    /// doubles the file; compaction keeps it at its indexed size. With
    /// `reopen`, the read-only handle is reopened at once so the next read
    /// does not pay the open.
    fn release_writer(&mut self, reopen: bool) {
        let Some(rw) = self.rw.take() else { return };
        let t = Instant::now();
        match Arc::try_unwrap(rw) {
            Ok(db) => db.leak_without_checkpoint(),
            Err(shared) => drop(shared),
        }
        if self.path.ends_with(".rl") {
            if let Err(e) = db::compact(&self.path) {
                eprintln!("[mcp] compaction of {} failed (store stays valid, WAL replays on open): {e:#}", self.path);
            }
        }
        if reopen {
            match db::open_read_only(&self.path) {
                Ok(db) => self.ro = Some(db),
                Err(e) => eprintln!("[mcp] read-only reopen of {} deferred: {e:#}", self.path),
            }
        }
        eprintln!("[mcp] writer lease released in {:.0} ms", t.elapsed().as_secs_f64() * 1e3);
    }
}

pub struct McpServer {
    store: Store,
    state: Option<Arc<Mutex<PathState>>>,
    stop: Arc<AtomicBool>,
    reaper: Option<std::thread::JoinHandle<()>>,
    writer_idle: Duration,
}

impl Drop for McpServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(h) = self.reaper.take() {
            let _ = h.join();
        }
        if let Some(st) = &self.state {
            let mut st = st.lock().unwrap_or_else(|p| p.into_inner());
            st.release_writer(false);
            st.ro = None;
        }
    }
}

pub fn tool_definitions() -> Json {
    let mut tools = json!([
        {
            "name": "blast_radius",
            "title": "Blast radius of a change",
            "description": "Which files break if TARGET changes? Multi-hop IMPORTS + CALLS traversal, unioned with high-confidence git CO_CHANGED_WITH coupling (flags hidden traps with no static dependency), plus every active agent Lesson warning on the impacted files.",
            "inputSchema": {"type": "object", "properties": {
                "target_file": {"type": "string", "description": "Repo-relative path, e.g. relate/relate-storage/src/wal.rs"},
                "depth": {"type": "integer", "minimum": 1, "maximum": 4, "default": 2}
            }, "required": ["target_file"], "additionalProperties": false}
        },
        {
            "name": "recall_lessons",
            "title": "Recall active lessons",
            "description": "Semantic recall over ACTIVE agent lessons using Relate's native filtered vector index (superseded lessons are excluded inside the index scan), re-ranked by graph hop distance to an optional target file.",
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string", "description": "Natural language or code, e.g. 'fsync ordering before commit ack'"},
                "target_file": {"type": "string"},
                "limit": {"type": "integer", "minimum": 1, "maximum": 50, "default": 5},
                "as_of": {"type": "string", "description": "Optional ISO date or datetime (e.g. 2025-06-01 or 2025-06-01T12:00:00Z): recall the lessons that were active at that instant (recordedAt <= as_of and not yet closed) instead of now"},
                "min_score": {"type": "number", "minimum": 0, "maximum": 1, "description": "Relevance floor on the vector score (default 0.575; Relate reports (1+cos)/2)"}
            }, "required": ["query"], "additionalProperties": false}
        },
        {
            "name": "record_lesson",
            "title": "Record a lesson (bi-temporal)",
            "description": "Atomically record an Episode + Lesson on a file in one Relate transaction. If an active lesson already occupies the same slot on that file it is superseded bi-temporally (closedAt/validTo set, (new)-[:SUPERSEDES]->(old)). Write-write conflicts are retried with backoff.",
            "inputSchema": {"type": "object", "properties": {
                "agent_id": {"type": "string"},
                "file_path": {"type": "string"},
                "slot": {"type": "string", "description": "Stable key for the belief, e.g. 'wal.fsync-ordering'"},
                "error_type": {"type": "string", "default": "invariant", "description": "e.g. invariant, regression, perf, flaky-test, api-misuse (default invariant)"},
                "severity": {"type": "string", "enum": ["low", "medium", "high", "critical"], "default": "medium"},
                "summary": {"type": "string"},
                "symbol": {"type": "string", "description": "Optional symbol name in file_path"}
            }, "required": ["agent_id", "file_path", "slot", "summary"], "additionalProperties": false}
        },
        {
            "name": "risk_hotspots",
            "title": "Risk hotspots",
            "description": "Rank files by composite risk: git churn, IMPORTS fan-in, cross-file CALLS fan-in, CO_CHANGED_WITH coupling and active lesson count.",
            "inputSchema": {"type": "object", "properties": {
                "limit": {"type": "integer", "minimum": 1, "maximum": 200, "default": 10}
            }, "additionalProperties": false}
        },
        {
            "name": "lesson_history",
            "title": "Bi-temporal lesson history",
            "description": "Full SUPERSEDES chain per slot for a file: what agents previously believed vs. what is true now, with valid-time and transaction-time stamps. With as_of, the history as the store knew it at that instant.",
            "inputSchema": {"type": "object", "properties": {
                "file_path": {"type": "string"},
                "as_of": {"type": "string", "description": "Optional ISO date or datetime: show only versions recorded by then, with active/closedAt as of that instant"}
            }, "required": ["file_path"], "additionalProperties": false}
        },
        {
            "name": "why_coupled",
            "title": "Why are two files coupled?",
            "description": "Explain a CO_CHANGED_WITH edge with the commits (and authors) that modified both files.",
            "inputSchema": {"type": "object", "properties": {
                "a": {"type": "string"}, "b": {"type": "string"}
            }, "required": ["a", "b"], "additionalProperties": false}
        },
        {
            "name": "review_changes",
            "title": "What did I forget to change?",
            "description": "Review a change set before committing: co-change partners of the given files that are NOT in the change (flagging hidden ones with no import or call link), direct dependents, and every active agent warning on the change or its partners. Pass failed_tests to trace failing test files to the local top five, with joint revisions, import paths and a minimum inspection set. Includes local.top (five picks adapted to this repository, with original ranks and drivers), commit evidence, ranks without history, and a suggested test plan. Verdict OK / CHECK / REVIEW / UNASSESSED.",
            "inputSchema": {"type": "object", "properties": {
                "files": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Repo-relative paths of the files you changed"},
                "failed_tests": {"type":"array","items":{"type":"string","minLength":1},"description":"Indexed paths of failing tests, not raw logs"}
            }, "required": ["files"], "additionalProperties": false}
        },
        {
            "name": "search_symbols",
            "title": "Semantic symbol search",
            "description": "Find functions, methods, structs and traits by meaning using the Symbol vector index (pure-Rust 256-dim code embeddings, no API key).",
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string"},
                "kind": {"type": "string", "enum": ["fn", "method", "struct", "enum", "trait", "class"]},
                "limit": {"type": "integer", "minimum": 1, "maximum": 50, "default": 10}
            }, "required": ["query"], "additionalProperties": false}
        }
    ]);
    for t in tools.as_array_mut().into_iter().flatten() {
        let write = is_write_tool(t["name"].as_str().unwrap_or(""));
        let title = t["title"].clone();
        t["annotations"] = if write {
            json!({"title": title, "readOnlyHint": false, "destructiveHint": false, "idempotentHint": false, "openWorldHint": false})
        } else {
            json!({"title": title, "readOnlyHint": true, "openWorldHint": false})
        };
    }
    tools
}

fn arg_str<'a>(a: &'a Json, k: &str) -> Result<&'a str> {
    a.get(k).and_then(Json::as_str).ok_or_else(|| anyhow!("missing string argument '{k}'"))
}

/// Optional string argument: absent, null or blank means `None`; any other
/// non-string value is an error.
fn arg_opt_str<'a>(a: &'a Json, k: &str) -> Result<Option<&'a str>> {
    match a.get(k) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::String(v)) if v.trim().is_empty() => Ok(None),
        Some(Json::String(v)) => Ok(Some(v.as_str())),
        Some(_) => Err(anyhow!("argument '{k}' must be a string")),
    }
}

fn arg_usize(a: &Json, k: &str, default: usize) -> usize {
    a.get(k).and_then(Json::as_u64).map(|v| v as usize).unwrap_or(default)
}

/// Dispatch one tool call on a connection (pure: no transport concerns).
pub fn call_tool(conn: &mut Connection, name: &str, args: &Json) -> Result<Json> {
    dispatch(conn, name, args, &mut None)
}

fn dispatch(conn:&mut Connection, name:&str, args:&Json, cache:&mut Option<crate::review::Session>)->Result<Json>{
    match name {
        "blast_radius" => queries::blast_radius(conn, arg_str(args, "target_file")?, arg_usize(args, "depth", 2) as u32),
        "recall_lessons" => queries::recall_lessons_as_of(
            conn,
            arg_str(args, "query")?,
            args.get("target_file").and_then(Json::as_str),
            arg_usize(args, "limit", 5),
            arg_opt_str(args, "as_of")?,
            match args.get("min_score") {
                None | Some(Json::Null) => None,
                Some(v) => Some(v.as_f64().filter(|x| (0.0..=1.0).contains(x)).ok_or_else(|| anyhow!("min_score must be a number in [0, 1]"))?),
            },
        ),
        "record_lesson" => {
            let input: LessonInput = serde_json::from_value(json!({
                "agent_id": arg_str(args, "agent_id")?,
                "file_path": queries::normalize_path(arg_str(args, "file_path")?),
                "slot": arg_str(args, "slot")?,
                "error_type": arg_opt_str(args, "error_type")?.unwrap_or("invariant"),
                "severity": arg_opt_str(args, "severity")?.unwrap_or("medium"),
                "summary": arg_str(args, "summary")?,
                "symbol": args.get("symbol"),
                "session": "mcp",
            }))?;
            let r = memory::record_lesson(conn, &input)?;
            Ok(serde_json::to_value(r)?)
        }
        "risk_hotspots" => queries::risk_hotspots(conn, arg_usize(args, "limit", 10)),
        "lesson_history" => queries::lesson_history_as_of(conn, arg_str(args, "file_path")?, arg_opt_str(args, "as_of")?),
        "why_coupled" => queries::why_coupled(conn, arg_str(args, "a")?, arg_str(args, "b")?),
        "review_changes" => {
            let paths = |key: &str| -> Result<Vec<String>> {
                let list: Vec<String> = serde_json::from_value(args[key].clone())
                    .map_err(|_| anyhow!("expected an array of file paths for '{key}'"))?;
                if list.iter().any(|p| p.trim().is_empty()) {
                    return Err(anyhow!("empty path in '{key}'"));
                }
                Ok(list.iter().map(|p| queries::normalize_path(p)).collect())
            };
            let files = paths("files")?;
            if files.is_empty() {
                return Err(anyhow!("missing required argument 'files'"));
            }
            let tests = if args.get("failed_tests").is_some() {
                paths("failed_tests")?
            } else {
                vec![]
            };
            crate::review::review_tests(conn, &files, &tests, None, None, cache)
        }
        "search_symbols" => queries::search_symbols(
            conn,
            arg_str(args, "query")?,
            args.get("kind").and_then(Json::as_str),
            arg_usize(args, "limit", 10),
        ),
        other => Err(anyhow!("unknown tool '{other}'")),
    }
}

fn is_write_tool(name: &str) -> bool {
    name == "record_lesson"
}

impl McpServer {
    pub fn new(store: Store) -> Self {
        let state = match &store {
            Store::Path(p) => Some(Arc::new(Mutex::new(PathState {
                path: p.clone(),
                ro: None,
                rw: None,
                last_write: Instant::now(),
                review: None,
            }))),
            Store::Shared(_) => None,
        };
        let writer_idle = std::env::var("REPOCORTEX_MCP_WRITER_IDLE_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map(Duration::from_millis)
            .unwrap_or(WRITER_IDLE);
        Self { store, state, stop: Arc::new(AtomicBool::new(false)), reaper: None, writer_idle }
    }

    /// Set how long the writer lease outlives the last write.
    pub fn with_writer_idle(mut self, idle: Duration) -> Self {
        self.writer_idle = idle;
        self
    }

    /// Release the writer lease now (compacting a `.rl`), if held.
    pub fn release_writer(&mut self) {
        if let Some(st) = &self.state {
            st.lock().unwrap_or_else(|p| p.into_inner()).release_writer(true);
        }
    }

    /// Whether the server currently holds the writer lease.
    pub fn holds_writer(&self) -> bool {
        self.state.as_ref().is_some_and(|st| st.lock().unwrap_or_else(|p| p.into_inner()).rw.is_some())
    }

    /// Background thread: hand the writer lease back once writes go idle.
    fn ensure_reaper(&mut self) {
        if self.reaper.is_some() {
            return;
        }
        let (Some(state), stop, idle) = (self.state.clone(), Arc::clone(&self.stop), self.writer_idle) else { return };
        let tick = (idle / 4).clamp(Duration::from_millis(5), Duration::from_millis(100));
        self.reaper = std::thread::Builder::new()
            .name("repocortex-mcp-writer-idle".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    std::thread::sleep(tick);
                    let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
                    if st.rw.is_some() && st.last_write.elapsed() >= idle && !stop.load(Ordering::Acquire) {
                        st.release_writer(true);
                    }
                }
            })
            .ok();
    }

    fn run_tool(&mut self, name: &str, args: &Json) -> Result<Json> {
        let state = match &self.store {
            Store::Shared(db) => {
                let mut c = db.connect()?;
                return call_tool(&mut c, name, args);
            }
            Store::Path(_) => Arc::clone(self.state.as_ref().expect("path state")),
        };
        let write = is_write_tool(name);
        if write {
            self.ensure_reaper();
        }
        let mut st = state.lock().unwrap_or_else(|p| p.into_inner());
        let handle = if write {
            if st.rw.is_none() {
                st.review = None;
                st.ro = None; // release our own read lease first
                let path = st.path.clone();
                st.rw = Some(db::open(&path).map_err(|e| {
                    anyhow!("{e:#}. The .rl bundle admits one writer and no concurrent readers: stop other processes holding {path} (e.g. relate-readonly) to record lessons")
                })?);
            }
            st.last_write = Instant::now();
            Arc::clone(st.rw.as_ref().unwrap())
        } else if let Some(rw) = &st.rw {
            // a writable handle serves reads too, with read-your-writes
            Arc::clone(rw)
        } else {
            if st.ro.is_none() {
                st.ro = Some(db::open_read_only(&st.path.clone())?);
            }
            Arc::clone(st.ro.as_ref().unwrap())
        };
        let mut c = handle.connect()?;
        let out = if st.ro.is_some() {
            dispatch(&mut c, name, args, &mut st.review)
        } else {
            call_tool(&mut c, name, args)
        };
        if write {
            st.last_write = Instant::now();
        }
        out
    }

    /// Handle one JSON-RPC message. Returns `None` for notifications.
    pub fn handle(&mut self, msg: &Json) -> Option<Json> {
        let id = msg.get("id").cloned();
        let method = msg.get("method").and_then(Json::as_str).unwrap_or("");
        let id = id?; // notifications (no id) never get a response
        if msg.get("jsonrpc").and_then(Json::as_str) != Some("2.0") {
            return Some(err(id, -32600, "invalid request: jsonrpc must be \"2.0\""));
        }
        let params = msg.get("params").cloned().unwrap_or(json!({}));
        let result = match method {
            "initialize" => {
                let requested = params.get("protocolVersion").and_then(Json::as_str).unwrap_or(PROTOCOL_VERSION);
                let version = if SUPPORTED_VERSIONS.contains(&requested) { requested } else { PROTOCOL_VERSION };
                json!({
                    "protocolVersion": version,
                    "capabilities": {"tools": {"listChanged": false}},
                    "serverInfo": {"name": "repocortex", "title": "RepoCortex", "version": env!("CARGO_PKG_VERSION")},
                    "instructions": "RepoCortex: codebase topology + bi-temporal agent memory in one Relate .rl file. Call blast_radius before editing a file, recall_lessons before starting a task, and record_lesson when you learn something the next agent must know."
                })
            }
            "ping" => json!({}),
            "tools/list" => json!({"tools": tool_definitions()}),
            "resources/list" => json!({"resources": []}),
            "prompts/list" => json!({"prompts": []}),
            "tools/call" => {
                let name = params.get("name").and_then(Json::as_str).unwrap_or("");
                if !tool_definitions().as_array().unwrap().iter().any(|t| t["name"] == name) {
                    return Some(err(id, -32602, &format!("unknown tool: {name}")));
                }
                let args = params.get("arguments").cloned().unwrap_or(json!({}));
                let t = std::time::Instant::now();
                match self.run_tool(name, &args) {
                    Ok(v) => {
                        eprintln!("[mcp] {name} ok in {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
                        json!({
                            "content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap_or_default()}],
                            "structuredContent": v,
                            "isError": false
                        })
                    }
                    Err(e) => {
                        eprintln!("[mcp] {name} error: {e:#}");
                        json!({"content": [{"type": "text", "text": format!("{e:#}")}], "isError": true})
                    }
                }
            }
            _ => return Some(err(id, -32601, &format!("method not found: {method}"))),
        };
        Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
    }

    /// Serve newline-delimited JSON-RPC until stdin closes.
    pub fn serve<R: BufRead, W: Write>(&mut self, input: R, mut output: W) -> Result<()> {
        for line in input.lines() {
            let line = line?;
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<Json>(&line) {
                Ok(Json::Array(batch)) => {
                    let replies: Vec<Json> = batch.iter().filter_map(|m| self.handle(m)).collect();
                    if replies.is_empty() { None } else { Some(Json::Array(replies)) }
                }
                Ok(msg) => self.handle(&msg),
                Err(e) => Some(err(Json::Null, -32700, &format!("parse error: {e}"))),
            };
            if let Some(r) = reply {
                writeln!(output, "{}", serde_json::to_string(&r)?)?;
                output.flush()?;
            }
        }
        Ok(())
    }
}

fn err(id: Json, code: i64, message: &str) -> Json {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}
