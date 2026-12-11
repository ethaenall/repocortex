//! `mine`: real agent lessons extracted from the repository's own git history.
//!
//! The hand-written seeds in [`crate::seed`] show what agent memory looks
//! like; this module fills the store with lessons that are grounded in what
//! actually happened in the indexed repository. Every mined lesson carries
//! its provenance (commit shas, dates, authors, a verbatim message excerpt and
//! the reason the commits were linked), `source: "git-mined"`, a stable id
//! (hash of rule + shas + file, so mining is idempotent) and the same
//! bi-temporal supersession as any other lesson: a later event on the same
//! `(file, slot)` closes the earlier lesson at the later commit's date and
//! links `SUPERSEDES`, so time travel replays how the beliefs changed over the
//! repository's real timeline.
//!
//! Rules (deterministic, no LLM; summaries are templates filled from data):
//!
//! * **revert**: a commit titled `revert…` / `Revert "…"` or whose body says
//!   `This reverts commit <sha>`. The original is the named sha, the commit
//!   with the quoted subject, or the latest earlier commit sharing a ticket id
//!   and files. One lesson per core file both commits changed, with the
//!   revert's release note / body as the "why".
//! * **fixup**: a `fix` commit F that follows an earlier change O (within
//!   `link_window_hours`), shares indexed files with it, and is *linked* to
//!   it by evidence: a shared ticket/ADR id that is not an umbrella id, a PR
//!   reference (`#N` in F's title naming O's PR), or two or more rare title
//!   words in common. One lesson per shared core file. Repeated fix-ups of
//!   the same file supersede each other and accumulate their history.
//! * **missed-partner**: inside a fixup (or an explicit follow-up/review
//!   commit), F changes a file B that O did not, and B co-changes with a file
//!   A of O over the whole history (confidence >= 0.3). The lesson sits on A:
//!   "when you change A, check B" (the hidden-trap story, measured).
//! * **churn**: a file changed by >= `churn_min` commits within
//!   `churn_window_hours`. Later bursts on the same file supersede earlier ones.
//! * **ticket**: a non-umbrella ticket id carried by >= 2 commits landed at
//!   least 12 h apart, on the files two or more of its commits changed.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};
use regex::Regex;
use relate::Connection;
use serde::Serialize;
use serde_json::{json, Value as Json};

use crate::db::{self, params, s};
use crate::memory::{self, LessonInput, Provenance};

pub const SOURCE: &str = "git-mined";
pub const AGENT: &str = "git-miner";

#[derive(Debug, Clone)]
pub struct MineOptions {
    /// Newest N commits of `git log` to read.
    pub max_commits: usize,
    /// Max distance between a change and the follow-up linked to it.
    pub link_window_hours: i64,
    pub churn_window_hours: i64,
    pub churn_min: usize,
    /// Keep the N largest churn bursts.
    pub max_churn: usize,
    /// Keep the N best multi-commit ticket stories.
    pub max_tickets: usize,
    /// An id carried by more commits than this is an umbrella (epic, ADR
    /// family): it does not link two commits on its own.
    pub umbrella_commits: usize,
    /// Commits touching more indexed files than this are sweeping changes:
    /// skipped as evidence (same cap as the co-change indexer).
    pub max_files_per_commit: usize,
    /// Compute everything, write nothing.
    pub dry_run: bool,
}

impl Default for MineOptions {
    fn default() -> Self {
        Self {
            max_commits: 5000,
            link_window_hours: 168,
            churn_window_hours: 48,
            churn_min: 6,
            max_churn: 30,
            max_tickets: 25,
            umbrella_commits: 8,
            max_files_per_commit: 40,
            dry_run: false,
        }
    }
}

#[derive(Debug, Clone)]
struct Commit {
    sha: String,
    author: String,
    ts: i64,
    subject: String,
    body: String,
    /// indexed files with lines changed, most changed first
    files: Vec<(String, u64)>,
}

impl Commit {
    fn has(&self, f: &str) -> bool {
        self.files.iter().any(|(p, _)| p == f)
    }
    fn short(&self) -> &str {
        &self.sha[..self.sha.len().min(8)]
    }
    fn date(&self) -> String {
        iso(self.ts)[..10].to_string()
    }
}

/// One mined lesson before it is written.
#[derive(Debug, Clone, Serialize)]
pub struct Mined {
    pub id: String,
    pub kind: String,
    pub file: String,
    pub slot: String,
    pub error_type: String,
    pub severity: String,
    pub at: String,
    pub summary: String,
    pub commits: Vec<String>,
    pub commit_dates: Vec<String>,
    pub authors: Vec<String>,
    pub evidence: String,
    pub link: String,
    #[serde(skip)]
    ts: i64,
    #[serde(skip)]
    task: String,
    /// focused text for the embedding (titles + note + file), see [`Provenance::embed_text`]
    #[serde(skip)]
    embed: String,
}

fn iso(ts: i64) -> String {
    let full = db::iso_from_unix(ts, 0);
    format!("{}Z", &full[..19])
}

/// FNV-1a 64: stable ids across runs and platforms.
fn fnv(parts: &[&str]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for p in parts {
        for b in p.bytes().chain(std::iter::once(0x1f)) {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    format!("{:012x}", h & 0xffff_ffff_ffff)
}

fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn is_test(path: &str) -> bool {
    let b = base(path);
    path.contains("/tests/")
        || path.contains("/test/")
        || path.starts_with("tests/")
        || b.starts_with("test_")
        || b.starts_with("tests_")
        || b.ends_with("_test.go")
        || b.ends_with("_tests.rs")
        || b == "tests.rs"
        || b.contains(".test.")
        || b.contains(".spec.")
}

fn clip(text: &str, n: usize) -> String {
    let t: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() <= n {
        return t;
    }
    let cut: String = t.chars().take(n).collect();
    let cut = match cut.rfind(' ') {
        Some(i) if i > n / 2 => cut[..i].to_string(),
        _ => cut,
    };
    format!("{}…", cut.trim_end_matches([',', ';', ':', '.']))
}

fn hours(a: i64, b: i64) -> String {
    let h = (b - a).max(0) as f64 / 3600.0;
    if h < 1.0 {
        format!("{} min", ((b - a).max(0) / 60).max(1))
    } else if h < 48.0 {
        format!("{h:.0} h")
    } else {
        format!("{:.1} days", h / 24.0)
    }
}

struct Rx {
    conventional: Regex,
    ids: Regex,
    pr_suffix: Regex,
    pr_ref: Regex,
    word: Regex,
    reverts: Regex,
    revert_quoted: Regex,
    severe: Regex,
    followup: Regex,
    fixlike: Regex,
}

impl Rx {
    fn new() -> Self {
        Self {
            conventional: Regex::new(r"^([a-z]+)(\([^)]*\))?!?:\s*").unwrap(),
            ids: Regex::new(r"\b[A-Z][A-Z0-9]+-[0-9]{2,}\b").unwrap(),
            pr_suffix: Regex::new(r"\s*\(#(\d+)\)\s*$").unwrap(),
            pr_ref: Regex::new(r"#(\d+)").unwrap(),
            word: Regex::new(r"[A-Za-z_][A-Za-z0-9_\-]{2,}").unwrap(),
            reverts: Regex::new(r"(?i)this reverts commit ([0-9a-f]{7,40})").unwrap(),
            revert_quoted: Regex::new(r#"^Revert "(.+)"\s*$"#).unwrap(),
            severe: Regex::new(r"(?i)\b(panic\w*|crash\w*|hang|hangs|deadlock\w*|corrupt\w*|data loss|lose|loses|lost|silently|unsound\w*|overflow\w*|leak\w*|wrong (?:result|answer|row)s?|abort\w*)\b").unwrap(),
            followup: Regex::new(r"(?i)follow[- ]?ups?\b|\bfindings\b|\breview\b").unwrap(),
            fixlike: Regex::new(r"(?i)^(hot)?fix|\bregression\b").unwrap(),
        }
    }

    fn kind<'a>(&self, subject: &'a str) -> &'a str {
        self.conventional.captures(subject).and_then(|c| c.get(1)).map(|m| m.as_str()).unwrap_or("")
    }

    fn is_fix(&self, subject: &str) -> bool {
        let k = self.kind(subject);
        k == "fix" || k == "hotfix" || (k.is_empty() && self.fixlike.is_match(subject))
    }

    fn is_revert(&self, c: &Commit) -> bool {
        let k = self.kind(&c.subject);
        k == "revert" || c.subject.to_lowercase().starts_with("revert") || self.reverts.is_match(&c.body)
    }

    fn ids(&self, subject: &str) -> BTreeSet<String> {
        self.ids.find_iter(subject).map(|m| m.as_str().to_string()).filter(|i| !i.starts_with("UTF")).collect()
    }

    fn pr(&self, subject: &str) -> Option<String> {
        self.pr_suffix.captures(subject).map(|c| c[1].to_string())
    }

    /// Title words (no type prefix, ids or PR number), lower-cased.
    fn words(&self, subject: &str) -> BTreeSet<String> {
        const STOP: &[&str] = &[
            "the", "and", "for", "its", "not", "one", "with", "from", "that", "this", "when", "into", "per", "every",
            "each", "than", "via", "under", "over", "but", "are", "can", "does", "add", "use", "new", "all", "now",
            "own", "out", "off", "any", "only", "too", "also", "has", "have", "make", "makes", "keep", "keeps",
            "instead", "before", "after", "their", "them", "they", "what", "which", "who", "how", "fix", "fixes",
        ];
        let t = self.conventional.replace(subject, "");
        let t = self.pr_suffix.replace(&t, "");
        let t = self.ids.replace_all(&t, "");
        self.word
            .find_iter(&t)
            .map(|m| m.as_str().to_lowercase())
            .filter(|w| !STOP.contains(&w.as_str()))
            .collect()
    }

    /// Title without the trailing `(#123)` PR number.
    fn title(&self, subject: &str) -> String {
        self.pr_suffix.replace(subject, "").to_string()
    }
}

fn git(repo: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git").arg("-C").arg(repo).args(args).output().context("running git")?;
    if !out.status.success() {
        bail!("git {:?} failed: {}", args, String::from_utf8_lossy(&out.stderr));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn read_commits(repo: &Path, max: usize, indexed: &HashSet<String>) -> Result<Vec<Commit>> {
    if !repo.join(".git").exists() {
        bail!("{} is not a git repository", repo.display());
    }
    let log = git(
        repo,
        &[
            "log",
            "-n",
            &max.to_string(),
            "--no-merges",
            "--no-renames",
            "--numstat",
            "--format=%x1e%H%x1f%an%x1f%at%x1f%s%x1f%b%x1d",
        ],
    )?;
    let mut out = Vec::new();
    for block in log.split('\x1e').filter(|b| !b.trim().is_empty()) {
        let (head, names) = block.split_once('\x1d').unwrap_or((block, ""));
        let p: Vec<&str> = head.splitn(5, '\x1f').collect();
        if p.len() < 5 {
            continue;
        }
        let mut files: Vec<(String, u64)> = names
            .lines()
            .filter_map(|l| {
                let mut it = l.splitn(3, '\t');
                let a = it.next()?.trim().parse::<u64>().unwrap_or(0);
                let d = it.next()?.trim().parse::<u64>().unwrap_or(0);
                let path = it.next()?.trim();
                indexed.contains(path).then(|| (path.to_string(), a + d))
            })
            .collect();
        files.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        out.push(Commit {
            sha: p[0].to_string(),
            author: p[1].to_string(),
            ts: p[2].trim().parse().unwrap_or(0),
            subject: p[3].trim().to_string(),
            body: p[4].trim().to_string(),
            files,
        });
    }
    // oldest first; git log order (newest first) breaks timestamp ties
    out.reverse();
    out.sort_by_key(|c| c.ts);
    Ok(out)
}

/// The human "why" of a commit: what its `.changes/*.md` release note adds
/// (Relate keeps one per PR), else the first prose paragraph of the body.
fn note(repo: &Path, c: &Commit, n: usize) -> String {
    if let Ok(diff) = git(repo, &["show", "--format=", "--unified=0", "--no-color", &c.sha, "--", ".changes", "CHANGELOG.md"]) {
        let added: Vec<&str> = diff
            .lines()
            .filter(|l| l.starts_with('+') && !l.starts_with("+++"))
            .map(|l| l[1..].trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();
        if !added.is_empty() {
            return clip(&added.join(" ").trim_start_matches("- ").replace('`', ""), n);
        }
    }
    let para = c
        .body
        .split("\n\n")
        .map(str::trim)
        .find(|p| {
            let l = p.to_lowercase();
            !p.is_empty()
                && !l.starts_with("co-authored-by")
                && !l.starts_with("signed-off-by")
                && !l.starts_with("this reverts commit")
                && !p.starts_with('🤖')
                && !p.starts_with("## ")
        })
        .unwrap_or("");
    clip(&para.replace('`', ""), n)
}

struct History {
    commits: Vec<Commit>,
    churn: HashMap<String, u32>,
    pairs: HashMap<(String, String), u32>,
    id_df: HashMap<String, usize>,
    word_df: HashMap<String, usize>,
}

impl History {
    fn new(commits: Vec<Commit>, rx: &Rx, max_files: usize) -> Self {
        let mut churn: HashMap<String, u32> = HashMap::new();
        let mut pairs: HashMap<(String, String), u32> = HashMap::new();
        let mut id_df: HashMap<String, usize> = HashMap::new();
        let mut word_df: HashMap<String, usize> = HashMap::new();
        for c in &commits {
            for i in rx.ids(&c.subject) {
                *id_df.entry(i).or_default() += 1;
            }
            for w in rx.words(&c.subject) {
                *word_df.entry(w).or_default() += 1;
            }
            if c.files.len() > max_files {
                continue;
            }
            let fs: BTreeSet<&str> = c.files.iter().map(|(p, _)| p.as_str()).collect();
            for f in &fs {
                *churn.entry(f.to_string()).or_default() += 1;
            }
            let v: Vec<&str> = fs.into_iter().collect();
            for i in 0..v.len() {
                for j in i + 1..v.len() {
                    *pairs.entry((v[i].to_string(), v[j].to_string())).or_default() += 1;
                }
            }
        }
        Self { commits, churn, pairs, id_df, word_df }
    }

    /// (shared commits, confidence) with the indexer's conservative rule.
    fn coupling(&self, a: &str, b: &str) -> (u32, f64) {
        let k = if a < b { (a.to_string(), b.to_string()) } else { (b.to_string(), a.to_string()) };
        let n = self.pairs.get(&k).copied().unwrap_or(0);
        if n < 2 {
            return (n, 0.0);
        }
        let ca = self.churn.get(a).copied().unwrap_or(1).max(1) as f64;
        let cb = self.churn.get(b).copied().unwrap_or(1).max(1) as f64;
        (n, ((n as f64 / ca.max(cb)) * 100.0).round() / 100.0)
    }
}

/// Why `f` follows up `o`, if anything links them beyond touching the same files.
fn link(rx: &Rx, h: &History, o: &Commit, f: &Commit, umbrella: usize) -> Option<String> {
    let shared: Vec<String> = rx
        .ids(&f.subject)
        .intersection(&rx.ids(&o.subject))
        .filter(|i| h.id_df.get(*i).copied().unwrap_or(0) <= umbrella)
        .cloned()
        .collect();
    if !shared.is_empty() {
        return Some(format!("same ticket {}", shared.join(", ")));
    }
    if let Some(pr) = rx.pr(&o.subject) {
        let own = rx.pr(&f.subject);
        let title = rx.title(&f.subject);
        if rx.pr_ref.captures_iter(&title).any(|c| c[1] == *pr && own.as_deref() != Some(&c[1])) {
            return Some(format!("names PR #{pr}"));
        }
    }
    let rare: Vec<String> = rx
        .words(&f.subject)
        .intersection(&rx.words(&o.subject))
        .filter(|w| h.word_df.get(*w).copied().unwrap_or(0) <= 6)
        .cloned()
        .collect();
    if rare.len() >= 2 {
        return Some(format!("shared title words {}", rare.iter().map(|w| format!("'{w}'")).collect::<Vec<_>>().join(", ")));
    }
    None
}

fn quote(rx: &Rx, c: &Commit, n: usize) -> String {
    format!("'{}'", clip(&rx.title(&c.subject), n))
}

fn prov_of(cs: &[&Commit]) -> (Vec<String>, Vec<String>, Vec<String>) {
    (
        cs.iter().map(|c| c.sha.clone()).collect(),
        cs.iter().map(|c| iso(c.ts)).collect(),
        cs.iter().map(|c| c.author.clone()).collect(),
    )
}

/// Pick up to `n` lesson targets out of `files`: source before tests, then
/// by lines changed in `by`.
fn targets(files: &[String], by: &Commit, n: usize) -> Vec<String> {
    let lines = |f: &str| by.files.iter().find(|(p, _)| p == f).map(|(_, l)| *l).unwrap_or(0);
    let mut v: Vec<&String> = files.iter().collect();
    v.sort_by(|a, b| is_test(a).cmp(&is_test(b)).then(lines(b).cmp(&lines(a))).then(a.cmp(b)));
    v.into_iter().take(n).cloned().collect()
}

struct Ctx<'a> {
    rx: Rx,
    h: History,
    repo: &'a Path,
    opts: &'a MineOptions,
    notes: HashMap<String, String>,
}

impl Ctx<'_> {
    /// Release note of commit `i`, clipped to `len` characters (cached).
    fn note(&mut self, i: usize, len: usize) -> String {
        let c = &self.h.commits[i];
        if let Some(n) = self.notes.get(&c.sha) {
            return n.clone();
        }
        let n = note(self.repo, c, len);
        self.notes.insert(c.sha.clone(), n.clone());
        n
    }
}

fn reverts(cx: &mut Ctx) -> Vec<Mined> {
    let mut out = Vec::new();
    for ri in 0..cx.h.commits.len() {
        if !cx.rx.is_revert(&cx.h.commits[ri]) {
            continue;
        }
        let r = &cx.h.commits[ri];
        let named = cx.rx.reverts.captures(&r.body).map(|c| c[1].to_string());
        let quoted = cx.rx.revert_quoted.captures(&r.subject).map(|c| c[1].to_string());
        let rids: BTreeSet<String> = cx.rx.ids(&r.subject);
        let orig = (0..ri).rev().find(|&i| {
            let o = &cx.h.commits[i];
            if cx.rx.is_revert(o) {
                return false;
            }
            if let Some(sha) = &named {
                return o.sha.starts_with(sha.as_str());
            }
            if let Some(q) = &quoted {
                return o.subject == *q;
            }
            !rids.is_disjoint(&cx.rx.ids(&o.subject)) && o.files.iter().any(|(p, _)| r.has(p))
        });
        let Some(oi) = orig else { continue };
        let why = cx.note(ri, 420);
        let (r, o) = (&cx.h.commits[ri], &cx.h.commits[oi]);
        let shared: Vec<String> = o.files.iter().filter(|(p, _)| r.has(p)).map(|(p, _)| p.clone()).collect();
        let link = match (&named, &quoted) {
            (Some(s), _) => format!("revert body names {}", &s[..s.len().min(8)]),
            (_, Some(_)) => "revert quotes the original title".to_string(),
            _ => format!("same ticket {}", rids.into_iter().collect::<Vec<_>>().join(", ")),
        };
        let n_shared = shared.len();
        for file in targets(&shared, r, 4) {
            let mut summary = format!(
                "Reverted change: {} ({}, {}) {} changed {} and was reverted {} later by {} ({}) {}.",
                o.short(), o.date(), o.author, quote(&cx.rx, o, 110), base(&file),
                hours(o.ts, r.ts), r.short(), r.date(), quote(&cx.rx, r, 90)
            );
            if !why.is_empty() {
                summary += &format!(" Why: {why}");
            }
            summary += &format!(
                " The revert touched {n_shared} files the original changed; read both commits before reviving this approach here."
            );
            let (commits, commit_dates, authors) = prov_of(&[o, r]);
            out.push(Mined {
                id: format!("mined-revert-{}", fnv(&["revert", &o.sha, &r.sha, &file])),
                kind: "revert".into(),
                slot: "git.revert".into(),
                error_type: "reverted-change".into(),
                severity: "high".into(),
                at: iso(r.ts),
                ts: r.ts,
                task: cx.rx.title(&r.subject),
                embed: format!("reverted change revert {} {} {}", cx.rx.title(&o.subject), cx.rx.title(&r.subject), clip(&why, 160)),
                summary,
                commits,
                commit_dates,
                authors,
                evidence: format!("{} | {}", cx.rx.title(&r.subject), why),
                link: link.clone(),
                file,
            });
        }
    }
    out
}

/// (follow-up index, original index, link reason) for every linked pair.
fn follow_ups(cx: &Ctx) -> Vec<(usize, usize, String)> {
    let c = &cx.h.commits;
    let win = cx.opts.link_window_hours * 3600;
    let mut out = Vec::new();
    for fi in 0..c.len() {
        let f = &c[fi];
        if f.files.is_empty() || f.files.len() > cx.opts.max_files_per_commit || cx.rx.is_revert(f) {
            continue;
        }
        for oi in (0..fi).rev() {
            let o = &c[oi];
            if f.ts - o.ts > win {
                break;
            }
            if o.files.is_empty() || o.files.len() > cx.opts.max_files_per_commit * 3 / 2 || cx.rx.is_revert(o) {
                continue;
            }
            if !o.files.iter().any(|(p, _)| f.has(p)) {
                continue;
            }
            if let Some(why) = link(&cx.rx, &cx.h, o, f, cx.opts.umbrella_commits) {
                out.push((fi, oi, why));
                break;
            }
        }
    }
    out
}

fn fixups(cx: &mut Ctx, pairs: &[(usize, usize, String)]) -> Vec<Mined> {
    let mut out = Vec::new();
    // file -> earlier fix-ups (short sha, date) for the accumulating summary
    let mut seen: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (fi, oi, why) in pairs {
        if !cx.rx.is_fix(&cx.h.commits[*fi].subject) {
            continue;
        }
        let what = cx.note(*fi, 240);
        let (f, o) = (&cx.h.commits[*fi], &cx.h.commits[*oi]);
        let shared: Vec<String> = o.files.iter().filter(|(p, _)| f.has(p)).map(|(p, _)| p.clone()).collect();
        let severe = cx.rx.severe.is_match(&what) || cx.rx.severe.is_match(&f.subject);
        // a fix-up story is about code: pairs that only share test files are skipped
        let shared: Vec<String> = shared.into_iter().filter(|p| !is_test(p)).collect();
        let repeat = cx.rx.is_fix(&o.subject);
        for file in targets(&shared, f, 2) {
            let prior = seen.entry(file.clone()).or_default();
            let okind = match cx.rx.kind(&o.subject) {
                "" => "change".to_string(),
                k => k.to_string(),
            };
            let mut summary = if repeat {
                format!(
                    "Repeat fix: {} ({}, {}) {} fixed {}; {} later {} {} fixed the same file again ({}).",
                    o.short(), o.date(), o.author, quote(&cx.rx, o, 110), base(&file),
                    hours(o.ts, f.ts), f.short(), quote(&cx.rx, f, 110), why
                )
            } else {
                format!(
                    "Fix after a {okind}: {} ({}, {}) {} changed {}; {} later {} {} fixed the same file ({}).",
                    o.short(), o.date(), o.author, quote(&cx.rx, o, 110), base(&file),
                    hours(o.ts, f.ts), f.short(), quote(&cx.rx, f, 110), why
                )
            };
            if !what.is_empty() {
                summary += &format!(" Release note: {what}");
            }
            if !prior.is_empty() {
                let list: Vec<String> = prior.iter().rev().take(3).map(|(s, d)| format!("{s} ({d})")).collect();
                summary += &format!(" Linked fix #{} on this file so far; earlier: {}.", prior.len() + 1, list.join(", "));
            }
            let severity = if severe || prior.len() >= 2 { "high" } else { "medium" };
            let (commits, commit_dates, authors) = prov_of(&[o, f]);
            out.push(Mined {
                id: format!("mined-fixup-{}", fnv(&["fixup", &o.sha, &f.sha, &file])),
                kind: "fixup".into(),
                slot: "git.fixup".into(),
                error_type: "regression".into(),
                severity: severity.into(),
                at: iso(f.ts),
                ts: f.ts,
                task: cx.rx.title(&f.subject),
                embed: format!("regression fix {} {} {}", cx.rx.title(&o.subject), cx.rx.title(&f.subject), clip(&what, 160)),
                summary,
                commits,
                commit_dates,
                authors,
                evidence: if what.is_empty() { cx.rx.title(&f.subject) } else { format!("{} | {}", cx.rx.title(&f.subject), what) },
                link: why.clone(),
                file: file.clone(),
            });
            prior.push((f.short().to_string(), f.date()));
        }
    }
    out
}

fn missed_partners(cx: &mut Ctx, conn: &mut Connection, pairs: &[(usize, usize, String)]) -> Result<Vec<Mined>> {
    let mut out = Vec::new();
    let mut times: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
    for (fi, oi, why) in pairs {
        let (f, o) = (&cx.h.commits[*fi], &cx.h.commits[*oi]);
        let fix = cx.rx.is_fix(&f.subject);
        if !fix && !cx.rx.followup.is_match(&f.subject) {
            continue;
        }
        let min_conf = if fix { 0.3 } else { 0.4 };
        // best (A in O, B in F \ O) pairs by coupling
        let mut cands: Vec<(String, String, u32, f64)> = Vec::new();
        for (b, _) in f.files.iter().filter(|(p, _)| !o.has(p) && !is_test(p)) {
            let best = o
                .files
                .iter()
                .filter(|(a, _)| !is_test(a))
                .map(|(a, _)| (a.clone(), cx.h.coupling(a, b)))
                .filter(|(_, (n, c))| *n >= 3 && *c >= min_conf)
                .max_by(|x, y| x.1 .1.partial_cmp(&y.1 .1).unwrap().then(y.0.cmp(&x.0)));
            if let Some((a, (n, c))) = best {
                cands.push((a, b.clone(), n, c));
            }
        }
        cands.sort_by(|x, y| y.3.partial_cmp(&x.3).unwrap().then(x.1.cmp(&y.1)));
        for (a, b, n, conf) in cands.into_iter().take(2) {
            let linked = static_link(conn, &a, &b)?;
            let (f, o) = (&cx.h.commits[*fi], &cx.h.commits[*oi]);
            let prior = times.entry((a.clone(), b.clone())).or_default();
            let mut summary = format!(
                "Missed partner: {} ({}, {}) {} changed {} but not {}; {} later {} {} {} {} too ({}). \
                 The two files changed together in {n} commits (confidence {conf:.2}){}. When you change {}, check {}.",
                o.short(), o.date(), o.author, quote(&cx.rx, o, 90), base(&a), b,
                hours(o.ts, f.ts), f.short(), quote(&cx.rx, f, 90), if fix { "had to change" } else { "also changed" }, base(&b), why,
                if linked { "" } else { " with no import or call between them" },
                base(&a), b
            );
            if !prior.is_empty() {
                summary += &format!(" Seen before: {}.", prior.join(", "));
            }
            let severity = if fix && (!linked || conf >= 0.5) { "medium" } else { "low" };
            let (commits, commit_dates, authors) = prov_of(&[o, f]);
            out.push(Mined {
                id: format!("mined-missed-{}", fnv(&["missed", &o.sha, &f.sha, &a, &b])),
                kind: "missed-partner".into(),
                slot: format!("git.missed-partner:{b}"),
                error_type: "hidden-coupling".into(),
                severity: severity.into(),
                at: iso(f.ts),
                ts: f.ts,
                task: cx.rx.title(&f.subject),
                embed: format!("missed partner forgot to change {b} hidden coupling {} {}", cx.rx.title(&o.subject), cx.rx.title(&f.subject)),
                summary,
                commits,
                commit_dates,
                authors,
                evidence: format!("{} -> {}", cx.rx.title(&o.subject), cx.rx.title(&f.subject)),
                link: format!("{why}; co-change {n} commits, confidence {conf:.2}"),
                file: a.clone(),
            });
            prior.push(format!("{} ({})", f.short(), f.date()));
        }
    }
    Ok(out)
}

fn static_link(conn: &mut Connection, a: &str, b: &str) -> Result<bool> {
    let r = db::rows(
        conn,
        "MATCH (x:File {path: $a}), (y:File {path: $b}) \
         RETURN EXISTS { (x)-[:IMPORTS]-(y) } OR EXISTS { (x)-[:CONTAINS]->(:Symbol)-[:CALLS]-(:Symbol)<-[:CONTAINS]-(y) } AS linked",
        params(vec![("a", s(a)), ("b", s(b))]),
    )?;
    Ok(r.first().and_then(|r| r["linked"].as_bool()).unwrap_or(false))
}

fn churn(cx: &Ctx) -> Vec<Mined> {
    let c = &cx.h.commits;
    let win = cx.opts.churn_window_hours * 3600;
    let mut by_file: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, cm) in c.iter().enumerate() {
        if cm.files.len() > cx.opts.max_files_per_commit {
            continue;
        }
        for (p, _) in &cm.files {
            by_file.entry(p.as_str()).or_default().push(i);
        }
    }
    // non-overlapping maximal bursts per file
    let mut bursts: Vec<(&str, Vec<usize>)> = Vec::new();
    for (file, idx) in &by_file {
        let mut start = 0;
        while start < idx.len() {
            let mut best = (0, start);
            for i in start..idx.len() {
                let mut j = i;
                while j + 1 < idx.len() && c[idx[j + 1]].ts - c[idx[i]].ts <= win {
                    j += 1;
                }
                if j + 1 - i > best.0 {
                    best = (j + 1 - i, i);
                }
                if j + 1 == idx.len() {
                    break;
                }
            }
            if best.0 < cx.opts.churn_min {
                break;
            }
            bursts.push((file, idx[best.1..best.1 + best.0].to_vec()));
            start = best.1 + best.0;
        }
    }
    bursts.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(b.0)).then(a.1[0].cmp(&b.1[0])));
    bursts.truncate(cx.opts.max_churn);
    let mut out = Vec::new();
    for (file, idx) in bursts {
        let cs: Vec<&Commit> = idx.iter().map(|&i| &c[i]).collect();
        let (first, last) = (cs[0], cs[cs.len() - 1]);
        let fixes = cs.iter().filter(|x| cx.rx.is_fix(&x.subject)).count();
        let mut authors: Vec<&str> = cs.iter().map(|x| x.author.as_str()).collect();
        authors.sort();
        authors.dedup();
        let examples: Vec<String> = cs.iter().rev().take(3).map(|x| format!("{} {}", x.short(), quote(&cx.rx, x, 70))).collect();
        let advice = if fixes * 2 >= cs.len() {
            "An area under active repair: re-read the latest version and rerun its tests before editing"
        } else {
            "Concurrent work lands here: rebase onto the latest version before editing"
        };
        let summary = format!(
            "Churn burst: {} was changed by {} commits in {} ({} to {}, by {}); {} of them fixes. Latest: {}. {advice}.",
            base(file), cs.len(), hours(first.ts, last.ts), first.date(), last.date(), authors.join(", "), fixes, examples.join("; ")
        );
        let severity = if fixes >= 3 && fixes * 2 >= cs.len() { "medium" } else { "low" };
        let (commits, commit_dates, authors_v) = prov_of(&cs);
        out.push(Mined {
            id: format!("mined-churn-{}", fnv(&["churn", file, &first.sha, &last.sha])),
            kind: "churn".into(),
            slot: "git.churn".into(),
            error_type: "churn".into(),
            severity: severity.into(),
            at: iso(last.ts),
            ts: last.ts,
            task: format!("churn burst on {}", base(file)),
            embed: format!("churn hotspot changed often {}", cs.iter().rev().take(3).map(|x| cx.rx.title(&x.subject)).collect::<Vec<_>>().join(" ")),
            summary,
            commits,
            commit_dates,
            authors: authors_v,
            evidence: cs.iter().rev().take(5).map(|x| cx.rx.title(&x.subject)).collect::<Vec<_>>().join(" | "),
            link: format!("{} commits within {} h", cs.len(), cx.opts.churn_window_hours),
            file: file.to_string(),
        });
    }
    out
}

fn tickets(cx: &Ctx, fixup_pairs: &HashSet<(usize, usize)>) -> Vec<Mined> {
    let c = &cx.h.commits;
    let mut by_id: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, cm) in c.iter().enumerate() {
        if cm.files.is_empty() || cm.files.len() > cx.opts.max_files_per_commit {
            continue;
        }
        for id in cx.rx.ids(&cm.subject) {
            if id.starts_with("ADR-") {
                continue; // design records, not work tickets
            }
            by_id.entry(id).or_default().push(i);
        }
    }
    let mut stories: Vec<(String, Vec<usize>, Vec<String>)> = Vec::new();
    for (id, idx) in by_id {
        let n = cx.h.id_df.get(&id).copied().unwrap_or(0);
        if idx.len() < 2 || n > cx.opts.umbrella_commits {
            continue;
        }
        if c[idx[idx.len() - 1]].ts - c[idx[0]].ts < 12 * 3600 {
            continue;
        }
        // already told as a fix-up story
        if idx.windows(2).any(|w| fixup_pairs.contains(&(w[1], w[0]))) {
            continue;
        }
        let mut count: BTreeMap<&str, usize> = BTreeMap::new();
        for &i in &idx {
            for (p, _) in &c[i].files {
                *count.entry(p.as_str()).or_default() += 1;
            }
        }
        // two refactors in a row are housekeeping; a story needs three
        // commits, or a feat/fix/perf among two
        let substantive = idx.iter().any(|&i| matches!(cx.rx.kind(&c[i].subject), "feat" | "fix" | "perf" | ""));
        if idx.len() < 3 && !substantive {
            continue;
        }
        let mut files: Vec<(&str, usize)> = count.into_iter().filter(|(p, n)| *n >= 2 && !is_test(p)).collect();
        files.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
        if files.is_empty() {
            continue;
        }
        let keep = if idx.len() >= 3 { 2 } else { 1 };
        stories.push((id, idx, files.into_iter().take(keep).map(|(p, _)| p.to_string()).collect()));
    }
    stories.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then((c[b.1[b.1.len() - 1]].ts - c[b.1[0]].ts).cmp(&(c[a.1[a.1.len() - 1]].ts - c[a.1[0]].ts))).then(a.0.cmp(&b.0)));
    stories.truncate(cx.opts.max_tickets);
    let mut out = Vec::new();
    for (id, idx, files) in stories {
        let cs: Vec<&Commit> = idx.iter().map(|&i| &c[i]).collect();
        let (first, last) = (cs[0], cs[cs.len() - 1]);
        let kinds: Vec<&str> = cs.iter().map(|x| match cx.rx.kind(&x.subject) { "" => "change", k => k }).collect();
        let steps: Vec<String> = cs.iter().take(4).map(|x| format!("{} ({}) {}", x.short(), x.date(), quote(&cx.rx, x, 80))).collect();
        for file in files {
            let touched = cs.iter().filter(|x| x.has(&file)).count();
            let summary = format!(
                "Multi-commit ticket {id}: {} commits over {} ({}) changed {}, {touched} of them this file: {}{}. Read the whole series before changing this logic again.",
                cs.len(), hours(first.ts, last.ts), kinds.join(" → "), base(&file), steps.join("; "),
                if cs.len() > 4 { format!("; +{} more", cs.len() - 4) } else { String::new() }
            );
            let (commits, commit_dates, authors) = prov_of(&cs);
            out.push(Mined {
                id: format!("mined-ticket-{}", fnv(&["ticket", &id, &first.sha, &last.sha, &file])),
                kind: "ticket".into(),
                slot: format!("git.ticket:{id}"),
                error_type: "multi-commit".into(),
                severity: "low".into(),
                at: iso(last.ts),
                ts: last.ts,
                task: format!("{id} ({} commits)", cs.len()),
                embed: format!("{id} {}", cs.iter().take(4).map(|x| cx.rx.title(&x.subject)).collect::<Vec<_>>().join(" ")),
                summary,
                commits,
                commit_dates,
                authors,
                evidence: cs.iter().map(|x| cx.rx.title(&x.subject)).collect::<Vec<_>>().join(" | "),
                link: format!("same ticket {id}"),
                file,
            });
        }
    }
    out
}

/// Every lesson the rules find, oldest first (the order they are recorded in).
pub fn extract(conn: &mut Connection, repo: &Path, opts: &MineOptions) -> Result<(Vec<Mined>, usize)> {
    let indexed: HashSet<String> = db::rows(conn, "MATCH (f:File) RETURN f.path AS p", Default::default())?
        .into_iter()
        .filter_map(|r| r["p"].as_str().map(String::from))
        .collect();
    if indexed.is_empty() {
        bail!("the store has no File nodes: run `repocortex index` first");
    }
    let rx = Rx::new();
    let commits = read_commits(repo, opts.max_commits, &indexed)?;
    let scanned = commits.len();
    let h = History::new(commits, &rx, opts.max_files_per_commit);
    let mut cx = Ctx { rx, h, repo, opts, notes: HashMap::new() };
    let mut all = reverts(&mut cx);
    let pairs = follow_ups(&cx);
    all.extend(fixups(&mut cx, &pairs));
    all.extend(missed_partners(&mut cx, conn, &pairs)?);
    all.extend(churn(&cx));
    let fix_pairs: HashSet<(usize, usize)> =
        pairs.iter().filter(|(f, _, _)| cx.rx.is_fix(&cx.h.commits[*f].subject)).map(|(f, o, _)| (*f, *o)).collect();
    all.extend(tickets(&cx, &fix_pairs));
    // one lesson per id; chronological, ties by id
    let mut seen = HashSet::new();
    all.retain(|m| seen.insert(m.id.clone()));
    all.sort_by(|a, b| a.ts.cmp(&b.ts).then(a.id.cmp(&b.id)));
    Ok((all, scanned))
}

/// Mine the history of `repo` into lessons on the store behind `conn`.
/// Idempotent: lessons whose id already exists are skipped.
pub fn mine(conn: &mut Connection, repo: &Path, opts: &MineOptions) -> Result<Json> {
    let t = std::time::Instant::now();
    let (lessons, scanned) = extract(conn, repo, opts)?;
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for m in &lessons {
        *counts.entry(m.kind.clone()).or_default() += 1;
    }
    let existing: HashSet<String> = db::rows(
        conn,
        "MATCH (l:Lesson) WHERE l.id STARTS WITH 'mined-' RETURN l.id AS id",
        Default::default(),
    )?
    .into_iter()
    .filter_map(|r| r["id"].as_str().map(String::from))
    .collect();
    let mut skipped_older = 0usize;
    let (mut written, mut skipped, mut superseded) = (0usize, 0usize, 0usize);
    if !opts.dry_run {
        for m in &lessons {
            if existing.contains(&m.id) {
                skipped += 1;
                continue;
            }
            // Widening --max-commits can uncover older events. Never let a
            // backfill close a newer correction at an earlier timestamp.
            let newer = db::rows(conn,
                "MATCH (l:Lesson {slot:$slot})-[:APPLIES_TO]->(:File {path:$file})
                 WHERE l.closedAt IS NULL AND l.recordedAt > datetime($at) RETURN l.id AS id",
                params(vec![("slot",s(&m.slot)),("file",s(&m.file)),("at",s(&m.at))]))?;
            if !newer.is_empty() {
                skipped_older += 1;
                continue;
            }
            let input = LessonInput {
                agent_id: AGENT.into(),
                file_path: m.file.clone(),
                slot: m.slot.clone(),
                error_type: m.error_type.clone(),
                severity: m.severity.clone(),
                summary: m.summary.clone(),
                session: Some(format!("git:{}", m.commits.last().map(|s| &s[..s.len().min(8)]).unwrap_or("?"))),
                task: Some(clip(&m.task, 120)),
                at: Some(m.at.clone()),
                lesson_id: Some(m.id.clone()),
                episode_id: Some(m.id.replacen("mined-", "mined-ep-", 1)),
                symbol: None,
            };
            let prov = Provenance {
                source: SOURCE.into(),
                kind: Some(m.kind.clone()),
                commits: m.commits.clone(),
                commit_dates: m.commit_dates.clone(),
                authors: m.authors.clone(),
                evidence: Some(clip(&m.evidence, 400)),
                link: Some(m.link.clone()),
                embed_text: Some(m.embed.clone()),
            };
            let r = memory::record_with_provenance(conn, &input, &prov)?;
            written += 1;
            if r.superseded.is_some() {
                superseded += 1;
            }
        }
    }
    let mut examples: BTreeMap<String, Json> = BTreeMap::new();
    for m in lessons.iter().rev() {
        let better = match examples.get(&m.kind) {
            None => true,
            Some(e) => db_sev(&m.severity) > db_sev(e["severity"].as_str().unwrap_or("low")),
        };
        if better {
            examples.insert(m.kind.clone(), serde_json::to_value(m)?);
        }
    }
    let mined_total = db::scalar_i64(conn, "MATCH (l:Lesson) WHERE l.source = 'git-mined' RETURN count(l)")?;
    let closed = db::scalar_i64(conn, "MATCH (l:Lesson) WHERE l.source = 'git-mined' AND l.closedAt IS NOT NULL RETURN count(l)")?;
    Ok(json!({
        "status": if opts.dry_run { "dry-run" } else { "mined" },
        "repo": repo.display().to_string(),
        "commits_scanned": scanned,
        "lessons_found": lessons.len(),
        "by_kind": counts,
        "written": written,
        "skipped_existing": skipped,
        "skipped_older": skipped_older,
        "superseded_on_write": superseded,
        "store": {"mined_lessons": mined_total, "mined_closed": closed, "mined_active": mined_total - closed},
        "date_range": [lessons.first().map(|m| m.at.clone()), lessons.last().map(|m| m.at.clone())],
        "examples": examples,
        "lessons": if opts.dry_run { serde_json::to_value(&lessons)? } else { json!(null) },
        "elapsed_ms": t.elapsed().as_millis() as u64,
    }))
}

fn db_sev(s: &str) -> u8 {
    memory::severity_weight(s) as u8
}
