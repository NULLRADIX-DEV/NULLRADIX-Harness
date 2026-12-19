#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    reason = "integration tests fail loudly"
)]

mod common;

use std::borrow::Cow;
use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::dispatcher_config::DispatcherConfigRepository;
use nullradix_app::projects::ProjectService;
use nullradix_app::runs::RunRepository;
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{
    AppError, Change, ChangeFeed, ChangeOp, ChangeSignal, Entity, ErrorKind, SystemClock,
    UuidV7Generator,
};
use nullradix_domain::{
    AgentKind, DispatchRun, DispatcherConfig, Id, MemberStep, MessageAuthor, MessageKind,
    RoundVerdict, Run, RunEnd, RunKind, RunLabel, RunOutcome, RunProfile, RunTrigger, Team,
    TeamMessage, TeamOrigin, TeamPartState, TeamRole, TeamState, Ticket, Timestamp, Version,
};
use nullradix_store::Store;
use nullradix_store::team_messages::NewTeamMessage;
use nullradix_store::teams::{
    MemberReport, NewMember, NewTeam, Recorded, TeamInsertError, TeamPartRecord, TeamRecord,
    TeamRoundRecord,
};
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use uuid::Uuid;

const MIGRATION: i64 = 20_261_216_000_000;

async fn pool() -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .in_memory(true)
        .foreign_keys(true);
    SqlitePoolOptions::new()
        .min_connections(1)
        .max_connections(1)
        .idle_timeout(None)
        .max_lifetime(None)
        .connect_with(options)
        .await
        .unwrap()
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

async fn refused(pool: &SqlitePool, sql: &str) -> bool {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .execute(pool)
        .await
        .is_err()
}

async fn names(pool: &SqlitePool, sql: &str) -> Vec<String> {
    sqlx::query(sqlx::AssertSqlSafe(sql.to_owned()))
        .fetch_all(pool)
        .await
        .unwrap()
        .iter()
        .map(|row| row.get::<String, _>(0))
        .collect()
}

/// A store as it was before the migration, with one run that fills every column.
async fn old_store() -> SqlitePool {
    let pool = pool().await;
    migrator(|version| version < MIGRATION)
        .run(&pool)
        .await
        .unwrap();
    sqlx::raw_sql(
        "INSERT INTO dispatch_profiles (id, name, max_turns, timeout_minutes, position)
             VALUES (x'0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a', 'old', 10, 10, 9);
         INSERT INTO dispatch_config_versions (hash, content, first_seen_at)
             VALUES ('0123456789abcdef', '{}', 1);
         INSERT INTO runs (id, label, status, pid, exit_code, error, created_at, started_at,
             finished_at, version, kind, triggered_by, subject_key, profile_id, profile_name,
             model, effort, max_turns, timeout_minutes, account_id, config_hash, cwd,
             command_args, prompt, claude_session_id, outcome, abort_category, abort_reason,
             num_turns, cost_usd, input_tokens, output_tokens, cache_read_tokens,
             cache_write_tokens, model_usage, denied_count, agent, agent_kind, fallback_from)
         VALUES (x'01010101010101010101010101010101', 'full', 'failed', 7, 1, 'boom', 2, 3, 4, 5,
             'merge', 'manual', 'ARC-0001', x'0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a0a', 'old', 'opus',
             'high', 80, 90, x'019a0000000070008000000000000001', '0123456789abcdef', '/work',
             '[\"-p\"]', 'prompt', 'session', 'abort', 'timeout', 'too slow', 12, 1.5, 100, 200,
             300, 400, '[]', 2, 'worker-1', 'codex', 'medium');
         INSERT INTO runs (id, label, status, created_at) VALUES
             (x'02020202020202020202020202020202', 'plain', 'succeeded', 1);
         INSERT INTO run_denied_tools (run_id, tool, count)
             VALUES (x'01010101010101010101010101010101', 'Bash', 3);
         CREATE TABLE runs_before AS SELECT * FROM runs;",
    )
    .execute(&pool)
    .await
    .unwrap();
    pool
}

async fn migrated() -> SqlitePool {
    let pool = old_store().await;
    migrator(|version| version <= MIGRATION)
        .run(&pool)
        .await
        .unwrap();
    pool
}

#[tokio::test]
async fn old_runs_keep_every_column_index_and_referencing_row() {
    let old = old_store().await;
    let columns = "SELECT name FROM pragma_table_info('runs') ORDER BY cid";
    let definitions = "SELECT cid || '|' || name || '|' || type || '|' || \"notnull\" || '|'
                       || quote(dflt_value) || '|' || pk
                       FROM pragma_table_info('runs') ORDER BY cid";
    let references = "SELECT id || '|' || seq || '|' || \"table\" || '|' || \"from\" || '|'
                      || quote(\"to\") || '|' || on_update || '|' || on_delete || '|' || match
                      FROM pragma_foreign_key_list('runs') ORDER BY id, seq";
    let indexes = "SELECT name FROM sqlite_master
                   WHERE type = 'index' AND tbl_name = 'runs' AND sql IS NOT NULL ORDER BY name";
    let columns_before = names(&old, columns).await;
    let indexes_before = names(&old, indexes).await;
    let definitions_before = names(&old, definitions).await;
    let references_before = names(&old, references).await;
    assert!(definitions_before.len() > 30 && references_before.len() >= 3);
    assert!(columns_before.contains(&String::from("fallback_from")));
    assert_eq!(indexes_before.len(), 6);

    let pool = migrated().await;
    assert_eq!(names(&pool, columns).await, columns_before);
    assert_eq!(names(&pool, indexes).await, indexes_before);
    assert_eq!(names(&pool, definitions).await, definitions_before);
    assert_eq!(names(&pool, references).await, references_before);
    let same: Vec<String> = columns_before
        .iter()
        .map(|column| format!("b.{column} IS r.{column}"))
        .collect();
    let kept = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "SELECT count(*) FROM runs_before b JOIN runs r ON r.id = b.id WHERE {}",
        same.join(" AND ")
    )))
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(kept, 2);
    let denied = sqlx::query_scalar::<_, i64>("SELECT count(*) FROM run_denied_tools")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(denied, 1);
}

#[tokio::test]
async fn the_new_run_kinds_are_accepted_and_others_refused() {
    let pool = migrated().await;
    for (n, kind) in [
        "work",
        "merge",
        "research",
        "plan",
        "orchestrate",
        "review",
        "manage",
    ]
    .into_iter()
    .enumerate()
    {
        let sql = format!(
            "INSERT INTO runs (id, label, status, created_at, kind)
             VALUES (randomblob(16), 'k{n}', 'running', 1, '{kind}')"
        );
        assert!(!refused(&pool, &sql).await, "{kind} must be accepted");
    }
    let sql = "INSERT INTO runs (id, label, status, created_at, kind)
               VALUES (randomblob(16), 'x', 'running', 1, 'x')";
    assert!(refused(&pool, sql).await);
}

#[tokio::test]
async fn the_database_itself_refuses_a_second_active_team_and_too_many_rounds() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    // a second connection to the same file writes without the store's own checks
    let options = SqliteConnectOptions::new()
        .filename(fixture.dir.path().join("nullradix.db"))
        .foreign_keys(true);
    let pool = &SqlitePool::connect_with(options).await.unwrap();
    let insert = |n: u8, state: &str, max_rounds: u8| {
        let ticket = ticket.as_uuid();
        let state = state.to_owned();
        async move {
            sqlx::query(
                "INSERT INTO teams (id, ticket_id, template, origin, state, max_rounds,
                                    created_at, updated_at)
                 VALUES (?, ?, '{}', 'person', ?, ?, 1, 1)",
            )
            .bind(Uuid::from_u128(u128::from(n)))
            .bind(ticket)
            .bind(state)
            .bind(i64::from(max_rounds))
            .execute(pool)
            .await
        }
    };
    // the index refuses it although insert_team's own check is bypassed
    assert!(insert(2, "building", 3).await.is_err());
    assert!(insert(3, "splitting", 3).await.is_err());
    // over teams are no hindrance
    insert(4, "passed", 3).await.unwrap();
    assert_eq!(
        fixture.store.active_team(ticket).await.unwrap().unwrap().id,
        team.id
    );
    // a person may grant rounds up to ten, but no more
    fixture.finish(&team, TeamState::Stopped).await;
    insert(5, "waiting", 10).await.unwrap();
    assert!(insert(6, "stopped", 11).await.is_err());
    assert!(insert(7, "stopped", 0).await.is_err());
}

struct Fixture {
    store: Arc<Store>,
    tickets: TicketService,
    project: nullradix_domain::Project,
    board: Id<nullradix_domain::Board>,
    person: nullradix_domain::Actor,
    dir: nullradix_testkit::TestDir,
}

async fn fixture() -> Fixture {
    let dir = nullradix_testkit::tempdir();
    let store = Arc::new(Store::open(&dir.path().join("nullradix.db")).await.unwrap());
    let signal = ChangeSignal::new();
    let clock = Arc::new(SystemClock);
    let ids = Arc::new(UuidV7Generator);
    let person = local_person(store.as_ref(), "anna", &UuidV7Generator, &SystemClock)
        .await
        .unwrap();
    let runners = common::runners(&store, &signal).await;
    let projects = ProjectService::new(store.clone(), clock.clone(), ids.clone(), signal.clone());
    let boards = BoardService::new(
        store.clone(),
        store.clone(),
        store.clone(),
        runners,
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let tickets = TicketService::new(store.clone(), store.clone(), clock, ids, signal);
    let project = projects.create("ARC", "Arches").await.unwrap();
    let board = boards
        .create(project.id(), "Main", &person)
        .await
        .unwrap()
        .board
        .id();
    Fixture {
        store,
        tickets,
        project,
        board,
        person,
        dir,
    }
}

impl Fixture {
    async fn ticket(&self, title: &str) -> Id<Ticket> {
        self.tickets
            .create(
                self.project.id(),
                self.board,
                &NewTicket {
                    title: title.to_owned(),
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

    async fn team(&self, ticket: Id<Ticket>, n: u128) -> Result<TeamRecord, TeamInsertError> {
        self.team_written(ticket, n).await.map(|team| team.value)
    }

    async fn team_written(
        &self,
        ticket: Id<Ticket>,
        n: u128,
    ) -> Result<Recorded<TeamRecord>, TeamInsertError> {
        self.store
            .insert_team(&NewTeam {
                id: Id::from_uuid(Uuid::from_u128(n)),
                ticket,
                template_id: None,
                template: String::from("{}"),
                origin: TeamOrigin::Person,
                max_rounds: 3,
                base_commit: Some(String::from("abc123")),
                budget_cents: None,
                budget_tokens: None,
                at: Timestamp::from_millis(10),
            })
            .await
    }

    async fn finish(&self, team: &TeamRecord, state: TeamState) -> TeamRecord {
        let mut over = team.clone();
        over.state = state;
        over.finished_at = Some(Timestamp::from_millis(20));
        self.store
            .update_team(&over, Timestamp::from_millis(20))
            .await
            .unwrap()
            .unwrap()
            .value
    }
}

fn run(n: u128, kind: RunKind) -> Run {
    Run::new(
        Id::from_uuid(Uuid::from_u128(n)),
        RunLabel::parse("team member").unwrap(),
        Timestamp::from_millis(10),
    )
    .with_dispatch(DispatchRun {
        kind,
        trigger: RunTrigger::Dispatcher,
        subject_key: Some(String::from("ARC-0001")),
        profile: RunProfile {
            id: None,
            name: String::from("medium"),
            agent: AgentKind::Claude,
            fallback_from: None,
            model: None,
            effort: None,
            max_turns: 80,
            timeout_minutes: 90,
        },
        account: None,
        config_hash: DispatcherConfig::default().fingerprint().hash,
        agent: None,
        cwd: String::from("/work"),
        args: Vec::new(),
        prompt: String::from("Review the change."),
    })
}

async fn with_config(store: &Store) {
    store
        .record_hash(
            &DispatcherConfig::default().fingerprint(),
            Version::INITIAL,
            Timestamp::from_millis(5),
        )
        .await
        .unwrap();
}

fn member(team: Id<Team>) -> NewMember {
    NewMember {
        team,
        role: TeamRole::Reviewer,
        slot: 0,
        part: None,
        round: 1,
        step: MemberStep::Review,
    }
}

fn part(team: Id<Team>, round: u32, position: u32) -> TeamPartRecord {
    TeamPartRecord {
        team,
        round,
        position,
        title: format!("part {position}"),
        brief: String::from("Build it."),
        touches: vec![String::from("crates/store")],
        state: TeamPartState::Waiting,
        branch: None,
        tip: None,
        attempts: 0,
        version: Version::INITIAL,
    }
}

#[tokio::test]
async fn a_second_active_team_is_refused_until_the_first_is_over() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let other = fixture.ticket("Another").await;
    let first = fixture.team(ticket, 1).await.unwrap();
    assert_eq!(first.state, TeamState::Splitting);
    assert_eq!((first.round, first.max_rounds), (1, 3));
    assert_eq!(first.version, Version::INITIAL);

    let refusal = fixture.team(ticket, 2).await.unwrap_err();
    assert!(matches!(refusal, TeamInsertError::ActiveTeam(id) if id == first.id));
    let missing = fixture
        .team(Id::from_uuid(Uuid::from_u128(99)), 3)
        .await
        .unwrap_err();
    assert!(matches!(missing, TeamInsertError::TicketMissing));
    // a team of another ticket is no hindrance
    let elsewhere = fixture.team(other, 4).await.unwrap();

    let store = &fixture.store;
    assert_eq!(
        store.active_team(ticket).await.unwrap().unwrap().id,
        first.id
    );
    let active: Vec<_> = store
        .active_teams()
        .await
        .unwrap()
        .into_iter()
        .map(|team| team.id)
        .collect();
    assert_eq!(active, vec![first.id, elsewhere.id]);

    for (n, over) in [(5, TeamState::Passed), (6, TeamState::Stopped)] {
        let current = store.active_team(ticket).await.unwrap().unwrap();
        fixture.finish(&current, over).await;
        assert!(store.active_team(ticket).await.unwrap().is_none());
        let next = fixture.team(ticket, n).await.unwrap();
        assert_eq!(
            store.latest_team(ticket).await.unwrap().unwrap().id,
            next.id
        );
    }
    assert_eq!(
        store.team(first.id).await.unwrap().unwrap().state,
        TeamState::Passed
    );
}

#[tokio::test]
async fn a_stale_version_write_fails_and_a_missing_row_gives_none() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;

    let mut building = team.clone();
    building.state = TeamState::Building;
    building.hold_reason = Some(String::from("waiting"));
    let written = store
        .update_team(&building, Timestamp::from_millis(30))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(written.value.version, Version::from_stored(2));
    assert_eq!(written.value.state, TeamState::Building);
    assert_eq!(written.value.updated_at, Timestamp::from_millis(30));
    assert_eq!(written.value.hold_reason.as_deref(), Some("waiting"));

    // the second writer still holds version 1
    let mut late = team.clone();
    late.state = TeamState::Stopped;
    let error = store
        .update_team(&late, Timestamp::from_millis(31))
        .await
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Conflict);
    assert_eq!(error.code(), "version-conflict");
    assert_eq!(
        store.team(team.id).await.unwrap().unwrap().state,
        TeamState::Building
    );

    let mut gone = team.clone();
    gone.id = Id::from_uuid(Uuid::from_u128(77));
    assert!(
        store
            .update_team(&gone, Timestamp::from_millis(32))
            .await
            .unwrap()
            .is_none()
    );

    assert_eq!(
        store
            .insert_parts(&[part(team.id, 1, 0)], Timestamp::from_millis(60))
            .await
            .unwrap()
            .value,
        1
    );
    let mut first = store.parts(team.id, 1).await.unwrap().remove(0);
    first.state = TeamPartState::Building;
    first.branch = Some(String::from("team/ARC-1/1"));
    first.attempts = 1;
    let built = store
        .update_part(&first, Timestamp::from_millis(60))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(built.value.version, Version::from_stored(2));
    assert_eq!(built.value.branch.as_deref(), Some("team/ARC-1/1"));
    let error = store
        .update_part(&first, Timestamp::from_millis(60))
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    let mut other = first.clone();
    other.position = 5;
    assert!(
        store
            .update_part(&other, Timestamp::from_millis(60))
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn unset_values_come_back_unset_from_the_writes_of_a_team_and_a_part() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    let mut building = team.clone();
    building.state = TeamState::Building;
    let written = store
        .update_team(&building, Timestamp::from_millis(30))
        .await
        .unwrap()
        .unwrap();
    // the row of the write is what the next write starts from, so NULL stays NULL
    assert_eq!(
        (
            written.value.hold_reason.clone(),
            written.value.budget_cents,
            written.value.budget_tokens,
            written.value.base_commit.clone()
        ),
        (None, None, None, Some(String::from("abc123")))
    );
    let again = store
        .update_team(&written.value, Timestamp::from_millis(31))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (
            again.value.hold_reason.clone(),
            again.value.budget_cents,
            again.value.budget_tokens,
            again.value.base_commit.clone()
        ),
        (None, None, None, Some(String::from("abc123")))
    );
    store
        .insert_parts(&[part(team.id, 1, 0)], Timestamp::from_millis(60))
        .await
        .unwrap();
    let mut first = store.parts(team.id, 1).await.unwrap().remove(0);
    first.state = TeamPartState::Building;
    let built = store
        .update_part(&first, Timestamp::from_millis(61))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (built.value.branch.clone(), built.value.tip.clone()),
        (None, None)
    );
}

#[tokio::test]
async fn giving_parts_is_guarded_by_the_version_and_leaves_nothing_when_stale() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    let mut next = team.clone();
    next.state = TeamState::Building;
    let parts = [part(team.id, 1, 0), part(team.id, 1, 1)];

    // another writer moved the team after this one read it
    let mut moved = team.clone();
    moved.hold_reason = Some(String::from("moved"));
    store
        .update_team(&moved, Timestamp::from_millis(20))
        .await
        .unwrap();
    let error = store
        .give_parts(&team, &[], &parts, &next, Timestamp::from_millis(30))
        .await
        .unwrap_err();
    assert_eq!(
        (error.kind(), error.code()),
        (ErrorKind::Conflict, "version-conflict")
    );
    assert!(store.parts(team.id, 1).await.unwrap().is_empty());
    assert_eq!(
        store.team(team.id).await.unwrap().unwrap().state,
        TeamState::Splitting
    );

    // at the current version the parts and the state go in together, once
    let current = store.team(team.id).await.unwrap().unwrap();
    let mut next = current.clone();
    next.state = TeamState::Building;
    let given = store
        .give_parts(&current, &[], &parts, &next, Timestamp::from_millis(31))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(given.value.state, TeamState::Building);
    assert_eq!(store.parts(team.id, 1).await.unwrap().len(), 2);
    let error = store
        .give_parts(&current, &[], &parts, &next, Timestamp::from_millis(32))
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    assert_eq!(store.parts(team.id, 1).await.unwrap().len(), 2);
}

fn new_team(ticket: Id<Ticket>, n: u128) -> NewTeam {
    NewTeam {
        id: Id::from_uuid(Uuid::from_u128(n)),
        ticket,
        template_id: None,
        template: String::from("{}"),
        origin: TeamOrigin::Dispatcher,
        max_rounds: 3,
        base_commit: Some(String::from("tip0001")),
        budget_cents: None,
        budget_tokens: None,
        at: Timestamp::from_millis(10),
    }
}

#[tokio::test]
async fn a_new_team_and_its_orchestrator_are_one_write() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let store = &fixture.store;
    with_config(store).await;
    let new = new_team(ticket, 41);
    let mut seat = member(new.id);
    seat.role = TeamRole::Orchestrator;
    seat.step = MemberStep::Split;

    // a member row that breaks a rule rolls the new team back with it
    let mut crowded = seat.clone();
    crowded.slot = 9;
    let error = store
        .insert_member_run_at(&run(21, RunKind::Orchestrate), &crowded, None, Some(&new))
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        nullradix_app::teams::TeamInsertError::Store(_)
    ));
    assert!(store.team(new.id).await.unwrap().is_none());
    assert!(store.active_team(ticket).await.unwrap().is_none());
    assert!(
        store
            .get(run(21, RunKind::Orchestrate).id())
            .await
            .unwrap()
            .is_none()
    );

    let started = store
        .insert_member_run_at(&run(22, RunKind::Orchestrate), &seat, None, Some(&new))
        .await
        .unwrap();
    let seated = started.team_record.unwrap();
    assert_eq!((seated.id, seated.state), (new.id, TeamState::Splitting));
    assert_eq!(seated.base_commit.as_deref(), Some("tip0001"));
    assert_eq!(store.members(new.id).await.unwrap().len(), 1);
    // another start for the ticket meets the active team and writes nothing
    let other = new_team(ticket, 42);
    let mut other_seat = seat.clone();
    other_seat.team = other.id;
    let error = store
        .insert_member_run_at(
            &run(23, RunKind::Orchestrate),
            &other_seat,
            None,
            Some(&other),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, nullradix_app::teams::TeamInsertError::ActiveTeam(id) if id == new.id));
    assert!(
        store
            .get(run(23, RunKind::Orchestrate).id())
            .await
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn an_orchestrator_run_is_seated_only_at_the_version_the_team_was_read() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    with_config(store).await;
    let mut seat = member(team.id);
    seat.role = TeamRole::Orchestrator;
    seat.step = MemberStep::Split;
    let first = run(11, RunKind::Orchestrate);
    store
        .insert_member_run_at(&first, &seat, Some(team.version), None)
        .await
        .unwrap();
    // the seating moved the version: a second writer holding the old one is refused whole
    let second = run(12, RunKind::Orchestrate);
    let error = store
        .insert_member_run_at(&second, &seat, Some(team.version), None)
        .await
        .unwrap_err();
    assert!(matches!(error, nullradix_app::teams::TeamInsertError::Stale(id) if id == team.id));
    assert_eq!(AppError::from(error).code(), "version-conflict");
    assert!(store.get(second.id()).await.unwrap().is_none());
    assert_eq!(store.members(team.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn parts_take_positions_0_to_8_by_round() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;

    let nine: Vec<_> = (0..=8)
        .rev()
        .map(|position| part(team.id, 1, position))
        .collect();
    assert_eq!(
        store
            .insert_parts(&nine, Timestamp::from_millis(60))
            .await
            .unwrap()
            .value,
        9
    );
    let positions: Vec<u32> = store
        .parts(team.id, 1)
        .await
        .unwrap()
        .iter()
        .map(|part| part.position)
        .collect();
    assert_eq!(positions, (0..=8).collect::<Vec<_>>());
    assert_eq!(
        store.parts(team.id, 1).await.unwrap()[0].touches,
        vec![String::from("crates/store")]
    );
    assert!(store.parts(team.id, 2).await.unwrap().is_empty());

    // a repeated split fails nothing, keeps the stored part and reports no new part
    let mut again = part(team.id, 1, 0);
    again.title = String::from("changed");
    let mixed = [again, part(team.id, 2, 0)];
    assert_eq!(
        store
            .insert_parts(&mixed, Timestamp::from_millis(60))
            .await
            .unwrap()
            .value,
        1
    );
    assert_eq!(
        store
            .insert_parts(&nine, Timestamp::from_millis(60))
            .await
            .unwrap()
            .value,
        0
    );
    assert_eq!(store.parts(team.id, 1).await.unwrap()[0].title, "part 0");
    assert_eq!(store.parts(team.id, 1).await.unwrap().len(), 9);
    assert_eq!(store.parts(team.id, 2).await.unwrap().len(), 1);

    // the tenth part takes none of the inserts of the batch with it
    let batch = [part(team.id, 3, 0), part(team.id, 3, 9)];
    assert!(
        store
            .insert_parts(&batch, Timestamp::from_millis(60))
            .await
            .is_err()
    );
    assert!(store.parts(team.id, 3).await.unwrap().is_empty());
    let mut long = part(team.id, 3, 0);
    long.brief = "x".repeat(8001);
    assert!(
        store
            .insert_parts(&[long], Timestamp::from_millis(60))
            .await
            .is_err()
    );
    let mut untitled = part(team.id, 3, 0);
    untitled.title = String::new();
    assert!(
        store
            .insert_parts(&[untitled], Timestamp::from_millis(60))
            .await
            .is_err()
    );
    assert!(store.parts(team.id, 3).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_member_run_and_its_row_are_written_together() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    with_config(store).await;

    let reviewer = run(1, RunKind::Review);
    store
        .insert_member_run(&reviewer, &member(team.id))
        .await
        .unwrap();
    let read = store.get(reviewer.id()).await.unwrap().unwrap();
    assert_eq!(read.dispatch().unwrap().kind, RunKind::Review);
    let row = store.member(reviewer.id()).await.unwrap().unwrap();
    assert_eq!(
        (row.team, row.role, row.step),
        (team.id, TeamRole::Reviewer, MemberStep::Review)
    );
    assert_eq!((row.slot, row.part, row.round), (0, None, 1));
    assert!(row.report.is_none() && row.settled_at.is_none());

    // a member of an unknown team fails after the run row went in
    let orphan = run(2, RunKind::Orchestrate);
    let lost = member(Id::from_uuid(Uuid::from_u128(88)));
    assert!(store.insert_member_run(&orphan, &lost).await.is_err());
    assert!(store.get(orphan.id()).await.unwrap().is_none());
    // so does a slot out of range
    let crowded = run(3, RunKind::Review);
    let mut slot = member(team.id);
    slot.slot = 4;
    assert!(store.insert_member_run(&crowded, &slot).await.is_err());
    assert!(store.get(crowded.id()).await.unwrap().is_none());
    assert_eq!(store.members(team.id).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_report_after_the_member_settled_updates_nothing() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    with_config(store).await;
    let reviewer = run(1, RunKind::Review);
    store
        .insert_member_run(&reviewer, &member(team.id))
        .await
        .unwrap();

    let at = Timestamp::from_millis(40);
    let report = |json: &'static str, at: Timestamp| store.report_member(reviewer.id(), json, at);
    assert_eq!(
        report(r#"{"verdict":"pass"}"#, at).await.unwrap().value,
        MemberReport::Recorded
    );
    // an open member may report again
    assert_eq!(
        report(r#"{"verdict":"changes"}"#, at).await.unwrap().value,
        MemberReport::Recorded
    );
    assert!(
        store
            .settle_member(reviewer.id(), Timestamp::from_millis(50))
            .await
            .unwrap()
            .value
    );
    assert!(
        !store
            .settle_member(reviewer.id(), Timestamp::from_millis(60))
            .await
            .unwrap()
            .value
    );
    assert_eq!(
        report(r#"{"verdict":"pass"}"#, Timestamp::from_millis(70))
            .await
            .unwrap()
            .value,
        MemberReport::Settled
    );
    let row = store.member(reviewer.id()).await.unwrap().unwrap();
    assert_eq!(row.report.as_deref(), Some(r#"{"verdict":"changes"}"#));
    assert_eq!(row.reported_at, Some(at));
    assert_eq!(row.settled_at, Some(Timestamp::from_millis(50)));
    let unknown = Id::from_uuid(Uuid::from_u128(5));
    assert_eq!(
        store.report_member(unknown, "{}", at).await.unwrap().value,
        MemberReport::NotMember
    );
}

#[tokio::test]
async fn running_members_are_those_of_the_team_round_and_role_whose_run_is_not_over() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    with_config(store).await;
    let running_of = |round: u32, role: TeamRole| {
        let store = store.clone();
        let team = team.id;
        async move {
            store
                .running_members(team, round, role)
                .await
                .unwrap()
                .into_iter()
                .map(|member| member.run)
                .collect::<Vec<_>>()
        }
    };

    let waiting = run(1, RunKind::Review);
    let working = run(2, RunKind::Review);
    let done = run(3, RunKind::Review);
    let later = run(4, RunKind::Review);
    let builder = run(5, RunKind::Work);
    for (run, role, round) in [
        (&waiting, TeamRole::Reviewer, 1),
        (&working, TeamRole::Reviewer, 1),
        (&done, TeamRole::Reviewer, 1),
        (&later, TeamRole::Reviewer, 2),
        (&builder, TeamRole::Builder, 1),
    ] {
        let new = NewMember {
            role,
            round,
            ..member(team.id)
        };
        store.insert_member_run(run, &new).await.unwrap();
    }
    // a run that has not started yet is already counted as running
    assert_eq!(
        running_of(1, TeamRole::Reviewer).await,
        vec![waiting.id(), working.id(), done.id()]
    );

    let started = |run: &Run| run.started(7, Timestamp::from_millis(20)).unwrap();
    let working_now = started(&working);
    store.update(&working_now, working.version()).await.unwrap();
    let done_now = started(&done);
    store.update(&done_now, done.version()).await.unwrap();
    let end = RunEnd {
        exit_code: Some(0),
        error: None,
    };
    let over = done_now
        .finished(RunOutcome::Succeeded, end, Timestamp::from_millis(30))
        .unwrap();
    store.update(&over, done_now.version()).await.unwrap();

    // the finished reviewer drops out, the running ones stay in start order
    assert_eq!(
        running_of(1, TeamRole::Reviewer).await,
        vec![waiting.id(), working.id()]
    );
    assert_eq!(running_of(2, TeamRole::Reviewer).await, vec![later.id()]);
    assert_eq!(running_of(1, TeamRole::Builder).await, vec![builder.id()]);
    assert!(running_of(1, TeamRole::Orchestrator).await.is_empty());
    let other = Id::from_uuid(Uuid::from_u128(66));
    let none = store
        .running_members(other, 1, TeamRole::Reviewer)
        .await
        .unwrap();
    assert!(none.is_empty());
}

#[tokio::test]
async fn rounds_keep_their_tip_anchor_and_verdict() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    with_config(store).await;
    let anchor = run(1, RunKind::Review);
    store
        .insert_member_run(&anchor, &member(team.id))
        .await
        .unwrap();

    let mut round = TeamRoundRecord {
        team: team.id,
        round: 1,
        tip: Some(String::from("abc")),
        anchor_run: None,
        verdict: None,
    };
    assert!(
        store
            .insert_round(&round, Timestamp::from_millis(60))
            .await
            .unwrap()
            .value
    );
    // a repeated step opens nothing twice
    assert!(
        !store
            .insert_round(&round, Timestamp::from_millis(60))
            .await
            .unwrap()
            .value
    );
    round.anchor_run = Some(anchor.id());
    round.verdict = Some(RoundVerdict::FailedChecks);
    round.tip = Some(String::from("def"));
    assert!(
        store
            .update_round(&round, Timestamp::from_millis(60))
            .await
            .unwrap()
            .value
    );
    assert_eq!(store.rounds(team.id).await.unwrap(), vec![round.clone()]);
    round.round = 2;
    assert!(
        !store
            .update_round(&round, Timestamp::from_millis(60))
            .await
            .unwrap()
            .value
    );
    round.round = 11;
    assert!(
        store
            .insert_round(&round, Timestamp::from_millis(60))
            .await
            .is_err()
    );
}

fn message(n: u128, ticket: Id<Ticket>, body: &str) -> NewTeamMessage {
    NewTeamMessage {
        id: Id::<TeamMessage>::from_uuid(Uuid::from_u128(n)),
        ticket,
        team: None,
        author: MessageAuthor::System,
        run: None,
        actor: None,
        role: None,
        to_role: None,
        to_slot: None,
        kind: MessageKind::Status,
        body: body.to_owned(),
        data: None,
        at: Timestamp::from_millis(i64::try_from(n).unwrap()),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_appends_through_one_store_get_consecutive_numbers_per_ticket() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let other = fixture.ticket("Another").await;
    let store = fixture.store.clone();

    let mut tasks = Vec::new();
    for n in 1..=24_u128 {
        let store = store.clone();
        // the tickets alternate so each gets its own count
        let target = if n % 2 == 0 { ticket } else { other };
        tasks.push(tokio::spawn(async move {
            store
                .append_team_message(&message(n, target, &format!("note {n}")))
                .await
                .unwrap()
                .message
                .seq
        }));
    }
    let mut seen = Vec::new();
    for task in tasks {
        seen.push(task.await.unwrap());
    }
    seen.sort_unstable();
    let expected: Vec<i64> = (1..=12).chain(1..=12).collect::<Vec<_>>();
    let mut expected = expected;
    expected.sort_unstable();
    assert_eq!(seen, expected);

    for target in [ticket, other] {
        let all = store.team_messages(target, 0, 100).await.unwrap();
        let seqs: Vec<i64> = all.iter().map(|message| message.seq).collect();
        assert_eq!(seqs, (1..=12).collect::<Vec<_>>());
    }
}

#[tokio::test]
async fn messages_list_after_a_number_with_a_limit_and_keep_their_fields() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    with_config(store).await;
    let reviewer = run(1, RunKind::Review);
    store
        .insert_member_run(&reviewer, &member(team.id))
        .await
        .unwrap();

    let mut finding = message(1, ticket, "a finding");
    finding.team = Some(team.id);
    finding.author = MessageAuthor::Member;
    finding.run = Some(reviewer.id());
    finding.role = Some(TeamRole::Reviewer);
    finding.to_role = Some(TeamRole::Builder);
    finding.to_slot = Some(3);
    finding.kind = MessageKind::Finding;
    finding.data = Some(String::from(r#"{"path":"a.rs"}"#));
    let written = store.append_team_message(&finding).await.unwrap().message;
    assert_eq!(written.seq, 1);
    for n in 2..=5 {
        store
            .append_team_message(&message(n, ticket, "status"))
            .await
            .unwrap();
    }

    let page = store.team_messages(ticket, 0, 2).await.unwrap();
    assert_eq!(page.len(), 2);
    assert_eq!(page[0], written);
    assert_eq!(page[0].to_slot, Some(3));
    assert_eq!(page[0].data.as_deref(), Some(r#"{"path":"a.rs"}"#));
    let rest = store.team_messages(ticket, 2, 10).await.unwrap();
    assert_eq!(
        rest.iter().map(|m| m.seq).collect::<Vec<_>>(),
        vec![3, 4, 5]
    );

    let empty = message(6, ticket, "");
    assert!(store.append_team_message(&empty).await.is_err());
    let long = message(7, ticket, &"x".repeat(8001));
    assert!(store.append_team_message(&long).await.is_err());
    // refused writes leave no gap
    let next = store
        .append_team_message(&message(8, ticket, "after"))
        .await
        .unwrap();
    assert_eq!(next.message.seq, 6);
}

/// Asserts the writes since `head` left one team change of `ticket`, the `returned` one.
async fn moved(
    store: &Store,
    head: &mut i64,
    ticket: Id<Ticket>,
    op: ChangeOp,
    returned: Option<Change>,
    what: &str,
) {
    let changes = store.changes_since(*head, 100).await.unwrap();
    let teams = changes
        .into_iter()
        .filter(|change| change.entity == Entity::Team)
        .collect::<Vec<_>>();
    assert_eq!(teams.len(), 1, "{what}");
    assert_eq!(teams[0].entity_id, ticket.as_uuid(), "{what}");
    assert_eq!(teams[0].op, op, "{what}");
    assert_eq!(returned.as_ref(), teams.first(), "{what}");
    *head = store.head().await.unwrap();
}

/// Asserts the writes since `head` left no team change and returned none.
async fn unmoved(store: &Store, head: i64, returned: Option<Change>, what: &str) {
    let changes = store.changes_since(head, 100).await.unwrap();
    assert!(
        changes.iter().all(|change| change.entity != Entity::Team),
        "{what}"
    );
    assert!(returned.is_none(), "{what}");
}

#[tokio::test]
async fn every_team_write_records_and_returns_a_change_of_the_ticket() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let store = &fixture.store;
    with_config(store).await;
    let at = Timestamp::from_millis(60);
    let update = ChangeOp::Update;
    let mut head = store.head().await.unwrap();

    let team = fixture.team_written(ticket, 1).await.unwrap();
    moved(
        store,
        &mut head,
        ticket,
        ChangeOp::Insert,
        team.change,
        "insert_team",
    )
    .await;
    let team = team.value;
    // a refused second team changes nothing
    fixture.team(ticket, 2).await.unwrap_err();
    unmoved(store, head, None, "a refused team").await;

    let mut building = team.clone();
    building.state = TeamState::Building;
    let written = store.update_team(&building, at).await.unwrap().unwrap();
    moved(
        store,
        &mut head,
        ticket,
        update,
        written.change,
        "update_team",
    )
    .await;
    let team = written.value;
    // a stale write changes nothing
    store.update_team(&building, at).await.unwrap_err();
    unmoved(store, head, None, "a stale team").await;

    let parts = store
        .insert_parts(&[part(team.id, 1, 0)], at)
        .await
        .unwrap();
    assert_eq!(parts.value, 1);
    moved(
        store,
        &mut head,
        ticket,
        update,
        parts.change,
        "insert_parts",
    )
    .await;
    let again = store
        .insert_parts(&[part(team.id, 1, 0)], at)
        .await
        .unwrap();
    assert_eq!(again.value, 0);
    unmoved(store, head, again.change, "parts already there").await;

    let mut first = store.parts(team.id, 1).await.unwrap().remove(0);
    first.state = TeamPartState::Building;
    let built = store.update_part(&first, at).await.unwrap().unwrap();
    moved(
        store,
        &mut head,
        ticket,
        update,
        built.change,
        "update_part",
    )
    .await;
}

#[tokio::test]
async fn member_and_round_writes_record_and_return_a_change_of_the_ticket() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let store = &fixture.store;
    with_config(store).await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let at = Timestamp::from_millis(60);
    let update = ChangeOp::Update;
    let mut head = store.head().await.unwrap();

    let reviewer = run(1, RunKind::Review);
    let started = store
        .insert_member_run(&reviewer, &member(team.id))
        .await
        .unwrap();
    moved(
        store,
        &mut head,
        ticket,
        update,
        started.team,
        "insert_member_run",
    )
    .await;
    let report = r#"{"verdict":"pass"}"#;
    let reported = store
        .report_member(reviewer.id(), report, at)
        .await
        .unwrap();
    assert_eq!(reported.value, MemberReport::Recorded);
    moved(
        store,
        &mut head,
        ticket,
        update,
        reported.change,
        "report_member",
    )
    .await;
    let settled = store.settle_member(reviewer.id(), at).await.unwrap();
    assert!(settled.value);
    moved(
        store,
        &mut head,
        ticket,
        update,
        settled.change,
        "settle_member",
    )
    .await;
    let twice = store.settle_member(reviewer.id(), at).await.unwrap();
    assert!(!twice.value);
    unmoved(store, head, twice.change, "a member settled twice").await;
    let late = store
        .report_member(reviewer.id(), report, at)
        .await
        .unwrap();
    assert_eq!(late.value, MemberReport::Settled);
    unmoved(store, head, late.change, "a settled member").await;

    let round = TeamRoundRecord {
        team: team.id,
        round: 1,
        tip: None,
        anchor_run: None,
        verdict: None,
    };
    let opened = store.insert_round(&round, at).await.unwrap();
    assert!(opened.value);
    moved(
        store,
        &mut head,
        ticket,
        update,
        opened.change,
        "insert_round",
    )
    .await;
    let reopened = store.insert_round(&round, at).await.unwrap();
    assert!(!reopened.value);
    unmoved(store, head, reopened.change, "a round opened twice").await;
    let verdict = TeamRoundRecord {
        verdict: Some(RoundVerdict::Pass),
        ..round.clone()
    };
    let closed = store.update_round(&verdict, at).await.unwrap();
    assert!(closed.value);
    moved(
        store,
        &mut head,
        ticket,
        update,
        closed.change,
        "update_round",
    )
    .await;
    let gone = TeamRoundRecord { round: 9, ..round };
    let missing = store.update_round(&gone, at).await.unwrap();
    assert!(!missing.value);
    unmoved(store, head, missing.change, "a round that is not there").await;
}

#[tokio::test]
async fn a_builder_seat_writes_its_part_and_a_settle_writes_part_and_team_together() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    with_config(store).await;
    store
        .insert_parts(&[part(team.id, 1, 0)], Timestamp::from_millis(30))
        .await
        .unwrap();
    let waiting = store.parts(team.id, 1).await.unwrap().remove(0);
    let mut seat = member(team.id);
    seat.role = TeamRole::Builder;
    seat.step = MemberStep::Build;
    seat.part = Some(0);
    let building = TeamPartRecord {
        state: TeamPartState::Building,
        branch: Some(String::from("team/ARC-0001/1")),
        ..waiting.clone()
    };
    let first = run(31, RunKind::Work);
    store
        .insert_member_run_with(&first, &seat, Some(team.version), None, Some(&building))
        .await
        .unwrap();
    let now = store.parts(team.id, 1).await.unwrap().remove(0);
    assert_eq!(now.state, TeamPartState::Building);
    assert_eq!(now.branch.as_deref(), Some("team/ARC-0001/1"));
    // a stale part refuses the whole seating: no run and no member row stay
    let team_now = store.latest_team(ticket).await.unwrap().unwrap();
    let second = run(32, RunKind::Work);
    let error = store
        .insert_member_run_with(
            &second,
            &seat,
            Some(team_now.version),
            None,
            Some(&building),
        )
        .await
        .unwrap_err();
    assert!(matches!(
        error,
        nullradix_app::teams::TeamInsertError::Stale(_)
    ));
    assert!(store.get(second.id()).await.unwrap().is_none());
    assert_eq!(store.members(team.id).await.unwrap().len(), 1);
    // settling writes the built part and the team, and a second settle changes nothing
    let built = TeamPartRecord {
        state: TeamPartState::Built,
        tip: Some(String::from("abc123")),
        ..now.clone()
    };
    let at = Timestamp::from_millis(40);
    let settled = store
        .settle_member_with(first.id(), at, Some(&built), None)
        .await
        .unwrap();
    assert!(settled.value);
    let stored = store.parts(team.id, 1).await.unwrap().remove(0);
    assert_eq!(stored.state, TeamPartState::Built);
    assert_eq!(stored.tip.as_deref(), Some("abc123"));
    let twice = store
        .settle_member_with(first.id(), at, Some(&built), None)
        .await
        .unwrap();
    assert!(!twice.value);
    // a stale part refuses the settle whole: the member stays open
    let third = run(33, RunKind::Work);
    let team_now = store.latest_team(ticket).await.unwrap().unwrap();
    store
        .insert_member_run_with(&third, &seat, Some(team_now.version), None, None)
        .await
        .unwrap();
    let error = store
        .settle_member_with(third.id(), at, Some(&built), None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    let open = store
        .members(team.id)
        .await
        .unwrap()
        .into_iter()
        .find(|member| member.run == third.id())
        .unwrap();
    assert!(open.settled_at.is_none());
}

#[tokio::test]
async fn the_board_lists_the_newest_team_of_each_ticket_with_its_part_counts() {
    let fixture = fixture().await;
    let store = &fixture.store;
    let building = fixture.ticket("Building").await;
    let stopped = fixture.ticket("Stopped").await;
    let again = fixture.ticket("Again").await;

    let team = fixture.team(building, 1).await.unwrap();
    let mut next = team.clone();
    next.state = TeamState::Building;
    next.hold_reason = Some(String::from("part 2 is slow"));
    let parts = [
        part(team.id, 1, 0),
        part(team.id, 1, 1),
        part(team.id, 1, 2),
    ];
    store
        .give_parts(&team, &[], &parts, &next, Timestamp::from_millis(30))
        .await
        .unwrap();
    let stored = store.parts(team.id, 1).await.unwrap();
    for (index, state) in [(0, TeamPartState::Built), (2, TeamPartState::Merged)] {
        let moved = TeamPartRecord {
            state,
            ..stored[index].clone()
        };
        store
            .update_part(&moved, Timestamp::from_millis(31))
            .await
            .unwrap()
            .unwrap();
    }
    let over = fixture.team(stopped, 2).await.unwrap();
    fixture.finish(&over, TeamState::Stopped).await;
    let first = fixture.team(again, 3).await.unwrap();
    fixture.finish(&first, TeamState::Stopped).await;
    fixture.team(again, 4).await.unwrap();

    let cards = store.board_teams(fixture.board).await.unwrap();
    let seen: Vec<_> = cards
        .iter()
        .map(|card| {
            (
                card.key.to_string(),
                card.state,
                (card.round, card.max_rounds),
                (card.parts_built, card.parts_total),
                card.hold_reason.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (
                String::from("ARC-0001"),
                TeamState::Building,
                (1, 3),
                (2, 3),
                Some("part 2 is slow")
            ),
            (
                String::from("ARC-0002"),
                TeamState::Stopped,
                (1, 3),
                (0, 0),
                None
            ),
            (
                String::from("ARC-0003"),
                TeamState::Splitting,
                (1, 3),
                (0, 0),
                None
            ),
        ]
    );
    let other = Id::from_uuid(Uuid::from_u128(99));
    assert!(store.board_teams(other).await.unwrap().is_empty());
}

#[tokio::test]
async fn the_seats_of_runs_come_with_their_team_template_and_skip_other_runs() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await.unwrap();
    let store = &fixture.store;
    with_config(store).await;
    let mut seat = member(team.id);
    seat.role = TeamRole::Builder;
    seat.slot = 1;
    seat.step = MemberStep::Fix;
    seat.part = Some(2);
    let seated = run(41, RunKind::Work);
    store.insert_member_run(&seated, &seat).await.unwrap();
    let plain = run(42, RunKind::Work);
    store.insert(&plain).await.unwrap();

    assert!(store.seats(&[]).await.unwrap().is_empty());
    let seats = store.seats(&[seated.id(), plain.id()]).await.unwrap();
    assert_eq!(seats.len(), 1);
    let (found, template) = &seats[0];
    assert_eq!(found.run, seated.id());
    assert_eq!(
        (found.role, found.slot, found.part, found.step),
        (TeamRole::Builder, 1, Some(2), MemberStep::Fix)
    );
    assert_eq!(template, "{}");
}
