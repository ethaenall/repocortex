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
                }
                o.push('\n');
            }
        }
        "review" => {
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
            let all: Vec<&Json> = v["likely_missing"].as_array().into_iter().flatten().filter(|r| r["score"].as_f64().unwrap_or(0.0) >= 0.25).collect();
            let hidden: Vec<&Json> = all.iter().copied().filter(|r| r["hidden"] == Json::Bool(true)).take(8).collect();
            let linked: Vec<&Json> = all.iter().copied().filter(|r| r["hidden"] != Json::Bool(true)).take(6).collect();
            let rows = |xs: &[&Json]| -> Vec<Vec<String>> {
                xs.iter().map(|r| vec![st(&r["file"]), st(&r["score"]), format!("{}x", st(&r["commits"]))]).collect()
            };
            if !hidden.is_empty() {
                o += &format!("\n  {}\n", s.red(&s.bold("⚠ Easy to forget: git shows these changing with this code, but NO import or call links them")));
                o += &table(&s, &["file", "score", "together"], &rows(&hidden), &[72, 6, 8]);
            }
            if !linked.is_empty() {
                o += &format!("\n  {}\n", s.yellow("Also usually changes with it (linked in code, so a compiler or test may catch these)"));
                o += &table(&s, &["file", "score", "together"], &rows(&linked), &[72, 6, 8]);
            }
            if all.is_empty() {
                o += &format!("\n  {}\n", s.green("No co-change partner is missing."));
            }
            if let Some(ws) = v["warnings"].as_array().filter(|a| !a.is_empty()) {
                o += &format!("\n  {}\n", s.bold("🧠 Agent warnings on the change and its partners"));
                for w in ws {
                    o += &format!("    {} {}  {}\n", sev(&s, &w["severity"]), s.magenta(&st(&w["slot"])), st(&w["file"]));
                    o += &wrap(&st(&w["summary"]), 88, "             ");
                }
            }
        }
        "backtest" => {
            let r = &v["recall_at_k"];
            o += &format!("{} {} commits · {} leave-one-out trials · top-{}\n", s.bold("🎯 Backtest: \"which file did I forget?\""), st(&v["test_commits"]), st(&v["trials"]), st(&v["k"]));
            o += &s.dim(&format!("  {}\n\n", st(&v["method"])));
            let bar = |p: f64| "█".repeat((p / 2.5).round() as usize);
            for (name, key) in [("same directory", "same_directory"), ("import graph only", "imports_only"), ("git co-change only", "cochange_only"), ("as shipped in review", "review_rule"), ("RepoCortex (both)", "repocortex")] {
                let p = r[key].as_f64().unwrap_or(0.0);
                let line = format!("  {:<20} {:>5.1}%  {}", name, p, bar(p));
                o += &(if key == "repocortex" { s.green(&s.bold(&line)) } else { line });
                o.push('\n');
            }
            let (base, ours) = (r["imports_only"].as_f64().unwrap_or(0.0), r["repocortex"].as_f64().unwrap_or(0.0));
            if base > 0.0 {
                o += &format!("\n  {} the import graph alone at finding the forgotten file.\n", s.green(&s.bold(&format!("{:.2}×", ours / base))));
            }
            o += &format!(
                "\n  {} of the forgotten files had {} import link to the rest of the commit; RepoCortex still recovered {} of them.\n",
                s.bold(&st(&v["invisible_to_imports"])), s.bold("no"), s.green(&s.bold(&st(&v["caught_although_invisible"])))
            );
            for e in v["examples"].as_array().into_iter().flatten().take(4) {
                o += &s.dim(&format!("    e.g. commit {} forgot {}\n", st(&e["commit"]), st(&e["forgot"])));
            }
        }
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
