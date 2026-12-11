//! Deterministic agent-memory seed for `data/relate-repo.rl`.
//!
//! Sixteen Episode + Lesson records written by four simulated coding agents
//! over three weeks, anchored to REAL files and symbols of relatedb/relate
//! (high-churn / high-coupling files chosen from the indexed topology). Four
//! lessons are later superseded by newer episodes on the same `(file, slot)`,
//! so the store holds both the active memory and its bi-temporal audit trail.
//!
//! These are demo memories written by RepoCortex, not statements from the
//! Relate maintainers, and are stored with `source: "seed"`; the lessons
//! grounded in Relate's real history come from [`crate::mine`]. Every write
//! goes through `memory::record_with_provenance`, the same transactional
//! path (and supersession) the MCP `record_lesson` tool uses.

use anyhow::Result;
use relate::Connection;
use serde_json::{json, Value as Json};

use crate::db;
use crate::memory::{self, LessonInput};

/// `Lesson.source` of the hand-written demo memories (mined ones are `git-mined`).
pub const SOURCE: &str = "seed";

struct Seed {
    n: u32,
    at: &'static str,
    agent: &'static str,
    file: &'static str,
    symbol: Option<&'static str>,
    slot: &'static str,
    error_type: &'static str,
    severity: &'static str,
    summary: &'static str,
}

const SEEDS: &[Seed] = &[
    Seed { n: 1, at: "2026-11-14T09:14:00Z", agent: "agent-storage", file: "relate/relate-storage/src/wal.rs", symbol: Some("commit_ts_advances"),
        slot: "wal.commit-ordering", error_type: "invariant", severity: "critical",
        summary: "WAL replay requires commit_ts to strictly advance record over record (commit_ts_advances). A segment with a non-advancing commit_ts is rejected, not skipped; never hand-edit or splice WAL segments." },
    Seed { n: 2, at: "2026-12-10T16:20:00Z", agent: "agent-storage", file: "relate/relate/src/commit/group.rs", symbol: Some("try_wal_commit"),
        slot: "commit.ack-durability", error_type: "invariant", severity: "high",
        summary: "Group commit acknowledges a writer only after the batch's WAL append is fsynced; do not hand back the bookmark from try_wal_commit before the sync." },
    Seed { n: 3, at: "2026-11-17T11:02:00Z", agent: "agent-executor", file: "relate/relate/src/connection/txn.rs", symbol: Some("refuse_if_failed"),
        slot: "txn.failed-state", error_type: "api-misuse", severity: "high",
        summary: "After any statement error inside begin(), the transaction is failed: further statements and commit() are refused ('transaction failed; rollback required'). Agents must rollback() and replay the whole transaction, not retry the single statement." },
    Seed { n: 4, at: "2026-11-18T10:30:00Z", agent: "agent-reviewer", file: "relate/relate-storage/src/vfs/bundle.rs", symbol: None,
        slot: "bundle.concurrency", error_type: "concurrency", severity: "medium",
        summary: "A .rl bundle behaves like a directory store: one writer plus any number of read-only readers can share it." },
    Seed { n: 5, at: "2026-11-19T13:20:00Z", agent: "agent-executor", file: "relate/relate-error/src/classification.rs", symbol: Some("error_info"),
        slot: "errors.retryable", error_type: "api-misuse", severity: "high",
        summary: "Retry loops must key on error_info(e).retryable (write-write Conflict, retryable caps), never on message text. Located errors are peeled first, so a wrapped Conflict is still retryable." },
    Seed { n: 6, at: "2026-11-20T16:45:00Z", agent: "agent-reviewer", file: "relate/relate-core/src/error.rs", symbol: None,
        slot: "errors.variant-triad", error_type: "hidden-coupling", severity: "high",
        summary: "Adding an Error variant is a three-file change: relate-core error.rs, relate-error classification.rs (Neo4j code, GQLSTATUS, retryable) and relate-cli errors.rs (exit codes). git co-change confidence 0.67 with no IMPORTS edge between core and the CLI file." },
    Seed { n: 7, at: "2026-11-21T09:05:00Z", agent: "agent-storage", file: "relate/relate-storage/src/codec/parquet/wide.rs", symbol: Some("decide_columns"),
        slot: "parquet.vector-columns", error_type: "perf", severity: "medium",
        summary: "Store embeddings as plain float lists; the Parquet codec compresses them well enough." },
    Seed { n: 8, at: "2026-11-23T14:12:00Z", agent: "agent-storage", file: "relate/relate/src/checkpoint.rs", symbol: Some("checkpoint_with"),
        slot: "checkpoint.compaction", error_type: "ops", severity: "medium",
        summary: "To shrink a .rl store, delete the closed WAL segments after a checkpoint." },
    Seed { n: 9, at: "2026-11-24T10:00:00Z", agent: "agent-wasm", file: "surfaces/relate-wasm/src/bindings.rs", symbol: Some("open"),
        slot: "wasm.opfs-worker", error_type: "platform", severity: "high",
        summary: "opfs:// stores only open inside a dedicated worker (FileSystemSyncAccessHandle). On the page thread use new RelateDb() in-memory and hydrate it from a JSON seed." },
    Seed { n: 10, at: "2026-11-25T17:30:00Z", agent: "agent-wasm", file: "surfaces/relate-wasm/src/lib.rs", symbol: None,
        slot: "wasm.trap-recovery", error_type: "crash", severity: "critical",
        summary: "A Rust panic or stack overflow traps the wasm module (panic = abort). After isWasmTrap(err) the RelateDb instance is dead: recreate it (new worker or reload); never retry on the same handle." },
    Seed { n: 11, at: "2026-11-26T12:25:00Z", agent: "agent-executor", file: "relate/relate-executor/src/procedure_registry/signatures.rs", symbol: None,
        slot: "procedures.signature-sync", error_type: "hidden-coupling", severity: "medium",
        summary: "Procedure signatures here and the executable rows in exec/procedure_rows/mod.rs (executable_signature) change together: 5 shared commits, confidence 0.62, no import edge. Update both or the procedure fails at call time." },
    Seed { n: 12, at: "2026-11-30T16:00:00Z", agent: "agent-executor", file: "relate/relate-model/src/plan_wire.rs", symbol: Some("plan_node_wire"),
        slot: "plan.wire-format", error_type: "regression", severity: "high",
        summary: "The EXPLAIN/PROFILE plan wire form is produced in relate/src/plan_node (PlanNode::to_value) but decoded here and keyed in plan_keys.rs. plan_node/mod.rs imports neither, yet 13 commits had to change both. Adding a plan field or metric? Update plan_keys + this decoder in the same change, or clients silently drop it." },
    Seed { n: 13, at: "2026-11-28T08:40:00Z", agent: "agent-reviewer", file: "relate/relate-storage/src/vfs/bundle.rs", symbol: None,
        slot: "bundle.concurrency", error_type: "concurrency", severity: "high",
        summary: "CORRECTION: a .rl bundle admits ONE process at a time. A read-only open beside a live writer fails 'storage locked' (read-only openers can share with each other). Use a directory store when a reader must run beside a long-lived writer." },
    Seed { n: 14, at: "2026-12-10T17:40:00Z", agent: "agent-storage", file: "relate/relate/src/commit/group.rs", symbol: Some("try_wal_commit"),
        slot: "commit.ack-durability", error_type: "invariant", severity: "high",
        summary: "REFINED: ack-after-fsync holds only for DurabilityMode::Full (the default). EverySecond acknowledges after in-memory apply and may lose ~1s on crash; Snapshot may lose everything since the last checkpoint. Tests asserting durability must pin the mode." },
    Seed { n: 15, at: "2026-12-03T11:35:00Z", agent: "agent-storage", file: "relate/relate-storage/src/codec/parquet/wide.rs", symbol: Some("decide_columns"),
        slot: "parquet.vector-columns", error_type: "perf", severity: "high",
        summary: "CORRECTION: plain float lists cost ~48 bytes per coordinate resident. Declare vector(..., 256, FLOAT32) so decide_columns promotes the key to a typed FixedSizeList column; never mix lists and vectors under one key." },
    Seed { n: 16, at: "2026-12-10T12:05:00Z", agent: "agent-storage", file: "relate/relate/src/checkpoint.rs", symbol: Some("checkpoint_with"),
        slot: "checkpoint.compaction", error_type: "ops", severity: "high",
        summary: "CORRECTION: never hand-delete WAL segments; checkpoint publication owns recycling. To compact a .rl, use Database::clone / `relate clone` (snapshot + empty WAL): RepoCortex's index shrank from 96 MB to 22 MB this way." },
];

pub fn seed(conn: &mut Connection) -> Result<Json> {
    let existing = db::scalar_i64(conn, "MATCH (l:Lesson) WHERE l.id STARTS WITH 'seed-' RETURN count(l)")?;
    if existing > 0 {
        // stores seeded before lessons carried a `source` get it backfilled
        conn.query("MATCH (l:Lesson) WHERE l.id STARTS WITH 'seed-' AND (l.source IS NULL OR l.source <> 'seed') SET l.source = 'seed'")?;
        return Ok(json!({"status": "already seeded", "seed_lessons": existing}));
    }
    let mut written = Vec::new();
    for sd in SEEDS {
        let input = LessonInput {
            agent_id: sd.agent.into(),
            file_path: sd.file.into(),
            slot: sd.slot.into(),
            error_type: sd.error_type.into(),
            severity: sd.severity.into(),
            summary: sd.summary.into(),
            session: Some(format!("{}-{}", sd.agent, &sd.at[..10])),
            task: Some(format!("{} ({})", sd.slot, sd.file.rsplit('/').next().unwrap_or(sd.file))),
            at: Some(sd.at.into()),
            lesson_id: Some(format!("seed-lesson-{:02}", sd.n)),
            episode_id: Some(format!("seed-episode-{:02}", sd.n)),
            symbol: sd.symbol.map(String::from),
        };
        let prov = memory::Provenance { source: SOURCE.into(), ..Default::default() };
        let r = memory::record_with_provenance(conn, &input, &prov)?;
        written.push(json!({"lesson": r.lesson_id, "file": sd.file, "slot": sd.slot, "supersedes": r.superseded}));
    }
    let active = db::scalar_i64(conn, "MATCH (l:Lesson) WHERE l.closedAt IS NULL RETURN count(l)")?;
    let superseded = db::scalar_i64(conn, "MATCH (:Lesson)-[r:SUPERSEDES]->(:Lesson) RETURN count(r)")?;
    Ok(json!({"status": "seeded", "lessons": written.len(), "active": active, "superseded": superseded, "records": written}))
}
