//! Portable review inputs. Indices reference the stable path order loaded from
//! Relate. Commits are already sorted by timestamp, with SHA breaking ties.
use super::*;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub paths: Vec<String>,
    pub commits: Vec<(String, Vec<usize>)>,
    pub imports: Vec<(usize, usize)>,
    pub calls: Vec<(usize, usize)>,
}

impl Snapshot {
    pub fn new(c: &Corpus) -> Self {
        let mut imports: Vec<_> = c.imports_out.iter().copied().collect();
        imports.sort_unstable();
        // The ranker uses undirected, deduplicated file-level CALLS.
        let calls = c
            .calls
            .iter()
            .enumerate()
            .flat_map(|(i, js)| js.iter().filter_map(move |&j| (i < j).then_some((i, j))))
            .collect();
        Self {
            paths: c.paths.clone(),
            commits: c.commits.clone(),
            imports,
            calls,
        }
    }

    pub fn corpus(&self) -> std::result::Result<Corpus, &'static str> {
        let path = |i: usize| self.paths.get(i).cloned().ok_or("Invalid file reference");
        let pairs = |edges: &[(usize, usize)]| {
            edges
                .iter()
                .map(|&(a, b)| Ok((path(a)?, path(b)?)))
                .collect::<std::result::Result<Vec<_>, &'static str>>()
        };
        let mut commits = Vec::new();
        for (i, (sha, fs)) in self.commits.iter().enumerate() {
            let files = fs
                .iter()
                .map(|&f| path(f))
                .collect::<std::result::Result<Vec<_>, _>>()?;
            commits.push((sha.clone(), format!("{i:020}"), files));
        }
        if self.paths.iter().collect::<HashSet<_>>().len() != self.paths.len() {
            return Err("Duplicate path");
        }
        Ok(Corpus::new(
            &self.paths,
            commits,
            &pairs(&self.imports)?,
            &pairs(&self.calls)?,
        ))
    }
}

/// A sensitivity check: rebuild the candidate set and all 18 features with
/// an empty history, keeping the model, paths, imports and calls fixed.
pub(super) fn without_history(c: &Corpus, given: &[usize]) -> HashMap<usize, usize> {
    rank(c, &History::new(c), given)
        .iter()
        .enumerate()
        .map(|(i, e)| (e.file, i + 1))
        .collect()
}

fn links(c: &Corpus, h: &History, g: usize, f: usize) -> Json {
    let mut via = Vec::new();
    if c.imports[g].binary_search(&f).is_ok() {
        via.push("import");
    }
    if c.calls[g].binary_search(&f).is_ok() {
        via.push("call");
    }
    if h.pair(g, f) > 0 {
        via.push("git");
    }
    if c.meta[g].stem == c.meta[f].stem
        && !c.meta[g].stem.is_empty()
        && c.meta[g].test != c.meta[f].test
    {
        via.push("test pair");
    }
    json!({"file":c.paths[g],"via":via,"count":h.pair(g,f)})
}

/// Return concrete evidence per pair. Never mix commits from different
/// partners or let a sweeping refactor count as a co-change.
pub(super) fn evidence(c: &Corpus, h: &History, given: &[usize], f: usize) -> Vec<Json> {
    let mut rows = Vec::new();
    for &g in given {
        let mut row = links(c, h, g, f);
        if row["via"].as_array().unwrap().is_empty() {
            continue;
        }
        let shas: Vec<_> = h.touched[f]
            .iter()
            .rev()
            .filter_map(|&i| {
                let (sha, fs) = &c.commits[i as usize];
                (eligible(fs) && fs.contains(&g)).then_some(sha)
            })
            .take(5)
            .collect();
        row["recent_commits"] = json!(shas);
        rows.push(row);
    }
    rows.sort_by_key(|r| std::cmp::Reverse(r["count"].as_u64().unwrap_or_default()));
    rows
}

/// Greedy set cover over observed test links. Only strong git pairs,
/// structural links or test-name pairs qualify. This is not code coverage.
pub(super) fn tests(c: &Corpus, h: &History, given: &[usize], ranked: &[Candidate]) -> Json {
    let mut remaining: std::collections::BTreeSet<_> =
        given.iter().copied().filter(|&i| !c.meta[i].test).collect();
    let mut choices = Vec::new();
    for e in ranked.iter().filter(|e| c.meta[e.file].test) {
        let f = e.file;
        let covered: Vec<_> = remaining
            .iter()
            .copied()
            .filter(|&g| {
                let n = h.pair(g, f);
                c.imports[g].binary_search(&f).is_ok()
                    || c.calls[g].binary_search(&f).is_ok()
                    || (n >= MIN_COUNT
                        && n as f64 >= MIN_CONFIDENCE * h.churn(f).max(h.churn(g)) as f64)
                    || (!c.meta[g].stem.is_empty() && c.meta[g].stem == c.meta[f].stem)
            })
            .collect();
        if !covered.is_empty() {
            choices.push((f, covered));
        }
    }
    let mut tests = Vec::new();
    while !remaining.is_empty() && tests.len() < 5 {
        // reverse iteration breaks equal gains in model order
        let Some((f, covered)) = choices
            .iter()
            .rev()
            .max_by_key(|(_, gs)| gs.iter().filter(|g| remaining.contains(g)).count())
        else {
            break;
        };
        let before = remaining.len();
        for g in covered {
            remaining.remove(g);
        }
        if before == remaining.len() {
            break;
        }
        tests.push(json!({"file":c.paths[*f],"links":covered.iter().map(|&g| links(c,h,g,*f)).collect::<Vec<_>>() }));
    }
    json!({"tests":tests, "unmatched":remaining.iter().map(|&g| &c.paths[g]).collect::<Vec<_>>()})
}

/// Regenerate one trial on demand, without learning the selected commit.
pub fn replay_trial(c: &Corpus, i: usize, hidden: usize) -> Option<Json> {
    let (sha, fs) = c.commits.get(i)?;
    if !eligible(fs) || !fs.contains(&hidden) {
        return None;
    }
    let given: Vec<_> = fs.iter().copied().filter(|&f| f != hidden).collect();
    let mut h = History::new(c);
    for (_, prev) in &c.commits[..i] {
        h.learn(prev);
    }
    let ranked = rank(c, &h, &given);
    let im: Vec<_> = ranked
        .iter()
        .filter(|e| e.import_links > 0)
        .map(|e| (e.file, e.import_links as f64))
        .collect();
    let guesses: Vec<_> = ranked
        .iter()
        .take(5)
        .map(|e| json!({"file":c.paths[e.file],"why":reasons(e)}))
        .collect();
    Some(
        json!({"sha":sha,"answer":c.paths[hidden],"earlier":i,"top":guesses,
        "given":given.iter().map(|&f|&c.paths[f]).collect::<Vec<_>>(),
        "rank":ranked.iter().position(|e|e.file==hidden).map(|n|n+1),
        "imports_rank":rank_of(c,&im,hidden),"existing":h.churn(hidden)>0}),
    )
}

/// Compact ledger for the browser's filterable benchmark. Both successes
/// and misses are included. Re-run any row using replay_trial.
pub fn ledger(c: &Corpus) -> Vec<Json> {
    let mut trials = Vec::new();
    replay(c, &[(0, 60)], |_, i, hid, given, h| {
        let (ranks, _) = method_ranks(c, h, hid, given, model());
        trials.push(json!([i, hid, ranks[NM - 1], ranks[1]]));
    });
    trials
}
