//! Spec-compliant MCP server (JSON-RPC 2.0, newline-delimited over stdio).
//! stdout carries protocol messages only; every log line goes to stderr.

use std::io::{BufRead, Write};
use std::sync::Arc;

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
    /// `relate serve --read-only` MCP server can share the same `.rl`);
    /// `record_lesson` briefly takes the writer lease.
    Path(String),
    /// An already-open database (tests, embedding).
    Shared(Arc<Database>),
}

pub struct McpServer {
    store: Store,
    ro: Option<Arc<Database>>,
}

pub fn tool_definitions() -> Json {
    json!([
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
                "limit": {"type": "integer", "minimum": 1, "maximum": 50, "default": 5}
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
                "error_type": {"type": "string", "description": "e.g. invariant, regression, perf, flaky-test, api-misuse"},
                "severity": {"type": "string", "enum": ["low", "medium", "high", "critical"]},
                "summary": {"type": "string"},
                "symbol": {"type": "string", "description": "Optional symbol name in file_path"}
            }, "required": ["agent_id", "file_path", "slot", "error_type", "severity", "summary"], "additionalProperties": false}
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
            "description": "Full SUPERSEDES chain per slot for a file: what agents previously believed vs. what is true now, with valid-time and transaction-time stamps.",
            "inputSchema": {"type": "object", "properties": {
                "file_path": {"type": "string"}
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
            "description": "Review a change set before committing: co-change partners of the given files that are NOT in the change (flagging hidden ones with no import or call link), direct dependents, and every active agent warning on the change or its partners. Verdict OK / CHECK / REVIEW.",
            "inputSchema": {"type": "object", "properties": {
                "files": {"type": "array", "items": {"type": "string"}, "minItems": 1, "description": "Repo-relative paths of the files you changed"}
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
    ])
}

fn arg_str<'a>(a: &'a Json, k: &str) -> Result<&'a str> {
    a.get(k).and_then(Json::as_str).ok_or_else(|| anyhow!("missing string argument '{k}'"))
}

fn arg_usize(a: &Json, k: &str, default: usize) -> usize {
    a.get(k).and_then(Json::as_u64).map(|v| v as usize).unwrap_or(default)
}

/// Dispatch one tool call on a connection (pure: no transport concerns).
pub fn call_tool(conn: &mut Connection, name: &str, args: &Json) -> Result<Json> {
    match name {
        "blast_radius" => queries::blast_radius(conn, arg_str(args, "target_file")?, arg_usize(args, "depth", 2) as u32),
        "recall_lessons" => queries::recall_lessons(
            conn,
            arg_str(args, "query")?,
            args.get("target_file").and_then(Json::as_str),
            arg_usize(args, "limit", 5),
        ),
        "record_lesson" => {
            let input: LessonInput = serde_json::from_value(json!({
                "agent_id": arg_str(args, "agent_id")?,
                "file_path": arg_str(args, "file_path")?,
                "slot": arg_str(args, "slot")?,
                "error_type": arg_str(args, "error_type")?,
                "severity": arg_str(args, "severity")?,
                "summary": arg_str(args, "summary")?,
                "symbol": args.get("symbol"),
                "session": "mcp",
            }))?;
            let r = memory::record_lesson(conn, &input)?;
            Ok(serde_json::to_value(r)?)
        }
        "risk_hotspots" => queries::risk_hotspots(conn, arg_usize(args, "limit", 10)),
        "lesson_history" => queries::lesson_history(conn, arg_str(args, "file_path")?),
        "why_coupled" => queries::why_coupled(conn, arg_str(args, "a")?, arg_str(args, "b")?),
        "review_changes" => {
            let files: Vec<String> = args
                .get("files")
                .and_then(Json::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            if files.is_empty() {
                return Err(anyhow!("missing required argument 'files'"));
            }
            crate::review::review(conn, &files)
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
        Self { store, ro: None }
    }

    fn run_tool(&mut self, name: &str, args: &Json) -> Result<Json> {
        match &self.store {
            Store::Shared(db) => {
                let mut c = db.connect()?;
                call_tool(&mut c, name, args)
            }
            Store::Path(path) => {
                if is_write_tool(name) {
                    self.ro = None; // release our own read lease first
                    let db = db::open(path).map_err(|e| {
                        anyhow!("{e:#}. The .rl bundle admits one writer and no concurrent readers: stop other processes holding {path} (e.g. relate-readonly) to record lessons")
                    })?;
                    let mut c = db.connect()?;
                    let out = call_tool(&mut c, name, args);
                    drop(c);
                    if out.is_ok() {
                        db.checkpoint()?;
                    }
                    out
                } else {
                    if self.ro.is_none() {
                        self.ro = Some(db::open_read_only(path)?);
                    }
                    let mut c = self.ro.as_ref().unwrap().connect()?;
                    call_tool(&mut c, name, args)
                }
            }
        }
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
