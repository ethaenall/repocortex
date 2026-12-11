//! Freeze analysis at a Git revision. Neither the user's checkout nor their
//! persistent Relate database is touched, even for dirty working trees.
use crate::{
    db, export, indexer, mine,
    review::{self, Corpus, History, Snapshot},
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value as Json};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    process::Command,
};
use tempfile::TempDir;

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<String> {
    let result = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .context("running git")?;
    ensure!(
        result.status.success(),
        "git {} failed: {}",
        args[0],
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(String::from_utf8(result.stdout)?)
}
pub(crate) fn resolve(root: &Path, name: &str) -> Result<String> {
    Ok(git(
        root,
        &[
            "rev-parse",
            "--verify",
            "--end-of-options",
            &format!("{name}^{{commit}}"),
        ],
    )?
    .trim()
    .into())
}
pub(crate) fn diff(root: &Path, base: &str, head: &str) -> Result<Vec<String>> {
    Ok(git(
        root,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            base,
            head,
            "--",
        ],
    )?
    .split_terminator('\0')
    .map(String::from)
    .collect())
}

pub(crate) struct Sandbox {
    _temp: TempDir,
    pub(crate) tree: PathBuf,
    path: String,
}
impl Sandbox {
    pub(crate) fn new(root: &Path) -> Result<Self> {
        let root = root.canonicalize()?;
        ensure!(root.join(".git").exists(), "Pass a Git repository root");
        let temp = tempfile::tempdir()?;
        let tree = temp.path().join("repo");
        git(
            temp.path(),
            &[
                "clone",
                "--quiet",
                "--no-checkout",
                "--shared",
                "--",
                root.to_str().context("Expected UTF-8 path")?,
                "repo",
            ],
        )?;
        let path = temp.path().join("base.rl").to_string_lossy().into_owned();
        Ok(Self {
            _temp: temp,
            tree,
            path,
        })
    }
    fn index(&self, sha: &str, max_commits: usize) -> Result<indexer::IndexSummary> {
        git(&self.tree, &["checkout", "--quiet", "--detach", sha])?;
        indexer::index_repo(
            &self.tree,
            &self.path,
            &indexer::IndexOptions {
                max_commits,
                fresh: true,
            },
        )
    }
}

/// Rebuild a parent graph for each eligible commit, without using the current
/// checkout even for path names. Added paths count as misses when a clue exists.
pub fn validate(root: &Path, rev: &str, limit: usize, max_commits: usize) -> Result<Json> {
    ensure!(limit > 0 && max_commits > 0, "Positive limits required");
    let tip = resolve(root, rev)?;
    let sandbox = Sandbox::new(root)?;
    let mut rows = vec![];
    let mut inspected = 0;
    let mut new_without_clue = 0;
    let mut outside_index = 0;
    let mut sweeps = 0;
    let history = git(
        root,
        &[
            "log",
            "--topo-order",
            "--no-merges",
            "--min-parents=1",
            "--format=%H %P",
            &tip,
            "--",
        ],
    )?;
    for line in history.lines() {
        if rows.len() >= limit {
            break;
        }
        let (sha, parent) = line.split_once(' ').context("Missing parent")?;
        inspected += 1;
        let paths: Vec<_> = diff(root, parent, sha)?
            .into_iter()
            .filter(|p| {
                indexer::parse::language_of(p).is_some()
                    && !p.ends_with(".min.js")
                    && !p.ends_with(".d.ts")
                    && !p
                        .split('/')
                        .rev()
                        .skip(1)
                        .any(|dir| dir.starts_with('.') || indexer::SKIP_DIRS.contains(&dir))
            })
            .collect();
        if paths.len() < 2 {
            continue;
        }
        if paths.len() > 40 {
            sweeps += 1;
            continue;
        }
        let stats = sandbox.index(parent, max_commits)?;
        let db = db::open_read_only(&sandbox.path)?;
        let c = Corpus::load(&mut db.connect()?)?;
        let added: HashSet<String> = git(
            root,
            &[
                "diff",
                "--diff-filter=A",
                "--name-only",
                "-z",
                "--no-renames",
                parent,
                sha,
                "--",
            ],
        )?
        .split_terminator('\0')
        .map(String::from)
        .collect();
        let known: Vec<_> = paths.iter().filter_map(|p| c.file(p)).collect();
        let new: Vec<_> = paths.iter().filter(|p| added.contains(*p)).collect();
        outside_index += paths.len() - known.len() - new.len();
        if known.len() < 2 {
            new_without_clue += new.len();
            continue;
        }
        let h = History::full(&c);
        let local = review::adapt::Local::fit(&c);
        let mut trials = vec![];
        for &target in &known {
            let given: Vec<_> = known.iter().copied().filter(|&g| g != target).collect();
            let input: Vec<_> = given.iter().map(|&i| c.paths[i].clone()).collect();
            let prediction = local.predict(&c, &input);
            let local_rank = prediction["top"]
                .as_array()
                .unwrap()
                .iter()
                .position(|e| e["file"] == c.paths[target])
                .map(|i| i + 1);
            let ranked = review::rank(&c, &h, &given);
            let baseline = |score: fn(&review::Candidate) -> f64| {
                let mut list: Vec<_> = ranked.iter().filter(|e| score(e) > 0.).collect();
                list.sort_by(|a, b| {
                    score(b)
                        .total_cmp(&score(a))
                        .then(c.paths[a.file].cmp(&c.paths[b.file]))
                });
                list.iter().position(|e| e.file == target).map(|i| i + 1)
            };
            let model = ranked.iter().position(|e| e.file == target).map(|i| i + 1);
            let imports = baseline(|e| e.import_links as f64);
            let git = baseline(|e| e.cochange);
            let shown = review::review_order(ranked)
                .iter()
                .position(|e| e.file == target)
                .map(|i| i + 1);
            trials.push(json!({"file":c.paths[target],"model":model,"imports":imports,"git":git,"review":shown,"local":local_rank}));
        }
        for path in new {
            trials.push(json!({"file":path,"new":true,"model":null,"imports":null,"git":null,"review":null,"local":null}));
        }
        rows.push(json!({"sha":sha,"parent":parent,"samples":local.samples,"nodes":stats.nodes,"edges":stats.edges,"trials":trials,"snapshot":Snapshot::new(&c)}));
    }
    Ok(
        json!({"tip":tip,"limit":limit,"history":max_commits,"inspected":inspected,"added_in_ineligible":new_without_clue,
        "outside_index":outside_index,"sweeps":sweeps,"cases":rows}),
    )
}

pub fn save(out: &Path, value: &Json) -> Result<()> {
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    serde_json::to_writer(&mut staged, value)?;
    staged.persist_noclobber(out).map_err(|e| {
        anyhow::anyhow!(
            "Cannot save {} (choose an unused --out path): {}",
            out.display(),
            e.error
        )
    })?;
    Ok(())
}
/// Compare a branch to its merge base. Use pre-image lines so additions or
/// line moves cannot shift a hunk onto an unrelated caller.
pub fn pr(
    root: &Path,
    base: &str,
    head: &str,
    max_commits: usize,
    out: Option<&Path>,
) -> Result<Json> {
    pr_with_tests(root, base, head, max_commits, out, TestInput::default())
}

#[derive(Default)]
pub struct TestInput<'a> {
    pub failed: &'a [String],
    pub junit: Option<&'a str>,
    pub rerun: Option<&'a str>,
}

pub fn pr_with_tests(
    root: &Path,
    base: &str,
    head: &str,
    max_commits: usize,
    out: Option<&Path>,
    tests: TestInput<'_>,
) -> Result<Json> {
    ensure!(max_commits > 0, "Positive history limit required");
    let target = resolve(root, base)?;
    let head = resolve(root, head)?;
    let base = git(root, &["merge-base", &target, &head])?
        .trim()
        .to_owned();
    let diff = diff(root, &base, &head)?;
    let sandbox = Sandbox::new(root)?;
    sandbox.index(&base, max_commits)?;
    let db = db::open(&sandbox.path)?;
    let mut c = db.connect()?;
    mine::mine(
        &mut c,
        &sandbox.tree,
        &mine::MineOptions {
            max_commits,
            ..Default::default()
        },
    )?;
    let mut result = review::review_tests(
        &mut c,
        &diff,
        tests.failed,
        tests.junit,
        tests.rerun,
        &mut None,
    )?;
    let known: Vec<String> = serde_json::from_value(result["files"].clone())?;
    let mut impacts = vec![];
    let hunk = regex::Regex::new(r"(?m)^@@ -(\d+)(?:,(\d+))? \+")?;
    let symbols=db::rows(&mut c,
        "MATCH (f:File)-[:CONTAINS]->(s:Symbol) WHERE f.path IN $paths RETURN s.id AS id, s.name AS name, s.line AS line, f.path AS file ORDER BY file,line,id",
        db::params(vec![("paths",db::list(known.iter().map(db::s).collect()))]))?;
    for path in &known {
        let patch = git(
            root,
            &[
                "--literal-pathspecs",
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
                "--unified=0",
                &base,
                &head,
                "--",
                path,
            ],
        )?;
        let ranges: Vec<_> = hunk
            .captures_iter(&patch)
            .map(|m| {
                let from = m[1].parse::<u64>().unwrap();
                let n = m.get(2).map_or(1, |v| v.as_str().parse::<u64>().unwrap());
                from..from + n
            })
            .collect();
        for s in symbols.iter().filter(|s| {
            s["file"] == *path
                && ranges
                    .iter()
                    .any(|r| r.contains(&s["line"].as_u64().unwrap_or(0)))
        }) {
            let mut callers=db::rows(&mut c,
                "MATCH (s:Symbol {id:$id})<-[:CALLS]-(a:Symbol)<-[:CONTAINS]-(f:File) RETURN DISTINCT f.path AS file, a.name AS name, a.line AS line ORDER BY file,line,name",
                db::params(vec![("id",db::s(s["id"].as_str().unwrap()))]))?;
            for a in &mut callers {
                a["included"] = json!(known.iter().any(|p| a["file"] == *p));
            }
            if !callers.is_empty() {
                impacts
                    .push(json!({"file":path,"name":s["name"],"line":s["line"],"callers":callers}));
            }
        }
    }
    if result["verdict"] == "OK"
        && impacts.iter().any(|s| {
            s["callers"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["included"] == false)
        })
    {
        result["verdict"] = json!("CHECK");
    }
    result["range"] = json!({"base":base,"head":head,"target":target,"impacts":impacts});
    if let Some(path) = out {
        let mut v = export::export(&mut c, &export::ExportOptions::default())?;
        v["meta"]["original_changes"] = result["files"].clone();
        v["meta"]["changed"] = result["files"].clone();
        v["meta"]["skipped"] = result["unknown_files"].clone();
        v["meta"]["source"] = json!(root
            .canonicalize()?
            .file_name()
            .unwrap_or_default()
            .to_string_lossy());
        v["meta"]["store"] = Json::Null;
        v["meta"]["range"] = result["range"].clone();
        save(path, &v)?;
    }
    Ok(result)
}

pub fn markdown(r: &Json) -> String {
    let items = |v: &Json| v.as_array().cloned().unwrap_or_default();
    let code = |v: &Json| {
        format!(
            "`{}`",
            v.as_str()
                .unwrap_or_default()
                .replace('`', "′")
                .replace(['\r', '\n'], " ")
        )
    };
    let mut lines = vec![
        format!(
            "## RepoCortex · {}",
            r["verdict"].as_str().unwrap_or_default()
        ),
        format!(
            "Merge base {} → {}  ",
            code(&r["range"]["base"]),
            code(&r["range"]["head"])
        ),
        format!(
            "{} indexed changes · {} direct importers · {} candidates",
            items(&r["files"]).len(),
            r["direct_dependents"],
            r["candidates_scored"]
        ),
        String::new(),
    ];
    if let Some(j) = r.get("junit") {
        lines.push(format!(
            "**JUnit** · {} passed, {} failed, {} skipped, {} failures without a file match",
            j["passed"], j["failed"], j["skipped"], j["unmatched"]
        ));
        if j["comparison"].is_object() {
            let d = &j["comparison"];
            lines.push(format!(
                "Rerun · {} now passing, {} still failing, {} new failures, {} unverified",
                d["fixed"], d["still_failing"], d["new_failures"], d["unverified"]
            ));
        }
        lines.push(String::new());
    }
    if let Some(d) = r
        .get("diagnosis")
        .filter(|d| d["matched_files"] != 0 || d["unknown_inputs"] != 0)
    {
        lines.push(format!(
            "### Failure evidence · {} matched test files, {} unknown",
            d["matched_files"], d["unknown_inputs"]
        ));
        for f in items(&d["inspect"]) {
            lines.push(format!("- [ ] Inspect {}", code(&f)));
        }
        for row in items(&d["top"]) {
            let commits = items(&row["commits"]);
            if !commits.is_empty() {
                lines.push(format!(
                    "- {} · {} shared commits with {} · latest {}",
                    code(&row["file"]),
                    commits.len(),
                    items(&row["tests"])
                        .iter()
                        .map(code)
                        .collect::<Vec<_>>()
                        .join(", "),
                    code(&commits[0])
                ));
            }
            for route in items(&row["import_paths"]) {
                lines.push(format!(
                    "- Import path · {}",
                    items(&route)
                        .iter()
                        .map(code)
                        .collect::<Vec<_>>()
                        .join(" → ")
                ));
            }
        }
        for f in items(&d["unexplained"]) {
            lines.push(format!("- No link in the top five for {}", code(&f)));
        }
        lines.push(String::new());
    }
    for file in items(&r["files"]) {
        lines.push(format!("- {}", code(&file)));
    }
    for file in items(&r["unknown_files"]) {
        lines.push(format!("- Outside the base index · {}", code(&file)));
    }
    lines.push("\n### Callers of edited declarations\n".into());
    let impacts = items(&r["range"]["impacts"]);
    if impacts.is_empty() {
        lines.push("No resolved calls to edited declaration lines.".into());
    }
    for s in impacts {
        lines.push(format!(
            "\n{} in {} L{} (base)",
            code(&s["name"]),
            code(&s["file"]),
            s["line"]
        ));
        for a in items(&s["callers"]) {
            lines.push(format!(
                "- {} {} in {} L{}",
                if a["included"] == true {
                    "In diff"
                } else {
                    "[ ] Check"
                },
                code(&a["name"]),
                code(&a["file"]),
                a["line"]
            ));
        }
    }
    if r["local"]["fitted"] == true {
        lines.push(format!(
            "\n### Repository fit · {} historical examples\n",
            r["local"]["samples"]
        ));
        for (i, row) in items(&r["local"]["top"]).iter().enumerate() {
            let drivers = items(&row["drivers"])
                .iter()
                .filter_map(Json::as_str)
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(format!(
                "{}. {} · original #{} · {}",
                i + 1,
                code(&row["file"]),
                row["rank"],
                drivers
            ));
        }
    }
    lines.push("\n### Check before merging\n".into());
    // An important hidden partner can sit far below the model cutoff.
    // Report the independent alert list plus the top five model predictions.
    let mut rows = items(&r["hidden_partners"]);
    let mut ranked = items(&r["likely_missing"]);
    ranked.sort_by_key(|c| c["rank"].as_u64());
    rows.extend(ranked.into_iter().take(5).filter(|c| c["hidden"] != true));
    if rows.is_empty() {
        lines.push("No ranked candidates.".into());
    }
    for row in &rows {
        let why = items(&row["why"])
            .iter()
            .filter_map(Json::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "- [ ] {} · model #{} · {}{}",
            code(&row["file"]),
            row["rank"],
            if row["hidden"] == true {
                "Git only · "
            } else {
                ""
            },
            why
        ));
        for pair in items(&row["evidence"]).iter().take(3) {
            let recent = items(&pair["recent_commits"])
                .iter()
                .map(code)
                .collect::<Vec<_>>()
                .join(" ");
            lines.push(format!(
                "  - {} · {} joint commits · {}",
                code(&pair["file"]),
                pair["count"],
                recent
            ));
        }
    }
    lines.push("\n### Test plan\n".into());
    for t in items(&r["test_plan"]["tests"]) {
        lines.push(format!(
            "- [ ] {} → {}",
            code(&t["file"]),
            items(&t["links"])
                .iter()
                .map(|e| code(&e["file"]))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    for p in items(&r["test_plan"]["unmatched"]) {
        lines.push(format!("- [ ] Manually check {}", code(&p)));
    }
    for w in items(&r["warnings"]) {
        lines.push(format!(
            "- {} · {} · {}",
            code(&w["severity"]),
            code(&w["file"]),
            code(&w["summary"])
        ));
    }
    lines.push(
        "\nSuggestions use the merge-base graph. Check the diff before acting. Tests have not run."
            .into(),
    );
    lines.join("\n")
}
