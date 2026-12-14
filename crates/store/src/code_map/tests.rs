#![allow(clippy::assert_is_empty, reason = "tests state emptiness directly")]

use nullradix_app::code_map::CodeIndexRepository;
use nullradix_domain::{
    CodeIndex, CodeIndexId, CodeLanguage, DepsQuery, Direction, EdgeKind, Id, IndexCounts,
    IndexStamp, IndexState, IndexedFile, ParsedEdge, ParsedFile, ParsedSymbol, Repository,
    Resolution, Resolver, SymbolId, SymbolKind, SymbolQuery, Timestamp, Version, symbol_body_hash,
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
        body_hash: symbol_body_hash(qualified.as_bytes()),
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
async fn the_body_hash_of_a_symbol_is_stored_with_it() {
    let (store, _) = loaded().await;
    let rows: Vec<(String, Option<String>)> =
        sqlx::query_as("SELECT qualified_name, body_hash FROM code_symbols ORDER BY id")
            .fetch_all(&store.reader)
            .await
            .unwrap();
    assert!(!rows.is_empty());
    for (qualified, hash) in rows {
        assert_eq!(
            hash,
            Some(symbol_body_hash(qualified.as_bytes())),
            "{qualified}"
        );
    }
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

fn stamp() -> IndexStamp {
    IndexStamp::new("c1|10|99", "rust=1").unwrap()
}

#[tokio::test]
async fn a_stamp_is_kept_with_the_finished_index_and_dropped_by_the_next_claim() {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let first = index(&store, repository).await;
    let now = Timestamp::from_millis(2);
    let claimed = first.claimed("/work/arches", now).unwrap();
    assert!(store.save(&claimed, first.version()).await.unwrap());
    let finished = claimed.finished(Some("abcd"), IndexCounts::default(), Some(stamp()), now);
    assert!(store.save(&finished, claimed.version()).await.unwrap());
    let stored = store.find(repository).await.unwrap().unwrap();
    assert_eq!(stored.record().stamp, Some(stamp()));
    assert!(stored.is_unchanged("/work/arches", &stamp()));
    let again = stored.claimed("/work/arches", now).unwrap();
    assert!(store.save(&again, stored.version()).await.unwrap());
    assert_eq!(
        store
            .find(repository)
            .await
            .unwrap()
            .unwrap()
            .record()
            .stamp,
        None
    );
}

#[tokio::test]
async fn a_stamp_is_stored_whole_or_not_at_all() {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let first = index(&store, repository).await;
    for half in [
        "UPDATE code_indexes SET stamp_fingerprint = 'c1|10|99' WHERE id = ?",
        "UPDATE code_indexes SET stamp_extractors = 'rust=1' WHERE id = ?",
    ] {
        let refused = sqlx::query(half)
            .bind(first.id().value())
            .execute(&store.writer)
            .await;
        assert!(refused.is_err(), "{half}");
    }
    let whole = sqlx::query(
        "UPDATE code_indexes SET stamp_fingerprint = 'c1|10|99', stamp_extractors = 'rust=1'
         WHERE id = ?",
    )
    .bind(first.id().value())
    .execute(&store.writer)
    .await;
    assert!(whole.is_ok());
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
    assert_eq!(store.forget_files(index, 10).await.unwrap(), 3);
    let counts = store.counts(index).await.unwrap();
    assert_eq!((counts.files, counts.symbols, counts.edges), (0, 0, 0));
    assert!(store.files(index).await.unwrap().is_empty());
    assert_eq!(store.forget_files(index, 10).await.unwrap(), 0);
}

#[tokio::test]
async fn forgetting_files_stops_at_the_limit_and_takes_only_what_it_counts() {
    let (store, index) = loaded().await;
    assert_eq!(store.forget_files(index, 2).await.unwrap(), 2);
    let left = store.files(index).await.unwrap();
    assert_eq!(left.len(), 1);
    // what remains is whole: its symbols and references are still there
    let counts = store.counts(index).await.unwrap();
    assert!(counts.symbols > 0 && counts.edges > 0);
    assert_eq!(store.forget_files(index, 2).await.unwrap(), 1);
    assert_eq!(store.counts(index).await.unwrap().symbols, 0);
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
            "SELECT id FROM code_edges WHERE index_id = 1 AND match_mode = 2 AND to_symbol IS NULL AND kind = 'calls' AND target_name = 'x' ORDER BY id LIMIT 10",
            "ix_code_edges_name_only",
        ),
        (
            "SELECT id FROM code_files WHERE index_id = 1 AND path = 'a.rs'",
            "sqlite_autoindex_code_files_1",
        ),
        (
            "SELECT id FROM code_files WHERE index_id = 1 AND path >= 'src/' AND path < 'src0'",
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
    // the index lists the references of one name in edge order, so no sort follows
    let sorted = plan(
        &store,
        "SELECT id FROM code_edges WHERE index_id = 1 AND match_mode = 2 AND target_name = 'x' ORDER BY id",
    )
    .await;
    assert!(!sorted.contains("TEMP B-TREE"), "{sorted}");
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

fn placed(
    kind: SymbolKind,
    name: &str,
    qualified: &str,
    parent: Option<usize>,
    lines: (u32, u32),
) -> ParsedSymbol {
    ParsedSymbol {
        start_line: lines.0,
        end_line: lines.1,
        signature: format!("{} {name}", kind.as_str()),
        ..symbol(kind, name, qualified, parent)
    }
}

fn with_language(mut file: IndexedFile, language: CodeLanguage) -> IndexedFile {
    file.language = language;
    file
}

/// A small repository: `src/api`, `src/app`, `src/app/store`, the neighbours `src-extra`, `src0`.
fn tree() -> Vec<IndexedFile> {
    let mut all = tree_callers();
    all.extend(tree_services());
    all
}

/// The file at the root and the two that call the service.
fn tree_callers() -> Vec<IndexedFile> {
    vec![
        file(
            "main.rs",
            vec![placed(
                SymbolKind::Module,
                "main",
                "app::main",
                None,
                (1, 9),
            )],
            Vec::new(),
        ),
        file(
            "src/api/routes.rs",
            vec![
                placed(
                    SymbolKind::Module,
                    "routes",
                    "app::api::routes",
                    None,
                    (1, 40),
                ),
                placed(
                    SymbolKind::Function,
                    "handle",
                    "app::api::routes::handle",
                    Some(0),
                    (5, 20),
                ),
            ],
            vec![
                call(1, "run", Some("app::app::service::Service::run"), 7),
                // a call on a receiver of unknown type: only its bare name is known
                call(1, "run", None, 9),
                call(1, "tokio::spawn", None, 11),
                call(1, "nowhere", Some("nowhere::gone"), 12),
            ],
        ),
        file(
            "src/api/auth.rs",
            vec![
                placed(SymbolKind::Module, "auth", "app::api::auth", None, (1, 30)),
                placed(
                    SymbolKind::Function,
                    "check",
                    "app::api::auth::check",
                    Some(0),
                    (3, 12),
                ),
            ],
            vec![call(1, "run", Some("app::app::service::Service::run"), 6)],
        ),
    ]
}

/// The service and its store, and the folders next to `src`.
fn tree_services() -> Vec<IndexedFile> {
    vec![
        file(
            "src/app/service.rs",
            vec![
                placed(
                    SymbolKind::Module,
                    "service",
                    "app::app::service",
                    None,
                    (1, 60),
                ),
                placed(
                    SymbolKind::Struct,
                    "Service",
                    "app::app::service::Service",
                    Some(0),
                    (3, 50),
                ),
                placed(
                    SymbolKind::Method,
                    "run",
                    "app::app::service::Service::run",
                    Some(1),
                    (10, 30),
                ),
            ],
            vec![
                call(2, "get", Some("app::app::store::db::get"), 14),
                call(2, "push", None, 16),
            ],
        ),
        file(
            "src/app/store/db.rs",
            vec![
                placed(
                    SymbolKind::Module,
                    "db",
                    "app::app::store::db",
                    None,
                    (1, 20),
                ),
                placed(
                    SymbolKind::Function,
                    "get",
                    "app::app::store::db::get",
                    Some(0),
                    (4, 8),
                ),
            ],
            Vec::new(),
        ),
        file(
            "src-extra/lib.rs",
            vec![placed(
                SymbolKind::Module,
                "lib",
                "app::extra",
                None,
                (1, 2),
            )],
            Vec::new(),
        ),
        with_language(
            file(
                "src0/x.py",
                vec![placed(SymbolKind::Module, "x", "app.x", None, (1, 2))],
                Vec::new(),
            ),
            CodeLanguage::Python,
        ),
    ]
}

async fn mapped() -> (Store, CodeIndexId) {
    let store = Store::in_memory().await.unwrap();
    let repository = repository(&store, 1).await;
    let index = index(&store, repository).await.id();
    store.replace_files(index, &[], &tree()).await.unwrap();
    resolve(&store, index).await;
    (store, index)
}

mod views {
    use nullradix_app::code_query::CodeViewRepository;
    use nullradix_domain::{EdgeEnd, EntryKind, ModuleLink, ModuleLinks, SymbolLookup};

    use super::*;

    fn named(text: &str) -> SymbolLookup {
        SymbolLookup::Named(text.to_owned())
    }

    async fn qualified(
        store: &Store,
        index: CodeIndexId,
        lookup: &SymbolLookup,
        limit: u32,
    ) -> Vec<String> {
        store
            .lookup(index, lookup, limit)
            .await
            .unwrap()
            .into_iter()
            .map(|symbol| symbol.site.qualified_name)
            .collect()
    }

    #[tokio::test]
    async fn a_lookup_names_exact_names_qualified_names_and_places_only() {
        let (store, index) = mapped().await;
        // a name, of three characters or more through the trigram index and below it by scan
        assert_eq!(
            qualified(&store, index, &named("get"), 10).await,
            vec!["app::app::store::db::get"]
        );
        assert_eq!(
            qualified(&store, index, &named("db"), 10).await,
            vec!["app::app::store::db"]
        );
        // a part of a name is no name
        assert!(qualified(&store, index, &named("ge"), 10).await.is_empty());
        assert!(
            qualified(&store, index, &named("rout"), 10)
                .await
                .is_empty()
        );
        assert_eq!(
            qualified(&store, index, &named("app::api::auth::check"), 10).await,
            vec!["app::api::auth::check"]
        );
        // text with a meaning in the search syntax is text
        assert!(
            qualified(&store, index, &named("run\" OR get"), 10)
                .await
                .is_empty()
        );
        let at = |path: &str, line: u32| SymbolLookup::At {
            path: path.to_owned(),
            line,
        };
        assert_eq!(
            qualified(&store, index, &at("src/app/service.rs", 10), 10).await,
            vec!["app::app::service::Service::run"]
        );
        assert!(
            qualified(&store, index, &at("src/app/service.rs", 11), 10)
                .await
                .is_empty()
        );
        assert!(
            qualified(&store, index, &at("nothing.rs", 1), 10)
                .await
                .is_empty()
        );
        let found = store.lookup(index, &named("run"), 10).await.unwrap();
        assert_eq!((found[0].site.line, found[0].end_line), (10, 30));
        assert_eq!(found[0].signature, "method run");
    }

    #[tokio::test]
    async fn a_lookup_is_bounded_and_puts_the_qualified_match_first() {
        let (store, index) = mapped().await;
        let twin = |path: &str, qualified: &str| {
            file(
                path,
                vec![placed(SymbolKind::Function, "dup", qualified, None, (1, 2))],
                Vec::new(),
            )
        };
        store
            .replace_files(
                index,
                &[],
                &[twin("a.rs", "app::a::dup"), twin("b.rs", "dup")],
            )
            .await
            .unwrap();
        assert_eq!(
            qualified(&store, index, &named("dup"), 10).await,
            vec!["dup", "app::a::dup"]
        );
        assert_eq!(
            qualified(&store, index, &named("dup"), 1).await,
            vec!["dup"]
        );
    }

    #[tokio::test]
    async fn name_only_callers_are_kept_apart_from_exact_ones() {
        let (store, index) = mapped().await;
        let run = symbol_id(&store, index, "app::app::service::Service::run").await;
        let exact = store
            .dependencies(
                index,
                &DepsQuery::parse(run, Direction::In, vec![EdgeKind::Calls], None, None).unwrap(),
            )
            .await
            .unwrap();
        let mut callers: Vec<_> = exact
            .iter()
            .map(|dependency| (dependency.from.qualified_name.as_str(), dependency.end))
            .collect();
        callers.sort_unstable_by_key(|(name, _)| *name);
        assert_eq!(
            callers,
            vec![
                ("app::api::auth::check", EdgeEnd::Symbol),
                ("app::api::routes::handle", EdgeEnd::Symbol)
            ]
        );
        // the call on an unknown receiver is a caller of nobody and is read on its own
        assert!(exact.iter().all(|dependency| dependency.line != 9));
        let name_only = store.name_only_callers(index, "run", 10).await.unwrap();
        assert_eq!(name_only.len(), 1);
        let caller = &name_only[0];
        assert_eq!(caller.from.qualified_name, "app::api::routes::handle");
        assert_eq!(
            (caller.from.path.as_str(), caller.line),
            ("src/api/routes.rs", 9)
        );
        assert_eq!(caller.end, EdgeEnd::NameOnly);
        assert!(caller.to.is_none() && caller.resolution.is_none());
        assert!(!caller.proven, "a name-only caller is never proven");
        assert_eq!(caller.kind, EdgeKind::Calls);
        assert!(
            store
                .name_only_callers(index, "nothing", 10)
                .await
                .unwrap()
                .is_empty()
        );
        // an outside path is no method call of that name
        assert!(
            store
                .name_only_callers(index, "tokio::spawn", 10)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn name_only_callers_are_bounded() {
        let (store, index) = mapped().await;
        let many: Vec<_> = (0..5).map(|at| call(1, "run", None, 20 + at)).collect();
        let user = file(
            "src/api/many.rs",
            vec![
                placed(SymbolKind::Module, "many", "app::api::many", None, (1, 40)),
                placed(
                    SymbolKind::Function,
                    "go",
                    "app::api::many::go",
                    Some(0),
                    (2, 30),
                ),
            ],
            many,
        );
        store.replace_files(index, &[], &[user]).await.unwrap();
        assert_eq!(
            store
                .name_only_callers(index, "run", 3)
                .await
                .unwrap()
                .len(),
            3
        );
        assert_eq!(
            store
                .name_only_callers(index, "run", 10)
                .await
                .unwrap()
                .len(),
            6
        );
    }

    #[tokio::test]
    async fn what_a_symbol_refers_to_says_where_each_reference_ends() {
        let (store, index) = mapped().await;
        let handle = symbol_id(&store, index, "app::api::routes::handle").await;
        let out = store
            .dependencies(
                index,
                &DepsQuery::parse(handle, Direction::Out, Vec::new(), None, None).unwrap(),
            )
            .await
            .unwrap();
        let ends: Vec<(&str, EdgeEnd, Option<Resolution>)> = out
            .iter()
            .map(|dependency| {
                (
                    dependency.target_name.as_str(),
                    dependency.end,
                    dependency.resolution,
                )
            })
            .collect();
        assert_eq!(
            ends,
            vec![
                ("run", EdgeEnd::Symbol, Some(Resolution::Exact)),
                ("run", EdgeEnd::NameOnly, None),
                ("tokio::spawn", EdgeEnd::External, None),
                ("nowhere", EdgeEnd::Unmatched, None),
            ]
        );
        assert!(out[0].to.is_some());
        assert!(out[1..].iter().all(|dependency| dependency.to.is_none()));
    }

    #[tokio::test]
    async fn a_reference_found_by_name_is_marked_so() {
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
        let helper = file(
            "h.rs",
            vec![
                symbol(SymbolKind::Module, "h", "app::h", None),
                symbol(SymbolKind::Function, "helper", "app::h::helper", Some(0)),
            ],
            Vec::new(),
        );
        store
            .replace_files(index, &[], &[user, helper])
            .await
            .unwrap();
        resolve(&store, index).await;
        let run = symbol_id(&store, index, "app::u::run").await;
        let out = store
            .dependencies(
                index,
                &DepsQuery::parse(run, Direction::Out, Vec::new(), None, None).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(out[0].resolution, Some(Resolution::ByName));
        assert_eq!(out[0].end, EdgeEnd::Symbol);
    }

    #[tokio::test]
    async fn a_step_after_a_by_name_step_is_not_proven_in_either_direction() {
        let store = Store::in_memory().await.unwrap();
        let repository = repository(&store, 1).await;
        let index = index(&store, repository).await.id();
        let module =
            |name: &str, qualified: &str| symbol(SymbolKind::Module, name, qualified, None);
        let function =
            |name: &str, qualified: &str| symbol(SymbolKind::Function, name, qualified, Some(0));
        // `guess` names a path that does not exist, so only the name finds `helper`
        let guess = file(
            "g.rs",
            vec![module("g", "app::g"), function("guess", "app::g::guess")],
            vec![call(1, "helper", Some("app::g::helper"), 2)],
        );
        let sure = file(
            "s.rs",
            vec![module("s", "app::s"), function("sure", "app::s::sure")],
            vec![call(1, "helper", Some("app::h::helper"), 2)],
        );
        let helper = file(
            "h.rs",
            vec![module("h", "app::h"), function("helper", "app::h::helper")],
            vec![call(1, "leaf", Some("app::l::leaf"), 2)],
        );
        let leaf = file(
            "l.rs",
            vec![module("l", "app::l"), function("leaf", "app::l::leaf")],
            Vec::new(),
        );
        store
            .replace_files(index, &[], &[guess, sure, helper, leaf])
            .await
            .unwrap();
        resolve(&store, index).await;
        let walk = |symbol: SymbolId, direction: Direction| {
            let store = store.clone();
            async move {
                store
                    .dependencies(
                        index,
                        &DepsQuery::parse(symbol, direction, Vec::new(), Some(2), None).unwrap(),
                    )
                    .await
                    .unwrap()
                    .iter()
                    .map(|dependency| {
                        (
                            dependency.depth,
                            dependency.from.qualified_name.clone(),
                            dependency.target_name.clone(),
                            dependency.resolution,
                            dependency.proven,
                        )
                    })
                    .collect::<Vec<_>>()
            }
        };
        let tuple = |depth: u8, from: &str, target: &str, resolution: Resolution, proven: bool| {
            (
                depth,
                from.to_owned(),
                target.to_owned(),
                Some(resolution),
                proven,
            )
        };

        let guess_id = symbol_id(&store, index, "app::g::guess").await;
        assert_eq!(
            walk(guess_id, Direction::Out).await,
            vec![
                tuple(1, "app::g::guess", "helper", Resolution::ByName, false),
                tuple(2, "app::h::helper", "leaf", Resolution::Exact, false),
            ]
        );
        let sure_id = symbol_id(&store, index, "app::s::sure").await;
        assert_eq!(
            walk(sure_id, Direction::Out).await,
            vec![
                tuple(1, "app::s::sure", "helper", Resolution::Exact, true),
                tuple(2, "app::h::helper", "leaf", Resolution::Exact, true),
            ]
        );
        let leaf_id = symbol_id(&store, index, "app::l::leaf").await;
        assert_eq!(
            walk(leaf_id, Direction::In).await,
            vec![
                tuple(1, "app::h::helper", "leaf", Resolution::Exact, true),
                tuple(2, "app::g::guess", "helper", Resolution::ByName, false),
                tuple(2, "app::s::sure", "helper", Resolution::Exact, true),
            ]
        );
    }

    #[tokio::test]
    async fn a_symbol_first_reached_by_name_is_proven_by_a_longer_exact_path() {
        let store = Store::in_memory().await.unwrap();
        let repository = repository(&store, 1).await;
        let index = index(&store, repository).await.id();
        let module =
            |name: &str, qualified: &str| symbol(SymbolKind::Module, name, qualified, None);
        let function =
            |name: &str, qualified: &str| symbol(SymbolKind::Function, name, qualified, Some(0));
        let file_of = |name: &str, calls: Vec<ParsedEdge>| {
            file(
                &format!("{name}.rs"),
                vec![
                    module(name, &format!("app::{name}")),
                    function(name, &format!("app::{name}::{name}")),
                ],
                calls,
            )
        };
        // x reaches t by name at once and exactly through y; the files come in edge order
        let files = [
            file_of("w", vec![call(1, "x", Some("app::x::x"), 2)]),
            file_of(
                "x",
                vec![
                    call(1, "t", Some("app::x::t"), 2),
                    call(1, "y", Some("app::y::y"), 3),
                ],
            ),
            file_of("t", vec![call(1, "leaf", Some("app::leaf::leaf"), 2)]),
            file_of("y", vec![call(1, "t", Some("app::t::t"), 2)]),
            file_of("leaf", Vec::new()),
        ];
        store.replace_files(index, &[], &files).await.unwrap();
        resolve(&store, index).await;
        let walk = |symbol: SymbolId, direction: Direction| {
            let store = store.clone();
            async move {
                store
                    .dependencies(
                        index,
                        &DepsQuery::parse(symbol, direction, Vec::new(), Some(2), None).unwrap(),
                    )
                    .await
                    .unwrap()
                    .iter()
                    .map(|dependency| {
                        (
                            dependency.depth,
                            dependency.from.qualified_name.clone(),
                            dependency.target_name.clone(),
                            dependency.resolution,
                            dependency.proven,
                        )
                    })
                    .collect::<Vec<_>>()
            }
        };
        let tuple = |depth: u8, from: &str, target: &str, resolution: Resolution, proven: bool| {
            (
                depth,
                from.to_owned(),
                target.to_owned(),
                Some(resolution),
                proven,
            )
        };

        let x = symbol_id(&store, index, "app::x::x").await;
        assert_eq!(
            walk(x, Direction::Out).await,
            vec![
                tuple(1, "app::x::x", "t", Resolution::ByName, false),
                tuple(1, "app::x::x", "y", Resolution::Exact, true),
                tuple(2, "app::t::t", "leaf", Resolution::Exact, true),
                tuple(2, "app::y::y", "t", Resolution::Exact, true),
            ]
        );
        let t = symbol_id(&store, index, "app::t::t").await;
        assert_eq!(
            walk(t, Direction::In).await,
            vec![
                tuple(1, "app::x::x", "t", Resolution::ByName, false),
                tuple(1, "app::y::y", "t", Resolution::Exact, true),
                tuple(2, "app::w::w", "x", Resolution::Exact, true),
                tuple(2, "app::x::x", "y", Resolution::Exact, true),
            ]
        );
    }

    #[tokio::test]
    async fn modules_are_the_folders_with_their_files_and_symbols_in_name_order() {
        let (store, index) = mapped().await;
        let all = store.modules(index, None, 50).await.unwrap();
        let rows: Vec<(&str, u64, u64)> = all
            .iter()
            .map(|module| (module.folder.as_str(), module.files, module.symbols))
            .collect();
        // src holds no file of its own, so it is no module
        assert_eq!(
            rows,
            vec![
                (".", 1, 1),
                ("src-extra", 1, 1),
                ("src/api", 2, 4),
                ("src/app", 1, 3),
                ("src/app/store", 1, 2),
                ("src0", 1, 1),
            ]
        );
    }

    #[tokio::test]
    async fn modules_come_in_pages_after_a_folder() {
        let (store, index) = mapped().await;
        let first = store.modules(index, None, 2).await.unwrap();
        assert_eq!(first.len(), 2);
        let after = first.last().unwrap().folder.clone();
        let rest = store.modules(index, Some(&after), 50).await.unwrap();
        assert_eq!(first.len() + rest.len(), 6);
        assert!(rest.iter().all(|module| module.folder > after));
        assert!(
            store
                .modules(index, Some("zzz"), 50)
                .await
                .unwrap()
                .is_empty()
        );
    }

    fn link(from: &str, to: &str, edges: u64) -> ModuleLink {
        ModuleLink {
            from: from.to_owned(),
            to: to.to_owned(),
            edges,
        }
    }

    #[tokio::test]
    async fn modules_link_by_exact_references_between_folders_only() {
        let (store, index) = mapped().await;
        let folders = vec![
            "src/api".to_owned(),
            "src/app".to_owned(),
            "src0".to_owned(),
        ];
        let links = store.module_links(index, &folders, 8).await.unwrap();
        // calls from src/api into src/app and from src/app into its store; the rest lead nowhere
        assert_eq!(
            links.links,
            vec![
                link("src/api", "src/app", 2),
                link("src/app", "src/app/store", 1)
            ]
        );
        assert_eq!(links.left_out, 0);
        assert_eq!(
            store.module_links(index, &[], 8).await.unwrap(),
            ModuleLinks::default()
        );
        assert!(
            store
                .module_links(index, &["src/app/store".to_owned()], 8)
                .await
                .unwrap()
                .links
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_reference_found_only_by_name_makes_no_link_between_folders() {
        let (store, index) = mapped().await;
        // the module named in the path exists, the item does not: only its name finds the target
        let guess = file(
            "src/api/guess.rs",
            vec![
                placed(SymbolKind::Module, "guess", "app::api::guess", None, (1, 9)),
                placed(
                    SymbolKind::Function,
                    "try_it",
                    "app::api::guess::try_it",
                    Some(0),
                    (2, 8),
                ),
            ],
            vec![call(1, "get", Some("app::api::auth::get"), 5)],
        );
        store.replace_files(index, &[], &[guess]).await.unwrap();
        resolve(&store, index).await;
        let try_it = symbol_id(&store, index, "app::api::guess::try_it").await;
        let out = store
            .dependencies(
                index,
                &DepsQuery::parse(try_it, Direction::Out, Vec::new(), None, None).unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(out[0].resolution, Some(Resolution::ByName));
        assert_eq!(
            out[0].to.as_ref().unwrap().qualified_name,
            "app::app::store::db::get"
        );
        let links = store
            .module_links(index, &["src/api".to_owned()], 8)
            .await
            .unwrap();
        assert_eq!(links.links, vec![link("src/api", "src/app", 2)]);
    }

    #[tokio::test]
    async fn module_links_keep_the_most_referred_to_folders_within_the_limit() {
        let (store, index) = mapped().await;
        let reach = file(
            "src/api/more.rs",
            vec![
                placed(SymbolKind::Module, "more", "app::api::more", None, (1, 9)),
                placed(
                    SymbolKind::Function,
                    "go",
                    "app::api::more::go",
                    Some(0),
                    (2, 8),
                ),
            ],
            vec![call(1, "get", Some("app::app::store::db::get"), 5)],
        );
        store.replace_files(index, &[], &[reach]).await.unwrap();
        resolve(&store, index).await;
        let folders = vec!["src/api".to_owned()];
        let both = store.module_links(index, &folders, 8).await.unwrap();
        assert_eq!(
            both.links,
            vec![
                link("src/api", "src/app", 2),
                link("src/api", "src/app/store", 1)
            ]
        );
        assert_eq!(both.left_out, 0);
        let top = store.module_links(index, &folders, 1).await.unwrap();
        assert_eq!(top.links, vec![link("src/api", "src/app", 2)]);
        // the one link beyond the limit is counted
        assert_eq!(top.left_out, 1);
    }

    /// A file `dir/stem.rs` whose `go` calls the `go` of `f.rs` in each folder of `calls`.
    fn caller(dir: &str, stem: &str, calls: &[&str]) -> nullradix_domain::IndexedFile {
        file(
            &format!("{dir}/{stem}.rs"),
            vec![
                placed(
                    SymbolKind::Module,
                    stem,
                    &format!("app::{dir}::{stem}"),
                    None,
                    (1, 90),
                ),
                placed(
                    SymbolKind::Function,
                    "go",
                    &format!("app::{dir}::{stem}::go"),
                    Some(0),
                    (2, 89),
                ),
            ],
            calls
                .iter()
                .zip(10_u32..)
                .map(|(target, line)| call(1, "go", Some(&format!("app::{target}::f::go")), line))
                .collect(),
        )
    }

    #[tokio::test]
    async fn a_folder_read_ranks_only_the_links_into_the_folders_it_returns() {
        let (store, index) = mapped().await;
        // b0 refers to zz three times, to b1 twice and to b2 once; zz is not among the first four
        let files = [
            caller("b0", "f", &["zz", "zz", "zz", "b1", "b1", "b2"]),
            caller("b1", "f", &[]),
            // a second file of b1 calls into the first one: no link from a folder to itself
            caller("b1", "g", &["b1", "b1", "b1"]),
            caller("b2", "f", &[]),
            caller("zz", "f", &[]),
        ];
        store.replace_files(index, &[], &files).await.unwrap();
        resolve(&store, index).await;
        let read = store.folder_read(index, 4, 1).await.unwrap();
        let shown: Vec<&str> = read.counts.iter().map(|c| c.folder.as_str()).collect();
        assert_eq!(shown, [".", "b0", "b1", "b2"]);
        assert_eq!(read.total, 10);
        // zz would take the one place per folder; the links into the shown folders rank without it
        assert_eq!(read.links.links, vec![link("b0", "b1", 2)]);
        // b2 is the one link left out; the one into zz is not counted
        assert_eq!(read.links.left_out, 1);
        let wide = store.folder_read(index, 5, 8).await.unwrap();
        assert_eq!(
            wide.links.links,
            vec![link("b0", "b1", 2), link("b0", "b2", 1)]
        );
        assert_eq!(wide.links.left_out, 0);
    }

    #[tokio::test]
    async fn a_folder_read_counts_the_folders_it_did_not_return() {
        let (store, index) = mapped().await;
        let read = store.folder_read(index, 2, 8).await.unwrap();
        let shown: Vec<&str> = read.counts.iter().map(|c| c.folder.as_str()).collect();
        assert_eq!(shown, [".", "src-extra"]);
        assert_eq!(read.total, 6);
        assert_eq!(read.links, ModuleLinks::default());
        let whole = store.folder_read(index, 2000, 8).await.unwrap();
        assert_eq!(whole.counts.len(), 6);
        assert_eq!(whole.total, 6);
        assert_eq!(
            whole.links.links,
            vec![
                link("src/api", "src/app", 2),
                link("src/app", "src/app/store", 1)
            ]
        );
    }

    #[tokio::test]
    async fn the_symbols_of_a_file_come_by_position_with_their_parents() {
        let (store, index) = mapped().await;
        let symbols = store
            .file_symbols(index, "src/app/service.rs", 100)
            .await
            .unwrap()
            .unwrap();
        let names: Vec<(&str, u32)> = symbols
            .iter()
            .map(|symbol| (symbol.name.as_str(), symbol.start_line))
            .collect();
        assert_eq!(names, vec![("service", 1), ("Service", 3), ("run", 10)]);
        assert_eq!(symbols[0].parent, None);
        assert_eq!(symbols[1].parent, Some(symbols[0].id));
        assert_eq!(symbols[2].parent, Some(symbols[1].id));
        assert_eq!(symbols[2].end_line, 30);
        assert_eq!(symbols[2].kind, SymbolKind::Method);
        assert_eq!(symbols[2].signature, "method run");
        let cut = store
            .file_symbols(index, "src/app/service.rs", 2)
            .await
            .unwrap();
        assert_eq!(cut.unwrap().len(), 2);
        // a file the map does not hold is told from a file without symbols
        assert_eq!(
            store.file_symbols(index, "src/app", 100).await.unwrap(),
            None
        );
        assert_eq!(
            store.file_symbols(index, "nothing.rs", 100).await.unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn a_folder_lists_its_files_and_the_folders_below_it() {
        let (store, index) = mapped().await;
        let src = store.folder_entries(index, "src", None, 50).await.unwrap();
        let rows: Vec<(&str, bool, u64, u64)> = src
            .iter()
            .map(|entry| {
                (
                    entry.name.as_str(),
                    entry.kind == EntryKind::Folder,
                    entry.files,
                    entry.symbols,
                )
            })
            .collect();
        // src-extra and src0 are other folders, not parts of src
        assert_eq!(rows, vec![("api", true, 2, 4), ("app", true, 2, 5)]);
        let api = store
            .folder_entries(index, "src/api", None, 50)
            .await
            .unwrap();
        let names: Vec<_> = api.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["auth.rs", "routes.rs"]);
        assert_eq!(api[0].kind, EntryKind::File(CodeLanguage::Rust));
        assert_eq!((api[0].files, api[0].symbols), (1, 2));
        let root = store.folder_entries(index, ".", None, 50).await.unwrap();
        let names: Vec<_> = root.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["main.rs", "src", "src-extra", "src0"]);
        // a folder holding one file is still a folder
        assert_eq!(root[3].kind, EntryKind::Folder);
        assert!(
            store
                .folder_entries(index, "nothing", None, 50)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            store
                .folder_entries(index, "src/api/auth.rs", None, 50)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn a_language_is_told_for_files_only() {
        let (store, index) = mapped().await;
        let python = store.folder_entries(index, "src0", None, 50).await.unwrap();
        assert_eq!(python[0].kind, EntryKind::File(CodeLanguage::Python));
    }

    #[tokio::test]
    async fn the_entries_of_a_folder_come_in_pages_after_a_name() {
        let (store, index) = mapped().await;
        let first = store.folder_entries(index, ".", None, 2).await.unwrap();
        assert_eq!(first.len(), 2);
        let after = first.last().unwrap().name.clone();
        let rest = store
            .folder_entries(index, ".", Some(&after), 50)
            .await
            .unwrap();
        let names: Vec<_> = rest.iter().map(|entry| entry.name.as_str()).collect();
        assert_eq!(names, vec!["src-extra", "src0"]);
        assert!(
            store
                .folder_entries(index, ".", Some("zzz"), 50)
                .await
                .unwrap()
                .is_empty()
        );
    }
}
