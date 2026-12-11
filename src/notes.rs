//! Import only reviewer-authored notes from a portable review. Recompute the
//! input graph, vectors, and supersession in Relate. Never execute snapshot
//! contents or trust supplied graph relationships.
use crate::{db, memory, review};
use anyhow::{ensure, Context, Result};
use relate::Connection;
use serde::Deserialize;
use serde_json::{json, Value as Json};
use std::path::Path;

const SLOT: &str = "review.followup";

#[derive(Deserialize)]
struct PortableReview {
    snapshot: review::Snapshot,
    notes: Vec<Note>,
}

#[derive(Deserialize)]
struct Note {
    id: String,
    file: String,
    summary: String,
    severity: String,
    at: String,
}

pub fn apply(conn: &mut Connection, path: &Path) -> Result<Json> {
    let review: PortableReview =
        serde_json::from_reader(std::io::BufReader::new(std::fs::File::open(path)?))
            .context("Expected a browser snapshot saved with reviewer lessons")?;
    ensure!(!review.notes.is_empty(), "No reviewer lessons in snapshot");
    let here = review::Snapshot::new(&review::Corpus::load(conn)?);
    ensure!(here==review.snapshot,"Snapshot and store have different paths, code links or Git history. Open an export of this store.");
    let (written, retries) = db::with_tx_retry(conn, 4, |c| {
        let mut count = 0;
        for n in &review.notes {
            ensure!(
                n.id.starts_with("reviewer-")
                    && n.id.len() <= 80
                    && n.id.len() > 9
                    && n.id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    && !n.summary.trim().is_empty()
                    && n.summary.chars().count() <= 800,
                "Invalid reviewer lesson"
            );
            let existing=db::rows(c,"MATCH (l:Lesson {id:$id})
              RETURN l.file_path=$path AND l.slot=$slot AND l.summary=$summary AND l.severity=$severity
              AND l.recordedAt=datetime($at) AND l.agent_id='browser-reviewer' AS same",
                db::params(vec![("id",db::s(&n.id)),("path",db::s(&n.file)),("slot",db::s(SLOT)),
                    ("summary",db::s(&n.summary)),("severity",db::s(&n.severity)),("at",db::s(&n.at))]))?;
            if let Some(row) = existing.first() {
                ensure!(
                    row["same"] == true,
                    "Conflicting reviewer lesson ID {}",
                    n.id
                );
                continue;
            }
            let newer = db::rows(
                c,
                "MATCH (l:Lesson {slot:$slot})-[:APPLIES_TO]->(:File {path:$file})
                WHERE l.closedAt IS NULL AND l.recordedAt >= datetime($at) RETURN l.id AS id",
                db::params(vec![
                    ("slot", db::s(SLOT)),
                    ("file", db::s(&n.file)),
                    ("at", db::s(&n.at)),
                ]),
            )?;
            ensure!(
                newer.is_empty(),
                "A newer reviewer lesson exists for {}. Reconcile the two reviews first.",
                n.file
            );
            memory::record_in_tx(
                c,
                &memory::LessonInput {
                    agent_id: "browser-reviewer".into(),
                    file_path: n.file.clone(),
                    slot: SLOT.into(),
                    error_type: "invariant".into(),
                    severity: n.severity.clone(),
                    summary: n.summary.clone(),
                    session: Some("review".into()),
                    task: None,
                    symbol: None,
                    at: Some(n.at.clone()),
                    lesson_id: Some(n.id.clone()),
                    episode_id: Some(format!("ep-{}", n.id)),
                },
            )?;
            count += 1;
        }
        Ok(count)
    })?;
    Ok(json!({"written":written,"already_present":review.notes.len()-written,"retries":retries}))
}
