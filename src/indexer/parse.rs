//! Source parsing: `syn` (100% Rust-native AST) for Rust files, with a
//! regex fallback for files `syn` cannot parse; robust regex extraction for
//! Python, TypeScript/JavaScript, Go and Java.
//!
//! Symbol kinds stay within the shared vocabulary
//! (`fn | method | struct | enum | trait | class`): Go/Java interfaces are
//! reported as `trait`, Java records and annotation types as `class`/`trait`.

use std::sync::OnceLock;

use regex::Regex;
use syn::visit::{self, Visit};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolDef {
    pub name: String,
    /// fn | method | struct | enum | trait | class | type
    pub kind: &'static str,
    pub line: usize,
    pub signature: String,
    pub doc: String,
    /// `impl` target / class name for methods
    pub container: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportRef {
    /// `use a::b::c` flattened to segments
    RustUse(Vec<String>),
    /// `mod foo;` (out-of-line module declaration)
    RustMod(String),
    /// Out-of-line `mod` carrying a `#[path = ".."]` and/or `#[cfg(test)]`
    /// attribute. `path` is relative to the declaring file's directory.
    RustModAt { name: String, path: Option<String>, cfg_test: bool },
    /// Python `from ..a.b import c` → (leading dots, module path)
    Py(usize, String),
    /// JS/TS module specifier (`./x`, `../y/z`)
    Js(String),
    /// Go import path (`example.com/mod/pkg`)
    Go(String),
    /// Java import (`a.b.C`, `a.b.*`, static `a.b.C.member`)
    Java(String),
    /// A fully qualified Rust path used inline without a `use`
    /// (`krate::m::f()`, `crate::a::T`, `super::x::Y` in expressions, types
    /// or macro bodies). Resolved like a `use`, but only when its first
    /// segment names a crate or module, so `Type::new()` / `Enum::A` are
    /// dropped.
    RustPath(Vec<String>),
}

/// A Rust `pub use` (any non-private visibility): the item path, the name it
/// is exported under when renamed, and whether it is a glob (`path::*`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReExport {
    pub path: Vec<String>,
    pub alias: Option<String>,
    pub glob: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallRef {
    /// index into `ParsedFile::symbols` of the enclosing definition
    pub caller: usize,
    pub name: String,
    /// `Type` in `Type::name(..)` when present
    pub qualifier: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct ParsedFile {
    pub symbols: Vec<SymbolDef>,
    pub imports: Vec<ImportRef>,
    pub calls: Vec<CallRef>,
    pub parser: &'static str,
    /// Rust `pub use` re-exports (used to follow `use krate::{Item}` to the
    /// file that actually defines `Item`).
    pub reexports: Vec<ReExport>,
    /// Private module-level `use` bindings: invisible to other crates but
    /// visible to descendant modules (`use super::{Name}` where the parent
    /// only does `use field::Name;`), so the re-export follower uses them
    /// after `reexports`.
    pub uses: Vec<ReExport>,
    /// Module-level item names that are not graph symbols (Rust `const`,
    /// `static`, `type`, `union`, `macro_rules!`): consulted only when
    /// resolving re-exports.
    pub items: Vec<String>,
}

pub fn language_of(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?;
    Some(match ext {
        "rs" => "rust",
        "py" => "python",
        "ts" | "tsx" => "typescript",
        "js" | "mjs" | "cjs" => "javascript",
        "go" => "go",
        "java" => "java",
        _ => return None,
    })
}

pub fn parse(path: &str, src: &str) -> ParsedFile {
    match language_of(path) {
        Some("rust") => parse_rust(src).unwrap_or_else(|| parse_rust_regex(src)),
        Some("python") => parse_python(src),
        Some("typescript") | Some("javascript") => parse_js(src),
        Some("go") => parse_go(src),
        Some("java") => parse_java(src),
        _ => ParsedFile::default(),
    }
}

fn sig_line(lines: &[&str], line: usize) -> String {
    let raw = lines.get(line.saturating_sub(1)).copied().unwrap_or("").trim();
    let mut s = raw.trim_end_matches('{').trim().to_string();
    if s.len() > 160 {
        let mut cut = 160;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
        s.push('…');
    }
    s
}

// ------------------------------------------------------------------ Rust/syn

fn doc_of(attrs: &[syn::Attribute]) -> String {
    let mut out = String::new();
    for a in attrs {
        if a.path().is_ident("doc") {
            if let syn::Meta::NameValue(nv) = &a.meta {
                if let syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) = &nv.value {
                    out.push_str(s.value().trim());
                    out.push(' ');
                }
            }
        }
        if out.len() > 240 {
            break;
        }
    }
    let mut s = out.trim().to_string();
    if s.len() > 240 {
        let mut cut = 240;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    s
}

fn is_cfg_test(attrs: &[syn::Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("cfg")
            && a.meta
                .require_list()
                .map(|l| l.tokens.to_string().split_whitespace().any(|t| t == "test"))
                .unwrap_or(false)
    })
}

fn type_name(ty: &syn::Type) -> Option<String> {
    match ty {
        syn::Type::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        syn::Type::Reference(r) => type_name(&r.elem),
        _ => None,
    }
}

struct RustVisitor<'a> {
    lines: Vec<&'a str>,
    out: ParsedFile,
    current: Option<usize>,
    impl_stack: Vec<Option<String>>,
    /// distinct qualified paths seen in expressions / types / macro bodies
    paths: std::collections::BTreeSet<Vec<String>>,
    /// names bound by `use` (last segment or `as` alias) → full use path,
    /// so `use krate::m; m::f()` expands to `krate::m::f`
    use_bindings: std::collections::HashMap<String, Vec<String>>,
    /// inside a `#[cfg(test)]` fn / impl: inline paths there are test-only
    in_test: bool,
}

impl<'a> RustVisitor<'a> {
    fn push(&mut self, name: String, kind: &'static str, span: proc_macro2::Span, attrs: &[syn::Attribute], container: Option<String>) -> usize {
        let line = span.start().line.max(1);
        self.out.symbols.push(SymbolDef {
            name,
            kind,
            line,
            signature: sig_line(&self.lines, line),
            doc: doc_of(attrs),
            container,
        });
        self.out.symbols.len() - 1
    }

    fn with_current<F: FnOnce(&mut Self)>(&mut self, idx: usize, f: F) {
        let prev = self.current.replace(idx);
        f(self);
        self.current = prev;
    }

    fn at_module_level(&self) -> bool {
        self.current.is_none() && self.impl_stack.is_empty()
    }

    fn item(&mut self, ident: &syn::Ident) {
        if self.at_module_level() {
            self.out.items.push(ident.to_string());
        }
    }
}

/// `#[path = "x.rs"]` on a module declaration.
fn path_attr(attrs: &[syn::Attribute]) -> Option<String> {
    attrs.iter().find_map(|a| {
        if !a.path().is_ident("path") {
            return None;
        }
        match &a.meta {
            syn::Meta::NameValue(nv) => match &nv.value {
                syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => Some(s.value()),
                _ => None,
            },
            _ => None,
        }
    })
}

fn flatten_reexport(tree: &syn::UseTree, prefix: &mut Vec<String>, out: &mut Vec<ReExport>) {
    match tree {
        syn::UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            flatten_reexport(&p.tree, prefix, out);
            prefix.pop();
        }
        syn::UseTree::Name(n) => {
            let mut path = prefix.clone();
            if n.ident != "self" {
                path.push(n.ident.to_string());
            }
            if !path.is_empty() {
                out.push(ReExport { path, alias: None, glob: false });
            }
        }
        syn::UseTree::Rename(r) => {
            let mut path = prefix.clone();
            if r.ident != "self" {
                path.push(r.ident.to_string());
            }
            if !path.is_empty() && r.rename != "_" {
                out.push(ReExport { path, alias: Some(r.rename.to_string()), glob: false });
            }
        }
        syn::UseTree::Glob(_) => {
            if !prefix.is_empty() {
                out.push(ReExport { path: prefix.clone(), alias: None, glob: true });
            }
        }
        syn::UseTree::Group(g) => {
            for t in &g.items {
                flatten_reexport(t, prefix, out);
            }
        }
    }
}

fn flatten_use(tree: &syn::UseTree, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    match tree {
        syn::UseTree::Path(p) => {
            prefix.push(p.ident.to_string());
            flatten_use(&p.tree, prefix, out);
            prefix.pop();
        }
        syn::UseTree::Name(n) => {
            let mut v = prefix.clone();
            if n.ident != "self" {
                v.push(n.ident.to_string());
            }
            out.push(v);
        }
        syn::UseTree::Rename(r) => {
            let mut v = prefix.clone();
            v.push(r.ident.to_string());
            out.push(v);
        }
        syn::UseTree::Glob(_) => out.push(prefix.clone()),
        syn::UseTree::Group(g) => {
            for t in &g.items {
                flatten_use(t, prefix, out);
            }
        }
    }
}

impl<'a, 'ast> Visit<'ast> for RustVisitor<'a> {
    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        let idx = self.push(i.sig.ident.to_string(), "fn", i.sig.ident.span(), &i.attrs, None);
        let was = self.in_test;
        self.in_test |= is_cfg_test(&i.attrs);
        self.with_current(idx, |v| visit::visit_item_fn(v, i));
        self.in_test = was;
    }

    fn visit_item_struct(&mut self, i: &'ast syn::ItemStruct) {
        self.push(i.ident.to_string(), "struct", i.ident.span(), &i.attrs, None);
        visit::visit_item_struct(self, i);
    }

    fn visit_item_enum(&mut self, i: &'ast syn::ItemEnum) {
        self.push(i.ident.to_string(), "enum", i.ident.span(), &i.attrs, None);
        visit::visit_item_enum(self, i);
    }

    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        let idx = self.push(i.ident.to_string(), "trait", i.ident.span(), &i.attrs, None);
        self.impl_stack.push(Some(i.ident.to_string()));
        self.with_current(idx, |v| visit::visit_item_trait(v, i));
        self.impl_stack.pop();
    }

    fn visit_trait_item_fn(&mut self, i: &'ast syn::TraitItemFn) {
        let container = self.impl_stack.last().cloned().flatten();
        let idx = self.push(i.sig.ident.to_string(), "method", i.sig.ident.span(), &i.attrs, container);
        self.with_current(idx, |v| visit::visit_trait_item_fn(v, i));
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        self.impl_stack.push(type_name(&i.self_ty));
        let was = self.in_test;
        self.in_test |= is_cfg_test(&i.attrs);
        visit::visit_item_impl(self, i);
        self.in_test = was;
        self.impl_stack.pop();
    }

    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        let container = self.impl_stack.last().cloned().flatten();
        let idx = self.push(i.sig.ident.to_string(), "method", i.sig.ident.span(), &i.attrs, container);
        self.with_current(idx, |v| visit::visit_impl_item_fn(v, i));
    }

    fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
        let cfg_test = is_cfg_test(&i.attrs);
        if i.content.is_some() && !cfg_test {
            // inline `mod name { .. }`: `use this::name::X` stops here
            self.item(&i.ident);
        }
        if i.content.is_none() {
            let path = path_attr(&i.attrs);
            let name = i.ident.to_string();
            if cfg_test || path.is_some() {
                self.out.imports.push(ImportRef::RustModAt { name, path, cfg_test });
            } else {
                self.out.imports.push(ImportRef::RustMod(name));
            }
        }
        if cfg_test {
            return; // inline unit-test bodies are noise for topology
        }
        visit::visit_item_mod(self, i);
    }

    fn visit_item_use(&mut self, i: &'ast syn::ItemUse) {
        let mut paths = Vec::new();
        flatten_use(&i.tree, &mut Vec::new(), &mut paths);
        for p in paths {
            if !p.is_empty() {
                self.out.imports.push(ImportRef::RustUse(p));
            }
        }
        let mut bound = Vec::new();
        flatten_reexport(&i.tree, &mut Vec::new(), &mut bound);
        for b in bound.iter().filter(|b| !b.glob) {
            if let Some(name) = b.alias.clone().or_else(|| b.path.last().cloned()) {
                self.use_bindings.entry(name).or_insert_with(|| b.path.clone());
            }
        }
        if self.at_module_level() {
            if matches!(i.vis, syn::Visibility::Inherited) {
                self.out.uses.extend(bound);
            } else {
                self.out.reexports.extend(bound);
            }
        }
    }

    fn visit_item_const(&mut self, i: &'ast syn::ItemConst) {
        self.item(&i.ident);
        visit::visit_item_const(self, i);
    }

    fn visit_item_static(&mut self, i: &'ast syn::ItemStatic) {
        self.item(&i.ident);
        visit::visit_item_static(self, i);
    }

    fn visit_item_type(&mut self, i: &'ast syn::ItemType) {
        self.item(&i.ident);
        visit::visit_item_type(self, i);
    }

    fn visit_item_union(&mut self, i: &'ast syn::ItemUnion) {
        self.item(&i.ident);
        visit::visit_item_union(self, i);
    }

    fn visit_item_macro(&mut self, i: &'ast syn::ItemMacro) {
        if let Some(id) = &i.ident {
            self.item(id);
        }
        visit::visit_item_macro(self, i);
    }

    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        if let (Some(caller), syn::Expr::Path(p)) = (self.current, &*e.func) {
            let segs = &p.path.segments;
            if let Some(last) = segs.last() {
                let qualifier = if segs.len() >= 2 { Some(segs[segs.len() - 2].ident.to_string()) } else { None };
                self.out.calls.push(CallRef { caller, name: last.ident.to_string(), qualifier });
            }
        }
        visit::visit_expr_call(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
        if let Some(caller) = self.current {
            self.out.calls.push(CallRef { caller, name: e.method.to_string(), qualifier: None });
        }
        visit::visit_expr_method_call(self, e);
    }

    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        // Calls inside common expression macros (format!, assert!, vec!...)
        // are invisible to syn; recover `ident(` tokens heuristically.
        let toks: Vec<proc_macro2::TokenTree> = m.tokens.clone().into_iter().collect();
        if let Some(caller) = self.current {
            collect_macro_calls(&toks, caller, &mut self.out.calls);
        }
        self.visit_path(&m.path);
        if !self.in_test {
            collect_macro_paths(&toks, &mut self.paths);
        }
    }

    fn visit_path(&mut self, p: &'ast syn::Path) {
        if p.segments.len() >= 2 && !self.in_test {
            let segs: Vec<String> = p.segments.iter().map(|s| s.ident.to_string()).collect();
            if is_module_like(&segs[0]) {
                self.paths.insert(segs);
            }
        }
        visit::visit_path(self, p);
    }
}

/// First segment of a qualified path that may name a crate or module:
/// `crate`/`self`/`super` or a lower-case identifier (types, enums and
/// `Self` are CamelCase and never resolve to files).
fn is_module_like(first: &str) -> bool {
    matches!(first, "crate" | "self" | "super")
        || first.starts_with(|c: char| c.is_ascii_lowercase() || c == '_') && !matches!(first, "std" | "core" | "alloc")
}

/// Prefix inline paths whose head is a `use`-bound name with that `use`'s
/// path (`use relate_model::wire; wire::plan_keys::X` →
/// `relate_model::wire::plan_keys::X`).
fn expand_paths(
    paths: std::collections::BTreeSet<Vec<String>>,
    bindings: &std::collections::HashMap<String, Vec<String>>,
) -> std::collections::BTreeSet<Vec<String>> {
    paths
        .into_iter()
        .map(|p| match bindings.get(&p[0]) {
            Some(full) if !matches!(p[0].as_str(), "crate" | "self" | "super") => {
                let mut v = full.clone();
                v.extend(p[1..].iter().cloned());
                v
            }
            _ => p,
        })
        .collect()
}

/// `a :: b :: c` token runs inside macro bodies (`format!("{}", m::X)`,
/// `assert_eq!(krate::f(), ..)`).
fn collect_macro_paths(toks: &[proc_macro2::TokenTree], out: &mut std::collections::BTreeSet<Vec<String>>) {
    use proc_macro2::TokenTree;
    let mut i = 0;
    while i < toks.len() {
        if let TokenTree::Group(g) = &toks[i] {
            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
            collect_macro_paths(&inner, out);
            i += 1;
            continue;
        }
        let TokenTree::Ident(id) = &toks[i] else {
            i += 1;
            continue;
        };
        // a path does not start right after `::`, `.` (field/method) or `$`
        let preceded = i > 0 && matches!(&toks[i - 1], TokenTree::Punct(p) if matches!(p.as_char(), ':' | '.' | '$'));
        let mut segs = vec![id.to_string()];
        let mut j = i + 1;
        while let (Some(TokenTree::Punct(a)), Some(TokenTree::Punct(b)), Some(TokenTree::Ident(n))) = (toks.get(j), toks.get(j + 1), toks.get(j + 2)) {
            if a.as_char() == ':' && b.as_char() == ':' {
                segs.push(n.to_string());
                j += 3;
            } else {
                break;
            }
        }
        if !preceded && segs.len() >= 2 && is_module_like(&segs[0]) {
            out.insert(segs);
        }
        i = j;
    }
}

fn collect_macro_calls(toks: &[proc_macro2::TokenTree], caller: usize, out: &mut Vec<CallRef>) {
    use proc_macro2::{Delimiter, TokenTree};
    for (i, t) in toks.iter().enumerate() {
        match t {
            TokenTree::Ident(id) => {
                if let Some(TokenTree::Group(g)) = toks.get(i + 1) {
                    if g.delimiter() == Delimiter::Parenthesis {
                        let name = id.to_string();
                        if !RUST_KEYWORDS.contains(&name.as_str()) {
                            out.push(CallRef { caller, name, qualifier: None });
                        }
                    }
                }
            }
            TokenTree::Group(g) => {
                let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                collect_macro_calls(&inner, caller, out);
            }
            _ => {}
        }
    }
}

const RUST_KEYWORDS: &[&str] = &[
    "if", "while", "for", "match", "return", "Some", "Ok", "Err", "None", "loop", "in", "as", "move",
];

fn parse_rust(src: &str) -> Option<ParsedFile> {
    let file = syn::parse_file(src).ok()?;
    let mut v = RustVisitor {
        lines: src.lines().collect(),
        out: ParsedFile { parser: "syn", ..Default::default() },
        current: None,
        impl_stack: Vec::new(),
        paths: Default::default(),
        use_bindings: Default::default(),
        in_test: false,
    };
    v.visit_file(&file);
    let mut out = v.out;
    out.imports.extend(expand_paths(v.paths, &v.use_bindings).into_iter().map(ImportRef::RustPath));
    Some(out)
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("static regex"))
}

fn parse_rust_regex(src: &str) -> ParsedFile {
    static DEF: OnceLock<Regex> = OnceLock::new();
    static USE: OnceLock<Regex> = OnceLock::new();
    static USE_STMT: OnceLock<Regex> = OnceLock::new();
    static MOD: OnceLock<Regex> = OnceLock::new();
    static PATH_ATTR: OnceLock<Regex> = OnceLock::new();
    static CFG_TEST: OnceLock<Regex> = OnceLock::new();
    static ITEM: OnceLock<Regex> = OnceLock::new();
    let def = re(&DEF, r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:const\s+)?(fn|struct|enum|trait)\s+([A-Za-z_][A-Za-z0-9_]*)");
    let use_re = re(&USE, r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+([A-Za-z_][A-Za-z0-9_:]*)");
    let use_stmt = re(&USE_STMT, r"^\s*((?:pub(?:\([^)]*\))?\s+)?use\s+[^;]*;)");
    let mod_re = re(&MOD, r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;");
    let path_re = re(&PATH_ATTR, r#"^\s*#\[\s*path\s*=\s*"([^"]+)"\s*\]"#);
    let cfg_test_re = re(&CFG_TEST, r"^\s*#\[\s*cfg\s*\(\s*test\s*\)\s*\]");
    let item_re = re(&ITEM, r"^(?:pub(?:\([^)]*\))?\s+)?(?:const|static(?:\s+mut)?|type|union)\s+([A-Za-z_][A-Za-z0-9_]*)|^macro_rules!\s*([A-Za-z_][A-Za-z0-9_]*)");
    let lines: Vec<&str> = src.lines().collect();
    let mut out = ParsedFile { parser: "regex", ..Default::default() };
    let mut pending_path: Option<String> = None;
    let mut pending_test = false;
    for (n, full) in lines.iter().enumerate() {
        // peel leading outer attributes, remembering `#[path]` / `#[cfg(test)]`
        let mut l: &str = full;
        while l.trim_start().starts_with("#[") {
            let a = l.trim_start();
            let Some(end) = a.find(']') else { break };
            let attr = &a[..=end];
            if let Some(c) = path_re.captures(attr) {
                pending_path = Some(c[1].to_string());
            }
            if cfg_test_re.is_match(attr) {
                pending_test = true;
            }
            l = &a[end + 1..];
        }
        let t = l.trim();
        if t.is_empty() || t.starts_with("//") {
            // attributes and doc comments stack up in front of the item
            continue;
        }
        if let Some(c) = def.captures(l) {
            let kind = match &c[1] {
                "fn" => "fn",
                "struct" => "struct",
                "enum" => "enum",
                _ => "trait",
            };
            out.symbols.push(SymbolDef {
                name: c[2].to_string(),
                kind,
                line: n + 1,
                signature: sig_line(&lines, n + 1),
                doc: String::new(),
                container: None,
            });
        } else if let Some(c) = use_stmt.captures(l) {
            // single-line `use` statements: let syn flatten groups/globs/renames
            match syn::parse_str::<syn::ItemUse>(&c[1]) {
                Ok(item) => {
                    let mut paths = Vec::new();
                    flatten_use(&item.tree, &mut Vec::new(), &mut paths);
                    out.imports.extend(paths.into_iter().filter(|p| !p.is_empty()).map(ImportRef::RustUse));
                    let dst = if matches!(item.vis, syn::Visibility::Inherited) { &mut out.uses } else { &mut out.reexports };
                    flatten_reexport(&item.tree, &mut Vec::new(), dst);
                }
                Err(_) => {
                    if let Some(c) = use_re.captures(l) {
                        let segs: Vec<String> = c[1].split("::").filter(|s| !s.is_empty()).map(String::from).collect();
                        out.imports.push(ImportRef::RustUse(segs));
                    }
                }
            }
        } else if let Some(c) = use_re.captures(l) {
            let segs: Vec<String> = c[1].split("::").filter(|s| !s.is_empty()).map(String::from).collect();
            out.imports.push(ImportRef::RustUse(segs));
        } else if let Some(c) = mod_re.captures(l) {
            let name = c[1].to_string();
            if pending_test || pending_path.is_some() {
                out.imports.push(ImportRef::RustModAt { name, path: pending_path.take(), cfg_test: pending_test });
            } else {
                out.imports.push(ImportRef::RustMod(name));
            }
        } else if let Some(c) = item_re.captures(l) {
            if let Some(m) = c.get(1).or_else(|| c.get(2)) {
                out.items.push(m.as_str().to_string());
            }
        }
        pending_path = None;
        pending_test = false;
    }
    regex_calls(&lines, &mut out, &[], false);
    // inline qualified paths (`krate::m::f()`), skipping comments and `use` lines
    static QPATH: OnceLock<Regex> = OnceLock::new();
    let qpath = re(&QPATH, r"[A-Za-z_][A-Za-z0-9_]*(?:::[A-Za-z_][A-Za-z0-9_]*)+");
    let mut paths = std::collections::BTreeSet::new();
    for l in &lines {
        let code = l.split("//").next().unwrap_or("");
        if use_re.is_match(code) {
            continue;
        }
        for m in qpath.find_iter(code) {
            if code[..m.start()].ends_with(':') {
                continue;
            }
            let segs: Vec<String> = m.as_str().split("::").map(String::from).collect();
            if is_module_like(&segs[0]) {
                paths.insert(segs);
            }
        }
    }
    let bindings: std::collections::HashMap<String, Vec<String>> = out
        .imports
        .iter()
        .filter_map(|i| match i {
            ImportRef::RustUse(p) => Some((p.last()?.clone(), p.clone())),
            _ => None,
        })
        .collect();
    out.imports.extend(expand_paths(paths, &bindings).into_iter().map(ImportRef::RustPath));
    out
}

/// Attribute `ident(` occurrences to the nearest preceding definition.
/// `extra_stop` adds language-specific builtins/keywords; `skip_at` skips
/// annotation lines (`@Foo(..)` in Java).
fn regex_calls(lines: &[&str], out: &mut ParsedFile, extra_stop: &[&str], skip_at: bool) {
    static CALL: OnceLock<Regex> = OnceLock::new();
    let call = re(&CALL, r"(?:([A-Za-z_][A-Za-z0-9_]*)(?:::|\.))?([A-Za-z_][A-Za-z0-9_]*)\s*\(");
    if out.symbols.is_empty() {
        return;
    }
    let mut sym = 0usize;
    for (n, l) in lines.iter().enumerate() {
        let line = n + 1;
        while sym + 1 < out.symbols.len() && out.symbols[sym + 1].line <= line {
            sym += 1;
        }
        if out.symbols[sym].line >= line {
            continue;
        }
        let t = l.trim_start();
        if t.starts_with("//") || t.starts_with('#') || t.starts_with("*") || t.starts_with("/*") || (skip_at && t.starts_with('@')) {
            continue;
        }
        for c in call.captures_iter(l) {
            let name = c[2].to_string();
            if CALL_STOP.contains(&name.as_str()) || extra_stop.contains(&name.as_str()) {
                continue;
            }
            out.calls.push(CallRef { caller: sym, name, qualifier: c.get(1).map(|m| m.as_str().to_string()) });
        }
    }
}

const CALL_STOP: &[&str] = &[
    "if", "for", "while", "switch", "catch", "return", "function", "def", "class", "print", "len",
    "range", "str", "int", "isinstance", "super", "typeof", "require", "import", "new", "Some", "Ok",
    "Err", "match", "fn", "await", "async", "lambda", "not", "and", "or", "elif", "with", "assert",
];

// ------------------------------------------------------------------ Python

fn parse_python(src: &str) -> ParsedFile {
    static DEF: OnceLock<Regex> = OnceLock::new();
    static CLASS: OnceLock<Regex> = OnceLock::new();
    static IMP: OnceLock<Regex> = OnceLock::new();
    static FROM: OnceLock<Regex> = OnceLock::new();
    let def = re(&DEF, r"^(\s*)(?:async\s+)?def\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(");
    let class = re(&CLASS, r"^(\s*)class\s+([A-Za-z_][A-Za-z0-9_]*)");
    let imp = re(&IMP, r"^\s*import\s+([A-Za-z_][A-Za-z0-9_\.]*)");
    let from = re(&FROM, r"^\s*from\s+(\.*)([A-Za-z_][A-Za-z0-9_\.]*)?\s+import");
    let lines: Vec<&str> = src.lines().collect();
    let mut out = ParsedFile { parser: "regex", ..Default::default() };
    let mut class_stack: Vec<(usize, String)> = Vec::new();
    for (n, l) in lines.iter().enumerate() {
        let indent = l.len() - l.trim_start().len();
        if !l.trim().is_empty() {
            class_stack.retain(|(ci, _)| *ci < indent);
        }
        if let Some(c) = class.captures(l) {
            out.symbols.push(SymbolDef {
                name: c[2].to_string(),
                kind: "class",
                line: n + 1,
                signature: sig_line(&lines, n + 1),
                doc: String::new(),
                container: None,
            });
            class_stack.push((c[1].len(), c[2].to_string()));
        } else if let Some(c) = def.captures(l) {
            let container = class_stack.last().map(|(_, n)| n.clone());
            out.symbols.push(SymbolDef {
                name: c[2].to_string(),
                kind: if container.is_some() { "method" } else { "fn" },
                line: n + 1,
                signature: sig_line(&lines, n + 1),
                doc: String::new(),
                container,
            });
        } else if let Some(c) = from.captures(l) {
            out.imports.push(ImportRef::Py(c[1].len(), c.get(2).map(|m| m.as_str()).unwrap_or("").to_string()));
        } else if let Some(c) = imp.captures(l) {
            out.imports.push(ImportRef::Py(0, c[1].to_string()));
        }
    }
    regex_calls(&lines, &mut out, &[], false);
    out
}

// ------------------------------------------------------------------ JS / TS

fn parse_js(src: &str) -> ParsedFile {
    static FUNC: OnceLock<Regex> = OnceLock::new();
    static CLASS: OnceLock<Regex> = OnceLock::new();
    static ARROW: OnceLock<Regex> = OnceLock::new();
    static METHOD: OnceLock<Regex> = OnceLock::new();
    static IMP: OnceLock<Regex> = OnceLock::new();
    static REQ: OnceLock<Regex> = OnceLock::new();
    let func = re(&FUNC, r"^\s*(?:export\s+)?(?:default\s+)?(?:async\s+)?function\s*\*?\s*([A-Za-z_$][A-Za-z0-9_$]*)");
    let class = re(&CLASS, r"^\s*(?:export\s+)?(?:default\s+)?(?:abstract\s+)?class\s+([A-Za-z_$][A-Za-z0-9_$]*)");
    let arrow = re(&ARROW, r"^\s*(?:export\s+)?(?:const|let|var)\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*(?::[^=]+)?=\s*(?:async\s*)?(?:\([^)]*\)|[A-Za-z_$][A-Za-z0-9_$]*)\s*(?::[^=]+)?=>");
    let method = re(&METHOD, r"^\s+(?:public\s+|private\s+|protected\s+|static\s+|async\s+|readonly\s+)*([A-Za-z_$][A-Za-z0-9_$]*)\s*\([^)]*\)\s*(?::[^{]+)?\{\s*$");
    let imp = re(&IMP, r#"(?:^|\s)(?:import|export)\s[^'"]*?from\s+['"]([^'"]+)['"]|^\s*import\s+['"]([^'"]+)['"]"#);
    let req = re(&REQ, r#"require\(\s*['"]([^'"]+)['"]\s*\)"#);
    let lines: Vec<&str> = src.lines().collect();
    let mut out = ParsedFile { parser: "regex", ..Default::default() };
    let mut current_class: Option<String> = None;
    for (n, l) in lines.iter().enumerate() {
        let sym = |name: &str, kind: &'static str, container: Option<String>| SymbolDef {
            name: name.to_string(),
            kind,
            line: n + 1,
            signature: sig_line(&lines, n + 1),
            doc: String::new(),
            container,
        };
        if !l.starts_with(' ') && !l.starts_with('\t') && !l.trim().is_empty() && !l.trim_start().starts_with('}') {
            current_class = None;
        }
        if let Some(c) = class.captures(l) {
            out.symbols.push(sym(&c[1], "class", None));
            current_class = Some(c[1].to_string());
        } else if let Some(c) = func.captures(l) {
            out.symbols.push(sym(&c[1], "fn", None));
        } else if let Some(c) = arrow.captures(l) {
            out.symbols.push(sym(&c[1], "fn", None));
        } else if let Some(c) = method.captures(l) {
            let name = &c[1];
            if !CALL_STOP.contains(&name) && current_class.is_some() {
                out.symbols.push(sym(name, "method", current_class.clone()));
            }
        }
        for c in imp.captures_iter(l) {
            if let Some(m) = c.get(1).or_else(|| c.get(2)) {
                out.imports.push(ImportRef::Js(m.as_str().to_string()));
            }
        }
        for c in req.captures_iter(l) {
            out.imports.push(ImportRef::Js(c[1].to_string()));
        }
    }
    regex_calls(&lines, &mut out, &[], false);
    out
}

// ------------------------------------------------------------------ shared C-family helpers

/// Net `{`/`}` balance of a line, ignoring string/char literals and `//`
/// comments (good enough for brace-structured Go/Java source).
fn brace_delta(line: &str) -> i32 {
    let mut d = 0;
    let mut quote: Option<char> = None;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                if c == '\\' {
                    chars.next();
                } else if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' | '`' => quote = Some(c),
                '/' if chars.peek() == Some(&'/') => break,
                '{' => d += 1,
                '}' => d -= 1,
                _ => {}
            },
        }
    }
    d
}

/// The comment block right above a declaration (`//` runs or a `/** .. */`
/// block), skipping annotation lines; whitespace-collapsed, ≤ 240 bytes.
fn leading_comment(lines: &[&str], line: usize) -> String {
    let mut i = line.saturating_sub(1); // 0-based index of the declaration
    let mut parts: Vec<String> = Vec::new();
    while i > 0 && lines[i - 1].trim_start().starts_with('@') {
        i -= 1;
    }
    if i > 0 && lines[i - 1].trim_end().ends_with("*/") {
        let mut j = i;
        while j > 0 {
            j -= 1;
            let t = lines[j].trim();
            parts.push(t.trim_start_matches("/**").trim_start_matches("/*").trim_end_matches("*/").trim_start_matches('*').trim().to_string());
            if t.starts_with("/*") {
                break;
            }
        }
    } else {
        let mut j = i;
        while j > 0 && lines[j - 1].trim_start().starts_with("//") {
            j -= 1;
            parts.push(lines[j].trim_start().trim_start_matches('/').trim().to_string());
        }
    }
    parts.reverse();
    let mut s = parts.iter().filter(|p| !p.is_empty() && !p.starts_with('@')).cloned().collect::<Vec<_>>().join(" ");
    if s.len() > 240 {
        let mut cut = 240;
        while !s.is_char_boundary(cut) {
            cut -= 1;
        }
        s.truncate(cut);
    }
    s
}

fn def_at(lines: &[&str], n: usize, name: &str, kind: &'static str, container: Option<String>) -> SymbolDef {
    SymbolDef {
        name: name.to_string(),
        kind,
        line: n + 1,
        signature: sig_line(lines, n + 1),
        doc: leading_comment(lines, n + 1),
        container,
    }
}

// ------------------------------------------------------------------ Go

const GO_STOP: &[&str] = &[
    "func", "make", "append", "cap", "panic", "recover", "delete", "copy", "close", "go", "defer",
    "select", "string", "byte", "rune", "error", "int", "int8", "int16", "int32", "int64", "uint",
    "uint8", "uint16", "uint32", "uint64", "uintptr", "float32", "float64", "bool", "complex", "real",
    "imag", "println", "interface", "struct", "map", "chan",
];

fn parse_go(src: &str) -> ParsedFile {
    static FUNC: OnceLock<Regex> = OnceLock::new();
    static RECV: OnceLock<Regex> = OnceLock::new();
    static TYPE: OnceLock<Regex> = OnceLock::new();
    static TYPE_SPEC: OnceLock<Regex> = OnceLock::new();
    static IMPORT: OnceLock<Regex> = OnceLock::new();
    static IMPORT_SPEC: OnceLock<Regex> = OnceLock::new();
    static IFACE_METHOD: OnceLock<Regex> = OnceLock::new();
    let func = re(&FUNC, r"^func\s*(?:\(([^)]*)\)\s*)?([A-Za-z_][A-Za-z0-9_]*)\s*(?:\[[^\]]*\]\s*)?\(");
    let recv = re(&RECV, r"^\s*(?:[A-Za-z_][A-Za-z0-9_]*\s+)?\*?\s*([A-Za-z_][A-Za-z0-9_]*)");
    let type_re = re(&TYPE, r"^type\s+([A-Za-z_][A-Za-z0-9_]*)(?:\s*\[[^\]]*\])?\s+(struct|interface)\b");
    let type_spec = re(&TYPE_SPEC, r"^\s+([A-Za-z_][A-Za-z0-9_]*)(?:\s*\[[^\]]*\])?\s+(struct|interface)\b");
    let import = re(&IMPORT, r#"^import\s+(?:[A-Za-z_.][A-Za-z0-9_]*\s+)?"([^"]+)""#);
    let import_spec = re(&IMPORT_SPEC, r#"^\s*(?:[A-Za-z_.][A-Za-z0-9_]*\s+)?"([^"]+)""#);
    let iface_method = re(&IFACE_METHOD, r"^\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(");
    let lines: Vec<&str> = src.lines().collect();
    let mut out = ParsedFile { parser: "regex", ..Default::default() };
    #[derive(PartialEq)]
    enum Group {
        None,
        Import,
        Type,
    }
    let mut group = Group::None;
    // (interface name, brace depth of its body) while inside `interface { .. }`
    let mut iface: Option<(String, i32)> = None;
    let mut depth = 0i32;
    let mut in_block_comment = false;
    for (n, l) in lines.iter().enumerate() {
        let t = l.trim();
        if in_block_comment {
            if t.contains("*/") {
                in_block_comment = false;
            }
            continue;
        }
        if t.starts_with("/*") && !t.contains("*/") {
            in_block_comment = true;
            continue;
        }
        let at = depth;
        depth += brace_delta(l);
        match group {
            Group::Import => {
                if t.starts_with(')') {
                    group = Group::None;
                } else if let Some(c) = import_spec.captures(l) {
                    out.imports.push(ImportRef::Go(c[1].to_string()));
                }
                continue;
            }
            Group::Type if at == 0 && t.starts_with(')') => {
                group = Group::None;
                continue;
            }
            _ => {}
        }
        if let Some((name, d)) = &iface {
            if at < *d {
                iface = None;
            } else if at == *d {
                if let Some(c) = iface_method.captures(l) {
                    out.symbols.push(def_at(&lines, n, &c[1], "method", Some(name.clone())));
                }
                continue;
            }
        }
        if at == 0 && t.starts_with("import") {
            if let Some(c) = import.captures(l) {
                out.imports.push(ImportRef::Go(c[1].to_string()));
            } else if t.trim_start_matches("import").trim_start().starts_with('(') {
                group = Group::Import;
                // `import ( "a" )` on one line
                if let Some(inner) = t.split_once('(').map(|x| x.1) {
                    for spec in inner.trim_end_matches(')').split(';') {
                        if let Some(c) = import_spec.captures(spec) {
                            out.imports.push(ImportRef::Go(c[1].to_string()));
                        }
                    }
                    if inner.contains(')') {
                        group = Group::None;
                    }
                }
            }
            continue;
        }
        if at == 0 && (t == "type (" || t.starts_with("type (")) {
            group = Group::Type;
            continue;
        }
        let type_cap = if group == Group::Type && at == 0 { type_spec.captures(l) } else if at == 0 { type_re.captures(l) } else { None };
        if let Some(c) = type_cap {
            let is_iface = &c[2] == "interface";
            out.symbols.push(def_at(&lines, n, &c[1], if is_iface { "trait" } else { "struct" }, None));
            if is_iface && depth > at {
                iface = Some((c[1].to_string(), at + 1));
            }
            continue;
        }
        if at == 0 {
            if let Some(c) = func.captures(l) {
                let container = c.get(1).and_then(|r| recv.captures(r.as_str())).map(|rc| rc[1].to_string());
                let kind = if container.is_some() { "method" } else { "fn" };
                out.symbols.push(def_at(&lines, n, &c[2], kind, container));
            }
        }
    }
    regex_calls(&lines, &mut out, GO_STOP, false);
    out
}

// ------------------------------------------------------------------ Java

const JAVA_STOP: &[&str] = &["this", "synchronized", "else", "throw", "try", "finally", "case", "instanceof", "yield"];
const JAVA_NOT_TYPES: &[&str] = &["return", "new", "throw", "else", "case", "yield", "await", "package", "import", "assert", "goto"];

fn parse_java(src: &str) -> ParsedFile {
    static CLASS: OnceLock<Regex> = OnceLock::new();
    static METHOD: OnceLock<Regex> = OnceLock::new();
    static IMPORT: OnceLock<Regex> = OnceLock::new();
    let class = re(&CLASS, r"^\s*(?:@[A-Za-z_][\w.]*(?:\([^)]*\))?\s+)*(?:(?:public|protected|private|static|final|abstract|sealed|non-sealed|strictfp)\s+)*(class|interface|enum|record|@interface)\s+([A-Za-z_$][\w$]*)");
    let method = re(
        &METHOD,
        r"^\s*(?:@[A-Za-z_][\w.]*(?:\([^)]*\))?\s+)*((?:(?:public|protected|private|static|final|abstract|synchronized|native|default|strictfp)\s+)*)(?:<[^()]*>\s+)?(?:([\w$.]+(?:<[^()]*>)?(?:\s*\[\s*\])*)\s+)?([A-Za-z_$][\w$]*)\s*\(",
    );
    let import = re(&IMPORT, r"^\s*import\s+(?:static\s+)?([\w$.]+(?:\.\*)?)\s*;");
    let lines: Vec<&str> = src.lines().collect();
    let mut out = ParsedFile { parser: "regex", ..Default::default() };
    // (name, depth at declaration, body opened yet)
    let mut classes: Vec<(String, i32, bool)> = Vec::new();
    let mut depth = 0i32;
    let mut in_block_comment = false;
    for (n, l) in lines.iter().enumerate() {
        let t = l.trim();
        if in_block_comment {
            if t.contains("*/") {
                in_block_comment = false;
            }
            continue;
        }
        if t.starts_with("/*") {
            in_block_comment = !t.contains("*/");
            continue;
        }
        if t.starts_with("//") || t.starts_with('*') || t.is_empty() {
            continue;
        }
        let at = depth;
        depth += brace_delta(l);
        if at == 0 {
            if let Some(c) = import.captures(l) {
                out.imports.push(ImportRef::Java(c[1].to_string()));
                continue;
            }
        }
        // only declarations sitting directly in a class body (or at top level)
        let body_depth = classes.last().map(|c| c.1 + 1).unwrap_or(0);
        if at == body_depth {
            if let Some(c) = class.captures(l) {
                let kind = match &c[1] {
                    "interface" | "@interface" => "trait",
                    "enum" => "enum",
                    _ => "class",
                };
                let container = classes.last().map(|c| c.0.clone());
                out.symbols.push(def_at(&lines, n, &c[2], kind, container));
                classes.push((c[2].to_string(), at, depth > at || l.contains('{')));
            } else if let Some((cls, _, _)) = classes.last() {
                if let Some(c) = method.captures(l) {
                    let name = &c[3];
                    let ok = match c.get(2).map(|m| m.as_str()) {
                        Some(ty) => !JAVA_NOT_TYPES.contains(&ty) && !CALL_STOP.contains(&name) && !JAVA_STOP.contains(&name),
                        None => name == cls, // constructor
                    };
                    if ok {
                        out.symbols.push(def_at(&lines, n, name, "method", Some(cls.clone())));
                    }
                }
            }
        }
        // close finished class bodies
        if let Some(last) = classes.last_mut() {
            if depth > last.1 {
                last.2 = true;
            }
        }
        while let Some(&(_, d, opened)) = classes.last() {
            if opened && depth <= d {
                classes.pop();
            } else {
                break;
            }
        }
    }
    regex_calls(&lines, &mut out, JAVA_STOP, true);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_symbols_imports_calls() {
        let src = r#"
use crate::wal::{Wal, segment::Segment};
mod storage;
/// Commit a transaction.
pub fn commit(w: &mut Wal) { w.append(); flush(); }
fn flush() {}
struct Db;
impl Db { fn open() -> Self { Db } }
#[cfg(test)] mod tests { fn hidden() {} }
"#;
        let p = parse("a.rs", src);
        assert_eq!(p.parser, "syn");
        let names: Vec<_> = p.symbols.iter().map(|s| (s.name.as_str(), s.kind)).collect();
        assert_eq!(names, vec![("commit", "fn"), ("flush", "fn"), ("Db", "struct"), ("open", "method")]);
        assert_eq!(p.symbols[0].doc, "Commit a transaction.");
        assert_eq!(p.symbols[3].container.as_deref(), Some("Db"));
        assert!(p.imports.contains(&ImportRef::RustMod("storage".into())));
        assert!(p.imports.contains(&ImportRef::RustUse(vec!["crate".into(), "wal".into(), "segment".into(), "Segment".into()])));
        let calls: Vec<_> = p.calls.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(calls, vec!["append", "flush"]);
    }

    #[test]
    fn python_and_js() {
        let py = parse("m.py", "from .core import x\nimport os.path\nclass A:\n    def run(self):\n        helper()\ndef helper():\n    pass\n");
        assert_eq!(py.symbols.len(), 3);
        assert_eq!(py.symbols[1].container.as_deref(), Some("A"));
        assert!(py.calls.iter().any(|c| c.name == "helper"));
        let js = parse("m.ts", "import { a } from './lib';\nexport function boot() {\n  a();\n}\nexport const go = async () => boot();\n");
        assert_eq!(js.imports, vec![ImportRef::Js("./lib".into())]);
        assert_eq!(js.symbols.len(), 2);
    }

    #[test]
    fn rust_reexports_path_mods_and_items() {
        let src = r#"
pub mod ast;
pub use ast::*;
pub use walk::{visit, Walker as W};
pub(crate) use self::inner::Hidden;
use std::fmt;
#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;
#[path = "gen/out.rs"] mod generated;
#[cfg(test)] mod helpers;
pub const LIMIT: usize = 3;
pub type Alias = u8;
macro_rules! m { () => {} }
"#;
        let p = parse("lib.rs", src);
        assert_eq!(p.parser, "syn");
        assert_eq!(
            p.reexports,
            vec![
                ReExport { path: vec!["ast".into()], alias: None, glob: true },
                ReExport { path: vec!["walk".into(), "visit".into()], alias: None, glob: false },
                ReExport { path: vec!["walk".into(), "Walker".into()], alias: Some("W".into()), glob: false },
                ReExport { path: vec!["self".into(), "inner".into(), "Hidden".into()], alias: None, glob: false },
            ]
        );
        assert!(p.imports.contains(&ImportRef::RustModAt { name: "tests".into(), path: Some("names_tests.rs".into()), cfg_test: true }));
        assert!(p.imports.contains(&ImportRef::RustModAt { name: "generated".into(), path: Some("gen/out.rs".into()), cfg_test: false }));
        assert!(p.imports.contains(&ImportRef::RustModAt { name: "helpers".into(), path: None, cfg_test: true }));
        assert!(p.imports.contains(&ImportRef::RustMod("ast".into())));
        assert_eq!(p.items, vec!["LIMIT", "Alias", "m"]);

        // the regex fallback (unparseable file) recovers the same facts
        let broken = format!("{src}\nfn oops( {{\n");
        let r = parse("lib.rs", &broken);
        assert_eq!(r.parser, "regex");
        assert_eq!(r.reexports, p.reexports);
        assert!(r.imports.contains(&ImportRef::RustModAt { name: "tests".into(), path: Some("names_tests.rs".into()), cfg_test: true }));
        assert!(r.imports.contains(&ImportRef::RustModAt { name: "generated".into(), path: Some("gen/out.rs".into()), cfg_test: false }));
        assert!(r.imports.contains(&ImportRef::RustModAt { name: "helpers".into(), path: None, cfg_test: true }));
        assert!(r.imports.contains(&ImportRef::RustUse(vec!["walk".into(), "Walker".into()])));
        assert!(r.items.contains(&"LIMIT".to_string()));
    }

    #[test]
    fn rust_inline_qualified_paths() {
        let src = r#"
use relate_model::wire;
mod inner { pub fn x() {} }
pub struct S { k: relate_model::wire::MemoKinds }
pub fn f() -> String {
    let _ = wire::plan_keys::ARGS;
    let _ = Value::Null;
    let _ = std::mem::take(&mut String::new());
    crate::a::b();
    format!("{}", super::keys::ROWS)
}
#[cfg(test)]
fn t() { other::hidden(); }
"#;
        let p = parse("a.rs", src);
        let paths: Vec<&Vec<String>> = p.imports.iter().filter_map(|i| match i { ImportRef::RustPath(v) => Some(v), _ => None }).collect();
        let has = |s: &str| paths.iter().any(|v| v.join("::") == s);
        assert!(has("relate_model::wire::MemoKinds"), "{paths:?}");
        assert!(has("relate_model::wire::plan_keys::ARGS"), "use-bound prefix is expanded: {paths:?}");
        assert!(has("crate::a::b"));
        assert!(has("super::keys::ROWS"), "macro body path: {paths:?}");
        assert!(!paths.iter().any(|v| v[0] == "Value" || v[0] == "std" || v[0] == "String" || v[0] == "other"), "{paths:?}");
        assert!(p.items.contains(&"inner".to_string()), "inline mod is a module-level item");

        let r = parse("a.rs", &format!("{src}\nfn oops( {{\n"));
        assert_eq!(r.parser, "regex");
        assert!(r.imports.contains(&ImportRef::RustPath(vec!["relate_model".into(), "wire".into(), "plan_keys".into(), "ARGS".into()])));
    }

    #[test]
    fn go_extraction() {
        let src = r#"package store

import "fmt"

import (
	"example.com/shop/internal/db"
	log "example.com/shop/pkg/logging"
	_ "embed"
)

// Store keeps carts.
type Store struct {
	conn   *db.Conn
	onDone func(int) error
}

type (
	Cache[K comparable] struct{ m map[K]int }
	Getter interface {
		Get(key string) (int, error)
		Len() int
	}
)

// New builds a Store.
func New(dsn string) *Store {
	c := db.Open(dsn)
	log.Info(fmt.Sprintf("open %s", dsn))
	return &Store{conn: c}
}

func (s *Store) Put(key string) error {
	return s.save(key)
}

func (s Store) save(key string) error { return nil }

func Map[T any](xs []T) []T { return xs }
"#;
        let p = parse("store/store.go", src);
        assert_eq!(p.parser, "regex");
        let syms: Vec<_> = p.symbols.iter().map(|s| (s.name.as_str(), s.kind, s.container.as_deref())).collect();
        assert_eq!(
            syms,
            vec![
                ("Store", "struct", None),
                ("Cache", "struct", None),
                ("Getter", "trait", None),
                ("Get", "method", Some("Getter")),
                ("Len", "method", Some("Getter")),
                ("New", "fn", None),
                ("Put", "method", Some("Store")),
                ("save", "method", Some("Store")),
                ("Map", "fn", None),
            ]
        );
        assert_eq!(p.symbols[0].doc, "Store keeps carts.");
        assert_eq!(p.symbols[5].doc, "New builds a Store.");
        assert_eq!(
            p.imports,
            vec![
                ImportRef::Go("fmt".into()),
                ImportRef::Go("example.com/shop/internal/db".into()),
                ImportRef::Go("example.com/shop/pkg/logging".into()),
                ImportRef::Go("embed".into()),
            ]
        );
        let calls: Vec<_> = p.calls.iter().map(|c| (p.symbols[c.caller].name.as_str(), c.name.as_str(), c.qualifier.as_deref())).collect();
        assert!(calls.contains(&("New", "Open", Some("db"))));
        assert!(calls.contains(&("New", "Info", Some("log"))));
        assert!(calls.contains(&("Put", "save", Some("s"))));
        assert!(!calls.iter().any(|c| c.1 == "func" || c.1 == "Get"), "{calls:?}");
    }

    #[test]
    fn java_extraction() {
        let src = r#"package com.acme.shop;

import java.util.List;
import com.acme.util.Strings;
import static com.acme.util.Math.clamp;
import com.acme.model.*;

/**
 * A shopping cart.
 */
@Entity
public final class Cart implements Iterable<Item> {
    private final List<Item> items = new ArrayList<>();
    private int count = 0;

    public Cart(int capacity) {
        this.count = clamp(capacity);
    }

    /** Adds an item. */
    @Override
    public synchronized <T extends Item> boolean add(T item) {
        if (item == null) { throw new IllegalArgumentException("null"); }
        return items.add(Strings.normalize(item));
    }

    static Map<String, List<Item>> group(List<Item> xs) {
        return helper(xs);
    }

    interface Visitor {
        void visit(Item i);
    }

    enum Kind { BOOK, FOOD }

    record Line(String sku, int qty) {}
}
"#;
        let p = parse("src/main/java/com/acme/shop/Cart.java", src);
        let syms: Vec<_> = p.symbols.iter().map(|s| (s.name.as_str(), s.kind, s.container.as_deref())).collect();
        assert_eq!(
            syms,
            vec![
                ("Cart", "class", None),
                ("Cart", "method", Some("Cart")),
                ("add", "method", Some("Cart")),
                ("group", "method", Some("Cart")),
                ("Visitor", "trait", Some("Cart")),
                ("visit", "method", Some("Visitor")),
                ("Kind", "enum", Some("Cart")),
                ("Line", "class", Some("Cart")),
            ]
        );
        assert_eq!(p.symbols[0].doc, "A shopping cart.");
        assert_eq!(p.symbols[2].doc, "Adds an item.");
        assert_eq!(
            p.imports,
            vec![
                ImportRef::Java("java.util.List".into()),
                ImportRef::Java("com.acme.util.Strings".into()),
                ImportRef::Java("com.acme.util.Math.clamp".into()),
                ImportRef::Java("com.acme.model.*".into()),
            ]
        );
        let calls: Vec<_> = p.calls.iter().map(|c| (p.symbols[c.caller].name.as_str(), c.name.as_str(), c.qualifier.as_deref())).collect();
        assert!(calls.contains(&("Cart", "clamp", None)), "{calls:?}");
        assert!(calls.contains(&("add", "normalize", Some("Strings"))));
        assert!(calls.contains(&("group", "helper", None)));
        assert!(!calls.iter().any(|c| c.1 == "Override" || c.1 == "Entity"));
    }

    #[test]
    fn brace_delta_ignores_literals_and_comments() {
        assert_eq!(brace_delta(r#"if (x) { s = "{{"; c = '}'; // }"#), 1);
        assert_eq!(brace_delta("} else {"), 0);
        assert_eq!(brace_delta(r#"x := `}`"#), 0);
    }
}
