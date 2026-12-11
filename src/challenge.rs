//! Differential test adequacy for real changes. Only the explicit CLI executes
//! a command. A fresh clone isolates each observation from build artifacts.
use crate::{
    db,
    history::{diff, git, resolve, Sandbox},
    indexer::parse::language_of,
    review::{
        failure::{parse, Run, Status},
        is_test_path,
    },
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value as Json};
use std::{
    collections::BTreeMap,
    io::Read,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

const MAX_FILES: usize = 12;
const QUERY: &str = include_str!("../web/src/challenge.cypher");

fn measure(
    root: &Path,
    base: &str,
    head: &str,
    file: Option<&str>,
    timeout: u64,
    argv: &[String],
) -> Result<Run> {
    let sandbox = Sandbox::new(root)?;
    let tree = &sandbox.tree;
    git(tree, &["checkout", "--quiet", "--detach", head])?;
    if let Some(path) = file {
        git(
            tree,
            &[
                "--literal-pathspecs",
                "restore",
                "--source",
                base,
                "--staged",
                "--worktree",
                "--",
                path,
            ],
        )?;
    }
    let temp = tempfile::tempdir()?;
    let xml = temp.path().join("result.xml");
    let mut cmd = Command::new(&argv[0]);
    cmd.args(
        argv[1..]
            .iter()
            .map(|a| a.replace("{junit}", &xml.to_string_lossy())),
    )
    .env("REPOCORTEX_JUNIT", &xml)
    .current_dir(tree)
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let start = Instant::now();
    let mut child = cmd.spawn().context("Cannot start test command")?;
    let code = loop {
        if let Some(status) = child.try_wait()? {
            break status.code();
        }
        if start.elapsed() >= Duration::from_secs(timeout) {
            #[cfg(unix)]
            let _ = Command::new("/bin/kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status();
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("Test command timed out");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut text = String::new();
    std::fs::File::open(&xml)
        .context("Missing JUnit output. Write to {junit}")?
        .take(8 * 1024 * 1024 + 1)
        .read_to_string(&mut text)?;
    let run = parse(None, &text).map_err(anyhow::Error::msg)?;
    let failed = run.values().any(|(_, s)| *s == Status::Fail);
    ensure!(
        code == Some(i32::from(failed)),
        "Exit status disagrees with JUnit or is outside 0/1"
    );
    Ok(run)
}

fn comparable(base: &Run, run: &Run) -> Result<Vec<usize>> {
    ensure!(base.keys().eq(run.keys()), "Test identities changed");
    let mut ids = vec![];
    let mut next = 0;
    for ((_, before), (_, after)) in base.values().zip(run.values()) {
        ensure!(
            (*before == Status::Skip) == (*after == Status::Skip),
            "Skipped tests changed"
        );
        if *before != Status::Skip {
            if *after == Status::Fail {
                ids.push(next);
            }
            next += 1;
        }
    }
    Ok(ids)
}

// At most 2^12 states. Equivalent detection masks need just one representative.
// Iterating states backwards prevents spending a test twice.
fn smallest(masks: BTreeMap<usize, usize>) -> Vec<usize> {
    let all = masks.values().fold(0, |a, b| a | b);
    let mut best = vec![None; all + 1];
    best[0] = Some(Vec::<usize>::new());
    let mut seen = std::collections::HashSet::new();
    for (id, mask) in masks {
        if !seen.insert(mask) {
            continue;
        }
        for prev in (0..=all).rev() {
            let next = prev | mask;
            if next == prev {
                continue;
            }
            if let Some(prior) = &best[prev] {
                if best[next]
                    .as_ref()
                    .is_none_or(|v| v.len() > prior.len() + 1)
                {
                    let mut selected = prior.clone();
                    selected.push(id);
                    best[next] = Some(selected);
                }
            }
        }
    }
    best.pop().unwrap().unwrap()
}

fn witnesses(files: &[String], experiments: &[Json], n: usize) -> Result<Vec<usize>> {
    let dir = tempfile::tempdir()?;
    let database = db::open(&dir.path().join("challenge.rl").to_string_lossy())?;
    let mut c = database.connect()?;
    for row in experiments {
        db::rows(
            &mut c,
            "CREATE (o:Omission {status:$status})-[:REVERTS]->(:File {path:$file})",
            db::params(vec![
                ("status", db::s(row["status"].as_str().unwrap())),
                ("file", db::s(row["file"].as_str().unwrap())),
            ]),
        )?;
    }
    // Create each test once, then fan out to the rollbacks it detected.
    let mut detected = BTreeMap::<usize, Vec<relate::Value>>::new();
    for row in experiments {
        for id in row["failed"].as_array().unwrap() {
            detected
                .entry(id.as_u64().unwrap() as usize)
                .or_default()
                .push(db::s(row["file"].as_str().unwrap()));
        }
    }
    let rows = detected
        .into_iter()
        .map(|(id, paths)| db::map(vec![("id", db::i(id as i64)), ("paths", db::list(paths))]))
        .collect();
    db::rows(&mut c,"UNWIND $rows AS r CREATE (t:Check {id:r.id}) WITH t,r UNWIND r.paths AS path MATCH (o:Omission)-[:REVERTS]->(f:File {path:path}) CREATE (t)-[:DETECTS]->(o)",db::params(vec![("rows",db::list(rows))]))?;
    let active = db::list((0..n as i64).map(db::i).collect());
    let mut masks = BTreeMap::new();
    for row in db::rows(&mut c, QUERY, db::params(vec![("active", active)]))? {
        let index = files
            .iter()
            .position(|p| row["file"] == *p)
            .context("Unmapped omission")?;
        *masks
            .entry(row["id"].as_u64().context("Missing check id")? as usize)
            .or_default() |= 1 << index;
    }
    let expected = experiments
        .iter()
        .map(|e| e["failed"].as_array().unwrap().len())
        .sum::<usize>();
    ensure!(
        masks
            .values()
            .map(|v: &usize| v.count_ones() as usize)
            .sum::<usize>()
            == expected,
        "Incomplete detection graph"
    );
    Ok(smallest(masks))
}

pub fn run(
    root: &Path,
    base: &str,
    head: &str,
    requested: &[String],
    timeout: u64,
    argv: &[String],
) -> Result<Json> {
    ensure!(
        timeout > 0 && !argv.is_empty(),
        "Specify a test command and positive timeout"
    );
    let head = resolve(root, head)?;
    let base = git(root, &["merge-base", &resolve(root, base)?, &head])?
        .trim()
        .to_owned();
    let files: Vec<_> = diff(root, &base, &head)?
        .into_iter()
        .filter(|f| {
            !is_test_path(f)
                && !f.starts_with("test/")
                && !f.starts_with("__tests__/")
                && language_of(f).is_some()
                && (requested.is_empty() || requested.contains(f))
        })
        .collect();
    ensure!(
        requested.iter().all(|p| files.contains(p)),
        "--file must name a changed, supported source path"
    );
    ensure!(
        !files.is_empty() && files.len() <= MAX_FILES,
        "Found {} candidates. Select 1–12 source files with --file",
        files.len()
    );
    let check = |file| measure(root, &base, &head, file, timeout, argv);
    eprintln!("Checking the complete change twice");
    let baseline = check(None)?;
    ensure!(
        !baseline.values().any(|(_, s)| *s == Status::Fail),
        "Full change fails tests"
    );
    let tests: Vec<_> = baseline
        .iter()
        .filter_map(|(k, (_, s))| (*s == Status::Pass).then_some(k))
        .collect();
    ensure!(
        !tests.is_empty() && tests.len() <= 10000,
        "Require 1–10,000 passing checks"
    );
    ensure!(baseline == check(None)?, "Unstable full change");
    let mut experiments = vec![];
    for file in &files {
        eprintln!("Reverting {file} in fresh clones");
        let attempt = || comparable(&baseline, &check(Some(file))?);
        let outcome = (|| -> Result<_> {
            let failed = attempt()?;
            ensure!(failed == attempt()?, "Results changed on repeat");
            Ok(failed)
        })();
        experiments.push(match outcome {
            Ok(ids)=>json!({"file":file,"status":if ids.is_empty(){"survived"}else{"caught"},"failed":ids}),
            Err(e)=>json!({"file":file,"status":"inconclusive","reason":e.to_string(),"failed":[]}),
        });
    }
    let minimum = witnesses(&files, &experiments, tests.len())?;
    let caught = experiments
        .iter()
        .filter(|e| e["status"] == "caught")
        .count();
    Ok(
        json!({"format":"repocortex.challenge.v1","head":head,"base":base,"tests":tests,"skipped":baseline.len()-tests.len(),
        "experiments":experiments,"caught":caught,"minimum":minimum}),
    )
}

/// File-scoped evidence for future reviews. A new observation for the same
/// suite and revision supersedes its earlier result. Unknowns never erase one.
pub fn remember(path: &str, suite: &str, report: &Json) -> Result<usize> {
    use crate::memory::{self, LessonInput, Provenance};
    ensure!(Path::new(path).is_file(), "Select an existing .rl index");
    ensure!(
        !suite.is_empty()
            && suite.len() <= 64
            && suite
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)),
        "Use a short suite name, e.g. unit-tests"
    );
    let head = report["head"].as_str().context("Missing head")?;
    let base = report["base"].as_str().context("Missing base")?;
    let tests = report["tests"].as_array().context("Missing tests")?;
    let rows = report["experiments"]
        .as_array()
        .context("Missing rollbacks")?;
    let store = db::open(path)?;
    let mut conn = store.connect()?;
    let (saved, _) = db::with_tx_retry(&mut conn, 4, |c| {
        let mut saved = 0;
        for row in rows {
            if row["status"] == "inconclusive" {
                continue;
            }
            let file = row["file"].as_str().context("Missing file")?;
            let matched=db::rows(c,"MATCH (c:Commit {sha:$head})-[:MODIFIED]->(f:File {path:$file}) RETURN f.path AS file",
                db::params(vec![("head",db::s(head)),("file",db::s(file))]))?;
            ensure!(
                !matched.is_empty(),
                "Index must contain {head} and its change to {file}. No evidence saved."
            );
            let failed = row["failed"].as_array().context("Missing outcomes")?;
            let witness = report["minimum"]
                .as_array()
                .context("Missing test set")?
                .iter()
                .find(|i| failed.contains(i));
            let (summary, kind, severity) = if let Some(id) = witness {
                let test = tests
                    .get(id.as_u64().context("Invalid check")? as usize)
                    .context("Unknown test")?;
                let name = test[3]
                    .as_str()
                    .context("Invalid name")?
                    .chars()
                    .take(160)
                    .collect::<String>();
                (format!("{suite} at {head:.8}: {name} caught a rollback of {file} twice. Recheck this behavior when editing the file."),"caught","low")
            } else {
                ensure!(failed.is_empty(), "Missing witness");
                (format!("{suite} at {head:.8}: all {} selected tests passed twice with the change to {file} missing. Check whether a regression test is needed.",tests.len()),"survived","medium")
            };
            let input = LessonInput {
                agent_id: "repocortex".into(),
                file_path: file.into(),
                slot: format!("challenge/{suite}/{head}"),
                error_type: "test-sensitivity".into(),
                severity: severity.into(),
                summary,
                task: Some("Test lab".into()),
                session: Some(suite.into()),
                at: None,
                lesson_id: None,
                episode_id: None,
                symbol: None,
            };
            let prov = Provenance {
                source: "challenge".into(),
                kind: Some(kind.into()),
                commits: vec![base.into(), head.into()],
                evidence: Some(format!(
                    "{} of {} checks failed on both rollbacks",
                    failed.len(),
                    tests.len()
                )),
                ..Default::default()
            };
            let rec = memory::record_with_provenance_in_tx(c, &input, &prov)?;
            db::rows(
                c,
                "MATCH (l:Lesson {id:$id}), (c:Commit {sha:$sha}) CREATE (l)-[:OBSERVED_AT]->(c)",
                db::params(vec![("id", db::s(&rec.lesson_id)), ("sha", db::s(head))]),
            )?;
            // A JUnit name is useful even when the producer omitted the file
            // attribute. Link a test file only on an exact indexed path.
            if let Some(id) = witness {
                let test = &tests[id.as_u64().context("Invalid check")? as usize];
                let file = test[0].as_str().unwrap_or("").trim_start_matches("./");
                let name: String = test[3].as_str().unwrap_or("").chars().take(160).collect();
                db::rows(c, "MATCH (l:Lesson {id:$id}) SET l.checkName=$name WITH l
                    MATCH (t:File {path:$file}) CREATE (l)-[:DERIVED_FROM]->(t)",
                    db::params(vec![("id",db::s(&rec.lesson_id)),("name",db::s(name)),("file",db::s(file))]))?;
            }
            saved += 1;
        }
        Ok(saved)
    })?;
    store.checkpoint()?;
    Ok(saved)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_even_when_greedy_would_need_three() {
        let masks = BTreeMap::from([(0, 0b001111), (1, 0b010011), (2, 0b101100), (3, 0b010011)]);
        assert_eq!(smallest(masks), vec![1, 2]);
        assert!(smallest(BTreeMap::new()).is_empty());
    }
    #[test]
    fn missing_skipped_and_error_are_not_detections() {
        let read = |rows: &str| parse(None, &format!("<testsuite>{rows}</testsuite>"));
        let base = read("<testcase name='a'/><testcase name='b'/>").unwrap();
        assert!(comparable(&base, &read("<testcase name='a'/>").unwrap()).is_err());
        assert!(comparable(
            &base,
            &read("<testcase name='a'/><testcase name='b'><skipped/></testcase>").unwrap()
        )
        .is_err());
        assert!(read("<testcase name='a'><error/></testcase>").is_err());
        assert!(parse(
            None,
            "<testsuite tests='2'><testcase name='a'/></testsuite>"
        )
        .is_err());
        assert!(read("<testcase name='a'/><testcase name='a'/>").is_err());
        assert_eq!(
            comparable(
                &base,
                &read("<testcase name='b'><failure/></testcase><testcase name='a'/>").unwrap()
            )
            .unwrap(),
            vec![1]
        );
    }
}
