//! `mine`: real lessons from a git fixture with dated history: revert
//! detection, linked fix-ups, the missed co-change partner, idempotency and
//! bi-temporal supersession on the commits' own dates.

use std::path::Path;
use std::process::Command;

use repocortex::{db, indexer, mine, queries};
use serde_json::Value as Json;

fn git(repo: &Path, date: Option<&str>, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(repo)
        .args(["-c", "user.name=Grace Hopper", "-c", "user.email=grace@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args);
    if let Some(d) = date {
        cmd.env("GIT_AUTHOR_DATE", d).env("GIT_COMMITTER_DATE", d);
    }
    let out = cmd.output().expect("git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(repo: &Path, rel: &str, body: &str) {
    let p = repo.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

fn commit(repo: &Path, date: &str, msg: &str) -> String {
    git(repo, Some(date), &["add", "-A"]);
    git(repo, Some(date), &["commit", "-q", "-m", msg]);
    git(repo, None, &["rev-parse", "HEAD"])
}

struct Fixture {
    _repo: tempfile::TempDir,
    _out: tempfile::TempDir,
    repo: std::path::PathBuf,
    store: String,
    shas: std::collections::BTreeMap<&'static str, String>,
}

/// A tiny storage engine whose history contains, on fixed dates in 2026:
/// * wal.rs and checkpoint.rs changing together (hidden coupling, no import),
/// * DB-101: a feat on wal.rs alone, then a fix that had to touch checkpoint.rs,
/// * a codec change reverted three hours later (`This reverts commit ...`),
/// * DB-202: a perf on wal.rs and its fix a day later (a second fix-up on wal.rs).
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let r = dir.path().to_path_buf();
    let mut shas = std::collections::BTreeMap::new();
    git(&r, None, &["init", "-q", "-b", "main"]);
    write(&r, "src/lib.rs", "pub mod wal;\npub mod checkpoint;\npub mod codec;\n");
    write(&r, "src/wal.rs", "pub fn append(rec: &str) -> usize { rec.len() }\n");
    write(&r, "src/checkpoint.rs", "pub fn layout() -> u32 { 1 }\n");
    write(&r, "src/codec.rs", "pub fn frame(b: &[u8]) -> usize { b.len() }\n");
    shas.insert("init", commit(&r, "2026-11-01T09:00:00Z", "initial import"));
    for i in 0..3 {
        write(&r, "src/wal.rs", &format!("pub fn append(rec: &str) -> usize {{ rec.len() + {i} }}\n"));
        write(&r, "src/checkpoint.rs", &format!("pub fn layout() -> u32 {{ {} }}\n", i + 2));
        commit(&r, &format!("2026-11-0{}T09:00:00Z", i + 2), &format!("wal format v{i} and checkpoint layout"));
    }
    write(&r, "src/wal.rs", "pub fn append(rec: &str) -> usize { rec.len() + 16 }\n");
    shas.insert("feat", commit(&r, "2026-11-06T10:00:00Z", "feat(storage): a 16-byte segment header (DB-101)"));
    write(&r, "src/wal.rs", "pub fn append(rec: &str) -> usize { rec.len() + 17 }\n");
    write(&r, "src/checkpoint.rs", "pub fn layout() -> u32 { 9 }\n");
    shas.insert(
        "fix1",
        commit(&r, "2026-11-06T16:00:00Z", "fix(storage): the segment header bumps the checkpoint layout, or recovery panics (DB-101)"),
    );
    write(&r, "src/codec.rs", "pub fn frame(b: &[u8]) -> usize { b.len() * 2 }\n");
    shas.insert("codec", commit(&r, "2026-11-09T09:00:00Z", "feat(codec): codec v2 framing"));
    let orig = shas["codec"].clone();
    git(&r, Some("2026-11-09T12:00:00Z"), &["revert", "--no-edit", &orig]);
    shas.insert("revert", git(&r, None, &["rev-parse", "HEAD"]));
    write(&r, "src/wal.rs", "pub fn append(rec: &str) -> usize { rec.len() + 18 }\n");
    shas.insert("perf", commit(&r, "2026-11-11T10:00:00Z", "perf(storage): batch the wal append (DB-202)"));
    write(&r, "src/wal.rs", "pub fn append(rec: &str) -> usize { rec.len() + 19 }\n");
    shas.insert("fix2", commit(&r, "2026-11-12T10:00:00Z", "fix(storage): the batched wal append keeps record order (DB-202)"));

    let out = tempfile::tempdir().unwrap();
    let store = out.path().join("store.rl").to_string_lossy().to_string();
    indexer::index_repo(&r, &store, &indexer::IndexOptions::default()).unwrap();
    Fixture { repo: r, _repo: dir, _out: out, store, shas }
}

fn rows(c: &mut relate::Connection, q: &str) -> Vec<Json> {
    db::rows(c, q, Default::default()).unwrap()
}

fn mined(c: &mut relate::Connection, kind: &str) -> Vec<Json> {
    db::rows(
        c,
        "MATCH (l:Lesson {kind: $k})-[:APPLIES_TO]->(f:File) RETURN l.id AS id, f.path AS file, l.slot AS slot, \
         l.summary AS summary, l.severity AS severity, l.source AS source, l.commits AS commits, \
         l.commit_dates AS dates, l.authors AS authors, l.link AS link, toString(l.recordedAt) AS recordedAt, \
         toString(l.validFrom) AS validFrom, toString(l.closedAt) AS closedAt ORDER BY recordedAt, id",
        db::params(vec![("k", db::s(kind))]),
    )
    .unwrap()
}

fn run(fx: &Fixture, opts: &mine::MineOptions) -> Json {
    let d = db::open(&fx.store).unwrap();
    let mut c = d.connect().unwrap();
    db::init_schema(&mut c).unwrap();
    let out = mine::mine(&mut c, &fx.repo, opts).unwrap();
    drop(c);
    d.checkpoint().unwrap();
    out
}

#[test]
fn detects_reverts_fixups_and_the_missed_partner() {
    let fx = fixture();
    let out = run(&fx, &mine::MineOptions::default());
    assert_eq!(out["commits_scanned"], 10, "{out}");
    let d = db::open_read_only(&fx.store).unwrap();
    let mut c = d.connect().unwrap();

    // revert: the original and the revert, on the file both changed
    let rev = mined(&mut c, "revert");
    assert_eq!(rev.len(), 1, "{rev:?}");
    assert_eq!(rev[0]["file"], "src/codec.rs");
    assert_eq!(rev[0]["severity"], "high");
    assert_eq!(rev[0]["source"], "git-mined");
    assert_eq!(rev[0]["commits"], serde_json::json!([fx.shas["codec"], fx.shas["revert"]]));
    assert_eq!(rev[0]["dates"][1], "2026-11-09T12:00:00Z");
    assert_eq!(rev[0]["authors"][0], "Grace Hopper");
    let s = rev[0]["summary"].as_str().unwrap();
    assert!(s.contains(&fx.shas["codec"][..8]) && s.contains(&fx.shas["revert"][..8]) && s.contains("3 h later"), "{s}");
    assert!(rev[0]["link"].as_str().unwrap().starts_with("revert body names"), "{:?}", rev[0]["link"]);

    // fix-ups: both linked by their ticket, on the commits' own dates
    let fix = mined(&mut c, "fixup");
    let wal: Vec<&Json> = fix.iter().filter(|r| r["file"] == "src/wal.rs").collect();
    assert_eq!(wal.len(), 2, "{fix:?}");
    assert_eq!(wal[0]["commits"], serde_json::json!([fx.shas["feat"], fx.shas["fix1"]]));
    assert_eq!(wal[0]["link"], "same ticket DB-101");
    assert_eq!(wal[0]["validFrom"], "2026-11-06T16:00:00Z");
    assert_eq!(wal[0]["severity"], "high", "'panics' in the fix title is a severe outcome");
    assert_eq!(wal[1]["commits"], serde_json::json!([fx.shas["perf"], fx.shas["fix2"]]));
    assert_eq!(wal[1]["severity"], "medium");
    assert!(wal[1]["summary"].as_str().unwrap().contains("Linked fix #2 on this file"), "{}", wal[1]["summary"]);

    // the fix had to touch checkpoint.rs, which the feat forgot and which
    // co-changes with wal.rs without any import between them
    let miss = mined(&mut c, "missed-partner");
    assert_eq!(miss.len(), 1, "{miss:?}");
    assert_eq!(miss[0]["file"], "src/wal.rs");
    assert_eq!(miss[0]["slot"], "git.missed-partner:src/checkpoint.rs");
    let s = miss[0]["summary"].as_str().unwrap();
    assert!(s.contains("When you change wal.rs, check src/checkpoint.rs") && s.contains("no import or call"), "{s}");

    // recall surfaces provenance
    let r = queries::recall_lessons(&mut c, "wal append record order", Some("src/wal.rs"), 5).unwrap();
    let hit = r["results"].as_array().unwrap().iter().find(|h| h["source"] == "git-mined").expect("a mined hit");
    assert!(hit["commits"].as_array().is_some_and(|a| !a.is_empty()), "{hit}");
}

#[test]
fn mining_is_idempotent() {
    let fx = fixture();
    let first = run(&fx, &mine::MineOptions::default());
    let n = first["written"].as_u64().unwrap();
    assert!(n >= 4, "{first}");
    let second = run(&fx, &mine::MineOptions::default());
    assert_eq!(second["written"], 0, "{second}");
    assert_eq!(second["skipped_existing"].as_u64().unwrap(), n);
    let d = db::open_read_only(&fx.store).unwrap();
    let mut c = d.connect().unwrap();
    let r = rows(&mut c, "MATCH (l:Lesson {source: 'git-mined'}) RETURN count(l) AS n, count(DISTINCT l.id) AS ids");
    assert_eq!(r[0]["n"].as_u64().unwrap(), n);
    assert_eq!(r[0]["ids"].as_u64().unwrap(), n);
    let e = rows(&mut c, "MATCH (e:Episode) WHERE e.id STARTS WITH 'mined-ep-' RETURN count(e) AS n, collect(DISTINCT e.agent_id) AS who");
    assert_eq!(e[0]["n"].as_u64().unwrap(), n);
    assert_eq!(e[0]["who"], serde_json::json!(["git-miner"]));
}

#[test]
fn dry_run_writes_nothing() {
    let fx = fixture();
    let out = run(&fx, &mine::MineOptions { dry_run: true, ..Default::default() });
    assert_eq!(out["status"], "dry-run");
    assert!(out["lessons"].as_array().unwrap().len() >= 4, "{out}");
    let d = db::open_read_only(&fx.store).unwrap();
    let mut c = d.connect().unwrap();
    assert_eq!(rows(&mut c, "MATCH (l:Lesson) RETURN count(l) AS n")[0]["n"], 0);
}

#[test]
fn a_later_fixup_supersedes_the_earlier_one_on_real_dates() {
    let fx = fixture();
    run(&fx, &mine::MineOptions::default());
    let d = db::open_read_only(&fx.store).unwrap();
    let mut c = d.connect().unwrap();
    let chain = rows(
        &mut c,
        "MATCH (new:Lesson {slot: 'git.fixup'})-[:SUPERSEDES]->(old:Lesson)-[:APPLIES_TO]->(:File {path: 'src/wal.rs'}) \
         RETURN new.commits AS new_commits, old.commits AS old_commits, toString(old.closedAt) AS closedAt, \
                toString(old.validTo) AS validTo, toString(new.recordedAt) AS newAt, new.closedAt IS NULL AS active",
    );
    assert_eq!(chain.len(), 1, "{chain:?}");
    assert_eq!(chain[0]["old_commits"][1], fx.shas["fix1"]);
    assert_eq!(chain[0]["new_commits"][1], fx.shas["fix2"]);
    // closed exactly when the later fix landed, not when mining ran
    assert_eq!(chain[0]["closedAt"], "2026-11-12T10:00:00Z");
    assert_eq!(chain[0]["validTo"], "2026-11-12T10:00:00Z");
    assert_eq!(chain[0]["newAt"], "2026-11-12T10:00:00Z");
    assert_eq!(chain[0]["active"], true);

    // time travel: on Nov 10 the DB-101 lesson was the active belief, today the DB-202 one
    let q = "segment header checkpoint layout wal append";
    let then = queries::recall_lessons_as_of(&mut c, q, None, 10, Some("2026-11-10"), Some(0.0)).unwrap();
    let now = queries::recall_lessons_as_of(&mut c, q, None, 10, None, Some(0.0)).unwrap();
    let fixups = |v: &Json| -> Vec<String> {
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|h| h["slot"] == "git.fixup" && h["file"] == "src/wal.rs")
            .map(|h| h["commits"][1].as_str().unwrap().to_string())
            .collect()
    };
    assert_eq!(fixups(&then), vec![fx.shas["fix1"].clone()]);
    assert_eq!(fixups(&now), vec![fx.shas["fix2"].clone()]);

    let h = queries::lesson_history(&mut c, "src/wal.rs").unwrap();
    let slot = h["slots"].as_array().unwrap().iter().find(|s| s["slot"] == "git.fixup").unwrap();
    assert_eq!(slot["versions"], 2);
    assert_eq!(slot["current"]["commits"][1], fx.shas["fix2"]);
    assert_eq!(slot["chain"][1]["source"], "git-mined");
}

#[test]
fn churn_bursts_follow_the_window() {
    let fx = fixture();
    // wal.rs changed Nov 1, 2, 3, 4 at 09:00: four commits within 72 h
    let out = run(&fx, &mine::MineOptions { churn_min: 4, churn_window_hours: 72, dry_run: true, ..Default::default() });
    let churn: Vec<&Json> = out["lessons"].as_array().unwrap().iter().filter(|l| l["kind"] == "churn").collect();
    assert!(churn.iter().any(|l| l["file"] == "src/wal.rs" && l["commits"].as_array().unwrap().len() == 4), "{churn:?}");
    let none = run(&fx, &mine::MineOptions { dry_run: true, ..Default::default() });
    assert_eq!(none["by_kind"].get("churn"), None, "default thresholds: 6 commits in 48 h");
}

#[test]
fn init_mines_once_then_retains_the_same_history() {
    let fx = fixture();
    let init = || {
        let out = Command::new(env!("CARGO_BIN_EXE_repocortex"))
            .current_dir(&fx.repo)
            .args(["init", ".", "--no-config", "--db", &fx.store])
            .output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let mut c = db::open_read_only(&fx.store).unwrap().connect().unwrap();
        rows(&mut c, "MATCH (l:Lesson)-[:FROM]->(e:Episode) RETURN l.id AS id,e.id AS ep,l.source AS src,l.commits AS shas,l.closedAt AS closed ORDER BY id")
    };
    let first = init();
    assert!(first.iter().any(|row| row["src"] == "git-mined" && row["shas"].as_array().unwrap().len()>=2));
    assert_eq!(first,init());
    assert!(!fx.repo.join(".mcp.json").exists());
}

#[test]
fn project_commands_share_the_same_bundle_even_before_the_first_commit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, None, &["init", "-q", "-b", "main"]);
    write(root, "sample.rs", "pub fn first() {}");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_repocortex"))
            .current_dir(root)
            .args(args).output().unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    };
    run(&["init", "--no-config"]);
    assert!(root.join(".repocortex/cortex.rl").is_file());
    write(root, ".gitignore", ".repocortex/\n");
    commit(root, "2026-11-01T09:00:00Z", "first commit");
    run(&["index", "."]);
    run(&["mine", "--repo", "."]);
    let mut c = db::open_read_only(root.join(".repocortex/cortex.rl").to_str().unwrap()).unwrap().connect().unwrap();
    assert_eq!(db::scalar_i64(&mut c,"MATCH (c:Commit) RETURN count(c)").unwrap(),1);
    assert!(!root.join("data").exists());
}
