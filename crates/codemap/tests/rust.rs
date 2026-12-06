#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod support;

use std::fmt::Write as _;

use nullradix_app::code_map::{CodeParser, ParseInput};
use nullradix_codemap::TreeSitterParser;
use nullradix_domain::{
    CodeLanguage, CodeRename, CodeWorkspace, EdgeKind, PythonRoots, Resolution,
    SYMBOLS_PER_FILE_MAX, SymbolKind,
};
use support::{edge, edges, map, map_with, parse, parse_with, position, symbol};

const STORE: &str = r#"//! Memory rows.
use std::collections::HashMap;
use nullradix_app::memory::{self, MemoryRepository, MemoryView as View};
use crate::error::database;

mod inner {
    pub fn deep() { super::helper(); }
}
mod declared;

/// A row of memory.
#[derive(Debug)]
pub struct Row {
    id: Uuid,
    view: View,
}

pub enum Kind {
    One(Row),
}

pub const LIMIT: usize = 5;
pub type Rows = Vec<Row>;

fn helper() -> Row {
    Row::new()
}

impl Row {
    /// Builds a row.
    pub fn new() -> Self {
        database();
        helper();
        Self::other();
        memory::reset();
        std::fs::read("a");
        sqlx::query("x");
        Vec::new();
        Some(1);
        loaded.clone();
        Row
    }

    fn other(&self) {
        self.new();
    }
}

pub trait Shape: Base + Send {
    fn area(&self) -> u32;
    fn twice(&self) -> u32 {
        self.area() * 2
    }
}

impl MemoryRepository for Store {
    async fn get(&self) -> Result<View, AppError> {
        self.load();
        Ok(1)
    }
}
"#;

fn store() -> nullradix_domain::ParsedFile {
    parse("crates/store/src/memory.rs", STORE)
}

#[test]
fn symbols_carry_kind_qualified_name_lines_parent_signature_and_doc() {
    let file = store();
    let module = &file.symbols[0];
    assert_eq!(module.kind, SymbolKind::Module);
    assert_eq!(module.qualified_name, "nullradix_store::memory");
    assert_eq!((module.name.as_str(), module.start_line), ("memory", 1));
    assert_eq!(module.doc, "Memory rows.");
    assert_eq!(module.parent, None);

    let row = symbol(&file, "nullradix_store::memory::Row");
    assert_eq!(row.kind, SymbolKind::Struct);
    assert_eq!((row.start_line, row.end_line), (13, 16));
    assert_eq!(row.parent, Some(0));
    assert_eq!(row.signature, "pub struct Row");
    assert_eq!(row.doc, "A row of memory.");

    let kinds = [
        ("nullradix_store::memory::Kind", SymbolKind::Enum),
        ("nullradix_store::memory::LIMIT", SymbolKind::Const),
        ("nullradix_store::memory::Rows", SymbolKind::Type),
        ("nullradix_store::memory::helper", SymbolKind::Function),
        ("nullradix_store::memory::Shape", SymbolKind::Trait),
        ("nullradix_store::memory::inner", SymbolKind::Module),
        ("nullradix_store::memory::inner::deep", SymbolKind::Function),
    ];
    for (qualified, kind) in kinds {
        assert_eq!(symbol(&file, qualified).kind, kind, "{qualified}");
    }
    assert_eq!(
        symbol(&file, "nullradix_store::memory::LIMIT").signature,
        "pub const LIMIT: usize"
    );
    let deep = symbol(&file, "nullradix_store::memory::inner::deep");
    assert_eq!(
        deep.parent,
        Some(position(&file, "nullradix_store::memory::inner"))
    );
}

#[test]
fn methods_hang_below_their_type_and_trait_impls_get_a_symbol() {
    let file = store();
    let new = symbol(&file, "nullradix_store::memory::Row::new");
    assert_eq!(new.kind, SymbolKind::Method);
    assert_eq!(new.doc, "Builds a row.");
    assert_eq!(
        new.parent,
        Some(position(&file, "nullradix_store::memory::Row"))
    );
    assert_eq!(
        symbol(&file, "nullradix_store::memory::Shape::twice").kind,
        SymbolKind::Method
    );
    let imp = symbol(
        &file,
        "nullradix_store::memory::<Store as MemoryRepository>",
    );
    assert_eq!((imp.kind, imp.name.as_str()), (SymbolKind::Impl, "Store"));
    let get = symbol(
        &file,
        "nullradix_store::memory::<Store as MemoryRepository>::get",
    );
    assert_eq!(get.kind, SymbolKind::Method);
    assert_eq!(
        file.symbols[get.parent.unwrap()].qualified_name,
        imp.qualified_name
    );
}

#[test]
fn use_declarations_become_imports_with_aliases_groups_and_modules() {
    let file = store();
    let imports = edges(&file, "nullradix_store::memory", EdgeKind::Imports);
    assert_eq!(
        imports,
        vec![
            edge("std::collections::HashMap", None),
            edge("memory", Some("nullradix_app::memory")),
            edge(
                "MemoryRepository",
                Some("nullradix_app::memory::MemoryRepository")
            ),
            edge("MemoryView", Some("nullradix_app::memory::MemoryView")),
            edge("database", Some("nullradix_store::error::database")),
            edge("declared", Some("nullradix_store::memory::declared")),
        ]
    );
}

#[test]
fn calls_name_functions_methods_and_paths() {
    let file = store();
    let calls = edges(&file, "nullradix_store::memory::Row::new", EdgeKind::Calls);
    assert_eq!(
        calls,
        vec![
            edge("database", Some("nullradix_store::error::database")),
            edge("helper", Some("nullradix_store::memory::helper")),
            edge("other", Some("nullradix_store::memory::Row::other")),
            edge("reset", Some("nullradix_app::memory::reset")),
            edge("std::fs::read", None),
            edge("sqlx::query", None),
            edge("clone", None),
        ]
    );
    assert_eq!(
        edges(
            &file,
            "nullradix_store::memory::Row::other",
            EdgeKind::Calls
        ),
        vec![edge("new", Some("nullradix_store::memory::Row::new"))]
    );
    assert_eq!(
        edges(
            &file,
            "nullradix_store::memory::inner::deep",
            EdgeKind::Calls
        ),
        vec![edge("helper", Some("nullradix_store::memory::helper"))]
    );
    assert_eq!(
        edges(
            &file,
            "nullradix_store::memory::Shape::twice",
            EdgeKind::Calls
        ),
        vec![edge("area", Some("nullradix_store::memory::Shape::area"))]
    );
}

#[test]
fn traits_extend_their_bounds_and_impls_implement_their_trait() {
    let file = store();
    assert_eq!(
        edges(&file, "nullradix_store::memory::Shape", EdgeKind::Extends),
        Vec::new(),
        "a bound nobody imported or declared is a prelude trait"
    );
    assert_eq!(
        edges(
            &file,
            "nullradix_store::memory::<Store as MemoryRepository>",
            EdgeKind::Implements
        ),
        vec![edge(
            "MemoryRepository",
            Some("nullradix_app::memory::MemoryRepository")
        )]
    );
    let extended = parse(
        "crates/store/src/shapes.rs",
        "use crate::base::Base;\npub trait Shape: Base + Send {}\n",
    );
    assert_eq!(
        edges(
            &extended,
            "nullradix_store::shapes::Shape",
            EdgeKind::Extends
        ),
        vec![edge("Base", Some("nullradix_store::base::Base"))]
    );
}

#[test]
fn types_used_in_signatures_and_fields_are_local_only() {
    let file = store();
    assert_eq!(
        edges(&file, "nullradix_store::memory::Row", EdgeKind::UsesType),
        vec![edge(
            "MemoryView",
            Some("nullradix_app::memory::MemoryView")
        )]
    );
    assert_eq!(
        edges(&file, "nullradix_store::memory::helper", EdgeKind::UsesType),
        vec![edge("Row", Some("nullradix_store::memory::Row"))]
    );
    assert_eq!(
        edges(&file, "nullradix_store::memory::Kind", EdgeKind::UsesType),
        vec![edge("Row", Some("nullradix_store::memory::Row"))]
    );
    assert_eq!(
        edges(&file, "nullradix_store::memory::Rows", EdgeKind::UsesType),
        vec![edge("Row", Some("nullradix_store::memory::Row"))]
    );
}

#[test]
fn a_glob_import_lets_plain_names_be_matched_by_name_later() {
    let file = parse(
        "crates/store/src/tests.rs",
        "use super::*;\nfn check() { build(); Some(1); }\nstruct Local { row: Row }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_store::tests::check", EdgeKind::Calls),
        vec![edge("build", Some("nullradix_store::tests::build"))]
    );
    assert_eq!(
        edges(&file, "nullradix_store::tests::Local", EdgeKind::UsesType),
        Vec::new()
    );
}

#[test]
fn exact_paths_win_and_a_unique_name_is_found_by_name() {
    let mapped = map(&[
        (
            "crates/app/src/memory.rs",
            "pub struct Entry;\npub fn list() {}\npub fn unique_helper() {}\npub trait Repository {}\n",
        ),
        ("crates/app/src/notes.rs", "pub fn list() {}\n"),
        (
            "crates/store/src/memory.rs",
            "use nullradix_app::memory;\nuse nullradix_app::notes::list;\nuse nullradix_app::memory::Repository;\nimpl Repository for Store {}\nfn run() { memory::list(); list(); unique_helper(); other.list(); }\nfn kinds(e: memory::Entry) {}\n",
        ),
    ]);
    let run = "nullradix_store::memory::run";
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "list"),
        Some(("nullradix_app::memory::list".to_owned(), Resolution::Exact))
    );
    assert_eq!(
        mapped.target(
            "nullradix_store::memory::<Store as Repository>",
            EdgeKind::Implements,
            "Repository"
        ),
        Some((
            "nullradix_app::memory::Repository".to_owned(),
            Resolution::Exact
        ))
    );
    assert_eq!(
        mapped.target("nullradix_store::memory", EdgeKind::Imports, "list"),
        Some(("nullradix_app::notes::list".to_owned(), Resolution::Exact))
    );
    // not declared or imported, the one function of that name is the match
    let unique = map(&[
        ("crates/app/src/memory.rs", "pub fn unique_helper() {}\n"),
        (
            "crates/store/src/x.rs",
            "use super::*;\nfn run() { unique_helper(); }\n",
        ),
    ]);
    assert_eq!(
        unique.target("nullradix_store::x::run", EdgeKind::Calls, "unique_helper"),
        Some((
            "nullradix_app::memory::unique_helper".to_owned(),
            Resolution::ByName
        ))
    );
    // two functions of the name and nothing says which: the reference stays open
    let ambiguous = map(&[
        ("crates/app/src/memory.rs", "pub fn list() {}\n"),
        ("crates/app/src/notes.rs", "pub fn list() {}\n"),
        ("crates/store/src/x.rs", "fn run() { thing.list(); }\n"),
    ]);
    assert_eq!(
        ambiguous.target("nullradix_store::x::run", EdgeKind::Calls, "list"),
        None
    );
}

#[test]
fn modules_follow_the_path_of_the_file_below_its_package() {
    let file = parse("crates/app/src/memory/sources.rs", "pub fn f() {}\n");
    assert_eq!(
        file.symbols[0].qualified_name,
        "nullradix_app::memory::sources"
    );
    let file = parse("crates/app/src/lib.rs", "pub fn f() {}\n");
    assert_eq!(file.symbols[0].qualified_name, "nullradix_app");
    assert_eq!(file.symbols[1].qualified_name, "nullradix_app::f");
    let file = parse("tools/script.rs", "pub fn f() {}\n");
    assert_eq!(file.symbols[0].qualified_name, "crate::tools::script");
}

#[test]
fn a_file_with_too_many_symbols_keeps_the_limit_and_says_so() {
    let fits = parse(
        "crates/app/src/many.rs",
        &"fn f() {}\n".repeat(SYMBOLS_PER_FILE_MAX - 1),
    );
    assert_eq!(fits.symbols.len(), SYMBOLS_PER_FILE_MAX);
    assert!(!fits.truncated);
    let over = parse(
        "crates/app/src/many.rs",
        &"fn f() {}\n".repeat(SYMBOLS_PER_FILE_MAX),
    );
    assert_eq!(over.symbols.len(), SYMBOLS_PER_FILE_MAX);
    assert!(over.truncated);
}

#[test]
fn deeply_nested_source_does_not_exhaust_the_stack() {
    let depth = 5_000;
    let code = format!(
        "use {}a{};\nfn f() {{ {}1{} }}\n",
        "a::{".repeat(depth),
        "}".repeat(depth),
        "{".repeat(depth),
        "}".repeat(depth)
    );
    let file = parse("crates/app/src/deep.rs", &code);
    assert!(file.symbols.iter().any(|symbol| symbol.name == "f"));
}

#[test]
fn a_use_tree_deeper_than_the_limit_is_not_followed() {
    let nested = |depth: usize| {
        format!(
            "use {}x{};
",
            "a::{".repeat(depth),
            "}".repeat(depth)
        )
    };
    let followed = parse("crates/app/src/a.rs", &nested(30));
    assert_eq!(followed.edges.len(), 1);
    let dropped = parse("crates/app/src/a.rs", &nested(100));
    assert!(dropped.edges.is_empty());
}

#[test]
fn invalid_utf8_is_read_with_replacement_characters() {
    let mut source = b"fn caf\xff() {}\n".to_vec();
    source.extend_from_slice(b"fn ok() {}\n");
    let file = TreeSitterParser::default()
        .parse(&ParseInput {
            path: "a.rs",
            language: CodeLanguage::Rust,
            source: &source,
            packages: &[],
            python_roots: &PythonRoots::default(),
            workspace: &CodeWorkspace::default(),
        })
        .unwrap();
    assert!(file.symbols.iter().any(|symbol| symbol.name == "ok"));
}

#[test]
fn a_parse_that_takes_too_long_is_given_up() {
    let code = "fn f() { let a = 1; }\n".repeat(20_000);
    let result = TreeSitterParser::with_timeout(std::time::Duration::ZERO).parse(&ParseInput {
        path: "a.rs",
        language: CodeLanguage::Rust,
        source: code.as_bytes(),
        packages: &[],
        python_roots: &PythonRoots::default(),
        workspace: &CodeWorkspace::default(),
    });
    assert!(result.is_err());
}

#[test]
fn a_use_inside_an_inline_module_is_seen_by_that_module_only() {
    let file = parse(
        "crates/app/src/m.rs",
        "mod a { use crate::x::Helper; pub fn f() { Helper::go(); } }\nmod b { pub fn g() { Helper::go(); } }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::a::f", EdgeKind::Calls),
        vec![edge("go", Some("nullradix_app::x::Helper::go"))]
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::b::g", EdgeKind::Calls),
        Vec::new()
    );
}

#[test]
fn a_glob_import_opens_names_in_its_own_module_only() {
    let file = parse(
        "crates/app/src/m.rs",
        "fn top() { build(); }\nmod tests { use super::*; fn check() { build(); } }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::top", EdgeKind::Calls),
        Vec::new()
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::tests::check", EdgeKind::Calls),
        vec![edge("build", Some("nullradix_app::m::tests::build"))]
    );
}

#[test]
fn a_deeply_nested_file_is_given_up_at_its_deadline() {
    let code = format!(
        "fn f() {{ {}1{} }}\n",
        "(".repeat(200_000),
        ")".repeat(200_000)
    );
    let started = std::time::Instant::now();
    let result =
        TreeSitterParser::with_timeout(std::time::Duration::from_millis(20)).parse(&ParseInput {
            path: "a.rs",
            language: CodeLanguage::Rust,
            source: code.as_bytes(),
            packages: &[],
            python_roots: &PythonRoots::default(),
            workspace: &CodeWorkspace::default(),
        });
    assert!(result.is_err());
    assert!(started.elapsed() < std::time::Duration::from_secs(30));
}

#[test]
fn a_use_or_a_module_inside_a_function_body_stays_in_that_function() {
    let file = parse(
        "crates/app/src/m.rs",
        "fn first() { use crate::x::Helper; Helper::go(); }\nfn second() { Helper::go(); helper(); }\nfn third() { mod inner { pub fn deep() {} } inner::deep(); }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::second", EdgeKind::Calls),
        Vec::new(),
        "the import of the first function is not seen here"
    );
    assert!(
        !file
            .symbols
            .iter()
            .any(|symbol| symbol.name == "inner" || symbol.name == "deep"),
        "a module inside a function is no symbol"
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::third", EdgeKind::Calls),
        vec![edge("inner::deep", None)],
        "its names are no names of the module"
    );
}

const MACROS: &str = r#"use crate::x::{bar, baz, foo};
use crate::y::Helper;

struct S;

impl S {
    fn run(&self) {
        let v = vec![foo(1), Helper::go(2)];
        println!("{}", bar(self.load()).z());
        assert_eq!(baz(), 1);
        tokio::select! { Some(x) = rx.recv() => { other(x); } }
    }

    fn load(&self) {}
}
"#;

#[test]
fn calls_inside_macro_bodies_are_found_by_the_rules_of_calls_in_code() {
    let file = parse("crates/app/src/m.rs", MACROS);
    assert_eq!(
        edges(&file, "nullradix_app::m::S::run", EdgeKind::Calls),
        vec![
            edge("foo", Some("nullradix_app::x::foo")),
            edge("go", Some("nullradix_app::y::Helper::go")),
            edge("bar", Some("nullradix_app::x::bar")),
            edge("load", Some("nullradix_app::m::S::load")),
            edge("z", None),
            edge("baz", Some("nullradix_app::x::baz")),
            edge("recv", None),
        ]
    );
}

#[test]
fn a_macro_call_is_exact_only_when_the_resolver_can_prove_the_target() {
    let mapped = map(&[
        ("crates/app/src/x.rs", "pub fn foo() {}\n"),
        ("crates/app/src/z.rs", "pub fn load() {}\n"),
        (
            "crates/store/src/m.rs",
            "use nullradix_app::x::foo;\nfn run() { vec![foo(), item.load()]; }\n",
        ),
    ]);
    let run = "nullradix_store::m::run";
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "foo"),
        Some(("nullradix_app::x::foo".to_owned(), Resolution::Exact))
    );
    assert_eq!(mapped.target(run, EdgeKind::Calls, "load"), None);
}

#[test]
fn names_a_macro_declares_and_attributes_in_its_body_are_no_calls() {
    let file = parse(
        "crates/app/src/m.rs",
        "struct W(u8);\nfn helper() {}\nfn run() { gen! { fn helper(x: u8) {} struct W(u8); #[helper(1)] struct X; } }\nmacro_rules! own { () => { helper() }; }\nfn nested() { outer! { macro_rules! inner { () => { helper() }; } } }\n",
    );
    for owner in ["run", "nested"] {
        assert_eq!(
            edges(
                &file,
                &format!("nullradix_app::m::{owner}"),
                EdgeKind::Calls
            ),
            Vec::new(),
            "{owner}"
        );
    }
}

#[test]
fn a_tuple_pattern_in_a_macro_is_no_constructor_call() {
    let file = parse(
        "crates/app/src/m.rs",
        "struct W(u8);\nfn run() { select! { W(x) = rx.recv() => {} W(y) | W(z) => {} } build!(W(1)); }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::run", EdgeKind::Calls),
        vec![edge("recv", None), edge("W", Some("nullradix_app::m::W"))],
        "only the call in an expression counts"
    );
}

#[test]
fn generic_arguments_in_a_macro_do_not_hide_the_call_after_them() {
    let file = parse(
        "crates/app/src/m.rs",
        "use crate::x::foo;\nfn run() { vec![a.iter().collect::<Vec<_>>(), foo::<u8>(1), foo::<(u8, Vec<u8>)>(2)]; }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::run", EdgeKind::Calls),
        vec![
            edge("iter", None),
            edge("collect", None),
            edge("foo", Some("nullradix_app::x::foo"))
        ]
    );
}

#[test]
fn a_macro_at_item_level_gives_its_calls_to_the_module() {
    let file = parse(
        "crates/app/src/m.rs",
        "use crate::x::make;\nthread_local! { static CACHE: u8 = make(); }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m", EdgeKind::Calls),
        vec![edge("make", Some("nullradix_app::x::make"))]
    );
}

#[test]
fn a_deeply_nested_macro_body_is_read_without_recursion() {
    let depth = 5_000;
    let code = format!(
        "use crate::x::foo;\nfn f() {{ show!{}foo(){}; }}\n",
        "(".repeat(depth),
        ")".repeat(depth)
    );
    let file = parse("crates/app/src/deep.rs", &code);
    assert_eq!(
        edges(&file, "nullradix_app::deep::f", EdgeKind::Calls),
        vec![edge("foo", Some("nullradix_app::x::foo"))]
    );
}

#[test]
fn a_use_inside_a_function_counts_in_that_function_and_its_blocks_only() {
    let file = parse(
        "crates/app/src/m.rs",
        "fn first() { use crate::x::Helper; Helper::go(); let a: Helper = make(); }\nfn second() { Helper::go(); }\nfn third() { { use crate::y::Helper; Helper::go(); } Helper::go(); }\nfn fourth() { use crate::z::Part as P; P::run(); }\n",
    );
    let calls = |owner: &str| {
        edges(
            &file,
            &format!("nullradix_app::m::{owner}"),
            EdgeKind::Calls,
        )
    };
    assert_eq!(
        calls("first"),
        vec![edge("go", Some("nullradix_app::x::Helper::go"))]
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::first", EdgeKind::UsesType),
        vec![edge("Helper", Some("nullradix_app::x::Helper"))]
    );
    assert_eq!(calls("second"), Vec::new());
    assert_eq!(
        calls("third"),
        vec![edge("go", Some("nullradix_app::y::Helper::go"))],
        "the block's import ends with the block"
    );
    assert_eq!(
        calls("fourth"),
        vec![edge("run", Some("nullradix_app::z::Part::run"))]
    );
}

#[test]
fn a_glob_and_a_constructor_import_inside_a_function_work_too() {
    let file = parse(
        "crates/app/src/m.rs",
        "fn glob() { use super::*; build(); }\nfn ctor() { use crate::x::Wrap; Wrap(1); }\nfn plain() { Wrap(1); build(); }\n",
    );
    let calls = |owner: &str| {
        edges(
            &file,
            &format!("nullradix_app::m::{owner}"),
            EdgeKind::Calls,
        )
    };
    assert_eq!(
        calls("glob"),
        vec![edge("build", Some("nullradix_app::m::build"))]
    );
    assert_eq!(
        calls("ctor"),
        vec![edge("Wrap", Some("nullradix_app::x::Wrap"))]
    );
    assert_eq!(calls("plain"), Vec::new());
}

#[test]
fn imports_of_blocks_nested_beyond_the_scope_limit_stay_visible() {
    let depth = 40;
    let mut code = String::from("fn f() ");
    for level in 0..depth {
        write!(code, "{{ use crate::x::N{level}; ").unwrap();
    }
    code.push_str("N0::first(); N39::last();");
    code.push_str(&"}".repeat(depth));
    code.push('\n');
    let file = parse("crates/app/src/m.rs", &code);
    assert_eq!(
        edges(&file, "nullradix_app::m::f", EdgeKind::Calls),
        vec![
            edge("first", Some("nullradix_app::x::N0::first")),
            edge("last", Some("nullradix_app::x::N39::last"))
        ]
    );
}

fn renames() -> CodeWorkspace {
    let rename = |dir: &str, alias: &str, package: &str| CodeRename {
        dir: dir.to_owned(),
        alias: alias.to_owned(),
        package: package.to_owned(),
    };
    CodeWorkspace::new(
        vec![
            rename("crates/store", "app_alias", "nullradix_app"),
            rename("crates/store", "ext", "serde"),
        ],
        Vec::new(),
    )
}

#[test]
fn a_renamed_dependency_leads_to_the_crate_of_the_repository_behind_it() {
    let file = parse_with(
        &[],
        &renames(),
        "crates/store/src/x.rs",
        "use app_alias::memory::list;\nuse app_alias as other;\nfn f() { app_alias::run(); list(); ext::go(); other::run(); }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_store::x", EdgeKind::Imports),
        vec![
            edge("list", Some("nullradix_app::memory::list")),
            edge("nullradix_app", Some("nullradix_app")),
        ]
    );
    assert_eq!(
        edges(&file, "nullradix_store::x::f", EdgeKind::Calls),
        vec![
            edge("run", Some("nullradix_app::run")),
            edge("list", Some("nullradix_app::memory::list")),
            edge("ext::go", None),
        ]
    );
}

#[test]
fn a_rename_holds_for_the_package_that_declares_it_only() {
    let file = parse_with(
        &[],
        &renames(),
        "crates/app/src/y.rs",
        "fn f() { app_alias::run(); }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::y::f", EdgeKind::Calls),
        vec![edge("app_alias::run", None)]
    );
}

#[test]
fn a_renamed_call_is_proven_exact_against_the_crate_it_names() {
    let mapped = map_with(
        &[],
        &renames(),
        &[
            ("crates/app/src/lib.rs", "pub fn run() {}\n"),
            ("crates/store/src/x.rs", "fn f() { app_alias::run(); }\n"),
        ],
    );
    assert_eq!(
        mapped.target("nullradix_store::x::f", EdgeKind::Calls, "run"),
        Some(("nullradix_app::run".to_owned(), Resolution::Exact))
    );
}

#[test]
fn the_pattern_of_matches_holds_no_calls_but_its_guard_and_subject_do() {
    let file = parse(
        "crates/app/src/m.rs",
        "struct W(u8);\nenum E { A(u8) }\nfn run(p: u8) {\n    matches!(p.get(), W(_));\n    matches!(p, E::A(_));\n    matches!(p, Some(W(_)) | None if p.check());\n    assert!(matches!(p, W(1)), \"{}\", p.render());\n    assert_matches!(p, W(_), \"{}\", p.show());\n}\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::run", EdgeKind::Calls),
        vec![
            edge("get", None),
            edge("check", None),
            edge("render", None),
            edge("show", None)
        ]
    );
}

#[test]
fn patterns_nested_in_a_macro_arm_hold_no_calls() {
    let file = parse(
        "crates/app/src/m.rs",
        "struct W(u8);\nfn run() { select! { Some(W(x)) = rx.recv() => {} S { f: W(x) } => {} (W(a), b) => {} W(y) if rx.ok() => {} } }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::run", EdgeKind::Calls),
        vec![edge("recv", None), edge("ok", None)]
    );
}

#[test]
fn a_definition_with_parentheses_and_a_quoted_value_are_no_calls() {
    let file = parse(
        "crates/app/src/m.rs",
        "fn inner() {}\nfn name() {}\nfn other() {}\nfn run() { outer! { macro_rules! inner ( () => {} ); } quote! { #name(1) other(2) } }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::run", EdgeKind::Calls),
        vec![edge("other", Some("nullradix_app::m::other"))]
    );
}

#[test]
fn a_use_in_a_constant_or_a_static_stays_in_its_block() {
    let file = parse(
        "crates/app/src/m.rs",
        "static X: Lazy<u8> = Lazy::new(|| { use crate::a::build; build() });\nconst Y: u8 = { use crate::b::make; make() };\nfn other() { build(); make(); }\n",
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::X", EdgeKind::Calls),
        vec![edge("build", Some("nullradix_app::a::build"))]
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::Y", EdgeKind::Calls),
        vec![edge("make", Some("nullradix_app::b::make"))]
    );
    assert_eq!(
        edges(&file, "nullradix_app::m::other", EdgeKind::Calls),
        Vec::new()
    );
}

#[test]
fn blocks_past_the_scope_limit_give_their_imports_back_at_their_end() {
    let mut code = String::from("fn f() ");
    for level in 0..16 {
        write!(code, "{{ use crate::x::L{level}; ").unwrap();
    }
    code.push_str("use crate::x::Name; ");
    code.push_str("{ use crate::y::Name; use crate::y::Only; Name::go(); Only::first(); } ");
    code.push_str("{ use crate::z::Other; Name::after(); Only::second(); Other::third(); } ");
    code.push_str(&"}".repeat(16));
    code.push('\n');
    let file = parse("crates/app/src/m.rs", &code);
    assert_eq!(
        edges(&file, "nullradix_app::m::f", EdgeKind::Calls),
        vec![
            edge("go", Some("nullradix_app::y::Name::go")),
            edge("first", Some("nullradix_app::y::Only::first")),
            edge("after", Some("nullradix_app::x::Name::after")),
            edge("third", Some("nullradix_app::z::Other::third")),
        ],
        "the override ends with its block, and so does a name only it brought in"
    );
}

#[test]
fn a_block_import_may_start_at_a_name_another_import_brought_in() {
    let file = parse(
        "crates/app/src/m.rs",
        "use crate::p;\nfn first() { use crate::x; use x::Y; Y::go(); }\nfn second() { use x::Y; use crate::x; Y::go(); }\nfn third() { use crate::x; { use x::Y; Y::go(); } }\nfn fourth() { use p::Q; Q::go(); }\nfn fifth() { use crate::a; use a::b; use b::C; C::go(); }\nfn sixth() { use b::C; use a::b; use crate::a; C::go(); }\nfn seventh() { use util::util; util::go(); }\n",
    );
    let go = |owner: &str, target: &str| {
        assert_eq!(
            edges(
                &file,
                &format!("nullradix_app::m::{owner}"),
                EdgeKind::Calls
            ),
            vec![edge("go", Some(target))],
            "{owner}"
        );
    };
    go("first", "nullradix_app::x::Y::go");
    go("second", "nullradix_app::x::Y::go");
    go("third", "nullradix_app::x::Y::go");
    go("fourth", "nullradix_app::p::Q::go");
    go("fifth", "nullradix_app::a::b::C::go");
    go("sixth", "nullradix_app::a::b::C::go");
    assert_eq!(
        edges(&file, "nullradix_app::m::seventh", EdgeKind::Calls),
        vec![edge("util::util::go", None)],
        "a module may share its name with the crate that holds it"
    );
}
