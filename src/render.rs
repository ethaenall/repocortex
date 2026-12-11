//! Human-readable terminal rendering for CLI results (`--json` prints raw).

use std::io::IsTerminal;

use serde_json::Value as Json;

pub struct Style {
    color: bool,
}

impl Style {
    pub fn detect() -> Self {
        Self { color: std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none() }
    }
    fn paint(&self, code: &str, s: &str) -> String {
        if self.color { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
    }
    pub fn bold(&self, s: &str) -> String { self.paint("1", s) }
    pub fn dim(&self, s: &str) -> String { self.paint("2", s) }
    pub fn cyan(&self, s: &str) -> String { self.paint("36", s) }
    pub fn green(&self, s: &str) -> String { self.paint("32", s) }
    pub fn yellow(&self, s: &str) -> String { self.paint("33", s) }
    pub fn red(&self, s: &str) -> String { self.paint("31", s) }
    pub fn magenta(&self, s: &str) -> String { self.paint("35", s) }
}

fn st(v: &Json) -> String {
    match v {
        Json::String(s) => s.clone(),
        Json::Null => "–".into(),
        Json::Number(n) => {
            if let Some(f) = n.as_f64().filter(|f| f.fract() != 0.0) { format!("{f:.2}") } else { n.to_string() }
        }
        Json::Array(a) => a.iter().map(st).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

pub fn trunc(s: &str, n: usize) -> String {
    if s.chars().count() <= n { s.to_string() } else { format!("{}…", s.chars().take(n.saturating_sub(1)).collect::<String>()) }
}

fn wrap(s: &str, width: usize, indent: &str) -> String {
    let mut out = String::new();
    let mut line = String::new();
    for w in s.split_whitespace() {
        if !line.is_empty() && line.chars().count() + w.chars().count() + 1 > width {
            out.push_str(indent);
            out.push_str(&line);
            out.push('\n');
            line.clear();
        }
        if !line.is_empty() { line.push(' '); }
        line.push_str(w);
    }
    if !line.is_empty() {
        out.push_str(indent);
        out.push_str(&line);
        out.push('\n');
    }
    out
}

pub fn day(v: &Json) -> String {
    st(v).chars().take(10).collect()
}

fn sev(s: &Style, v: &Json) -> String {
    let t = v.as_str().unwrap_or("");
    let tag = format!("{:<8}", t.to_uppercase());
    match t {
        "critical" => s.red(&s.bold(&tag)),
        "high" => s.red(&tag),
        "medium" => s.yellow(&tag),
        _ => s.dim(&tag),
    }
}

/// Plain table: header + rows, column widths from content (capped).
pub fn table(s: &Style, cols: &[&str], rows: &[Vec<String>], caps: &[usize]) -> String {
    let mut w: Vec<usize> = cols.iter().map(|c| c.chars().count()).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            w[i] = w[i].max(c.chars().count().min(caps.get(i).copied().unwrap_or(60)));
        }
    }
    let mut out = String::new();
    let head: Vec<String> = cols.iter().enumerate().map(|(i, c)| format!("{:<w$}", c, w = w[i])).collect();
    out.push_str(&s.dim(&format!("  {}", head.join("  "))));
    out.push('\n');
    for r in rows {
        let cells: Vec<String> = r
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let t = trunc(c, w[i]);
                let pad = w[i].saturating_sub(t.chars().count());
                if c.parse::<f64>().is_ok() { format!("{}{}", " ".repeat(pad), t) } else { format!("{}{}", t, " ".repeat(pad)) }
            })
            .collect();
        out.push_str(&format!("  {}\n", cells.join("  ")));
    }
    out
}

/// Split `s` into lines of at most `width` chars, breaking at whitespace
/// where possible (hard-splitting words longer than the width).
fn wrap_cell(s: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in s.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        loop {
            let used = line.chars().count();
            let sep = usize::from(used > 0);
            if used + sep + word.len() <= width {
                if sep == 1 {
                    line.push(' ');
                }
                line.extend(word.iter());
                break;
            }
            if used > 0 {
                lines.push(std::mem::take(&mut line));
                continue;
            }
            let rest = word.split_off(width);
            lines.push(word.iter().collect());
            word = rest;
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

/// Like [`table`], but long cells wrap onto continuation lines instead of
/// being cut with "…" (the generic Cypher view).
pub fn table_wrapped(s: &Style, cols: &[&str], rows: &[Vec<String>], cap: usize) -> String {
    let mut w: Vec<usize> = cols.iter().map(|c| c.chars().count()).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            w[i] = w[i].max(c.chars().count().min(cap));
        }
    }
    let mut out = String::new();
    let head: Vec<String> = cols.iter().enumerate().map(|(i, c)| format!("{:<w$}", c, w = w[i])).collect();
    out.push_str(&s.dim(&format!("  {}", head.join("  "))));
    out.push('\n');
    for r in rows {
        let cells: Vec<Vec<String>> = r.iter().enumerate().map(|(i, c)| wrap_cell(c, w[i])).collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
        for k in 0..height {
            let line: Vec<String> = cells
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let t = c.get(k).map(String::as_str).unwrap_or("");
                    let pad = w[i].saturating_sub(t.chars().count());
                    if r[i].parse::<f64>().is_ok() { format!("{}{}", " ".repeat(pad), t) } else { format!("{}{}", t, " ".repeat(pad)) }
                })
                .collect();
            out.push_str(&format!("  {}\n", line.join("  ").trim_end()));
        }
    }
    out
}

fn footer(s: &Style, v: &Json) -> String {
    match v.get("elapsed_ms").and_then(Json::as_f64) {
        Some(ms) => s.dim(&format!("  ⏱  {ms:.2} ms on Relate\n")),
        None => String::new(),
    }
}

/// One line of provenance for a lesson row: `source`, and for git-mined
/// lessons the commits (short sha + date) and authors they rest on.
pub fn provenance(r: &Json) -> Option<String> {
    let source = r["source"].as_str()?;
    let shas: Vec<String> = r["commits"]
        .as_array()
        .into_iter()
        .flatten()
        .zip(r["commit_dates"].as_array().into_iter().flatten().map(Some).chain(std::iter::repeat(None)))
        .map(|(c, d)| {
            let c = c.as_str().unwrap_or("");
            let c = &c[..c.len().min(8)];
            match d.and_then(Json::as_str) {
                Some(d) => format!("{c} ({})", &d[..d.len().min(10)]),
                None => c.to_string(),
            }
        })
        .collect();
    if shas.is_empty() {
        return (source != "agent").then(|| format!("source: {source}"));
    }
    let shown: Vec<&String> = shas.iter().take(4).collect();
    let more = if shas.len() > 4 { format!(" +{} more", shas.len() - 4) } else { String::new() };
    let mut authors: Vec<&str> = r["authors"].as_array().into_iter().flatten().filter_map(Json::as_str).collect();
    authors.sort();
    authors.dedup();
    let kind = r["kind"].as_str().map(|k| format!(" {k}")).unwrap_or_default();
    Some(format!(
        "⛏ {source}{kind}: {}{more}{}",
        shown.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(" → "),
        if authors.is_empty() { String::new() } else { format!(" · {}", authors.join(", ")) }
    ))
}

pub fn render(kind: &str, v: &Json) -> String {
    let s = Style::detect();
    let mut o = String::new();
    match kind {
        "stats" => {
            o += &format!("{} {} nodes · {} relationships\n\n", s.bold("Relate store:"), s.cyan(&st(&v["nodes"])), s.cyan(&st(&v["edges"])));
            let l: Vec<Vec<String>> = v["labels"].as_array().into_iter().flatten().map(|r| vec![st(&r["label"]), st(&r["count"])]).collect();
            o += &table(&s, &["label", "count"], &l, &[20, 10]);
            o.push('\n');
            let r: Vec<Vec<String>> = v["relationships"].as_array().into_iter().flatten().map(|r| vec![st(&r["type"]), st(&r["count"])]).collect();
            o += &table(&s, &["relationship", "count"], &r, &[20, 10]);
        }
        "blast" => {
            o += &format!(
                "{} {}\n  {} impacted files · {} hidden co-change traps · {} active agent warnings\n\n",
                s.bold("💥 Blast radius of"),
                s.cyan(&st(&v["target"])),
                s.bold(&st(&v["impacted_files"])),
                s.yellow(&st(&v["hidden_co_change_traps"])),
                s.red(&st(&v["active_warnings"]))
            );
            let rows: Vec<Vec<String>> = v["impact"]
                .as_array()
                .into_iter()
                .flatten()
                .take(15)
                .map(|r| {
                    let via: Vec<String> = r["via"].as_array().into_iter().flatten().map(|x| {
                        let t = x.as_str().unwrap_or("");
                        t.split(" (").next().unwrap_or(t).split(" [").next().unwrap_or(t).to_string()
                    }).collect();
                    let trap = if r["hidden_coupling"] == Json::Bool(true) { "⚠ hidden" } else { "" };
                    vec![format!("{:.2}", r["score"].as_f64().unwrap_or(0.0)), st(&r["file"]), via.join(" + "), trap.into()]
                })
                .collect();
            o += &table(&s, &["score", "file", "why", ""], &rows, &[6, 62, 34, 8]);
            let traps: Vec<&Json> = v["hidden_traps"].as_array().into_iter().flatten().collect();
            if !traps.is_empty() {
                o += &format!("\n  {}\n", s.yellow("⚠ Hidden traps: no IMPORTS or CALLS, but git says they change together"));
                for t in traps.iter().take(6) {
                    o += &format!("    {}  {}\n", st(&t["file"]), s.dim(&st(&t["via"])));
                }
            }
            if let Some(w) = v["warnings"].as_array().filter(|w| !w.is_empty()) {
                o += &format!("\n  {}\n", s.red("🧠 Active agent warnings on impacted files"));
                for x in w.iter().take(6) {
                    o += &format!("    {} {}  {}\n", sev(&s, &x["severity"]), s.magenta(&st(&x["slot"])), s.dim(&st(&x["file"])));
                    o += &wrap(&st(&x["summary"]), 88, "             ");
                }
            }
        }
        "recall" => {
            let scope = match v["as_of"].as_str() {
                Some(at) => format!("as of {at}: lessons recorded by then and not yet closed (time travel over the full index)"),
                None => "native SEARCH … VECTOR INDEX lesson_embedding WHERE l.closedAt IS NULL → superseded beliefs never come back".into(),
            };
            o += &format!("{} “{}”\n  {}\n", s.bold("🔎 Recall"), st(&v["query"]), s.dim(&scope));
            if let Some(m) = v["min_score"].as_f64() {
                o += &s.dim(&format!("  relevance floor: vector score ≥ {m:.3}\n"));
            }
            o.push('\n');
            if v["results"].as_array().is_none_or(|a| a.is_empty()) {
                o += &format!("  {}\n", s.dim("No lesson is relevant enough (nothing scored above the relevance floor)."));
            }
            for (i, r) in v["results"].as_array().into_iter().flatten().enumerate() {
                let hops = match r["graph_hops"].as_i64() { Some(h) => format!(" · {h} hop(s) from target"), None => String::new() };
                o += &format!(
                    "  {} {} {} {}\n    {}\n",
                    s.bold(&format!("{}.", i + 1)),
                    s.cyan(&format!("{:.3}", r["final_score"].as_f64().unwrap_or(0.0))),
                    sev(&s, &r["severity"]),
                    s.magenta(&st(&r["slot"])),
                    s.dim(&format!("{} · by {}{}", st(&r["file"]), st(&r["agent"]), hops))
                );
                o += &wrap(&st(&r["summary"]), 92, "    ");
                if let Some(p) = provenance(r) {
                    o += &format!("    {}\n", s.dim(&p));
                }
                o.push('\n');
            }
        }
        "hotspots" if v["hotspots"].as_array().is_some_and(|a| a.is_empty()) => {
            o += &format!("{}\n  {}\n", s.bold("🔥 Risk hotspots"), s.dim("(no rows)"));
        }
        "hotspots" => {
            o += &format!("{}\n  {}\n\n", s.bold("🔥 Risk hotspots"), s.dim("10·ln(1+churn) + 6·ln(1+fan-in) + 4·ln(1+call-in) + 2·co-change + 8·active lessons"));
            let rows: Vec<Vec<String>> = v["hotspots"].as_array().into_iter().flatten().map(|r| {
                vec![st(&r["risk"]), st(&r["file"]), st(&r["churn"]), st(&r["fan_in"]), st(&r["call_in"]), st(&r["co_changed"]), st(&r["active_lessons"])]
            }).collect();
            o += &table(&s, &["risk", "file", "churn", "fan-in", "call-in", "co-chg", "lessons"], &rows, &[7, 64, 5, 6, 7, 6, 7]);
        }
        "history" => {
            o += &format!("{} {}", s.bold("🕰  Bi-temporal lesson history for"), s.cyan(&st(&v["file"])));
            if let Some(at) = v["as_of"].as_str() {
                o += &format!(" {}", s.yellow(&format!("as of {at}")));
            }
            o += "\n\n";
            if v["slots"].as_array().is_none_or(|a| a.is_empty()) {
                o += &format!("  {}\n", s.dim("No lessons recorded for this file (at that time)."));
            }
            for slot in v["slots"].as_array().into_iter().flatten() {
                o += &format!("  {} {}\n", s.magenta(&st(&slot["slot"])), s.dim(&format!("({} version(s))", st(&slot["versions"]))));
                for (i, x) in slot["chain"].as_array().into_iter().flatten().enumerate() {
                    let active = x["active"] == Json::Bool(true);
                    let mark = if active { s.green("● NOW   ") } else { s.dim("○ WAS   ") };
                    let span = if active {
                        format!("valid from {} · recorded by {}", day(&x["validFrom"]), st(&x["agent"]))
                    } else {
                        format!("valid {} → {} · closed {} · superseded by {}", day(&x["validFrom"]), day(&x["validTo"]), day(&x["closedAt"]), st(&x["superseded_by"]))
                    };
                    o += &format!("  {}{}\n", if i > 0 { "  └ " } else { "  " }, mark);
                    o += &wrap(&st(&x["summary"]), 88, "        ");
                    o += &format!("        {}\n", s.dim(&span));
                    if let Some(p) = provenance(x) {
                        o += &format!("        {}\n", s.dim(&p));
                    }
                }
                o.push('\n');
            }
        }
        "review" => o += &review_view(&s, v),
        "backtest" if v.get("fitted_weights").is_some() => o += &fit_view(&s, v),
        "backtest" => o += &backtest_view(&s, v),
        "why" => {
            o += &format!("{} {} ⇄ {}\n", s.bold("🔗 Why coupled:"), s.cyan(&st(&v["a"])), s.cyan(&st(&v["b"])));
            if v["edge"].is_object() {
                o += &format!("  CO_CHANGED_WITH: {} shared commits, confidence {}\n\n", st(&v["edge"]["count"]), st(&v["edge"]["confidence"]));
            } else {
                o += &format!("  {}\n", s.yellow("No CO_CHANGED_WITH edge between these files"));
                if let Some(n) = v["note"].as_str() {
                    o += &format!("  {}\n", s.dim(n));
                }
                o.push('\n');
            }
            if v["shared_commits"].as_array().is_none_or(|a| a.is_empty()) {
                o += &format!("  {}\n", s.dim("No indexed commit modified both files."));
                o += &footer(&s, v);
                return o;
            }
            let rows: Vec<Vec<String>> = v["shared_commits"].as_array().into_iter().flatten().map(|r| vec![trunc(&st(&r["sha"]), 9), day(&r["timestamp"]), st(&r["author"]), st(&r["message"])]).collect();
            o += &table(&s, &["sha", "date", "author", "message"], &rows, &[9, 10, 18, 70]);
        }
        "timeline" => {
            o += &format!("{} {}\n\n", s.bold("📜 Timeline of"), s.cyan(&st(&v["file"])));
            for e in v["events"].as_array().into_iter().flatten() {
                let k = if e["kind"] == "episode" { s.magenta("agent ") } else { s.dim("commit") };
                o += &format!("  {}  {}  {:<16} {}\n", day(&e["at"]), k, trunc(&st(&e["who"]), 16), trunc(&st(&e["what"]), 80));
            }
        }
        "symbols" => {
            o += &format!("{} “{}”\n\n", s.bold("🧬 Semantic symbol search"), st(&v["query"]));
            let rows: Vec<Vec<String>> = v["results"].as_array().into_iter().flatten().map(|r| {
                vec![format!("{:.3}", r["score"].as_f64().unwrap_or(0.0)), st(&r["kind"]), st(&r["name"]), format!("{}:{}", st(&r["file"]), st(&r["line"]))]
            }).collect();
            o += &table(&s, &["score", "kind", "symbol", "location"], &rows, &[6, 7, 36, 70]);
        }
        "record" => {
            o += &format!("{} {}\n", s.green("✔ recorded"), s.cyan(&st(&v["lesson_id"])));
            if !v["superseded"].is_null() {
                o += &format!("  {} {} (closedAt = validTo = {}) in the same transaction\n", s.yellow("↳ superseded"), st(&v["superseded"]), st(&v["recorded_at"]));
            }
            o += &s.dim(&format!("  conflict retries: {}\n", st(&v["retries"])));
        }
        _ => {
            let rows = v["rows"].as_array().cloned().unwrap_or_default();
            if let Some(first) = rows.first().and_then(Json::as_object) {
                let cols: Vec<&str> = first.keys().map(String::as_str).collect();
                let body: Vec<Vec<String>> = rows.iter().map(|r| cols.iter().map(|c| st(&r[*c])).collect()).collect();
                // long cells wrap at ~100 chars instead of being cut with "…"
                let cap = if cols.len() == 1 { 160 } else { 100 };
                o += &table_wrapped(&s, &cols, &body, cap);
                o += &s.dim(&format!("  {} row(s)\n", rows.len()));
            } else {
                o += "  (no rows)\n";
            }
        }
    }
    o += &footer(&s, v);
    o
}

fn pct(v: &Json) -> String {
    v.as_f64().map_or("–".into(), |p| format!("{p:.1}%"))
}

/// `query review`: hidden partners first, then the ranker's other likely files.
fn review_view(s: &Style, v: &Json) -> String {
    let mut o = String::new();
    let verdict = st(&v["verdict"]);
    let badge = match verdict.as_str() {
        "OK" => s.green(&s.bold(" ✔ OK ")),
        "CHECK" => s.yellow(&s.bold(" ● CHECK ")),
        _ => s.red(&s.bold(" ⚠ REVIEW ")),
    };
    o += &format!("{} {}  {} files changed · {} direct dependents\n", s.bold("🧾 Change review"), badge, v["files"].as_array().map_or(0, |a| a.len()), st(&v["direct_dependents"]));
    for f in v["files"].as_array().into_iter().flatten() {
        o += &format!("    {} {}\n", s.dim("changed"), st(f));
    }
    if let Some(u) = v["unknown_files"].as_array().filter(|a| !a.is_empty()) {
        o += &s.dim(&format!("    ({} file(s) not in the index: {})\n", u.len(), trunc(&st(&Json::Array(u.clone())), 80)));
    }
    let all: Vec<&Json> = v["likely_missing"].as_array().into_iter().flatten().collect();
    let hidden: Vec<&Json> = match v["hidden_partners"].as_array() {
        Some(h) => h.iter().take(8).collect(),
        None => all.iter().copied().filter(|r| r["hidden"] == Json::Bool(true)).take(8).collect(),
    };
    let likely: Vec<&Json> = all.iter().copied().filter(|r| r["hidden"] != Json::Bool(true) && r["score"].as_f64().unwrap_or(0.0) >= 0.02).take(8).collect();
    let rows = |xs: &[&Json]| -> Vec<Vec<String>> {
        xs.iter()
            .map(|r| {
                let chance = r["score"].as_f64().map_or("–".into(), |p| format!("{:.0}%", p * 100.0));
                vec![format!("#{}", st(&r["rank"])), st(&r["file"]), chance, st(&r["why"])]
            })
            .collect()
    };
    if !hidden.is_empty() {
        o += &format!("\n  {}\n", s.red(&s.bold("⚠ Easy to forget: git shows these changing with this code, but NO import or call links them")));
        let hrows: Vec<Vec<String>> = hidden
            .iter()
            .map(|r| vec![st(&r["file"]), format!("{}x", st(&r["commits"])), format!("{:.2}", r["cochange"].as_f64().unwrap_or(0.0)), format!("#{}", st(&r["rank"]))])
            .collect();
        o += &table(s, &["file", "together", "co-change", "ranker"], &hrows, &[72, 8, 9, 6]);
    }
    if !likely.is_empty() {
        o += &format!("\n  {}\n", s.yellow("Most likely to change with it too (learned ranker; linked ones a compiler or test may also catch)"));
        o += &table(s, &["rank", "file", "chance", "why"], &rows(&likely), &[4, 64, 6, 44]);
    }
    if hidden.is_empty() && likely.is_empty() {
        o += &format!("\n  {}\n", s.green("No likely partner is missing."));
    }
    o += &s.dim(&format!("\n  chance = the ranker's share if exactly one file were forgotten · {} candidates scored\n", st(&v["candidates_scored"])));
    if let Some(ws) = v["warnings"].as_array().filter(|a| !a.is_empty()) {
        o += &format!("\n  {}\n", s.bold("🧠 Agent warnings on the change and its partners"));
        for w in ws {
            o += &format!("    {} {}  {}\n", sev(s, &w["severity"]), s.magenta(&st(&w["slot"])), st(&w["file"]));
            o += &wrap(&st(&w["summary"]), 88, "             ");
        }
    }
    o
}

const BACKTEST_METHODS: [(&str, &str); 7] = [
    ("same_directory", "same directory"),
    ("imports_only", "import graph only"),
    ("cochange_only", "git co-change only"),
    ("previous_ranker", "v1: 4·co-change + imports"),
    ("linear_ranker", "v2: linear, 13 features"),
    ("review_rule", "as shipped in review"),
    ("repocortex", "RepoCortex boosted ranker"),
];

fn mrr(v: &Json) -> String {
    v.as_f64().map_or("–".into(), |x| format!("{x:.3}"))
}

/// The "how high can it go?" block of `query backtest`.
fn ceiling_view(s: &Style, c: &Json) -> String {
    let mut o = format!("\n  {}\n", s.bold("How high can it go? Every trial of the first window, by what history could know"));
    let names = [("new", "brand-new file (first commit it appears in)"), ("no_tie", "existed, but no co-change / import / call tie"), ("predictable", "predictable: co-change or import/call tie")];
    let mut rows: Vec<Vec<String>> = c["classes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let key = r["class"].as_str().unwrap_or("");
            let name = names.iter().find(|n| n.0 == key).map_or(key, |n| n.1);
            let m = &r["metrics"];
            vec![name.to_string(), st(&r["trials"]), pct(&r["share"]), pct(&r["coverage"]), pct(&m["top1"]), pct(&m["top5"]), pct(&m["top10"]), mrr(&m["mrr"])]
        })
        .collect();
    let a = &c["all"];
    rows.push(vec!["all trials".into(), st(&c["trials"]), "100.0%".into(), pct(&c["coverage"]), pct(&a["top1"]), pct(&a["top5"]), pct(&a["top10"]), mrr(&a["mrr"])]);
    o += &table(s, &["class", "trials", "share", "in cands", "top-1", "top-5", "top-10", "MRR"], &rows, &[46, 6, 6, 9, 6, 6, 6, 5]);
    o += &format!(
        "  {} of hidden files are in the candidate set at all: the ceiling on recall@any-k. Candidate coverage is not the bottleneck; ordering is.\n",
        s.bold(&pct(&c["coverage"]))
    );
    let (e, p) = (&c["existing"], &c["existing_point_in_time"]);
    o += &s.dim(&format!(
        "  Existing files only (what review can ever suggest): top-5 {}, MRR {}; with only files that existed before the commit as candidates: top-5 {}, MRR {}.\n  Hits on brand-new files lean on today's import graph, which already knows the file.\n",
        pct(&e["top5"]),
        mrr(&e["mrr"]),
        pct(&p["top5"]),
        mrr(&p["mrr"])
    ));
    let rows: Vec<Vec<String>> = c["by_size"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let (m, pm) = (&r["metrics"], &r["predictable"]);
            vec![st(&r["files"]), st(&r["trials"]), pct(&r["share"]), pct(&r["predictable_share"]), pct(&m["top1"]), pct(&m["top5"]), mrr(&m["mrr"]), pct(&pm["top5"]), mrr(&pm["mrr"])]
        })
        .collect();
    o += &format!("\n  {}\n", s.bold("By commit size (hiding 1 of 2 files leaves one clue; 1 of 20 leaves 19)"));
    o += &table(s, &["files in commit", "trials", "share", "predictable", "top-1", "top-5", "MRR", "top-5 pred.", "MRR pred."], &rows, &[15, 6, 6, 11, 6, 6, 5, 11, 9]);
    o
}

/// `query backtest`: top-1/5/10/MRR for every method, then every window.
fn backtest_view(s: &Style, v: &Json) -> String {
    let mut o = String::new();
    let k = v["k"].as_u64().unwrap_or(5);
    let r = &v["recall_at_k"];
    let m = &v["metrics"];
    let role = v["windows"].get(0).and_then(|w| w["role"].as_str()).unwrap_or("");
    o += &format!(
        "{} {} commits · {} leave-one-out trials{}\n",
        s.bold("🎯 Backtest: \"which file did I forget?\""),
        st(&v["test_commits"]),
        st(&v["trials"]),
        if role == "held-out" { s.green(" · held-out window") } else { s.yellow(&format!(" · {role} window (in-sample)")) }
    );
    o.push('\n');
    o += &s.dim(&format!("  {:<27} {:>6} {:>6} {:>6} {:>6}   top-{k}\n", "", "top-1", "top-5", "top-10", "MRR"));
    let bar = |p: f64| "█".repeat((p / 2.5).round() as usize);
    for (key, name) in BACKTEST_METHODS {
        if m[key].is_null() && r[key].is_null() {
            continue;
        }
        let x = &m[key];
        let line = format!(
            "  {:<27} {:>6} {:>6} {:>6} {:>6}   {}",
            name,
            pct(&x["top1"]),
            pct(&x["top5"]),
            pct(&x["top10"]),
            x["mrr"].as_f64().map_or("–".into(), |v| format!("{v:.3}")),
            bar(r[key].as_f64().unwrap_or(0.0))
        );
        o += &(if key == "repocortex" { s.green(&s.bold(&line)) } else { line });
        o.push('\n');
    }
    let (base, v1, ours) = (r["imports_only"].as_f64().unwrap_or(0.0), r["previous_ranker"].as_f64().unwrap_or(0.0), r["repocortex"].as_f64().unwrap_or(0.0));
    if base > 0.0 {
        o += &format!(
            "\n  {} the import graph alone at top-{k}, {} over the v1 ranker",
            s.green(&s.bold(&format!("{:.2}×", ours / base))),
            s.green(&s.bold(&format!("{:+.1} pts", ours - v1)))
        );
        match r["linear_ranker"].as_f64() {
            Some(lin) => o += &format!(", {} over the v2 linear ranker.\n", s.bold(&format!("{:+.1} pts", ours - lin))),
            None => o += ".\n",
        }
    }
    if v["ceiling"].is_object() {
        o += &ceiling_view(s, &v["ceiling"]);
    }
    if let Some(ws) = v["windows"].as_array().filter(|a| a.len() > 1) {
        o += &format!("\n  {}\n", s.bold("Every window (rankers fitted on the fit windows only, then frozen; fit rows are in-sample)"));
        let rows: Vec<Vec<String>> = ws
            .iter()
            .map(|w| {
                let sk = w["skip"].as_u64().unwrap_or(0);
                let n = w["commits"].as_u64().unwrap_or(0);
                let mm = &w["metrics"];
                vec![
                    format!("commits {}–{}", sk + 1, sk + n),
                    st(&w["role"]),
                    st(&w["trials"]),
                    pct(&mm["imports_only"]["top5"]),
                    pct(&mm["previous_ranker"]["top5"]),
                    pct(&mm["linear_ranker"]["top5"]),
                    pct(&mm["repocortex"]["top1"]),
                    pct(&mm["repocortex"]["top5"]),
                    pct(&mm["repocortex"]["top10"]),
                    format!("{:.3}", mm["repocortex"]["mrr"].as_f64().unwrap_or(0.0)),
                ]
            })
            .collect();
        o += &table(s, &["window (newest first)", "role", "trials", "imports@5", "v1@5", "v2@5", "ours@1", "ours@5", "ours@10", "MRR"], &rows, &[22, 8, 6, 9, 6, 6, 6, 6, 7, 5]);
    }
    o += &format!(
        "\n  {} of the forgotten files had {} import link to the rest of the commit; RepoCortex still put {} of them in its top {k}.\n",
        s.bold(&st(&v["invisible_to_imports"])),
        s.bold("no"),
        s.green(&s.bold(&st(&v["caught_although_invisible"])))
    );
    for e in v["examples"].as_array().into_iter().flatten().take(4) {
        o += &s.dim(&format!("    e.g. commit {} forgot {} (ranked #{})\n", st(&e["commit"]), st(&e["forgot"]), st(&e["rank"])));
    }
    o.push('\n');
    o += &wrap(&format!("Method: {}. Details: docs/RANKING.md", st(&v["method"])), 96, "  ").lines().map(|l| s.dim(l)).collect::<Vec<_>>().join("\n");
    o.push('\n');
    o
}

/// `query backtest --fit`: the refitted rankers and how they score per window.
fn fit_view(s: &Style, v: &Json) -> String {
    let mut o = format!("{} linear: conditional logit · L2 {} · {} sampled negatives per trial\n\n", s.bold("🧮 Ranker fit"), st(&v["l2"]), st(&v["negatives_per_trial"]));
    let rows: Vec<Vec<String>> = v["fitted_weights"].as_array().into_iter().flatten().map(|w| vec![st(&w["feature"]), format!("{:+.3}", w["weight"].as_f64().unwrap_or(0.0))]).collect();
    o += &table(s, &["feature", "weight"], &rows, &[20, 8]);
    let b = &v["boosted"];
    let p = &b["params"];
    o += &format!(
        "\n  {} {} LambdaRank trees · {} leaves · learning rate {} · min {} rows per leaf · softmax scale {}\n",
        s.bold("boosted:"),
        st(&b["trees"]),
        st(&p["num_leaves"]),
        st(&p["learning_rate"]),
        st(&p["min_data_in_leaf"]),
        st(&b["scale"])
    );
    o += &if b["matches_shipped"] == Json::Bool(true) { s.green("  identical to the shipped model (src/review/ranker_model.json)\n") } else { s.yellow("  differs from the shipped model (src/review/ranker_model.json)\n") };
    if let Some(path) = b["written_to"].as_str() {
        o += &s.dim(&format!("  written to {path}\n"));
    }
    let m5 = |x: &Json| format!("{} / {}", pct(&x["top5"]), mrr(&x["mrr"]));
    let mut rows: Vec<Vec<String>> = v["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            let sk = w["skip"].as_u64().unwrap_or(0);
            vec![format!("commits {}–{}", sk + 1, sk + w["commits"].as_u64().unwrap_or(0)), st(&w["trials"]), m5(&w["in_sample"]), m5(&w["leave_one_window_out"]), m5(&w["boosted_in_sample"]), m5(&w["boosted_leave_one_window_out"])]
        })
        .collect();
    let pl = &v["pooled_leave_one_window_out"];
    rows.push(vec!["pooled".into(), "".into(), "".into(), m5(&pl["linear"]), "".into(), m5(&pl["boosted"])]);
    o += &format!("\n  {}\n", s.bold("Fit windows, top-5 / MRR (the newest window is never used)"));
    o += &table(s, &["window", "trials", "linear in", "linear LOWO", "boosted in", "boosted LOWO"], &rows, &[20, 6, 14, 14, 14, 14]);
    o += &s.dim("  LOWO = fitted on the other three windows, scored on this one\n");
    o
}

