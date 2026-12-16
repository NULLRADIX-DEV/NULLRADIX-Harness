#![allow(
    clippy::unwrap_used,
    clippy::too_many_lines,
    clippy::assert_is_empty,
    reason = "integration tests fail loudly and read as one story"
)]

mod common;

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Duration;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::known_values::KnownValueService;
use nullradix_app::projects::ProjectService;
use nullradix_app::teams::TeamCatalog;
use nullradix_app::teams::catalog::{
    DefaultChange, StoredTemplate, TEMPLATES_PER_SCOPE_MAX, TemplatePatch,
};
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{
    AppError, ChangeFeed, ChangeOp, ChangeSignal, Entity, SystemClock, UuidV7Generator,
};
use nullradix_domain::team::default_template;
use nullradix_domain::{
    Id, LimitChange, NotReady, Project, TEAM_PROMPT_MAX, TeamMember, TeamOrigin, TeamRole,
    TeamTemplate, TemplateProblem, Timestamp, template_not_ready,
};
use nullradix_store::Store;
use nullradix_store::teams::NewTeam;
use sqlx::SqlitePool;
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use uuid::Uuid;

struct Fixture {
    catalog: TeamCatalog,
    store: Arc<Store>,
    signal: ChangeSignal,
    project: Project,
    other: Project,
    tickets: TicketService,
    board: Id<nullradix_domain::Board>,
    person: nullradix_domain::Actor,
    raw: SqlitePool,
    _dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let path = dir.path().join("nullradix.db");
    let store = Arc::new(Store::open(&path).await.unwrap());
    let raw = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(&path)
                .foreign_keys(true)
                .busy_timeout(Duration::from_mins(1)),
        )
        .await
        .unwrap();
    let signal = ChangeSignal::new();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let projects = ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone());
    let project = projects.create("ARC", "Arches").await.unwrap();
    let other = projects.create("BRK", "Bricks").await.unwrap();
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let runners = common::runners(&store, &signal).await;
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners,
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let board = boards
        .create(project.id(), "Main", &person)
        .await
        .unwrap()
        .board
        .id();
    Fixture {
        catalog: TeamCatalog::new(
            store.clone(),
            store.clone(),
            clock.clone(),
            ids.clone(),
            signal.clone(),
        ),
        tickets: TicketService::new(store.clone(), store.clone(), clock, ids, signal.clone()),
        store,
        signal,
        project,
        other,
        board,
        person,
        raw,
        _dir: dir,
    }
}

fn template(name: &str) -> TeamTemplate {
    TeamTemplate {
        name: name.to_owned(),
        ..default_template()
    }
}

fn names(templates: &[TeamTemplate]) -> Vec<&str> {
    templates
        .iter()
        .map(|template| template.name.as_str())
        .collect()
}

fn code<T: std::fmt::Debug>(result: Result<T, AppError>) -> &'static str {
    result.unwrap_err().code()
}

fn patch() -> TemplatePatch {
    TemplatePatch {
        name: None,
        max_rounds: None,
        budget_cents: LimitChange::Keep,
        budget_tokens: LimitChange::Keep,
        members: None,
        default: DefaultChange::Keep,
    }
}

impl Fixture {
    fn project(&self) -> Id<Project> {
        self.project.id()
    }

    async fn global(&self, name: &str) -> StoredTemplate {
        self.catalog
            .create(None, template(name), false)
            .await
            .unwrap()
    }

    async fn scoped(&self, name: &str, default: bool) -> StoredTemplate {
        self.catalog
            .create(Some(self.project()), template(name), default)
            .await
            .unwrap()
    }

    async fn defaults(&self, project: Option<Id<Project>>) -> Vec<String> {
        self.catalog
            .list(project)
            .await
            .unwrap()
            .into_iter()
            .filter(|row| row.is_default && row.project == project)
            .map(|row| row.template.name)
            .collect()
    }

    async fn add_profile(&self, name: &str) {
        sqlx::query(
            "INSERT INTO dispatch_profiles (id, name, max_turns, timeout_minutes, position)
             VALUES (?, ?, 10, 10, 50)",
        )
        .bind(Uuid::now_v7())
        .bind(name)
        .execute(&self.raw)
        .await
        .unwrap();
    }

    async fn ticket(&self) -> Id<nullradix_domain::Ticket> {
        self.tickets
            .create(
                self.project(),
                self.board,
                &NewTicket {
                    title: String::from("Work"),
                    ..NewTicket::default()
                },
                &self.person,
                WriteOptions {
                    by_person: true,
                    force: false,
                    allow_duplicate: false,
                    from_agent: false,
                },
            )
            .await
            .unwrap()
            .ticket
            .id()
    }
}

#[tokio::test]
async fn the_seeded_default_round_trips() {
    let fixture = fixture().await;
    let templates = fixture.catalog.templates(fixture.project()).await.unwrap();
    assert_eq!(templates, [default_template()]);
    let rows = fixture.catalog.list(None).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].is_default && rows[0].project.is_none());
    assert_eq!(rows[0].version, nullradix_domain::Version::INITIAL);
    assert_eq!(rows[0].problem(), None);
    assert!(rows[0].gone.is_empty());
    // saving what was read back changes nothing but the version
    let again = fixture
        .catalog
        .update(rows[0].id, 1, patch())
        .await
        .unwrap();
    assert_eq!(again.template, rows[0].template);
    assert_eq!(again.version.value(), 2);
}

#[tokio::test]
async fn a_project_template_shadows_a_global_one() {
    let fixture = fixture().await;
    fixture.global("fast").await;
    let mut own = template("default");
    own.max_rounds = 5;
    fixture
        .catalog
        .create(Some(fixture.project()), own, false)
        .await
        .unwrap();
    let found = fixture.catalog.templates(fixture.project()).await.unwrap();
    assert_eq!(names(&found), ["default", "fast"]);
    assert_eq!(found[0].max_rounds, 5);
    let elsewhere = fixture.catalog.templates(fixture.other.id()).await.unwrap();
    assert_eq!(names(&elsewhere), ["default", "fast"]);
    assert_eq!(elsewhere[0].max_rounds, 3);
    // the project default comes first
    fixture.scoped("mine", true).await;
    let found = fixture.catalog.templates(fixture.project()).await.unwrap();
    assert_eq!(names(&found), ["mine", "default", "fast"]);
}

#[tokio::test]
async fn the_default_moves_within_its_scope_and_never_doubles() {
    let fixture = fixture().await;
    let first = fixture.catalog.list(None).await.unwrap().remove(0);
    let second = fixture
        .catalog
        .create(None, template("second"), true)
        .await
        .unwrap();
    assert!(second.is_default);
    assert_eq!(fixture.defaults(None).await, ["second"]);
    let former = fixture.catalog.get(first.id).await.unwrap();
    assert!(!former.is_default);
    assert_eq!(former.version.value(), 2);
    // a template of a project has a default of its own
    fixture.scoped("mine", true).await;
    assert_eq!(fixture.defaults(None).await, ["second"]);
    assert_eq!(fixture.defaults(Some(fixture.project())).await, ["mine"]);
    // an edit moves it back
    let back = TemplatePatch {
        default: DefaultChange::Make,
        ..patch()
    };
    fixture
        .catalog
        .update(first.id, former.version.value(), back)
        .await
        .unwrap();
    assert_eq!(fixture.defaults(None).await, ["default"]);
    // the index refuses a second default whatever the code does
    for sql in [
        "INSERT INTO team_templates (id, name, is_default, created_at, updated_at)
         VALUES (x'0101010101010101010101010101010a', 'twin', 1, 1, 1)",
        "UPDATE team_templates SET is_default = 1 WHERE name = 'second'",
    ] {
        assert!(
            sqlx::query(sql).execute(&fixture.raw).await.is_err(),
            "{sql}"
        );
    }
    let project = fixture.project().as_uuid();
    let second_project_default = sqlx::query(
        "INSERT INTO team_templates (id, project_id, name, is_default, created_at, updated_at)
         VALUES (x'0101010101010101010101010101010b', ?, 'twin', 1, 1, 1)",
    )
    .bind(project)
    .execute(&fixture.raw)
    .await;
    assert!(second_project_default.is_err());
}

#[tokio::test]
async fn the_global_default_stays_until_another_takes_over() {
    let fixture = fixture().await;
    let default = fixture.catalog.list(None).await.unwrap().remove(0);
    assert_eq!(
        code(fixture.catalog.delete(default.id, 1).await),
        "team-template-last-default"
    );
    let stop = TemplatePatch {
        default: DefaultChange::Drop,
        ..patch()
    };
    assert_eq!(
        code(fixture.catalog.update(default.id, 1, stop).await),
        "team-template-last-default"
    );
    fixture
        .catalog
        .create(None, template("second"), true)
        .await
        .unwrap();
    let default = fixture.catalog.get(default.id).await.unwrap();
    fixture
        .catalog
        .delete(default.id, default.version.value())
        .await
        .unwrap();
    assert_eq!(fixture.defaults(None).await, ["second"]);
    // a project default may go and the global one takes over again
    let own = fixture.scoped("mine", true).await;
    fixture
        .catalog
        .delete(own.id, own.version.value())
        .await
        .unwrap();
    let found = fixture.catalog.templates(fixture.project()).await.unwrap();
    assert_eq!(names(&found), ["second"]);
}

#[tokio::test]
async fn names_are_unique_per_scope_and_plain() {
    let fixture = fixture().await;
    fixture.global("dup").await;
    let again = fixture.catalog.create(None, template("dup"), false).await;
    assert_eq!(code(again), "team-template-name-taken");
    fixture.scoped("dup", false).await;
    let twice = fixture
        .catalog
        .create(Some(fixture.project()), template("dup"), false)
        .await;
    assert_eq!(code(twice), "team-template-name-taken");
    let long = "a".repeat(41);
    for bad in ["single", "Bad Name", "", "under_score", long.as_str()] {
        let refused = fixture.catalog.create(None, template(bad), false).await;
        let error = refused.unwrap_err();
        assert_eq!(error.code(), "team-template-invalid", "{bad}");
        assert_eq!(error.fields()[0].field, "name");
    }
    let missing = fixture
        .catalog
        .create(
            Some(Id::from_uuid(Uuid::from_u128(9))),
            template("x"),
            false,
        )
        .await;
    assert_eq!(code(missing), "project-not-found");
    // a rename onto a taken name conflicts too
    let one = fixture.global("one").await;
    let clash = TemplatePatch {
        name: Some(String::from("dup")),
        ..patch()
    };
    assert_eq!(
        code(fixture.catalog.update(one.id, 1, clash).await),
        "team-template-name-taken"
    );
    // the database refuses what the code would not let through
    for sql in [
        "INSERT INTO team_templates (id, name, created_at, updated_at)
         VALUES (x'0101010101010101010101010101010c', 'single', 1, 1)",
        "INSERT INTO team_templates (id, name, created_at, updated_at)
         VALUES (x'0101010101010101010101010101010c', 'Upper', 1, 1)",
        "INSERT INTO team_templates (id, name, max_rounds, created_at, updated_at)
         VALUES (x'0101010101010101010101010101010c', 'rounds', 6, 1, 1)",
    ] {
        assert!(
            sqlx::query(sql).execute(&fixture.raw).await.is_err(),
            "{sql}"
        );
    }
}

#[tokio::test]
async fn a_profile_that_does_not_exist_is_refused() {
    let fixture = fixture().await;
    let mut input = template("odd");
    input.members[1].profile = Some(String::from("nowhere"));
    let error = fixture
        .catalog
        .create(None, input, false)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-template-invalid");
    assert_eq!(error.fields()[0].field, "members[1].profile");
    assert!(
        fixture
            .catalog
            .list(None)
            .await
            .unwrap()
            .iter()
            .all(|row| row.template.name != "odd")
    );
}

#[tokio::test]
async fn a_deleted_profile_makes_the_template_invalid() {
    let fixture = fixture().await;
    fixture.add_profile("temp").await;
    let mut input = template("custom");
    input.members[0].profile = Some(String::from("temp"));
    let saved = fixture.catalog.create(None, input, false).await.unwrap();
    assert_eq!(saved.problem(), None);
    // a profile that is renamed is still the same profile
    sqlx::query("UPDATE dispatch_profiles SET name = 'renamed' WHERE name = 'temp'")
        .execute(&fixture.raw)
        .await
        .unwrap();
    let found = fixture.catalog.get(saved.id).await.unwrap();
    assert_eq!(
        found.template.members[0].profile.as_deref(),
        Some("renamed")
    );
    sqlx::query("DELETE FROM dispatch_profiles WHERE name = 'renamed'")
        .execute(&fixture.raw)
        .await
        .unwrap();
    let found = fixture.catalog.get(saved.id).await.unwrap();
    assert_eq!(found.template.members[0].profile, None);
    assert_eq!(found.gone.len(), 1);
    // the name the profile had when the template was saved
    assert_eq!(found.gone[0].name, "temp");
    assert!(matches!(
        found.problem(),
        Some(TemplateProblem::ProfileGone {
            role: "orchestrator",
            slot: 0
        })
    ));
    // the label of a project reads the reason
    let templates = fixture.catalog.templates(fixture.project()).await.unwrap();
    let labels = vec![String::from("team:custom")];
    assert!(matches!(
        template_not_ready(&labels, &templates),
        Some(NotReady::TeamTemplateInvalid(reason)) if reason.contains("was deleted")
    ));
    let fine = vec![String::from("team:default")];
    assert_eq!(template_not_ready(&fine, &templates), None);
    // an edit that leaves the seats alone keeps the seat marked
    let rename = TemplatePatch {
        name: Some(String::from("custom-2")),
        ..patch()
    };
    let renamed = fixture
        .catalog
        .update(saved.id, found.version.value(), rename)
        .await
        .unwrap();
    assert_eq!(renamed.gone.len(), 1);
    // choosing a profile again repairs it
    let mut seats = renamed.template.members.clone();
    seats[0].profile = Some(String::from("medium"));
    let repair = TemplatePatch {
        members: Some(seats),
        ..patch()
    };
    let repaired = fixture
        .catalog
        .update(saved.id, renamed.version.value(), repair)
        .await
        .unwrap();
    assert_eq!(repaired.problem(), None);
    assert!(repaired.gone.is_empty());
}

#[tokio::test]
async fn a_running_team_keeps_its_snapshot() {
    let fixture = fixture().await;
    let saved = fixture.global("snap").await;
    let ticket = fixture.ticket().await;
    let snapshot = String::from(r#"{"name":"snap","maxRounds":3}"#);
    fixture
        .store
        .insert_team(&NewTeam {
            id: Id::from_uuid(Uuid::from_u128(1)),
            ticket,
            template_id: Some(saved.id.as_uuid()),
            template: snapshot.clone(),
            origin: TeamOrigin::Dispatcher,
            max_rounds: 3,
            base_commit: None,
            budget_cents: None,
            budget_tokens: None,
            at: Timestamp::from_millis(10),
        })
        .await
        .unwrap();
    let change = TemplatePatch {
        max_rounds: Some(5),
        name: Some(String::from("snap-2")),
        ..patch()
    };
    let changed = fixture.catalog.update(saved.id, 1, change).await.unwrap();
    let team = fixture.store.active_team(ticket).await.unwrap().unwrap();
    assert_eq!(team.template, snapshot);
    assert_eq!(
        (team.max_rounds, team.template_id),
        (3, Some(saved.id.as_uuid()))
    );
    fixture
        .catalog
        .delete(saved.id, changed.version.value())
        .await
        .unwrap();
    let team = fixture.store.active_team(ticket).await.unwrap().unwrap();
    assert_eq!(team.template, snapshot);
    assert_eq!((team.max_rounds, team.template_id), (3, None));
}

#[tokio::test]
async fn the_label_list_holds_the_template_names() {
    let fixture = fixture().await;
    fixture.global("fast").await;
    fixture.scoped("mine", false).await;
    let known = KnownValueService::new(
        fixture.store.clone(),
        fixture.store.clone(),
        fixture.store.clone(),
        fixture.store.clone(),
    );
    let keywords = known.dispatcher().await.unwrap().label_keywords;
    for wanted in ["team:single", "team:default", "team:fast", "team:mine"] {
        assert_eq!(
            keywords.iter().filter(|keyword| *keyword == wanted).count(),
            1,
            "{wanted}"
        );
    }
}

#[tokio::test]
async fn the_global_switch_reads_through_and_a_project_overrides_it() {
    let fixture = fixture().await;
    let project = fixture.project();
    assert!(!fixture.catalog.by_default(project).await.unwrap());
    let global = fixture.catalog.settings(None).await.unwrap();
    assert_eq!(
        (
            global.by_default,
            global.version.map(nullradix_domain::Version::value)
        ),
        (Some(false), Some(1))
    );
    let on = fixture
        .catalog
        .put_settings(None, Some(true), 1)
        .await
        .unwrap();
    assert_eq!(
        (
            on.by_default,
            on.effective,
            on.version.map(nullradix_domain::Version::value)
        ),
        (Some(true), true, Some(2))
    );
    // a project without a row reads the global value
    assert!(fixture.catalog.by_default(project).await.unwrap());
    let view = fixture.catalog.settings(Some(project)).await.unwrap();
    assert_eq!(
        (view.by_default, view.effective, view.version),
        (None, true, None)
    );
    // its own row off wins
    let off = fixture
        .catalog
        .put_settings(Some(project), Some(false), 0)
        .await
        .unwrap();
    assert_eq!((off.by_default, off.effective), (Some(false), false));
    assert!(!fixture.catalog.by_default(project).await.unwrap());
    assert!(
        fixture
            .catalog
            .by_default(fixture.other.id())
            .await
            .unwrap()
    );
    // the row cannot be created twice and a stale version conflicts
    assert_eq!(
        code(
            fixture
                .catalog
                .put_settings(Some(project), Some(true), 0)
                .await
        ),
        "version-conflict"
    );
    assert_eq!(
        code(
            fixture
                .catalog
                .put_settings(Some(project), Some(true), 5)
                .await
        ),
        "version-conflict"
    );
    // removing the override reads the global value again
    let cleared = fixture
        .catalog
        .put_settings(Some(project), None, 1)
        .await
        .unwrap();
    assert_eq!(
        (cleared.by_default, cleared.effective, cleared.version),
        (None, true, None)
    );
    // the global switch always has a value
    assert_eq!(
        code(fixture.catalog.put_settings(None, None, 2).await),
        "team-settings-invalid"
    );
    let missing = Id::from_uuid(Uuid::from_u128(9));
    assert_eq!(
        code(
            fixture
                .catalog
                .put_settings(Some(missing), Some(true), 0)
                .await
        ),
        "project-not-found"
    );
    assert_eq!(
        code(fixture.catalog.settings(Some(missing)).await),
        "project-not-found"
    );
}

#[tokio::test]
async fn an_own_prompt_is_checked_when_it_is_saved() {
    let fixture = fixture().await;
    let mut input = template("prompted");
    input.members[1].prompt = Some(String::from("Build {{ticketId}} {{bogus}}"));
    let error = fixture
        .catalog
        .create(None, input, false)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "team-template-invalid");
    assert!(
        error
            .fields()
            .iter()
            .all(|p| p.field == "members[1].prompt")
    );
    assert!(
        error
            .fields()
            .iter()
            .any(|p| p.message.contains("{{bogus}}"))
    );
    let mut input = template("prompted");
    input.members[1].prompt = Some(String::from(
        "Build {{ticketId}} part {{part}}: {{material}} and answer with the tool team_report",
    ));
    let saved = fixture.catalog.create(None, input, false).await.unwrap();
    assert!(saved.template.members[1].prompt.is_some());
}

#[tokio::test]
async fn a_stale_version_conflicts_and_an_edit_replaces_the_seats() {
    let fixture = fixture().await;
    let saved = fixture.global("edit").await;
    let mut seats: Vec<TeamMember> = saved.template.members.clone();
    seats.retain(|member| member.role != TeamRole::Reviewer);
    let change = TemplatePatch {
        members: Some(seats),
        budget_cents: LimitChange::Set(500),
        budget_tokens: LimitChange::Set(1_000_000),
        ..patch()
    };
    let changed = fixture.catalog.update(saved.id, 1, change).await.unwrap();
    assert_eq!(changed.version.value(), 2);
    assert_eq!(changed.template.members_of(TeamRole::Reviewer).len(), 0);
    assert_eq!(
        (
            changed.template.budget_cents,
            changed.template.budget_tokens
        ),
        (Some(500), Some(1_000_000))
    );
    let stale = fixture.catalog.update(saved.id, 1, patch()).await;
    assert_eq!(code(stale), "version-conflict");
    assert_eq!(
        code(fixture.catalog.delete(saved.id, 1).await),
        "version-conflict"
    );
    let cleared = TemplatePatch {
        budget_cents: LimitChange::Clear,
        ..patch()
    };
    let cleared = fixture.catalog.update(saved.id, 2, cleared).await.unwrap();
    assert_eq!(cleared.template.budget_cents, None);
    assert_eq!(cleared.template.budget_tokens, Some(1_000_000));
    let gone = Id::from_uuid(Uuid::from_u128(77));
    assert_eq!(
        code(fixture.catalog.update(gone, 1, patch()).await),
        "team-template-not-found"
    );
    assert_eq!(
        code(fixture.catalog.delete(gone, 1).await),
        "team-template-not-found"
    );
    assert_eq!(
        code(fixture.catalog.update(saved.id, 0, patch()).await),
        "version-invalid"
    );
}

#[tokio::test]
async fn writes_reach_the_change_feed() {
    let fixture = fixture().await;
    let first = fixture.catalog.list(None).await.unwrap().remove(0);
    let second = fixture
        .catalog
        .create(None, template("second"), true)
        .await
        .unwrap();
    fixture
        .catalog
        .put_settings(None, Some(true), 1)
        .await
        .unwrap();
    fixture.catalog.delete(first.id, 2).await.unwrap();
    let feed: Vec<_> = fixture
        .store
        .changes_since(0, 1000)
        .await
        .unwrap()
        .into_iter()
        .filter(|change| change.entity == Entity::TeamTemplate)
        .collect();
    // the signal that wakes the event streams holds the newest of them
    assert_eq!(
        *fixture.signal.subscribe().borrow(),
        feed.last().unwrap().seq
    );
    let feed: Vec<_> = feed
        .into_iter()
        .map(|change| (change.entity_id, change.op))
        .collect();
    assert_eq!(
        feed,
        [
            (first.id.as_uuid(), ChangeOp::Update),
            (second.id.as_uuid(), ChangeOp::Insert),
            (Uuid::nil(), ChangeOp::Update),
            (first.id.as_uuid(), ChangeOp::Delete),
        ]
    );
}

#[tokio::test]
async fn deleting_a_project_removes_its_templates_and_switch() {
    let fixture = fixture().await;
    let own = fixture.other.id();
    fixture
        .catalog
        .create(Some(own), template("mine"), true)
        .await
        .unwrap();
    fixture
        .catalog
        .put_settings(Some(own), Some(true), 0)
        .await
        .unwrap();
    sqlx::query("DELETE FROM projects WHERE id = ?")
        .bind(own.as_uuid())
        .execute(&fixture.raw)
        .await
        .unwrap();
    for sql in [
        "SELECT count(*) FROM team_templates WHERE project_id = ?",
        "SELECT count(*) FROM team_settings WHERE project_id = ?",
    ] {
        let left: i64 = sqlx::query_scalar(sql)
            .bind(own.as_uuid())
            .fetch_one(&fixture.raw)
            .await
            .unwrap();
        assert_eq!(left, 0, "{sql}");
    }
    assert_eq!(fixture.catalog.list(None).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_scope_holds_a_limited_number_of_templates() {
    let fixture = fixture().await;
    // the seeded default counts
    for number in 1..TEMPLATES_PER_SCOPE_MAX {
        fixture.global(&format!("t{number}")).await;
    }
    let over = fixture.catalog.create(None, template("over"), false).await;
    assert_eq!(code(over), "team-template-limit");
    fixture.scoped("fits", false).await;
}

fn migrator(keep: impl Fn(i64) -> bool) -> Migrator {
    let all = sqlx::migrate!("./migrations");
    let kept = all
        .migrations
        .iter()
        .filter(|migration| keep(migration.version))
        .cloned()
        .collect::<Vec<_>>();
    Migrator {
        migrations: Cow::Owned(kept),
        ..Migrator::DEFAULT
    }
}

#[tokio::test]
async fn the_seed_finds_the_profile_of_the_usual_name() {
    const MIGRATION: i64 = 20_261_216_120_000;
    for (rename, expected) in [(false, Some("medium")), (true, None)] {
        let pool = SqlitePoolOptions::new()
            .min_connections(1)
            .max_connections(1)
            .idle_timeout(None)
            .max_lifetime(None)
            .connect_with(
                SqliteConnectOptions::new()
                    .in_memory(true)
                    .foreign_keys(true),
            )
            .await
            .unwrap();
        migrator(|version| version < MIGRATION)
            .run(&pool)
            .await
            .unwrap();
        if rename {
            sqlx::query("UPDATE dispatch_profiles SET name = 'mid' WHERE name = 'medium'")
                .execute(&pool)
                .await
                .unwrap();
        }
        migrator(|version| version <= MIGRATION)
            .run(&pool)
            .await
            .unwrap();
        let names: Vec<Option<String>> = sqlx::query_scalar(
            "SELECT profile_name FROM team_template_members
             WHERE role <> 'builder' ORDER BY role, slot",
        )
        .fetch_all(&pool)
        .await
        .unwrap();
        let expected = expected.map(str::to_owned);
        assert_eq!(names, [expected.clone(), expected.clone(), expected]);
        let seats: i64 = sqlx::query_scalar("SELECT count(*) FROM team_template_members")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(seats, 5);
        let switch: (i64, i64) = sqlx::query_as(
            "SELECT by_default, version FROM team_settings WHERE project_id IS NULL",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(switch, (0, 1));
    }
}

const BUILD_PROMPT: &str =
    "Build {{ticketId}} part {{part}}: {{material}} and answer with the tool team_report ";

fn prompt_of(length: usize) -> String {
    format!("{BUILD_PROMPT}{}", "x".repeat(length - BUILD_PROMPT.len()))
}

#[tokio::test]
async fn blanks_around_a_prompt_do_not_count_and_are_not_stored() {
    let fixture = fixture().await;
    let exact = prompt_of(TEAM_PROMPT_MAX).trim().to_owned();
    let mut input = template("padded");
    input.members[1].prompt = Some(format!("  \n{exact}\n\t   "));
    assert!(input.members[1].prompt.as_deref().unwrap().len() > TEAM_PROMPT_MAX);
    let saved = fixture.catalog.create(None, input, false).await.unwrap();
    assert_eq!(
        saved.template.members[1].prompt.as_deref(),
        Some(exact.as_str())
    );
    let found = fixture.catalog.get(saved.id).await.unwrap();
    assert_eq!(
        found.template.members[1].prompt.as_deref(),
        Some(exact.as_str())
    );

    let mut over = template("over");
    over.members[1].prompt = Some(format!("{exact}x"));
    let error = fixture.catalog.create(None, over, false).await.unwrap_err();
    assert_eq!(error.code(), "team-template-invalid");

    // a blank prompt takes the built-in one again
    let mut blank = template("blank");
    blank.members[1].prompt = Some(String::from(" \n "));
    let saved = fixture.catalog.create(None, blank, false).await.unwrap();
    assert_eq!(saved.template.members[1].prompt, None);

    // an edit trims the same way
    let mut all = saved.template.members.clone();
    all[1].prompt = Some(format!("\n{exact}  "));
    let change = TemplatePatch {
        members: Some(all),
        ..patch()
    };
    let edited = fixture
        .catalog
        .update(saved.id, saved.version.value(), change)
        .await
        .unwrap();
    assert_eq!(
        edited.template.members[1].prompt.as_deref(),
        Some(exact.as_str())
    );
}

#[tokio::test]
async fn a_project_default_may_be_dropped_but_the_global_one_may_not() {
    let fixture = fixture().await;
    let own = fixture.scoped("mine", true).await;
    assert_eq!(fixture.defaults(Some(fixture.project())).await, ["mine"]);
    let stop = TemplatePatch {
        default: DefaultChange::Drop,
        ..patch()
    };
    let dropped = fixture
        .catalog
        .update(own.id, own.version.value(), stop)
        .await
        .unwrap();
    assert!(!dropped.is_default);
    assert!(fixture.defaults(Some(fixture.project())).await.is_empty());
    let global = fixture.catalog.list(None).await.unwrap().remove(0);
    assert!(global.is_default);
    let stop = TemplatePatch {
        default: DefaultChange::Drop,
        ..patch()
    };
    assert_eq!(
        code(
            fixture
                .catalog
                .update(global.id, global.version.value(), stop)
                .await
        ),
        "team-template-last-default"
    );
}

#[tokio::test]
async fn a_profile_with_blanks_around_it_is_trimmed_and_found() {
    let fixture = fixture().await;
    let mut input = template("spaced");
    input.members[0].profile = Some(String::from(" medium "));
    let saved = fixture.catalog.create(None, input, false).await.unwrap();
    assert_eq!(saved.template.members[0].profile.as_deref(), Some("medium"));
    assert!(saved.gone.is_empty());
}
