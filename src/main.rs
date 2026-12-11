use std::io::{self, BufReader};
use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use serde_json::{json, Value as Json};

use repocortex::{db, export, indexer, mcp, memory, mine, queries, render, review, seed, swarm};

const DEFAULT_DB: &str = "data/relate-repo.rl";

#[derive(Parser)]
#[command(name = "repocortex", version, about = "Codebase topology + bi-temporal multi-agent memory in one Relate .rl file")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(clap::Args)]
struct TestInput {
    /// Failing test path. Repeat to combine failures across the change.
    #[arg(long = "failed-test", conflicts_with = "junit")]
    failed: Vec<String>,
    /// Local JUnit XML. File attributes are matched against the index.
    #[arg(long)]
    junit: Option<PathBuf>,
    /// Compare a second run with --junit. Missing tests are unverified.
    #[arg(long, requires = "junit")]
    rerun: Option<PathBuf>,
}

impl TestInput {
    fn read(&self) -> Result<(Option<String>, Option<String>)> {
        use std::io::Read;
        let load = |path: &PathBuf| -> Result<String> {
            let mut xml = String::new();
            std::fs::File::open(path)?
                .take(8 * 1024 * 1024 + 1)
                .read_to_string(&mut xml)?;
            Ok(xml)
        };
        Ok((
            self.junit.as_ref().map(load).transpose()?,
            self.rerun.as_ref().map(load).transpose()?,
        ))
    }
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
    /// One command for your own repo: index it, then wire the MCP server and
    /// the pre-edit hook into Claude Code (.mcp.json, .claude/settings.json)
    Init {
        #[arg(default_value = ".")]
        repo: PathBuf,
        /// Store location, relative to the repository root
        #[arg(long, default_value = ".repocortex/cortex.rl")]
        db: String,
        #[arg(long, default_value_t = 500)]
        max_commits: usize,
        /// Index only; do not touch .mcp.json or .claude/settings.json
        #[arg(long)]
        no_config: bool,
        /// Skip the Claude Code edit hook
        #[arg(long)]
        no_hook: bool,
    },
    /// Write the deterministic agent-memory seed (episodes, lessons, supersessions)
    SeedMemory {
        #[arg(long, default_value = DEFAULT_DB)]
        db: String,
    },
    /// Mine real lessons (reverts, fix-ups, missed partners, churn, tickets)
    /// from the repository's git history, with commit provenance. Idempotent
    Mine {
        /// The indexed repository (a git clone)
        #[arg(long)]
        repo: PathBuf,
        #[arg(long, default_value = DEFAULT_DB)]
        db: String,
        /// Print what would be written, write nothing
        #[arg(long)]
        dry_run: bool,
        #[arg(long, default_value_t = 5000)]
        max_commits: usize,
    },
    /// Run one of the core queries
    Query {
        #[arg(long, default_value_t = default_db(), global = true)]
        db: String,
        /// Print the raw JSON result instead of the human-readable view
        #[arg(long, global = true)]
        json: bool,
        #[command(subcommand)]
        q: Query,
    },
    /// Serve the MCP tools over stdio (JSON-RPC 2.0)
    Mcp {
        #[arg(long, default_value_t = default_db())]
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
    /// Save a trusted witness report for later reviews without executing code.
    RememberTests {
        #[arg(long)]
        db: String,
        report: PathBuf,
    },
    /// Test the tests. Roll back one changed source at a time in fresh clones.
    Challenge {
        #[arg(default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        base: String,
        #[arg(long, default_value = "HEAD")]
        head: String,
        /// Limit to specific changed source paths (repeatable, up to 12).
        #[arg(long = "file")]
        files: Vec<String>,
        /// Time limit in seconds for each invocation.
        #[arg(long, default_value_t = 120)]
        timeout: u64,
        /// Write the graph evidence for browser replay.
        #[arg(long)]
        out: Option<PathBuf>,
        /// Save stable observations in this existing index for future reviews.
        #[arg(long, requires = "suite")]
        remember: Option<String>,
        /// Name for the test selection, e.g. unit-tests.
        #[arg(long, requires = "remember")]
        suite: Option<String>,
        /// Fail CI if any rollback survives or cannot be measured.
        #[arg(long)]
        strict: bool,
        /// Trusted command after --. Write JUnit to {junit} or REPOCORTEX_JUNIT.
        #[arg(last = true, required = true, num_args = 1..)]
        command: Vec<String>,
    },
    /// Review a Git branch from the merge base, optionally exporting a browser snapshot
    Pr {
        #[arg(default_value = ".")]
        repo: PathBuf,
        #[arg(long)]
        base: String,
        #[arg(long, default_value = "HEAD")]
        head: String,
        #[arg(long, default_value_t = 250)]
        max_commits: usize,
        #[arg(long)]
        snapshot: Option<PathBuf>,
        #[command(flatten)]
        results: TestInput,
        #[arg(long)]
        json: bool,
    },
    /// Evaluate the shipped model on isolated, pre-change Git checkouts
    Validate {
        #[arg(default_value = ".")]
        repo: PathBuf,
        #[arg(long, default_value = "HEAD")]
        rev: String,
        #[arg(long, default_value_t = 30)]
        limit: usize,
        #[arg(long, default_value_t = 250)]
        max_commits: usize,
        #[arg(long)]
        out: PathBuf,
    },
    /// Build a portable review from this checkout without replacing any existing store
    Snapshot {
        #[arg(default_value = ".")]
        repo: PathBuf,
        #[arg(long, default_value = "review.json")]
        out: PathBuf,
        #[arg(long, default_value_t = 500)]
        max_commits: usize,
    },
    /// Export the architectural core subgraph for the WASM explorer
    ExportWeb {
        #[arg(long, default_value_t = default_db())]
        db: String,
        #[arg(long, default_value = "web/public/relate-repo.seed.json")]
        out: PathBuf,
        #[arg(long, default_value_t = 120)]
        max_files: usize,
    },
    /// Print the 256-dim embedding of TEXT (parity checks for the browser port)
    Embed { text: String },
    /// Claude Code PreToolUse hook: reads the hook JSON on stdin and, before an
    /// Edit/Write, injects blast radius, hidden traps and agent warnings as context
    Hook {
        #[arg(long, default_value_t = default_db())]
        db: String,
    },
    /// A guided tour of every capability against the store (read-only)
    Demo {
        #[arg(long, default_value_t = default_db())]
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
        /// Bi-temporal: what agents believed at this ISO date/datetime
        #[arg(long)]
        as_of: Option<String>,
        /// Minimum vector score on Relate's (1+cos)/2 scale
        #[arg(long)]
        min_score: Option<f64>,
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
    History {
        file: String,
        /// Bi-temporal: only versions recorded by this ISO date/datetime
        #[arg(long)]
        as_of: Option<String>,
    },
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
    /// What did this change forget? Co-change partners missing from a change set
    Review {
        /// Changed files (repo-relative). Omit to read them from git
        files: Vec<String>,
        #[command(flatten)]
        results: TestInput,
        /// Git revision range to diff (default: staged + unstaged changes vs HEAD)
        #[arg(long)]
        git: Option<String>,
        /// Repository the paths are relative to
        #[arg(long, default_value = ".")]
        repo: PathBuf,
    },
    /// Leave-one-out backtest of co-change prediction on the indexed history
    Backtest {
        #[arg(long, default_value_t = 60)]
        commits: usize,
        #[arg(long, default_value_t = 5)]
        k: usize,
        /// Skip the newest N eligible commits (e.g. 60 = the tuning window)
        #[arg(long, default_value_t = 0)]
        skip: usize,
        /// Refit the rankers on the fit windows (commits 61-300 from newest) instead
        #[arg(long)]
        fit: bool,
        /// With --fit: write the boosted model here (the shipped one is src/review/ranker_model.json)
        #[arg(long, requires = "fit")]
        model_out: Option<String>,
    },
}

/// The store to read when --db is not given: the nearest `.repocortex/cortex.rl`
/// (written by `repocortex init`) from the working directory up to the
/// filesystem root, else the committed demo store.
fn default_db() -> String {
    if let Ok(mut dir) = std::env::current_dir() {
        loop {
            let cand = dir.join(".repocortex").join("cortex.rl");
            if cand.exists() {
                return cand.to_string_lossy().to_string();
            }
            if !dir.pop() {
                break;
            }
        }
    }
    DEFAULT_DB.to_string()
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
        Cmd::Mine { repo, db: path, dry_run, max_commits } => {
            let opts = mine::MineOptions { dry_run, max_commits, ..Default::default() };
            let database = if dry_run { db::open_read_only(&path)? } else { db::open(&path)? };
            let mut c = database.connect()?;
            if !dry_run {
                db::init_schema(&mut c)?;
            }
            let out = mine::mine(&mut c, &repo, &opts)?;
            eprint!("{}", render::mine_summary(&render::Style::detect_stderr(), &out));
            drop(c);
            if !dry_run {
                database.checkpoint()?;
                drop(database);
                if path.ends_with(".rl") {
                    db::compact(&path)?;
                }
            }
            print(&out);
        }
        Cmd::Query { db: path, json, q } => {
            let kind = match &q {
                Query::Stats => "stats", Query::BlastRadius { .. } => "blast", Query::Recall { .. } => "recall",
                Query::Record { .. } => "record", Query::Hotspots { .. } => "hotspots", Query::History { .. } => "history",
                Query::WhyCoupled { .. } => "why", Query::Timeline { .. } => "timeline", Query::Symbols { .. } => "symbols",
                Query::Cypher { .. } => "cypher", Query::Review { .. } => "review", Query::Backtest { .. } => "backtest",
            };
            let write = matches!(q, Query::Record { .. });
            let database = if write { db::open(&path)? } else { db::open_read_only(&path)? };
            let mut c = database.connect()?;
            let out = match q {
                Query::Stats => db::stats(&mut c)?,
                Query::BlastRadius { file, depth } => queries::blast_radius(&mut c, &file, depth)?,
                Query::Recall { text, file, limit, as_of, min_score } => queries::recall_lessons_as_of(&mut c, &text, file.as_deref(), limit, as_of.as_deref(), min_score)?,
                Query::Record { agent, file, slot, error_type, severity, symbol, summary } => {
                    let input = memory::LessonInput {
                        agent_id: agent, file_path: file, slot, error_type, severity, summary,
                        session: Some("cli".into()), task: None, at: None, lesson_id: None, episode_id: None, symbol,
                    };
                    serde_json::to_value(memory::record_lesson(&mut c, &input)?)?
                }
                Query::Hotspots { limit } => queries::risk_hotspots(&mut c, limit)?,
                Query::History { file, as_of } => queries::lesson_history_as_of(&mut c, &file, as_of.as_deref())?,
                Query::WhyCoupled { a, b } => queries::why_coupled(&mut c, &a, &b)?,
                Query::Timeline { file, limit } => queries::timeline(&mut c, &file, limit)?,
                Query::Symbols { text, kind, limit } => queries::search_symbols(&mut c, &text, kind.as_deref(), limit)?,
                Query::Review { files, git, repo, results } => {
                    let files = if files.is_empty() { git_changed(&repo, git.as_deref())? } else { files };
                    let (first,second)=results.read()?;
                    review::review_tests(&mut c,&files,&results.failed,first.as_deref(),second.as_deref(),&mut None)?
                }
                Query::Backtest { commits, k, skip, fit, model_out } => if fit { review::fit(&mut c, commits, 1e-2, model_out.as_deref())? } else { review::backtest(&mut c, commits, k, skip)? },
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
        Cmd::RememberTests {db, report} => {
            print(&repocortex::witness::remember(&db, &report)?);
        }
        Cmd::Challenge {repo,base,head,files,timeout,out,strict,command,remember,suite} => {
            let data = repocortex::challenge::run(&repo,&base,&head,&files,timeout,&command)?;
            if let Some(path) = out { repocortex::history::save(&path,&data)?; }
            if let (Some(path), Some(name)) = (remember,suite) {
                let n = repocortex::challenge::remember(&path, &name, &data)?;
                eprintln!("Saved {n} observations to {path}");
            }
            print(&data);
            anyhow::ensure!(!strict || data["caught"] == data["experiments"].as_array().unwrap().len(), "One or more omissions survived or were inconclusive");
        }
        Cmd::Pr { repo, base, head, max_commits, snapshot, json, results } => {
            let (first,second)=results.read()?;
            let review = repocortex::history::pr_with_tests(&repo,&base,&head,max_commits,snapshot.as_deref(),
                repocortex::history::TestInput{failed:&results.failed,junit:first.as_deref(),rerun:second.as_deref()})?;
            if json { print(&review); } else { println!("{}", repocortex::history::markdown(&review)); }
        }
        Cmd::Validate { repo, rev, limit, max_commits, out } => {
            let data = repocortex::history::validate(&repo, &rev, limit, max_commits)?;
            repocortex::history::save(&out, &data)?;
            print(&json!({"tip":data["tip"],"commits":data["cases"].as_array().unwrap().len(),"out":out}));
        }
        Cmd::Snapshot { repo, out, max_commits } => {
            let root = repo.canonicalize()?;
            anyhow::ensure!(root.join(".git").exists(), "Pass a Git repository root");
            let temp = tempfile::tempdir()?;
            let path = temp.path().join("review.rl").to_string_lossy().into_owned();
            let diff = git_changed(&root, None)?;
            indexer::index_repo(&root, &path, &indexer::IndexOptions { max_commits, fresh: true })?;
            let database = db::open(&path)?;
            let mut c = database.connect()?;
            mine::mine(&mut c, &root, &mine::MineOptions { max_commits, ..Default::default() })?;
            let mut v = export::export(&mut c, &export::ExportOptions::default())?;
            let known: std::collections::HashSet<_> = v["snapshot"]["paths"].as_array().unwrap().iter().filter_map(Json::as_str).collect();
            let (changed, skipped): (Vec<_>, Vec<_>) = diff.into_iter().partition(|p| known.contains(p.as_str()));
            v["meta"]["changed"] = json!(changed);
            v["meta"]["skipped"] = json!(skipped);
            v["meta"]["source"] = json!(root.file_name().unwrap_or_default().to_string_lossy());
            v["meta"]["store"] = Json::Null;
            repocortex::history::save(&out, &v)?;
            eprintln!("Open {} from the repository menu. Keep private snapshots local.", out.display());
            print(&json!({"exported":v["meta"]["exported"],"changed":changed,"skipped":skipped}));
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
        Cmd::Init { repo, db: rel, max_commits, no_config, no_hook } => init(&repo, &rel, max_commits, no_config, no_hook)?,
        Cmd::Hook { db: path } => {
            // A hook must never break the agent: any failure means "no extra context".
            if let Ok(Some(out)) = hook(&path) {
                println!("{out}");
            }
        }
        Cmd::Embed { text } => println!("{}", serde_json::to_string(&repocortex::embed::embed(&text))?),
    }
    Ok(())
}

fn demo(path: &str) -> Result<()> {
    let database = db::open_read_only(path)?;
    let mut c = database.connect()?;
    let sty = render::Style::detect();
    // The backtest replays 300 commits; start it now so it overlaps steps 1-5.
    let bt_db = database.clone();
    let backtest = std::thread::spawn(move || -> Result<Json> { review::backtest(&mut bt_db.connect()?, 60, 5, 0) });
    const N: usize = 7;
    let h = |i: usize, name: &str, caption: &str| print!("{}", render::step(&sty, i, N, name, caption));
    h(1, "What is in the store", "Code structure, git history and agent lessons in one Relate graph.");
    print!("{}", render::render("stats", &db::stats(&mut c)?));
    h(2, "Where will it hurt?", "Risk blends git churn, fan-in, call-in, co-change and the lessons agents left behind.");
    let hot = queries::risk_hotspots(&mut c, 8)?;
    print!("{}", render::render("hotspots", &hot));
    // the code that produces every EXPLAIN/PROFILE plan: its decoders live in another crate
    let top = "relate/relate/src/plan_node/mod.rs".to_string();
    h(3, "Blast radius of the query-plan producer", "Before an agent edits plan_node/mod.rs: what imports, calls or co-changes with it, and which file no static analysis would flag.");
    print!("{}", render::render("blast", &queries::blast_radius(&mut c, &top, 2)?));
    h(4, "Recall what other agents learned", "Vector search over active lessons, re-ranked by graph proximity.");
    print!("{}", render::render("recall", &queries::recall_lessons(&mut c, "is it safe to delete old WAL segments to save disk space?", None, 3)?));
    h(5, "Before committing: what did this change forget?", "A change set touching only plan_node/mod.rs, checked against its co-change partners.");
    print!("{}", render::render("review", &review::review(&mut c, std::slice::from_ref(&top))?));
    h(6, "Does it actually work?", "Leave-one-out backtest on the last 60 real commits: hide one file, try to predict it.");
    let pending = render::Pending::show(&sty, "replaying 300 commits in 5 windows…");
    let bt = backtest.join().map_err(|_| anyhow::anyhow!("backtest thread panicked"))??;
    drop(pending);
    print!("{}", render::render("backtest", &bt));
    h(7, "Bi-temporal audit trail", "What did we believe, and when did it change? Superseded lessons are kept, never overwritten.");
    let rows = db::rows(&mut c, "MATCH (n:Lesson)-[:SUPERSEDES]->(o:Lesson) RETURN o.summary AS before, n.summary AS now, n.agent_id AS agent, toString(o.closedAt) AS closedAt ORDER BY closedAt", Default::default())?;
    print!("{}", render::supersessions(&sty, &rows));
    Ok(())
}

/// Files changed in `repo`: a revision range, or the working tree + index vs HEAD.
fn git_changed(repo: &std::path::Path, range: Option<&str>) -> Result<Vec<String>> {
    let mut args = vec!["diff", "-z", "--name-only", "--no-renames"];
    match range {
        Some(r) => args.push(r),
        None => args.push("HEAD"),
    }
    let out = std::process::Command::new("git").arg("-C").arg(repo).args(&args).output()?;
    anyhow::ensure!(out.status.success(), "git diff failed: {}", String::from_utf8_lossy(&out.stderr));
    Ok(String::from_utf8_lossy(&out.stdout).split('\0').filter(|l| !l.is_empty()).map(String::from).collect())
}

/// Claude Code PreToolUse hook body. Returns the JSON to print, or None for "nothing to add".
fn hook(path: &str) -> Result<Option<String>> {
    use std::io::Read;
    let mut input = String::new();
    io::stdin().read_to_string(&mut input)?;
    let ev: Json = serde_json::from_str(&input)?;
    let Some(file) = ev["tool_input"]["file_path"].as_str().or(ev["tool_input"]["path"].as_str()) else { return Ok(None) };
    let database = db::open_read_only(path)?;
    let mut c = database.connect()?;
    // Map the absolute path the agent uses to a stored repo-relative path: the
    // longest stored path that is a suffix of it.
    let norm = file.replace('\\', "/");
    let parts: Vec<&str> = norm.split('/').filter(|p| !p.is_empty()).collect();
    let mut target = None;
    for i in 0..parts.len() {
        let cand = parts[i..].join("/");
        if !db::rows(&mut c, "MATCH (f:File {path: $p}) RETURN f.path AS p", db::params(vec![("p", db::s(cand.as_str()))]))?.is_empty() {
            target = Some(cand);
            break;
        }
    }
    let Some(target) = target else { return Ok(None) };
    let br = queries::blast_radius(&mut c, &target, 2)?;
    let own = db::rows(
        &mut c,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File {path: $p}) WHERE l.closedAt IS NULL RETURN l.severity AS severity, l.slot AS slot, l.summary AS summary",
        db::params(vec![("p", db::s(target.as_str()))]),
    )?;
    let traps: Vec<&Json> = br["hidden_traps"].as_array().into_iter().flatten().take(4).collect();
    let warnings: Vec<&Json> = br["warnings"].as_array().into_iter().flatten().take(4).collect();
    let impacted = br["impacted_files"].as_i64().unwrap_or(0);
    if own.is_empty() && traps.is_empty() && warnings.is_empty() && impacted < 10 {
        return Ok(None);
    }
    let mut ctx = format!("RepoCortex context for {target}: {impacted} files depend on it or change with it.");
    let top: Vec<&str> = br["impact"].as_array().into_iter().flatten().take(5).filter_map(|r| r["file"].as_str()).collect();
    if !top.is_empty() {
        ctx += &format!("\nMost affected: {}.", top.join(", "));
    }
    for l in &own {
        ctx += &format!("\nAgent lesson on this file ({}, {}): {}", l["severity"].as_str().unwrap_or(""), l["slot"].as_str().unwrap_or(""), l["summary"].as_str().unwrap_or(""));
    }
    if !traps.is_empty() {
        ctx += "\nFiles with no import or call link to it that git shows changing together with it (check whether they need the same change):";
        for t in &traps {
            ctx += &format!("\n- {} ({})", t["file"].as_str().unwrap_or(""), t["via"].as_array().and_then(|v| v.last()).and_then(Json::as_str).unwrap_or(""));
        }
    }
    for w in warnings.iter().filter(|w| w["file"].as_str() != Some(target.as_str())) {
        ctx += &format!("\nAgent lesson on impacted file {} ({}): {}", w["file"].as_str().unwrap_or(""), w["severity"].as_str().unwrap_or(""), w["summary"].as_str().unwrap_or(""));
    }
    Ok(Some(serde_json::to_string(&json!({
        "hookSpecificOutput": {"hookEventName": "PreToolUse", "additionalContext": ctx}
    }))?))
}

fn init(repo: &std::path::Path, rel: &str, max_commits: usize, no_config: bool, no_hook: bool) -> Result<()> {
    let sty = render::Style::detect();
    let repo = repo.canonicalize()?;
    anyhow::ensure!(repo.join(".git").exists(), "{} is not the root of a git repository", repo.display());
    let store = repo.join(rel);
    if let Some(dir) = store.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let store_s = store.to_string_lossy().to_string();
    print!("{}", render::title(&sty, "Indexing", &repo.display().to_string()));
    let t = std::time::Instant::now();
    let s = indexer::index_repo(&repo, &store_s, &indexer::IndexOptions { max_commits, fresh: true })?;
    println!(
        "  {} files · {} symbols · {} imports · {} calls · {} commits · {} co-change pairs",
        sty.bold(&s.files.to_string()), sty.bold(&s.symbols.to_string()), sty.bold(&s.imports.to_string()),
        sty.bold(&s.calls.to_string()), sty.bold(&s.commits.to_string()), sty.bold(&s.co_changed.to_string())
    );
    println!(
        "  {}",
        sty.dim(&format!("→ {} ({:.1} MB) in {:.1} s", rel, indexer::file_size(&store_s) as f64 / 1_048_576.0, t.elapsed().as_secs_f64()))
    );
    if !no_config {
        let exe = std::env::current_exe()?.to_string_lossy().to_string();
        let out = repocortex::setup::install(&repo, rel, &exe, true, !no_hook)?;
        for f in out["written"].as_array().into_iter().flatten() {
            println!("  {} {}", sty.green("✓ wrote"), f.as_str().unwrap_or(""));
        }
    }
    let database = db::open_read_only(&store_s)?;
    let mut c = database.connect()?;
    let hot = queries::risk_hotspots(&mut c, 5)?;
    print!("\n{}", render::render("hotspots", &hot));
    print!("{}", render::rule(&sty, "Next", ""));
    println!("  {}  {}", sty.cyan(&format!("repocortex query review --repo . --db {rel}")), sty.dim("# before you commit"));
    println!("  {}", sty.cyan(&format!("repocortex query blast-radius <file> --db {rel}")));
    if !no_config {
        println!("  {}", sty.dim("open Claude Code here: RepoCortex MCP tools are listed; every Edit gets context"));
    }
    println!("  {}", sty.dim(&format!("add {} to .gitignore, or commit it to share the memory with your team", rel.split('/').next().unwrap_or(rel))));
    Ok(())
}
