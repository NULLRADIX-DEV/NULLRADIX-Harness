#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod support;

use nullradix_app::code_map::{CodeParser, ParseInput};
use nullradix_codemap::TreeSitterParser;
use nullradix_domain::{CodeLanguage, EdgeKind, Resolution, SYMBOLS_PER_FILE_MAX, SymbolKind};
use support::{edge, edges, map, parse, position, symbol};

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
            python_roots: &[],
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
        python_roots: &[],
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
            python_roots: &[],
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
