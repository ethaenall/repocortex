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
