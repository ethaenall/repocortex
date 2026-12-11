//! Reconcile test failures with a review without mixing outcomes into training.
//! No suite output, failure messages or absolute CI paths are returned.
use super::{eligible, Corpus, Json};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

const MAX_REPORT: usize = 8 * 1024 * 1024;

fn resolve(c: &Corpus, raw: &str) -> Option<usize> {
    let path = raw.trim().replace('\\', "/");
    let path = path.trim_start_matches("./");
    if let Some(id) = c.file(path) {
        return Some(id);
    }
    if !(path.starts_with('/') || path.as_bytes().get(1) == Some(&b':')) || path.len() > 4096 {
        return None;
    }
    let mut found = path
        .match_indices('/')
        .filter_map(|(i, _)| c.file(&path[i + 1..]));
    found.next().filter(|_| found.next().is_none())
}

#[derive(PartialEq, Eq, Clone, Copy)]
pub(crate) enum Status {
    Pass,
    Fail,
    Skip,
}
pub(crate) type Run = BTreeMap<[String; 4], (Option<usize>, Status)>;
pub(crate) fn parse(c: Option<&Corpus>, text: &str) -> Result<Run, String> {
    if text.len() > MAX_REPORT {
        return Err("JUnit XML exceeds 8 MiB".into());
    }
    let opts = roxmltree::ParsingOptions {
        allow_dtd: false,
        nodes_limit: 200_000,
        ..Default::default()
    };
    let doc = roxmltree::Document::parse_with_options(text, opts)
        .map_err(|_| "Could not parse JUnit XML")?;
    if !matches!(
        doc.root_element().tag_name().name(),
        "testsuites" | "testsuite"
    ) {
        return Err("Expected JUnit XML with a testsuite or testsuites root".into());
    }
    // A challenge needs comparable assertion outcomes, never setup errors.
    if c.is_none()
        && doc.descendants().any(|n| {
            n.has_tag_name("error")
                || (n.is_element() && n.attribute("errors").is_some_and(|v| v != "0"))
        })
    {
        return Err("JUnit contains errors".into());
    }
    let mut run = Run::new();
    for node in doc.descendants().filter(|n| n.has_tag_name("testcase")) {
        let suite = node.ancestors().find(|n| n.has_tag_name("testsuite"));
        let path = node
            .attribute("file")
            .or_else(|| suite.and_then(|s| s.attribute("file")))
            .unwrap_or("");
        let file = c.and_then(|c| resolve(c, path));
        let name = node
            .attribute("name")
            .filter(|s| !s.trim().is_empty())
            .ok_or("Missing test name")?;
        let key = [
            file.zip(c)
                .map(|(i, c)| c.paths[i].as_str())
                .unwrap_or(path)
                .to_owned(),
            suite
                .and_then(|s| s.attribute("name"))
                .unwrap_or("")
                .to_owned(),
            node.attribute("classname").unwrap_or("").to_owned(),
            name.to_owned(),
        ];
        let status = if node
            .children()
            .any(|n| n.has_tag_name("failure") || n.has_tag_name("error"))
        {
            Status::Fail
        } else if node.children().any(|n| n.has_tag_name("skipped")) {
            Status::Skip
        } else {
            Status::Pass
        };
        if run.insert(key, (file, status)).is_some() {
            return Err(
                "Duplicate test identity. Export one result per suite, file, class and test name."
                    .into(),
            );
        }
    }
    if c.is_none() {
        let root = doc.root_element();
        for (key, count) in [
            ("tests", run.len()),
            (
                "failures",
                run.values().filter(|(_, s)| *s == Status::Fail).count(),
            ),
            (
                "skipped",
                run.values().filter(|(_, s)| *s == Status::Skip).count(),
            ),
        ] {
            if root
                .attribute(key)
                .is_some_and(|v| v.parse::<usize>() != Ok(count))
            {
                return Err("JUnit totals disagree with test cases".into());
            }
        }
    }
    if run.is_empty() {
        return Err("No test cases found".into());
    }
    Ok(run)
}

/// A failed test missing from the second run must never count as a fix.
pub fn junit(c: &Corpus, before: &str, after: Option<&str>) -> Result<Json, String> {
    let first = parse(Some(c), before)?;
    let second = after.map(|s| parse(Some(c), s)).transpose()?;
    let latest = second.as_ref().unwrap_or(&first);
    let mut passed = 0;
    let mut skipped = 0;
    let mut unmatched = 0;
    let mut files = BTreeSet::new();
    for (id, status) in latest.values() {
        match status {
            Status::Pass => passed += 1,
            Status::Skip => skipped += 1,
            Status::Fail => {
                if let Some(i) = id {
                    files.insert(&c.paths[*i]);
                } else {
                    unmatched += 1
                }
            }
        }
    }
    let delta = second.as_ref().map(|next| {
        let (mut fixed, mut still, mut unverified) = (0, 0, 0);
        for (id, (_, s)) in &first {
            if *s != Status::Fail {
                continue;
            }
            match next.get(id).map(|x| x.1) {
                Some(Status::Pass) => fixed += 1,
                Some(Status::Fail) => still += 1,
                _ => unverified += 1,
            }
        }
        let new = next
            .iter()
            .filter(|(id, (_, s))| {
                *s == Status::Fail && first.get(*id).map(|x| x.1) != Some(Status::Fail)
            })
            .count();
        json!({"fixed":fixed,"still_failing":still,"new_failures":new,"unverified":unverified})
    });
    Ok(
        json!({"passed":passed,"skipped":skipped,"failed":latest.len()-passed-skipped,"unmatched":unmatched,"failed_tests":files,"comparison":delta}),
    )
}

// Reverse BFS once per candidate, following only actual directed imports.
// File-level calls in the portable projection have lost direction, so they
// cannot justify a directed route. Stop at four edges.
fn routes(c: &Corpus, target: usize, tests: &BTreeSet<usize>) -> BTreeMap<usize, Vec<String>> {
    let mut back = vec![usize::MAX; c.paths.len()];
    let mut queue = VecDeque::from([(target, 0)]);
    back[target] = target;
    let mut out = BTreeMap::new();
    while let Some((to, d)) = queue.pop_front() {
        if d == 4 {
            continue;
        }
        for &from in &c.imports[to] {
            if back[from] != usize::MAX || !c.imports_out.contains(&(from, to)) {
                continue;
            }
            back[from] = to;
            queue.push_back((from, d + 1));
            if tests.contains(&from) {
                let mut path = vec![c.paths[from].clone()];
                let mut current = from;
                while current != target {
                    current = back[current];
                    path.push(c.paths[current].clone());
                }
                out.insert(from, path);
            }
        }
    }
    out
}

/// Distinct joint revisions reorder the local top five. An independent exact
/// set cover picks the smallest inspection list linking all reachable failures.
pub fn diagnose(c: &Corpus, picks: &[String], failed: &[String]) -> Json {
    let tests: BTreeSet<_> = failed.iter().filter_map(|t| resolve(c, t)).collect();
    let mut seen = HashSet::new();
    let mut rows = Vec::new();
    for (rank, path) in picks.iter().take(5).enumerate() {
        let Some(f) = c.file(path) else { continue };
        if !seen.insert(f) {
            continue;
        }
        let mut commits = Vec::new();
        let mut shared = BTreeSet::new();
        for (sha, files) in c.commits.iter().rev() {
            if !eligible(files) || !files.contains(&f) {
                continue;
            }
            let mut joint = false;
            for &i in files {
                if i != f && tests.contains(&i) {
                    shared.insert(i);
                    joint = true;
                }
            }
            if joint {
                commits.push(sha);
            }
        }
        let routes = routes(c, f, &tests);
        let route_list: Vec<_> = routes.values().collect();
        let paired: Vec<_> = shared.iter().map(|&i| &c.paths[i]).collect();
        let mut covered = shared;
        covered.extend(routes.keys().copied());
        let row = json!({"file":path,"rank":rank+1,"commits":commits,"tests":paired,"import_paths":route_list});
        rows.push((commits.len(), covered, row));
    }
    rows.sort_by_key(|(n, _, _)| std::cmp::Reverse(*n));
    let mut reach = BTreeMap::<usize, u32>::new();
    for (i, (_, covered, _)) in rows.iter().enumerate() {
        for &t in covered {
            *reach.entry(t).or_default() |= 1 << i;
        }
    }
    let subset = (0u32..1 << rows.len())
        .filter(|m| reach.values().all(|r| m & r != 0))
        .min_by_key(|m| (m.count_ones(), *m))
        .unwrap_or(0);
    let inspect: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(i, _)| subset & (1 << i) != 0)
        .map(|(_, r)| &r.2["file"])
        .collect();
    let unexplained: Vec<_> = tests
        .iter()
        .filter(|i| !reach.contains_key(i))
        .map(|&i| &c.paths[i])
        .collect();
    let top: Vec<_> = rows.iter().map(|r| &r.2).collect();
    json!({"top":top,"inspect":inspect,"unexplained":unexplained,"matched_files":tests.len(),
      "unknown_inputs":failed.iter().filter(|f|resolve(c,f).is_none()).count()})
}
