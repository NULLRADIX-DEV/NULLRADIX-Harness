#![allow(clippy::assert_is_empty, reason = "tests state emptiness directly")]

use nullradix_app::code_map::CodeIndexRepository;
use nullradix_domain::{
    CodeIndex, CodeIndexId, CodeLanguage, DepsQuery, Direction, EdgeKind, Id, IndexState,
    IndexedFile, ParsedEdge, ParsedFile, ParsedSymbol, Repository, Resolution, Resolver, SymbolId,
    SymbolKind, SymbolQuery, Timestamp, Version,
};
use uuid::Uuid;

use crate::Store;

pub(super) async fn repository(store: &Store, number: u128) -> Id<Repository> {
    let id = Id::from_uuid(Uuid::from_u128(number));
    sqlx::query(
        "INSERT INTO repositories (id, name, created_at, updated_at) VALUES (?, 'arches', 1, 1)",
    )
    .bind(id.as_uuid())
    .execute(&store.writer)
    .await
    .unwrap();
    id
}

pub(super) async fn index(store: &Store, repository: Id<Repository>) -> CodeIndex {
    let new = CodeIndex::initial(repository, "/work/arches", Timestamp::from_millis(1)).unwrap();
    store.ensure(&new).await.unwrap()
}

fn symbol(kind: SymbolKind, name: &str, qualified: &str, parent: Option<usize>) -> ParsedSymbol {
    ParsedSymbol {
        kind,
        name: name.to_owned(),
        qualified_name: qualified.to_owned(),
        parent,
        start_line: 1,
        end_line: 3,
        signature: format!("fn {name}()"),
        doc: String::new(),
    }
}

fn call(from: usize, name: &str, path: Option<&str>, line: u32) -> ParsedEdge {
    ParsedEdge {
        from,
        kind: EdgeKind::Calls,
        target_name: name.to_owned(),
        target_path: path.map(str::to_owned),
        line,
    }
}

pub(super) fn file(path: &str, symbols: Vec<ParsedSymbol>, edges: Vec<ParsedEdge>) -> IndexedFile {
    IndexedFile {
        path: path.to_owned(),
        language: CodeLanguage::Rust,
        hash: "a".repeat(64),
        size: 10,
        parsed: ParsedFile {
            symbols,
            edges,
            truncated: false,
        },
    }
}

/// `top` calls `mid` twice, `mid` calls `leaf` and `leaf` calls `top` again.
fn chain() -> Vec<IndexedFile> {
    vec![
        file(
            "a.rs",
            vec![
                symbol(SymbolKind::Module, "a", "app::a", None),
                symbol(SymbolKind::Function, "top", "app::a::top", Some(0)),
                symbol(SymbolKind::Function, "other", "app::a::other", Some(0)),
            ],
            vec![
                call(1, "mid", Some("app::b::mid"), 5),
                call(2, "mid", Some("app::b::mid"), 9),
                ParsedEdge {
                    from: 1,
                    kind: EdgeKind::UsesType,
                    target_name: "Mid".to_owned(),
                    target_path: Some("app::b::Mid".to_owned()),
                    line: 4,
                },
            ],
        ),
        file(
            "b.rs",
            vec![
                symbol(SymbolKind::Module, "b", "app::b", None),
                symbol(SymbolKind::Function, "mid", "app::b::mid", Some(0)),
                symbol(SymbolKind::Struct, "Mid", "app::b::Mid", Some(0)),
            ],
            vec![call(1, "leaf", Some("app::c::leaf"), 7)],
        ),
        file(
            "c.rs",
            vec![
                symbol(SymbolKind::Module, "c", "app::c", None),
                symbol(SymbolKind::Function, "leaf", "app::c::leaf", Some(0)),
            ],
            vec![
                call(1, "top", Some("app::a::top"), 3),
                call(1, "elsewhere", Some("other::elsewhere"), 4),
            ],
        ),
    ]
}

/// Matches every open reference the way the indexer does.
pub(super) async fn resolve(store: &Store, index: CodeIndexId) -> usize {
    let symbols = store.symbols(index).await.unwrap();
    let pending = store.unresolved(index, None, 10_000).await.unwrap();
    let targets: Vec<_> = Resolver::new(&symbols)
        .resolve_all(&pending)
        .into_iter()
        .filter(|target| target.target.is_some())
        .collect();
    store.set_targets(&targets).await.unwrap();
    targets.len()
}

async fn symbol_id(store: &Store, index: CodeIndexId, qualified: &str) -> SymbolId {
    let found = store.symbols(index).await.unwrap();
    found
        .iter()
        .find(|symbol| symbol.qualified_name == qualified)
        .unwrap_or_else(|| panic!("no symbol {qualified}"))
        .id
}

async fn loaded() -> (Store, CodeIndexId) {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let index = index(&store, repository).await.id();
    store.replace_files(index, &[], &chain()).await.unwrap();
    resolve(&store, index).await;
    (store, index)
}

fn callers(found: &[nullradix_domain::Dependency]) -> Vec<(u8, String)> {
    found
        .iter()
        .map(|dependency| (dependency.depth, dependency.from.qualified_name.clone()))
        .collect()
}

#[tokio::test]
async fn an_index_is_created_once_and_saves_are_guarded_by_version() {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let first = index(&store, repository).await;
    let again = CodeIndex::initial(repository, "/elsewhere", Timestamp::from_millis(9)).unwrap();
    let second = store.ensure(&again).await.unwrap();
    assert_eq!(second, first);
    assert_eq!(store.find(repository).await.unwrap(), Some(first.clone()));
    assert_eq!(
        store.find(Id::from_uuid(Uuid::from_u128(9))).await.unwrap(),
        None
    );

    let claimed = first
        .claimed("/work/arches", Timestamp::from_millis(2))
        .unwrap();
    assert!(store.save(&claimed, first.version()).await.unwrap());
    // a second claimer read the same version and lost
    assert!(!store.save(&claimed, first.version()).await.unwrap());
    let stored = store.find(repository).await.unwrap().unwrap();
    assert_eq!(stored.state(), IndexState::Indexing);
    assert_eq!(stored.version(), Version::from_stored(2));
}

#[tokio::test]
async fn files_symbols_and_references_are_stored_and_counted() {
    let (store, index) = loaded().await;
    let counts = store.counts(index).await.unwrap();
    assert_eq!((counts.files, counts.symbols, counts.edges), (3, 8, 6));
    let files = store.files(index).await.unwrap();
    let paths: Vec<_> = files.iter().map(|file| file.path.as_str()).collect();
    assert_eq!(paths, vec!["a.rs", "b.rs", "c.rs"]);
    assert_eq!(files[0].hash, "a".repeat(64));
    let open = store.unresolved(index, None, 100).await.unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].target_name, "elsewhere");
}

#[tokio::test]
async fn replacing_a_file_drops_its_old_rows_and_reports_the_names_it_held() {
    let (store, index) = loaded().await;
    let replacement = file(
        "b.rs",
        vec![
            symbol(SymbolKind::Module, "b", "app::b", None),
            symbol(SymbolKind::Function, "renamed", "app::b::renamed", Some(0)),
        ],
        Vec::new(),
    );
    let mut dropped = store
        .replace_files(index, &[], &[replacement])
        .await
        .unwrap();
    dropped.sort();
    assert_eq!(dropped, vec!["Mid", "b", "mid"]);
    let counts = store.counts(index).await.unwrap();
    assert_eq!((counts.files, counts.symbols, counts.edges), (3, 7, 5));
    let names: Vec<_> = store
        .symbols(index)
        .await
        .unwrap()
        .into_iter()
        .map(|symbol| symbol.name)
        .collect();
    assert!(!names.contains(&"mid".to_owned()));
    assert!(names.contains(&"renamed".to_owned()));
    // the references that pointed into the file lost their target and wait to be matched again
    let open = store.unresolved(index, None, 100).await.unwrap();
    let mut open: Vec<_> = open.iter().map(|edge| edge.target_name.as_str()).collect();
    open.sort_unstable();
    assert_eq!(open, vec!["Mid", "elsewhere", "mid", "mid"]);
}

#[tokio::test]
async fn removing_files_takes_their_symbols_and_their_search_entries() {
    let (store, index) = loaded().await;
    let query = |text: &str| SymbolQuery::parse(text, Vec::new(), None).unwrap();
    assert_eq!(
        store
            .find_symbols(index, &query("leaf"))
            .await
            .unwrap()
            .len(),
        1
    );
    let dropped = store
        .replace_files(index, &["c.rs".to_owned()], &[])
        .await
        .unwrap();
    assert_eq!(dropped.len(), 2);
    assert!(
        store
            .find_symbols(index, &query("leaf"))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(store.counts(index).await.unwrap().files, 2);
}

#[tokio::test]
async fn deleting_an_index_takes_everything_below_it() {
    let (store, index) = loaded().await;
    sqlx::query("DELETE FROM code_indexes WHERE id = ?")
        .bind(index.value())
        .execute(&store.writer)
        .await
        .unwrap();
    for table in ["code_files", "code_symbols", "code_edges"] {
        let left: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&store.writer)
                .await
                .unwrap();
        assert_eq!(left, 0, "{table}");
    }
    let found: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM code_symbol_search WHERE code_symbol_search MATCH '\"leaf\"'",
    )
    .fetch_one(&store.writer)
    .await
    .unwrap();
    assert_eq!(found, 0);
}

#[tokio::test]
async fn forgetting_the_files_empties_the_index_but_keeps_it() {
    let (store, index) = loaded().await;
    store.forget_files(index).await.unwrap();
    let counts = store.counts(index).await.unwrap();
    assert_eq!((counts.files, counts.symbols, counts.edges), (0, 0, 0));
    assert!(store.files(index).await.unwrap().is_empty());
}

#[tokio::test]
async fn references_are_matched_exactly_and_the_rest_stay_open() {
    let (store, index) = loaded().await;
    let found = store
        .dependencies(
            index,
            &DepsQuery::parse(
                symbol_id(&store, index, "app::c::leaf").await,
                Direction::Out,
                Vec::new(),
                None,
                None,
            )
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(found.len(), 2);
    let resolved = &found[0];
    assert_eq!(resolved.to.as_ref().unwrap().qualified_name, "app::a::top");
    assert_eq!(resolved.resolution, Some(Resolution::Exact));
    assert_eq!(resolved.line, 3);
    let open = &found[1];
    assert!(open.to.is_none());
    assert_eq!(open.resolution, None);
    assert_eq!(open.target_name, "elsewhere");
}

#[tokio::test]
async fn who_calls_a_function_with_depth() {
    let (store, index) = loaded().await;
    let leaf = symbol_id(&store, index, "app::c::leaf").await;
    let ask = |depth: u8| {
        DepsQuery::parse(
            leaf,
            Direction::In,
            vec![EdgeKind::Calls],
            Some(depth),
            None,
        )
        .unwrap()
    };
    let one = store.dependencies(index, &ask(1)).await.unwrap();
    assert_eq!(callers(&one), vec![(1, "app::b::mid".to_owned())]);
    assert_eq!(one[0].from.path, "b.rs");
    assert_eq!(one[0].line, 7);
    assert_eq!(one[0].to.as_ref().unwrap().qualified_name, "app::c::leaf");
    let two = store.dependencies(index, &ask(2)).await.unwrap();
    assert_eq!(
        callers(&two),
        vec![
            (1, "app::b::mid".to_owned()),
            (2, "app::a::top".to_owned()),
            (2, "app::a::other".to_owned()),
        ]
    );
    // the third step comes back to leaf itself through the cycle and stops there
    let three = store.dependencies(index, &ask(3)).await.unwrap();
    assert_eq!(callers(&three).len(), 4);
    assert_eq!(callers(&three)[3], (3, "app::c::leaf".to_owned()));
    assert_eq!(store.dependencies(index, &ask(3)).await.unwrap().len(), 4);
}

#[tokio::test]
async fn what_a_function_depends_on_with_depth_and_kinds() {
    let (store, index) = loaded().await;
    let top = symbol_id(&store, index, "app::a::top").await;
    let ask = |kinds: Vec<EdgeKind>, depth: u8| {
        DepsQuery::parse(top, Direction::Out, kinds, Some(depth), None).unwrap()
    };
    let one = store
        .dependencies(index, &ask(Vec::new(), 1))
        .await
        .unwrap();
    let mut targets: Vec<_> = one
        .iter()
        .map(|dependency| {
            (
                dependency.kind,
                dependency.to.as_ref().unwrap().qualified_name.clone(),
            )
        })
        .collect();
    targets.sort_by_key(|(kind, _)| *kind);
    assert_eq!(
        targets,
        vec![
            (EdgeKind::Calls, "app::b::mid".to_owned()),
            (EdgeKind::UsesType, "app::b::Mid".to_owned()),
        ]
    );
    let calls = store
        .dependencies(index, &ask(vec![EdgeKind::Calls], 1))
        .await
        .unwrap();
    assert_eq!(calls.len(), 1);
    let deep = store
        .dependencies(index, &ask(vec![EdgeKind::Calls], 3))
        .await
        .unwrap();
    let chain: Vec<_> = deep
        .iter()
        .map(|dependency| (dependency.depth, dependency.target_name.clone()))
        .collect();
    assert_eq!(
        chain,
        vec![
            (1, "mid".to_owned()),
            (2, "leaf".to_owned()),
            (3, "top".to_owned()),
            (3, "elsewhere".to_owned()),
        ]
    );
}

#[tokio::test]
async fn both_directions_and_the_limit() {
    let (store, index) = loaded().await;
    let mid = symbol_id(&store, index, "app::b::mid").await;
    let both = DepsQuery::parse(mid, Direction::Both, vec![EdgeKind::Calls], None, None).unwrap();
    let found = store.dependencies(index, &both).await.unwrap();
    let mut names: Vec<_> = found
        .iter()
        .map(|dependency| {
            format!(
                "{}>{}",
                dependency.from.qualified_name, dependency.target_name
            )
        })
        .collect();
    names.sort();
    assert_eq!(
        names,
        vec!["app::a::other>mid", "app::a::top>mid", "app::b::mid>leaf"]
    );
    let limited = DepsQuery::parse(mid, Direction::Both, Vec::new(), Some(3), Some(2)).unwrap();
    assert_eq!(store.dependencies(index, &limited).await.unwrap().len(), 2);
}

#[tokio::test]
async fn symbols_are_found_by_part_of_a_name_or_qualified_name() {
    let (store, index) = loaded().await;
    let find = |text: &str, kinds: Vec<SymbolKind>, limit: Option<u32>| {
        let store = store.clone();
        let query = SymbolQuery::parse(text, kinds, limit).unwrap();
        async move {
            store
                .find_symbols(index, &query)
                .await
                .unwrap()
                .into_iter()
                .map(|found| found.site.qualified_name)
                .collect::<Vec<_>>()
        }
    };
    assert_eq!(find("lea", Vec::new(), None).await, vec!["app::c::leaf"]);
    assert_eq!(
        find("app::b", Vec::new(), None).await,
        vec!["app::b", "app::b::mid", "app::b::Mid"]
    );
    // the exact name comes first, then the shorter paths
    assert_eq!(
        find("mid", Vec::new(), None).await,
        vec!["app::b::mid", "app::b::Mid"]
    );
    assert_eq!(
        find("mid", vec![SymbolKind::Struct], None).await,
        vec!["app::b::Mid"]
    );
    assert_eq!(find("app", Vec::new(), Some(2)).await.len(), 2);
    // under three characters the start of a name matches
    assert_eq!(find("to", Vec::new(), None).await, vec!["app::a::top"]);
    assert!(find("nothing", Vec::new(), None).await.is_empty());
    // characters with a meaning in the search syntax are text
    assert!(find("a\"b", Vec::new(), None).await.is_empty());
    assert!(find("100%", Vec::new(), None).await.is_empty());
    assert!(find("_", Vec::new(), None).await.is_empty());
    assert!(find("mid OR leaf*", Vec::new(), None).await.is_empty());
}

#[tokio::test]
async fn a_found_symbol_carries_its_place_signature_and_lines() {
    let (store, index) = loaded().await;
    let query = SymbolQuery::parse("leaf", Vec::new(), None).unwrap();
    let found = store.find_symbols(index, &query).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "leaf");
    assert_eq!(found[0].site.path, "c.rs");
    assert_eq!(found[0].site.kind, SymbolKind::Function);
    assert_eq!((found[0].site.line, found[0].end_line), (1, 3));
    assert_eq!(found[0].signature, "fn leaf()");
}

#[tokio::test]
async fn by_name_references_are_released_so_they_can_be_matched_again() {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let index = index(&store, repository).await.id();
    let user = file(
        "u.rs",
        vec![
            symbol(SymbolKind::Module, "u", "app::u", None),
            symbol(SymbolKind::Function, "run", "app::u::run", Some(0)),
        ],
        vec![call(1, "helper", Some("app::u::helper"), 2)],
    );
    let helper = |path: &str, module: &str| {
        file(
            path,
            vec![
                symbol(SymbolKind::Module, module, &format!("app::{module}"), None),
                symbol(
                    SymbolKind::Function,
                    "helper",
                    &format!("app::{module}::helper"),
                    Some(0),
                ),
            ],
            Vec::new(),
        )
    };
    store
        .replace_files(index, &[], &[user, helper("h1.rs", "h1")])
        .await
        .unwrap();
    resolve(&store, index).await;
    let run = symbol_id(&store, index, "app::u::run").await;
    let out = DepsQuery::parse(run, Direction::Out, Vec::new(), None, None).unwrap();
    let first = store.dependencies(index, &out).await.unwrap();
    assert_eq!(first[0].resolution, Some(Resolution::ByName));
    assert_eq!(
        first[0].to.as_ref().unwrap().qualified_name,
        "app::h1::helper"
    );
    // a second helper makes the name ambiguous: release, then nothing matches
    store
        .replace_files(index, &[], &[helper("h2.rs", "h2")])
        .await
        .unwrap();
    assert_eq!(
        store
            .release_by_name(index, &["helper".to_owned()])
            .await
            .unwrap(),
        1
    );
    assert_eq!(resolve(&store, index).await, 0);
    let second = store.dependencies(index, &out).await.unwrap();
    assert!(second[0].to.is_none());
    assert_eq!(second[0].resolution, None);
    assert_eq!(
        store
            .release_by_name(index, &["helper".to_owned()])
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn open_references_come_in_pages_after_a_position() {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let index = index(&store, repository).await.id();
    let open = file(
        "a.rs",
        vec![
            symbol(SymbolKind::Module, "a", "app::a", None),
            symbol(SymbolKind::Function, "run", "app::a::run", Some(0)),
        ],
        vec![
            call(1, "one", Some("app::a::one"), 2),
            call(1, "two", Some("app::a::two"), 3),
            call(1, "three", Some("app::a::three"), 4),
        ],
    );
    store.replace_files(index, &[], &[open]).await.unwrap();
    let first = store.unresolved(index, None, 2).await.unwrap();
    let names: Vec<_> = first.iter().map(|edge| edge.target_name.as_str()).collect();
    assert_eq!(names, vec!["one", "two"]);
    let rest = store.unresolved(index, Some(first[1].id), 2).await.unwrap();
    assert_eq!(rest.len(), 1);
    assert_eq!(rest[0].target_name, "three");
    assert!(
        store
            .unresolved(index, Some(rest[0].id), 2)
            .await
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn indexes_left_indexing_are_failed_at_start_and_others_stay() {
    let store = Store::in_memory().await.unwrap();
    let first = repository(&store, 1).await;
    let second = repository(&store, 2).await;
    let busy = index(&store, first).await;
    let claimed = busy
        .claimed("/work/arches", Timestamp::from_millis(2))
        .unwrap();
    assert!(store.save(&claimed, busy.version()).await.unwrap());
    let idle = index(&store, second).await;
    assert_eq!(
        store.interrupted(Timestamp::from_millis(5)).await.unwrap(),
        1
    );
    let reset = store.find(first).await.unwrap().unwrap();
    assert_eq!(reset.state(), IndexState::Failed);
    assert!(
        reset
            .record()
            .last_error
            .as_deref()
            .unwrap()
            .contains("restart")
    );
    assert_eq!(store.find(second).await.unwrap(), Some(idle));
    assert_eq!(
        store.interrupted(Timestamp::from_millis(6)).await.unwrap(),
        0
    );
}

/// The plan SQLite makes for `sql`, as one line.
async fn plan(store: &Store, sql: &str) -> String {
    let rows = sqlx::query(sqlx::AssertSqlSafe(format!("EXPLAIN QUERY PLAN {sql}")))
        .fetch_all(&store.writer)
        .await
        .unwrap();
    rows.iter()
        .map(|row| sqlx::Row::get::<String, _>(row, "detail"))
        .collect::<Vec<_>>()
        .join("; ")
}

#[tokio::test]
async fn the_lookups_the_tools_make_use_their_indexes() {
    let store = Store::in_memory().await.unwrap();
    let lookups = [
        (
            "SELECT id FROM code_edges WHERE from_symbol IN (SELECT value FROM json_each('[1]')) AND kind = 'calls'",
            "ix_code_edges_from",
        ),
        (
            "SELECT id FROM code_edges WHERE to_symbol IN (SELECT value FROM json_each('[1]')) AND kind = 'calls'",
            "ix_code_edges_to",
        ),
        (
            "SELECT id FROM code_symbols WHERE parent_id = 1",
            "ix_code_symbols_parent",
        ),
        (
            "SELECT id FROM code_edges INDEXED BY ix_code_edges_open
             WHERE index_id = 1 AND to_symbol IS NULL AND match_mode = 0 AND id > 5 ORDER BY id LIMIT 10",
            "ix_code_edges_open",
        ),
        (
            "SELECT id FROM code_edges WHERE index_id = 1 AND resolution = 'by-name' AND target_name = 'x'",
            "ix_code_edges_by_name",
        ),
        (
            "SELECT id FROM code_files WHERE index_id = 1 AND path = 'a.rs'",
            "sqlite_autoindex_code_files_1",
        ),
        (
            "UPDATE code_edges SET to_symbol = j.symbol, resolution = j.resolution
             FROM (SELECT json_extract(value, '$[0]') AS edge, json_extract(value, '$[1]') AS symbol,
                          json_extract(value, '$[2]') AS resolution FROM json_each('[]')) AS j
             WHERE code_edges.id = j.edge",
            "SEARCH code_edges USING INTEGER PRIMARY KEY",
        ),
    ];
    for (sql, index) in lookups {
        let used = plan(&store, sql).await;
        assert!(used.contains(index), "{sql}: {used}");
    }
}

#[tokio::test]
async fn a_file_with_a_very_deep_symbol_chain_can_be_replaced_and_removed() {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let index = index(&store, repository).await.id();
    let chain: Vec<_> = (0..3000_usize)
        .map(|at| {
            symbol(
                SymbolKind::Module,
                "m",
                &format!("app::m{at}"),
                at.checked_sub(1),
            )
        })
        .collect();
    let deep = file("deep.rs", chain, Vec::new());
    store
        .replace_files(index, &[], std::slice::from_ref(&deep))
        .await
        .unwrap();
    assert_eq!(store.counts(index).await.unwrap().symbols, 3000);
    store
        .replace_files(index, &[], std::slice::from_ref(&deep))
        .await
        .unwrap();
    store
        .replace_files(index, &["deep.rs".to_owned()], &[])
        .await
        .unwrap();
    assert_eq!(store.counts(index).await.unwrap().symbols, 0);
}

#[tokio::test]
async fn ids_of_dropped_symbols_are_never_given_to_others() {
    let (store, index) = loaded().await;
    let before: Vec<_> = store.symbols(index).await.unwrap();
    let highest = before.iter().map(|symbol| symbol.id).max().unwrap();
    // the file holding the highest ids is the one replaced
    let again = chain().pop().unwrap();
    store.replace_files(index, &[], &[again]).await.unwrap();
    let after = store.symbols(index).await.unwrap();
    let fresh: Vec<_> = after
        .iter()
        .filter(|symbol| symbol.qualified_name.starts_with("app::c"))
        .map(|symbol| symbol.id)
        .collect();
    assert_eq!(fresh.len(), 2);
    assert!(
        fresh.iter().all(|id| *id > highest),
        "{fresh:?} > {highest:?}"
    );
    // and after the file is gone altogether the next file does not slip under either
    store
        .replace_files(index, &["c.rs".to_owned()], &[])
        .await
        .unwrap();
    store
        .replace_files(index, &[], &[chain().pop().unwrap()])
        .await
        .unwrap();
    let last = store.symbols(index).await.unwrap();
    let newest = last
        .iter()
        .filter(|symbol| symbol.qualified_name.starts_with("app::c"))
        .map(|symbol| symbol.id)
        .min()
        .unwrap();
    assert!(newest > *fresh.iter().max().unwrap());
}

#[tokio::test]
async fn references_that_can_only_leave_the_repository_are_not_offered_for_matching() {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let index = index(&store, repository).await.id();
    let outside = file(
        "a.rs",
        vec![
            symbol(SymbolKind::Module, "a", "app::a", None),
            symbol(SymbolKind::Function, "run", "app::a::run", Some(0)),
        ],
        vec![
            call(1, "sqlx::query", None, 2),
            call(1, "local", Some("app::a::local"), 3),
            call(1, "method", None, 4),
            ParsedEdge {
                from: 1,
                kind: EdgeKind::Imports,
                target_name: "react".to_owned(),
                target_path: None,
                line: 5,
            },
        ],
    );
    store.replace_files(index, &[], &[outside]).await.unwrap();
    let offered = store.unresolved(index, None, 100).await.unwrap();
    let names: Vec<_> = offered
        .iter()
        .map(|edge| edge.target_name.as_str())
        .collect();
    assert_eq!(names, vec!["local"]);
    assert_eq!(offered[0].language, CodeLanguage::Rust);
    assert_eq!(store.counts(index).await.unwrap().edges, 4);
    // a package or an outside path is 1, a method on an unknown receiver 2
    let modes: Vec<(String, i64)> =
        sqlx::query_as("SELECT target_name, match_mode FROM code_edges ORDER BY id")
            .fetch_all(&store.writer)
            .await
            .unwrap();
    assert_eq!(
        modes,
        vec![
            ("sqlx::query".to_owned(), 1),
            ("local".to_owned(), 0),
            ("method".to_owned(), 2),
            ("react".to_owned(), 1),
        ]
    );
}

#[tokio::test]
async fn both_directions_at_depth_two_keep_what_leaves_apart_from_what_arrives() {
    let (store, index) = loaded().await;
    // mid is called by top and other and calls leaf; leaf calls top and elsewhere
    let mid = symbol_id(&store, index, "app::b::mid").await;
    let both =
        DepsQuery::parse(mid, Direction::Both, vec![EdgeKind::Calls], Some(2), None).unwrap();
    let found = store.dependencies(index, &both).await.unwrap();
    let steps: Vec<_> = found
        .iter()
        .map(|dependency| {
            format!(
                "{} {}>{}",
                dependency.depth, dependency.from.qualified_name, dependency.target_name
            )
        })
        .collect();
    // step two out follows leaf's calls and step two in the callers of top and other
    assert_eq!(
        steps,
        vec![
            "1 app::b::mid>leaf",
            "1 app::a::top>mid",
            "1 app::a::other>mid",
            "2 app::c::leaf>top",
            "2 app::c::leaf>elsewhere",
            "2 app::c::leaf>top",
        ]
    );
}
