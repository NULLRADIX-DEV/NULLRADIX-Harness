#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    clippy::too_many_lines,
    reason = "integration tests fail loudly and read as one story"
)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::interface_settings::{INTERFACE_FEED_ID, InterfaceSettingsService};
use nullradix_app::projects::ProjectService;
use nullradix_app::{ChangeFeed, ChangeOp, ChangeSignal, Entity, SystemClock, UuidV7Generator};
use nullradix_domain::{
    Board, Column, Density, DoneGrouping, FontScale, Id, InterfacePatch, RailHover,
};
use nullradix_store::Store;
use sqlx::SqlitePool;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

struct Fixture {
    service: Arc<InterfaceSettingsService>,
    store: Arc<Store>,
    board: Board,
    raw: SqlitePool,
    _dir: tempfile::TempDir,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .busy_timeout(Duration::from_mins(1)),
        )
        .await
        .unwrap();
    let signal = ChangeSignal::new();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let projects = ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone());
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        common::runners(&store, &signal).await,
        clock.clone(),
        ids,
        signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap();
    let board = boards
        .create(project.id(), "Main", &person)
        .await
        .unwrap()
        .board;
    Fixture {
        service: Arc::new(InterfaceSettingsService::new(store.clone(), clock, signal)),
        store,
        board,
        raw,
        _dir: dir,
    }
}

impl Fixture {
    async fn feed(&self) -> Vec<(Entity, uuid::Uuid, ChangeOp)> {
        self.store
            .changes_since(0, 1000)
            .await
            .unwrap()
            .into_iter()
            .filter(|change| change.entity == Entity::Setting)
            .map(|change| (change.entity, change.entity_id, change.op))
            .collect()
    }
}

#[tokio::test]
async fn nothing_saved_reads_as_the_defaults() {
    let f = fixture().await;
    let state = f.service.get().await.unwrap();
    assert!(!state.saved);
    assert_eq!(
        state.settings,
        nullradix_domain::InterfaceSettings::default()
    );
    assert!(!f.service.claude_usage().await.unwrap());
    assert!(f.feed().await.is_empty());
}

#[tokio::test]
async fn a_patch_is_kept_answered_whole_and_recorded_once_in_the_feed() {
    let f = fixture().await;
    let patch = InterfacePatch {
        density: Some(Density::Compact),
        claude_usage: Some(true),
        ..InterfacePatch::default()
    };
    let saved = f.service.patch(&patch).await.unwrap();
    assert!(saved.saved);
    assert_eq!(saved.settings.density, Density::Compact);
    assert!(saved.settings.claude_usage);
    assert_eq!(saved.settings.font_scale, FontScale::Default);
    assert_eq!(f.service.get().await.unwrap(), saved);
    assert!(f.service.claude_usage().await.unwrap());
    assert_eq!(
        f.feed().await,
        [(Entity::Setting, INTERFACE_FEED_ID, ChangeOp::Update)]
    );

    let again = f.service.patch(&patch).await.unwrap();
    assert_eq!(again, saved);
    assert_eq!(f.feed().await.len(), 1, "an equal patch changes nothing");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn patches_of_different_fields_that_overlap_keep_each_other() {
    let f = fixture().await;
    let patches = [
        InterfacePatch {
            density: Some(Density::Compact),
            ..InterfacePatch::default()
        },
        InterfacePatch {
            font_scale: Some(FontScale::Large),
            ..InterfacePatch::default()
        },
        InterfacePatch {
            hide_not_needed: Some(true),
            ..InterfacePatch::default()
        },
        InterfacePatch {
            hide_in_planning: Some(true),
            ..InterfacePatch::default()
        },
        InterfacePatch {
            done_grouping: Some(DoneGrouping::Spec),
            ..InterfacePatch::default()
        },
        InterfacePatch {
            done_archive_days: Some(30),
            ..InterfacePatch::default()
        },
        InterfacePatch {
            rail_hover: Some(RailHover::Icons),
            ..InterfacePatch::default()
        },
        InterfacePatch {
            folded_columns: Some(BTreeMap::from([(f.board.id(), vec![Column::Blocked])])),
            ..InterfacePatch::default()
        },
    ];
    let writers = patches.map(|patch| {
        let service = f.service.clone();
        tokio::spawn(async move { service.patch(&patch).await })
    });
    for writer in writers {
        writer.await.unwrap().unwrap();
    }
    let state = f.service.get().await.unwrap();
    assert!(state.saved);
    assert_eq!(state.settings.density, Density::Compact);
    assert_eq!(state.settings.font_scale, FontScale::Large);
    assert!(state.settings.hide_not_needed);
    assert!(state.settings.hide_in_planning);
    assert_eq!(state.settings.done_grouping, DoneGrouping::Spec);
    assert_eq!(state.settings.done_archive_days, 30);
    assert_eq!(state.settings.rail_hover, RailHover::Icons);
    assert_eq!(state.settings.folded(f.board.id()), vec![Column::Blocked]);
    assert_eq!(f.feed().await.len(), 8, "every patch changed something");
}

#[tokio::test]
async fn an_empty_patch_saves_nothing_and_leaves_the_settings_unsaved() {
    let f = fixture().await;
    for patch in [
        InterfacePatch::default(),
        InterfacePatch {
            folded_columns: Some(BTreeMap::new()),
            ..InterfacePatch::default()
        },
    ] {
        let state = f.service.patch(&patch).await.unwrap();
        assert!(!state.saved);
    }
    assert!(!f.service.get().await.unwrap().saved);
    assert!(f.feed().await.is_empty());
    let rows: (i64,) = sqlx::query_as("SELECT count(*) FROM settings WHERE key = 'interface'")
        .fetch_one(&f.raw)
        .await
        .unwrap();
    assert_eq!(rows.0, 0, "no row was created");
}

#[tokio::test]
async fn folded_columns_are_kept_per_board_and_a_missing_board_is_refused() {
    let f = fixture().await;
    let columns = vec![Column::Blocked, Column::Done];
    let state = f
        .service
        .patch(&InterfacePatch {
            folded_columns: Some(BTreeMap::from([(f.board.id(), columns.clone())])),
            ..InterfacePatch::default()
        })
        .await
        .unwrap();
    assert_eq!(state.settings.folded(f.board.id()), columns);

    let gone = Id::<Board>::from_uuid(uuid::Uuid::from_u128(77));
    let refused = f
        .service
        .patch(&InterfacePatch {
            folded_columns: Some(BTreeMap::from([(gone, vec![Column::Done])])),
            ..InterfacePatch::default()
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), "settings-invalid");
    assert_eq!(
        f.service.get().await.unwrap().settings.folded(f.board.id()),
        columns,
        "a refused patch changes nothing"
    );
}

#[tokio::test]
async fn a_value_out_of_range_is_refused_and_nothing_is_saved() {
    let f = fixture().await;
    for days in [-1, 366] {
        let refused = f
            .service
            .patch(&InterfacePatch {
                done_archive_days: Some(days),
                ..InterfacePatch::default()
            })
            .await
            .unwrap_err();
        assert_eq!(refused.code(), "settings-invalid", "{days}");
    }
    assert!(!f.service.get().await.unwrap().saved);
    assert!(f.feed().await.is_empty());
}

#[tokio::test]
async fn a_stored_row_with_junk_and_vanished_boards_still_reads() {
    let f = fixture().await;
    let text = serde_json::json!({
        "density": "huge",
        "fontScale": "large",
        "foldedColumns": {
            f.board.id().as_uuid().to_string(): ["done"],
            uuid::Uuid::from_u128(5).to_string(): ["done"],
        },
    })
    .to_string();
    sqlx::query(
        "INSERT INTO settings (key, value, version, updated_at) VALUES ('interface', ?, 1, 1)",
    )
    .bind(text)
    .execute(&f.raw)
    .await
    .unwrap();
    let state = f.service.get().await.unwrap();
    assert!(state.saved);
    assert_eq!(state.settings.density, Density::Comfortable);
    assert_eq!(state.settings.font_scale, FontScale::Large);
    assert_eq!(
        state
            .settings
            .folded_columns
            .keys()
            .copied()
            .collect::<Vec<_>>(),
        [f.board.id()]
    );
}
