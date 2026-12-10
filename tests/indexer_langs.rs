//! Indexer language coverage on throwaway git repos: Rust re-exports and
//! `#[path]` modules across a two-crate workspace, a Go module and a Java
//! package tree — IMPORTS / CALLS edges and `File.is_test` via Cypher.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

use repocortex::{db, indexer};
use serde_json::Value as Json;

fn git(repo: &Path, args: &[&str]) {
    let st = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=Ada Lovelace", "-c", "user.email=ada@example.invalid", "-c", "commit.gpgsign=false"])
        .args(args)
        .output()
        .expect("git");
    assert!(st.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&st.stderr));
}

fn write(repo: &Path, rel: &str, body: &str) {
    let p = repo.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, body).unwrap();
}

/// Everything the assertions need, read back from the store.
struct Graph {
    imports: BTreeSet<(String, String)>,
    /// (caller file, caller name, callee file, callee name)
    calls: BTreeSet<(String, String, String, String)>,
    is_test: BTreeMap<String, bool>,
    language: BTreeMap<String, String>,
}

impl Graph {
    fn imports(&self, a: &str, b: &str) -> bool {
        self.imports.contains(&(a.to_string(), b.to_string()))
    }

    fn imports_of(&self, a: &str) -> Vec<&str> {
        self.imports.iter().filter(|(x, _)| x == a).map(|(_, y)| y.as_str()).collect()
    }

    fn calls(&self, af: &str, a: &str, bf: &str, b: &str) -> bool {
        self.calls.contains(&(af.to_string(), a.to_string(), bf.to_string(), b.to_string()))
    }

    fn test(&self, f: &str) -> bool {
        *self.is_test.get(f).unwrap_or_else(|| panic!("{f} not indexed; have {:?}", self.is_test.keys()))
    }
}

fn str_of(v: &Json) -> String {
    v.as_str().unwrap_or_default().to_string()
}

fn index(repo: &Path) -> Graph {
    git(repo, &["add", "."]);
    git(repo, &["commit", "-q", "-m", "fixture"]);
    let out = tempfile::tempdir().unwrap();
    let path = out.path().join("store.rl").to_string_lossy().to_string();
    indexer::index_repo(repo, &path, &indexer::IndexOptions::default()).unwrap();
    let database = db::open(&path).unwrap();
    let mut conn = database.connect().unwrap();
    let mut q = |cypher: &str| db::rows(&mut conn, cypher, Default::default()).unwrap();
    let imports = q("MATCH (a:File)-[:IMPORTS]->(b:File) RETURN a.path AS a, b.path AS b")
        .iter()
        .map(|r| (str_of(&r["a"]), str_of(&r["b"])))
        .collect();
    let calls = q("MATCH (a:Symbol)-[:CALLS]->(b:Symbol) RETURN a.file_path AS af, a.name AS a, b.file_path AS bf, b.name AS b")
        .iter()
        .map(|r| (str_of(&r["af"]), str_of(&r["a"]), str_of(&r["bf"]), str_of(&r["b"])))
        .collect();
    let files = q("MATCH (f:File) RETURN f.path AS p, f.is_test AS t, f.language AS l");
    let is_test = files.iter().map(|r| (str_of(&r["p"]), r["t"].as_bool().expect("is_test is a boolean"))).collect();
    let language = files.iter().map(|r| (str_of(&r["p"]), str_of(&r["l"]))).collect();
    Graph { imports, calls, is_test, language }
}

fn new_repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    dir
}

#[test]
fn rust_workspace_reexports_and_path_mods() {
    let dir = new_repo();
    let r = dir.path();
    write(r, "Cargo.toml", "[workspace]\nmembers = [\"a\", \"b\"]\n");
    write(r, "a/Cargo.toml", "[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n[dependencies]\nb = { path = \"../b\" }\n");
    write(
        r,
        "a/src/lib.rs",
        "use b::{Thing, assemble};\nuse b::Gadget;\n\n\
         pub fn make() -> Thing {\n    let _g: Option<Gadget> = None;\n    assemble();\n    Thing::new()\n}\n\n\
         #[path = \"gen/out.rs\"]\nmod generated;\n\n\
         #[cfg(test)]\n#[path = \"names_tests.rs\"]\nmod tests;\n",
    );
    write(r, "a/src/gen/out.rs", "pub fn generated_table() -> u32 { 7 }\n");
    write(r, "a/src/names_tests.rs", "use super::*;\n\nmod fixtures;\n\n#[test]\nfn makes() {\n    make();\n}\n");
    write(r, "a/src/names_tests/fixtures.rs", "pub fn sample() -> u8 { 1 }\n");
    write(r, "a/tests/it.rs", "#[test]\nfn smoke() {\n    a::make();\n}\n");
    write(r, "b/Cargo.toml", "[package]\nname = \"b\"\nversion = \"0.1.0\"\n");
    write(r, "b/src/lib.rs", "pub mod defs;\npub mod decoy;\nmod nested;\n\npub use defs::*;\npub use nested::Widget as Gadget;\n");
    write(r, "b/src/defs.rs", "pub struct Thing;\n\nimpl Thing {\n    pub fn new() -> Self { Thing }\n}\n\npub fn assemble() -> Thing {\n    Thing::new()\n}\n");
    // same name as defs::assemble but NOT reachable from crate a
    write(r, "b/src/decoy.rs", "pub fn assemble() -> u8 { 0 }\n");
    write(r, "b/src/nested/mod.rs", "mod deep;\npub use deep::*;\n");
    write(r, "b/src/nested/deep.rs", "pub struct Widget;\n");
    let g = index(r);

    // re-export following: glob (`pub use defs::*`) and renamed explicit
    // re-export through a second glob level (`nested::Widget as Gadget` → deep.rs)
    assert!(g.imports("a/src/lib.rs", "b/src/defs.rs"), "{:?}", g.imports_of("a/src/lib.rs"));
    assert!(g.imports("a/src/lib.rs", "b/src/lib.rs"), "edge to the crate root is kept");
    assert!(g.imports("a/src/lib.rs", "b/src/nested/deep.rs"), "{:?}", g.imports_of("a/src/lib.rs"));
    assert!(!g.imports("a/src/lib.rs", "b/src/decoy.rs"));

    // #[path] module declarations, relative to the declaring file's directory
    assert!(g.imports("a/src/lib.rs", "a/src/gen/out.rs"));
    assert!(g.imports("a/src/lib.rs", "a/src/names_tests.rs"));
    assert!(g.imports("a/src/names_tests.rs", "a/src/names_tests/fixtures.rs"));

    // the re-export edge disambiguates `assemble` (defs.rs vs decoy.rs)
    assert!(g.calls("a/src/lib.rs", "make", "b/src/defs.rs", "assemble"), "{:?}", g.calls);
    assert!(!g.calls("a/src/lib.rs", "make", "b/src/decoy.rs", "assemble"));
    assert!(g.calls("a/src/lib.rs", "make", "b/src/defs.rs", "new"));

    // is_test: path convention, cfg(test) module target, and its children
    assert!(g.test("a/tests/it.rs"));
    assert!(g.test("a/src/names_tests.rs"));
    assert!(g.test("a/src/names_tests/fixtures.rs"));
    assert!(!g.test("a/src/lib.rs"));
    assert!(!g.test("a/src/gen/out.rs"));
    assert!(!g.test("b/src/defs.rs"));
}

#[test]
fn go_module() {
    let dir = new_repo();
    let r = dir.path();
    write(r, "go.mod", "module example.com/shop\n\ngo 1.22\n");
    write(
        r,
        "main.go",
        "package main\n\nimport (\n\t\"fmt\"\n\n\t\"example.com/shop/internal/cart\"\n)\n\n\
         func main() {\n\tc := cart.NewCart()\n\tfmt.Println(c.Total())\n}\n",
    );
    write(
        r,
        "internal/cart/cart.go",
        "package cart\n\n// Cart holds line items.\ntype Cart struct {\n\titems []int\n}\n\n\
         // NewCart returns an empty cart.\nfunc NewCart() *Cart {\n\treturn &Cart{}\n}\n\n\
         func (c *Cart) Total() int {\n\treturn sumItems(c.items)\n}\n",
    );
    write(r, "internal/cart/util.go", "package cart\n\nfunc sumItems(xs []int) int {\n\tt := 0\n\tfor _, x := range xs {\n\t\tt += x\n\t}\n\treturn t\n}\n");
    write(r, "internal/cart/cart_test.go", "package cart\n\nimport \"testing\"\n\nfunc TestTotal(t *testing.T) {\n\tNewCart().Total()\n}\n");
    // a second `sumItems` in another package: same-package resolution must win
    write(r, "internal/stats/stats.go", "package stats\n\nimport \"example.com/shop/internal/cart\"\n\nfunc sumItems(c *cart.Cart) int {\n\treturn c.Total()\n}\n");
    let g = index(r);

    assert_eq!(g.language["main.go"], "go");
    assert!(g.imports("main.go", "internal/cart/cart.go"), "{:?}", g.imports);
    assert!(g.imports("main.go", "internal/cart/util.go"));
    assert!(!g.imports("main.go", "internal/cart/cart_test.go"), "test files are not part of the imported package");
    assert!(g.imports("internal/stats/stats.go", "internal/cart/cart.go"));
    assert_eq!(g.imports_of("main.go").len(), 2, "stdlib imports stay unresolved");

    assert!(g.calls("main.go", "main", "internal/cart/cart.go", "NewCart"), "{:?}", g.calls);
    assert!(g.calls("main.go", "main", "internal/cart/cart.go", "Total"));
    assert!(g.calls("internal/cart/cart.go", "Total", "internal/cart/util.go", "sumItems"));
    assert!(!g.calls("internal/cart/cart.go", "Total", "internal/stats/stats.go", "sumItems"));
    assert!(g.calls("internal/cart/cart_test.go", "TestTotal", "internal/cart/cart.go", "NewCart"));

    assert!(g.test("internal/cart/cart_test.go"));
    assert!(!g.test("internal/cart/cart.go"));
    assert!(!g.test("main.go"));
}

#[test]
fn java_package() {
    let dir = new_repo();
    let r = dir.path();
    let main = "src/main/java/com/acme";
    write(
        r,
        &format!("{main}/app/App.java"),
        "package com.acme.app;\n\nimport com.acme.util.Strings;\nimport com.acme.model.*;\n\n\
         public class App {\n    public static void main(String[] args) {\n        Order o = new Order();\n        \
         System.out.println(Strings.shout(\"total \" + o.total()));\n    }\n}\n",
    );
    write(r, &format!("{main}/util/Strings.java"), "package com.acme.util;\n\npublic final class Strings {\n    public static String shout(String s) {\n        return s.toUpperCase();\n    }\n}\n");
    write(r, &format!("{main}/util/Loud.java"), "package com.acme.util;\n\npublic class Loud {\n    public static String shout(String s) {\n        return s + \"!\";\n    }\n}\n");
    write(
        r,
        &format!("{main}/model/Order.java"),
        "package com.acme.model;\n\npublic class Order {\n    public int total() {\n        return helper() + Item.unit();\n    }\n\n    \
         private int helper() {\n        return 1;\n    }\n}\n",
    );
    write(r, &format!("{main}/model/Item.java"), "package com.acme.model;\n\npublic record Item(String sku) {\n    static int unit() { return 2; }\n}\n");
    write(
        r,
        "src/test/java/com/acme/util/StringsTest.java",
        "package com.acme.util;\n\nimport org.junit.jupiter.api.Test;\n\nclass StringsTest {\n    @Test\n    void shouts() {\n        Strings.shout(\"a\");\n    }\n}\n",
    );
    let g = index(r);

    let app = format!("{main}/app/App.java");
    let strings = format!("{main}/util/Strings.java");
    let order = format!("{main}/model/Order.java");
    let item = format!("{main}/model/Item.java");
    assert_eq!(g.language[&app], "java");
    assert!(g.imports(&app, &strings), "{:?}", g.imports);
    assert!(g.imports(&app, &order), "wildcard import");
    assert!(g.imports(&app, &item), "wildcard import");
    assert!(!g.imports(&app, &format!("{main}/util/Loud.java")));

    assert!(g.calls(&app, "main", &strings, "shout"), "{:?}", g.calls);
    assert!(!g.calls(&app, "main", &format!("{main}/util/Loud.java"), "shout"));
    assert!(g.calls(&app, "main", &order, "total"));
    assert!(g.calls(&order, "total", &order, "helper"));
    assert!(g.calls(&order, "total", &item, "unit"), "same-package call");
    let test = "src/test/java/com/acme/util/StringsTest.java";
    assert!(g.calls(test, "shouts", &strings, "shout"));

    assert!(g.test(test));
    assert!(!g.test(&app));
    assert!(!g.test(&strings));
}

/// Hidden co-change traps must not be invented for files that reference each
/// other through `#[path]` child modules, re-exports from them, inline
/// qualified paths, `use`-bound module prefixes, macro bodies or a parent's
/// private `use` (the relate-model `wire.rs` / `plan_keys.rs` layout).
#[test]
fn rust_path_mods_inline_paths_and_private_uses() {
    let dir = new_repo();
    let r = dir.path();
    write(r, "Cargo.toml", "[workspace]\nmembers = [\"model\", \"app\"]\n");
    write(r, "model/Cargo.toml", "[package]\nname = \"model\"\nversion = \"0.1.0\"\n");
    write(r, "model/src/lib.rs", "pub mod wire;\nmod temporal;\n");
    write(
        r,
        "model/src/wire.rs",
        "#[path = \"plan_keys.rs\"]\npub mod plan_keys;\n\n#[path = \"plan_wire.rs\"]\nmod plan_wire;\n\n\
         #[path = \"plan_memo.rs\"]\nmod plan_memo;\n\n#[path = \"notes.rs\"]\nmod notes;\n\n\
         pub use plan_wire::{plan_node_wire, PlanNodeWire};\npub use plan_memo::MemoKinds;\npub use notes::Notification;\n\n\
         pub mod inline_keys {\n    pub const K: &str = \"k\";\n}\n",
    );
    write(r, "model/src/plan_keys.rs", "pub const ESTIMATED_ROWS: &str = \"EstimatedRows\";\npub const ARGS: &str = \"args\";\n");
    write(r, "model/src/plan_wire.rs", "pub struct PlanNodeWire;\n\npub fn plan_node_wire() -> PlanNodeWire {\n    PlanNodeWire\n}\n");
    write(r, "model/src/plan_memo.rs", "pub struct MemoKinds;\n");
    write(r, "model/src/notes.rs", "pub struct Notification;\n");
    // `use super::{NANOS}` where the parent only has a *private* `use field::NANOS`
    write(r, "model/src/temporal/mod.rs", "mod arith;\nmod field;\n\nuse field::NANOS;\n\npub fn day() -> i64 {\n    NANOS\n}\n");
    write(r, "model/src/temporal/field.rs", "pub(super) const NANOS: i64 = 86_400;\n");
    write(r, "model/src/temporal/arith.rs", "use super::NANOS;\n\npub(super) fn twice() -> i64 {\n    NANOS * 2\n}\n");
    write(r, "app/Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nmodel = { path = \"../model\" }\n");
    write(r, "app/src/lib.rs", "pub mod serialize;\npub mod tree;\npub mod inline;\npub mod bound;\npub mod macros;\npub mod testonly;\npub mod plain;\n");
    // (1) `use krate::wire::plan_keys;` names a #[path] child module
    write(r, "app/src/serialize.rs", "use model::wire::plan_keys;\n\npub fn key() -> &'static str {\n    plan_keys::ESTIMATED_ROWS\n}\n");
    // (2) `use krate::wire::{Name}` re-exported from #[path] children
    write(r, "app/src/tree.rs", "use model::wire::{Notification, PlanNodeWire};\n\npub fn n(_: Notification, _: PlanNodeWire) {}\n");
    // (3) fully qualified inline paths in types and expressions, no `use`
    write(
        r,
        "app/src/inline.rs",
        "pub struct S {\n    pub kinds: model::wire::MemoKinds,\n}\n\npub fn args() -> &'static str {\n    model::wire::plan_keys::ARGS\n}\n\n\
         pub fn local() -> &'static str {\n    crate::plain::NAME\n}\n",
    );
    // a `use`-bound module prefix: `use model::wire; wire::plan_node_wire()`
    write(r, "app/src/bound.rs", "use model::wire;\n\npub fn go() {\n    let _ = wire::plan_node_wire();\n}\n");
    // paths inside macro bodies
    write(r, "app/src/macros.rs", "pub fn show() -> String {\n    format!(\"{}\", model::wire::plan_keys::ARGS)\n}\n");
    // references only from a #[cfg(test)] fn stay test-only
    write(r, "app/src/testonly.rs", "pub fn real() {}\n\n#[cfg(test)]\nfn helper() -> &'static str {\n    model::wire::plan_keys::ARGS\n}\n");
    write(r, "app/src/plain.rs", "pub const NAME: &str = \"plain\";\n\npub fn f() -> String {\n    // Type::new() / Enum::Variant / std paths never resolve to files\n    String::new()\n}\n");
    let g = index(r);

    assert!(g.imports("model/src/wire.rs", "model/src/plan_keys.rs"));
    assert!(g.imports("app/src/serialize.rs", "model/src/plan_keys.rs"), "{:?}", g.imports_of("app/src/serialize.rs"));
    assert!(g.imports("app/src/tree.rs", "model/src/notes.rs"), "{:?}", g.imports_of("app/src/tree.rs"));
    assert!(g.imports("app/src/tree.rs", "model/src/plan_wire.rs"));
    assert!(g.imports("app/src/inline.rs", "model/src/plan_memo.rs"), "{:?}", g.imports_of("app/src/inline.rs"));
    assert!(g.imports("app/src/inline.rs", "model/src/plan_keys.rs"));
    assert!(g.imports("app/src/inline.rs", "app/src/plain.rs"));
    assert!(g.imports("app/src/bound.rs", "model/src/plan_wire.rs"), "{:?}", g.imports_of("app/src/bound.rs"));
    assert!(g.imports("app/src/macros.rs", "model/src/plan_keys.rs"), "{:?}", g.imports_of("app/src/macros.rs"));
    assert!(g.imports("model/src/temporal/arith.rs", "model/src/temporal/field.rs"), "{:?}", g.imports_of("model/src/temporal/arith.rs"));
    // precision: no edges from test-only code, and the inline `mod` is not a file
    assert!(!g.imports("app/src/testonly.rs", "model/src/plan_keys.rs"), "{:?}", g.imports_of("app/src/testonly.rs"));
    assert!(g.imports_of("app/src/plain.rs").is_empty(), "{:?}", g.imports_of("app/src/plain.rs"));
    assert!(!g.imports("app/src/serialize.rs", "model/src/plan_wire.rs"));
}
