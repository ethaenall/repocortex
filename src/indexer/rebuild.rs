//! Stage a replacement bundle alongside the live store. A parse, migration,
//! mining or checkpoint failure must never destroy the previous graph.
use super::{build, IndexOptions, IndexSummary};
use crate::db::{self, list, map};
use anyhow::{ensure, Context, Result};
use relate::{Connection, Value};
use std::{fs, path::Path, time::Instant};

pub(super) fn rebuild(
    repo: &Path,
    path: &str,
    opts: &IndexOptions,
    mine: bool,
) -> Result<IndexSummary> {
    let start = Instant::now();
    let dest = Path::new(path);
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    ensure!(
        !dest.is_symlink(),
        "Use the real store path instead of a symlink"
    );
    let stage = tempfile::Builder::new()
        .prefix(".repocortex-")
        .tempdir_in(parent)?;
    let file = stage.path().join("next.rl");
    let next = file.to_str().context("invalid store path")?;
    // Take the exclusive Relate lease through publication. In particular,
    // never copy a stale snapshot over a concurrent record_lesson.
    let previous = if dest.try_exists()? {
        ensure!(
            dest.is_file() && path.ends_with(".rl"),
            "Expected a RepoCortex .rl file"
        );
        Some(db::open(path).context("Close any running MCP server before refreshing the index")?)
    } else {
        None
    };
    let old = previous.as_ref().map(|db| db.connect()).transpose()?;
    let mut result = build(repo, next, opts, old, mine)?;
    if previous.is_some() {
        fs::set_permissions(&file, fs::metadata(dest)?.permissions())?;
        fs::rename(&file, dest)?;
    } else {
        // A simultaneous first init must not overwrite another successful one.
        fs::hard_link(&file, dest)?;
    }
    result.elapsed_ms = start.elapsed().as_millis();
    Ok(result)
}

// Keep typed values (especially Temporal and FLOAT32 vectors) throughout.
// Deserializing via JSON loses type information and rounds coordinates.
fn transfer(old: &mut Connection, new: &mut Connection, read: &str, write: &str) -> Result<usize> {
    let data = old
        .query(read)
        .with_context(|| format!("Reading memory: {read}"))?;
    for batch in data.rows.chunks(512) {
        let rows = batch
            .iter()
            .map(|row| {
                map(data
                    .header
                    .columns
                    .iter()
                    .zip(row)
                    .map(|(key, v)| (key.as_str(), v.clone()))
                    .collect())
            })
            .collect::<Vec<Value>>();
        new.query_with_params(
            &format!("UNWIND $rows AS r {write}"),
            db::params(vec![("rows", list(rows))]),
        )
        .with_context(|| format!("Restoring memory: {write}"))?;
    }
    Ok(data.rows.len())
}

pub(super) fn restore(mut old: Connection, new: &mut Connection) -> Result<usize> {
    let stats = db::stats(&mut old)?;
    for label in stats["labels"].as_array().unwrap() {
        ensure!(
            matches!(
                label["label"].as_str(),
                Some("File" | "Symbol" | "Commit" | "Author" | "Lesson" | "Episode")
            ),
            "Unrecognized graph label {}. Choose a new --db path to keep this store intact.",
            label["label"]
        );
    }
    new.begin()?;
    transfer(&mut old, new,
        "MATCH (e:Episode) WHERE NOT (e.id STARTS WITH 'seed-episode-') RETURN properties(e) AS props",
        "CREATE (e:Episode) SET e += r.props")?;
    let n = transfer(&mut old, new,
        "MATCH (l:Lesson) WHERE coalesce(l.source,'agent') <> 'seed' AND NOT (l.id STARTS WITH 'seed-lesson-')
         RETURN properties(l) AS props",
        "CREATE (l:Lesson) SET l += r.props")?;
    for (label, edge) in [("Episode", "FROM"), ("Lesson", "SUPERSEDES")] {
        transfer(
            &mut old,
            new,
            &format!("MATCH (l:Lesson)-[:{edge}]->(t:{label}) RETURN l.id AS src,t.id AS dst"),
            &format!(
                "MATCH (l:Lesson {{id:r.src}}),(t:{label} {{id:r.dst}}) CREATE (l)-[:{edge}]->(t)"
            ),
        )?;
    }
    // Store durable attachment keys. If a file disappears or an observed
    // commit ages out of the index, we can still relink it on a later build.
    transfer(&mut old,new,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(s:Symbol) RETURN l.id AS id,s.name AS name,s.container AS owner,s.kind AS kind",
        "MATCH (l:Lesson {id:r.id}) SET l.rcSymbol=r.name,l.rcOwner=r.owner,l.rcKind=r.kind")?;
    transfer(
        &mut old,
        new,
        "MATCH (l:Lesson)-[:OBSERVED_AT]->(c:Commit) RETURN l.id AS id,c.sha AS sha",
        "MATCH (l:Lesson {id:r.id}) SET l.rcObserved=r.sha",
    )?;
    transfer(&mut old,new,
        "MATCH (l:Lesson)-[d:DERIVED_FROM]->(t:File) RETURN l.id AS id,t.path AS path,d.firstLine AS a,d.secondLine AS b",
        "MATCH (l:Lesson {id:r.id}) SET l.rcTest=r.path,l.rcFirst=r.a,l.rcSecond=r.b")?;
    for q in [
        "MATCH (l:Lesson) MATCH (f:File {path:l.file_path}) CREATE (l)-[:APPLIES_TO]->(f)",
        "MATCH (e:Episode)<-[:FROM]-(l:Lesson)-[:APPLIES_TO]->(f:File) CREATE (e)-[:TOUCHED]->(f)",
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File)-[:CONTAINS]->(s:Symbol)
         WHERE s.name=l.rcSymbol AND s.kind=l.rcKind AND coalesce(s.container,'')=coalesce(l.rcOwner,'')
         WITH l,s ORDER BY s.line WITH l,head(collect(s)) AS sym CREATE (l)-[:APPLIES_TO]->(sym)",
        "MATCH (l:Lesson) WHERE l.rcObserved IS NOT NULL MATCH (c:Commit {sha:l.rcObserved}) CREATE (l)-[:OBSERVED_AT]->(c)",
        "MATCH (l:Lesson) WHERE l.rcTest IS NOT NULL MATCH (t:File {path:l.rcTest})
         CREATE (l)-[:DERIVED_FROM {firstLine:l.rcFirst,secondLine:l.rcSecond}]->(t)",
    ] { new.query(q).with_context(||format!("Reattaching memory: {q}"))?; }
    ensure!(
        db::scalar_i64(new, "MATCH (l:Lesson) RETURN count(l)")? == n as i64,
        "Lesson count changed during refresh"
    );
    new.commit()?;
    Ok(n)
}
