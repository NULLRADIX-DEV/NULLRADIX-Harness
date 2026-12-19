#![allow(
    clippy::unwrap_used,
    clippy::assert_is_empty,
    reason = "integration tests fail loudly"
)]

mod common;

use std::sync::Arc;

use nullradix_app::boards::{BoardService, local_person};
use nullradix_app::dispatcher_config::DispatcherConfigRepository;
use nullradix_app::projects::ProjectService;
use nullradix_app::teams::{
    AppendError, AppendLimits, NewTeamMessage, Post, Poster, RUN_POSTS_MAX, TeamChannel,
};
use nullradix_app::tickets::{NewTicket, TicketService, WriteOptions};
use nullradix_app::{
    AppError, ChangeFeed, ChangeOp, ChangeSignal, Entity, ErrorKind, SystemClock, UuidV7Generator,
};
use nullradix_domain::{
    Actor, AgentKind, DispatchRun, DispatcherConfig, Id, MemberStep, MessageAuthor, MessageKind,
    Run, RunKind, RunLabel, RunProfile, RunTrigger, Team, TeamMessage, TeamOrigin, TeamRole,
    TeamState, Ticket, Timestamp, Version,
};
use nullradix_store::Store;
use nullradix_store::teams::{NewMember, NewTeam, TeamRecord};
use uuid::Uuid;

struct Fixture {
    store: Arc<Store>,
    tickets: TicketService,
    channel: Arc<TeamChannel>,
    signal: ChangeSignal,
    project: nullradix_domain::Project,
    board: Id<nullradix_domain::Board>,
    person: Actor,
    _dir: nullradix_testkit::TestDir,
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
    let tickets = TicketService::new(
        store.clone(),
        store.clone(),
        clock.clone(),
        ids.clone(),
        signal.clone(),
    );
    let project = projects.create("ARC", "Arches").await.unwrap();
    let board = boards
        .create(project.id(), "Main", &person)
        .await
        .unwrap()
        .board
        .id();
    let channel = Arc::new(TeamChannel::new(
        store.clone(),
        store.clone(),
        clock,
        ids,
        signal.clone(),
    ));
    store
        .record_hash(
            &DispatcherConfig::default().fingerprint(),
            Version::INITIAL,
            Timestamp::from_millis(5),
        )
        .await
        .unwrap();
    Fixture {
        store,
        tickets,
        channel,
        signal,
        project,
        board,
        person,
        _dir: dir,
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

    async fn team(&self, ticket: Id<Ticket>, n: u128) -> TeamRecord {
        self.store
            .insert_team(&NewTeam {
                id: Id::<Team>::from_uuid(Uuid::from_u128(n)),
                ticket,
                template_id: None,
                template: String::from("{}"),
                origin: TeamOrigin::Person,
                max_rounds: 3,
                base_commit: None,
                budget_cents: None,
                budget_tokens: None,
                at: Timestamp::from_millis(10),
            })
            .await
            .unwrap()
            .value
    }

    /// A running run that is a member of `team`.
    async fn member(&self, team: &TeamRecord, n: u128, role: TeamRole) -> Id<Run> {
        let run = run(n);
        let seat = NewMember {
            team: team.id,
            role,
            slot: 0,
            part: None,
            round: 1,
            step: MemberStep::Review,
        };
        self.store.insert_member_run(&run, &seat).await.unwrap();
        run.id()
    }

    async fn finish(&self, team: &TeamRecord, state: TeamState) {
        let mut over = team.clone();
        over.state = state;
        over.finished_at = Some(Timestamp::from_millis(20));
        self.store
            .update_team(&over, Timestamp::from_millis(20))
            .await
            .unwrap()
            .unwrap();
    }

    /// Finishes the run without settling its member row.
    async fn end_run(&self, run: Id<Run>) {
        let running = nullradix_app::runs::RunRepository::get(self.store.as_ref(), run)
            .await
            .unwrap()
            .unwrap();
        let end = nullradix_domain::RunEnd {
            exit_code: Some(0),
            error: None,
        };
        let finished = running
            .finished(
                nullradix_domain::RunOutcome::Succeeded,
                end,
                Timestamp::from_millis(30),
            )
            .unwrap();
        nullradix_app::runs::RunRepository::update(
            self.store.as_ref(),
            &finished,
            running.version(),
        )
        .await
        .unwrap();
        assert!(!finished.status().is_active());
    }

    async fn say(&self, key: &str, poster: Poster<'_>, text: &str) -> Result<i64, AppError> {
        self.channel
            .post(key, poster, &Post::chat(text, None))
            .await
            .map(|message| message.seq)
    }
}

fn run(n: u128) -> Run {
    Run::new(
        Id::from_uuid(Uuid::from_u128(n)),
        RunLabel::parse("team member").unwrap(),
        Timestamp::from_millis(10),
    )
    .with_dispatch(DispatchRun {
        kind: RunKind::Review,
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
    .started(4242, Timestamp::from_millis(11))
    .unwrap()
}

fn refused(result: Result<i64, AppError>) -> (ErrorKind, &'static str) {
    let error = result.unwrap_err();
    (error.kind(), error.code())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn numbers_rise_by_one_under_concurrent_posts_of_people_and_members() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await;
    let builder = fixture.member(&team, 1, TeamRole::Builder).await;
    let reviewer = fixture.member(&team, 2, TeamRole::Reviewer).await;

    let mut tasks = Vec::new();
    for n in 0..30 {
        let fixture_channel = fixture.channel.clone();
        let person = fixture.person.clone();
        tasks.push(tokio::spawn(async move {
            let poster = match n % 3 {
                0 => Poster::Person(&person),
                1 => Poster::Run(builder),
                _ => Poster::Run(reviewer),
            };
            fixture_channel
                .post("ARC-1", poster, &Post::chat(&format!("note {n}"), None))
                .await
                .unwrap()
                .seq
        }));
    }
    let mut seen = Vec::new();
    for task in tasks {
        seen.push(task.await.unwrap());
    }
    seen.sort_unstable();
    assert_eq!(seen, (1..=30).collect::<Vec<i64>>());

    let page = fixture
        .channel
        .messages("ARC-1", 0, Some(200))
        .await
        .unwrap();
    assert_eq!(page.items.len(), 30);
    assert!(!page.more);
    let numbers: Vec<i64> = page.items.iter().map(|message| message.seq).collect();
    assert_eq!(numbers, (1..=30).collect::<Vec<i64>>());
}

#[tokio::test]
async fn pages_come_after_a_number_and_say_whether_more_follow() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    fixture.team(ticket, 1).await;
    for n in 1..=5 {
        fixture
            .say("ARC-1", Poster::Person(&fixture.person), &format!("m{n}"))
            .await
            .unwrap();
    }
    let first = fixture.channel.messages("ARC-1", 0, Some(2)).await.unwrap();
    assert_eq!(
        (
            first.items.iter().map(|m| m.seq).collect::<Vec<_>>(),
            first.more
        ),
        (vec![1, 2], true)
    );
    let last = fixture
        .channel
        .messages("ARC-1", 3, Some(10))
        .await
        .unwrap();
    assert_eq!(
        (
            last.items.iter().map(|m| m.seq).collect::<Vec<_>>(),
            last.more
        ),
        (vec![4, 5], false)
    );
    let (kind, code) = (
        fixture
            .channel
            .messages("ARC-9", 0, None)
            .await
            .unwrap_err()
            .kind(),
        fixture
            .channel
            .messages("ARC-9", 0, None)
            .await
            .unwrap_err()
            .code(),
    );
    assert_eq!((kind, code), (ErrorKind::NotFound, "ticket-not-found"));
}

#[tokio::test]
async fn a_person_posts_chat_only_and_a_member_the_kinds_of_its_role() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await;
    let builder = fixture.member(&team, 1, TeamRole::Builder).await;

    for kind in [
        MessageKind::Finding,
        MessageKind::Report,
        MessageKind::Status,
    ] {
        let post = Post {
            kind,
            body: "hello",
            to: None,
        };
        for poster in [Poster::Person(&fixture.person), Poster::Run(builder)] {
            let error = fixture
                .channel
                .post("ARC-1", poster, &post)
                .await
                .unwrap_err();
            assert_eq!(
                (error.kind(), error.code()),
                (ErrorKind::Forbidden, "team-kind-refused"),
                "{kind:?}"
            );
        }
    }
    assert!(
        fixture
            .channel
            .messages("ARC-1", 0, None)
            .await
            .unwrap()
            .items
            .is_empty()
    );

    let to = "reviewer:1";
    let person = fixture
        .channel
        .post(
            "ARC-1",
            Poster::Person(&fixture.person),
            &Post::chat("  take a look ", Some(to)),
        )
        .await
        .unwrap();
    assert_eq!(person.author, MessageAuthor::Person);
    assert_eq!(person.actor, Some(fixture.person.id()));
    assert_eq!(person.body, "take a look");
    assert_eq!(
        (person.to_role, person.to_slot),
        (Some(TeamRole::Reviewer), Some(1))
    );
    let member = fixture
        .channel
        .post("ARC-1", Poster::Run(builder), &Post::chat("on it", None))
        .await
        .unwrap();
    assert_eq!(member.author, MessageAuthor::Member);
    assert_eq!(
        (member.run, member.role),
        (Some(builder), Some(TeamRole::Builder))
    );
    assert_eq!(member.team, Some(team.id));
    assert_eq!(member.kind, MessageKind::Chat);
}

#[tokio::test]
async fn runs_that_are_no_running_member_of_the_ticket_team_are_refused() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let other = fixture.ticket("Another").await;
    let team = fixture.team(ticket, 1).await;
    let elsewhere = fixture.team(other, 2).await;
    let member = fixture.member(&team, 1, TeamRole::Builder).await;
    let abroad = fixture.member(&elsewhere, 2, TeamRole::Builder).await;
    let stranger = Id::<Run>::from_uuid(Uuid::from_u128(77));

    let not_member = (ErrorKind::Forbidden, "team-not-member");
    // a run that is on no team, one of the team of another ticket, one that does not exist
    for run in [stranger, abroad] {
        let said = fixture.say("ARC-1", Poster::Run(run), "hi").await;
        assert_eq!(refused(said), not_member);
    }
    // a member whose run is over, but not yet settled by the team
    fixture.end_run(member).await;
    let said = fixture.say("ARC-1", Poster::Run(member), "hi").await;
    assert_eq!(refused(said), not_member);

    // a settled member gets told apart
    let settled = fixture.member(&team, 3, TeamRole::Reviewer).await;
    assert!(
        fixture
            .store
            .settle_member(settled, Timestamp::from_millis(40))
            .await
            .unwrap()
            .value
    );
    let said = fixture.say("ARC-1", Poster::Run(settled), "hi").await;
    assert_eq!(refused(said), (ErrorKind::Conflict, "team-run-settled"));
    // a settled member of another ticket is no member here, not a settled one
    let foreign = fixture.member(&elsewhere, 5, TeamRole::Reviewer).await;
    assert!(
        fixture
            .store
            .settle_member(foreign, Timestamp::from_millis(41))
            .await
            .unwrap()
            .value
    );
    let said = fixture.say("ARC-1", Poster::Run(foreign), "hi").await;
    assert_eq!(refused(said), not_member);

    // a member of a team that is over
    let last = fixture.member(&elsewhere, 4, TeamRole::Reviewer).await;
    fixture.finish(&elsewhere, TeamState::Stopped).await;
    let said = fixture.say("ARC-2", Poster::Run(last), "hi").await;
    assert_eq!(refused(said), not_member);
    // and nobody posts into a ticket without a team
    let third = fixture.ticket("Third").await;
    let _ = third;
    let said = fixture
        .say("ARC-3", Poster::Person(&fixture.person), "hi")
        .await;
    assert_eq!(refused(said), (ErrorKind::NotFound, "team-not-found"));
    let said = fixture
        .say("ARC-2", Poster::Person(&fixture.person), "hi")
        .await;
    assert_eq!(refused(said), (ErrorKind::Conflict, "team-not-active"));
}

#[tokio::test]
async fn a_message_has_one_to_8000_characters() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await;
    let member = fixture.member(&team, 1, TeamRole::Builder).await;

    for poster in [Poster::Person(&fixture.person), Poster::Run(member)] {
        let long = "x".repeat(8001);
        let said = fixture.say("ARC-1", poster, &long).await;
        assert_eq!(refused(said), (ErrorKind::Invalid, "value-too-long"));
        let said = fixture.say("ARC-1", poster, " \n\t ").await;
        assert_eq!(refused(said), (ErrorKind::Invalid, "team-message-empty"));
        let fits = "y".repeat(8000);
        fixture.say("ARC-1", poster, &fits).await.unwrap();
    }
    // refused posts leave nothing behind
    let page = fixture.channel.messages("ARC-1", 0, None).await.unwrap();
    assert_eq!(page.items.len(), 2);
}

#[tokio::test]
async fn a_post_is_a_team_message_change_of_the_ticket_and_wakes_the_streams() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    fixture.team(ticket, 1).await;
    let head = fixture.store.head().await.unwrap();
    let mut wake = fixture.signal.subscribe();
    wake.mark_unchanged();

    fixture
        .say("ARC-1", Poster::Person(&fixture.person), "hello")
        .await
        .unwrap();

    let changes = fixture.store.changes_since(head, 10).await.unwrap();
    let team_messages: Vec<_> = changes
        .iter()
        .filter(|change| change.entity == Entity::TeamMessage)
        .collect();
    assert_eq!(team_messages.len(), 1, "{changes:?}");
    assert_eq!(team_messages[0].entity_id, ticket.as_uuid());
    assert_eq!(team_messages[0].op, ChangeOp::Insert);
    assert_eq!(team_messages[0].entity.as_str(), "team-message");
    assert!(wake.has_changed().unwrap());
    assert_eq!(*wake.borrow(), team_messages[0].seq);

    // a refused post changes nothing
    let before = fixture.store.head().await.unwrap();
    fixture
        .say("ARC-1", Poster::Person(&fixture.person), "")
        .await
        .unwrap_err();
    assert_eq!(fixture.store.head().await.unwrap(), before);
}

#[tokio::test]
async fn the_201st_post_of_a_run_is_refused_and_other_runs_are_not_affected() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await;
    let busy = fixture.member(&team, 1, TeamRole::Builder).await;
    let quiet = fixture.member(&team, 2, TeamRole::Reviewer).await;

    for n in 1..=RUN_POSTS_MAX {
        fixture
            .say("ARC-1", Poster::Run(busy), &format!("note {n}"))
            .await
            .unwrap();
    }
    let said = fixture.say("ARC-1", Poster::Run(busy), "one more").await;
    assert_eq!(refused(said), (ErrorKind::Invalid, "team-post-limit"));
    fixture
        .say("ARC-1", Poster::Run(quiet), "still fine")
        .await
        .unwrap();
    fixture
        .say("ARC-1", Poster::Person(&fixture.person), "people post on")
        .await
        .unwrap();
    let page = fixture
        .channel
        .messages("ARC-1", 0, Some(200))
        .await
        .unwrap();
    assert_eq!(page.items.len(), 200);
    let all = fixture.store.team_messages(ticket, 0, 500).await.unwrap();
    assert_eq!(all.len(), 202);
}

fn new_message(
    n: u128,
    ticket: Id<Ticket>,
    team: &TeamRecord,
    run: Option<Id<Run>>,
) -> NewTeamMessage {
    NewTeamMessage {
        id: Id::<TeamMessage>::from_uuid(Uuid::from_u128(n)),
        ticket,
        team: Some(team.id),
        author: if run.is_some() {
            MessageAuthor::Member
        } else {
            MessageAuthor::Person
        },
        run,
        actor: None,
        role: run.map(|_| TeamRole::Builder),
        to_role: None,
        to_slot: None,
        kind: MessageKind::Chat,
        body: String::from("hi"),
        data: None,
        at: Timestamp::from_millis(50),
    }
}

#[tokio::test]
async fn the_write_itself_refuses_a_settled_member_and_the_limit() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await;
    let member = fixture.member(&team, 1, TeamRole::Builder).await;
    let message = |n: u128, run: Option<Id<Run>>| new_message(n, ticket, &team, run);
    let limits = AppendLimits {
        run: Some(2),
        channel: 100,
    };
    let store = &fixture.store;
    store
        .append_message(&message(1, Some(member)), limits)
        .await
        .unwrap();
    store
        .append_message(&message(2, Some(member)), limits)
        .await
        .unwrap();
    let capped = store
        .append_message(&message(3, Some(member)), limits)
        .await;
    assert!(matches!(capped, Err(AppendError::Capped)));

    let other = fixture.member(&team, 2, TeamRole::Reviewer).await;
    assert!(
        store
            .settle_member(other, Timestamp::from_millis(60))
            .await
            .unwrap()
            .value
    );
    let settled = store.append_message(&message(4, Some(other)), limits).await;
    assert!(matches!(settled, Err(AppendError::Settled)));
    let nobody = store.append_message(&message(5, None), limits).await;
    assert!(matches!(nobody, Err(AppendError::Settled)));
    // a run that ended is refused even before its member row is settled
    let ended = fixture.member(&team, 3, TeamRole::Reviewer).await;
    fixture.end_run(ended).await;
    let late = store.append_message(&message(7, Some(ended)), limits).await;
    assert!(matches!(late, Err(AppendError::Settled)));
    // refused writes take no number
    let next = store
        .append_team_message(&message(6, None))
        .await
        .unwrap()
        .message;
    assert_eq!(next.seq, 3);
}

#[tokio::test]
async fn the_write_itself_refuses_a_full_channel_and_a_team_that_is_over() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let other = fixture.ticket("Another").await;
    let team = fixture.team(ticket, 1).await;
    let elsewhere = fixture.team(other, 2).await;
    let member = fixture.member(&team, 1, TeamRole::Builder).await;
    let store = &fixture.store;
    let limits = |run| AppendLimits { run, channel: 3 };

    // person and member posts share the cap of the ticket
    let person = new_message(1, ticket, &team, None);
    store.append_message(&person, limits(None)).await.unwrap();
    for n in [2, 3] {
        let member = new_message(n, ticket, &team, Some(member));
        store
            .append_message(&member, limits(Some(200)))
            .await
            .unwrap();
    }
    let full = store
        .append_message(
            &new_message(4, ticket, &team, Some(member)),
            limits(Some(200)),
        )
        .await;
    assert!(matches!(full, Err(AppendError::Full)));
    let full = store
        .append_message(&new_message(5, ticket, &team, None), limits(None))
        .await;
    assert!(matches!(full, Err(AppendError::Full)));
    // the cap is per ticket
    let held = new_message(6, other, &elsewhere, None);
    store.append_message(&held, limits(None)).await.unwrap();
    assert_eq!(store.team_messages(ticket, 0, 10).await.unwrap().len(), 3);

    // a team that is over takes no message, whoever posts
    let alive = fixture.member(&elsewhere, 2, TeamRole::Builder).await;
    fixture.finish(&elsewhere, TeamState::Passed).await;
    let late = new_message(7, other, &elsewhere, Some(alive));
    let over = store.append_message(&late, limits(Some(200))).await;
    assert!(matches!(over, Err(AppendError::Over)));
    let over = store
        .append_message(&new_message(8, other, &elsewhere, None), limits(None))
        .await;
    assert!(matches!(over, Err(AppendError::Over)));
    // only the app itself still reports on a team that is over
    let report = status_message(9, other, &elsewhere);
    store.append_message(&report, limits(None)).await.unwrap();
    assert_eq!(store.team_messages(other, 0, 10).await.unwrap().len(), 2);
}

fn status_message(n: u128, ticket: Id<Ticket>, team: &TeamRecord) -> NewTeamMessage {
    let mut status = new_message(n, ticket, team, None);
    status.author = MessageAuthor::System;
    status.kind = MessageKind::Status;
    status
}

#[tokio::test]
async fn a_full_channel_drops_its_oldest_status_messages_and_refuses_without_any() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let team = fixture.team(ticket, 1).await;
    let store = &fixture.store;
    let limits = AppendLimits {
        run: None,
        channel: 3,
    };
    let seqs = || async { store.team_messages(ticket, 0, 10).await.unwrap() };
    let numbers = |messages: Vec<nullradix_store::team_messages::TeamMessageRecord>| {
        messages
            .iter()
            .map(|message| message.seq)
            .collect::<Vec<_>>()
    };
    let append =
        |message: NewTeamMessage| async move { store.append_message(&message, limits).await };

    append(status_message(1, ticket, &team)).await.unwrap();
    append(new_message(2, ticket, &team, None)).await.unwrap();
    append(status_message(3, ticket, &team)).await.unwrap();
    assert_eq!(numbers(seqs().await), [1, 2, 3]);

    // a chat post into the full channel pushes out the oldest status message
    let chat = append(new_message(4, ticket, &team, None)).await.unwrap();
    assert_eq!(chat.message.seq, 4);
    assert_eq!(numbers(seqs().await), [2, 3, 4]);
    // a status post drops an older status message, never itself
    let status = append(status_message(5, ticket, &team)).await.unwrap();
    assert_eq!(status.message.seq, 5);
    assert_eq!(numbers(seqs().await), [2, 4, 5]);
    append(new_message(6, ticket, &team, None)).await.unwrap();
    assert_eq!(numbers(seqs().await), [2, 4, 6]);

    // only chat is left: nothing goes, nothing is written, no number is taken
    let head = store.head().await.unwrap();
    for refused in [
        new_message(7, ticket, &team, None),
        status_message(8, ticket, &team),
    ] {
        let result = append(refused).await;
        assert!(matches!(result, Err(AppendError::Full)));
    }
    assert_eq!(numbers(seqs().await), [2, 4, 6]);
    assert_eq!(store.head().await.unwrap(), head);
}

#[tokio::test]
async fn run_seats_name_what_a_reviewer_looks_at_and_leave_other_runs_out() {
    let fixture = fixture().await;
    let ticket = fixture.ticket("Build teams").await;
    let template = nullradix_domain::team::default_template();
    let team = fixture
        .store
        .insert_team(&NewTeam {
            id: Id::<Team>::from_uuid(Uuid::from_u128(1)),
            ticket,
            template_id: None,
            template: nullradix_app::teams::snapshot::template_json(&template),
            origin: TeamOrigin::Person,
            max_rounds: 3,
            base_commit: None,
            budget_cents: None,
            budget_tokens: None,
            at: Timestamp::from_millis(10),
        })
        .await
        .unwrap()
        .value;
    let reviewer = run(1);
    let seat = |role, slot| NewMember {
        team: team.id,
        role,
        slot,
        part: None,
        round: 1,
        step: MemberStep::Review,
    };
    fixture
        .store
        .insert_member_run(&reviewer, &seat(TeamRole::Reviewer, 1))
        .await
        .unwrap();
    let builder = run(2);
    fixture
        .store
        .insert_member_run(&builder, &seat(TeamRole::Builder, 0))
        .await
        .unwrap();
    let stranger = Id::<Run>::from_uuid(Uuid::from_u128(3));

    let seats = fixture
        .channel
        .run_seats(&[reviewer.id(), builder.id(), stranger])
        .await
        .unwrap();
    assert_eq!(seats.len(), 2);
    assert_eq!(
        seats[&reviewer.id()].focus,
        Some(nullradix_domain::ReviewFocus::Security)
    );
    assert_eq!(seats[&builder.id()].focus, None);
    assert!(!seats.contains_key(&stranger));
}
