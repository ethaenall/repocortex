use std::io::{self, BufReader};
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use serde_json::{json, Value as Json};

use repocortex::{db, export, indexer, mcp, memory, queries, render, seed, swarm};

const DEFAULT_DB: &str = "data/relate-repo.rl";

#[derive(Parser)]
#[command(name = "repocortex", version, about = "Codebase topology + bi-temporal multi-agent memory in one Relate .rl file")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Index a repository (AST + imports + calls + git co-change) into a .rl store
    Index {
        repo: PathBuf,
        #[arg(long, default_value = DEFAULT_DB)]
        db: String,
        #[arg(long, default_value_t = 250)]
        max_commits: usize,
    },
    /// Write the deterministic agent-memory seed (episodes, lessons, supersessions)
    SeedMemory {
        #[arg(long, default_value = DEFAULT_DB)]
        db: String,
    },
    /// Run one of the core queries
    Query {
        #[arg(long, default_value = DEFAULT_DB, global = true)]
        db: String,
        /// Print the raw JSON result instead of the human-readable view
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        q: Query,
    },
    /// Serve the MCP tools over stdio (JSON-RPC 2.0)
    Mcp {
        #[arg(long, default_value = DEFAULT_DB)]
        db: String,
    },
    /// Concurrent multi-agent transactional write benchmark
    BenchSwarm {
        #[arg(long, default_value = "/tmp/swarm-test.rl")]
        db: String,
        #[arg(long, default_value_t = 4)]
        agents: usize,
        #[arg(long, default_value_t = 10)]
        writes_per_agent: usize,
        #[arg(long)]
        json: bool,
    },
    /// Export the architectural core subgraph for the WASM explorer
    ExportWeb {
        #[arg(long, default_value = DEFAULT_DB)]
        db: String,
        #[arg(long, default_value = "web/public/relate-repo.seed.json")]
        out: PathBuf,
        #[arg(long, default_value_t = 120)]
        max_files: usize,
    },
    /// Print the 256-dim embedding of TEXT (parity checks for the browser port)
    Embed { text: String },
    /// A guided tour of every capability against the store (read-only)
    Demo {
        #[arg(long, default_value = DEFAULT_DB)]
        db: String,
    },
}

#[derive(Subcommand)]
enum Query {
    /// Node/edge counts by label and type
    Stats,
    /// Who breaks if FILE changes?
    BlastRadius {
        file: String,
        #[arg(long, default_value_t = 2)]
        depth: u32,
    },
    /// Semantic recall over active lessons (filtered vector index)
    Recall {
        text: String,
        #[arg(long)]
        file: Option<String>,
        #[arg(long, default_value_t = 5)]
        limit: usize,
    },
    /// Record a lesson (bi-temporal supersession of the same slot)
    Record {
        #[arg(long)]
        agent: String,
        #[arg(long)]
        file: String,
        #[arg(long)]
        slot: String,
        #[arg(long, default_value = "invariant")]
        error_type: String,
        #[arg(long, default_value = "medium")]
        severity: String,
        #[arg(long)]
        symbol: Option<String>,
        summary: String,
    },
    /// Rank files by composite risk
    Hotspots {
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Full SUPERSEDES chain for a file
    History { file: String },
    /// Commits explaining a CO_CHANGED_WITH edge
    WhyCoupled { a: String, b: String },
    /// Commits + agent episodes on a file
    Timeline {
        file: String,
        #[arg(long, default_value_t = 15)]
        limit: usize,
    },
    /// Semantic symbol search (Symbol vector index)
    Symbols {
        text: String,
        #[arg(long)]
        kind: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Run arbitrary Cypher (read-only)
    Cypher { statement: String },
}

fn print(v: &Json) {
    println!("{}", serde_json::to_string_pretty(v).unwrap_or_default());
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.cmd {
        Cmd::Index { repo, db: path, max_commits } => {
            let s = indexer::index_repo(&repo, &path, &indexer::IndexOptions { max_commits, fresh: true })?;
            eprintln!(
                "[index] wrote {} nodes / {} edges to {} ({:.2} MB) in {} ms",
                s.nodes, s.edges, path, s.file_bytes as f64 / 1_048_576.0, s.elapsed_ms
            );
            print(&serde_json::to_value(&s)?);
        }
        Cmd::SeedMemory { db: path } => {
            let database = db::open(&path)?;
            let mut c = database.connect()?;
            db::init_schema(&mut c)?;
            let out = seed::seed(&mut c)?;
            drop(c);
            database.checkpoint()?;
            drop(database);
            if path.ends_with(".rl") {
                db::compact(&path)?;
            }
            print(&out);
        }
        Cmd::Query { db: path, json, q } => {
            let kind = match &q {
                Query::Stats => "stats", Query::BlastRadius { .. } => "blast", Query::Recall { .. } => "recall",
                Query::Record { .. } => "record", Query::Hotspots { .. } => "hotspots", Query::History { .. } => "history",
                Query::WhyCoupled { .. } => "why", Query::Timeline { .. } => "timeline", Query::Symbols { .. } => "symbols",
                Query::Cypher { .. } => "cypher",
            };
            let write = matches!(q, Query::Record { .. });
            let database = if write { db::open(&path)? } else { db::open_read_only(&path)? };
            let mut c = database.connect()?;
            let out = match q {
                Query::Stats => db::stats(&mut c)?,
                Query::BlastRadius { file, depth } => queries::blast_radius(&mut c, &file, depth)?,
                Query::Recall { text, file, limit } => queries::recall_lessons(&mut c, &text, file.as_deref(), limit)?,
                Query::Record { agent, file, slot, error_type, severity, symbol, summary } => {
                    let input = memory::LessonInput {
                        agent_id: agent, file_path: file, slot, error_type, severity, summary,
                        session: Some("cli".into()), task: None, at: None, lesson_id: None, episode_id: None, symbol,
                    };
                    serde_json::to_value(memory::record_lesson(&mut c, &input)?)?
                }
                Query::Hotspots { limit } => queries::risk_hotspots(&mut c, limit)?,
                Query::History { file } => queries::lesson_history(&mut c, &file)?,
                Query::WhyCoupled { a, b } => queries::why_coupled(&mut c, &a, &b)?,
                Query::Timeline { file, limit } => queries::timeline(&mut c, &file, limit)?,
                Query::Symbols { text, kind, limit } => queries::search_symbols(&mut c, &text, kind.as_deref(), limit)?,
                Query::Cypher { statement } => {
                    let t = std::time::Instant::now();
                    let rows = db::rows(&mut c, &statement, Default::default())?;
                    json!({"rows": rows, "elapsed_ms": t.elapsed().as_secs_f64() * 1e3})
                }
            };
            drop(c);
            if write {
                database.checkpoint()?;
            }
            if json { print(&out) } else { print!("{}", render::render(kind, &out)) }
        }
        Cmd::Mcp { db: path } => {
            eprintln!("[mcp] repocortex MCP server on stdio, store {path}");
            let mut server = mcp::McpServer::new(mcp::Store::Path(path));
            server.serve(BufReader::new(io::stdin().lock()), io::stdout().lock())?;
        }
        Cmd::BenchSwarm { db: path, agents, writes_per_agent, json } => {
            let database = db::open(&path)?;
            let report = swarm::run(database.clone(), agents, writes_per_agent)?;
            database.checkpoint()?;
            if json {
                print(&serde_json::to_value(&report)?);
            } else {
                swarm::print_table(&report);
            }
            anyhow::ensure!(report.lost_or_corrupt_writes == 0 && report.failed == 0, "swarm verification failed");
        }
        Cmd::ExportWeb { db: path, out, max_files } => {
            let database = db::open_read_only(&path)?;
            let mut c = database.connect()?;
            let v = export::export(&mut c, &export::ExportOptions { max_files, ..Default::default() })?;
            if let Some(p) = out.parent() {
                std::fs::create_dir_all(p)?;
            }
            std::fs::write(&out, serde_json::to_string(&v)?)?;
            eprintln!("[export] {} → {} ({} KB)", path, out.display(), std::fs::metadata(&out)?.len() / 1024);
            print(&v["meta"]["exported"]);
        }
        Cmd::Demo { db: path } => demo(&path)?,
        Cmd::Embed { text } => println!("{}", serde_json::to_string(&repocortex::embed::embed(&text))?),
    }
    Ok(())
}

fn demo(path: &str) -> Result<()> {
    let database = db::open_read_only(path)?;
    let mut c = database.connect()?;
    let sty = render::Style::detect();
    let h = |n: u8, t: &str| println!("\n{}\n", sty.bold(&sty.cyan(&format!("━━ {n}. {t} ━━"))));
    h(1, "What is in the store");
    println!("{}", render::render("stats", &db::stats(&mut c)?));
    h(2, "Where will it hurt? (git churn × fan-in × agent lessons)");
    let hot = queries::risk_hotspots(&mut c, 8)?;
    println!("{}", render::render("hotspots", &hot));
    let top = hot["hotspots"][0]["file"].as_str().unwrap_or("").to_string();
    h(3, "Before an agent edits the #1 hotspot: blast radius");
    println!("{}", render::render("blast", &queries::blast_radius(&mut c, &top, 2)?));
    h(4, "Recall what other agents learned (vector search + graph proximity)");
    println!("{}", render::render("recall", &queries::recall_lessons(&mut c, "is it safe to delete WAL files to save disk space?", None, 3)?));
    h(5, "Bi-temporal audit trail: what did we believe, and when did it change?");
    for r in db::rows(&mut c, "MATCH (n:Lesson)-[:SUPERSEDES]->(o:Lesson) RETURN o.summary AS before, n.summary AS now, n.agent_id AS agent, toString(o.closedAt) AS closedAt ORDER BY closedAt", Default::default())? {
        println!("  {} {}", sty.dim(&render::day(&r["closedAt"])), sty.magenta(r["agent"].as_str().unwrap_or("")));
        println!("    {} {}", sty.red("was"), render::trunc(r["before"].as_str().unwrap_or(""), 110));
        println!("    {} {}\n", sty.green("now"), render::trunc(r["now"].as_str().unwrap_or(""), 110));
    }
    Ok(())
}
