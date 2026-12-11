use repocortex::history;
use std::{fs, path::Path, process::Command};

fn git(repo: &Path, args: &[&str]) -> String {
    let result = Command::new("git")
        .current_dir(repo)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().into()
}
fn fixture() -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let r = tmp.path();
    git(r, &["init", "-q"]);
    git(r, &["config", "user.name", "Reviewer"]);
    git(r, &["config", "user.email", "review@example.org"]);
    fs::create_dir(r.join("src")).unwrap();
    fs::write(
        r.join("Cargo.toml"),
        "[package]\nname = \"example\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    fs::write(
        r.join("src/lib.rs"),
        "mod api;\npub fn client() { api::encode_plan(); }\n",
    )
    .unwrap();
    fs::write(r.join("src/api.rs"), "pub fn encode_plan() {}\n").unwrap();
    fs::write(r.join("src/dec.rs"), "pub fn decode_plan() {}\n").unwrap();
    git(r, &["add", "."]);
    git(r, &["commit", "-qm", "base"]);
    git(r, &["checkout", "-qb", "target"]);
    fs::write(r.join("src/upstream.rs"), "pub fn upstream() {}").unwrap();
    git(r, &["add", "."]);
    git(r, &["commit", "-qm", "unrelated target edit"]);
    git(r, &["checkout", "-qb", "feature", "HEAD^"]);
    fs::write(
        r.join("src/api.rs"),
        "pub fn encode_plan(index: usize) {}\n",
    )
    .unwrap();
    fs::write(
        r.join("src/dec.rs"),
        "pub fn decode_plan(index: usize) {}\n",
    )
    .unwrap();
    fs::write(r.join("src/new.rs"), "pub fn new_file() {}\n").unwrap();
    git(r, &["add", "."]);
    git(r, &["commit", "-qm", "new interface"]);
    fs::write(r.join("src/lib.rs"), "// uncommitted\n").unwrap();
    tmp
}
#[test]
fn merge_base_and_direct_callers_are_preserved() {
    let tmp = fixture();
    let r = tmp.path();
    let out = r.join("pr.json");
    let v = history::pr(r, "target", "HEAD", 250, Some(&out)).unwrap();
    assert_eq!(v["range"]["base"], git(r, &["rev-parse", "HEAD^"]));
    assert_eq!(
        v["range"]["impacts"][0]["callers"][0]["name"], "client",
        "{v}"
    );
    assert_eq!(v["range"]["impacts"][0]["callers"][0]["included"], false);
    assert!(history::markdown(&v).contains("encode_plan"));
    let snapshot: serde_json::Value = serde_json::from_slice(&fs::read(&out).unwrap()).unwrap();
    assert_eq!(snapshot["meta"]["range"], v["range"]);
    assert_eq!(snapshot["meta"]["skipped"][0], "src/new.rs");
    assert!(!snapshot["snapshot"].to_string().contains("upstream"));
    assert!(history::save(&out, &v).is_err());
    assert_eq!(
        fs::read_to_string(r.join("src/lib.rs")).unwrap(),
        "// uncommitted\n"
    );
}
#[test]
fn validation_excludes_the_answer_commit_and_counts_new_paths_as_misses() {
    let tmp = fixture();
    let r = tmp.path();
    let v = history::validate(r, "HEAD", 1, 250).unwrap();
    let case = &v["cases"][0];
    assert_eq!(case["trials"].as_array().unwrap().len(), 3);
    assert_eq!(case["trials"][2]["new"], true);
    assert!(case["trials"][2]["model"].is_null());
    assert!(!case["snapshot"].to_string().contains("src/new.rs"));
    assert!(!case["snapshot"]
        .to_string()
        .contains(&git(r, &["rev-parse", "HEAD"])));
    assert_eq!(case["snapshot"]["commits"][0][0], case["parent"]);
    assert_eq!(git(r, &["branch", "--show-current"]), "feature");
}

#[test]
fn branch_report_compares_test_cases_without_exporting_messages() {
    let tmp = fixture();
    let path = tmp.path().join("report.json");
    let xml="<testsuite><testcase file='src/lib.rs' name='check'><failure>private assertion text</failure></testcase></testsuite>";
    let second =
        "<testsuite><testcase file='src/lib.rs' name='check'><skipped/></testcase></testsuite>";
    let report = history::pr_with_tests(
        tmp.path(),
        "target",
        "HEAD",
        250,
        Some(&path),
        history::TestInput {
            failed: &[],
            junit: Some(xml),
            rerun: Some(second),
        },
    )
    .unwrap();
    assert_eq!(report["junit"]["comparison"]["unverified"], 1);
    assert_eq!(report["verdict"], "REVIEW");
    assert!(history::markdown(&report).contains("1 unverified"));
    assert!(!report.to_string().contains("private assertion"));
    assert!(!fs::read_to_string(&path)
        .unwrap()
        .contains("private assertion"));
}

#[cfg(unix)]
#[test]
fn challenge_uses_fresh_clones_and_replaces_previous_evidence() {
    use repocortex::{challenge, db, indexer, review};
    let tmp = fixture();
    let root = tmp.path();
    let before = git(root, &["status", "--porcelain"]);
    let data_dir = tempfile::tempdir().unwrap();
    let index = data_dir.path().join("index.rl");
    let path = index.to_str().unwrap();
    indexer::index_repo(root, path, &indexer::IndexOptions::default()).unwrap();
    // An added path and two existing edits. If a run reuses a tree, it fails.
    let cmd = r#"
        test ! -e marker || exit 3
        touch marker
        status=0
        failure=""
        if ! grep -q 'index:' src/api.rs || { test "$0" = extended && ! test -f src/new.rs; }; then
            status=1
            failure='<failure>do not export this detail</failure>'
        fi
        echo "<testsuite><testcase name='check_api'>$failure</testcase></testsuite>" > "$REPOCORTEX_JUNIT"
        exit $status
    "#;
    for (mode, expected) in [("original", 1), ("extended", 2)] {
        let data = challenge::run(
            root,
            "target",
            "HEAD",
            &[],
            5,
            &["sh".into(), "-c".into(), cmd.into(), mode.into()],
        )
        .unwrap();
        assert_eq!(data["caught"], expected, "{data}");
        assert_eq!(data["minimum"], serde_json::json!([0]));
        assert!(!data.to_string().contains("do not export"));
        assert_eq!(challenge::remember(path, "unit", &data).unwrap(), 3);
        let store = db::open(path).unwrap();
        let mut c = store.connect().unwrap();
        let result = review::review(&mut c, &["src/new.rs".into()]).unwrap();
        let measured=&result["test_plan"]["observations"];
        assert_eq!(measured.as_array().unwrap().len(),1);
        assert_eq!(measured[0]["kind"], if expected==1 {"survived"} else {"caught"});
        if expected==2 {assert_eq!(measured[0]["name"],"check_api");}
        let warnings: Vec<_> = result["warnings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|w| w["file"] == "src/new.rs" && w["source"] == "challenge")
            .collect();
        assert_eq!(warnings.len(), 1);
        assert_eq!(
            warnings[0]["severity"],
            if expected == 1 { "medium" } else { "low" }
        );
        assert_eq!(
            db::scalar_i64(
                &mut c,
                "MATCH (l:Lesson)-[:OBSERVED_AT]->(c:Commit) RETURN count(l)"
            )
            .unwrap(),
            expected * 3
        );
    }
    assert_eq!(git(root, &["status", "--porcelain"]), before);
    assert!(!root.join("marker").exists());
}

#[cfg(unix)]
#[test]
fn challenge_does_not_treat_a_crash_as_a_catch() {
    let tmp = fixture();
    let result=repocortex::challenge::run(tmp.path(),"target","HEAD",&["src/new.rs".into()],5,
        &["sh".into(),"-c".into(),"test -f src/new.rs || exit 2; echo '<testsuite><testcase name=\"x\"/></testsuite>' > \"$1\"".into(),"sh".into(),"{junit}".into()]).unwrap();
    assert_eq!(result["experiments"][0]["status"], "inconclusive");
    assert_eq!(result["caught"], 0);
    assert_eq!(result["minimum"], serde_json::json!([]));
}

#[test]
fn test_receipts_link_to_the_right_commit_and_test_or_roll_back() {
    use repocortex::{db, indexer, witness};
    use serde_json::json;
    let repo = fixture();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("observations.rl");
    let db = path.to_str().unwrap();
    indexer::index_repo(repo.path(), db, &indexer::IndexOptions::default()).unwrap();
    let file = tmp.path().join("report.json");
    let mut data = json!({
        "format":"repocortex.witness.v1","head":git(repo.path(),&["rev-parse","HEAD"]),
        "base":git(repo.path(),&["rev-parse","HEAD^"]),
        "module":"src/new.rs","tests":"missing","export":"default",
        "cases":[{"input":"6F","before":"6F","after":"6f","from":{"line":2,"value":"abc6"},"to":{"line":1,"value":"Foo"}}]
    });
    fs::write(&file, data.to_string()).unwrap();
    assert!(witness::remember(db, &file).is_err());
    data["tests"] = json!("src/api.rs");
    fs::write(&file, data.to_string()).unwrap();
    for _ in 0..2 {
        assert_eq!(witness::remember(db, &file).unwrap()["recorded"], 1);
    }
    let store = db::open(db).unwrap();
    let mut c = store.connect().unwrap();
    assert_eq!(
        db::scalar_i64(
            &mut c,
            "MATCH (l:Lesson {source:'witness'}) RETURN count(l)"
        )
        .unwrap(),
        2
    );
    assert_eq!(db::scalar_i64(&mut c,"MATCH (:Commit)<-[:OBSERVED_AT]-(l:Lesson)-[:DERIVED_FROM]->(:File {path:'src/api.rs'}) WHERE l.closedAt IS NULL RETURN count(l)").unwrap(),1);
    let review=repocortex::review::review(&mut c,&["src/new.rs".into()]).unwrap();
    let checks=&review["test_plan"]["observations"];
    assert_eq!(checks.as_array().unwrap().len(),1);
    assert_eq!(checks[0]["test"],"src/api.rs");
    assert_eq!(checks[0]["firstLine"],2);
    assert!(repocortex::review::agent::hook(&review).unwrap().to_string().contains("src/api.rs lines 2, 1"));
    let exported=repocortex::export::export(&mut c,&Default::default()).unwrap();
    assert_eq!(exported["observations"],*checks);

}
