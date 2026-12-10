//! Source parsing: `syn` (100% Rust-native AST) for Rust files, with a
//! regex fallback for files `syn` cannot parse; robust regex extraction for
//! Python and TypeScript/JavaScript.

use std::sync::OnceLock;

use regex::Regex;
use syn::spanned::Spanned;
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
    /// Python `from ..a.b import c` → (leading dots, module path)
    Py(usize, String),
    /// JS/TS module specifier (`./x`, `../y/z`)
    Js(String),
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
}

pub fn language_of(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?;
    Some(match ext {
        "rs" => "rust",
        "py" => "python",
        "ts" | "tsx" => "typescript",
        "js" | "mjs" | "cjs" => "javascript",
        _ => return None,
    })
}

pub fn parse(path: &str, src: &str) -> ParsedFile {
    match language_of(path) {
        Some("rust") => parse_rust(src).unwrap_or_else(|| parse_rust_regex(src)),
        Some("python") => parse_python(src),
        Some("typescript") | Some("javascript") => parse_js(src),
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
        self.with_current(idx, |v| visit::visit_item_fn(v, i));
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
        visit::visit_item_impl(self, i);
        self.impl_stack.pop();
    }

    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        let container = self.impl_stack.last().cloned().flatten();
        let idx = self.push(i.sig.ident.to_string(), "method", i.sig.ident.span(), &i.attrs, container);
        self.with_current(idx, |v| visit::visit_impl_item_fn(v, i));
    }

    fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
        if is_cfg_test(&i.attrs) {
            return; // unit-test modules are noise for topology
        }
        if i.content.is_none() {
            self.out.imports.push(ImportRef::RustMod(i.ident.to_string()));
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
        if let Some(caller) = self.current {
            let toks: Vec<proc_macro2::TokenTree> = m.tokens.clone().into_iter().collect();
            collect_macro_calls(&toks, caller, &mut self.out.calls);
        }
        let _ = m.span();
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
    };
    v.visit_file(&file);
    Some(v.out)
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("static regex"))
}

fn parse_rust_regex(src: &str) -> ParsedFile {
    static DEF: OnceLock<Regex> = OnceLock::new();
    static USE: OnceLock<Regex> = OnceLock::new();
    static MOD: OnceLock<Regex> = OnceLock::new();
    let def = re(&DEF, r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?(?:const\s+)?(fn|struct|enum|trait)\s+([A-Za-z_][A-Za-z0-9_]*)");
    let use_re = re(&USE, r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+([A-Za-z_][A-Za-z0-9_:]*)");
    let mod_re = re(&MOD, r"^\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+([A-Za-z_][A-Za-z0-9_]*)\s*;");
    let lines: Vec<&str> = src.lines().collect();
    let mut out = ParsedFile { parser: "regex", ..Default::default() };
    for (n, l) in lines.iter().enumerate() {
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
        } else if let Some(c) = use_re.captures(l) {
            let segs: Vec<String> = c[1].split("::").filter(|s| !s.is_empty()).map(String::from).collect();
            out.imports.push(ImportRef::RustUse(segs));
        } else if let Some(c) = mod_re.captures(l) {
            out.imports.push(ImportRef::RustMod(c[1].to_string()));
        }
    }
    regex_calls(&lines, &mut out);
    out
}

/// Attribute `ident(` occurrences to the nearest preceding definition.
fn regex_calls(lines: &[&str], out: &mut ParsedFile) {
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
        if t.starts_with("//") || t.starts_with('#') || t.starts_with("*") {
            continue;
        }
        for c in call.captures_iter(l) {
            let name = c[2].to_string();
            if CALL_STOP.contains(&name.as_str()) {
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
    regex_calls(&lines, &mut out);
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
    regex_calls(&lines, &mut out);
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
}
