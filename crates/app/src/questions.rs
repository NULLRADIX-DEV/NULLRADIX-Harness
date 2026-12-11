//! Questions on a project: asked with options, answered by a person, holding tickets back.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Actor, ActorKind, AnswerInput, Comment, CommentBody, CommentOn, DecisionError, HistoryEntry,
    Id, OptionDraft, Project, Question, QuestionDraft, QuestionEdit, QuestionError, QuestionKey,
    QuestionOption, QuestionRef, QuestionState, QuestionTitle, Research, ResearchError, RuleError,
    Run, SystemMarker, Ticket, TicketKey, TicketStatus, Timestamp, Version, describe,
    normalize_labels, number_options, occasion, question_dependencies, question_description,
    question_tickets, reopen_note, research_context, session, ticket_note,
    validate_question_dependencies,
};

use crate::authors::{self, Author};
use crate::boards::ActorRepository;
use crate::comments;
use crate::notifier::{NoNotifier, Notice, NoticeKind, NoticeSubject, Notifier};
use crate::projects::{self, ProjectRepository};
use crate::tickets::{self, TicketRepository, TicketWrite};
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem, IdGenerator};

/// An open question as the tickets it holds back show it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenQuestion {
    pub key: QuestionKey,
    pub title: String,
}

/// A ticket the question is about, with what lists show of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionTicket {
    pub key: TicketKey,
    pub title: String,
    pub status: TicketStatus,
}

/// Where a dependency of a question stands now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DependencyState {
    Question(QuestionState),
    Ticket(TicketStatus),
}

impl DependencyState {
    /// An open question or a ticket neither done nor not needed holds the answer back.
    #[must_use]
    pub const fn open(self) -> bool {
        match self {
            Self::Question(state) => matches!(state, QuestionState::Open),
            Self::Ticket(status) => status.is_open(),
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Question(state) => state.as_str(),
            Self::Ticket(status) => status.as_str(),
        }
    }
}

/// A question with the names and states lists need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRow {
    pub question: Question,
    pub origin_name: String,
    pub origin_kind: ActorKind,
    pub decided_by_name: Option<String>,
    pub tickets: Vec<QuestionTicket>,
    /// Every dependency in the order given.
    pub depends: Vec<(QuestionRef, DependencyState)>,
    pub research_rounds: u32,
    /// Options of the newest round.
    pub option_count: u32,
}

/// A question as lists show it: what it waits for and whether a person can decide it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionView {
    pub row: QuestionRow,
    pub waiting_on: Vec<(QuestionRef, DependencyState)>,
    pub ready: bool,
}

impl QuestionView {
    #[must_use]
    pub fn new(row: QuestionRow) -> Self {
        let waiting_on: Vec<_> = row
            .depends
            .iter()
            .filter(|(_, state)| state.open())
            .cloned()
            .collect();
        let ready = row.question.state() == QuestionState::Open && waiting_on.is_empty();
        Self {
            row,
            waiting_on,
            ready,
        }
    }

    fn order(&self) -> (bool, Timestamp, u32) {
        let record = self.row.question.record();
        (!self.ready, record.created_at, record.key.number())
    }
}

/// A comment on a question with its author.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionComment {
    pub comment: Comment,
    pub question_key: QuestionKey,
    pub author_name: String,
    pub author_kind: ActorKind,
}

/// The question with its rounds of options and comments, oldest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionRead {
    pub row: QuestionRow,
    pub research: Vec<Research>,
    pub comments: Vec<QuestionComment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionDetail {
    pub view: QuestionView,
    pub research: Vec<Research>,
    pub comments: Vec<QuestionComment>,
}

impl QuestionDetail {
    /// Options of the newest round, the only ones an answer may choose.
    #[must_use]
    pub fn newest_options(&self) -> &[QuestionOption] {
        self.research
            .last()
            .map_or(&[], |round| round.options.as_slice())
    }
}

/// How many questions of the project are in each state, before any filter.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct QuestionCounts {
    pub open: u32,
    pub answered: u32,
    pub discarded: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionList {
    pub questions: Vec<QuestionView>,
    pub counts: QuestionCounts,
}

/// Question changes inside a ticket write; tickets and questions commit together.
#[async_trait]
pub trait QuestionWrite: Send {
    /// The next question number of the project; never handed out twice.
    async fn take_question_number(&mut self, project: Id<Project>) -> Result<u32, AppError>;
    /// The question with this key, read for a change.
    async fn question(&mut self, key: &QuestionKey) -> Result<Option<Question>, AppError>;
    /// Stores the question with its tags, tickets and dependencies.
    async fn insert_question(&mut self, question: &Question) -> Result<Change, AppError>;
    /// Stores the fields, state, decision and version if still at `expected`; the lists stay.
    async fn update_question(
        &mut self,
        question: &Question,
        expected: Version,
    ) -> Result<Change, AppError>;
    /// Replaces tags, tickets and dependencies with those of the question.
    async fn update_question_lists(&mut self, question: &Question) -> Result<(), AppError>;
    /// The questions every question waits for, across all projects.
    async fn question_edges(&mut self) -> Result<HashMap<QuestionKey, Vec<QuestionKey>>, AppError>;
    async fn insert_research(&mut self, research: &Research) -> Result<(), AppError>;
    /// Rounds of the question, oldest first.
    async fn research(&mut self, question: Id<Question>) -> Result<Vec<Research>, AppError>;
    /// Open questions about the ticket, by key.
    async fn open_questions(&mut self, ticket: Id<Ticket>) -> Result<Vec<OpenQuestion>, AppError>;
    /// Questions about the ticket or depending on it.
    async fn questions_naming(&mut self, ticket: Id<Ticket>) -> Result<Vec<Question>, AppError>;
    /// History lines on tickets without a new ticket version, as legacy wrote them.
    async fn note_tickets(&mut self, history: &[HistoryEntry]) -> Result<(), AppError>;
}

#[async_trait]
pub trait QuestionRepository: Send + Sync {
    /// Questions of the project in one snapshot; `None` when the project does not exist.
    async fn list(&self, project: Id<Project>) -> Result<Option<Vec<QuestionRow>>, AppError>;
    async fn get(&self, key: &QuestionKey) -> Result<Option<QuestionRead>, AppError>;
    async fn exists(&self, key: &QuestionKey) -> Result<bool, AppError>;
    /// Whether a round was written at or after `since` by an actor with this name.
    async fn researched_by(
        &self,
        key: &QuestionKey,
        agent: &str,
        since: Timestamp,
    ) -> Result<bool, AppError>;
}

/// A research round as typed: a context, options or both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewResearch {
    pub context: Option<String>,
    pub options: Vec<OptionDraft>,
}

/// Input of a new question; blank entries of the lists are skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewQuestion {
    pub title: String,
    pub description: Option<String>,
    pub occasion: Option<String>,
    pub tags: Vec<String>,
    /// Keys of tickets of the project the question is about, such as `arc-7`.
    pub tickets: Vec<String>,
    /// Questions or tickets the answer waits for.
    pub depends_on: Vec<String>,
    /// The first round of options; none leaves the question without one.
    pub options: Vec<OptionDraft>,
}

/// A change of fields as typed; left out fields stay and a null occasion clears it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuestionChanges {
    pub title: Option<String>,
    pub description: Option<String>,
    pub occasion: Option<Option<String>>,
    pub tags: Option<Vec<String>>,
}

impl QuestionChanges {
    fn checked(&self) -> Result<QuestionEdit, AppError> {
        let title = self
            .title
            .as_deref()
            .map(QuestionTitle::parse)
            .transpose()
            .map_err(|error| invalid(&error))?;
        let occasion = match &self.occasion {
            None => None,
            Some(None) => Some(None),
            Some(Some(text)) => Some(occasion(text).map_err(|error| invalid(&error))?),
        };
        let tags = self
            .tags
            .as_deref()
            .map(normalize_labels)
            .transpose()
            .map_err(|error| tags_invalid(&error))?;
        let description = self
            .description
            .as_deref()
            .map(question_description)
            .transpose()
            .map_err(|error| invalid(&error))?;
        let edit = QuestionEdit {
            title,
            description,
            occasion,
            tags,
        };
        if edit.is_empty() {
            return Err(AppError::invalid(
                "nothing-changed",
                "the change names no field",
            ));
        }
        Ok(edit)
    }
}

/// Which questions a list keeps; every given criterion must hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QuestionFilter {
    /// `None` keeps every state.
    pub state: Option<QuestionState>,
    pub ticket: Option<TicketKey>,
    pub tag: Option<String>,
    /// Folded text in key, title, description, occasion, tags or ticket keys.
    pub text: Option<String>,
}

impl QuestionFilter {
    /// Reads the filter as typed; a blank state or `all` keeps every state.
    pub fn parse(
        state: Option<&str>,
        ticket: Option<&str>,
        tag: Option<&str>,
        text: Option<&str>,
    ) -> Result<Self, AppError> {
        let state = match state.map(str::trim) {
            None | Some("" | "all") => None,
            Some(text) => Some(QuestionState::parse(text).map_err(|error| invalid(&error))?),
        };
        let ticket = ticket
            .filter(|text| !text.trim().is_empty())
            .map(TicketKey::parse)
            .transpose()
            .map_err(|error| tickets::invalid(&error))?;
        let blank = |text: Option<&str>| {
            text.map(str::trim)
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        Ok(Self {
            state,
            ticket,
            tag: blank(tag),
            text: blank(text).map(|text| text.to_lowercase()),
        })
    }

    fn accepts(&self, view: &QuestionView) -> bool {
        let record = view.row.question.record();
        self.state.is_none_or(|state| record.state == state)
            && self
                .ticket
                .as_ref()
                .is_none_or(|ticket| record.tickets.contains(ticket))
            && self
                .tag
                .as_ref()
                .is_none_or(|tag| record.tags.contains(tag))
            && self.text.as_deref().is_none_or(|text| {
                let fields = [
                    record.key.to_string(),
                    record.title.as_str().to_owned(),
                    record.description.clone(),
                    record.occasion.clone().unwrap_or_default(),
                ];
                fields
                    .into_iter()
                    .chain(record.tags.iter().cloned())
                    .chain(record.tickets.iter().map(ToString::to_string))
                    .any(|field| field.to_lowercase().contains(text))
            })
    }
}

/// An answer as typed; exactly one of option and text.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Answer {
    pub option: Option<String>,
    pub text: Option<String>,
    pub reason: Option<String>,
}

enum Step<'a> {
    Answer(&'a Answer),
    Discard(Option<&'a str>),
    Reopen(Option<&'a str>),
}

impl Step<'_> {
    fn reason(&self) -> Option<&str> {
        match self {
            Self::Answer(answer) => answer.reason.as_deref(),
            Self::Discard(reason) | Self::Reopen(reason) => *reason,
        }
    }

    /// The note on each ticket of the question, as legacy wrote it.
    const fn label(&self) -> &'static str {
        match self {
            Self::Answer(_) => "question answered",
            Self::Discard(_) => "question discarded",
            Self::Reopen(_) => "question reopened",
        }
    }
}

#[must_use]
pub fn invalid(error: &QuestionError) -> AppError {
    let refusal = refusal(error);
    match field_of(error) {
        Some(field) => at(field, refusal),
        None => refusal,
    }
}

/// The input field of a question a refusal is about, named as the API body names it.
const fn field_of(error: &QuestionError) -> Option<&'static str> {
    match error {
        QuestionError::Title(_) => Some("title"),
        QuestionError::Description(_) => Some("description"),
        QuestionError::Occasion(_) => Some("occasion"),
        QuestionError::Session(_) => Some("session"),
        QuestionError::TooManyTickets => Some("tickets"),
        QuestionError::InvalidReference(_)
        | QuestionError::TooManyDependencies
        | QuestionError::SelfDependency(_)
        | QuestionError::DependencyCycle(_) => Some("dependsOn"),
        QuestionError::InvalidKey(_) | QuestionError::InvalidState(_) => None,
    }
}

/// The refusal with the field it is about; a form shows it at the field.
fn at(field: &str, error: AppError) -> AppError {
    let message = error.message().to_owned();
    error.with_fields(vec![FieldProblem {
        field: field.to_owned(),
        message,
    }])
}

fn refusal(error: &QuestionError) -> AppError {
    let message = error.to_string();
    match error {
        QuestionError::InvalidKey(_) => AppError::invalid("question-id-invalid", message),
        QuestionError::InvalidReference(_) => AppError::invalid("reference-invalid", message),
        QuestionError::InvalidState(_) => AppError::invalid("question-state-invalid", message),
        QuestionError::Title(text) => AppError::text(*text, "title-empty", message),
        QuestionError::Description(text)
        | QuestionError::Occasion(text)
        | QuestionError::Session(text) => AppError::text(*text, "value-too-long", message),
        QuestionError::TooManyTickets | QuestionError::TooManyDependencies => {
            AppError::invalid("value-too-long", message)
        }
        QuestionError::SelfDependency(_) => AppError::invalid("dependency-self", message),
        QuestionError::DependencyCycle(_) => AppError::invalid("dependency-cycle", message),
    }
}

fn research_invalid(error: ResearchError) -> AppError {
    let code = match error {
        ResearchError::TooManyOptions
        | ResearchError::OptionIncomplete
        | ResearchError::TooManyPoints
        | ResearchError::Empty => "research-invalid",
        ResearchError::RecommendedMultiple => "research-recommended-multiple",
        ResearchError::OptionTitleTooLong
        | ResearchError::OptionTextTooLong
        | ResearchError::PointTooLong
        | ResearchError::ContextTooLong => "value-too-long",
    };
    AppError::invalid(code, error.to_string())
}

fn refused(error: &DecisionError) -> AppError {
    let code = match error {
        DecisionError::HumanOnly => "human-only",
        DecisionError::NotOpen(_) | DecisionError::AlreadyOpen(_) => "question-state-invalid",
        DecisionError::Ambiguous => "decision-ambiguous",
        DecisionError::UnknownOption(_) => "decision-option-unknown",
        DecisionError::ReasonMissing => "decision-reason-missing",
        DecisionError::AutopilotReasonReserved => "autopilot-reason-reserved",
    };
    AppError::invalid(code, error.to_string())
}

#[must_use]
pub fn not_found(key: &QuestionKey) -> AppError {
    AppError::not_found(
        "question-not-found",
        format!("question {key} does not exist"),
    )
}

fn ticket_unknown(key: &TicketKey) -> AppError {
    at(
        "tickets",
        AppError::invalid(
            "question-ticket-unknown",
            format!("ticket {key} does not exist"),
        ),
    )
}

fn ticket_other_project(key: &TicketKey) -> AppError {
    at(
        "tickets",
        AppError::invalid(
            "question-ticket-other-project",
            format!("ticket {key} belongs to another project; a question is about its own tickets"),
        ),
    )
}

fn dependency_unknown(reference: &QuestionRef) -> AppError {
    at(
        "dependsOn",
        AppError::invalid(
            "dependency-unknown",
            format!("dependency {reference} does not exist"),
        ),
    )
}

fn tags_invalid(error: &RuleError) -> AppError {
    at(
        "tags",
        AppError::invalid("value-too-long", error.to_string()),
    )
}

/// Keys as typed without blanks and repeats; ticket keys sorted, references in the order given.
fn ticket_keys(texts: &[String]) -> Result<Vec<TicketKey>, AppError> {
    let keys = texts
        .iter()
        .filter(|text| !text.trim().is_empty())
        .map(|text| TicketKey::parse(text))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| at("tickets", tickets::invalid(&error)))?;
    question_tickets(keys).map_err(|error| invalid(&error))
}

fn references(texts: &[String]) -> Result<Vec<QuestionRef>, AppError> {
    let parsed = texts
        .iter()
        .filter(|text| !text.trim().is_empty())
        .map(|text| QuestionRef::parse(text))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| invalid(&error))?;
    question_dependencies(parsed).map_err(|error| invalid(&error))
}

pub struct QuestionService {
    tickets: Arc<dyn TicketRepository>,
    questions: Arc<dyn QuestionRepository>,
    projects: Arc<dyn ProjectRepository>,
    actors: Arc<dyn ActorRepository>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
    notifier: Arc<dyn Notifier>,
}

impl std::fmt::Debug for QuestionService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QuestionService").finish_non_exhaustive()
    }
}

impl QuestionService {
    #[must_use]
    pub fn new(
        tickets: Arc<dyn TicketRepository>,
        questions: Arc<dyn QuestionRepository>,
        projects: Arc<dyn ProjectRepository>,
        actors: Arc<dyn ActorRepository>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            tickets,
            questions,
            projects,
            actors,
            clock,
            ids,
            signal,
            notifier: Arc::new(NoNotifier),
        }
    }

    /// Tells the person when an agent asks a question or adds research.
    #[must_use]
    pub fn with_notifier(mut self, notifier: Arc<dyn Notifier>) -> Self {
        self.notifier = notifier;
        self
    }

    /// Asks a question, checking in legacy order first; only an agent request gives a notice.
    pub async fn create(
        &self,
        project: Id<Project>,
        input: &NewQuestion,
        author: Author<'_>,
        from_agent: bool,
        person: &Actor,
    ) -> Result<QuestionDetail, AppError> {
        let origin_session = match author.session.filter(|_| !author.by_person) {
            Some(text) => session(text).map_err(|error| invalid(&error))?,
            None => None,
        };
        let project = self
            .projects
            .get(project)
            .await?
            .ok_or_else(|| projects::not_found(project))?;
        let title = QuestionTitle::parse(&input.title).map_err(|error| invalid(&error))?;
        let description = question_description(input.description.as_deref().unwrap_or_default())
            .map_err(|error| invalid(&error))?;
        let tags = normalize_labels(&input.tags).map_err(|error| tags_invalid(&error))?;
        let occasion = match input.occasion.as_deref() {
            Some(text) => occasion(text).map_err(|error| invalid(&error))?,
            None => None,
        };
        let ticket_keys = ticket_keys(&input.tickets)?;
        let depends_on = references(&input.depends_on)?;
        let options = number_options(&input.options, &[]).map_err(research_invalid)?;
        // the actor commits on its own, before the write takes the connection
        let origin = self.author(author, person).await?;
        let mut write = self.tickets.begin().await?;
        check_tickets(write.as_mut(), project.id(), &ticket_keys).await?;
        let number = write.take_question_number(project.id()).await?;
        let key = QuestionKey::new(project.key().clone(), number);
        check_dependencies(write.as_mut(), &depends_on).await?;
        let now = self.clock.now();
        let draft = QuestionDraft {
            title,
            description,
            occasion,
            tags,
            tickets: ticket_keys,
            depends_on,
            origin: origin.id(),
            origin_session,
        };
        let question = Question::new(
            self.ids.next(),
            key.clone(),
            project.id(),
            draft,
            person.id(),
            now,
        );
        let change = write.insert_question(&question).await?;
        let has_options = !options.is_empty();
        if has_options {
            let research = Research {
                id: self.ids.next(),
                question: question.id(),
                actor: origin.id(),
                context: String::new(),
                options,
                created_at: now,
            };
            write.insert_research(&research).await?;
        }
        write.commit().await?;
        self.signal.notify(&change);
        if from_agent {
            let record = question.record();
            let research = if has_options {
                "research is in"
            } else {
                "no research yet"
            };
            let occasion = record.occasion.as_deref().unwrap_or("not given");
            self.announce(
                NoticeKind::QuestionNew,
                Some(project.name().as_str()),
                &key,
                record.title.as_str(),
                format!("Occasion: {occasion} - {research}"),
            )
            .await;
        }
        self.read(&key).await
    }

    /// Changes title, description, occasion or tags; an edit without a change writes nothing.
    pub async fn update(
        &self,
        key: &str,
        changes: &QuestionChanges,
        expected: Version,
    ) -> Result<QuestionDetail, AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        let edit = changes.checked()?;
        let tags = edit.tags.is_some();
        let mut write = self.tickets.begin().await?;
        let before = load(write.as_mut(), &key, Some(expected)).await?;
        let after = before.edited(edit, self.clock.now());
        self.store(write, &before, after, tags).await?;
        self.read(&key).await
    }

    /// Sets the tickets the question is about; an agent may not let a held ticket go.
    pub async fn set_tickets(
        &self,
        key: &str,
        tickets: &[String],
        expected: Version,
        from_agent: bool,
    ) -> Result<QuestionDetail, AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        let keys = ticket_keys(tickets)?;
        let mut write = self.tickets.begin().await?;
        let before = load(write.as_mut(), &key, Some(expected)).await?;
        let released = before.released(&keys);
        if from_agent && !released.is_empty() {
            let names: Vec<String> = released.iter().map(ToString::to_string).collect();
            return Err(crate::auth::decision_needs_person(&format!(
                "letting {} go from the open question {key}",
                names.join(", ")
            )));
        }
        check_tickets(write.as_mut(), before.record().project, &keys).await?;
        let after = before
            .linked(keys, self.clock.now())
            .map_err(|error| invalid(&error))?;
        self.store(write, &before, after, true).await?;
        self.read(&key).await
    }

    /// Sets what the answer waits for; refuses unknown targets, the question itself and circles.
    pub async fn set_dependencies(
        &self,
        key: &str,
        depends_on: &[String],
        expected: Version,
    ) -> Result<QuestionDetail, AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        let targets = references(depends_on)?;
        let mut write = self.tickets.begin().await?;
        let before = load(write.as_mut(), &key, Some(expected)).await?;
        check_dependencies(write.as_mut(), &targets).await?;
        // only a question target can close a circle; tickets alone need no graph
        if targets
            .iter()
            .any(|target| matches!(target, QuestionRef::Question(_)))
        {
            let edges = write.question_edges().await?;
            validate_question_dependencies(&key, &targets, &edges)
                .map_err(|error| invalid(&error))?;
        }
        let after = before
            .depending(targets, self.clock.now())
            .map_err(|error| invalid(&error))?;
        self.store(write, &before, after, true).await?;
        self.read(&key).await
    }

    /// Writes the next state of an edit; with none the write rolls back untouched.
    async fn store(
        &self,
        mut write: Box<dyn TicketWrite>,
        before: &Question,
        after: Option<Question>,
        lists: bool,
    ) -> Result<(), AppError> {
        let Some(after) = after else {
            return Ok(());
        };
        let change = write
            .update_question(&after, before.record().version)
            .await?;
        if lists {
            write.update_question_lists(&after).await?;
        }
        write.commit().await?;
        self.signal.notify(&change);
        Ok(())
    }

    /// Questions of the project: ready ones first, oldest first within, with counts per state.
    pub async fn list(
        &self,
        project: Id<Project>,
        filter: &QuestionFilter,
    ) -> Result<QuestionList, AppError> {
        let rows = self
            .questions
            .list(project)
            .await?
            .ok_or_else(|| projects::not_found(project))?;
        let mut counts = QuestionCounts::default();
        let mut questions = Vec::new();
        for row in rows {
            match row.question.state() {
                QuestionState::Open => counts.open += 1,
                QuestionState::Answered => counts.answered += 1,
                QuestionState::Discarded => counts.discarded += 1,
            }
            let view = QuestionView::new(row);
            if filter.accepts(&view) {
                questions.push(view);
            }
        }
        questions.sort_by_key(QuestionView::order);
        Ok(QuestionList { questions, counts })
    }

    /// The question with its options and comments; the key may be typed loosely, such as `arc-q7`.
    pub async fn get(&self, key: &str) -> Result<QuestionDetail, AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        self.read(&key).await
    }

    async fn read(&self, key: &QuestionKey) -> Result<QuestionDetail, AppError> {
        let read = self
            .questions
            .get(key)
            .await?
            .ok_or_else(|| not_found(key))?;
        Ok(QuestionDetail {
            view: QuestionView::new(read.row),
            research: read.research,
            comments: read.comments,
        })
    }

    /// Appends a round of options and context; only an agent request gives a notice.
    pub async fn add_research(
        &self,
        key: &str,
        input: &NewResearch,
        author: Author<'_>,
        from_agent: bool,
        person: &Actor,
    ) -> Result<QuestionDetail, AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        let context = research_context(input.context.as_deref()).map_err(research_invalid)?;
        if context.is_empty() && input.options.is_empty() {
            return Err(research_invalid(ResearchError::Empty));
        }
        if !self.questions.exists(&key).await? {
            return Err(not_found(&key));
        }
        let actor = self.author(author, person).await?;
        let mut write = self.tickets.begin().await?;
        let before = load(write.as_mut(), &key, None).await?;
        let earlier = write.research(before.id()).await?;
        let options = number_options(&input.options, &earlier).map_err(research_invalid)?;
        let now = self.clock.now();
        let summary = research_summary(&options);
        let research = Research {
            id: self.ids.next(),
            question: before.id(),
            actor: actor.id(),
            context,
            options,
            created_at: now,
        };
        write.insert_research(&research).await?;
        let change = write
            .update_question(&before.touched(now), before.record().version)
            .await?;
        write.commit().await?;
        self.signal.notify(&change);
        if from_agent {
            let record = before.record();
            let project = self.project_name(record.project).await;
            self.announce(
                NoticeKind::Research,
                project.as_deref(),
                &key,
                record.title.as_str(),
                summary,
            )
            .await;
        }
        self.read(&key).await
    }

    /// The name of the project for a notice; a notice without it is still worth sending.
    async fn project_name(&self, id: Id<Project>) -> Option<String> {
        match self.projects.get(id).await {
            Ok(project) => project.map(|project| project.name().as_str().to_owned()),
            Err(error) => {
                tracing::warn!(code = error.code(), "cannot read the project of a notice");
                None
            }
        }
    }

    /// Hands the notice over; telling the person never fails the write that was committed.
    async fn announce(
        &self,
        kind: NoticeKind,
        project: Option<&str>,
        key: &QuestionKey,
        title: &str,
        text: String,
    ) {
        let first = match project {
            Some(project) => format!("{project} - {key} {title}"),
            None => format!("{key} {title}"),
        };
        let notice = Notice {
            kind,
            subject: NoticeSubject::Question(key.to_string()),
            title: first,
            text,
        };
        if let Err(error) = self.notifier.notify(&notice).await {
            tracing::warn!(
                code = error.code(),
                kind = kind.as_str(),
                "cannot tell about a question"
            );
        }
    }

    /// A comment of the dispatcher marking what a run did; its version bump is as a comment's.
    pub async fn comment_system(
        &self,
        key: &str,
        body: &str,
        marker: SystemMarker,
        run: Option<Id<Run>>,
        dispatcher: &Actor,
    ) -> Result<(), AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        let body = CommentBody::parse(body).map_err(|error| comments::invalid(&error))?;
        let mut write = self.tickets.begin().await?;
        let before = load(write.as_mut(), &key, None).await?;
        let now = self.clock.now();
        let comment = Comment::system(
            self.ids.next(),
            CommentOn::Question(before.id()),
            dispatcher.id(),
            body,
            Some(marker),
            run,
            now,
        );
        write
            .update_question(&before.touched(now), before.record().version)
            .await?;
        let change = write.insert_comment(&comment).await?;
        write.commit().await?;
        self.signal.notify(&change);
        Ok(())
    }

    /// Whether `agent` wrote a round at or after `since`.
    pub async fn researched_by(
        &self,
        key: &str,
        agent: &str,
        since: Timestamp,
    ) -> Result<bool, AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        self.questions.researched_by(&key, agent, since).await
    }

    /// Appends a comment; the question gets a new version, as in legacy.
    pub async fn comment(
        &self,
        key: &str,
        body: &str,
        author: Author<'_>,
        person: &Actor,
    ) -> Result<QuestionComment, AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        let body = CommentBody::parse(body).map_err(|error| comments::invalid(&error))?;
        if !self.questions.exists(&key).await? {
            return Err(not_found(&key));
        }
        let actor = self.author(author, person).await?;
        let mut write = self.tickets.begin().await?;
        let before = load(write.as_mut(), &key, None).await?;
        let now = self.clock.now();
        let comment = Comment::new(
            self.ids.next(),
            CommentOn::Question(before.id()),
            actor.id(),
            body,
            author.in_session(),
            now,
        );
        write
            .update_question(&before.touched(now), before.record().version)
            .await?;
        let change = write.insert_comment(&comment).await?;
        write.commit().await?;
        self.signal.notify(&change);
        Ok(QuestionComment {
            comment,
            question_key: key,
            author_name: actor.name().as_str().to_owned(),
            author_kind: actor.kind(),
        })
    }

    /// Answers an open question by an option of the newest round or an own text.
    pub async fn answer(
        &self,
        key: &str,
        answer: &Answer,
        author: Author<'_>,
        person: &Actor,
        expected: Option<Version>,
    ) -> Result<QuestionDetail, AppError> {
        self.decide(key, Step::Answer(answer), author, person, expected)
            .await
    }

    /// Discards an open question; the reason is required.
    pub async fn discard(
        &self,
        key: &str,
        reason: Option<&str>,
        author: Author<'_>,
        person: &Actor,
        expected: Option<Version>,
    ) -> Result<QuestionDetail, AppError> {
        self.decide(key, Step::Discard(reason), author, person, expected)
            .await
    }

    /// Opens an answered or discarded question again; a comment keeps the earlier decision.
    pub async fn reopen(
        &self,
        key: &str,
        reason: Option<&str>,
        author: Author<'_>,
        person: &Actor,
        expected: Option<Version>,
    ) -> Result<QuestionDetail, AppError> {
        self.decide(key, Step::Reopen(reason), author, person, expected)
            .await
    }

    async fn decide(
        &self,
        key: &str,
        step: Step<'_>,
        author: Author<'_>,
        person: &Actor,
        expected: Option<Version>,
    ) -> Result<QuestionDetail, AppError> {
        let key = QuestionKey::parse(key).map_err(|error| invalid(&error))?;
        // the earlier decision in words, read before the write takes the connection
        let earlier = match step {
            Step::Reopen(_) => earlier_decision(&self.read(&key).await?),
            _ => None,
        };
        let by = self.author(author, person).await?;
        let mut write = self.tickets.begin().await?;
        let before = load(write.as_mut(), &key, expected).await?;
        let now = self.clock.now();
        let after = match step {
            Step::Answer(answer) => {
                let research = write.research(before.id()).await?;
                let newest = research.last().map_or(&[][..], |round| &round.options);
                let input = AnswerInput {
                    option: answer.option.as_deref(),
                    text: answer.text.as_deref(),
                    reason: answer.reason.as_deref(),
                };
                before.answered(input, newest, &by, now)
            }
            Step::Discard(reason) => before.discarded(reason, &by, now),
            Step::Reopen(_) => before.reopened(&by, now),
        }
        .map_err(|error| refused(&error))?;
        let mut change = write
            .update_question(&after, before.record().version)
            .await?;
        let reason = step.reason();
        if let Step::Reopen(_) = step {
            let earlier = earlier
                .as_ref()
                .map(|(text, by)| (text.as_str(), by.as_str()));
            let body = CommentBody::parse(&reopen_note(reason, earlier))
                .map_err(|error| comments::invalid(&error))?;
            let comment = Comment::new(
                self.ids.next(),
                CommentOn::Question(after.id()),
                by.id(),
                body,
                author.in_session(),
                now,
            );
            change = write.insert_comment(&comment).await?;
        }
        self.note_tickets(write.as_mut(), &before, &after, &step, &by, now)
            .await?;
        write.commit().await?;
        self.signal.notify(&change);
        self.read(&key).await
    }

    /// A line in the history of each ticket of the question: its state before and after.
    async fn note_tickets(
        &self,
        write: &mut dyn TicketWrite,
        before: &Question,
        after: &Question,
        step: &Step<'_>,
        by: &Actor,
        now: Timestamp,
    ) -> Result<(), AppError> {
        let record = after.record();
        let note = ticket_note(step.label(), &record.key, &record.title, step.reason());
        let mut history = Vec::new();
        for key in &record.tickets {
            let Some(ticket) = write.ticket(key).await? else {
                continue;
            };
            history.push(HistoryEntry {
                id: self.ids.next(),
                ticket: ticket.id(),
                actor: by.id(),
                at: now,
                field: "question",
                from: Some(before.state().as_str().to_owned()),
                to: Some(after.state().as_str().to_owned()),
                note: Some(note.clone()),
            });
        }
        write.note_tickets(&history).await
    }

    async fn author(&self, author: Author<'_>, person: &Actor) -> Result<Actor, AppError> {
        authors::resolve(
            self.actors.as_ref(),
            self.ids.as_ref(),
            self.clock.as_ref(),
            author,
            person,
        )
        .await
    }
}

/// The decision of a question in words, with the name of its author.
fn earlier_decision(detail: &QuestionDetail) -> Option<(String, String)> {
    let row = &detail.view.row;
    let record = row.question.record();
    let decision = record.decision.as_ref()?;
    let options: Vec<QuestionOption> = detail
        .research
        .iter()
        .flat_map(|round| round.options.iter().cloned())
        .collect();
    let by = row.decided_by_name.clone().unwrap_or_default();
    Some((describe(record.state, decision, &options), by))
}

/// `3 options (O3 to O5), O4 recommended`, `1 option (O1)`, or `Context added` without options.
fn research_summary(options: &[QuestionOption]) -> String {
    let (Some(first), Some(last)) = (options.first(), options.last()) else {
        return String::from("Context added");
    };
    let (count, range) = if options.len() == 1 {
        (String::from("1 option"), first.key())
    } else {
        (
            format!("{} options", options.len()),
            format!("{} to {}", first.key(), last.key()),
        )
    };
    let recommended = options
        .iter()
        .find(|option| option.recommended)
        .map_or_else(String::new, |option| {
            format!(", {} recommended", option.key())
        });
    format!("{count} ({range}){recommended}")
}

/// The question with this key, still at `expected` when one is given.
async fn load(
    write: &mut dyn TicketWrite,
    key: &QuestionKey,
    expected: Option<Version>,
) -> Result<Question, AppError> {
    let question = write.question(key).await?.ok_or_else(|| not_found(key))?;
    if expected.is_some_and(|version| version != question.record().version) {
        return Err(AppError::version_conflict("question", key));
    }
    Ok(question)
}

/// Every ticket must exist and belong to the question's project.
async fn check_tickets(
    write: &mut dyn TicketWrite,
    project: Id<Project>,
    keys: &[TicketKey],
) -> Result<(), AppError> {
    for key in keys {
        match write.ticket(key).await? {
            None => return Err(ticket_unknown(key)),
            Some(ticket) if ticket.record().project != project => {
                return Err(ticket_other_project(key));
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Every target must exist; circles are checked by the caller where they can arise.
async fn check_dependencies(
    write: &mut dyn TicketWrite,
    references: &[QuestionRef],
) -> Result<(), AppError> {
    for reference in references {
        let known = match reference {
            QuestionRef::Question(key) => write.question(key).await?.is_some(),
            QuestionRef::Ticket(key) => write.ticket(key).await?.is_some(),
        };
        if !known {
            return Err(dependency_unknown(reference));
        }
    }
    Ok(())
}

/// Questions about a deleted ticket lose it and get a new version, as legacy cleaned up.
pub(crate) async fn forget_ticket(
    write: &mut dyn TicketWrite,
    ticket: &Ticket,
    at: Timestamp,
) -> Result<Vec<Change>, AppError> {
    let mut changes = Vec::new();
    for question in write.questions_naming(ticket.id()).await? {
        let touched = question.touched(at);
        changes.push(
            write
                .update_question(&touched, question.record().version)
                .await?,
        );
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use nullradix_domain::TextError;

    use super::*;

    fn option(number: u32, recommended: bool) -> QuestionOption {
        QuestionOption {
            number,
            title: format!("Option {number}"),
            text: String::new(),
            pros: Vec::new(),
            cons: Vec::new(),
            recommended,
        }
    }

    #[test]
    fn the_research_summary_counts_the_options_and_names_the_recommended_one() {
        let summary = |options: &[QuestionOption]| research_summary(options);
        assert_eq!(summary(&[]), "Context added");
        assert_eq!(summary(&[option(1, false)]), "1 option (O1)");
        assert_eq!(summary(&[option(1, true)]), "1 option (O1), O1 recommended");
        let three = [option(3, false), option(4, true), option(5, false)];
        assert_eq!(summary(&three), "3 options (O3 to O5), O4 recommended");
        let two = [option(6, false), option(7, false)];
        assert_eq!(summary(&two), "2 options (O6 to O7)");
    }

    #[test]
    fn maps_question_errors_to_legacy_codes() {
        let key = QuestionKey::parse("ARC-Q1").unwrap();
        let cases = [
            (
                invalid(&QuestionError::InvalidKey(String::new())),
                "question-id-invalid",
            ),
            (
                invalid(&QuestionError::InvalidReference(String::new())),
                "reference-invalid",
            ),
            (
                invalid(&QuestionError::InvalidState(String::new())),
                "question-state-invalid",
            ),
            (
                invalid(&QuestionError::Title(TextError::Empty)),
                "title-empty",
            ),
            (
                invalid(&QuestionError::Occasion(TextError::TooLong(400))),
                "value-too-long",
            ),
            (
                research_invalid(ResearchError::TooManyOptions),
                "research-invalid",
            ),
            (
                research_invalid(ResearchError::RecommendedMultiple),
                "research-recommended-multiple",
            ),
            (refused(&DecisionError::HumanOnly), "human-only"),
            (
                refused(&DecisionError::NotOpen(key.clone())),
                "question-state-invalid",
            ),
            (
                refused(&DecisionError::AlreadyOpen(key.clone())),
                "question-state-invalid",
            ),
            (refused(&DecisionError::Ambiguous), "decision-ambiguous"),
            (
                refused(&DecisionError::UnknownOption(String::from("O9"))),
                "decision-option-unknown",
            ),
            (
                refused(&DecisionError::ReasonMissing),
                "decision-reason-missing",
            ),
            (
                refused(&DecisionError::AutopilotReasonReserved),
                "autopilot-reason-reserved",
            ),
            (
                invalid(&QuestionError::SelfDependency(key.clone())),
                "dependency-self",
            ),
            (
                invalid(&QuestionError::DependencyCycle(vec![key.clone()])),
                "dependency-cycle",
            ),
            (
                QuestionChanges::default().checked().unwrap_err(),
                "nothing-changed",
            ),
            (not_found(&key), "question-not-found"),
            (
                ticket_unknown(&TicketKey::parse("ARC-1").unwrap()),
                "question-ticket-unknown",
            ),
            (
                ticket_other_project(&TicketKey::parse("ARC-1").unwrap()),
                "question-ticket-other-project",
            ),
        ];
        for (error, code) in cases {
            assert_eq!(error.code(), code);
        }
    }

    #[test]
    fn refusals_of_an_input_name_its_field() {
        let field = |error: &AppError| error.fields().first().map(|issue| issue.field.clone());
        let title = invalid(&QuestionError::Title(TextError::Empty));
        assert_eq!(field(&title).as_deref(), Some("title"));
        assert_eq!(title.fields()[0].message, title.message());
        let cases = [
            (
                invalid(&QuestionError::Occasion(TextError::TooLong(400))),
                "occasion",
            ),
            (
                invalid(&QuestionError::Description(TextError::TooLong(20_000))),
                "description",
            ),
            (invalid(&QuestionError::TooManyTickets), "tickets"),
            (invalid(&QuestionError::TooManyDependencies), "dependsOn"),
            (ticket_keys(&[String::from("nope")]).unwrap_err(), "tickets"),
            (
                references(&[String::from("nope")]).unwrap_err(),
                "dependsOn",
            ),
            (
                tags_invalid(&RuleError::LabelTooLong {
                    label: String::from("x"),
                    length: 101,
                }),
                "tags",
            ),
        ];
        for (error, expected) in cases {
            assert_eq!(field(&error).as_deref(), Some(expected), "{error:?}");
        }
        assert_eq!(
            invalid(&QuestionError::InvalidKey(String::new())).fields(),
            []
        );
    }

    #[test]
    fn filters_read_all_and_blank_as_every_state() {
        assert_eq!(
            QuestionFilter::parse(Some("all"), None, None, None)
                .unwrap()
                .state,
            None
        );
        assert_eq!(
            QuestionFilter::parse(Some(" "), None, None, None)
                .unwrap()
                .state,
            None
        );
        assert_eq!(
            QuestionFilter::parse(Some("open"), Some("arc-7"), Some(" "), Some(" Store ")).unwrap(),
            QuestionFilter {
                state: Some(QuestionState::Open),
                ticket: Some(TicketKey::parse("ARC-7").unwrap()),
                tag: None,
                text: Some(String::from("store")),
            }
        );
        assert_eq!(
            QuestionFilter::parse(Some("offen"), None, None, None)
                .unwrap_err()
                .code(),
            "question-state-invalid"
        );
        assert_eq!(
            QuestionFilter::parse(None, Some("nope"), None, None)
                .unwrap_err()
                .code(),
            "ticket-id-invalid"
        );
    }

    #[test]
    fn ticket_keys_are_sorted_and_references_keep_their_order() {
        let texts = ["arc-2", " ", "ARC-1", "arc-0002"].map(String::from);
        let keys: Vec<String> = ticket_keys(&texts)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(keys, ["ARC-0001", "ARC-0002"]);
        let texts = ["arc-q2", "arc-1", "ARC-Q0002", ""].map(String::from);
        let found: Vec<String> = references(&texts)
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(found, ["ARC-Q0002", "ARC-0001"]);
        assert_eq!(
            references(&[String::from("x")]).unwrap_err().code(),
            "reference-invalid"
        );
    }

    #[test]
    fn open_dependencies_keep_a_question_from_being_ready() {
        assert!(DependencyState::Question(QuestionState::Open).open());
        assert!(!DependencyState::Question(QuestionState::Discarded).open());
        assert!(DependencyState::Ticket(TicketStatus::Blocked).open());
        assert!(!DependencyState::Ticket(TicketStatus::NotNeeded).open());
        assert_eq!(
            DependencyState::Ticket(TicketStatus::InProgress).as_str(),
            "in-progress"
        );
    }
}
