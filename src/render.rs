//! Human-readable terminal rendering for CLI results (`--json` prints raw).
//!
//! One small visual language for every view:
//!
//! * a title line `◆ Name  subject`, then a strip of key numbers;
//! * sections introduced by a dim rule `── Title ── note ────`;
//! * tables with aligned columns that fit the terminal width (paths keep
//!   their file name: `relate/…/exec/profile_chain.rs`);
//! * a restrained palette with fixed meanings: cyan = the subject, magenta
//!   `▲` = a hidden trap (git couples it, no import or call does), red/yellow
//!   = warning severity, blue = mined from git history, dim = superseded or
//!   secondary, green = good / current.
//!
//! Colour is used only on a terminal and never when `NO_COLOR` is set, so
//! piped output carries no escape codes. Width comes from `COLUMNS`, else the
//! terminal, else 100.

use std::io::IsTerminal;

use serde_json::Value as Json;

pub struct Style {
    color: bool,
    width: usize,
}

impl Style {
    /// Style for stdout: colour only on a terminal without `NO_COLOR`.
    pub fn detect() -> Self {
        let tty = std::io::stdout().is_terminal();
        Self { color: tty && color_allowed(), width: term_width(tty, 1) }
    }
    /// Style for stderr (progress and summaries printed beside JSON on stdout).
    pub fn detect_stderr() -> Self {
        let tty = std::io::stderr().is_terminal();
        Self { color: tty && color_allowed(), width: term_width(tty, 2) }
    }
    /// Layout width: the terminal width, kept between 60 and 110 columns.
    pub fn width(&self) -> usize {
        self.width.clamp(60, 110)
    }
    pub fn color(&self) -> bool {
        self.color
    }
    fn paint(&self, code: &str, s: &str) -> String {
        if self.color && !s.is_empty() { format!("\x1b[{code}m{s}\x1b[0m") } else { s.to_string() }
    }
    pub fn bold(&self, s: &str) -> String { self.paint("1", s) }
    pub fn dim(&self, s: &str) -> String { self.paint("2", s) }
    pub fn cyan(&self, s: &str) -> String { self.paint("36", s) }
    pub fn green(&self, s: &str) -> String { self.paint("32", s) }
    pub fn yellow(&self, s: &str) -> String { self.paint("33", s) }
    pub fn red(&self, s: &str) -> String { self.paint("31", s) }
    pub fn magenta(&self, s: &str) -> String { self.paint("35", s) }
    pub fn blue(&self, s: &str) -> String { self.paint("34", s) }
    /// The thing a view is about (a file, a query).
    pub fn accent(&self, s: &str) -> String { self.paint("1;36", s) }
    /// A hidden trap: coupled by git history, invisible to imports and calls.
    pub fn trap(&self, s: &str) -> String { self.paint("1;35", s) }
    /// Provenance mined from git history.
    pub fn mined(&self, s: &str) -> String { self.paint("34", s) }
    fn tone(&self, t: Tone, s: &str) -> String {
        match t {
            Tone::Plain => s.to_string(),
            Tone::Dim => self.dim(s),
            Tone::Bold => self.bold(s),
            Tone::Accent => self.cyan(s),
            Tone::Trap => self.trap(s),
            Tone::Good => self.green(s),
            Tone::Best => self.paint("1;32", s),
            Tone::Warn => self.yellow(s),
            Tone::Bad => self.red(s),
            Tone::Mined => self.mined(s),
        }
    }
}

fn color_allowed() -> bool {
    std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty()) && std::env::var("TERM").map_or(true, |t| t != "dumb")
}

fn term_width(tty: bool, fd: i32) -> usize {
    if let Some(n) = std::env::var("COLUMNS").ok().and_then(|c| c.trim().parse::<usize>().ok()).filter(|n| *n > 0) {
        return n;
    }
    if tty {
        if let Some(n) = ioctl_width(fd) {
            return n;
        }
    }
    100
}

#[cfg(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "netbsd", target_os = "openbsd", target_os = "dragonfly"))]
fn ioctl_width(fd: i32) -> Option<usize> {
    #[repr(C)]
    struct WinSize {
        row: u16,
        col: u16,
        xpixel: u16,
        ypixel: u16,
    }
    extern "C" {
        fn ioctl(fd: i32, request: std::ffi::c_ulong, ...) -> i32;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x5413;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    const TIOCGWINSZ: std::ffi::c_ulong = 0x4008_7468;
    let mut ws = WinSize { row: 0, col: 0, xpixel: 0, ypixel: 0 };
    // SAFETY: TIOCGWINSZ writes one `struct winsize` (four u16) through the pointer.
    let rc = unsafe { ioctl(fd, TIOCGWINSZ, &mut ws as *mut WinSize) };
    let _ = (ws.row, ws.xpixel, ws.ypixel);
    (rc == 0 && ws.col > 0).then_some(ws.col as usize)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_os = "macos", target_os = "ios", target_os = "freebsd", target_os = "netbsd", target_os = "openbsd", target_os = "dragonfly")))]
fn ioctl_width(_fd: i32) -> Option<usize> {
    None
}

// ------------------------------------------------------------------ text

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

/// A number with thousands separators (46589 → 46,589); other values as-is.
fn grouped(v: &Json) -> String {
    let Some(n) = v.as_i64() else { return st(v) };
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if n < 0 { format!("-{out}") } else { out }
}

/// Display width of one char: 0 for combining marks and joiners, 2 for wide
/// East Asian and emoji pictographs, else 1.
fn cw(c: char) -> usize {
    let u = c as u32;
    if matches!(u, 0x0300..=0x036F | 0x200B..=0x200F | 0xFE00..=0xFE0F) {
        0
    } else if matches!(u, 0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F680..=0x1F6FF | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD)
    {
        2
    } else {
        1
    }
}

/// Visible width of `s`: ANSI escape sequences count 0.
pub fn vw(s: &str) -> usize {
    let mut w = 0;
    let mut esc = false;
    for c in s.chars() {
        if esc {
            if c.is_ascii_alphabetic() {
                esc = false;
            }
        } else if c == '\x1b' {
            esc = true;
        } else {
            w += cw(c);
        }
    }
    w
}

/// Cut `s` to at most `n` columns, ending in "…" when cut.
pub fn trunc(s: &str, n: usize) -> String {
    if vw(s) <= n {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for c in s.chars() {
        if w + cw(c) + 1 > n {
            break;
        }
        w += cw(c);
        out.push(c);
    }
    format!("{}…", out.trim_end())
}

/// Keep the last `n` columns of `s`, starting with "…" when cut.
fn trunc_left(s: &str, n: usize) -> String {
    if vw(s) <= n {
        return s.to_string();
    }
    let mut kept: Vec<char> = Vec::new();
    let mut w = 0;
    for c in s.chars().rev() {
        if w + cw(c) + 1 > n {
            break;
        }
        w += cw(c);
        kept.push(c);
    }
    format!("…{}", kept.into_iter().rev().collect::<String>())
}

/// Shorten a path to `n` columns by eliding whole middle directories, so the
/// file name survives: `relate/relate-executor/src/exec/profile_chain.rs` →
/// `relate/…/exec/profile_chain.rs`.
pub fn mid(path: &str, n: usize) -> String {
    if vw(path) <= n {
        return path.to_string();
    }
    let segs: Vec<&str> = path.split('/').collect();
    let last = segs.len() - 1;
    if segs.len() < 3 || vw(segs[last]) + 2 > n {
        return trunc_left(path, n);
    }
    let (mut head, mut tail) = (0usize, 1usize); // segments kept at each end
    let fits = |h: usize, t: usize| {
        let mut parts: Vec<&str> = segs[..h].to_vec();
        parts.push("…");
        parts.extend_from_slice(&segs[segs.len() - t..]);
        vw(&parts.join("/")) <= n
    };
    // the nearest directories say most about a file; the root gives context
    loop {
        let mut grew = false;
        if head + tail < last && fits(head, tail + 1) {
            tail += 1;
            grew = true;
        }
        if head == 0 && head + tail < last && fits(head + 1, tail) {
            head += 1;
            grew = true;
        }
        if !grew {
            break;
        }
    }
    let mut parts: Vec<&str> = segs[..head].to_vec();
    parts.push("…");
    parts.extend_from_slice(&segs[segs.len() - tail..]);
    parts.join("/")
}

/// Wrap `s` to the layout width under `indent`, painting each line.
fn para(s: &Style, text: &str, indent: usize, paint: impl Fn(&str) -> String) -> String {
    let pad = " ".repeat(indent);
    wrap_cell(text, s.width().saturating_sub(indent).max(20)).iter().filter(|l| !l.is_empty()).map(|l| format!("{pad}{}\n", paint(l))).collect()
}

/// Like `para`, for text that already carries colour: words are measured
/// without their escapes, so colour and NO_COLOR wrap the same way.
fn para_rich(s: &Style, text: &str, indent: usize) -> String {
    let (pad, width) = (" ".repeat(indent), s.width().saturating_sub(indent).max(20));
    let (mut out, mut line, mut used) = (String::new(), String::new(), 0usize);
    for word in text.split(' ').filter(|w| !w.is_empty()) {
        let ww = vw(word);
        if used > 0 && used + 1 + ww > width {
            out += &format!("{pad}{line}\n");
            line.clear();
            used = 0;
        }
        if used > 0 {
            line.push(' ');
            used += 1;
        }
        line += word;
        used += ww;
    }
    if used > 0 {
        out += &format!("{pad}{line}\n");
    }
    out
}

pub fn day(v: &Json) -> String {
    st(v).chars().take(10).collect()
}

/// Split `s` into lines of at most `width` columns, breaking at whitespace
/// where possible (hard-splitting words longer than the width).
fn wrap_cell(s: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in s.split_whitespace() {
        let mut word: Vec<char> = word.chars().collect();
        loop {
            let used = vw(&line);
            let sep = usize::from(used > 0);
            let ww: usize = word.iter().map(|c| cw(*c)).sum();
            if used + sep + ww <= width {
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
            let mut cut = 0;
            let mut w = 0;
            while cut < word.len() && w + cw(word[cut]) <= width {
                w += cw(word[cut]);
                cut += 1;
            }
            let rest = word.split_off(cut.max(1));
            lines.push(word.iter().collect());
            word = rest;
            if word.is_empty() {
                break;
            }
        }
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

// ------------------------------------------------------------------ marks

/// A horizontal bar for `frac` ∈ [0, 1] over `cells` columns, in eighths.
pub fn bar(frac: f64, cells: usize) -> String {
    const EIGHTHS: [&str; 8] = ["", "▏", "▎", "▍", "▌", "▋", "▊", "▉"];
    let units = (frac.clamp(0.0, 1.0) * (cells * 8) as f64).round() as usize;
    let units = if frac > 0.0 { units.max(1) } else { 0 };
    format!("{}{}", "█".repeat(units / 8), EIGHTHS[units % 8])
}

/// A sparkline over `vals`, scaled between their min and max.
pub fn spark(vals: &[f64]) -> String {
    const TICKS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
    let (lo, hi) = vals.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    vals.iter()
        .map(|v| if hi > lo { TICKS[(((v - lo) / (hi - lo)) * 7.0).round() as usize] } else { TICKS[3] })
        .collect()
}

/// `◆ Title  subject` — the first line of every view.
pub fn title(s: &Style, name: &str, subject: &str) -> String {
    let room = s.width().saturating_sub(vw(name) + 5);
    let subj = if subject.is_empty() { String::new() } else { format!("  {}", s.accent(&mid(subject, room))) };
    format!("{} {}{}\n", s.cyan("◆"), s.bold(name), subj)
}

/// `  ── Title · note ─────` — a section rule across the layout width.
pub fn rule(s: &Style, name: &str, note: &str) -> String {
    rule_with(s, &s.bold(name), note)
}

fn rule_with(s: &Style, painted: &str, note: &str) -> String {
    let w = s.width();
    let used = 2 + 3 + vw(painted) + 1;
    // a note that fits rides on the rule; a long one becomes a caption below it
    let inline = !note.is_empty() && used + vw(note) + 3 + 4 <= w;
    let fill = |used: usize| s.dim(&"─".repeat(w.saturating_sub(used + 1).max(3)));
    if inline {
        let n = format!(" {} ", s.dim(&format!("· {note}")));
        return format!("\n  {} {}{}{}\n", s.dim("──"), painted, n, fill(used + vw(note) + 3));
    }
    let mut o = format!("\n  {} {} {}\n", s.dim("──"), painted, fill(used));
    if !note.is_empty() {
        o += &para(s, note, 5, |l| s.dim(l));
    }
    o
}

/// A strip of key numbers: `221 impacted files · 5 hidden traps`.
fn strip(s: &Style, parts: &[String]) -> String {
    let (sep, room) = (s.dim("  ·  "), s.width().saturating_sub(2));
    let mut lines: Vec<String> = vec![String::new()];
    for p in parts {
        let cur = lines.last_mut().expect("non-empty");
        if cur.is_empty() {
            *cur = p.clone();
        } else if vw(cur) + 5 + vw(p) <= room {
            *cur += &sep;
            *cur += p;
        } else {
            lines.push(p.clone());
        }
    }
    lines.iter().map(|l| format!("  {l}\n")).collect()
}

fn fmt_ms(ms: f64) -> String {
    if ms >= 100.0 {
        format!("{ms:.0} ms")
    } else if ms >= 10.0 {
        format!("{ms:.1} ms")
    } else {
        format!("{ms:.2} ms")
    }
}

fn footer(s: &Style, v: &Json) -> String {
    match v.get("elapsed_ms").or_else(|| v.get("compute_ms")).and_then(Json::as_f64) {
        Some(ms) => format!("\n  {}\n", s.dim(&format!("⏱ {} on Relate", fmt_ms(ms)))),
        None => String::new(),
    }
}

fn severity_tone(t: &str) -> Tone {
    match t {
        "critical" | "high" => Tone::Bad,
        "medium" => Tone::Warn,
        _ => Tone::Dim,
    }
}

/// `● HIGH    ` — a fixed-width severity badge.
fn sev(s: &Style, v: &Json) -> String {
    let t = v.as_str().unwrap_or("");
    let tag = format!("● {:<8}", t.to_uppercase());
    match t {
        "critical" => s.paint("1;31", &tag),
        _ => s.tone(severity_tone(t), &tag),
    }
}

// ------------------------------------------------------------------ tables

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Plain,
    Dim,
    Bold,
    Accent,
    Trap,
    Good,
    Best,
    Warn,
    Bad,
    Mined,
}

#[derive(Clone, Copy, PartialEq)]
enum Fit {
    /// never cut
    Keep,
    /// cut in the middle, keeping the file name
    Path,
    /// cut at the end with "…"
    Text,
}

#[derive(Clone, Copy, PartialEq)]
enum Al {
    L,
    R,
}

struct Col {
    head: String,
    al: Al,
    fit: Fit,
    max: usize,
    min: usize,
    /// 0 = always shown; otherwise dropped on narrow terminals, highest first
    drop: u8,
}

fn col(head: &str, al: Al, fit: Fit, min: usize, max: usize) -> Col {
    Col { head: head.to_string(), al, fit, max, min, drop: 0 }
}
fn num(head: &str) -> Col {
    col(head, Al::R, Fit::Keep, 0, 40)
}
fn txt(head: &str) -> Col {
    col(head, Al::L, Fit::Keep, 0, 40)
}
fn path(head: &str, max: usize) -> Col {
    col(head, Al::L, Fit::Path, 22, max)
}
fn text(head: &str, min: usize, max: usize) -> Col {
    col(head, Al::L, Fit::Text, min, max)
}
impl Col {
    fn optional(mut self, rank: u8) -> Self {
        self.drop = rank;
        self
    }
}

struct Cell {
    t: String,
    tone: Tone,
}

fn c(t: impl Into<String>) -> Cell {
    Cell { t: t.into(), tone: Tone::Plain }
}
fn ct(t: impl Into<String>, tone: Tone) -> Cell {
    Cell { t: t.into(), tone }
}

/// Column widths for `rows` within `avail` columns: shrink cuttable columns
/// toward their minimum, then drop optional ones. Returns (shown, widths).
fn fit_widths(cols: &[Col], rows: &[Vec<Cell>], avail: usize) -> (Vec<bool>, Vec<usize>) {
    let n = cols.len();
    let mut w: Vec<usize> = (0..n)
        .map(|i| {
            let cell = rows.iter().filter_map(|r| r.get(i)).map(|x| vw(&x.t)).max().unwrap_or(0);
            vw(&cols[i].head).max(cell).min(cols[i].max.max(vw(&cols[i].head)))
        })
        .collect();
    let mut shown = vec![true; n];
    // a column with no content at all (e.g. an empty flag column) takes no room
    for i in 0..n {
        if w[i] == 0 {
            shown[i] = false;
        }
    }
    loop {
        let k = shown.iter().filter(|x| **x).count();
        let total: usize = (0..n).filter(|i| shown[*i]).map(|i| w[i]).sum::<usize>() + 2 * k.saturating_sub(1);
        if total <= avail {
            break;
        }
        let mut excess = total - avail;
        let mut order: Vec<usize> = (0..n).filter(|i| shown[*i] && cols[*i].fit != Fit::Keep).collect();
        order.sort_by_key(|i| std::cmp::Reverse(w[*i].saturating_sub(cols[*i].min.max(vw(&cols[*i].head)))));
        for i in order {
            let floor = cols[i].min.max(vw(&cols[i].head));
            let take = excess.min(w[i].saturating_sub(floor));
            w[i] -= take;
            excess -= take;
        }
        if excess == 0 {
            break;
        }
        match (0..n).filter(|i| shown[*i] && cols[*i].drop > 0).max_by_key(|i| (cols[*i].drop, *i)) {
            Some(i) => shown[i] = false,
            None => break,
        }
    }
    (shown, w)
}

fn fit_cell(t: &str, fit: Fit, w: usize) -> String {
    match fit {
        Fit::Keep => t.to_string(),
        Fit::Path => mid(t, w),
        Fit::Text => trunc(t, w),
    }
}

/// An aligned table indented by 2, fitted to the layout width.
fn grid(s: &Style, cols: &[Col], rows: &[Vec<Cell>]) -> String {
    let indent = 2;
    let (shown, w) = fit_widths(cols, rows, s.width().saturating_sub(indent));
    let vis: Vec<usize> = (0..cols.len()).filter(|i| shown[*i]).collect();
    let line = |cells: Vec<(String, Tone, Al, usize)>| -> String {
        let last = cells.len().saturating_sub(1);
        let mut out = " ".repeat(indent);
        for (k, (t, tone, al, width)) in cells.into_iter().enumerate() {
            let pad = width.saturating_sub(vw(&t));
            let painted = s.tone(tone, &t);
            match al {
                Al::R => out += &format!("{}{}", " ".repeat(pad), painted),
                Al::L if k == last => out += &painted,
                Al::L => out += &format!("{}{}", painted, " ".repeat(pad)),
            }
            if k != last {
                out += "  ";
            }
        }
        format!("{}\n", out.trim_end())
    };
    let mut o = line(vis.iter().map(|i| (cols[*i].head.clone(), Tone::Dim, cols[*i].al, w[*i])).collect());
    for r in rows {
        o += &line(
            vis.iter()
                .map(|i| {
                    let cell = r.get(*i);
                    let t = cell.map_or(String::new(), |x| fit_cell(&x.t, cols[*i].fit, w[*i]));
                    (t, cell.map_or(Tone::Plain, |x| x.tone), cols[*i].al, w[*i])
                })
                .collect(),
        );
    }
    o
}

/// Plain table: header + rows, column widths from content (capped), fitted
/// to the terminal; long cells are cut ("…", paths in the middle).
pub fn table(s: &Style, cols: &[&str], rows: &[Vec<String>], caps: &[usize]) -> String {
    let spec: Vec<Col> = cols
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let numeric = !rows.is_empty() && rows.iter().all(|r| r.get(i).is_some_and(|x| x.parse::<f64>().is_ok() || x == "–"));
            let looks_path = rows.iter().any(|r| r.get(i).is_some_and(|x| x.contains('/') && !x.contains(' ')));
            let fit = if numeric { Fit::Keep } else if looks_path { Fit::Path } else { Fit::Text };
            col(h, if numeric { Al::R } else { Al::L }, fit, 8, caps.get(i).copied().unwrap_or(60))
        })
        .collect();
    let body: Vec<Vec<Cell>> = rows.iter().map(|r| r.iter().map(|x| c(x.clone())).collect()).collect();
    grid(s, &spec, &body)
}

/// Like [`table`], but long cells wrap onto continuation lines instead of
/// being cut with "…" (the generic Cypher view).
pub fn table_wrapped(s: &Style, cols: &[&str], rows: &[Vec<String>], cap: usize) -> String {
    let n = cols.len();
    let mut w: Vec<usize> = cols.iter().map(|c| vw(c)).collect();
    for r in rows {
        for (i, c) in r.iter().enumerate() {
            w[i] = w[i].max(vw(c).min(cap));
        }
    }
    // fit the terminal: narrow the widest columns first (never below 12)
    let avail = s.width().saturating_sub(2);
    loop {
        let total: usize = w.iter().sum::<usize>() + 2 * n.saturating_sub(1);
        if total <= avail {
            break;
        }
        let Some(i) = (0..n).filter(|i| w[*i] > 12.max(vw(cols[*i]))).max_by_key(|i| w[*i]) else { break };
        w[i] -= (total - avail).min(w[i] - 12.max(vw(cols[i])));
    }
    let mut out = String::new();
    let head: Vec<String> = cols.iter().enumerate().map(|(i, c)| format!("{}{}", c, " ".repeat(w[i].saturating_sub(vw(c))))).collect();
    out.push_str(&format!("  {}\n", s.dim(head.join("  ").trim_end())));
    for r in rows {
        let cells: Vec<Vec<String>> = r.iter().enumerate().map(|(i, c)| wrap_cell(c, w[i])).collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
        for k in 0..height {
            let line: Vec<String> = cells
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let t = c.get(k).map(String::as_str).unwrap_or("");
                    let pad = " ".repeat(w[i].saturating_sub(vw(t)));
                    if r[i].parse::<f64>().is_ok() { format!("{pad}{t}") } else { format!("{t}{pad}") }
                })
                .collect();
            out.push_str(&format!("  {}\n", line.join("  ").trim_end()));
        }
    }
    out
}

// ------------------------------------------------------------------ provenance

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
    // first and last commit carry the story; the middle is a count
    let chain = match shas.len() {
        0..=3 => shas.join(" → "),
        n => format!("{} → … {} more … → {}", shas[0], n - 2, shas[n - 1]),
    };
    let mut authors: Vec<&str> = r["authors"].as_array().into_iter().flatten().filter_map(Json::as_str).collect();
    authors.sort();
    authors.dedup();
    let kind = r["kind"].as_str().map(|k| format!(" · {k}")).unwrap_or_default();
    let what = if source == "git-mined" { "mined from git".to_string() } else { source.to_string() };
    Some(format!(
        "↳ {what}{kind} · {} commit{}: {chain}{}",
        shas.len(),
        if shas.len() == 1 { "" } else { "s" },
        if authors.is_empty() { String::new() } else { format!(" · {}", authors.join(", ")) }
    ))
}

fn prov_line(s: &Style, r: &Json, indent: usize) -> String {
    match provenance(r) {
        Some(p) if r["source"] == "git-mined" => para(s, &p, indent, |l| s.mined(l)),
        Some(p) => para(s, &p, indent, |l| s.dim(l)),
        None => String::new(),
    }
}

fn is_mined(w: &Json) -> bool {
    w["source"] == "git-mined" || w["id"].as_str().is_some_and(|i| i.starts_with("mined-")) || w["slot"].as_str().is_some_and(|x| x.starts_with("git."))
}

/// The agent-warning list shared by blast-radius and review.
fn warnings_list(s: &Style, ws: &[&Json], traps: &[String], in_change_tag: bool) -> String {
    let mut o = String::new();
    let indent = 15;
    for (k, w) in ws.iter().enumerate() {
        if k > 0 {
            o.push('\n');
        }
        let file = st(&w["file"]);
        let slot = st(&w["slot"]);
        let room = s.width().saturating_sub(indent);
        o += &format!("    {} {}\n", sev(s, &w["severity"]), s.bold(&trunc(&slot, room)));
        let mut tags: Vec<String> = Vec::new();
        if traps.contains(&file) {
            tags.push(s.trap("▲ hidden trap"));
        }
        if in_change_tag && w["in_change"] == Json::Bool(true) {
            tags.push(s.cyan("in this change"));
        }
        if is_mined(w) {
            tags.push(s.mined("mined from git"));
        }
        let tag_w: usize = tags.iter().map(|t| vw(t) + 2).sum();
        let pad = " ".repeat(indent);
        let tag_s: String = tags.iter().map(|t| format!("  {t}")).collect();
        if room >= tag_w + 24 || tags.is_empty() {
            o += &format!("{pad}{}{tag_s}\n", s.dim(&mid(&file, room.saturating_sub(tag_w))));
        } else {
            // narrow terminal: the tags get their own line
            o += &format!("{pad}{}\n{pad}{}\n", s.dim(&mid(&file, room)), tag_s.trim_start());
        }
        o += &para(s, &st(&w["summary"]), indent, |l| l.to_string());
    }
    o
}

/// "13" and "0.619" from a `via` like "co-changed 13x (confidence 0.619)".
fn parse_cochange(via: &str) -> Option<(String, String)> {
    let n = via.split("co-changed ").nth(1)?.split('x').next()?.trim().to_string();
    let conf = via.split("confidence ").nth(1)?.trim_end_matches(')').trim().to_string();
    (!n.is_empty() && !conf.is_empty()).then_some((n, conf))
}

// ------------------------------------------------------------------ views

pub fn render(kind: &str, v: &Json) -> String {
    let s = Style::detect();
    let mut o = String::new();
    match kind {
        "stats" => {
            o += &title(&s, "Relate store", "");
            o += &strip(&s, &[format!("{} nodes", s.bold(&grouped(&v["nodes"]))), format!("{} relationships", s.bold(&grouped(&v["edges"])))]);
            let section = |o: &mut String, name: &str, key: &str, field: &str| {
                let xs: Vec<&Json> = v[key].as_array().into_iter().flatten().collect();
                let max = xs.iter().filter_map(|r| r["count"].as_f64()).fold(0.0, f64::max).max(1.0);
                *o += &rule(&s, name, "");
                let rows: Vec<Vec<Cell>> = xs
                    .iter()
                    .map(|r| vec![c(st(&r[field])), c(grouped(&r["count"])), ct(bar(r["count"].as_f64().unwrap_or(0.0) / max, 24), Tone::Accent)])
                    .collect();
                *o += &grid(&s, &[txt(field), num("count"), txt("").optional(1)], &rows);
            };
            section(&mut o, "Nodes", "labels", "label");
            section(&mut o, "Relationships", "relationships", "type");
        }
        "blast" => o += &blast_view(&s, v),
        "recall" => {
            o += &title(&s, "Recall", &format!("“{}”", st(&v["query"])));
            let scope = match v["as_of"].as_str() {
                Some(at) => format!("as of {at}: lessons recorded by then and not yet closed (time travel over the full index)"),
                None => "native SEARCH … VECTOR INDEX lesson_embedding WHERE l.closedAt IS NULL → superseded beliefs never come back".into(),
            };
            o += &para(&s, &scope, 2, |l| s.dim(l));
            if let Some(m) = v["min_score"].as_f64() {
                o += &s.dim(&format!("  relevance floor: vector score ≥ {m:.3}\n"));
            }
            let results: Vec<&Json> = v["results"].as_array().into_iter().flatten().collect();
            o += &rule(&s, "Lessons", &format!("{} match{}", results.len(), if results.len() == 1 { "" } else { "es" }));
            if results.is_empty() {
                o += &format!("    {}\n", s.dim("No lesson is relevant enough (nothing scored above the relevance floor)."));
            }
            for (i, r) in results.iter().enumerate() {
                if i > 0 {
                    o.push('\n');
                }
                let score = r["final_score"].as_f64().unwrap_or(0.0);
                o += &format!(
                    "  {} {} {}  {}  {}\n",
                    s.bold(&format!("{:>2}", i + 1)),
                    s.cyan(&format!("{score:.3}")),
                    s.cyan(&format!("{:<6}", bar(score, 6))),
                    sev(&s, &r["severity"]),
                    s.bold(&st(&r["slot"]))
                );
                let hops = match r["graph_hops"].as_i64() { Some(h) => format!(" · {h} hop(s) from target"), None => String::new() };
                let meta = format!(" · by {}{}", st(&r["agent"]), hops);
                let f = mid(&st(&r["file"]), s.width().saturating_sub(7 + vw(&meta)).max(24));
                o += &format!("       {}{}\n", s.dim(&f), s.dim(&meta));
                o += &para(&s, &st(&r["summary"]), 7, |l| l.to_string());
                o += &prov_line(&s, r, 7);
            }
        }
        "hotspots" if v["hotspots"].as_array().is_some_and(|a| a.is_empty()) => {
            o += &title(&s, "Risk hotspots", "");
            o += &format!("  {}\n", s.dim("(no rows)"));
        }
        "hotspots" => {
            o += &title(&s, "Risk hotspots", "");
            o += &para(&s, "risk = 10·ln(1+churn) + 6·ln(1+fan-in) + 4·ln(1+call-in) + 2·co-change + 8·active lessons", 2, |l| s.dim(l));
            o.push('\n');
            let xs: Vec<&Json> = v["hotspots"].as_array().into_iter().flatten().collect();
            let max = xs.iter().filter_map(|r| r["risk"].as_f64()).fold(0.0, f64::max).max(1e-9);
            let rows: Vec<Vec<Cell>> = xs
                .iter()
                .map(|r| {
                    let risk = r["risk"].as_f64().unwrap_or(0.0);
                    let lessons = r["active_lessons"].as_i64().unwrap_or(0);
                    vec![
                        ct(format!("{risk:.2}"), Tone::Bold),
                        ct(bar(risk / max, 8), Tone::Accent),
                        c(st(&r["file"])),
                        c(st(&r["churn"])),
                        c(st(&r["fan_in"])),
                        c(st(&r["call_in"])),
                        c(st(&r["co_changed"])),
                        ct(st(&r["active_lessons"]), if lessons > 0 { Tone::Warn } else { Tone::Dim }),
                    ]
                })
                .collect();
            o += &grid(&s, &[num("risk"), txt("").optional(1), path("file", 64), num("churn"), num("fan-in"), num("call-in").optional(2), num("co-chg").optional(3), num("lessons")], &rows);
        }
        "history" => {
            o += &title(&s, "Lesson history", &st(&v["file"]));
            let mut sub = "bi-temporal: every belief, when it held, and what replaced it".to_string();
            if let Some(at) = v["as_of"].as_str() {
                sub = format!("as of {at} · {sub}");
            }
            let as_of = v["as_of"].is_string();
            o += &para(&s, &sub, 2, |l| if as_of { s.yellow(l) } else { s.dim(l) });
            if v["slots"].as_array().is_none_or(|a| a.is_empty()) {
                o += &format!("\n  {}\n", s.dim("No lessons recorded for this file (at that time)."));
            }
            for slot in v["slots"].as_array().into_iter().flatten() {
                let n = slot["versions"].as_i64().unwrap_or(0);
                o += &rule(&s, &st(&slot["slot"]), &format!("{n} version{}", if n == 1 { "" } else { "s" }));
                let chain: Vec<&Json> = slot["chain"].as_array().into_iter().flatten().collect();
                for (i, x) in chain.iter().enumerate() {
                    let active = x["active"] == Json::Bool(true);
                    let more = i + 1 < chain.len();
                    let (span, by) = if active {
                        (format!("valid from {} · recorded by {}", day(&x["validFrom"]), st(&x["agent"])), String::new())
                    } else {
                        (format!("valid {} → {} · closed {}", day(&x["validFrom"]), day(&x["validTo"]), day(&x["closedAt"])), format!("superseded by {}", st(&x["superseded_by"])))
                    };
                    let mark = if active { s.green("● NOW") } else { s.dim("○ WAS") };
                    let gutter = if more { s.dim("│") } else { " ".into() };
                    if by.is_empty() {
                        o += &format!("    {}  {}\n", mark, s.dim(&span));
                    } else if 11 + vw(&span) + 3 + vw(&by) <= s.width() {
                        o += &format!("    {}  {}\n", mark, s.dim(&format!("{span} · {by}")));
                    } else {
                        o += &format!("    {}  {}\n    {gutter}      {}\n", mark, s.dim(&span), s.dim(&by));
                    }
                    let body = para(&s, &st(&x["summary"]), 11, |l| if active { l.to_string() } else { s.dim(l) });
                    let prov = prov_line(&s, x, 11);
                    for l in body.lines().chain(prov.lines()) {
                        o += &format!("    {gutter}{}\n", l.get(5..).unwrap_or(""));
                    }
                    if more {
                        o += &format!("    {gutter}\n");
                    }
                }
            }
        }
        "review" => o += &review_view(&s, v),
        "backtest" if v.get("fitted_weights").is_some() => o += &fit_view(&s, v),
        "backtest" => o += &backtest_view(&s, v),
        "why" => {
            o += &title(&s, "Why coupled", "");
            let room = s.width().saturating_sub(6);
            o += &format!("    {}\n  {} {}\n", s.accent(&mid(&st(&v["a"]), room)), s.dim("⇄"), s.accent(&mid(&st(&v["b"]), room)));
            if v["edge"].is_object() {
                o += &strip(&s, &[format!("CO_CHANGED_WITH: {} shared commits", s.bold(&st(&v["edge"]["count"]))), format!("confidence {}", s.bold(&st(&v["edge"]["confidence"])))]);
            } else {
                o += &format!("  {}\n", s.yellow("No CO_CHANGED_WITH edge between these files"));
                if let Some(n) = v["note"].as_str() {
                    o += &para(&s, n, 2, |l| s.dim(l));
                }
            }
            if v["shared_commits"].as_array().is_none_or(|a| a.is_empty()) {
                o += &format!("\n  {}\n", s.dim("No indexed commit modified both files."));
                o += &footer(&s, v);
                return o;
            }
            o += &rule(&s, "Shared commits", "newest first");
            let rows: Vec<Vec<Cell>> = v["shared_commits"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| vec![ct(st(&r["sha"]).chars().take(8).collect::<String>(), Tone::Mined), ct(day(&r["timestamp"]), Tone::Dim), c(st(&r["author"])), c(st(&r["message"]))])
                .collect();
            o += &grid(&s, &[txt("sha"), txt("date"), text("author", 10, 18), text("message", 20, 90)], &rows);
        }
        "timeline" => {
            o += &title(&s, "Timeline", &st(&v["file"]));
            o += &format!("  {}\n", s.dim("commits and agent episodes, newest first"));
            o.push('\n');
            let rows: Vec<Vec<Cell>> = v["events"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|e| {
                    let agent = e["kind"] == "episode";
                    vec![ct(day(&e["at"]), Tone::Dim), if agent { ct("● agent", Tone::Trap) } else { ct("○ commit", Tone::Mined) }, c(st(&e["who"])), c(st(&e["what"]))]
                })
                .collect();
            o += &grid(&s, &[txt("date"), txt("kind"), text("who", 8, 16), text("what", 20, 90)], &rows);
        }
        "symbols" => {
            o += &title(&s, "Symbol search", &format!("“{}”", st(&v["query"])));
            o.push('\n');
            let rows: Vec<Vec<Cell>> = v["results"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    vec![ct(format!("{:.3}", r["score"].as_f64().unwrap_or(0.0)), Tone::Accent), ct(st(&r["kind"]), Tone::Dim), ct(st(&r["name"]), Tone::Bold), c(format!("{}:{}", st(&r["file"]), st(&r["line"])))]
                })
                .collect();
            o += &grid(&s, &[num("score"), txt("kind"), text("symbol", 16, 40), path("location", 70)], &rows);
        }
        "record" => {
            o += &format!("{} {}\n", s.green("✔ recorded"), s.accent(&st(&v["lesson_id"])));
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
                o += &s.dim(&format!("  {} row{}\n", rows.len(), if rows.len() == 1 { "" } else { "s" }));
            } else {
                o += "  (no rows)\n";
            }
        }
    }
    o += &footer(&s, v);
    o
}

/// `query blast-radius`: the key insight first, then impact, traps, warnings.
fn blast_view(s: &Style, v: &Json) -> String {
    let mut o = title(s, "Blast radius", &st(&v["target"]));
    let warn_n = v["active_warnings"].as_i64().unwrap_or(0);
    let trap_n = v["hidden_co_change_traps"].as_i64().unwrap_or(0);
    o += &strip(
        s,
        &[
            format!("{} impacted files", s.bold(&st(&v["impacted_files"]))),
            format!("{} hidden co-change traps", if trap_n > 0 { s.trap(&trap_n.to_string()) } else { s.bold("0") }),
            format!("{} active agent warnings", if warn_n > 0 { s.red(&s.bold(&warn_n.to_string())) } else { s.bold("0") }),
        ],
    );
    let traps: Vec<&Json> = v["hidden_traps"].as_array().into_iter().flatten().collect();
    let trap_files: Vec<String> = traps.iter().map(|t| st(&t["file"])).collect();
    let warns: Vec<&Json> = v["warnings"].as_array().into_iter().flatten().collect();
    let warned = |f: &str| warns.iter().find(|w| w["file"].as_str() == Some(f));

    // the insight: a file no import or call reaches, that git couples AND an agent warned about
    for t in traps.iter().filter(|t| warned(t["file"].as_str().unwrap_or("")).is_some()).take(2) {
        let f = st(&t["file"]);
        let w = warned(&f).copied().unwrap_or(&Json::Null);
        let via = t["via"].as_array().and_then(|a| a.last()).map(st).unwrap_or_default();
        o += &format!("\n  {} {}  {}\n", s.trap("▲"), s.trap("Watch first"), s.accent(&mid(&f, s.width().saturating_sub(18))));
        let together = match parse_cochange(&via) {
            Some((n, conf)) => format!("git changed the two together {} (confidence {conf})", s.bold(&format!("{n}x"))),
            None => format!("git couples them ({via})"),
        };
        let sv = st(&w["severity"]);
        let line = format!(
            "No import or call reaches it, yet {together}, and an agent left a {} warning: {}.",
            s.tone(severity_tone(&sv), &s.bold(&sv.to_uppercase())),
            s.bold(&st(&w["slot"]))
        );
        o += &para_rich(s, &line, 4);
    }

    let impact: Vec<&Json> = v["impact"].as_array().into_iter().flatten().take(15).collect();
    let max = impact.iter().filter_map(|r| r["score"].as_f64()).fold(0.0, f64::max).max(1e-9);
    o += &rule(s, "Most affected", &format!("top {} of {}", impact.len(), st(&v["impacted_files"])));
    let rows: Vec<Vec<Cell>> = impact
        .iter()
        .map(|r| {
            let via: Vec<String> = r["via"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|x| {
                    let t = x.as_str().unwrap_or("");
                    t.split(" (").next().unwrap_or(t).split(" [").next().unwrap_or(t).to_string()
                })
                .collect();
            let hidden = r["hidden_coupling"] == Json::Bool(true);
            let score = r["score"].as_f64().unwrap_or(0.0);
            vec![
                c(format!("{score:.2}")),
                ct(bar(score / max, 6), Tone::Accent),
                ct(st(&r["file"]), if hidden { Tone::Trap } else { Tone::Plain }),
                ct(via.join(" + "), Tone::Dim),
                if hidden { ct("▲ hidden", Tone::Trap) } else { c("") },
            ]
        })
        .collect();
    o += &grid(s, &[num("score"), txt("").optional(2), path("file", 62), text("why", 12, 34).optional(1), txt("")], &rows);

    if !traps.is_empty() {
        o += &rule_with(s, &s.trap("▲ Hidden traps"), "no IMPORTS or CALLS, but git says they change together");
        let rows: Vec<Vec<Cell>> = traps
            .iter()
            .take(6)
            .map(|t| {
                let f = st(&t["file"]);
                let via = t["via"].as_array().and_then(|a| a.last()).map(st).unwrap_or_default();
                let flag = warned(&f).map_or(c(""), |w| ct(format!("● {} warning", st(&w["severity"]).to_uppercase()), severity_tone(w["severity"].as_str().unwrap_or(""))));
                match parse_cochange(&via) {
                    Some((n, conf)) => {
                        let frac = conf.parse::<f64>().unwrap_or(0.0);
                        vec![ct(f, Tone::Trap), c(format!("{n}x")), c(conf), ct(bar(frac, 6), Tone::Trap), flag]
                    }
                    None => vec![ct(f, Tone::Trap), c(""), c(via), c(""), flag],
                }
            })
            .collect();
        o += &grid(s, &[path("file", 60), num("together"), num("confidence").optional(2), txt("").optional(1), txt("")], &rows);
    }
    if !warns.is_empty() {
        let shown: Vec<&Json> = warns.iter().copied().take(6).collect();
        let note = if warns.len() > shown.len() { format!("on impacted files · {} of {} shown", shown.len(), warns.len()) } else { "on impacted files".into() };
        o += &rule(s, "Agent warnings", &note);
        o += &warnings_list(s, &shown, &trap_files, false);
    }
    o
}

fn pct(v: &Json) -> String {
    v.as_f64().map_or("–".into(), |p| format!("{p:.1}%"))
}

/// `query review`: hidden partners first, then the ranker's other likely files.
fn review_view(s: &Style, v: &Json) -> String {
    let verdict = st(&v["verdict"]);
    let badge = match (verdict.as_str(), s.color()) {
        ("UNASSESSED", _) => "No indexed changes".into(),
        ("OK", true) => s.paint("1;97;42", " ✔ OK "),
        ("CHECK", true) => s.paint("1;30;43", " ● CHECK "),
        (_, true) => s.paint("1;97;41", " ▲ REVIEW "),
        ("OK", false) => "✔ OK".into(),
        ("CHECK", false) => "● CHECK".into(),
        _ => "▲ REVIEW".into(),
    };
    let mut o = format!("{} {}  {}\n", s.cyan("◆"), s.bold("Change review"), badge);
    let nfiles = v["files"].as_array().map_or(0, |a| a.len());
    o += &strip(
        s,
        &[
            format!("{} file{} changed", s.bold(&nfiles.to_string()), if nfiles == 1 { "" } else { "s" }),
            format!("{} direct dependents", s.bold(&st(&v["direct_dependents"]))),
            format!("{} candidates scored", s.bold(&st(&v["candidates_scored"]))),
        ],
    );
    for f in v["files"].as_array().into_iter().flatten() {
        o += &format!("    {} {}\n", s.dim("changed"), s.accent(&mid(&st(f), s.width().saturating_sub(12))));
    }
    if let Some(u) = v["unknown_files"].as_array().filter(|a| !a.is_empty()) {
        o += &s.dim(&format!("    ({} file(s) not in the index: {})\n", u.len(), trunc(&st(&Json::Array(u.clone())), s.width().saturating_sub(40))));
    }
    if let Some(j) = v.get("junit") {
        o += &rule_with(
            s,
            &s.cyan("JUnit"),
            &format!(
                "{} passed · {} failed · {} skipped · {} unmatched failures",
                j["passed"], j["failed"], j["skipped"], j["unmatched"]
            ),
        );
        if j["comparison"].is_object() {
            let d = &j["comparison"];
            o += &format!(
                "  {} now passing · {} still failing · {} new failures · {} unverified\n",
                d["fixed"], d["still_failing"], d["new_failures"], d["unverified"]
            );
        }
    }
    if let Some(d) = v
        .get("diagnosis")
        .filter(|v| v["matched_files"] != 0 || v["unknown_inputs"] != 0)
    {
        o += &rule_with(
            s,
            &s.cyan("Failure evidence"),
            &format!(
                "{} matched test files · {} unknown",
                d["matched_files"], d["unknown_inputs"]
            ),
        );
        for f in d["inspect"].as_array().into_iter().flatten() {
            o += &format!("  {} {}\n", s.bold("Inspect"), s.accent(&st(f)));
        }
        for r in d["top"].as_array().into_iter().flatten() {
            let commits = r["commits"].as_array().unwrap();
            let paths = r["import_paths"].as_array().unwrap();
            if commits.is_empty() && paths.is_empty() {
                continue;
            }
            o += &format!(
                "  {} · {} joint commits · {} import paths\n",
                st(&r["file"]),
                commits.len(),
                paths.len()
            );
            if let Some(path) = paths.first() {
                o += &format!(
                    "    {}\n",
                    path.as_array()
                        .unwrap()
                        .iter()
                        .map(st)
                        .collect::<Vec<_>>()
                        .join(" → ")
                );
            }
            if let Some(sha) = commits.first() {
                o += &format!("    latest {}\n", st(sha));
            }
        }
        for f in d["unexplained"].as_array().into_iter().flatten() {
            o += &format!("  No link among these five for {}\n", st(f));
        }
    }
    if v["local"]["fitted"] == true {
        o += &rule_with(s, &s.cyan("Repository fit"), &format!("{} examples from {} commits", v["local"]["samples"], v["local"]["commits"]));
        for (i, row) in v["local"]["top"].as_array().into_iter().flatten().enumerate() {
            let drivers = row["drivers"].as_array().into_iter().flatten().filter_map(Json::as_str).collect::<Vec<_>>().join(", ");
            o += &format!("  {}  {}  {}\n", i + 1, s.accent(&mid(&st(&row["file"]), s.width().saturating_sub(55))), s.dim(&format!("(original #{}) {}", row["rank"], drivers)));
        }
    }
    let all: Vec<&Json> = v["likely_missing"].as_array().into_iter().flatten().collect();
    let hidden: Vec<&Json> = match v["hidden_partners"].as_array() {
        Some(h) => h.iter().take(8).collect(),
        None => all.iter().copied().filter(|r| r["hidden"] == Json::Bool(true)).take(8).collect(),
    };
    let hidden_files: Vec<String> = hidden.iter().map(|r| st(&r["file"])).collect();
    let warns: Vec<&Json> = v["warnings"].as_array().into_iter().flatten().collect();
    let warned = |f: &str| warns.iter().find(|w| w["file"].as_str() == Some(f) && w["in_change"] != Json::Bool(true));
    let likely: Vec<&Json> = all.iter().copied().filter(|r| r["hidden"] != Json::Bool(true) && r["score"].as_f64().unwrap_or(0.0) >= 0.02).take(8).collect();
    if !hidden.is_empty() {
        o += &rule_with(s, &s.trap("▲ Easy to forget"), "git shows these changing with this code, but NO import or call links them");
        let hrows: Vec<Vec<Cell>> = hidden
            .iter()
            .map(|r| {
                let f = st(&r["file"]);
                let co = r["cochange"].as_f64().unwrap_or(0.0);
                let flag = warned(&f).map_or(c(""), |w| ct(format!("● {} warning", st(&w["severity"]).to_uppercase()), severity_tone(w["severity"].as_str().unwrap_or(""))));
                vec![ct(f, Tone::Trap), c(format!("{}x", st(&r["commits"]))), c(format!("{co:.2}")), ct(bar(co, 6), Tone::Trap), ct(format!("#{}", st(&r["rank"])), Tone::Dim), flag]
            })
            .collect();
        o += &grid(s, &[path("file", 64), num("together"), num("co-change").optional(3), txt("").optional(2), num("ranker"), txt("")], &hrows);
    }
    if !likely.is_empty() {
        o += &rule(s, "Most likely to change with it too", "learned ranker; linked ones a compiler or test may also catch");
        let top = likely.iter().filter_map(|r| r["score"].as_f64()).fold(0.0, f64::max).max(1e-9);
        let rows: Vec<Vec<Cell>> = likely
            .iter()
            .map(|r| {
                let p = r["score"].as_f64();
                let chance = p.map_or("–".into(), |p| format!("{:.0}%", p * 100.0));
                let why: Vec<String> = r["why"].as_array().into_iter().flatten().map(st).collect();
                vec![ct(format!("#{}", st(&r["rank"])), Tone::Dim), c(st(&r["file"])), ct(chance, Tone::Bold), ct(bar(p.unwrap_or(0.0) / top, 6), Tone::Accent), ct(why.join(", "), Tone::Dim)]
            })
            .collect();
        o += &grid(s, &[num("rank"), path("file", 60), num("chance"), txt("").optional(2), text("why", 14, 44).optional(1)], &rows);
    }
    if nfiles > 0 && hidden.is_empty() && likely.is_empty() {
        o += &format!("\n  {}\n", s.green("✔ No likely partner is missing."));
    }
    o += &format!("\n{}", para(s, "chance = the ranker's share if exactly one file were forgotten; bars are relative to the top suggestion", 2, |l| s.dim(l)));
    if let Some(tests) = v["test_plan"]["tests"].as_array().filter(|t| !t.is_empty()) {
        o += &rule(s, "Suggested tests", "graph links, not measured coverage");
        for test in tests {
            o += &format!("  {}\n", s.accent(&st(&test["file"])));
            for link in test["links"].as_array().into_iter().flatten() {
                o += &format!("    {} → {}\n", s.dim(&st(&link["via"])), st(&link["file"]));
            }
        }
    }
    if let Some(gaps) = v["test_plan"]["unmatched"].as_array().filter(|a| !a.is_empty()) {
        o += &format!("  {} {}\n", s.dim("No linked test found for"), st(&Json::Array(gaps.clone())));
    }
    if !warns.is_empty() {
        o += &rule(s, "Agent warnings", "on the change and its partners");
        o += &warnings_list(s, &warns, &hidden_files, true);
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
fn ceiling_view(s: &Style, c0: &Json) -> String {
    let mut o = rule(s, "How high can it go?", "every trial of the first window, by what history could know");
    let names = [("new", "brand-new file"), ("no_tie", "existed, no tie"), ("predictable", "predictable")];
    let mut rows: Vec<Vec<Cell>> = c0["classes"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let key = r["class"].as_str().unwrap_or("");
            let name = names.iter().find(|n| n.0 == key).map_or(key, |n| n.1);
            let m = &r["metrics"];
            vec![c(name), c(st(&r["trials"])), c(pct(&r["share"])), c(pct(&r["coverage"])), c(pct(&m["top1"])), c(pct(&m["top5"])), c(pct(&m["top10"])), c(mrr(&m["mrr"]))]
        })
        .collect();
    let a = &c0["all"];
    rows.push(
        [String::from("all trials"), st(&c0["trials"]), "100.0%".into(), pct(&c0["coverage"]), pct(&a["top1"]), pct(&a["top5"]), pct(&a["top10"]), mrr(&a["mrr"])]
            .into_iter()
            .map(|x| ct(x, Tone::Bold))
            .collect(),
    );
    o += &grid(s, &[text("class", 10, 20), num("trials"), num("share").optional(3), num("in cands"), num("top-1"), num("top-5"), num("top-10").optional(2), num("MRR")], &rows);
    o += &para(s, "brand-new file = first commit it appears in · existed, no tie = no co-change / import / call tie · predictable = co-change or import/call tie", 2, |l| s.dim(l));
    o.push('\n');
    o += &para(s, &format!("{} of hidden files are in the candidate set at all: the ceiling on recall@any-k. Candidate coverage is not the bottleneck; ordering is.", pct(&c0["coverage"])), 2, |l| l.replacen(&pct(&c0["coverage"]), &s.bold(&pct(&c0["coverage"])), 1));
    let (e, p) = (&c0["existing"], &c0["existing_point_in_time"]);
    o += &para(
        s,
        &format!(
            "Existing files only (what review can ever suggest): top-5 {}, MRR {}; with only files that existed before the commit as candidates: top-5 {}, MRR {}. Hits on brand-new files lean on today's import graph, which already knows the file.",
            pct(&e["top5"]),
            mrr(&e["mrr"]),
            pct(&p["top5"]),
            mrr(&p["mrr"])
        ),
        2,
        |l| s.dim(l),
    );
    let rows: Vec<Vec<Cell>> = c0["by_size"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| {
            let (m, pm) = (&r["metrics"], &r["predictable"]);
            [st(&r["files"]), st(&r["trials"]), pct(&r["share"]), pct(&r["predictable_share"]), pct(&m["top1"]), pct(&m["top5"]), mrr(&m["mrr"]), pct(&pm["top5"]), mrr(&pm["mrr"])].into_iter().map(c).collect()
        })
        .collect();
    o += &rule(s, "By commit size", "hiding 1 of 2 files leaves one clue; 1 of 20 leaves 19");
    o += &grid(s, &[num("files"), num("trials"), num("share").optional(3), num("predict."), num("top-1").optional(2), num("top-5"), num("MRR"), num("p.top-5"), num("p.MRR")], &rows);
    o += &para(s, "predict. = share of trials with a co-change or import/call tie · p. = scored on those trials only", 2, |l| s.dim(l));
    o
}

/// `query backtest`: top-1/5/10/MRR for every method, then every window.
fn backtest_view(s: &Style, v: &Json) -> String {
    let k = v["k"].as_u64().unwrap_or(5);
    let r = &v["recall_at_k"];
    let m = &v["metrics"];
    let role = v["windows"].get(0).and_then(|w| w["role"].as_str()).unwrap_or("");
    let mut o = title(s, "Backtest", "“which file did I forget?”");
    o += &strip(
        s,
        &[
            format!("{} commits", s.bold(&st(&v["test_commits"]))),
            format!("{} leave-one-out trials", s.bold(&st(&v["trials"]))),
            if role == "held-out" { s.green("held-out window") } else { s.yellow(&format!("{role} window (in-sample)")) },
        ],
    );
    o += &rule(s, "Methods", &format!("bar = recall@{k} on a 0–100% scale"));
    let rows: Vec<Vec<Cell>> = BACKTEST_METHODS
        .iter()
        .filter(|(key, _)| !(m[*key].is_null() && r[*key].is_null()))
        .map(|(key, name)| {
            let x = &m[*key];
            let ours = *key == "repocortex";
            let t = if ours { Tone::Best } else { Tone::Plain };
            vec![
                ct(*name, t),
                ct(pct(&x["top1"]), t),
                ct(pct(&x["top5"]), t),
                ct(pct(&x["top10"]), t),
                ct(mrr(&x["mrr"]), t),
                ct(bar(r[*key].as_f64().unwrap_or(0.0) / 100.0, 20), if ours { Tone::Best } else { Tone::Accent }),
            ]
        })
        .collect();
    o += &grid(s, &[text("method", 14, 27), num("top-1"), num("top-5"), num("top-10"), num("MRR"), txt(&format!("top-{k}")).optional(1)], &rows);
    let (base, v1, ours) = (r["imports_only"].as_f64().unwrap_or(0.0), r["previous_ranker"].as_f64().unwrap_or(0.0), r["repocortex"].as_f64().unwrap_or(0.0));
    if base > 0.0 {
        let mut line = format!(
            "{} the import graph alone at top-{k}, {} over the v1 ranker",
            s.green(&s.bold(&format!("{:.2}×", ours / base))),
            s.green(&s.bold(&format!("{:+.1} pts", ours - v1)))
        );
        match r["linear_ranker"].as_f64() {
            Some(lin) => line += &format!(", {} over the v2 linear ranker.", s.bold(&format!("{:+.1} pts", ours - lin))),
            None => line += ".",
        }
        o.push('\n');
        o += &para_rich(s, &line, 2);
    }
    if v["ceiling"].is_object() {
        o += &ceiling_view(s, &v["ceiling"]);
    }
    if let Some(ws) = v["windows"].as_array().filter(|a| a.len() > 1) {
        o += &rule(s, "Every window", "rankers fitted on the fit windows only, then frozen; fit rows are in-sample");
        let rows: Vec<Vec<Cell>> = ws
            .iter()
            .map(|w| {
                let sk = w["skip"].as_u64().unwrap_or(0);
                let n = w["commits"].as_u64().unwrap_or(0);
                let mm = &w["metrics"];
                let held = w["role"] == "held-out";
                vec![
                    c(format!("{}–{}", sk + 1, sk + n)),
                    ct(st(&w["role"]), if held { Tone::Good } else { Tone::Dim }),
                    c(st(&w["trials"])),
                    c(pct(&mm["imports_only"]["top5"])),
                    c(pct(&mm["previous_ranker"]["top5"])),
                    c(pct(&mm["linear_ranker"]["top5"])),
                    ct(pct(&mm["repocortex"]["top1"]), Tone::Bold),
                    ct(pct(&mm["repocortex"]["top5"]), Tone::Bold),
                    ct(pct(&mm["repocortex"]["top10"]), Tone::Bold),
                    ct(format!("{:.3}", mm["repocortex"]["mrr"].as_f64().unwrap_or(0.0)), Tone::Bold),
                ]
            })
            .collect();
        o += &grid(s, &[num("commits"), txt("role"), num("trials").optional(1), num("imp@5"), num("v1@5").optional(3), num("v2@5"), num("ours@1"), num("ours@5"), num("ours@10").optional(2), num("MRR")], &rows);
        let ours5: Vec<f64> = ws.iter().filter_map(|w| w["metrics"]["repocortex"]["top5"].as_f64()).collect();
        if ours5.len() > 1 {
            let (lo, hi) = ours5.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
            o += &format!("  {} {}  {}\n", s.dim("ours@5, newest → oldest"), s.green(&spark(&ours5)), s.dim(&format!("{lo:.1}%–{hi:.1}%")));
        }
    }
    o += &rule(s, "Invisible to imports", "");
    o += &para_rich(s, &format!(
        "{} of the forgotten files had {} import link to the rest of the commit; RepoCortex still put {} of them in its top {k}.",
        s.bold(&st(&v["invisible_to_imports"])),
        s.bold("no"),
        s.green(&s.bold(&st(&v["caught_although_invisible"])))
    ), 2);
    let ex: Vec<Vec<Cell>> = v["examples"]
        .as_array()
        .into_iter()
        .flatten()
        .take(4)
        .map(|e| vec![ct(st(&e["commit"]), Tone::Mined), ct(st(&e["forgot"]), Tone::Trap), ct(format!("#{}", st(&e["rank"])), Tone::Bold)])
        .collect();
    if !ex.is_empty() {
        o.push('\n');
        o += &grid(s, &[txt("commit"), path("forgot", 70), num("ranked")], &ex);
    }
    o.push('\n');
    o += &para(s, &format!("Method: {}. Details: docs/RANKING.md", st(&v["method"])), 2, |l| s.dim(l));
    o
}

/// `query backtest --fit`: the refitted rankers and how they score per window.
fn fit_view(s: &Style, v: &Json) -> String {
    let mut o = title(s, "Ranker fit", "");
    o += &strip(s, &["linear: conditional logit".to_string(), format!("L2 {}", st(&v["l2"])), format!("{} sampled negatives per trial", st(&v["negatives_per_trial"]))]);
    o += &rule(s, "Fitted weights", "linear ranker");
    let ws: Vec<&Json> = v["fitted_weights"].as_array().into_iter().flatten().collect();
    let max = ws.iter().filter_map(|w| w["weight"].as_f64()).fold(0.0, |a: f64, b| a.max(b.abs())).max(1e-9);
    let rows: Vec<Vec<Cell>> = ws
        .iter()
        .map(|w| {
            let x = w["weight"].as_f64().unwrap_or(0.0);
            vec![c(st(&w["feature"])), c(format!("{x:+.3}")), ct(bar(x.abs() / max, 16), if x >= 0.0 { Tone::Good } else { Tone::Bad })]
        })
        .collect();
    o += &grid(s, &[txt("feature"), num("weight"), txt("").optional(1)], &rows);
    let b = &v["boosted"];
    let p = &b["params"];
    o += &rule(s, "Boosted", "LambdaRank trees");
    o += &strip(
        s,
        &[
            format!("{} trees", s.bold(&st(&b["trees"]))),
            format!("{} leaves", st(&p["num_leaves"])),
            format!("learning rate {}", st(&p["learning_rate"])),
            format!("min {} rows per leaf", st(&p["min_data_in_leaf"])),
            format!("softmax scale {}", st(&b["scale"])),
        ],
    );
    o += &if b["matches_shipped"] == Json::Bool(true) { s.green("  ✔ identical to the shipped model (src/review/ranker_model.json)\n") } else { s.yellow("  ● differs from the shipped model (src/review/ranker_model.json)\n") };
    if let Some(path) = b["written_to"].as_str() {
        o += &s.dim(&format!("  written to {path}\n"));
    }
    let m5 = |x: &Json| format!("{} / {}", pct(&x["top5"]), mrr(&x["mrr"]));
    let mut rows: Vec<Vec<Cell>> = v["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|w| {
            let sk = w["skip"].as_u64().unwrap_or(0);
            [format!("{}–{}", sk + 1, sk + w["commits"].as_u64().unwrap_or(0)), st(&w["trials"]), m5(&w["in_sample"]), m5(&w["leave_one_window_out"]), m5(&w["boosted_in_sample"]), m5(&w["boosted_leave_one_window_out"])].into_iter().map(c).collect()
        })
        .collect();
    let pl = &v["pooled_leave_one_window_out"];
    rows.push(vec![ct("pooled", Tone::Bold), c(""), c(""), ct(m5(&pl["linear"]), Tone::Bold), c(""), ct(m5(&pl["boosted"]), Tone::Bold)]);
    o += &rule(s, "Fit windows", "top-5 / MRR; the newest window is never used");
    o += &grid(s, &[num("commits"), num("trials"), num("linear in"), num("linear LOWO"), num("boosted in"), num("boosted LOWO")], &rows);
    o += &s.dim("  LOWO = fitted on the other three windows, scored on this one\n");
    o
}

// ------------------------------------------------------------------ demo & mine

/// A demo step header: `━━ 3/7  Title` plus a one-line caption.
pub fn step(s: &Style, i: usize, n: usize, name: &str, caption: &str) -> String {
    let w = s.width();
    let mut o = format!("\n{}\n", s.dim(&"━".repeat(w)));
    o += &format!("{}  {}\n", s.cyan(&s.bold(&format!("{i}/{n}"))), s.bold(name));
    let pad = " ".repeat(vw(&format!("{i}/{n}")) + 2);
    for l in wrap_cell(caption, w.saturating_sub(pad.len())) {
        o += &format!("{pad}{}\n", s.dim(&l));
    }
    o.push('\n');
    o
}

/// The demo's last step: each SUPERSEDES pair as was → now. When both share a
/// long opening, the lines start just before they differ so the change shows.
pub fn supersessions(s: &Style, rows: &[Json]) -> String {
    let mut o = title(s, "Superseded lessons", "");
    let mined = rows.iter().filter(|r| r["agent"] == "git-miner").count();
    o += &strip(
        s,
        &[
            format!("{} revisions", s.bold(&rows.len().to_string())),
            format!("{} by agents", s.bold(&(rows.len() - mined).to_string())),
            format!("{} {}", s.mined(&mined.to_string()), s.mined("mined from git")),
        ],
    );
    let room = s.width().saturating_sub(9);
    for r in rows {
        let agent = r["agent"].as_str().unwrap_or("");
        let who = if agent == "git-miner" { s.mined(agent) } else { s.magenta(agent) };
        let (before, now) = since_divergence(r["before"].as_str().unwrap_or(""), r["now"].as_str().unwrap_or(""), room / 3);
        o += &format!("\n  {}  {}\n", s.dim(&day(&r["closedAt"])), who);
        o += &format!("    {}  {}\n", s.dim("was"), s.dim(&trunc(&before, room)));
        o += &format!("    {}  {}\n", s.green("now"), trunc(&now, room));
    }
    o
}

/// When `a` and `b` open with the same words for more than `keep` columns,
/// keep their first three words, elide the rest of the shared part, and resume
/// one word before they differ: `Churn burst: route.rs … by 11 commits in 41 h`.
fn since_divergence(a: &str, b: &str, keep: usize) -> (String, String) {
    let (wa, wb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    let same = wa.iter().zip(&wb).take_while(|(x, y)| x == y).count();
    let (head, from) = (3, same.saturating_sub(1));
    if from <= head + 1 || vw(&wa[..from].join(" ")) <= keep {
        return (a.to_string(), b.to_string());
    }
    let h = wa[..head].join(" ");
    (format!("{h} … {}", wa[from..].join(" ")), format!("{h} … {}", wb[from..].join(" ")))
}

/// A transient "working…" line on a colour terminal, erased when dropped.
pub struct Pending(bool);

impl Pending {
    pub fn show(s: &Style, what: &str) -> Self {
        use std::io::Write;
        if s.color {
            print!("  {}", s.dim(&format!("⋯ {what}")));
            let _ = std::io::stdout().flush();
        }
        Pending(s.color)
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        use std::io::Write;
        if self.0 {
            print!("\r\x1b[2K");
            let _ = std::io::stdout().flush();
        }
    }
}

/// A short human summary of `repocortex mine` (stdout stays JSON).
pub fn mine_summary(s: &Style, v: &Json) -> String {
    let mut o = title(s, if v["status"] == "dry-run" { "Mine (dry run)" } else { "Mine" }, &st(&v["repo"]));
    o += &strip(
        s,
        &[
            format!("{} commits scanned", s.bold(&st(&v["commits_scanned"]))),
            format!("{} lessons found", s.bold(&st(&v["lessons_found"]))),
            format!("{} written", s.mined(&st(&v["written"]))),
            format!("{} already stored", st(&v["skipped_existing"])),
        ],
    );
    if let Some(kinds) = v["by_kind"].as_object().filter(|k| !k.is_empty()) {
        let max = kinds.values().filter_map(Json::as_f64).fold(0.0, f64::max).max(1.0);
        let rows: Vec<Vec<Cell>> = kinds.iter().map(|(k, n)| vec![c(k.clone()), c(st(n)), ct(bar(n.as_f64().unwrap_or(0.0) / max, 16), Tone::Mined)]).collect();
        o.push('\n');
        o += &grid(s, &[txt("kind"), num("lessons"), txt("")], &rows);
    }
    let store = &v["store"];
    if store.is_object() {
        o += &format!("  {}\n", s.dim(&format!("store: {} mined lessons · {} active · {} superseded", st(&store["mined_lessons"]), st(&store["mined_active"]), st(&store["mined_closed"]))));
    }
    o += &footer(s, &json_ms(v));
    o
}

fn json_ms(v: &Json) -> Json {
    match v["elapsed_ms"].as_f64() {
        Some(ms) => serde_json::json!({ "compute_ms": ms }),
        None => Json::Null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_ellipsis_keeps_the_file_name() {
        let p = "relate/relate-executor/src/exec/profile_chain.rs";
        assert_eq!(mid(p, 80), p);
        let m = mid(p, 30);
        assert!(m.ends_with("/exec/profile_chain.rs") && m.contains('…') && vw(&m) <= 30, "{m}");
        assert!(vw(&mid(p, 12)) <= 12);
        assert_eq!(mid("a_very_long_file_name.rs", 10), "…e_name.rs");
    }

    #[test]
    fn widths_ignore_escapes_and_count_wide_glyphs() {
        assert_eq!(vw("\x1b[1;36mabc\x1b[0m"), 3);
        assert_eq!(vw("█▏"), 2);
        assert_eq!(vw("🧠"), 2);
        assert_eq!(trunc("abcdef", 4), "abc…");
    }

    #[test]
    fn bars_and_sparks() {
        assert_eq!(bar(1.0, 4), "████");
        assert_eq!(bar(0.0, 4), "");
        assert_eq!(bar(0.5, 3), "█▌");
        assert_eq!(spark(&[1.0, 2.0, 3.0]).chars().count(), 3);
    }
}
