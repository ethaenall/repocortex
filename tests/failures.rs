use repocortex::review::{
    failure::{diagnose, junit},
    Corpus,
};
use serde_json::json;
fn paths(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|x| x.to_string()).collect()
}

fn graph() -> Corpus {
    let files = paths(&["t1", "t2", "t3", "a", "b", "both", "mid", "unrelated"]);
    let revisions = vec![
        (
            "c1".into(),
            "2026-01-01".into(),
            paths(&["t1", "t2", "both"]),
        ),
        ("c0".into(), "2025-12-31".into(), paths(&["t1", "a"])),
        ("c2".into(), "2026-01-02".into(), paths(&["t1", "a"])),
        ("c3".into(), "2026-01-03".into(), paths(&["t2", "b"])),
    ];
    let imports = [
        ("t1".into(), "mid".into()),
        ("mid".into(), "both".into()),
        ("both".into(), "mid".into()),
        ("b".into(), "t3".into()),
    ];
    Corpus::new(&files, revisions, &imports, &[])
}
#[test]
fn coverage_is_minimal_and_imports_are_directional() {
    let c = graph();
    let out = diagnose(
        &c,
        &paths(&["b", "a", "both"]),
        &paths(&["t1", "t1", "t2", "t3", "bad"]),
    );
    assert_eq!(out["top"][0]["commits"], json!(["c2", "c0"]));
    assert_eq!(out["top"][2]["commits"], json!(["c1"]));
    assert_eq!(
        out["top"][2]["import_paths"],
        json!([["t1", "mid", "both"]])
    );
    assert_eq!(out["inspect"], json!(["both"]));
    assert_eq!(out["unexplained"], json!(["t3"]));
    assert_eq!(out["unknown_inputs"], 1);
}
#[test]
fn fail_closed_on_ambiguous_or_oversized_suites() {
    let c = graph();
    for text in [
        "<root/>",
        "<testsuite/>",
        "<testsuite><testcase/></testsuite>",
        "<testsuite><testcase name='x'/><testcase name='x'/></testsuite>",
        "<testsuite>",
    ] {
        assert!(junit(&c, text, None).is_err());
    }
    assert!(junit(&c, &" ".repeat(8 * 1024 * 1024 + 1), None).is_err());
}
#[test]
fn skipped_and_missing_cases_do_not_pass_and_logs_stay_out() {
    let c = graph();
    let before="<testsuites><testsuite name='s' file='t1'><testcase name='m'><failure>raw message</failure></testcase><testcase name='s'><failure/></testcase><testcase name='f'><error/></testcase><testcase name='a'><failure/></testcase></testsuite></testsuites>";
    let after="<testsuite name='s' file='/runner/t1'><testcase name='s'><skipped/></testcase><testcase name='f'/><testcase name='a'><failure>raw message</failure></testcase><testcase file='unknown' name='b'><error/></testcase></testsuite>";
    let out = junit(&c, before, Some(after)).unwrap();
    assert_eq!(
        out["comparison"],
        json!({"fixed":1,"still_failing":1,"unverified":2,"new_failures":1})
    );
    assert_eq!(out["failed_tests"], json!(["t1"]));
    assert_eq!(out["unmatched"], 1);
    assert!(!out.to_string().contains("raw message"));
    assert!(!out.to_string().contains("/runner"));
}

#[test]
fn unstable_absolute_matches_do_not_guess_a_file() {
    let c = Corpus::new(&paths(&["lib/test.rs", "test.rs"]), vec![], &[], &[]);
    let xml = r#"<testsuite><testcase name="case" file="C:\repo\lib\test.rs"><error/></testcase></testsuite>"#;
    assert_eq!(junit(&c, xml, None).unwrap()["unmatched"], 1);
}

#[test]
fn no_answer_when_no_paths_link_to_failed_tests() {
    let c = graph();
    let out = diagnose(&c, &paths(&["unrelated"]), &paths(&["t1"]));
    assert_eq!(out["inspect"], json!([]));
    assert_eq!(out["unexplained"], json!(["t1"]));
}
