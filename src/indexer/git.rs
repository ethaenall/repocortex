//! `git log` → Commits, Authors, MODIFIED, churn and CO_CHANGED_WITH coupling.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};

#[derive(Debug, Clone)]
pub struct CommitInfo {
    pub sha: String,
    pub author: String,
    pub timestamp: i64,
    pub message: String,
    /// indexed files only
    pub files: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CoChange {
    pub a: String,
    pub b: String,
    pub count: u32,
    pub confidence: f64,
}

#[derive(Debug, Default)]
pub struct GitHistory {
    pub commits: Vec<CommitInfo>,
    pub churn: BTreeMap<String, u32>,
    pub last_modified: BTreeMap<String, i64>,
    pub co_changes: Vec<CoChange>,
}

pub use crate::coupling::{MAX_FILES_PER_COMMIT, MIN_CONFIDENCE, MIN_COUNT};

pub fn read_history(repo: &Path, max_commits: usize, indexed: &HashSet<String>) -> Result<GitHistory> {
    if !repo.join(".git").exists() {
        return Ok(GitHistory::default());
    }
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args([
            "log",
            "-n",
            &max_commits.to_string(),
            "--name-only",
            "--no-renames",
            "--no-merges",
            "--format=%x1e%H%x1f%an%x1f%at%x1f%s",
        ])
        .output()
        .context("running git log")?;
    if !out.status.success() {
        // A just-created repository has a symbolic HEAD and no commits.
        // Keep genuine log errors visible instead of publishing partial history.
        let head = Command::new("git").arg("-C").arg(repo).args(["symbolic-ref", "-q", "HEAD"]).output()?;
        if head.status.success() {
            let branch = String::from_utf8_lossy(&head.stdout);
            let found = Command::new("git").arg("-C").arg(repo)
                .args(["show-ref", "--verify", "--quiet", branch.trim()]).status()?;
            if found.code() == Some(1) {
                return Ok(GitHistory::default());
            }
        }
        bail!("git log failed: {}", String::from_utf8_lossy(&out.stderr));
    }
    Ok(analyze(&String::from_utf8_lossy(&out.stdout), indexed))
}

pub fn analyze(log: &str, indexed: &HashSet<String>) -> GitHistory {
    let mut h = GitHistory::default();
    for block in log.split('\x1e').filter(|b| !b.trim().is_empty()) {
        let mut lines = block.lines();
        let header = lines.next().unwrap_or("");
        let parts: Vec<&str> = header.split('\x1f').collect();
        if parts.len() < 4 {
            continue;
        }
        let files: BTreeSet<String> = lines
            .map(str::trim)
            .filter(|l| !l.is_empty() && indexed.contains(*l))
            .map(String::from)
            .collect();
        h.commits.push(CommitInfo {
            sha: parts[0].to_string(),
            author: parts[1].to_string(),
            timestamp: parts[2].parse().unwrap_or(0),
            message: parts[3].chars().take(200).collect(),
            files: files.into_iter().collect(),
        });
    }
    let mut pairs: BTreeMap<(String, String), u32> = BTreeMap::new();
    for c in &h.commits {
        for f in &c.files {
            *h.churn.entry(f.clone()).or_default() += 1;
            let lm = h.last_modified.entry(f.clone()).or_insert(c.timestamp);
            *lm = (*lm).max(c.timestamp);
        }
        if c.files.len() < 2 || c.files.len() > MAX_FILES_PER_COMMIT {
            continue;
        }
        for i in 0..c.files.len() {
            for j in i + 1..c.files.len() {
                *pairs.entry((c.files[i].clone(), c.files[j].clone())).or_default() += 1;
            }
        }
    }
    for ((a, b), count) in pairs {
        if count < MIN_COUNT {
            continue;
        }
        let ca = h.churn[&a] as f64;
        let cb = h.churn[&b] as f64;
        // conservative coupling: the weaker of the two directional
        // confidences P(b|a), P(a|b)
        let confidence = count as f64 / ca.max(cb);
        if confidence >= MIN_CONFIDENCE {
            h.co_changes.push(CoChange { a, b, count, confidence: (confidence * 1000.0).round() / 1000.0 });
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn co_change_thresholds() {
        let log = "\x1eaaa\x1fAda\x1f100\x1fone\nx.rs\ny.rs\n\n\x1ebbb\x1fBob\x1f200\x1ftwo\nx.rs\ny.rs\nz.rs\n\x1eccc\x1fAda\x1f300\x1fthree\nz.rs\nREADME.md\n";
        let idx: HashSet<String> = ["x.rs", "y.rs", "z.rs"].iter().map(|s| s.to_string()).collect();
        let h = analyze(log, &idx);
        assert_eq!(h.commits.len(), 3);
        assert_eq!(h.churn["x.rs"], 2);
        assert_eq!(h.last_modified["z.rs"], 300);
        assert_eq!(h.co_changes, vec![CoChange { a: "x.rs".into(), b: "y.rs".into(), count: 2, confidence: 1.0 }]);
    }
}
