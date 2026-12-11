//! Change-set review and an honest backtest of "which file did I forget?".
//!
//! `review` answers the question a reviewer (or an agent before it commits)
//! actually has: *given the files I touched, what did I forget?* Every file
//! that git history, the import/call graph or the file's name ties to the
//! change set gets the [`FEATURES`] vector and is scored by a small boosted
//! ranker ([`model`], LambdaRank trees in [`boost`]); hidden partners (git says
//! they change together, but no import or call links them) are flagged, and
//! every active agent warning on the change set or its suggestions is attached.
//! The linear v2 ranker ([`WEIGHTS`]) is kept as a baseline.
//!
//! `backtest` measures how often that works on real history, without peeking:
//! for each of the last N commits it rebuilds co-change statistics from the
//! commits *before* it, hides one file of the commit, and checks where the
//! hidden file lands in the ranking built from the rest. It also reports the
//! ceiling: which trials history could know anything about at all. Both
//! rankers were fitted (`backtest --fit`) on four older windows and frozen; the
//! newest window was never used to choose features, parameters or weights.
//! See `docs/RANKING.md`.

use std::collections::{BTreeMap, HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

#[cfg(not(target_arch = "wasm32"))]
use anyhow::Result;
#[cfg(not(target_arch = "wasm32"))]
use relate::Connection;
use serde_json::{json, Value as Json};

#[cfg(not(target_arch = "wasm32"))]
use crate::db::{self, list, params, s};
use crate::coupling::{MAX_FILES_PER_COMMIT, MIN_CONFIDENCE, MIN_COUNT};

#[path = "review/agent.rs"]
pub mod agent;
#[path = "review/boost.rs"]
pub mod boost;
#[path = "review/adapt.rs"]
pub mod adapt;
#[path = "review/failure.rs"]
pub mod failure;
#[path = "review/plan.rs"]
mod planning;
pub use planning::{Snapshot, replay_trial};
#[cfg(not(target_arch = "wasm32"))]
pub use planning::ledger;
pub use boost::Model;
#[cfg(not(target_arch = "wasm32"))]
pub use boost::Params;

/// The shipped boosted ranker, written by `backtest --fit --model-out src/review/ranker_model.json`.
const MODEL_JSON: &str = include_str!("review/ranker_model.json");

/// The shipped boosted ranker (parsed once).
pub fn model() -> &'static Model {
    static M: std::sync::OnceLock<Model> = std::sync::OnceLock::new();
    M.get_or_init(|| serde_json::from_str(MODEL_JSON).expect("src/review/ranker_model.json is a valid model"))
}

// ------------------------------------------------------------------ model

/// Names of the rankers' features, in the order of [`WEIGHTS`] and of the model file.
pub const FEATURES: [&str; NF] = [
    "cochange",        // Σ over changed files of n(a,b) / max(churn a, churn b)
    "cochange_2hop",   // ln(1 + Σ P(x|a)·P(b|x)) through partners x with P(x|a) ≥ 0.2
    "recent_churn",    // ln(1 + Σ 2^(-age/50)) over the candidate's past commits (age in commits)
    "import_walk",     // Σ over changed files a linked by IMPORTS of 1 / import-degree(a)
    "import_share",    // share of the changed files linked to it by IMPORTS (either way)
    "imports_change",  // how many changed files the candidate itself imports (capped at 3)
    "import_degree",   // ln(1 + import-degree of the candidate): hubs are linked to everything
    "calls",           // ln(1 + changed files linked to it by a CALLS edge)
    "name_overlap",    // ln(1 + best IDF-weighted path-token overlap with one changed file)
    "topic",           // IDF-weighted share of its path tokens that the change set uses
    "test_pair",       // foo.rs <-> tests/foo.rs, foo_test.go, foo.test.ts, test_foo.py …
    "dir_proximity",   // exp(-d / 2), d = directory-tree distance to the nearest changed file
    "same_component",  // share of changed files with the same first two path components
    "commit_jaccard",  // max Jaccard overlap between the change set and one past commit that touched it
    "confidence_max",  // max over changed files a of P(candidate | a) = n(a,b) / churn(a)
    "cochange_share",  // share of the changed files it has ever co-changed with
    "dir_share",       // share of the changed files in its own directory
    "last_touch",      // exp(-age / 10), age in commits since it last changed
];
pub const NF: usize = 18;
/// The first `NL` features are the ones the linear model uses.
pub const NL: usize = 13;

/// The linear model (v2), kept as a baseline and as the fallback scorer:
/// frozen weights on the first [`NL`] features (the rest weigh 0), fitted by
/// conditional-logit maximum likelihood on the eligible commits ranked 61–300
/// from newest of the shipped Relate store (`backtest --fit` refits them). The
/// newest 60 (the reported test window) were never used.
pub const WEIGHTS: [f64; NF] = [0.876, -0.189, 0.96, 2.254, 2.324, 0.424, -0.189, 1.326, 1.562, 1.837, 0.764, 1.097, -2.181, 0.0, 0.0, 0.0, 0.0, 0.0];

/// Half-life, in commits, of the `recent_churn` decay.
pub const HALF_LIFE_COMMITS: f64 = 50.0;
/// Windows the weights were fitted on: `(skip, n)` in eligible commits from newest.
pub const FIT_WINDOWS: [usize; 4] = [60, 120, 180, 240];
const MIN_2HOP: f64 = 0.2;

const STOP: [&str; 14] = ["src", "the", "mod", "lib", "main", "index", "test", "tests", "java", "rs", "py", "ts", "tsx", "go"];

fn dirname(p: &str) -> &str {
    p.rsplit_once('/').map_or("", |x| x.0)
}

/// Lower-case path tokens of length ≥ 3, split on `/ . _ -`, minus noise words.
pub fn path_tokens(p: &str) -> Vec<String> {
    let mut v: Vec<String> = p
        .to_lowercase()
        .split(['/', '.', '_', '-'])
        .filter(|t| t.chars().count() >= 3 && !STOP.contains(t))
        .map(String::from)
        .collect();
    v.sort();
    v.dedup();
    v
}

/// File stem with test markers removed: `tests/foo_test.rs` → `foo`, `App.test.tsx` → `app`.
pub fn norm_stem(p: &str) -> String {
    let base = p.rsplit('/').next().unwrap_or(p);
    let stem = base.rsplit_once('.').map_or(base, |x| x.0);
    let mut s = stem.to_lowercase();
    if let Some(r) = s.strip_prefix("test_") {
        s = r.to_string();
    }
    for suf in ["_test", "_tests", ".test", ".spec", "_spec", "test", "tests", "spec"] {
        if s.ends_with(suf) && s.len() > suf.len() {
            s.truncate(s.len() - suf.len());
            break;
        }
    }
    s.trim_matches(['_', '.', '-']).to_string()
}

pub fn is_test_path(p: &str) -> bool {
    let l = p.to_lowercase();
    let base = l.rsplit('/').next().unwrap_or(&l);
    l.contains("/tests/") || l.contains("/test/") || l.starts_with("tests/") || l.contains("_test.") || l.contains(".test.") || l.contains(".spec.") || l.contains("/__tests__/") || base.starts_with("test_")
}

/// Number of directory hops between two directories (`a/b` ↔ `a/c/d` = 3).
pub fn tree_distance(a: &str, b: &str) -> usize {
    let pa: Vec<&str> = if a.is_empty() { vec![] } else { a.split('/').collect() };
    let pb: Vec<&str> = if b.is_empty() { vec![] } else { b.split('/').collect() };
    part_distance(&pa, &pb)
}

fn part_distance<T: PartialEq>(a: &[T], b: &[T]) -> usize {
    let k = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    a.len() + b.len() - 2 * k
}

struct Meta {
    dir: String,
    /// interned directory components, for tree distances
    dir_parts: Vec<u32>,
    dir2: String,
    comp2: String,
    toks: Vec<u32>,
    tok_idf: f64,
    stem: String,
    test: bool,
}

/// Everything the ranker knows that does not depend on time: paths, the
/// import and call graphs, path tokens and their IDF, plus the commit list
/// (oldest first) that [`History`] replays.
pub struct Corpus {
    pub paths: Vec<String>,
    pub id: HashMap<String, usize>,
    /// (sha, sorted file ids), oldest first
    pub commits: Vec<(String, Vec<usize>)>,
    imports: Vec<Vec<usize>>,
    imports_out: HashSet<(usize, usize)>,
    calls: Vec<Vec<usize>>,
    meta: Vec<Meta>,
    idf: Vec<f64>,
}

impl Corpus {
    /// `files`: every indexed path; `commits`: (sha, timestamp, paths) in any order;
    /// `imports`: (importer, imported); `calls`: (caller file, callee file).
    pub fn new(files: &[String], commits: Vec<(String, String, Vec<String>)>, imports: &[(String, String)], calls: &[(String, String)]) -> Self {
        let mut paths: Vec<String> = files.to_vec();
        let mut id: HashMap<String, usize> = HashMap::new();
        for (i, p) in paths.iter().enumerate() {
            id.entry(p.clone()).or_insert(i);
        }
        let n_indexed = id.len().max(1);
        let mut intern = |p: &str, paths: &mut Vec<String>| -> usize {
            if let Some(&i) = id.get(p) {
                return i;
            }
            paths.push(p.to_string());
            id.insert(p.to_string(), paths.len() - 1);
            paths.len() - 1
        };
        let mut cs = commits;
        cs.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
        let mut cm = Vec::with_capacity(cs.len());
        for (sha, _, fs) in cs {
            let mut v: Vec<usize> = fs.iter().map(|p| intern(p, &mut paths)).collect();
            v.sort_by(|a, b| paths[*a].cmp(&paths[*b]));
            v.dedup();
            cm.push((sha, v));
        }
        let mut ed: Vec<(usize, usize)> = Vec::new();
        let mut imports_out = HashSet::new();
        for (a, b) in imports {
            if a == b {
                continue;
            }
            let (x, y) = (intern(a, &mut paths), intern(b, &mut paths));
            imports_out.insert((x, y));
            ed.push((x, y));
        }
        let mut cl: Vec<(usize, usize)> = Vec::new();
        for (a, b) in calls {
            if a != b {
                cl.push((intern(a, &mut paths), intern(b, &mut paths)));
            }
        }
        let n = paths.len();
        let adj = |edges: &[(usize, usize)]| {
            let mut v: Vec<Vec<usize>> = vec![Vec::new(); n];
            for &(a, b) in edges {
                v[a].push(b);
                v[b].push(a);
            }
            for x in &mut v {
                x.sort_unstable();
                x.dedup();
            }
            v
        };
        let (imports, calls) = (adj(&ed), adj(&cl));
        // token IDF over the indexed files
        let mut tid: HashMap<String, u32> = HashMap::new();
        let mut df: Vec<usize> = Vec::new();
        let mut toks: Vec<Vec<u32>> = Vec::with_capacity(n);
        for (i, p) in paths.iter().enumerate() {
            let mut t: Vec<u32> = path_tokens(p)
                .into_iter()
                .map(|w| {
                    let next = tid.len() as u32;
                    let k = *tid.entry(w).or_insert(next);
                    if k as usize == df.len() {
                        df.push(0);
                    }
                    if i < files.len() {
                        df[k as usize] += 1;
                    }
                    k
                })
                .collect();
            t.sort_unstable();
            toks.push(t);
        }
        // Use identical math across macOS, Linux and WebAssembly. A one-ulp
        // difference at a tree threshold can send a file down a different branch.
        let idf: Vec<f64> = df.iter().map(|&d| if d == 0 { 8.0 } else { libm::log(n_indexed as f64 / d as f64) }).collect();
        let mut comp_id: HashMap<&str, u32> = HashMap::new();
        let dir_parts: Vec<Vec<u32>> = paths
            .iter()
            .map(|p| {
                let d = dirname(p);
                if d.is_empty() {
                    return vec![];
                }
                d.split('/')
                    .map(|x| {
                        let next = comp_id.len() as u32;
                        *comp_id.entry(x).or_insert(next)
                    })
                    .collect()
            })
            .collect();
        let meta = paths
            .iter()
            .zip(toks)
            .zip(dir_parts)
            .map(|((p, t), dir_parts)| {
                let dir = dirname(p).to_string();
                let comp2 = p.split('/').take(2).collect::<Vec<_>>().join("/");
                Meta {
                    dir_parts,
                    dir2: dirname(&dir).to_string(),
                    dir,
                    comp2,
                    tok_idf: t.iter().map(|&k| idf[k as usize]).sum(),
                    toks: t,
                    stem: norm_stem(p),
                    test: is_test_path(p),
                }
            })
            .collect();
        Corpus { paths, id, commits: cm, imports, imports_out, calls, meta, idf }
    }

    /// Load files, commits, IMPORTS and file-level CALLS from the store.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn load(conn: &mut Connection) -> Result<Self> {
        let strs = |r: &Json, k: &str| -> String { r[k].as_str().unwrap_or("").to_string() };
        let files: Vec<String> = db::rows(conn, "MATCH (f:File) RETURN f.path AS p ORDER BY p", Default::default())?.iter().map(|r| strs(r, "p")).collect();
        let commits = db::rows(
            conn,
            "MATCH (c:Commit)-[:MODIFIED]->(f:File) RETURN c.sha AS sha, toString(c.timestamp) AS ts, collect(f.path) AS files",
            Default::default(),
        )?
        .into_iter()
        .map(|r| {
            let fs = r["files"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            (strs(&r, "sha"), strs(&r, "ts"), fs)
        })
        .collect();
        let pairs = |conn: &mut Connection, q: &str| -> Result<Vec<(String, String)>> {
            Ok(db::rows(conn, q, Default::default())?.iter().map(|r| (strs(r, "a"), strs(r, "b"))).collect())
        };
        let imports = pairs(conn, "MATCH (a:File)-[:IMPORTS]->(b:File) WHERE a <> b RETURN a.path AS a, b.path AS b")?;
        let calls = pairs(conn, "MATCH (a:File)-[:CONTAINS]->(:Symbol)-[:CALLS]->(:Symbol)<-[:CONTAINS]-(b:File) WHERE a <> b RETURN DISTINCT a.path AS a, b.path AS b")?;
        Ok(Self::new(&files, commits, &imports, &calls))
    }

    pub fn file(&self, p: &str) -> Option<usize> {
        self.id.get(p).copied()
    }
}

/// Co-change statistics grown one commit at a time, so a backtest only ever
/// sees the past of the commit it is testing.
pub struct History {
    /// commits learned so far (= index of the next commit)
    pub learned: usize,
    churn: Vec<u32>,
    touched: Vec<Vec<u32>>,
    pairs: Vec<HashMap<usize, u32>>,
}

impl History {
    pub fn new(c: &Corpus) -> Self {
        let n = c.paths.len();
        History { learned: 0, churn: vec![0; n], touched: vec![Vec::new(); n], pairs: vec![HashMap::new(); n] }
    }
    /// Replay every commit of the corpus.
    pub fn full(c: &Corpus) -> Self {
        let mut h = Self::new(c);
        for (_, fs) in &c.commits {
            h.learn(fs);
        }
        h
    }
    pub fn learn(&mut self, fs: &[usize]) {
        for &f in fs {
            self.churn[f] += 1;
            self.touched[f].push(self.learned as u32);
        }
        if fs.len() <= MAX_FILES_PER_COMMIT {
            for &a in fs {
                for &b in fs {
                    if a != b {
                        *self.pairs[a].entry(b).or_default() += 1;
                    }
                }
            }
        }
        self.learned += 1;
    }
    pub fn churn(&self, f: usize) -> u32 {
        self.churn[f]
    }
    pub fn pair(&self, a: usize, b: usize) -> u32 {
        self.pairs[a].get(&b).copied().unwrap_or(0)
    }
}

/// One ranked suggestion with the evidence behind it.
#[derive(Debug, Clone)]
pub struct Candidate {
    pub file: usize,
    pub x: [f64; NF],
    pub score: f64,
    /// Σ conservative co-change confidence with the change set (the v1 signal)
    pub cochange: f64,
    /// Σ confidence over pairs that pass the stored-edge rule (count ≥ MIN_COUNT, confidence ≥ MIN_CONFIDENCE)
    pub cochange_strict: f64,
    /// most commits shared with any one changed file
    pub commits: u32,
    pub with_files: Vec<usize>,
    pub import_links: usize,
    pub call_links: usize,
}

/// Feature vectors for every file plausibly tied to `given` (co-change
/// partners, 2-hop partners, import/call neighbours, and files with history in
/// the same or a sibling directory or with the same stem). Unscored.
pub fn candidates(c: &Corpus, h: &History, given: &[usize]) -> Vec<Candidate> {
    let gs: HashSet<usize> = given.iter().copied().collect();
    let ng = given.len().max(1) as f64;
    let mut at: HashMap<usize, usize> = HashMap::new();
    let mut out: Vec<Candidate> = Vec::new();
    let mut slot = |p: usize, out: &mut Vec<Candidate>| -> usize {
        *at.entry(p).or_insert_with(|| {
            out.push(Candidate { file: p, x: [0.0; NF], score: 0.0, cochange: 0.0, cochange_strict: 0.0, commits: 0, with_files: vec![], import_links: 0, call_links: 0 });
            out.len() - 1
        })
    };
    let mut hop2: HashMap<usize, f64> = HashMap::new();
    for &g in given {
        let cg = h.churn[g];
        if cg == 0 {
            continue;
        }
        let mut ps: Vec<(&usize, &u32)> = h.pairs[g].iter().collect();
        ps.sort_unstable();
        for (&p, &n) in ps {
            if gs.contains(&p) {
                continue;
            }
            let k = slot(p, &mut out);
            let conf = n as f64 / cg.max(h.churn[p]) as f64;
            let e = &mut out[k];
            e.cochange += conf;
            if n >= MIN_COUNT && conf >= MIN_CONFIDENCE {
                e.cochange_strict += conf;
            }
            e.commits = e.commits.max(n);
            e.with_files.push(g);
            let pxg = n as f64 / (cg as f64 + 1.0);
            if pxg >= MIN_2HOP {
                let cx = h.churn[p] as f64 + 1.0;
                for (&q, &m) in &h.pairs[p] {
                    if q != p && !gs.contains(&q) {
                        *hop2.entry(q).or_default() += pxg * m as f64 / cx;
                    }
                }
            }
        }
    }
    let mut hop2: Vec<(usize, f64)> = hop2.into_iter().collect();
    hop2.sort_unstable_by_key(|x| x.0);
    for (q, v) in hop2 {
        let k = slot(q, &mut out);
        out[k].x[1] = libm::log1p(v);
    }
    let mut walk: HashMap<usize, f64> = HashMap::new();
    for &g in given {
        let deg = c.imports[g].len() as f64;
        for &p in &c.imports[g] {
            if !gs.contains(&p) {
                let k = slot(p, &mut out);
                out[k].import_links += 1;
                *walk.entry(p).or_default() += 1.0 / deg;
            }
        }
        for &p in &c.calls[g] {
            if !gs.contains(&p) {
                let k = slot(p, &mut out);
                out[k].call_links += 1;
            }
        }
    }
    // files with history near the change set, or sharing a stem with it
    let dirs: HashSet<&str> = given.iter().map(|&g| c.meta[g].dir.as_str()).collect();
    let dirs2: HashSet<&str> = given.iter().map(|&g| c.meta[g].dir2.as_str()).collect();
    let stems: HashSet<&str> = given.iter().map(|&g| c.meta[g].stem.as_str()).collect();
    for p in 0..c.paths.len() {
        if h.churn[p] > 0 && !gs.contains(&p) {
            let m = &c.meta[p];
            if dirs.contains(m.dir.as_str()) || dirs2.contains(dirname(&m.dir)) || stems.contains(m.stem.as_str()) {
                slot(p, &mut out);
            }
        }
    }

    // past commits that touched the change set, with their overlap with it
    let mut overlap: HashMap<u32, u32> = HashMap::new();
    for &g in given {
        for &j in &h.touched[g] {
            *overlap.entry(j).or_default() += 1;
        }
    }
    let mut jacc: HashMap<usize, f64> = HashMap::new();
    for (&j, &o) in &overlap {
        let fs = &c.commits[j as usize].1;
        if !eligible(fs) {
            continue;
        }
        let v = o as f64 / (given.len() + fs.len() - o as usize) as f64;
        for &b in fs {
            if !gs.contains(&b) {
                let e = jacc.entry(b).or_default();
                *e = e.max(v);
            }
        }
    }

    let lam = std::f64::consts::LN_2 / HALF_LIFE_COMMITS;
    let now = h.learned as f64;
    let mut tf: HashMap<u32, f64> = HashMap::new();
    for &g in given {
        for &t in &c.meta[g].toks {
            *tf.entry(t).or_default() += 1.0;
        }
    }
    for e in &mut out {
        let p = e.file;
        let m = &c.meta[p];
        let x = &mut e.x;
        x[0] = e.cochange;
        x[2] = libm::log1p(h.touched[p].iter().map(|&j| libm::exp(-lam * (now - j as f64))).sum::<f64>());
        x[3] = walk.get(&p).copied().unwrap_or(0.0);
        x[4] = e.import_links as f64 / ng;
        x[5] = given.iter().filter(|&&g| c.imports_out.contains(&(p, g))).count().min(3) as f64;
        x[6] = libm::log1p(c.imports[p].len() as f64);
        x[7] = libm::log1p(e.call_links as f64);
        let mut best = 0.0f64;
        let mut dmin = usize::MAX;
        let (mut stem_hit, mut test_pair, mut comp) = (false, false, 0usize);
        for &g in given {
            let mg = &c.meta[g];
            let shared: f64 = intersect(&m.toks, &mg.toks).map(|t| c.idf[t as usize]).sum();
            best = best.max(shared);
            dmin = dmin.min(part_distance(&m.dir_parts, &mg.dir_parts));
            if !m.stem.is_empty() && m.stem == mg.stem {
                stem_hit = true;
                test_pair |= m.test != mg.test;
            }
            comp += (m.comp2 == mg.comp2) as usize;
        }
        x[8] = libm::log1p(best);
        x[9] = if m.tok_idf > 0.0 { m.toks.iter().map(|t| c.idf[*t as usize] * tf.get(t).copied().unwrap_or(0.0)).sum::<f64>() / ng / m.tok_idf } else { 0.0 };
        x[10] = (stem_hit && test_pair) as u8 as f64;
        x[11] = if dmin == usize::MAX { 0.0 } else { libm::exp(-(dmin as f64) / 2.0) };
        x[12] = comp as f64 / ng;
        x[13] = jacc.get(&p).copied().unwrap_or(0.0);
        let (mut conf, mut shared, mut same_dir) = (0.0f64, 0usize, 0usize);
        for &g in given {
            let n = h.pair(g, p);
            if n > 0 {
                shared += 1;
                conf = conf.max(n as f64 / h.churn[g].max(1) as f64);
            }
            same_dir += (c.meta[g].dir == m.dir) as usize;
        }
        x[14] = conf;
        x[15] = shared as f64 / ng;
        x[16] = same_dir as f64 / ng;
        x[17] = h.touched[p].last().map_or(0.0, |&j| libm::exp(-(now - j as f64) / 10.0));
    }
    out
}

fn intersect<'a>(a: &'a [u32], b: &'a [u32]) -> impl Iterator<Item = u32> + 'a {
    a.iter().copied().filter(move |t| b.binary_search(t).is_ok())
}

pub fn dot(w: &[f64; NF], x: &[f64; NF]) -> f64 {
    w.iter().zip(x).map(|(a, b)| a * b).sum()
}

/// Score candidates with `w` and sort best first (ties by path).
pub fn rank_with(c: &Corpus, mut cands: Vec<Candidate>, w: &[f64; NF]) -> Vec<Candidate> {
    for e in &mut cands {
        e.score = dot(w, &e.x);
    }
    cands.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| c.paths[a.file].cmp(&c.paths[b.file])));
    cands
}

/// Score candidates with a boosted `model` and sort best first (ties by path).
/// `score` is the model output times its softmax scale.
pub fn rank_boosted(c: &Corpus, mut cands: Vec<Candidate>, m: &Model) -> Vec<Candidate> {
    for e in &mut cands {
        e.score = m.scale * m.score(&e.x);
    }
    cands.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| c.paths[a.file].cmp(&c.paths[b.file])));
    cands
}

/// The shipped ranker: candidates of `given` scored by the boosted [`model`].
pub fn rank(c: &Corpus, h: &History, given: &[usize]) -> Vec<Candidate> {
    rank_boosted(c, candidates(c, h, given), model())
}

/// Softmax over the scores: "if exactly one file was forgotten, how likely is it this one".
pub fn probabilities(ranked: &[Candidate]) -> Vec<f64> {
    let m = ranked.iter().map(|e| e.score).fold(f64::NEG_INFINITY, f64::max);
    let z: Vec<f64> = ranked.iter().map(|e| libm::exp(e.score - m)).collect();
    let t: f64 = z.iter().sum();
    z.into_iter().map(|v| v / t).collect()
}

/// Human-readable evidence for one suggestion.
pub fn reasons(e: &Candidate) -> Vec<String> {
    let n = |k: usize, what: &str| if k > 1 { format!("{what} ×{k}") } else { what.to_string() };
    let mut r = Vec::new();
    if e.commits > 0 {
        r.push(format!("co-changed {}x", e.commits));
    } else if e.x[1] > 0.0 {
        r.push("2-hop co-change".into());
    }
    if e.import_links > 0 {
        r.push(n(e.import_links, "imports"));
    }
    if e.call_links > 0 {
        r.push(n(e.call_links, "calls"));
    }
    if e.x[10] > 0.0 {
        r.push("test pair".into());
    } else if e.x[8] >= 2.0_f64.ln_1p() && e.x[9] >= 0.3 {
        r.push("similar path".into());
    }
    if r.is_empty() && e.x[11] >= 1.0 {
        r.push("same dir".into());
    }
    r
}

#[cfg(not(target_arch = "wasm32"))]
fn paths(v: &[String]) -> relate::Value {
    list(v.iter().map(|p| s(p.as_str())).collect())
}

// ------------------------------------------------------------------ review

/// Review a change set (repo-relative paths, as stored on `File.path`).
pub fn plan(corpus: &Corpus, files: &[String]) -> Json {
    plan_with(corpus, &History::full(corpus), files, None)
}

/// Resolve observed behavior through active memory. Native and browser reviews
/// use the same path through source, lesson, measured revision and test file.
#[cfg(not(target_arch = "wasm32"))]
pub fn observations(conn:&mut Connection, files:Option<&[String]>) -> Result<Vec<Json>> {
    db::rows(conn, include_str!("../web/src/observations.cypher"),params(vec![
        ("all",relate::Value::Bool(files.is_none())),
        ("files",list(files.unwrap_or_default().iter().map(s).collect())),
    ]))
}

/// Share one candidate pass between the base model and the local reranker.
pub fn plan_with(corpus:&Corpus, hist:&History, files:&[String], local:Option<&adapt::Local>) -> Json {
    let mut known: Vec<String> = files.iter().filter(|f| corpus.file(f).is_some()).cloned().collect();
    known.sort();
    known.dedup();
    let unknown: Vec<&String> = files.iter().filter(|f| !known.contains(f)).collect();
    let given: Vec<usize> = known.iter().filter_map(|f| corpus.file(f)).collect();
    let ranked = if given.is_empty() { Vec::new() } else { rank(corpus, hist, &given) };
    let adjusted=local.map(|m|m.rerank(corpus,hist,&given,&ranked));
    let scored = ranked.len();
    let prob: HashMap<usize, (usize, f64)> = ranked.iter().zip(probabilities(&ranked)).enumerate().map(|(i, (e, p))| (e.file, (i + 1, p))).collect();
    let baseline = planning::without_history(corpus, &given);
    let row = |e: &Candidate| -> Json {
        let (rank, p) = prob[&e.file];
        let mut with: Vec<&str> = e.with_files.iter().map(|&g| corpus.paths[g].as_str()).collect();
        with.sort_unstable();
        json!({
            "rank": rank,
            "without_history_rank": baseline.get(&e.file),
            "evidence": planning::evidence(corpus, &hist, &given, e.file),
            "file": corpus.paths[e.file],
            "score": (p * 1000.0).round() / 1000.0,
            "cochange": (e.cochange_strict * 100.0).round() / 100.0,
            "commits": e.commits,
            "with_files": with,
            "import_links": e.import_links,
            "call_links": e.call_links,
            "hidden": is_hidden(e),
            "why": reasons(e),
        })
    };
    // the alarm list is evidence-based and independent of rank: every partner git
    // ties to the change (stored-edge rule) that no import or call explains
    let mut hidden_partners: Vec<Json> = ranked.iter().filter(|e| is_hidden(e)).map(row).collect();
    hidden_partners.sort_by(|a, b| b["cochange"].as_f64().unwrap_or(0.0).total_cmp(&a["cochange"].as_f64().unwrap_or(0.0)));
    hidden_partners.truncate(REVIEW_LIMIT);
    let test_plan = planning::tests(corpus, &hist, &given, &ranked);
    let missing: Vec<Json> = review_order(ranked).iter().map(row).collect();
    let mut watch: Vec<String> = known.clone();
    for r in missing.iter().take(10).chain(&hidden_partners) {
        if let Some(f) = r["file"].as_str() {
            if !watch.iter().any(|w| w == f) {
                watch.push(f.to_string());
            }
        }
    }
    let dependents = corpus.imports_out.iter().filter_map(|&(a, b)| {
        (given.contains(&b) && !given.contains(&a)).then_some(a)
    }).collect::<HashSet<_>>().len();
    let hidden = hidden_partners.iter().filter(|r| r["cochange"].as_f64().unwrap_or_default() >= 0.4).count();
    let strong = missing.iter().chain(&hidden_partners).any(|r| r["cochange"].as_f64().unwrap_or_default() >= 0.5);
    let mut out=json!({
        "files": known,
        "unknown_files": unknown,
        "verdict": if given.is_empty() { "UNASSESSED" } else if hidden > 0 { "REVIEW" } else if strong || !unknown.is_empty() { "CHECK" } else { "OK" },
        "direct_dependents": dependents,
        "likely_missing": missing,
        "hidden_partners": hidden_partners,
        "hidden_missing": hidden,
        "candidates_scored": scored,
        "watch": watch,
        "test_plan": test_plan,
        "model": "boosted ranker (LambdaRank trees) over co-change, imports, calls, path names and recency (docs/RANKING.md)",
    });
    if let Some(adjusted)=adjusted{out["local"]=adjusted;}
    out
}

#[cfg(not(target_arch = "wasm32"))]
pub fn review(conn: &mut Connection, files: &[String]) -> Result<Json> {
    review_tests(conn, files, &[], None, None, &mut None)
}

#[cfg(not(target_arch = "wasm32"))]
pub struct Session {
    corpus: Corpus,
    local: adapt::Local,
    history: History,
}

#[cfg(not(target_arch = "wasm32"))]
pub fn review_tests(
    conn: &mut Connection,
    files: &[String],
    failed: &[String],
    xml: Option<&str>,
    rerun: Option<&str>,
    cache: &mut Option<Session>,
) -> Result<Json> {
    let t = Instant::now();
    anyhow::ensure!(rerun.is_none() || xml.is_some(), "A rerun requires a baseline");
    let reused = cache.is_some();
    if cache.is_none() {
        let corpus = Corpus::load(conn)?;
        let local = adapt::Local::fit(&corpus);
        let history = History::full(&corpus);
        *cache = Some(Session {
            corpus,
            local,
            history,
        });
    }
    let Session {
        corpus,
        local,
        history,
    } = cache.as_ref().unwrap();
    let mut result = plan_with(corpus, history, files, Some(local));
    result["reused_index"] = json!(reused);
    let mut watch: Vec<String> = serde_json::from_value(result["watch"].take())?;
    let mut failures = failed.to_vec();
    if let Some(xml) = xml {
        let cases = failure::junit(corpus, xml, rerun).map_err(anyhow::Error::msg)?;
        failures.extend(serde_json::from_value::<Vec<String>>(
            cases["failed_tests"].clone(),
        )?);
        result["junit"] = cases;
    }
    if !failures.is_empty() || xml.is_some() {
        let picks: Vec<_> = result["local"]["top"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| v["file"].as_str().map(String::from))
            .collect();
        result["diagnosis"] = failure::diagnose(corpus, &picks, &failures);
        if (!failures.is_empty()
            || result["junit"]["failed"].as_u64().unwrap_or_default() > 0
            || result["junit"]["comparison"]["unverified"]
                .as_u64()
                .unwrap_or_default()
                > 0)
            && result["verdict"] != "UNASSESSED"
        {
            result["verdict"] = json!("REVIEW");
        }
    }
    for row in result["local"]["top"].as_array().into_iter().flatten() {
        if let Some(path) = row["file"].as_str() {
            if !watch.iter().any(|p| p == path) {
                watch.push(path.to_owned());
            }
        }
    }
    result.as_object_mut().unwrap().remove("watch");
    let known: Vec<String> = serde_json::from_value(result["files"].clone())?;
    let warnings = db::rows(
        conn,
        "MATCH (l:Lesson)-[:APPLIES_TO]->(f:File) WHERE f.path IN $w AND l.closedAt IS NULL \
         RETURN f.path AS file, l.slot AS slot, l.severity AS severity, l.summary AS summary, coalesce(l.source, 'agent') AS source, \
                f.path IN $s AS in_change \
         ORDER BY CASE l.severity WHEN 'critical' THEN 0 WHEN 'high' THEN 1 WHEN 'medium' THEN 2 ELSE 3 END, file, slot",
        params(vec![("w", paths(&watch)), ("s", paths(&known))]),
    )?;
    if warnings
        .iter()
        .any(|w| matches!(w["severity"].as_str(), Some("critical" | "high")))
    {
        result["verdict"] = json!("REVIEW");
    }
    let observed=observations(conn,Some(&known))?;
    if !observed.is_empty() {
        result["test_plan"]["observations"]=json!(observed);
    }
    result["warnings"] = json!(warnings);
    result["compute_ms"] = json!((t.elapsed().as_secs_f64() * 1e5).round() / 100.0);
    Ok(result)
}

// ------------------------------------------------------------------ backtest

/// Commits with 2..=MAX_FILES_PER_COMMIT files can be tested (one file hidden, the rest given).
fn eligible(fs: &[usize]) -> bool {
    fs.len() >= 2 && fs.len() <= MAX_FILES_PER_COMMIT
}

/// Commit indices of each window `(skip, n)`: the n eligible commits after
/// skipping the newest `skip` eligible ones.
fn window_commits(c: &Corpus, windows: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let newest_first: Vec<usize> = (0..c.commits.len()).rev().filter(|&i| eligible(&c.commits[i].1)).collect();
    windows.iter().map(|&(skip, n)| newest_first.iter().copied().skip(skip).take(n).collect()).collect()
}

/// Replay history once; before each test commit is learned, call
/// `visit(window, commit, hidden, given, history)` for every file of it.
fn replay(c: &Corpus, windows: &[(usize, usize)], mut visit: impl FnMut(usize, usize, usize, &[usize], &History)) {
    let mut at: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (w, cs) in window_commits(c, windows).into_iter().enumerate() {
        for i in cs {
            at.entry(i).or_default().push(w);
        }
    }
    let Some(&last) = at.keys().next_back() else { return };
    let mut h = History::new(c);
    for (i, (_, fs)) in c.commits.iter().enumerate().take(last + 1) {
        if let Some(ws) = at.get(&i) {
            for &hid in fs {
                let given: Vec<usize> = fs.iter().copied().filter(|&f| f != hid).collect();
                for &w in ws {
                    visit(w, i, hid, &given, &h);
                }
            }
        }
        h.learn(fs);
    }
}

/// 1-based rank of `hidden` in `scored` (best first, ties by path); None if absent.
fn rank_of(c: &Corpus, scored: &[(usize, f64)], hidden: usize) -> Option<usize> {
    let &(_, sh) = scored.iter().find(|x| x.0 == hidden)?;
    let ph = &c.paths[hidden];
    Some(1 + scored.iter().filter(|&&(f, v)| v > sh || (v == sh && c.paths[f] < *ph)).count())
}

#[derive(Default, Clone, Copy)]
pub struct Tally {
    pub trials: usize,
    pub top1: usize,
    pub top5: usize,
    pub top10: usize,
    pub topk: usize,
    pub rr: f64,
}

impl Tally {
    pub fn add(&mut self, rank: Option<usize>, k: usize) {
        self.trials += 1;
        if let Some(r) = rank {
            self.top1 += (r <= 1) as usize;
            self.top5 += (r <= 5) as usize;
            self.top10 += (r <= 10) as usize;
            self.topk += (r <= k) as usize;
            self.rr += 1.0 / r as f64;
        }
    }
    fn pct(&self, n: usize) -> f64 {
        if self.trials == 0 { 0.0 } else { (1000.0 * n as f64 / self.trials as f64).round() / 10.0 }
    }
    pub fn recall_at_k(&self) -> f64 {
        self.pct(self.topk)
    }
    pub fn json(&self) -> Json {
        let mrr = if self.trials == 0 { 0.0 } else { (1000.0 * self.rr / self.trials as f64).round() / 1000.0 };
        json!({"top1": self.pct(self.top1), "top5": self.pct(self.top5), "top10": self.pct(self.top10), "mrr": mrr})
    }
}

/// Methods compared by the backtest, in display order.
pub const METHODS: [(&str, &str); 7] = [
    ("same_directory", "same directory"),
    ("imports_only", "import graph only"),
    ("cochange_only", "git co-change only"),
    ("previous_ranker", "v1: 4·co-change + imports"),
    ("linear_ranker", "v2: linear, 13 features"),
    ("review_rule", "as shipped in review"),
    ("repocortex", "RepoCortex boosted ranker"),
];
const NM: usize = METHODS.len();
/// How many model suggestions `review` keeps.
pub const REVIEW_LIMIT: usize = 25;

/// Hidden coupling: git ties them (the stored-edge rule) but no import or call does.
pub fn is_hidden(e: &Candidate) -> bool {
    e.import_links == 0 && e.call_links == 0 && e.cochange_strict > 0.0
}

/// The order `review` shows: the model's top [`REVIEW_LIMIT`], hidden partners
/// first (a compiler or test will not point at them), each group in model order.
pub fn review_order(ranked: Vec<Candidate>) -> Vec<Candidate> {
    let mut top: Vec<Candidate> = ranked.into_iter().take(REVIEW_LIMIT).collect();
    top.sort_by_key(|e| !is_hidden(e));
    top
}

/// Ranks of `hidden` under every method of [`METHODS`], same order.
/// Also returns the ranker's rank among candidates that already existed
/// (had history) before the commit: the strict, point-in-time candidate set.
fn method_ranks(c: &Corpus, h: &History, hidden: usize, given: &[usize], m: &Model) -> ([Option<usize>; NM], Option<usize>) {
    let cands = candidates(c, h, given);
    let gs: HashSet<usize> = given.iter().copied().collect();
    let pos = |v: Vec<(usize, f64)>| -> Vec<(usize, f64)> { v.into_iter().filter(|x| x.1 > 0.0).collect() };
    let im: Vec<(usize, f64)> = pos(cands.iter().map(|e| (e.file, e.import_links as f64)).collect());
    let co: Vec<(usize, f64)> = pos(cands.iter().map(|e| (e.file, e.cochange)).collect());
    let v1: Vec<(usize, f64)> = pos(cands.iter().map(|e| (e.file, 4.0 * e.cochange + e.import_links as f64)).collect());
    let lin: Vec<(usize, f64)> = cands.iter().map(|e| (e.file, dot(&WEIGHTS, &e.x))).collect();
    let ranked = rank_boosted(c, cands, m);
    let model: Vec<(usize, f64)> = ranked.iter().map(|e| (e.file, e.score)).collect();
    let existed: Vec<(usize, f64)> = model.iter().copied().filter(|&(f, _)| h.churn(f) > 0).collect();
    let shown = review_order(ranked);
    let review = shown.iter().position(|e| e.file == hidden).map(|i| i + 1);
    // naive baseline: other files of the same directories, most-churned first
    let dirs: HashSet<&str> = given.iter().map(|&g| c.meta[g].dir.as_str()).collect();
    let dir: Vec<(usize, f64)> = (0..c.paths.len()).filter(|&f| h.churn(f) > 0 && !gs.contains(&f) && dirs.contains(c.meta[f].dir.as_str())).map(|f| (f, h.churn(f) as f64)).collect();
    ([rank_of(c, &dir, hidden), rank_of(c, &im, hidden), rank_of(c, &co, hidden), rank_of(c, &v1, hidden), rank_of(c, &lin, hidden), review, rank_of(c, &model, hidden)], rank_of(c, &existed, hidden))
}

/// Trial classes of the ceiling analysis, from hopeless to predictable.
pub const CLASSES: [(&str, &str); 3] = [
    ("new", "brand-new file: first appears in this very commit"),
    ("no_tie", "existed, but no earlier co-change and no import/call link with the rest"),
    ("predictable", "an earlier co-change or an import/call link with the rest"),
];

/// Which [`CLASSES`] entry a trial falls in: can history (plus the static
/// graph) tie the hidden file to the files that were kept?
pub fn trial_class(c: &Corpus, h: &History, hidden: usize, given: &[usize]) -> usize {
    if h.churn(hidden) == 0 {
        return 0;
    }
    let linked = given.iter().any(|&g| h.pair(g, hidden) > 0 || c.imports[g].binary_search(&hidden).is_ok() || c.calls[g].binary_search(&hidden).is_ok());
    if linked { 2 } else { 1 }
}

/// Commit-size buckets (files in the commit, hidden one included).
pub const SIZES: [(usize, usize); 5] = [(2, 2), (3, 5), (6, 10), (11, 20), (21, 40)];

fn size_bucket(files: usize) -> usize {
    SIZES.iter().position(|&(lo, hi)| files >= lo && files <= hi).unwrap_or(SIZES.len() - 1)
}

/// The ceiling analysis of one window from `(files in commit, class, ranker
/// rank, rank among files that existed before the commit)` per trial: class shares, candidate coverage (the best recall any ordering of
/// the candidate set could reach), and the ranker per class and per commit size.
pub fn ceiling(trials: impl Iterator<Item = (usize, usize, Option<usize>, Option<usize>)>, k: usize) -> Json {
    let (mut all, mut cls, mut size, mut size_pred) = (Tally::default(), [Tally::default(); 3], [Tally::default(); SIZES.len()], [Tally::default(); SIZES.len()]);
    let (mut existing, mut existing_pit) = (Tally::default(), Tally::default());
    let (mut cov, mut cls_cov, mut size_cov) = (0usize, [0usize; 3], [0usize; SIZES.len()]);
    for (files, class, rank, pit) in trials {
        let b = size_bucket(files);
        all.add(rank, k);
        if class > 0 {
            existing.add(rank, k);
            existing_pit.add(pit, k);
        }
        cls[class].add(rank, k);
        size[b].add(rank, k);
        if class == 2 {
            size_pred[b].add(rank, k);
        }
        let covered = rank.is_some() as usize;
        cov += covered;
        cls_cov[class] += covered;
        size_cov[b] += covered;
    }
    let pct = |a: usize, b: usize| if b == 0 { 0.0 } else { (1000.0 * a as f64 / b as f64).round() / 10.0 };
    Json::Object(serde_json::Map::from_iter([
        ("trials".to_string(), json!(all.trials)),
        ("coverage".to_string(), json!(pct(cov, all.trials))),
        ("predictable_share".to_string(), json!(pct(cls[2].trials, all.trials))),
        ("predictable".to_string(), cls[2].json()),
        ("all".to_string(), all.json()),
        ("existing".to_string(), existing.json()),
        ("existing_point_in_time".to_string(), existing_pit.json()),
        (
            "classes".to_string(),
            CLASSES
                .iter()
                .enumerate()
                .map(|(j, (key, what))| json!({"class": key, "what": what, "trials": cls[j].trials, "share": pct(cls[j].trials, all.trials), "coverage": pct(cls_cov[j], cls[j].trials), "metrics": cls[j].json()}))
                .collect(),
        ),
        (
            "by_size".to_string(),
            SIZES
                .iter()
                .enumerate()
                .map(|(j, &(lo, hi))| {
                    let files = if lo == hi { lo.to_string() } else { format!("{lo}-{hi}") };
                    json!({"files": files, "trials": size[j].trials, "share": pct(size[j].trials, all.trials), "coverage": pct(size_cov[j], size[j].trials), "predictable_share": pct(size_pred[j].trials, size[j].trials), "metrics": size[j].json(), "predictable": size_pred[j].json()})
                })
                .collect(),
        ),
    ]))
}

/// Leave-one-out backtest of "what did I forget?" over the last `n_test`
/// eligible commits (after skipping the newest `skip`), plus the four
/// windows of the same size before it.
#[cfg(not(target_arch = "wasm32"))]
pub fn backtest(conn: &mut Connection, n_test: usize, k: usize, skip: usize) -> Result<Json> {
    let t = Instant::now();
    let c = Corpus::load(conn)?;
    let windows: Vec<(usize, usize)> = (0..5).map(|j| (skip + j * n_test, n_test)).collect();
    // one replay per window, in parallel: each trial records the hidden file's rank under every method
    type Row = (usize, usize, usize, bool, usize, ([Option<usize>; NM], Option<usize>));
    let per_window: Vec<Vec<Row>> = std::thread::scope(|sc| {
        let hs: Vec<_> = windows
            .iter()
            .map(|&win| {
                let c = &c;
                sc.spawn(move || {
                    let mut rows: Vec<Row> = Vec::new();
                    replay(c, &[win], |_, i, hid, given, h| {
                        let linked = given.iter().any(|&g| c.imports[g].binary_search(&hid).is_ok());
                        rows.push((i, hid, given.len(), linked, trial_class(c, h, hid, given), method_ranks(c, h, hid, given, model())));
                    });
                    rows
                })
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut tallies = vec![[Tally::default(); NM]; windows.len()];
    let mut commits_seen: Vec<HashSet<usize>> = vec![HashSet::new(); windows.len()];
    let (mut invisible, mut caught) = (0usize, 0usize);
    let mut examples: Vec<Json> = Vec::new();
    for (w, rows) in per_window.iter().enumerate() {
        for &(i, hid, n_given, linked, _, (ranks, _)) in rows {
            for (m, r) in ranks.iter().enumerate() {
                tallies[w][m].add(*r, k);
            }
            commits_seen[w].insert(i);
            if w == 0 && !linked {
                invisible += 1;
                if ranks[NM - 1].is_some_and(|r| r <= k) {
                    caught += 1;
                    let p = &c.paths[hid];
                    if examples.len() < 6 && !p.contains("test") {
                        let sha = &c.commits[i].0;
                        examples.push(json!({"commit": &sha[..10.min(sha.len())], "forgot": p, "given": n_given, "rank": ranks[NM - 1]}));
                    }
                }
            }
        }
    }
    let main = &tallies[0];
    let fit_lo = FIT_WINDOWS[0];
    let fit_hi = FIT_WINDOWS[FIT_WINDOWS.len() - 1] + 60;
    let per_method = |ts: &[Tally; NM]| -> Json {
        let mut m = serde_json::Map::new();
        for (j, (key, _)) in METHODS.iter().enumerate() {
            m.insert(key.to_string(), ts[j].json());
        }
        Json::Object(m)
    };
    let ceilings: Vec<Json> = per_window.iter().map(|rows| ceiling(rows.iter().map(|r| (r.2 + 1, r.4, r.5 .0[NM - 1], r.5 .1)), k)).collect();
    let win_json: Vec<Json> = windows
        .iter()
        .zip(&tallies)
        .zip(&commits_seen)
        .zip(&ceilings)
        .filter(|(((_, ts), _), _)| ts[0].trials > 0)
        .map(|(((&(s, n), ts), cs), ceil)| {
            let role = if s < fit_hi && s + n > fit_lo { "fit" } else { "held-out" };
            json!({"skip": s, "commits": cs.len(), "trials": ts[0].trials, "role": role, "metrics": per_method(ts), "ceiling": ceil})
        })
        .collect();
    Ok(json!({
        "test_commits": commits_seen[0].len(),
        "trials": main[0].trials,
        "k": k,
        "recall_at_k": Json::Object(METHODS.iter().enumerate().map(|(j, (key, _))| (key.to_string(), json!(main[j].recall_at_k()))).collect()),
        "metrics": per_method(main),
        "ceiling": ceilings[0],
        "windows": win_json,
        "invisible_to_imports": invisible,
        "caught_although_invisible": caught,
        "examples": examples,
        "skipped_newest": skip,
        "model": {"features": FEATURES, "linear_weights": WEIGHTS, "boosted_trees": model().trees.len(), "fit_windows": FIT_WINDOWS.iter().map(|s| json!({"skip": s, "commits": 60})).collect::<Vec<_>>()},
        "method": "hide one file of each test commit, rank suggestions from the rest; co-change stats rebuilt only from earlier commits (commits > 40 files ignored); both rankers (linear v2 and boosted trees) fitted on eligible commits 61-300 from newest and frozen; import/call graph and path vocabulary from the current index",
        "compute_ms": (t.elapsed().as_secs_f64() * 1e5).round() / 100.0,
    }))
}

// ------------------------------------------------------------------ fitting

/// Deterministic negative sampling cap per trial when fitting (uniform
/// sampling of alternatives keeps conditional-logit estimates consistent).
const FIT_NEGATIVES: usize = 200;

struct FitTrial {
    window: usize,
    /// row 0 = the hidden file, the rest = sampled other candidates
    x: Vec<[f64; NF]>,
}

/// Maximise the conditional-logit likelihood Σ log softmax(x·w)[hidden] − ½·l2·|w|²
/// (in standardised feature space) by damped Newton steps. Returns raw-scale weights.
pub fn fit_conditional_logit(trials: &[Vec<[f64; NF]>], l2: f64) -> [f64; NF] {
    let rows = trials.iter().map(Vec::len).sum::<usize>().max(1) as f64;
    let mut mu = [0.0; NF];
    let mut sd = [0.0; NF];
    for x in trials.iter().flatten() {
        for j in 0..NF {
            mu[j] += x[j] / rows;
        }
    }
    for x in trials.iter().flatten() {
        for j in 0..NF {
            sd[j] += (x[j] - mu[j]).powi(2) / rows;
        }
    }
    for v in &mut sd {
        *v = v.sqrt() + 1e-9;
    }
    let z: Vec<Vec<[f64; NF]>> = trials
        .iter()
        .map(|t| t.iter().map(|x| std::array::from_fn(|j| (x[j] - mu[j]) / sd[j])).collect())
        .collect();
    let n = z.len().max(1) as f64;
    let eval = |w: &[f64; NF], deriv: bool| -> (f64, [f64; NF], [[f64; NF]; NF]) {
        let (mut ll, mut g, mut hm) = (0.0, [0.0; NF], [[0.0; NF]; NF]);
        for t in &z {
            let s: Vec<f64> = t.iter().map(|x| dot(w, x)).collect();
            let m = s.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let e: Vec<f64> = s.iter().map(|v| (v - m).exp()).collect();
            let tot: f64 = e.iter().sum();
            ll += (e[0] / tot).max(1e-300).ln();
            if !deriv {
                continue;
            }
            let mut mean = [0.0; NF];
            for (x, ei) in t.iter().zip(&e) {
                let p = ei / tot;
                for a in 0..NF {
                    mean[a] += p * x[a];
                    for b in 0..NF {
                        hm[a][b] -= p * x[a] * x[b];
                    }
                }
            }
            for a in 0..NF {
                g[a] += t[0][a] - mean[a];
                for b in 0..NF {
                    hm[a][b] += mean[a] * mean[b];
                }
            }
        }
        let reg: f64 = w.iter().map(|v| v * v).sum();
        let mut gg = [0.0; NF];
        for a in 0..NF {
            gg[a] = g[a] / n - l2 * w[a];
            for (b, v) in hm[a].iter_mut().enumerate() {
                *v = *v / n - if a == b { l2 } else { 0.0 };
            }
        }
        (ll / n - 0.5 * l2 * reg, gg, hm)
    };
    let mut w = [0.0; NF];
    let (mut f, mut g, mut hm) = eval(&w, true);
    for _ in 0..30 {
        let step = solve(hm, g.map(|v| -v));
        let mut t = 1.0;
        let mut next = w;
        loop {
            for j in 0..NF {
                next[j] = w[j] + t * step[j];
            }
            let (f2, _, _) = eval(&next, false);
            if f2 >= f - 1e-12 || t < 1e-4 {
                break;
            }
            t /= 2.0;
        }
        let (f2, g2, h2) = eval(&next, true);
        let done = (f2 - f).abs() < 1e-9;
        (w, f, g, hm) = (next, f2, g2, h2);
        if done {
            break;
        }
    }
    std::array::from_fn(|j| w[j] / sd[j])
}

/// Solve `a · x = b` by Gaussian elimination with partial pivoting.
fn solve(mut a: [[f64; NF]; NF], mut b: [f64; NF]) -> [f64; NF] {
    for col in 0..NF {
        let piv = (col..NF).max_by(|&i, &j| a[i][col].abs().total_cmp(&a[j][col].abs())).unwrap_or(col);
        a.swap(col, piv);
        b.swap(col, piv);
        let d = a[col][col];
        if d.abs() < 1e-15 {
            continue;
        }
        let pivot_row = a[col];
        for r in col + 1..NF {
            let f = a[r][col] / d;
            for (v, p) in a[r][col..].iter_mut().zip(&pivot_row[col..]) {
                *v -= f * p;
            }
            b[r] -= f * b[col];
        }
    }
    let mut x = [0.0; NF];
    for r in (0..NF).rev() {
        let s: f64 = (r + 1..NF).map(|c| a[r][c] * x[c]).sum();
        x[r] = if a[r][r].abs() < 1e-15 { 0.0 } else { (b[r] - s) / a[r][r] };
    }
    x
}

/// Refit both rankers on the fit windows (never the newest `skip` commits):
/// the linear [`WEIGHTS`] and the boosted [`model`], with leave-one-window-out
/// scores so every choice can be judged without the test window. With
/// `model_out`, the boosted model is written there (the shipped file is
/// `src/review/ranker_model.json`).
#[cfg(not(target_arch = "wasm32"))]
pub fn fit(conn: &mut Connection, n: usize, l2: f64, model_out: Option<&str>) -> Result<Json> {
    let t = Instant::now();
    let c = Corpus::load(conn)?;
    let windows: Vec<(usize, usize)> = FIT_WINDOWS.iter().map(|&s| (s, n)).collect();
    let mut data: Vec<FitTrial> = Vec::new();
    let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
    replay(&c, &windows, |w, _, hid, given, h| {
        let cands = candidates(&c, h, given);
        let Some(pos) = cands.iter().position(|e| e.file == hid) else { return };
        let mut x = vec![cands[pos].x];
        let mut rest: Vec<usize> = (0..cands.len()).filter(|&j| j != pos).collect();
        // deterministic partial Fisher-Yates
        let take = rest.len().min(FIT_NEGATIVES);
        for j in 0..take {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let r = j + (seed % (rest.len() - j) as u64) as usize;
            rest.swap(j, r);
            x.push(cands[rest[j]].x);
        }
        data.push(FitTrial { window: w, x });
    });
    let pick = |keep: &dyn Fn(usize) -> bool| -> Vec<Vec<[f64; NF]>> { data.iter().filter(|d| keep(d.window)).map(|d| d.x.clone()).collect() };
    // linear: only the first NL features (the others are zeroed, so they weigh 0)
    let linear = |v: Vec<Vec<[f64; NF]>>| -> Vec<Vec<[f64; NF]>> { v.into_iter().map(|t| t.into_iter().map(|x| std::array::from_fn(|j| if j < NL { x[j] } else { 0.0 })).collect()).collect() };
    let all = fit_conditional_logit(&linear(pick(&|_| true)), l2);
    let folds: Vec<[f64; NF]> = (0..windows.len()).map(|hold| fit_conditional_logit(&linear(pick(&|w| w != hold)), l2)).collect();
    // boosted: all windows plus one model per held-out window, in parallel
    let params = Params::default();
    let mut trained: Vec<Vec<boost::Tree>> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..=windows.len())
            .map(|hold| {
                let groups = pick(&|w| w != hold);
                let params = &params;
                sc.spawn(move || boost::train(&groups, params))
            })
            .collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    let trees = trained.pop().unwrap_or_default();
    let fold_models: Vec<Model> = trained.into_iter().map(|trees| Model { features: FEATURES.map(String::from).to_vec(), params: params.clone(), scale: 1.0, trees }).collect();
    // the softmax scale behind review's "chance", fitted on out-of-fold scores
    let oof_scores: Vec<Vec<f64>> = data.iter().map(|d| d.x.iter().map(|x| fold_models[d.window].score(x)).collect()).collect();
    let scale = boost::fit_scale(&oof_scores);
    let boosted = Model { features: FEATURES.map(String::from).to_vec(), params: params.clone(), scale, trees };
    // score: in-sample (final) and out-of-fold (fold weights / models on their held-out window)
    let mut tl = vec![[Tally::default(); 4]; windows.len()];
    replay(&c, &windows, |w, _, hid, given, h| {
        let cands = candidates(&c, h, given);
        for (j, tally) in tl[w].iter_mut().enumerate() {
            let sc: Vec<(usize, f64)> = cands
                .iter()
                .map(|e| {
                    let v = match j {
                        0 => dot(&all, &e.x),
                        1 => dot(&folds[w], &e.x),
                        2 => boosted.score(&e.x),
                        _ => fold_models[w].score(&e.x),
                    };
                    (e.file, v)
                })
                .collect();
            tally.add(rank_of(&c, &sc, hid), 5);
        }
    });
    let pooled = |j: usize| -> Json {
        let mut p = Tally::default();
        for w in &tl {
            let x = w[j];
            p.trials += x.trials;
            p.top1 += x.top1;
            p.top5 += x.top5;
            p.top10 += x.top10;
            p.topk += x.topk;
            p.rr += x.rr;
        }
        p.json()
    };
    if let Some(path) = model_out {
        std::fs::write(path, serde_json::to_string(&boosted)? + "\n")?;
    }
    let r3 = |v: f64| (v * 1000.0).round() / 1000.0;
    Ok(json!({
        "fitted_weights": FEATURES.iter().zip(all).take(NL).map(|(f, w)| json!({"feature": f, "weight": r3(w)})).collect::<Vec<_>>(),
        "weights_array": all.map(r3),
        "windows": windows.iter().enumerate().map(|(j, &(s, n))| json!({
            "skip": s, "commits": n, "trials": tl[j][0].trials,
            "in_sample": tl[j][0].json(), "leave_one_window_out": tl[j][1].json(),
            "boosted_in_sample": tl[j][2].json(), "boosted_leave_one_window_out": tl[j][3].json(),
        })).collect::<Vec<_>>(),
        "pooled_leave_one_window_out": {"linear": pooled(1), "boosted": pooled(3)},
        "boosted": {"trees": boosted.trees.len(), "scale": r3(boosted.scale), "params": params, "matches_shipped": boosted == *model(), "written_to": model_out},
        "l2": l2,
        "negatives_per_trial": FIT_NEGATIVES,
        "compute_ms": (t.elapsed().as_secs_f64() * 1e5).round() / 100.0,
    }))
}
