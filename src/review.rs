//! Change-set review and an honest backtest of co-change prediction.
//!
//! `review` answers the question a reviewer (or an agent before it commits)
//! actually has: *given the files I touched, what did I forget?* It looks for
//! co-change partners of the change set that are not in it, separates the ones
//! a static import/call link explains from the hidden ones, and attaches every
//! active agent warning on the change set or its partners.
//!
//! `backtest` measures how often that works on real history, without peeking:
//! for each of the last N commits it rebuilds co-change statistics from the
//! commits *before* it, hides one file of the commit, and checks whether the
//! hidden file comes back in the top-k suggestions from the rest.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use anyhow::Result;
use relate::Connection;
use serde_json::{json, Value as Json};

use crate::db::{self, list, params, s};
use crate::indexer::git::MAX_FILES_PER_COMMIT;

fn paths(v: &[String]) -> relate::Value {
    list(v.iter().map(|p| s(p.as_str())).collect())
}

/// Review a change set (repo-relative paths, as stored on `File.path`).
pub fn review(conn: &mut Connection, files: &[String]) -> Result<Json> {
    let t = Instant::now();
    let known: Vec<String> = db::rows(conn, "MATCH (f:File) WHERE f.path IN $s RETURN f.path AS p ORDER BY p", params(vec![("s", paths(files))]))?
        .into_iter()
        .filter_map(|r| r["p"].as_str().map(String::from))
        .collect();
    let unknown: Vec<&String> = files.iter().filter(|f| !known.contains(f)).collect();
    let p = || params(vec![("s", paths(&known))]);

    let partners = db::rows(
        conn,
        "MATCH (f:File)-[r:CO_CHANGED_WITH]-(o:File) WHERE f.path IN $s AND NOT o.path IN $s \
         WITH o, sum(r.confidence) AS score, max(r.count) AS commits, collect(f.path) AS with_files \
         RETURN o.path AS file, score, commits, with_files, \
                COUNT { (o)-[:IMPORTS]-(x:File) WHERE x.path IN $s } AS import_links, \
                COUNT { (o)-[:CONTAINS]->(:Symbol)-[:CALLS]-(:Symbol)<-[:CONTAINS]-(x:File) WHERE x.path IN $s } AS call_links \
         ORDER BY score DESC, commits DESC, file LIMIT 25",
        p(),
    )?;
    let mut missing = Vec::new();
    for mut r in partners {
        let hidden = r["import_links"].as_i64() == Some(0) && r["call_links"].as_i64() == Some(0);
        r["hidden"] = json!(hidden);
        r["score"] = json!((r["score"].as_f64().unwrap_or(0.0) * 100.0).round() / 100.0);
        missing.push(r);
    }
    let mut watch: Vec<String> = known.clone();
    watch.extend(missing.iter().filter_map(|r| r["file"].as_str().map(String::from)));
    let warnings = db::rows(
        conn,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File) WHERE f.path IN $w AND l.closedAt IS NULL \
         RETURN f.path AS file, l.slot AS slot, l.severity AS severity, l.summary AS summary, \
                f.path IN $s AS in_change \
         ORDER BY CASE l.severity WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END, file",
        params(vec![("w", paths(&watch)), ("s", paths(&known))]),
    )?;
    let dependents = db::rows(
        conn,
        "MATCH (d:File)-[:IMPORTS]->(f:File) WHERE f.path IN $s AND NOT d.path IN $s RETURN count(DISTINCT d) AS n",
        p(),
    )?
    .first()
    .and_then(|r| r["n"].as_i64())
    .unwrap_or(0);
    let hidden = missing.iter().filter(|r| r["hidden"] == json!(true) && r["score"].as_f64().unwrap_or(0.0) >= 0.4).count();
    let strong = missing.iter().filter(|r| r["score"].as_f64().unwrap_or(0.0) >= 0.5).count();
    let critical = warnings.iter().filter(|w| matches!(w["severity"].as_str(), Some("critical" | "high"))).count();
    let verdict = if hidden > 0 || critical > 0 {
        "REVIEW"
    } else if strong > 0 {
        "CHECK"
    } else {
        "OK"
    };
    Ok(json!({
        "files": known,
        "unknown_files": unknown,
        "verdict": verdict,
        "direct_dependents": dependents,
        "likely_missing": missing,
        "hidden_missing": hidden,
        "warnings": warnings,
        "compute_ms": (t.elapsed().as_secs_f64() * 1e5).round() / 100.0,
    }))
}

/// Leave-one-out backtest of "what did I forget?" over the last `n_test` commits.
/// Ranking used by the backtest: `CO_WEIGHT * Σ co-change confidence + Σ import links`
/// over the files still in the commit, with any earlier co-change counted (the
/// shallow 250-commit history makes `count >= 2` too sparse). Both choices were
/// picked on the 60 commits *before* the reported window (`--skip 60`), then frozen.
pub const CO_WEIGHT: f64 = 4.0;
pub const MIN_PAIR_COUNT: usize = 1;

pub fn backtest(conn: &mut Connection, n_test: usize, k: usize, skip: usize) -> Result<Json> {
    let t = Instant::now();
    let mut commits: Vec<(String, String, Vec<String>)> = db::rows(
        conn,
        "MATCH (c:Commit)-[:MODIFIED]->(f:File) RETURN c.sha AS sha, toString(c.timestamp) AS ts, collect(f.path) AS files",
        Default::default(),
    )?
    .into_iter()
    .map(|r| {
        let mut fs: Vec<String> = r["files"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
        fs.sort();
        fs.dedup();
        (r["sha"].as_str().unwrap_or("").to_string(), r["ts"].as_str().unwrap_or("").to_string(), fs)
    })
    .collect();
    commits.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));

    let mut imports: HashMap<String, HashSet<String>> = HashMap::new();
    for r in db::rows(conn, "MATCH (a:File)-[:IMPORTS]->(b:File) WHERE a <> b RETURN a.path AS a, b.path AS b", Default::default())? {
        let (a, b) = (r["a"].as_str().unwrap_or("").to_string(), r["b"].as_str().unwrap_or("").to_string());
        imports.entry(a.clone()).or_default().insert(b.clone());
        imports.entry(b).or_default().insert(a);
    }

    let eligible = |fs: &Vec<String>| fs.len() >= 2 && fs.len() <= MAX_FILES_PER_COMMIT;
        let test_idx: Vec<usize> = (0..commits.len()).rev().filter(|&i| eligible(&commits[i].2)).skip(skip).take(n_test).collect();
    let first_test = test_idx.iter().copied().min().unwrap_or(commits.len());

    // co-change statistics, grown commit by commit so each test only sees its past
    let mut churn: HashMap<String, usize> = HashMap::new();
    let mut pairs: HashMap<String, HashMap<String, usize>> = HashMap::new();
    let learn = |fs: &Vec<String>, churn: &mut HashMap<String, usize>, pairs: &mut HashMap<String, HashMap<String, usize>>| {
        for f in fs {
            *churn.entry(f.clone()).or_default() += 1;
        }
        if fs.len() <= MAX_FILES_PER_COMMIT {
            for a in fs {
                for b in fs {
                    if a != b {
                        *pairs.entry(a.clone()).or_default().entry(b.clone()).or_default() += 1;
                    }
                }
            }
        }
    };
    for c in &commits[..first_test] {
        learn(&c.2, &mut churn, &mut pairs);
    }

    #[derive(Default)]
    struct Tally { trials: usize, cochange: usize, imports: usize, combined: usize, shipped: usize, same_dir: usize, hidden_catches: usize, invisible_to_imports: usize }
    let mut tl = Tally::default();
    let mut examples: Vec<Json> = Vec::new();
    let mut tests_sorted = test_idx.clone();
    tests_sorted.sort();
    let mut next = first_test;
    for &i in &tests_sorted {
        while next < i {
            learn(&commits[next].2, &mut churn, &mut pairs);
            next += 1;
        }
        let fs = &commits[i].2;
        for h in fs {
            let given: Vec<&String> = fs.iter().filter(|f| *f != h).collect();
            let mut co: BTreeMap<&str, f64> = BTreeMap::new();
            // the stricter rule the stored CO_CHANGED_WITH edges (and so `review`) use
            let mut co_strict: BTreeMap<&str, f64> = BTreeMap::new();
            let mut dir: BTreeMap<&str, f64> = BTreeMap::new();
            let mut im: BTreeMap<&str, f64> = BTreeMap::new();
            for g in &given {
                if let Some(ps) = pairs.get(*g) {
                    for (p, &n) in ps {
                        if n >= MIN_PAIR_COUNT && !given.contains(&p) {
                            let conf = n as f64 / churn[*g].max(churn[p]) as f64;
                            *co.entry(p.as_str()).or_default() += conf;
                            if n as u32 >= crate::indexer::git::MIN_COUNT && conf >= crate::indexer::git::MIN_CONFIDENCE {
                                *co_strict.entry(p.as_str()).or_default() += conf;
                            }
                        }
                    }
                }
                if let Some(ns) = imports.get(*g) {
                    for p in ns {
                        if !given.contains(&p) {
                            *im.entry(p.as_str()).or_default() += 1.0;
                        }
                    }
                }
            }
            let top = |m: &BTreeMap<&str, f64>| -> Vec<String> {
                let mut v: Vec<(&str, f64)> = m.iter().map(|(a, b)| (*a, *b)).collect();
                v.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap().then(a.0.cmp(b.0)));
                v.into_iter().take(k).map(|x| x.0.to_string()).collect()
            };
            let mut comb: BTreeMap<&str, f64> = co.iter().map(|(a, b)| (*a, CO_WEIGHT * b)).collect();
            for (p, n) in &im {
                *comb.entry(p).or_default() += n;
            }
            let mut strict: BTreeMap<&str, f64> = co_strict.iter().map(|(a, b)| (*a, CO_WEIGHT * b)).collect();
            for (p, n) in &im {
                *strict.entry(p).or_default() += n;
            }
            // naive baseline: other files of the same directories, most-churned first
            let dirs: HashSet<&str> = given.iter().map(|g| g.rsplit_once('/').map_or("", |x| x.0)).collect();
            for (f, c) in &churn {
                if !given.contains(&f) && dirs.contains(f.rsplit_once('/').map_or("", |x| x.0)) {
                    dir.insert(f.as_str(), *c as f64);
                }
            }
            let linked = given.iter().any(|g| imports.get(*g).is_some_and(|n| n.contains(h)));
            let (hc, hi, hb) = (top(&co).contains(h), top(&im).contains(h), top(&comb).contains(h));
            tl.trials += 1;
            tl.cochange += hc as usize;
            tl.imports += hi as usize;
            tl.combined += hb as usize;
            tl.shipped += top(&strict).contains(h) as usize;
            tl.same_dir += top(&dir).contains(h) as usize;
            if !linked {
                tl.invisible_to_imports += 1;
                if hb {
                    tl.hidden_catches += 1;
                    if examples.len() < 6 && !h.contains("test") {
                        examples.push(json!({"commit": &commits[i].0[..10.min(commits[i].0.len())], "forgot": h, "given": given.len()}));
                    }
                }
            }
        }
    }
    let pct = |n: usize| if tl.trials == 0 { 0.0 } else { (1000.0 * n as f64 / tl.trials as f64).round() / 10.0 };
    Ok(json!({
        "test_commits": tests_sorted.len(),
        "trials": tl.trials,
        "k": k,
        "recall_at_k": {
            "imports_only": pct(tl.imports),
            "cochange_only": pct(tl.cochange),
            "repocortex": pct(tl.combined),
            "review_rule": pct(tl.shipped),
            "same_directory": pct(tl.same_dir),
        },
        "invisible_to_imports": tl.invisible_to_imports,
        "caught_although_invisible": tl.hidden_catches,
        "examples": examples,
        "skipped_newest": skip,
        "method": "hide one file of each test commit, rank suggestions from the rest; co-change stats rebuilt only from earlier commits (commits > 40 files ignored); weights frozen on the preceding window; import graph from the current index",
        "compute_ms": (t.elapsed().as_secs_f64() * 1e5).round() / 100.0,
    }))
}
