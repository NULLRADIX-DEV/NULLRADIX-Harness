//! Boards group a project's tickets; actors record who changes them.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Actor, ActorKind, ActorName, Board, BoardError, BoardName, CheckoutPath, Id, Project,
    Repository, Runner, TargetBranch, Ticket, TicketKey, Version,
};

use crate::projects::{self, ProjectRepository};
use crate::repositories::{BranchCreation, RunnerService, refusal_on};
use crate::tickets::{self, TicketRepository};
use crate::{AppError, Change, ChangeSignal, Clock, IdGenerator};

#[async_trait]
pub trait ActorRepository: Send + Sync {
    /// The actor of this kind and name, created as `candidate` when it does not exist yet.
    async fn ensure(&self, candidate: &Actor) -> Result<Actor, AppError>;
}

/// A board with what lists show next to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoardSummary {
    pub board: Board,
    pub project_key: String,
    pub owner_name: String,
    /// Name of the repository the board points to.
    pub repository_name: Option<String>,
    /// Tickets neither done nor not needed.
    pub open_tickets: u32,
}

#[async_trait]
pub trait BoardRepository: Send + Sync {
    /// Fails with [`crate::projects::not_found`] when the project does not exist.
    async fn insert(&self, board: &Board) -> Result<Change, AppError>;
    /// Boards of `project`, or of all projects, by project key and then name.
    async fn list(&self, project: Option<Id<Project>>) -> Result<Vec<BoardSummary>, AppError>;
    async fn get(&self, id: Id<Board>) -> Result<Option<BoardSummary>, AppError>;
    async fn update(&self, board: &Board, expected: Version) -> Result<Change, AppError>;
    /// Boards pointing to the repository checked out on `runner` at `key`.
    async fn list_by_checkout(
        &self,
        runner: Id<Runner>,
        key: &CheckoutPath,
    ) -> Result<Vec<BoardSummary>, AppError>;
}

fn invalid(error: &BoardError) -> AppError {
    let (text, empty) = match error {
        BoardError::Name(text) => (text, "board-name-empty"),
        BoardError::ActorName(text) => (text, "actor-name-empty"),
    };
    AppError::text(*text, empty, error.to_string())
}

#[must_use]
pub fn not_found(id: Id<Board>) -> AppError {
    AppError::not_found("board-not-found", format!("board {id} does not exist"))
}

/// The target branch a create-branch call made or found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreatedBranch {
    /// The trimmed name.
    pub name: String,
    /// False when a local branch of that name was there already.
    pub created: bool,
    /// Where the new branch starts: `origin/<name>`, the checked-out branch or a short hash.
    pub from: Option<String>,
}

#[must_use]
pub fn board_has_started_tickets(board: &str, started: usize) -> AppError {
    let (count, them) = if started == 1 {
        ("1 started ticket".to_owned(), "it")
    } else {
        (format!("{started} started tickets"), "them")
    };
    AppError::conflict(
        "board-has-started-tickets",
        format!(
            "board {board} has {count}; merging {them} or clearing {} branch link releases {them}",
            if started == 1 { "its" } else { "their" },
        ),
    )
}

#[must_use]
pub fn branch_name_empty() -> AppError {
    AppError::invalid("branch-name-empty", "the branch name is empty")
}

#[must_use]
pub fn board_repository_missing(board: &str) -> AppError {
    AppError::invalid(
        "board-repository-missing",
        format!("board {board} points to no repository"),
    )
}

#[must_use]
pub fn checkout_missing(board: &str) -> AppError {
    AppError::invalid(
        "checkout-missing",
        format!("the repository of board {board} has no checkout on this machine"),
    )
}

#[must_use]
pub fn branch_no_commit() -> AppError {
    AppError::invalid(
        "no-commit",
        "the repository has no commit to start the branch from",
    )
}

#[must_use]
pub fn branch_case_clash(existing: &str) -> AppError {
    let hint = if existing.starts_with("origin/") {
        "; rename it there or run git fetch --prune if it is gone"
    } else {
        ""
    };
    AppError::invalid(
        "branch-case-clash",
        format!("branch {existing} exists already in another case{hint}"),
    )
}

/// The error for a board missing from `project`: the project itself, or the board.
pub(crate) async fn missing(
    projects: &dyn ProjectRepository,
    project: Id<Project>,
    board: Id<Board>,
) -> AppError {
    match projects.get(project).await {
        Ok(Some(_)) => not_found(board),
        Ok(None) => projects::not_found(project),
        Err(error) => error,
    }
}

/// The person at this machine, as the actor every token and browser session acts for.
pub async fn local_person(
    actors: &dyn ActorRepository,
    name: &str,
    ids: &dyn IdGenerator,
    clock: &dyn Clock,
) -> Result<Actor, AppError> {
    let name = ActorName::parse(name).map_err(|error| invalid(&error))?;
    let candidate = Actor::new(
        Id::from_uuid(ids.next_uuid()),
        ActorKind::Human,
        name,
        clock.now(),
    );
    actors.ensure(&candidate).await
}

pub struct BoardService {
    repository: Arc<dyn BoardRepository>,
    projects: Arc<dyn ProjectRepository>,
    tickets: Arc<dyn TicketRepository>,
    runners: Arc<RunnerService>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
}

impl std::fmt::Debug for BoardService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoardService").finish_non_exhaustive()
    }
}

impl BoardService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn BoardRepository>,
        projects: Arc<dyn ProjectRepository>,
        tickets: Arc<dyn TicketRepository>,
        runners: Arc<RunnerService>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            projects,
            tickets,
            runners,
            clock,
            ids,
            signal,
        }
    }

    pub async fn create(
        &self,
        project: Id<Project>,
        name: &str,
        owner: &Actor,
    ) -> Result<BoardSummary, AppError> {
        let name = BoardName::parse(name).map_err(|error| invalid(&error))?;
        let board = Board::new(self.ids.next(), project, name, owner.id(), self.clock.now());
        let change = self.repository.insert(&board).await?;
        self.signal.notify(&change);
        self.repository
            .get(board.id())
            .await?
            .ok_or_else(|| not_found(board.id()))
    }

    /// Boards of an existing `project`, or of all projects.
    pub async fn list(&self, project: Option<Id<Project>>) -> Result<Vec<BoardSummary>, AppError> {
        let boards = self.repository.list(project).await?;
        if let Some(project) = project
            && boards.is_empty()
            && self.projects.get(project).await?.is_none()
        {
            return Err(projects::not_found(project));
        }
        Ok(boards)
    }

    /// The board, checked to belong to `project`.
    pub async fn get(&self, project: Id<Project>, id: Id<Board>) -> Result<BoardSummary, AppError> {
        match self.repository.get(id).await? {
            Some(summary) if summary.board.project() == project => Ok(summary),
            _ if self.projects.get(project).await?.is_none() => Err(projects::not_found(project)),
            _ => Err(not_found(id)),
        }
    }

    /// Branches of the board's repository on the local runner; none without a checkout.
    pub async fn branches(
        &self,
        project: Id<Project>,
        id: Id<Board>,
    ) -> Result<Vec<String>, AppError> {
        let summary = self.get(project, id).await?;
        let Some(repository) = summary.board.repository() else {
            return Ok(Vec::new());
        };
        let local = self.runners.local().id();
        match self.runners.root(local, repository).await? {
            Some(root) => self.runners.branches(local, &root).await,
            None => Ok(Vec::new()),
        }
    }

    /// Makes the target branch `name` locally in the board's repository on the local runner.
    pub async fn create_branch(
        &self,
        project: Id<Project>,
        id: Id<Board>,
        name: &str,
    ) -> Result<CreatedBranch, AppError> {
        let target = TargetBranch::parse(name)
            .map_err(|error| tickets::invalid(&error))?
            .ok_or_else(branch_name_empty)?;
        let summary = self.get(project, id).await?;
        let board = summary.board.name().as_str();
        let repository = summary
            .board
            .repository()
            .ok_or_else(|| board_repository_missing(board))?;
        let local = self.runners.local().id();
        let root = self
            .runners
            .root(local, repository)
            .await?
            .ok_or_else(|| checkout_missing(board))?;
        let creation = self
            .runners
            .create_branch(local, &root, target.as_str())
            .await?;
        let name = target.as_str().to_owned();
        match creation {
            BranchCreation::Created { from } => Ok(CreatedBranch {
                name,
                created: true,
                from: Some(from),
            }),
            BranchCreation::Existed => Ok(CreatedBranch {
                name,
                created: false,
                from: None,
            }),
            BranchCreation::CaseClash { existing } => Err(branch_case_clash(&existing)),
            BranchCreation::NoCommit => Err(branch_no_commit()),
        }
    }

    /// Renames the board; the same name returns it unchanged.
    pub async fn rename(
        &self,
        project: Id<Project>,
        id: Id<Board>,
        name: &str,
        expected: Version,
    ) -> Result<BoardSummary, AppError> {
        let name = BoardName::parse(name).map_err(|error| invalid(&error))?;
        let current = self.get(project, id).await?;
        if current.board.version() != expected {
            return Err(AppError::version_conflict("board", id));
        }
        let Some(renamed) = current.board.renamed(name, self.clock.now()) else {
            return Ok(current);
        };
        let change = self.repository.update(&renamed, expected).await?;
        self.signal.notify(&change);
        Ok(BoardSummary {
            board: renamed,
            ..current
        })
    }

    /// Points the board to the repository checked out at `path` on `runner`.
    pub async fn set_repository(
        &self,
        project: Id<Project>,
        id: Id<Board>,
        runner: Id<Runner>,
        path: &str,
        expected: Version,
    ) -> Result<BoardSummary, AppError> {
        let current = self.get(project, id).await?;
        if current.board.version() != expected {
            return Err(AppError::version_conflict("board", id));
        }
        let repository = self
            .runners
            .checkout(runner, path)
            .await
            .map_err(|error| refusal_on(error, "path"))?;
        if current.board.repository() != Some(repository.id()) {
            self.refuse_started(&current).await?;
        }
        let name = repository.name().as_str().to_owned();
        let pointed = self
            .point(current, Some(repository.id()), Some(name), expected)
            .await?;
        self.record_remote(project, runner, path).await;
        Ok(pointed)
    }

    /// Gives `project` the git remote of the checkout at `path` unless it has one; best effort.
    pub async fn record_remote(&self, project: Id<Project>, runner: Id<Runner>, path: &str) {
        if !matches!(self.project_remote(project).await, Ok(None)) {
            return;
        }
        // the remote belongs to the checkout root, not to a folder inside it
        let Ok(located) = self.runners.locate(runner, path).await else {
            return;
        };
        if let Some(remote) = self.runners.remote_of(runner, &located.root).await {
            self.keep_remote(project, &remote).await;
        }
    }

    /// Keeps a normalized remote for `project`; a failure is logged, never raised.
    pub async fn keep_remote(&self, project: Id<Project>, remote: &str) {
        match self
            .projects
            .set_remote_url(project, remote, self.clock.now())
            .await
        {
            Ok(Some(change)) => self.signal.notify(&change),
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(code = error.code(), "cannot keep the remote of a project");
            }
        }
    }

    /// The git remote kept for `project`; none until a checkout of it was seen.
    pub async fn project_remote(&self, project: Id<Project>) -> Result<Option<String>, AppError> {
        Ok(self
            .projects
            .get(project)
            .await?
            .and_then(|found| found.remote_url().map(str::to_owned)))
    }

    /// The board without a repository; one without returns unchanged.
    pub async fn clear_repository(
        &self,
        project: Id<Project>,
        id: Id<Board>,
        expected: Version,
    ) -> Result<BoardSummary, AppError> {
        let current = self.get(project, id).await?;
        if current.board.version() != expected {
            return Err(AppError::version_conflict("board", id));
        }
        if current.board.repository().is_some() {
            self.refuse_started(&current).await?;
        }
        self.point(current, None, None, expected).await
    }

    /// Refuses while tickets of the board have a branch link; they belong to its repository.
    async fn refuse_started(&self, current: &BoardSummary) -> Result<(), AppError> {
        let mut read = self.tickets.begin().await?;
        let tickets = read.board_tickets(current.board.id()).await?;
        drop(read);
        let started = tickets
            .iter()
            .filter(|ticket| ticket.record().branch.is_some())
            .count();
        if started == 0 {
            return Ok(());
        }
        Err(board_has_started_tickets(
            current.board.name().as_str(),
            started,
        ))
    }

    async fn point(
        &self,
        current: BoardSummary,
        repository: Option<Id<Repository>>,
        repository_name: Option<String>,
        expected: Version,
    ) -> Result<BoardSummary, AppError> {
        let Some(next) = current.board.with_repository(repository, self.clock.now()) else {
            return Ok(current);
        };
        let change = self.repository.update(&next, expected).await?;
        self.signal.notify(&change);
        Ok(BoardSummary {
            board: next,
            repository_name,
            ..current
        })
    }

    /// Boards pointing to the repository `path` on `runner` is in; none outside of one.
    pub async fn list_by_checkout(
        &self,
        runner: Id<Runner>,
        path: &str,
    ) -> Result<Vec<BoardSummary>, AppError> {
        let found = self
            .runners
            .key(runner, path)
            .await
            .map_err(|error| refusal_on(error, "path"))?;
        match found {
            Some(key) => self.repository.list_by_checkout(runner, &key).await,
            None => Ok(Vec::new()),
        }
    }

    /// Key of the one project whose boards claim the repository holding `path` on `runner`.
    pub async fn project_key_at(
        &self,
        runner: Id<Runner>,
        path: &str,
    ) -> Result<Option<String>, AppError> {
        Ok(self
            .sole_project_at(runner, path)
            .await?
            .map(|(_, key)| key))
    }

    /// Like `project_key_at` on the daemon's own runner, naming the project by id.
    pub async fn local_project_at(&self, path: &str) -> Result<Option<Id<Project>>, AppError> {
        match self.local_checkout_at(path).await {
            Some(checkout) => self.local_project_of(&checkout).await,
            None => Ok(None),
        }
    }

    /// The checkout of the daemon's own runner holding `path`; this reads the folder and runs git.
    pub async fn local_checkout_at(&self, path: &str) -> Option<CheckoutPath> {
        self.checkout_at(self.runners.local().id(), path).await
    }

    /// The project all boards of `checkout` on the daemon's own runner belong to; reads the store.
    pub async fn local_project_of(
        &self,
        checkout: &CheckoutPath,
    ) -> Result<Option<Id<Project>>, AppError> {
        let runner = self.runners.local().id();
        Ok(self
            .sole_project_of(runner, checkout)
            .await?
            .map(|(project, _)| project))
    }

    async fn checkout_at(&self, runner: Id<Runner>, path: &str) -> Option<CheckoutPath> {
        // a folder that cannot be located names none: a lookup for a label never fails a write
        match self.runners.key(runner, path).await {
            Ok(checkout) => checkout,
            Err(error) => {
                tracing::warn!(code = error.code(), "cannot locate the folder of a writer");
                None
            }
        }
    }

    async fn sole_project_at(
        &self,
        runner: Id<Runner>,
        path: &str,
    ) -> Result<Option<(Id<Project>, String)>, AppError> {
        match self.checkout_at(runner, path).await {
            Some(checkout) => self.sole_project_of(runner, &checkout).await,
            None => Ok(None),
        }
    }

    async fn sole_project_of(
        &self,
        runner: Id<Runner>,
        checkout: &CheckoutPath,
    ) -> Result<Option<(Id<Project>, String)>, AppError> {
        let boards = self.repository.list_by_checkout(runner, checkout).await?;
        let mut projects = boards
            .into_iter()
            .map(|summary| (summary.board.project(), summary.project_key));
        let Some(first) = projects.next() else {
            return Ok(None);
        };
        Ok(projects
            .all(|(project, _)| project == first.0)
            .then_some(first))
    }

    /// Deletes the board with its tickets; open ones only with `delete_open`, as in legacy.
    pub async fn delete(
        &self,
        project: Id<Project>,
        id: Id<Board>,
        expected: Version,
        delete_open: bool,
        actor: &Actor,
        from_agent: bool,
    ) -> Result<Vec<TicketKey>, AppError> {
        if from_agent {
            return Err(crate::auth::decision_needs_person("deleting a board"));
        }
        let mut write = self.tickets.begin().await?;
        let board = match write.board(id).await? {
            Some((board, _)) if board.project() == project => board,
            _ => {
                drop(write);
                return Err(missing(self.projects.as_ref(), project, id).await);
            }
        };
        if board.version() != expected {
            return Err(AppError::version_conflict("board", id));
        }
        let doomed = write.board_tickets(id).await?;
        let open: Vec<&TicketKey> = doomed
            .iter()
            .filter(|ticket| ticket.status().is_open())
            .map(Ticket::key)
            .collect();
        if !open.is_empty() && !delete_open {
            return Err(tickets::board_has_open_tickets(&open));
        }
        let now = self.clock.now();
        let mut changes =
            tickets::remove(write.as_mut(), &doomed, actor, now, self.ids.as_ref()).await?;
        changes.push(write.delete_board(id, expected, now).await?);
        write.commit().await?;
        if let Some(last) = changes.last() {
            self.signal.notify(last);
        }
        Ok(doomed.iter().map(|ticket| ticket.key().clone()).collect())
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::TextError;

    use super::*;

    #[test]
    fn a_case_clash_on_the_origin_names_the_way_out() {
        let local = branch_case_clash("release/1");
        assert_eq!(local.code(), "branch-case-clash");
        assert_eq!(
            local.message(),
            "branch release/1 exists already in another case"
        );
        let remote = branch_case_clash("origin/release/1");
        assert_eq!(
            remote.message(),
            "branch origin/release/1 exists already in another case; rename it there or run git fetch --prune if it is gone"
        );
    }

    #[test]
    fn maps_validation_errors_to_stable_codes() {
        assert_eq!(
            invalid(&BoardError::Name(TextError::Empty)).code(),
            "board-name-empty"
        );
        assert_eq!(
            invalid(&BoardError::ActorName(TextError::TooLong(100))).code(),
            "value-too-long"
        );
        let id = Id::from_uuid(uuid::Uuid::from_u128(1));
        assert_eq!(not_found(id).code(), "board-not-found");
    }
}
