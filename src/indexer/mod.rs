//! Deterministic codebase indexer: repo walk → AST → import/call resolution →
//! git history → batched Relate transactions into a single `.rl` file.

pub mod git;
pub mod parse;
mod rebuild;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use relate::{Connection, Value};
use serde::Serialize;

use crate::db::{self, floats, i, list, map, params, s};
use crate::embed;
use parse::{ImportRef, ParsedFile, ReExport};

pub const SKIP_DIRS: &[&str] = &["target", "node_modules", ".git", "dist", "build", "__pycache__", ".venv", "venv", "vendor"];
const MAX_FILE_BYTES: u64 = 512 * 1024;
const BATCH: usize = 2_000;

#[derive(Debug, Clone)]
pub struct IndexOptions {
    pub max_commits: usize,
    pub fresh: bool,
}

impl Default for IndexOptions {
    fn default() -> Self {
        Self { max_commits: 250, fresh: true }
    }
}

#[derive(Debug, Default, Serialize)]
pub struct IndexSummary {
    pub restored_lessons: usize,
    pub mined_lessons: usize,
    pub files: usize,
    pub symbols: usize,
    pub imports: usize,
    pub calls: usize,
    pub commits: usize,
    pub authors: usize,
    pub modified: usize,
    pub co_changed: usize,
    pub syn_parsed: usize,
    pub regex_parsed: usize,
    pub nodes: i64,
    pub edges: i64,
    pub parse_ms: u128,
    pub write_ms: u128,
    pub elapsed_ms: u128,
    pub file_bytes: u64,
}

struct FileRec {
    path: String,
    language: &'static str,
    loc: usize,
    krate: String,
    parsed: ParsedFile,
}

pub fn walk(repo: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let it = walkdir::WalkDir::new(repo).sort_by_file_name().into_iter().filter_entry(|e| {
        let name = e.file_name().to_string_lossy();
        if e.depth() > 0 && e.file_type().is_dir() && (SKIP_DIRS.contains(&name.as_ref()) || name.starts_with('.')) {
            return false;
        }
        true
    });
    for e in it.flatten() {
        if !e.file_type().is_file() {
            continue;
        }
        let rel = e.path().strip_prefix(repo).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
        if parse::language_of(&rel).is_none() || rel.ends_with(".d.ts") || rel.ends_with(".min.js") {
            continue;
        }
        if e.metadata().map(|m| m.len() > MAX_FILE_BYTES).unwrap_or(true) {
            continue;
        }
        out.push(rel);
    }
    out
}

/// `crates/foo/src/x.rs` → nearest Cargo package dir; returns (crate name, crate dir).
fn cargo_crates(repo: &Path, files: &[String]) -> BTreeMap<String, String> {
    // crate dir → crate name (underscored)
    let mut dirs: BTreeSet<String> = BTreeSet::new();
    for f in files {
        let mut p = Path::new(f).parent();
        while let Some(d) = p {
            dirs.insert(d.to_string_lossy().to_string());
            p = d.parent();
        }
    }
    let mut out = BTreeMap::new();
    for d in dirs {
        let toml = repo.join(&d).join("Cargo.toml");
        if let Ok(txt) = std::fs::read_to_string(&toml) {
            let mut in_pkg = false;
            for line in txt.lines() {
                let t = line.trim();
                if t.starts_with('[') {
                    in_pkg = t == "[package]";
                } else if in_pkg && t.starts_with("name") {
                    if let Some(v) = t.split('=').nth(1) {
                        let name = v.trim().trim_matches('"').replace('-', "_");
                        out.insert(d.clone(), name);
                    }
                    break;
                }
            }
        }
    }
    out
}

fn crate_dir_of<'a>(path: &str, crates: &'a BTreeMap<String, String>) -> Option<(&'a String, &'a String)> {
    let mut p = Path::new(path).parent();
    while let Some(d) = p {
        if let Some((k, v)) = crates.get_key_value(d.to_string_lossy().as_ref()) {
            return Some((k, v));
        }
        p = d.parent();
    }
    None
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() { name.to_string() } else { format!("{dir}/{name}") }
}

struct Resolver<'a> {
    files: &'a HashSet<String>,
    crates: &'a BTreeMap<String, String>,
    crate_roots: HashMap<String, String>,
    /// suffix (e.g. `relate/__init__.py`) → files
    py_suffix: HashMap<String, Vec<String>>,
    /// Rust file → names it defines at module level (symbols + other items)
    rust_defs: HashMap<&'a str, HashSet<&'a str>>,
    /// Rust file → its `pub use` re-exports
    rust_reexports: HashMap<&'a str, &'a [ReExport]>,
    /// Rust file → its private module-level `use`s (seen only by descendants)
    rust_uses: HashMap<&'a str, &'a [ReExport]>,
    /// Rust file → module name → file, from its `mod name;` declarations
    /// (honouring `#[path = ".."]`, which the directory layout cannot show)
    rust_mod_decls: HashMap<String, HashMap<String, String>>,
    /// (module dir, module path) from `go.mod`, longest module path first
    go_mods: Vec<(String, String)>,
    /// Go package dir → its non-test `.go` files
    go_pkgs: HashMap<String, Vec<String>>,
    /// `b/C.java`, `a/b/C.java`, … → files
    java_suffix: HashMap<String, Vec<String>>,
    /// Java package dir → `.java` files
    java_dirs: HashMap<String, Vec<String>>,
}

fn dir_of(p: &str) -> &str {
    p.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// Max re-export hops followed from a `use` target (`lib.rs → ast/mod.rs → ast/expr.rs`).
const MAX_REEXPORT_DEPTH: usize = 3;

impl<'a> Resolver<'a> {
    fn new(files: &'a HashSet<String>, crates: &'a BTreeMap<String, String>, recs: &'a [FileRec], mut go_mods: Vec<(String, String)>) -> Self {
        let mut crate_roots = HashMap::new();
        for (dir, name) in crates {
            for root in ["src/lib.rs", "src/main.rs", "lib.rs"] {
                let p = join(dir, root);
                if files.contains(&p) {
                    crate_roots.insert(name.clone(), p);
                    break;
                }
            }
        }
        let mut py_suffix: HashMap<String, Vec<String>> = HashMap::new();
        for f in files.iter().filter(|f| f.ends_with(".py")) {
            let parts: Vec<&str> = f.split('/').collect();
            for k in 1..=parts.len().min(5) {
                py_suffix.entry(parts[parts.len() - k..].join("/")).or_default().push(f.clone());
            }
        }
        for v in py_suffix.values_mut() {
            v.sort();
        }
        let mut rust_defs: HashMap<&str, HashSet<&str>> = HashMap::new();
        let mut rust_reexports: HashMap<&str, &[ReExport]> = HashMap::new();
        let mut rust_uses: HashMap<&str, &[ReExport]> = HashMap::new();
        let mut go_pkgs: HashMap<String, Vec<String>> = HashMap::new();
        let mut java_suffix: HashMap<String, Vec<String>> = HashMap::new();
        let mut java_dirs: HashMap<String, Vec<String>> = HashMap::new();
        for r in recs {
            match r.language {
                "rust" => {
                    let defs = rust_defs.entry(r.path.as_str()).or_default();
                    defs.extend(r.parsed.symbols.iter().filter(|s| s.container.is_none()).map(|s| s.name.as_str()));
                    defs.extend(r.parsed.items.iter().map(String::as_str));
                    if !r.parsed.reexports.is_empty() {
                        rust_reexports.insert(r.path.as_str(), r.parsed.reexports.as_slice());
                    }
                    if !r.parsed.uses.is_empty() {
                        rust_uses.insert(r.path.as_str(), r.parsed.uses.as_slice());
                    }
                }
                "go" if !r.path.ends_with("_test.go") => {
                    go_pkgs.entry(dir_of(&r.path).to_string()).or_default().push(r.path.clone());
                }
                "java" => {
                    let parts: Vec<&str> = r.path.split('/').collect();
                    for k in 1..=parts.len() {
                        java_suffix.entry(parts[parts.len() - k..].join("/")).or_default().push(r.path.clone());
                    }
                    java_dirs.entry(dir_of(&r.path).to_string()).or_default().push(r.path.clone());
                }
                _ => {}
            }
        }
        for v in go_pkgs.values_mut().chain(java_suffix.values_mut()).chain(java_dirs.values_mut()) {
            v.sort();
        }
        go_mods.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then(a.0.cmp(&b.0)));
        let mut me = Self {
            files,
            crates,
            crate_roots,
            py_suffix,
            rust_defs,
            rust_reexports,
            rust_uses,
            rust_mod_decls: HashMap::new(),
            go_mods,
            go_pkgs,
            java_suffix,
            java_dirs,
        };
        let mut decls: HashMap<String, HashMap<String, String>> = HashMap::new();
        for r in recs.iter().filter(|r| r.language == "rust") {
            for imp in &r.parsed.imports {
                let (name, path) = match imp {
                    ImportRef::RustMod(name) => (name, None),
                    ImportRef::RustModAt { name, path, .. } => (name, path.as_deref()),
                    _ => continue,
                };
                if let Some(t) = me.mod_decl(&r.path, name, path) {
                    decls.entry(r.path.clone()).or_default().insert(name.clone(), t);
                }
            }
        }
        me.rust_mod_decls = decls;
        me
    }

    /// Directory holding a Rust module's children.
    fn mod_dir(file: &str) -> String {
        let p = Path::new(file);
        let dir = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        if matches!(stem.as_str(), "lib" | "main" | "mod") { dir } else { join(&dir, &stem) }
    }

    /// Child module `name` of `file`: its `mod name;` declaration (so
    /// `#[path]` modules resolve), else the conventional file layout.
    fn child_mod(&self, file: &str, name: &str) -> Option<String> {
        if let Some(t) = self.rust_mod_decls.get(file).and_then(|m| m.get(name)) {
            return Some(t.clone());
        }
        self.fs_child_mod(file, name)
    }

    fn fs_child_mod(&self, file: &str, name: &str) -> Option<String> {
        let d = Self::mod_dir(file);
        [join(&d, &format!("{name}.rs")), join(&d, &format!("{name}/mod.rs"))]
            .into_iter()
            .find(|c| self.files.contains(c))
    }

    /// `mod name;`, honouring `#[path = ".."]` (relative to the declaring
    /// file's directory, as rustc does for non-inline modules).
    fn mod_decl(&self, file: &str, name: &str, path: Option<&str>) -> Option<String> {
        match path {
            Some(p) => {
                let cand = normalize(&Path::new(dir_of(file)).join(p));
                self.files.contains(&cand).then_some(cand)
            }
            None => self.fs_child_mod(file, name),
        }
    }

    fn parent_mod(&self, file: &str) -> Option<String> {
        let d = Self::mod_dir(file);
        let parent_dir = Path::new(&d).parent()?.to_string_lossy().to_string();
        let parent_dir = Path::new(&parent_dir);
        let pd = parent_dir.to_string_lossy().to_string();
        let candidates = [
            join(&pd, "mod.rs"),
            join(&pd, "lib.rs"),
            join(&pd, "main.rs"),
            format!("{}.rs", pd),
        ];
        candidates.into_iter().find(|c| self.files.contains(c) && c != file)
    }

    /// Every file an import points at (several for re-exported Rust items,
    /// Go packages and Java wildcard imports). Never includes `from`.
    fn resolve(&self, from: &str, imp: &ImportRef) -> Vec<String> {
        let mut out: Vec<String> = match imp {
            ImportRef::RustMod(name) => self.child_mod(from, name).into_iter().collect(),
            ImportRef::RustModAt { name, path, .. } => self.mod_decl(from, name, path.as_deref()).into_iter().collect(),
            ImportRef::RustUse(segs) => self.resolve_rust_use(from, segs, true),
            ImportRef::RustPath(segs) => self.resolve_rust_use(from, segs, false),
            ImportRef::Py(dots, module) => self.resolve_py(from, *dots, module).into_iter().collect(),
            ImportRef::Js(spec) => self.resolve_js(from, spec).into_iter().collect(),
            ImportRef::Go(spec) => self.resolve_go(spec),
            ImportRef::Java(spec) => self.resolve_java(from, spec),
        };
        out.retain(|t| t != from);
        out.sort();
        out.dedup();
        out
    }

    /// Walk a `use` path through module files: the deepest module file
    /// reached and the index of the first segment not consumed as a module.
    /// `root_fallback` lets a bare first segment name a crate-root module
    /// (lenient, for `use`); inline paths only accept crates, `crate`,
    /// `self`, `super` and the file's own child modules.
    fn walk_rust_use(&self, from: &str, segs: &[String]) -> Option<(String, usize)> {
        self.walk_rust_path(from, segs, true)
    }

    fn walk_rust_path(&self, from: &str, segs: &[String], root_fallback: bool) -> Option<(String, usize)> {
        let first = segs.first()?;
        let mut cur: String = match first.as_str() {
            "crate" => {
                let (_, name) = crate_dir_of(from, self.crates)?;
                self.crate_roots.get(name)?.clone()
            }
            "self" => from.to_string(),
            "super" => self.parent_mod(from)?,
            other => match self.crate_roots.get(other) {
                Some(root) => root.clone(),
                // `use foo::...` where `foo` is a sibling module declared in this crate
                None => self.child_mod(from, other).or_else(|| {
                    if !root_fallback {
                        return None;
                    }
                    let (_, name) = crate_dir_of(from, self.crates)?;
                    let root = self.crate_roots.get(name)?;
                    self.child_mod(root, other)
                })?,
            },
        };
        let mut k = 1;
        for seg in &segs[1..] {
            if seg == "super" {
                cur = self.parent_mod(&cur).unwrap_or(cur);
                k += 1;
                continue;
            }
            match self.child_mod(&cur, seg) {
                Some(next) => {
                    cur = next;
                    k += 1;
                }
                None => break,
            }
        }
        Some((cur, k))
    }

    fn defines(&self, file: &str, name: &str) -> bool {
        self.rust_defs.get(file).is_some_and(|d| d.contains(name))
    }

    /// `use krate::{Item}` → the module file reached, plus — when that file
    /// only re-exports `Item` (`pub use defs::*;` / `pub use defs::Item;`) —
    /// the file(s) that actually define it.
    fn resolve_rust_use(&self, from: &str, segs: &[String], root_fallback: bool) -> Vec<String> {
        let Some((cur, k)) = self.walk_rust_path(from, segs, root_fallback) else { return Vec::new() };
        let mut out = vec![cur.clone()];
        if let Some(name) = segs.get(k) {
            if !self.defines(&cur, name) {
                // a module's private `use`s are visible to its descendants
                let private = from.starts_with(&format!("{}/", Self::mod_dir(&cur)));
                self.find_reexport(&cur, name, 0, private, &mut out);
            }
        }
        out
    }

    /// Follow `file`'s `pub use` items (plus its private `use`s when
    /// `private`) to the definer of `name`; pushes the definer (and returns
    /// true) when found.
    fn find_reexport(&self, file: &str, name: &str, depth: usize, private: bool, out: &mut Vec<String>) -> bool {
        if depth >= MAX_REEXPORT_DEPTH {
            return false;
        }
        let public = self.rust_reexports.get(file).copied().unwrap_or_default();
        let uses = if private { self.rust_uses.get(file).copied().unwrap_or_default() } else { &[] };
        if public.is_empty() && uses.is_empty() {
            return false;
        }
        let res: Vec<&ReExport> = public.iter().chain(uses).collect();
        // explicit `pub use path::Name [as Alias]` wins over globs (Rust shadowing)
        for r in res.iter().filter(|r| !r.glob) {
            let exported = r.alias.as_deref().or(r.path.last().map(String::as_str));
            if exported != Some(name) {
                continue;
            }
            let Some((f, k)) = self.walk_rust_use(file, &r.path) else { continue };
            if f == file {
                continue;
            }
            if let Some(inner) = r.path.get(k) {
                if !self.defines(&f, inner) && self.find_reexport(&f, inner, depth + 1, false, out) {
                    return true;
                }
            }
            out.push(f);
            return true;
        }
        for r in res.iter().filter(|r| r.glob) {
            let Some((f, k)) = self.walk_rust_use(file, &r.path) else { continue };
            if f == file || k < r.path.len() {
                continue; // glob over an enum / external path
            }
            if self.defines(&f, name) {
                out.push(f);
                return true;
            }
            if self.find_reexport(&f, name, depth + 1, false, out) {
                return true;
            }
        }
        false
    }

    fn resolve_py(&self, from: &str, dots: usize, module: &str) -> Option<String> {
        let rel = module.replace('.', "/");
        if dots > 0 {
            let mut base = Path::new(from).parent()?.to_path_buf();
            for _ in 1..dots {
                base = base.parent()?.to_path_buf();
            }
            let b = base.to_string_lossy().to_string();
            let cands = if rel.is_empty() {
                vec![join(&b, "__init__.py")]
            } else {
                vec![join(&b, &format!("{rel}.py")), join(&b, &format!("{rel}/__init__.py"))]
            };
            return cands.into_iter().find(|c| self.files.contains(c));
        }
        if rel.is_empty() {
            return None;
        }
        for cand in [format!("{rel}.py"), format!("{rel}/__init__.py")] {
            if let Some(v) = self.py_suffix.get(&cand) {
                // prefer the candidate sharing the longest prefix with `from`
                return v
                    .iter()
                    .max_by_key(|p| common_prefix(p, from))
                    .cloned();
            }
        }
        None
    }

    fn resolve_js(&self, from: &str, spec: &str) -> Option<String> {
        if !spec.starts_with('.') {
            return None;
        }
        let base = Path::new(from).parent().unwrap_or(Path::new(""));
        let joined = normalize(&base.join(spec));
        let stripped = joined.trim_end_matches(".js").to_string();
        let mut cands = vec![joined.clone()];
        for ext in ["ts", "tsx", "js", "mjs"] {
            cands.push(format!("{stripped}.{ext}"));
            cands.push(format!("{joined}/index.{ext}"));
        }
        cands.into_iter().find(|c| self.files.contains(c))
    }

    /// Module-internal Go import → every non-test file of that package dir.
    fn resolve_go(&self, spec: &str) -> Vec<String> {
        for (dir, module) in &self.go_mods {
            let rest = if spec == module {
                ""
            } else if let Some(r) = spec.strip_prefix(module.as_str()).and_then(|r| r.strip_prefix('/')) {
                r
            } else {
                continue;
            };
            let pkg = if rest.is_empty() { dir.clone() } else { join(dir, rest) };
            return self.go_pkgs.get(&pkg).cloned().unwrap_or_default();
        }
        Vec::new()
    }

    fn java_class(&self, from: &str, rel: &str) -> Option<String> {
        self.java_suffix.get(&format!("{rel}.java"))?.iter().max_by_key(|p| common_prefix(p, from)).cloned()
    }

    /// `a.b.C` → `…/a/b/C.java`; `a.b.*` → the package's files; static and
    /// nested-class imports fall back to the enclosing top-level class.
    fn resolve_java(&self, from: &str, spec: &str) -> Vec<String> {
        if let Some(pkg) = spec.strip_suffix(".*") {
            let rel = pkg.replace('.', "/");
            let tail = format!("/{rel}");
            let best = self
                .java_dirs
                .iter()
                .filter(|(d, _)| **d == rel || d.ends_with(&tail))
                .max_by_key(|(d, _)| (common_prefix(d, from), std::cmp::Reverse(d.len()), std::cmp::Reverse((*d).clone())));
            if let Some((_, fs)) = best {
                return fs.clone();
            }
            return self.java_class(from, &rel).into_iter().collect(); // `import static a.b.C.*`
        }
        let segs: Vec<&str> = spec.split('.').collect();
        for n in (2.max(segs.len().saturating_sub(2))..=segs.len()).rev() {
            if let Some(f) = self.java_class(from, &segs[..n].join("/")) {
                return vec![f];
            }
        }
        Vec::new()
    }
}

/// `go.mod` files next to (or above) Go sources → (module dir, module path).
fn go_modules(repo: &Path, files: &[String]) -> Vec<(String, String)> {
    let mut dirs: BTreeSet<String> = BTreeSet::new();
    for f in files.iter().filter(|f| f.ends_with(".go")) {
        let mut p = Path::new(f).parent();
        while let Some(d) = p {
            dirs.insert(d.to_string_lossy().to_string());
            p = d.parent();
        }
    }
    let mut out = Vec::new();
    for d in dirs {
        let Ok(txt) = std::fs::read_to_string(repo.join(&d).join("go.mod")) else { continue };
        for line in txt.lines() {
            let line = line.split("//").next().unwrap_or("").trim();
            if let Some(m) = line.strip_prefix("module ").or_else(|| line.strip_prefix("module\t")) {
                let m = m.trim().trim_matches('"').trim();
                if !m.is_empty() {
                    out.push((d.clone(), m.to_string()));
                }
                break;
            }
        }
    }
    out
}

/// Path/name conventions for test code across the supported languages.
pub fn is_test_path(path: &str) -> bool {
    let p = format!("/{path}");
    if p.contains("/tests/") || p.contains("/test/") || p.contains("/__tests__/") {
        return true;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    const SUFFIXES: &[&str] = &[
        "_test.rs", "_tests.rs", "_test.py", "_tests.py", "_test.go", "Test.java", "Tests.java",
    ];
    if SUFFIXES.iter().any(|s| name.ends_with(s)) || (name.starts_with("test_") && name.ends_with(".py")) {
        return true;
    }
    // foo.test.ts, foo.spec.js, foo.test.tsx, …
    let mut parts = name.rsplitn(3, '.');
    let (ext, mid) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
    parts.next().is_some() && matches!(mid, "test" | "spec") && matches!(ext, "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs")
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y).count()
}

fn normalize(p: &Path) -> String {
    let mut out: Vec<String> = Vec::new();
    for c in p.components() {
        match c {
            std::path::Component::ParentDir => {
                out.pop();
            }
            std::path::Component::CurDir => {}
            other => out.push(other.as_os_str().to_string_lossy().to_string()),
        }
    }
    out.join("/")
}

/// Method/function names too generic to resolve across files without type info.
const GENERIC_NAMES: &[&str] = &[
    "new", "default", "from", "into", "clone", "len", "is_empty", "push", "pop", "get", "get_mut",
    "insert", "remove", "iter", "iter_mut", "into_iter", "map", "unwrap", "expect", "as_ref",
    "as_mut", "to_string", "to_owned", "fmt", "eq", "cmp", "hash", "next", "drop", "deref", "write",
    "read", "contains", "extend", "collect", "and_then", "ok", "err", "ok_or", "unwrap_or", "filter",
    "with_capacity", "as_str", "as_slice", "parse", "join", "split", "trim", "first", "last",
    "build", "run", "call", "execute", "query", "open", "close", "start", "stop", "set", "send",
    "recv", "lock", "load", "store", "flush", "finish", "apply", "init", "test", "main", "value",
    "name", "kind", "id", "key", "keys", "values", "entry", "clear", "sort", "sort_by", "find",
    "any", "all", "count", "sum", "max", "min", "take", "skip", "rev", "zip", "chain", "copied",
    "cloned", "format", "print", "log", "debug", "info", "warn", "error", "assert", "check",
];

pub fn index_repo(repo: &Path, db_path: &str, opts: &IndexOptions) -> Result<IndexSummary> {
    if opts.fresh && db_path.ends_with(".rl") {
        return rebuild::rebuild(repo,db_path,opts,false);
    }
    build(repo,db_path,opts,None,false)
}

/// Refresh topology and derive Git lessons before publishing the new bundle.
pub fn initialize(repo: &Path, path: &str, max_commits: usize) -> Result<IndexSummary> {
    anyhow::ensure!(path.ends_with(".rl"), "Use a .rl bundle for init");
    rebuild::rebuild(repo,path,&IndexOptions { max_commits, fresh:true },true)
}

fn build(repo: &Path, db_path: &str, opts: &IndexOptions, previous: Option<Connection>, mine: bool) -> Result<IndexSummary> {
    let t0 = Instant::now();
    let repo = repo.canonicalize().with_context(|| format!("repo path {}", repo.display()))?;
    let paths = walk(&repo);
    eprintln!("[index] {} source files under {}", paths.len(), repo.display());
    let crates = cargo_crates(&repo, &paths);

    // ---- parse (parallel, deterministic output order)
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
    let chunk = paths.len().div_ceil(threads).max(1);
    let mut recs: Vec<FileRec> = std::thread::scope(|sc| {
        let handles: Vec<_> = paths
            .chunks(chunk)
            .map(|ch| {
                let repo = &repo;
                let crates = &crates;
                sc.spawn(move || {
                    ch.iter()
                        .filter_map(|p| {
                            let src = std::fs::read_to_string(repo.join(p)).ok()?;
                            let language = parse::language_of(p)?;
                            let krate = crate_dir_of(p, crates)
                                .map(|(_, n)| n.clone())
                                .unwrap_or_else(|| p.split('/').next().unwrap_or("").to_string());
                            Some(FileRec { path: p.clone(), language, loc: src.lines().count(), krate, parsed: parse::parse(p, &src) })
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        handles.into_iter().flat_map(|h| h.join().expect("parser thread")).collect()
    });
    recs.sort_by(|a, b| a.path.cmp(&b.path));
    let file_set: HashSet<String> = recs.iter().map(|r| r.path.clone()).collect();
    let mut summary = IndexSummary {
        syn_parsed: recs.iter().filter(|r| r.parsed.parser == "syn").count(),
        regex_parsed: recs.iter().filter(|r| r.parsed.parser == "regex").count(),
        ..Default::default()
    };

    // ---- imports
    let go_mods = go_modules(&repo, &paths);
    let resolver = Resolver::new(&file_set, &crates, &recs, go_mods);
    let mut imports: BTreeSet<(String, String)> = BTreeSet::new();
    // Rust module tree: child file → [(declaring file, declared under #[cfg(test)])]
    let mut mod_parents: BTreeMap<String, Vec<(String, bool)>> = BTreeMap::new();
    for r in &recs {
        for imp in &r.parsed.imports {
            let decl_test = match imp {
                ImportRef::RustMod(_) => Some(false),
                ImportRef::RustModAt { cfg_test, .. } => Some(*cfg_test),
                _ => None,
            };
            for t in resolver.resolve(&r.path, imp) {
                if let Some(cfg_test) = decl_test {
                    mod_parents.entry(t.clone()).or_default().push((r.path.clone(), cfg_test));
                }
                imports.insert((r.path.clone(), t));
            }
        }
    }
    let test_files = test_files(&recs, &mod_parents);
    let mut imports_of: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (a, b) in &imports {
        imports_of.entry(a.as_str()).or_default().insert(b.as_str());
    }

    // ---- symbols
    struct SymRef<'a> {
        id: String,
        file: &'a str,
        container: Option<&'a str>,
    }
    let mut syms: Vec<SymRef> = Vec::new();
    let mut sym_ids: Vec<Vec<usize>> = Vec::with_capacity(recs.len()); // per-file local → global
    let mut by_name: HashMap<&str, Vec<usize>> = HashMap::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    for r in &recs {
        let mut local = Vec::with_capacity(r.parsed.symbols.len());
        for sd in &r.parsed.symbols {
            let mut id = format!("{}::{}::{}", r.path, sd.name, sd.line);
            if !seen_ids.insert(id.clone()) {
                id = format!("{id}#{}", local.len());
                seen_ids.insert(id.clone());
            }
            let g = syms.len();
            by_name.entry(sd.name.as_str()).or_default().push(g);
            syms.push(SymRef { id, file: &r.path, container: sd.container.as_deref() });
            local.push(g);
        }
        sym_ids.push(local);
    }

    // ---- calls
    let mut calls: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (fi, r) in recs.iter().enumerate() {
        let imported = imports_of.get(r.path.as_str());
        for c in &r.parsed.calls {
            let Some(&caller) = sym_ids[fi].get(c.caller) else { continue };
            let Some(cands) = by_name.get(c.name.as_str()) else { continue };
            // Go/Java: files of the same package see each other without imports
            let same_pkg = matches!(r.language, "go" | "java");
            let rdir = dir_of(&r.path);
            let generic = GENERIC_NAMES.contains(&c.name.as_str());
            let same_file: Vec<usize> = cands.iter().copied().filter(|&g| syms[g].file == r.path).collect();
            let pick = if let Some(q) = &c.qualifier {
                let m: Vec<usize> = cands.iter().copied().filter(|&g| syms[g].container == Some(q.as_str())).collect();
                if m.len() == 1 { Some(m[0]) } else { None }
            } else {
                None
            }
            .or_else(|| if same_file.len() == 1 { Some(same_file[0]) } else { None })
            .or_else(|| {
                if generic {
                    return None;
                }
                let via_import: Vec<usize> = cands
                    .iter()
                    .copied()
                    .filter(|&g| {
                        let f = syms[g].file;
                        imported.map(|s| s.contains(f)).unwrap_or(false)
                            || (same_pkg && dir_of(f) == rdir && parse::language_of(f) == Some(r.language))
                    })
                    .collect();
                if via_import.len() == 1 {
                    Some(via_import[0])
                } else if cands.len() == 1 {
                    Some(cands[0])
                } else {
                    None
                }
            });
            if let Some(callee) = pick {
                if callee != caller {
                    calls.insert((caller, callee));
                }
            }
        }
    }

    // ---- git history
    let hist = git::read_history(&repo, opts.max_commits, &file_set)?;
    summary.parse_ms = t0.elapsed().as_millis();
    eprintln!(
        "[index] parsed {} files ({} syn / {} regex), {} symbols, {} imports, {} calls, {} commits, {} co-change pairs in {} ms",
        recs.len(), summary.syn_parsed, summary.regex_parsed, syms.len(), imports.len(), calls.len(), hist.commits.len(), hist.co_changes.len(), summary.parse_ms
    );

    // ---- write
    let tw = Instant::now();
    if opts.fresh && Path::new(db_path).exists() {
        anyhow::bail!("Use a .rl bundle for a memory-preserving refresh");
    }
    if let Some(parent) = Path::new(db_path).parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }
    let database = db::open(db_path)?;
    let mut conn = database.connect()?;
    db::init_schema(&mut conn)?;

    let iso = |t: i64| db::iso_from_unix(t, 0);
    let file_rows: Vec<Value> = recs
        .iter()
        .map(|r| {
            map(vec![
                ("path", s(&r.path)),
                ("language", s(r.language)),
                ("loc", i(r.loc as i64)),
                ("crate", s(&r.krate)),
                ("is_test", Value::Bool(test_files.contains(r.path.as_str()))),
                ("churn", i(*hist.churn.get(&r.path).unwrap_or(&0) as i64)),
                ("lm", hist.last_modified.get(&r.path).map(|t| s(iso(*t))).unwrap_or(Value::Null)),
            ])
        })
        .collect();
    write_batches(&mut conn, "UNWIND $rows AS r CREATE (:File {path: r.path, language: r.language, loc: r.loc, crate: r.crate, is_test: r.is_test, churn_count: r.churn, last_modified: CASE WHEN r.lm IS NULL THEN null ELSE datetime(r.lm) END})", file_rows)?;

    let mut sym_rows = Vec::with_capacity(syms.len());
    for (fi, r) in recs.iter().enumerate() {
        for (li, sd) in r.parsed.symbols.iter().enumerate() {
            let g = sym_ids[fi][li];
            let text = format!(
                "{} {} {} {} {} {}",
                sd.kind,
                sd.name,
                sd.container.as_deref().unwrap_or(""),
                sd.signature,
                sd.doc,
                r.path.rsplit('/').take(3).collect::<Vec<_>>().join(" ")
            );
            sym_rows.push(map(vec![
                ("id", s(&syms[g].id)),
                ("name", s(&sd.name)),
                ("kind", s(sd.kind)),
                ("file", s(&r.path)),
                ("line", i(sd.line as i64)),
                ("sig", s(&sd.signature)),
                ("container", sd.container.as_ref().map(s).unwrap_or(Value::Null)),
                ("emb", floats(&embed::embed(&text))),
            ]));
        }
    }
    write_batches(&mut conn, "UNWIND $rows AS r MATCH (f:File {path: r.file}) CREATE (f)-[:CONTAINS]->(:Symbol {id: r.id, name: r.name, kind: r.kind, file_path: r.file, line: r.line, signature: r.sig, container: r.container, embedding: vector(r.emb, 256, FLOAT32)})", sym_rows)?;

    let imp_rows: Vec<Value> = imports.iter().map(|(a, b)| map(vec![("a", s(a)), ("b", s(b))])).collect();
    write_batches(&mut conn, "UNWIND $rows AS r MATCH (a:File {path: r.a}) MATCH (b:File {path: r.b}) CREATE (a)-[:IMPORTS]->(b)", imp_rows)?;

    let call_rows: Vec<Value> = calls.iter().map(|(a, b)| map(vec![("a", s(&syms[*a].id)), ("b", s(&syms[*b].id))])).collect();
    write_batches(&mut conn, "UNWIND $rows AS r MATCH (a:Symbol {id: r.a}) MATCH (b:Symbol {id: r.b}) CREATE (a)-[:CALLS]->(b)", call_rows)?;

    let authors: BTreeSet<&str> = hist.commits.iter().map(|c| c.author.as_str()).collect();
    write_batches(&mut conn, "UNWIND $rows AS r CREATE (:Author {name: r})", authors.iter().map(s).collect())?;
    let commit_rows: Vec<Value> = hist
        .commits
        .iter()
        .map(|c| map(vec![("sha", s(&c.sha)), ("msg", s(&c.message)), ("ts", s(iso(c.timestamp))), ("author", s(&c.author))]))
        .collect();
    write_batches(&mut conn, "UNWIND $rows AS r MATCH (a:Author {name: r.author}) CREATE (a)-[:AUTHORED]->(:Commit {sha: r.sha, message: r.msg, timestamp: datetime(r.ts)})", commit_rows)?;
    let mod_rows: Vec<Value> = hist
        .commits
        .iter()
        .flat_map(|c| c.files.iter().map(move |f| map(vec![("sha", s(&c.sha)), ("f", s(f))])))
        .collect();
    summary.modified = mod_rows.len();
    write_batches(&mut conn, "UNWIND $rows AS r MATCH (c:Commit {sha: r.sha}) MATCH (f:File {path: r.f}) CREATE (c)-[:MODIFIED]->(f)", mod_rows)?;
    let co_rows: Vec<Value> = hist
        .co_changes
        .iter()
        .map(|c| map(vec![("a", s(&c.a)), ("b", s(&c.b)), ("n", i(c.count as i64)), ("c", db::f(c.confidence))]))
        .collect();
    write_batches(&mut conn, "UNWIND $rows AS r MATCH (a:File {path: r.a}) MATCH (b:File {path: r.b}) CREATE (a)-[:CO_CHANGED_WITH {count: r.n, confidence: r.c}]->(b)", co_rows)?;

    // precomputed degree features for fast risk ranking
    conn.begin()?;
    conn.query(
        "MATCH (f:File) SET f.fan_in = COUNT { (f)<-[:IMPORTS]-(:File) }, \
         f.call_in = COUNT { (f)-[:CONTAINS]->(:Symbol)<-[:CALLS]-(:Symbol)<-[:CONTAINS]-(o:File) WHERE o <> f }, \
         f.symbols = COUNT { (f)-[:CONTAINS]->(:Symbol) }",
    )?;
    conn.commit()?;

    if let Some(old) = previous {
        summary.restored_lessons = rebuild::restore(old,&mut conn)?;
    }
    if mine && !recs.is_empty() && !hist.commits.is_empty() {
        let options = crate::mine::MineOptions { max_commits:opts.max_commits,..Default::default() };
        let report = crate::mine::mine(&mut conn,&repo,&options)?;
        summary.mined_lessons = report["written"].as_u64().unwrap_or_default() as usize;
    }
    let st = db::stats(&mut conn)?;
    summary.nodes = st["nodes"].as_i64().unwrap_or(0);
    summary.edges = st["edges"].as_i64().unwrap_or(0);
    drop(conn);
    database.checkpoint()?;
    drop(database);
    if db_path.ends_with(".rl") {
        db::compact(db_path)?;
    }
    summary.write_ms = tw.elapsed().as_millis();
    summary.files = recs.len();
    summary.symbols = syms.len();
    summary.imports = imports.len();
    summary.calls = calls.len();
    summary.commits = hist.commits.len();
    summary.authors = authors.len();
    summary.co_changed = hist.co_changes.len();
    summary.file_bytes = file_size(db_path);
    summary.elapsed_ms = t0.elapsed().as_millis();
    Ok(summary)
}

/// Test files: path/name conventions, plus Rust files reachable only through
/// `#[cfg(test)] mod …;` declarations (directly or via other test modules).
fn test_files<'a>(recs: &'a [FileRec], mod_parents: &BTreeMap<String, Vec<(String, bool)>>) -> HashSet<&'a str> {
    let mut out: HashSet<&str> = recs.iter().filter(|r| is_test_path(&r.path)).map(|r| r.path.as_str()).collect();
    loop {
        let mut changed = false;
        for r in recs {
            if out.contains(r.path.as_str()) {
                continue;
            }
            if let Some(parents) = mod_parents.get(&r.path) {
                if parents.iter().all(|(p, cfg_test)| *cfg_test || out.contains(p.as_str())) {
                    out.insert(r.path.as_str());
                    changed = true;
                }
            }
        }
        if !changed {
            return out;
        }
    }
}

pub fn file_size(p: &str) -> u64 {
    let path = PathBuf::from(p);
    if path.is_dir() {
        walkdir::WalkDir::new(&path).into_iter().flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()
    } else {
        std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0)
    }
}

/// UNWIND-batched writes, one explicit Relate transaction per batch.
pub fn write_batches(conn: &mut Connection, cypher: &str, rows: Vec<Value>) -> Result<()> {
    for chunk in rows.chunks(BATCH) {
        conn.begin()?;
        let res = conn.query_with_params(cypher, params(vec![("rows", list(chunk.to_vec()))]));
        match res {
            Ok(_) => {
                conn.commit()?;
            }
            Err(e) => {
                let _ = conn.rollback();
                return Err(anyhow::Error::new(e).context(format!("batch write failed: {cypher}")));
            }
        }
    }
    Ok(())
}
