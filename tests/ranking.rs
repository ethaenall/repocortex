//! Unit-level tests of the "which file did I forget?" ranker (src/review.rs):
//! path features, the no-look-ahead history, candidate generation, the frozen
//! models' basic preferences, the review ordering, the ceiling classes, the
//! conditional-logit fitter and the boosted-tree trainer.
//! No store, no git: everything is built from plain data and runs in milliseconds.

use repocortex::review::boost::{self, Params, Tree};
use repocortex::review::{self, Candidate, Corpus, History, Tally, FEATURES, NF, NL, WEIGHTS};

fn sv(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

fn commit(sha: &str, ts: &str, files: &[&str]) -> (String, String, Vec<String>) {
    (sha.into(), ts.into(), sv(files))
}

fn pairs(v: &[(&str, &str)]) -> Vec<(String, String)> {
    v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

/// A small repo: wal.rs and checkpoint.rs co-change without any static link;
/// commit.rs imports and calls wal.rs; tests/wal.rs is wal.rs's test.
fn corpus() -> Corpus {
    let files = sv(&["src/wal.rs", "src/checkpoint.rs", "src/commit.rs", "src/lib.rs", "tests/wal.rs", "docs/guide.md", "web/app.ts"]);
    let commits = vec![
        // deliberately out of order: Corpus sorts by timestamp
        commit("c3", "2026-01-03", &["src/wal.rs", "src/checkpoint.rs"]),
        commit("c1", "2026-01-01", &["src/wal.rs", "src/checkpoint.rs", "src/commit.rs", "src/lib.rs", "tests/wal.rs", "docs/guide.md", "web/app.ts"]),
        commit("c2", "2026-01-02", &["src/wal.rs", "src/checkpoint.rs"]),
        commit("c4", "2026-01-04", &["web/app.ts"]),
    ];
    let imports = pairs(&[("src/commit.rs", "src/wal.rs"), ("src/lib.rs", "src/wal.rs"), ("src/lib.rs", "src/commit.rs")]);
    let calls = pairs(&[("src/commit.rs", "src/wal.rs")]);
    Corpus::new(&files, commits, &imports, &calls)
}

fn ids(c: &Corpus, v: &[&str]) -> Vec<usize> {
    v.iter().map(|p| c.file(p).unwrap_or_else(|| panic!("{p} not in corpus"))).collect()
}

fn find<'a>(c: &Corpus, ranked: &'a [Candidate], p: &str) -> Option<(usize, &'a Candidate)> {
    ranked.iter().enumerate().find(|(_, e)| c.paths[e.file] == p).map(|(i, e)| (i + 1, e))
}

#[test]
fn model_shape_is_consistent() {
    assert_eq!(FEATURES.len(), NF);
    assert_eq!(WEIGHTS.len(), NF);
    assert!(WEIGHTS.iter().all(|w| w.is_finite() && w.abs() < 10.0), "{WEIGHTS:?}");
    // the static and naming evidence must push a file up, never down
    for f in ["cochange", "recent_churn", "import_walk", "import_share", "calls", "name_overlap", "topic", "test_pair", "dir_proximity"] {
        let i = FEATURES.iter().position(|x| *x == f).unwrap();
        assert!(WEIGHTS[i] > 0.0, "{f} has weight {}", WEIGHTS[i]);
    }
    // the linear model only uses the first NL features
    assert!(WEIGHTS[NL..].iter().all(|w| *w == 0.0));
    // the shipped boosted model matches the feature list and its own parameters
    let m = review::model();
    assert_eq!(m.features, FEATURES.map(String::from).to_vec());
    assert_eq!(m.trees.len(), m.params.rounds);
    assert!(m.scale.is_finite() && m.scale > 0.0, "{}", m.scale);
    for t in &m.trees {
        assert!(t.feature.iter().all(|&f| (f as usize) < NF));
        assert_eq!(t.leaf.len(), t.feature.len() + 1, "a binary tree has one more leaf than splits");
        assert!(t.leaf.iter().all(|v| v.is_finite()));
    }
}

#[test]
fn change_set_features() {
    let c = corpus();
    let h = History::full(&c);
    let given = ids(&c, &["src/wal.rs"]);
    let cands = review::candidates(&c, &h, &given);
    let ck = cands.iter().find(|e| c.paths[e.file] == "src/checkpoint.rs").unwrap();
    let f = |name: &str| ck.x[FEATURES.iter().position(|x| *x == name).unwrap()];
    // c2 and c3 are exactly {wal, checkpoint}: Jaccard 1 / (1 + 2 - 1)
    assert!((f("commit_jaccard") - 0.5).abs() < 1e-9, "{}", f("commit_jaccard"));
    assert!((f("confidence_max") - 1.0).abs() < 1e-9, "3 of wal's 3 commits");
    assert_eq!((f("cochange_share"), f("dir_share")), (1.0, 1.0));
    // last changed in c3, two commits before "now" (4 commits learned)
    assert!((f("last_touch") - (-0.2f64).exp()).abs() < 1e-9, "{}", f("last_touch"));
    let app = cands.iter().find(|e| c.paths[e.file] == "web/app.ts").unwrap();
    assert_eq!(app.x[FEATURES.iter().position(|x| *x == "dir_share").unwrap()], 0.0);
}

#[test]
fn ceiling_classes() {
    // a.rs and b.rs co-change; c.rs exists but is never tied to them; n.rs is new in c3
    let files = sv(&["src/a.rs", "src/b.rs", "lib/c.rs", "src/n.rs"]);
    let commits = vec![commit("c1", "1", &["src/a.rs", "src/b.rs"]), commit("c2", "2", &["lib/c.rs"]), commit("c3", "3", &["src/a.rs", "src/b.rs", "lib/c.rs", "src/n.rs"])];
    let c = Corpus::new(&files, commits, &[], &[]);
    let mut h = History::new(&c);
    h.learn(&c.commits[0].1);
    h.learn(&c.commits[1].1);
    let all = c.commits[2].1.clone();
    let class = |hid: &str| {
        let hid = c.file(hid).unwrap();
        let given: Vec<usize> = all.iter().copied().filter(|&f| f != hid).collect();
        review::CLASSES[review::trial_class(&c, &h, hid, &given)].0
    };
    assert_eq!((class("src/n.rs"), class("lib/c.rs"), class("src/a.rs")), ("new", "no_tie", "predictable"));
    // an import or call link also makes a file predictable
    let c2 = Corpus::new(&files, vec![commit("c1", "1", &["lib/c.rs"]), commit("c2", "2", &["src/a.rs", "lib/c.rs"])], &[("src/a.rs".into(), "lib/c.rs".into())], &[]);
    let mut h2 = History::new(&c2);
    h2.learn(&c2.commits[0].1);
    assert_eq!(review::trial_class(&c2, &h2, c2.file("lib/c.rs").unwrap(), &[c2.file("src/a.rs").unwrap()]), 2);

    // (files in commit, class, rank, point-in-time rank)
    let rows = vec![(2, 0, Some(1), None), (2, 2, Some(3), Some(3)), (10, 2, Some(8), Some(7)), (10, 1, None, None)];
    let j = review::ceiling(rows.into_iter(), 5);
    assert_eq!((j["trials"].as_u64(), j["coverage"].as_f64(), j["predictable_share"].as_f64()), (Some(4), Some(75.0), Some(50.0)));
    assert_eq!(j["classes"][0]["class"], "new");
    assert_eq!((j["classes"][1]["coverage"].as_f64(), j["classes"][2]["metrics"]["top5"].as_f64()), (Some(0.0), Some(50.0)));
    assert_eq!(j["existing"]["top5"].as_f64(), Some(33.3));
    assert_eq!(j["existing_point_in_time"]["top10"].as_f64(), Some(66.7));
    assert_eq!((j["by_size"][0]["files"].as_str(), j["by_size"][0]["trials"].as_u64()), (Some("2"), Some(2)));
    assert_eq!((j["by_size"][2]["files"].as_str(), j["by_size"][2]["predictable_share"].as_f64()), (Some("6-10"), Some(50.0)));
}

#[test]
fn path_helpers() {
    assert_eq!(review::path_tokens("relate/relate-storage/src/snapshot/native/tests/writer.rs"), sv(&["native", "relate", "snapshot", "storage", "writer"]));
    assert_eq!(review::norm_stem("src/foo_test.go"), "foo");
    assert_eq!(review::norm_stem("web/src/App.test.tsx"), "app");
    assert_eq!(review::norm_stem("tests/test_parser.py"), "parser");
    assert_eq!(review::norm_stem("src/parser.rs"), "parser");
    assert!(review::is_test_path("tests/wal.rs"));
    assert!(review::is_test_path("pkg/foo_test.go"));
    assert!(review::is_test_path("web/src/App.test.tsx"));
    assert!(!review::is_test_path("src/testing.rs"));
    assert_eq!(review::tree_distance("a/b", "a/c/d"), 3);
    assert_eq!(review::tree_distance("a/b", "a/b"), 0);
    assert_eq!(review::tree_distance("", "x"), 1);
}

#[test]
fn history_sees_only_the_past_and_skips_sweeping_commits() {
    let c = corpus();
    assert_eq!(c.commits.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["c1", "c2", "c3", "c4"], "chronological");
    let (wal, ck) = (c.file("src/wal.rs").unwrap(), c.file("src/checkpoint.rs").unwrap());
    let mut h = History::new(&c);
    assert_eq!(h.pair(wal, ck), 0);
    h.learn(&c.commits[0].1);
    h.learn(&c.commits[1].1);
    assert_eq!((h.learned, h.churn(wal), h.pair(wal, ck), h.pair(ck, wal)), (2, 2, 2, 2));
    // a commit above MAX_FILES_PER_COMMIT counts as churn but couples nothing
    let big: Vec<String> = (0..50).map(|i| format!("gen/f{i}.rs")).collect();
    let c2 = Corpus::new(&big, vec![("x".into(), "1".into(), big.clone())], &[], &[]);
    let h2 = History::full(&c2);
    assert_eq!((h2.churn(0), h2.pair(0, 1)), (1, 0));
}

#[test]
fn hidden_coupling_and_static_links_both_surface() {
    let c = corpus();
    let h = History::full(&c);
    let given = ids(&c, &["src/wal.rs"]);
    let ranked = review::rank(&c, &h, &given);
    assert!(ranked.iter().all(|e| !given.contains(&e.file)), "a changed file is never suggested");
    let (_, ck) = find(&c, &ranked, "src/checkpoint.rs").expect("co-change partner");
    assert!(review::is_hidden(ck), "{ck:?}");
    assert_eq!((ck.commits, ck.import_links, ck.call_links), (3, 0, 0));
    assert!((ck.cochange - 1.0).abs() < 1e-9, "3 shared commits / 3 = {}", ck.cochange);
    let (_, cm) = find(&c, &ranked, "src/commit.rs").expect("importer");
    assert!(!review::is_hidden(cm) && cm.import_links == 1 && cm.call_links == 1);
    // the test file of wal.rs is a test pair
    let (_, t) = find(&c, &ranked, "tests/wal.rs").expect("test pair candidate");
    assert_eq!(t.x[FEATURES.iter().position(|f| *f == "test_pair").unwrap()], 1.0);
    // a file with no tie at all ranks below every file with evidence
    let unrelated = find(&c, &ranked, "web/app.ts").map_or(usize::MAX, |x| x.0);
    for p in ["src/checkpoint.rs", "src/commit.rs", "tests/wal.rs"] {
        assert!(find(&c, &ranked, p).unwrap().0 < unrelated, "{p} should outrank web/app.ts");
    }
    // scores are sorted, probabilities are a distribution over the candidates
    assert!(ranked.windows(2).all(|w| w[0].score >= w[1].score));
    let p = review::probabilities(&ranked);
    assert!((p.iter().sum::<f64>() - 1.0).abs() < 1e-9 && p.windows(2).all(|w| w[0] >= w[1]));
}

#[test]
fn review_order_puts_hidden_partners_first_and_caps_the_list() {
    let c = corpus();
    let h = History::full(&c);
    let shown = review::review_order(review::rank(&c, &h, &ids(&c, &["src/wal.rs"])));
    assert_eq!(c.paths[shown[0].file], "src/checkpoint.rs");
    let first_linked = shown.iter().position(|e| !review::is_hidden(e)).unwrap_or(shown.len());
    assert!(shown[first_linked..].iter().all(|e| !review::is_hidden(e)));
    let many: Vec<Candidate> = (0..40).map(|i| Candidate { file: i % 7, x: [0.0; NF], score: -(i as f64), cochange: 0.0, cochange_strict: 0.0, commits: 0, with_files: vec![], import_links: 1, call_links: 0 }).collect();
    assert_eq!(review::review_order(many).len(), review::REVIEW_LIMIT);
}

#[test]
fn rank_with_breaks_ties_by_path() {
    let c = corpus();
    let h = History::full(&c);
    let zero = [0.0; NF];
    let ranked = review::rank_with(&c, review::candidates(&c, &h, &ids(&c, &["src/wal.rs"])), &zero);
    let names: Vec<&str> = ranked.iter().map(|e| c.paths[e.file].as_str()).collect();
    let mut sorted = names.clone();
    sorted.sort();
    assert_eq!(names, sorted);
}

#[test]
fn tally_reports_top_k_and_mrr() {
    let mut t = Tally::default();
    for r in [Some(1), Some(3), Some(7), None] {
        t.add(r, 5);
    }
    let j = t.json();
    assert_eq!((j["top1"].as_f64(), j["top5"].as_f64(), j["top10"].as_f64()), (Some(25.0), Some(50.0), Some(75.0)));
    assert!((j["mrr"].as_f64().unwrap() - (1.0 + 1.0 / 3.0 + 1.0 / 7.0) / 4.0).abs() < 1e-3);
    assert_eq!(t.recall_at_k(), 50.0);
}

#[test]
fn conditional_logit_fit_recovers_the_signal() {
    // feature 0 is higher for the chosen row, feature 1 is noise
    let mut seed = 7u64;
    let mut rnd = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let trials: Vec<Vec<[f64; NF]>> = (0..200)
        .map(|_| {
            (0..20)
                .map(|j| {
                    let mut x = [0.0; NF];
                    x[0] = rnd() + if j == 0 { 0.8 } else { 0.0 };
                    x[1] = rnd();
                    x[2] = 1.0; // constant within a trial: no information
                    x
                })
                .collect()
        })
        .collect();
    let w = review::fit_conditional_logit(&trials, 1e-2);
    assert!(w[0] > 1.0, "{w:?}");
    assert!(w[1].abs() < w[0] / 3.0, "{w:?}");
    assert!(w.iter().all(|v| v.is_finite()));
}

#[test]
fn tree_eval_follows_thresholds() {
    // x0 <= 1 → leaf 0; else x1 <= 0.5 → leaf 1, else leaf 2
    let t = Tree { feature: vec![0, 1], threshold: vec![1.0, 0.5], left: vec![!0, !1], right: vec![1, !2], leaf: vec![-1.0, 2.0, 3.0] };
    let x = |a: f64, b: f64| {
        let mut v = [0.0; NF];
        v[0] = a;
        v[1] = b;
        v
    };
    assert_eq!((t.eval(&x(1.0, 9.0)), t.eval(&x(2.0, 0.5)), t.eval(&x(2.0, 0.6))), (-1.0, 2.0, 3.0));
    assert_eq!(Tree { leaf: vec![0.25], ..Default::default() }.eval(&x(0.0, 0.0)), 0.25);
}

#[test]
fn boosted_trees_learn_a_nonlinear_ranking() {
    // the relevant row (row 0) has x0 in a middle band; a linear score cannot express that
    let mut seed = 11u64;
    let mut rnd = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (seed >> 11) as f64 / (1u64 << 53) as f64
    };
    let groups: Vec<Vec<[f64; NF]>> = (0..300)
        .map(|_| {
            (0..30)
                .map(|j| {
                    let mut x = [0.0; NF];
                    x[0] = if j == 0 { 0.4 + 0.2 * rnd() } else if rnd() < 0.5 { 0.4 * rnd() } else { 0.6 + 0.4 * rnd() };
                    x[1] = rnd();
                    x
                })
                .collect()
        })
        .collect();
    let p = Params { rounds: 30, min_data_in_leaf: 20, ..Params::default() };
    let trees = boost::train(&groups, &p);
    assert_eq!(trees, boost::train(&groups, &p), "training is deterministic");
    let m = boost::Model { features: FEATURES.map(String::from).to_vec(), params: p, scale: 1.0, trees };
    let top1 = groups.iter().filter(|g| g[1..].iter().all(|x| m.score(x) < m.score(&g[0]))).count();
    assert!(top1 > 250, "relevant row first in {top1} of 300 groups");
    // the softmax scale fitted on those scores is positive and finite
    let scores: Vec<Vec<f64>> = groups.iter().map(|g| g.iter().map(|x| m.score(x)).collect()).collect();
    let a = boost::fit_scale(&scores);
    assert!(a.is_finite() && a > 0.0, "{a}");
}

#[test]
fn portable_review_retains_evidence_and_test_gaps() {
    let c = corpus();
    let mut snapshot = review::Snapshot::new(&c);
    let rebuilt = snapshot.corpus().unwrap();
    let files = sv(&["src/wal.rs", "web/app.ts"]);
    let plan = review::plan(&rebuilt, &files);
    assert_eq!(review::plan(&c, &files), plan);
    let check = &plan["hidden_partners"][0];
    assert_eq!(check["file"], "src/checkpoint.rs");
    assert!(check["without_history_rank"].is_null());
    assert_eq!(check["evidence"][0]["recent_commits"], serde_json::json!(["c3","c2","c1"]));
    assert_eq!(plan["test_plan"]["tests"][0]["file"], "tests/wal.rs");
    assert_eq!(plan["test_plan"]["unmatched"], serde_json::json!(["web/app.ts"]));
    assert_eq!(review::plan(&c, &sv(&["missing.rs"]))["verdict"], "UNASSESSED");
    snapshot.calls.push((0, usize::MAX));
    assert!(snapshot.corpus().is_err());
}

#[test]
fn replay_matches_ledger_and_stops_before_the_commit() {
    let c = corpus();
    for entry in review::ledger(&c) {
        let index = entry[0].as_u64().unwrap() as usize;
        let hidden = entry[1].as_u64().unwrap() as usize;
        let replay = review::replay_trial(&c, index, hidden).unwrap();
        assert_eq!(replay["rank"], entry[2]);
        assert_eq!(replay["imports_rank"], entry[3]);
        assert_eq!(replay["existing"], index > 0);
        assert!(!replay["given"].as_array().unwrap().contains(&replay["answer"]));
    }
    assert!(review::replay_trial(&c, 0, usize::MAX).is_none());
}

#[test]
fn local_ranking_falls_back_on_small_histories_and_ignores_unknowns() {
    let c = corpus();
    let model = review::adapt::Local::fit(&c);
    let out = model.predict(&c, &sv(&["src/wal.rs"]));
    assert_eq!(out["fitted"], false);
    let rows = out["top"].as_array().unwrap();
    assert!(!rows.is_empty());
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["rank"], i + 1);
        assert_ne!(row["file"], "src/wal.rs");
        assert_eq!(row["drivers"].as_array().unwrap().len(), 0);
    }
    assert_eq!(model.predict(&c, &sv(&["unknown.rs"]))["top"], serde_json::json!([]));
}

#[test]
fn local_ranking_is_repeatable_and_limits_examples_per_commit() {
    let files = sv(&["a.rs", "b.rs", "c.rs", "d.rs", "e.rs", "f.rs", "g.rs"]);
    let history = (0..75).map(|i| {
        (format!("sha{i}"), format!("{i:03}"), files[..5].to_vec())
    }).collect();
    // Leave a competing candidate beside every masked positive.
    let imports = pairs(&[("a.rs", "f.rs"), ("b.rs", "f.rs")]);
    let c = Corpus::new(&files, history, &imports, &[]);
    let model = review::adapt::Local::fit(&c);
    assert_eq!(model.samples, 4 * 64);
    let first = model.predict(&c, &sv(&["a.rs", "b.rs"]));
    assert_eq!(first["fitted"], true);
    assert_eq!(first, review::adapt::Local::fit(&c).predict(&c, &sv(&["b.rs", "a.rs", "a.rs"])));
    assert!(!first["top"].as_array().unwrap().is_empty());
    assert!(first["top"].as_array().unwrap().iter().all(|r| r["file"] != "a.rs" && r["file"] != "b.rs"));
}
