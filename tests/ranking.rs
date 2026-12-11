//! Unit-level tests of the "which file did I forget?" ranker (src/review.rs):
//! path features, the no-look-ahead history, candidate generation, the frozen
//! model's basic preferences, the review ordering and the conditional-logit fitter.
//! No store, no git: everything is built from plain data and runs in milliseconds.

use repocortex::review::{self, Candidate, Corpus, History, Tally, FEATURES, NF, WEIGHTS};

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
