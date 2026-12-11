//! Bring an explicitly supplied differential-test receipt into agent memory.
//! This path never loads the JS module or executes the generated tests.
use crate::{
    db::{self, params, s},
    memory::{record_with_provenance_in_tx, LessonInput, Provenance},
};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path};

#[derive(Deserialize)]
struct Report {
    format: String,
    base: String,
    head: String,
    module: String,
    tests: String,
    export: String,
    cases: Vec<Case>,
}
#[derive(Deserialize)]
struct Case {
    input: String,
    before: Value,
    after: Value,
    from: Seed,
    to: Seed,
}
#[derive(Deserialize)]
struct Seed {
    line: u32,
    value: String,
}

pub fn remember(db_path: &str, path: &Path) -> Result<Value> {
    ensure!(Path::new(db_path).is_file(), "Select an existing .rl index");
    ensure!(
        path.metadata()?.len() <= 1024 * 1024,
        "Expected a report under 1 MiB"
    );
    let report: Report = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!(
        report.format == "repocortex.witness.v1" && report.cases.len() <= 8,
        "Unknown witness report"
    );
    for sha in [&report.head, &report.base] {
        ensure!(
            matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()),
            "Expected a full Git SHA"
        );
    }
    ensure!(
        report.base != report.head,
        "Expected two different revisions"
    );
    ensure!(
        !report.export.is_empty() && report.export.len() <= 128,
        "Invalid export"
    );
    let mut seen = HashSet::new();
    for case in &report.cases {
        let mut chars = case.input.chars();
        let a = chars.next().context("Empty input")?;
        let b = chars.next().context("Missing second character")?;
        ensure!(
            chars.next().is_none()
                && case.from.value.contains(a)
                && case.to.value.contains(b)
                && case.from.line > 0
                && case.to.line > 0
                && seen.insert(&case.input),
            "Invalid or duplicate generated input"
        );
        ensure!(
            case.before != case.after
                && [&case.before, &case.after]
                    .iter()
                    .all(|v| !v.is_object() && !v.is_array() && v.to_string().len() <= 16384),
            "Expected different primitive results"
        );
    }
    let store = db::open(db_path)?;
    let mut conn = store.connect()?;
    let (ids, _) = db::with_tx_retry(&mut conn, 4, |c| {
        let mut ids = vec![];
        for case in &report.cases {
            let summary=format!("Review the output for {} in export {}. It changed between {:.8} and {:.8}. Check the intended behavior against {} lines {} and {}.",
                json!(case.input),json!(report.export),report.base,report.head,report.tests,case.from.line,case.to.line);
            let input = LessonInput {
                agent_id: "repocortex".into(),
                file_path: report.module.clone(),
                slot: format!(
                    "witness/{}",
                    json!([report.head, report.export, case.input])
                ),
                error_type: "output-change".into(),
                severity: "medium".into(),
                summary,
                task: Some("Generated regression test".into()),
                session: None,
                at: None,
                lesson_id: None,
                episode_id: None,
                symbol: None,
            };
            let prov = Provenance {
                source: "witness".into(),
                kind: Some("output-change".into()),
                commits: vec![report.base.clone(), report.head.clone()],
                evidence: Some(
                    json!({"input":case.input,"before":case.before,"after":case.after}).to_string(),
                ),
                ..Default::default()
            };
            let rec = record_with_provenance_in_tx(c, &input, &prov)?;
            let links = db::rows(
                c,
                "MATCH (l:Lesson {id:$id}), (t:File {path:$file}), (h:Commit {sha:$head})
               CREATE (l)-[:OBSERVED_AT]->(h)
               CREATE (l)-[:DERIVED_FROM {firstLine:$first,secondLine:$second}]->(t)
               RETURN l.id AS id",
                params(vec![
                    ("id", s(&rec.lesson_id)),
                    ("file", s(&report.tests)),
                    ("head", s(&report.head)),
                    ("first", db::i(case.from.line.into())),
                    ("second", db::i(case.to.line.into())),
                ]),
            )?;
            ensure!(
                links.len() == 1,
                "The report head and test file must be in this index. No observations saved."
            );
            ids.push(rec.lesson_id);
        }
        Ok(ids)
    })?;
    store.checkpoint()?;
    Ok(json!({"recorded":ids.len(),"lessons":ids}))
}
