//! Starting a ticket in its own worktree or in one it joins, as legacy `board start` did.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use tokio::sync::{Mutex as AsyncMutex, OwnedMutexGuard};

use nullradix_domain::Id;
use nullradix_domain::{
    Actor, JoinCandidate, JoinWish, Repository, Runner, StatusFacts, StatusRequest, Ticket,
    TicketKey, TicketStatus, Worktree, WorktreeDraft, WorktreePurpose, check_status_change,
    overlapping, pick_join, ticket_branch, ticket_worktree_path,
};

use super::{
    Cleaned, NewWorktree, WorktreeEntry, WorktreeRepository, already_running, board_repo_mismatch,
    host_not_started, invalid,
};
use crate::boards::{self, BoardRepository};
use crate::repositories::RunnerService;
use crate::teams::TeamRepository;
use crate::tickets::{self, TicketService, TicketView, TicketWrite, locked};
use crate::{AppError, ChangeSignal, Clock, IdGenerator};

/// Note shown when git was told to allow long paths in the repository.
const LONG_PATHS_NOTICE: &str =
    "core.longpaths switched on in the repository, so long paths work in worktrees";

/// Who starts: whether the locks are lifted, and whether the request comes from an agent.
#[derive(Debug, Clone, Copy)]
struct Rights {
    force: bool,
    from_agent: bool,
}

/// Where the ticket goes: its own new worktree or an existing one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartMode {
    New,
    /// Joins the worktree of this ticket, or falls back to a new one with a warning.
    JoinTicket(String),
    /// Joins the first open worktree with the same spec and target, else a new one.
    AutoJoin,
    /// Like `AutoJoin`, but a ticket without a spec always gets its own worktree.
    AutoJoinSameSpec,
}

impl StartMode {
    /// The mode of the two start options; they exclude each other.
    pub fn of(join_ticket: Option<String>, join: bool) -> Result<Self, AppError> {
        match (join_ticket, join) {
            (Some(_), true) => Err(AppError::invalid(
                "input-invalid",
                "join a given ticket or join automatically, not both",
            )),
            (Some(host), false) => Ok(Self::JoinTicket(host)),
            (None, true) => Ok(Self::AutoJoin),
            (None, false) => Ok(Self::New),
        }
    }
}

/// A target branch the start created because it was missing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetCreated {
    pub branch: String,
    /// Such as `origin/release`, or the branch or commit of the main checkout.
    pub from: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Started {
    pub ticket: TicketView,
    pub branch: String,
    pub worktree: String,
    /// The ticket joined an existing worktree.
    pub joined: bool,
    pub warnings: Vec<String>,
    pub target_created: Option<TargetCreated>,
    /// Ready worktrees the start removed or kept before it began.
    pub cleanup: Vec<Cleaned>,
}

/// The checkout a start or done happens in.
pub(super) struct Place {
    pub(super) runner: Id<Runner>,
    pub(super) repository: Id<Repository>,
    pub(super) root: String,
    pub(super) cwd: String,
}

enum Link {
    Join(WorktreeEntry),
    New { warning: Option<String> },
}

pub struct WorktreeService {
    pub(super) tickets: Arc<TicketService>,
    boards: Arc<dyn BoardRepository>,
    pub(super) worktrees: Arc<dyn WorktreeRepository>,
    pub(super) runners: Arc<RunnerService>,
    pub(super) clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    pub(super) signal: ChangeSignal,
    /// Resume, ensure and cleanup of one worktree never run side by side.
    locks: Mutex<HashMap<Id<Worktree>, Arc<AsyncMutex<()>>>>,
    /// Tells which tickets have an active team; their worktrees take no other ticket.
    teams: OnceLock<Arc<dyn TeamRepository>>,
}

impl std::fmt::Debug for WorktreeService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorktreeService").finish_non_exhaustive()
    }
}

/// The in-progress locks; a ticket already in progress passes.
fn check_start(
    ticket: &Ticket,
    open: Vec<TicketKey>,
    questions: Vec<String>,
    force: bool,
) -> Result<(), AppError> {
    let facts = StatusFacts {
        acceptance_blank: false,
        open_dependencies: open,
        open_questions: questions,
    };
    let request = StatusRequest {
        by_person: false,
        force,
    };
    check_status_change(
        Some(ticket.status()),
        TicketStatus::InProgress,
        request,
        &facts,
    )
    .map_err(|error| locked(&error))
}

fn refuse_started(ticket: &Ticket) -> Result<(), AppError> {
    match &ticket.record().branch {
        Some(branch) => Err(already_running(ticket.key(), branch)),
        None => Ok(()),
    }
}

impl WorktreeService {
    #[must_use]
    pub fn new(
        tickets: Arc<TicketService>,
        boards: Arc<dyn BoardRepository>,
        worktrees: Arc<dyn WorktreeRepository>,
        runners: Arc<RunnerService>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            tickets,
            boards,
            worktrees,
            runners,
            clock,
            ids,
            signal,
            locks: Mutex::default(),
            teams: OnceLock::new(),
        }
    }

    /// Sets where active teams are read; the worktree of a team is never joined.
    pub fn set_teams(&self, teams: Arc<dyn TeamRepository>) {
        // the first one stays: the composition root sets it once
        let _ = self.teams.set(teams);
    }

    /// Waits for the worktree's turn; the lock is held across the runner call on purpose.
    pub(super) async fn lock_worktree(&self, worktree: Id<Worktree>) -> OwnedMutexGuard<()> {
        let slot = {
            let mut locks = self.locks.lock();
            locks.retain(|_, slot| Arc::strong_count(slot) > 1);
            Arc::clone(locks.entry(worktree).or_default())
        };
        slot.lock_owned().await
    }

    /// Starts the ticket from `cwd` on `runner`, checking in the legacy order.
    #[allow(
        clippy::too_many_arguments,
        reason = "the route fields and who is asking"
    )]
    pub async fn start(
        &self,
        key: &str,
        runner: Id<Runner>,
        cwd: &str,
        mode: StartMode,
        force: bool,
        from_agent: bool,
        actor: &Actor,
    ) -> Result<Started, AppError> {
        // starting links the worktree and sets the status: a member is refused before git runs
        crate::teams::member::refuse_member()?;
        // an agent's force never lifts the locks
        let force = force && !from_agent;
        let view = self.tickets.get(key).await?.view;
        let ticket = view.ticket;
        let place = self.place(&ticket, runner, cwd).await?;
        refuse_started(&ticket)?;
        // before git creates anything, as the write inside would refuse it too
        if from_agent && ticket.record().awaits_a_person() {
            return Err(crate::auth::decision_needs_person(
                &nullradix_domain::AgentWriteRefusal::EndsWait.to_string(),
            ));
        }
        let questions = view
            .open_questions
            .iter()
            .map(|question| question.key.to_string())
            .collect();
        check_start(&ticket, view.depends_open, questions, force)?;
        let cleanup = self.cleanup(&place).await?;
        let link = match mode {
            StartMode::New => Link::New { warning: None },
            StartMode::JoinTicket(host) => self.host(&ticket, &host, &place).await?,
            StartMode::AutoJoin => self.auto_join(&ticket, &place, false).await?,
            StartMode::AutoJoinSameSpec => self.auto_join(&ticket, &place, true).await?,
        };
        let rights = Rights { force, from_agent };
        let started = self.link_to(&ticket, &place, link, rights, actor).await?;
        Ok(Started { cleanup, ..started })
    }

    /// Joins or creates; a join meeting a worktree being merged or removed creates one instead.
    async fn link_to(
        &self,
        ticket: &Ticket,
        place: &Place,
        link: Link,
        rights: Rights,
        actor: &Actor,
    ) -> Result<Started, AppError> {
        let warning = match link {
            Link::Join(entry) => {
                if let Some(started) = self.join(ticket, entry, rights, actor).await? {
                    return Ok(started);
                }
                Some(format!(
                    "the worktree {} would join is being merged or removed; it gets its own worktree",
                    ticket.key()
                ))
            }
            Link::New { warning } => warning,
        };
        self.create(ticket, place, warning, rights, actor).await
    }

    /// The checkout of `cwd`, the repository of the ticket's board.
    pub(super) async fn place(
        &self,
        ticket: &Ticket,
        runner: Id<Runner>,
        cwd: &str,
    ) -> Result<Place, AppError> {
        let board = ticket.record().board;
        let summary = self
            .boards
            .get(board)
            .await?
            .ok_or_else(|| boards::not_found(board))?;
        let (located, found) = self.runners.recorded(runner, cwd).await?;
        match (summary.board.repository(), found) {
            (Some(wanted), Some(repository)) if repository.id() == wanted => Ok(Place {
                runner,
                repository: wanted,
                root: located.root,
                cwd: cwd.trim().to_owned(),
            }),
            _ => Err(board_repo_mismatch(ticket.key())),
        }
    }

    /// The host's worktree, or a new one with a warning when the targets differ.
    async fn host(&self, ticket: &Ticket, host: &str, place: &Place) -> Result<Link, AppError> {
        let host = self.tickets.get(host).await?.view.ticket;
        let entry = self
            .worktrees
            .of_ticket(host.id())
            .await?
            .filter(|entry| {
                let record = entry.worktree.record();
                record.repository == place.repository && record.runner == place.runner
            })
            .ok_or_else(|| host_not_started(host.key()))?;
        if ticket.record().target_branch != host.record().target_branch {
            return Ok(Link::New {
                warning: Some(format!(
                    "{} has another target branch than {}; it gets its own worktree",
                    ticket.key(),
                    host.key()
                )),
            });
        }
        let list = self.tickets_of(&entry).await?;
        if let Some(other) = overlapping(ticket, &list) {
            return Ok(Link::New {
                warning: Some(format!(
                    "the areas of {} overlap with {}; it gets its own worktree",
                    ticket.key(),
                    other.key()
                )),
            });
        }
        Ok(Link::Join(entry))
    }

    async fn auto_join(
        &self,
        ticket: &Ticket,
        place: &Place,
        same_spec_only: bool,
    ) -> Result<Link, AppError> {
        Ok(match self.find_join(ticket, place, same_spec_only).await? {
            Some(entry) => Link::Join(entry),
            None => Link::New { warning: None },
        })
    }

    /// The first open work worktree in registry order the ticket may join.
    async fn find_join(
        &self,
        ticket: &Ticket,
        place: &Place,
        same_spec_only: bool,
    ) -> Result<Option<WorktreeEntry>, AppError> {
        let mut entries: Vec<WorktreeEntry> = self
            .worktrees
            .list(place.repository, place.runner)
            .await?
            .into_iter()
            .filter(|entry| entry.worktree.record().purpose == WorktreePurpose::Work)
            .collect();
        let paths: Vec<String> = entries
            .iter()
            .map(|entry| entry.worktree.path().as_str().to_owned())
            .collect();
        let exists = self.runners.folders_exist(place.runner, &paths).await?;
        let with_team = match self.teams.get() {
            Some(teams) => teams.active_ticket_keys().await?,
            None => std::collections::HashSet::new(),
        };
        let mut candidates = Vec::with_capacity(entries.len());
        for (entry, folder_exists) in entries.iter().zip(exists) {
            let worktree = &entry.worktree;
            let open = !worktree.removed() && !worktree.record().ready_to_merge && folder_exists;
            let list = if open {
                self.tickets_of(entry).await?
            } else {
                Vec::new()
            };
            candidates.push(JoinCandidate {
                worktree,
                folder_exists,
                targets: list
                    .iter()
                    .map(|other| other.record().target_branch.clone())
                    .collect(),
                specs: list
                    .iter()
                    .map(|other| other.record().spec.clone())
                    .collect(),
                overlap: overlapping(ticket, &list).is_some(),
                team: entry
                    .tickets
                    .iter()
                    .any(|link| with_team.contains(&link.key.to_string())),
            });
        }
        let record = ticket.record();
        let wish = JoinWish {
            target: record.target_branch.as_ref(),
            spec: record.spec.as_deref(),
            same_spec_only,
        };
        let picked = pick_join(&candidates, wish);
        drop(candidates);
        Ok(picked.map(|index| entries.swap_remove(index)))
    }

    /// The entry's tickets in join order; deleted ones drop out as in legacy.
    async fn tickets_of(&self, entry: &WorktreeEntry) -> Result<Vec<Ticket>, AppError> {
        let mut tickets = Vec::with_capacity(entry.tickets.len());
        for link in &entry.tickets {
            if let Some(read) = self.tickets.repository().get(&link.key).await? {
                tickets.push(read.row.ticket);
            }
        }
        Ok(tickets)
    }

    async fn join(
        &self,
        ticket: &Ticket,
        entry: WorktreeEntry,
        rights: Rights,
        actor: &Actor,
    ) -> Result<Option<Started>, AppError> {
        let mut write = self.tickets.repository().begin().await?;
        let before = fresh(write.as_mut(), ticket.key(), rights.force).await?;
        let joined = write
            .join_worktree(entry.worktree.id(), before.id(), self.clock.now())
            .await?;
        if joined.is_none() {
            return Ok(None);
        }
        self.link(
            write,
            &before,
            &entry.worktree,
            actor,
            "joined",
            rights.from_agent,
        )
        .await?;
        let started = self
            .started(ticket.key(), &entry.worktree, true, Vec::new(), None)
            .await?;
        Ok(Some(started))
    }

    /// The git step first; the records follow in one write, without rollback as in legacy.
    async fn create(
        &self,
        ticket: &Ticket,
        place: &Place,
        warning: Option<String>,
        rights: Rights,
        actor: &Actor,
    ) -> Result<Started, AppError> {
        let record = ticket.record();
        let branch = ticket_branch(&record.key, record.title.as_str());
        let path =
            ticket_worktree_path(&place.root, &record.key).map_err(|error| invalid(&error))?;
        let target = record
            .target_branch
            .as_ref()
            .map(|name| name.as_str().to_owned());
        let request = NewWorktree {
            cwd: place.cwd.clone(),
            root: place.root.clone(),
            branch: branch.as_str().to_owned(),
            path: path.as_str().to_owned(),
            target: target.clone(),
        };
        // a start committing after this check still leaves git's work behind, as in legacy
        if let Some(entry) = self.worktrees.of_ticket(ticket.id()).await? {
            return Err(already_running(
                ticket.key(),
                entry.worktree.branch().as_str(),
            ));
        }
        let created = self.runners.create_worktree(place.runner, &request).await?;
        let now = self.clock.now();
        let draft = WorktreeDraft {
            repository: place.repository,
            runner: place.runner,
            branch,
            target_branch: record.target_branch.clone(),
            path,
            purpose: WorktreePurpose::Work,
        };
        let worktree = Worktree::new(self.ids.next(), draft, now).seen_present(now);
        let mut write = self.tickets.repository().begin().await?;
        let before = fresh(write.as_mut(), ticket.key(), rights.force).await?;
        // git proved branch and folder gone; a live row with this branch is stale
        write
            .retire_branch(place.repository, place.runner, worktree.branch(), now)
            .await?;
        write.insert_worktree(&worktree, before.id()).await?;
        self.link(
            write,
            &before,
            &worktree,
            actor,
            "started",
            rights.from_agent,
        )
        .await?;
        let mut warnings: Vec<String> = warning.into_iter().collect();
        if created.long_paths_enabled {
            warnings.push(LONG_PATHS_NOTICE.to_owned());
        }
        let target_created = target
            .zip(created.target_created_from)
            .map(|(branch, from)| TargetCreated { branch, from });
        self.started(ticket.key(), &worktree, false, warnings, target_created)
            .await
    }

    /// Shows the worktree on the ticket and moves it to in progress, then commits.
    async fn link(
        &self,
        mut write: Box<dyn TicketWrite>,
        before: &Ticket,
        worktree: &Worktree,
        actor: &Actor,
        note: &str,
        from_agent: bool,
    ) -> Result<(), AppError> {
        let record = before.record();
        let mut after = record.clone();
        after.branch = Some(worktree.branch().as_str().to_owned());
        after.worktree = Some(worktree.path().as_str().to_owned());
        after.status = TicketStatus::InProgress;
        after.blocked_reason = None;
        let mut index = crate::tickets::WriteIndex::around(record, &after);
        crate::tickets::guard_agent_write(write.as_mut(), from_agent, before, &after, &mut index)
            .await?;
        let now = self.clock.now();
        let revised = before.revised(after, now);
        let history = self
            .tickets
            .history(before, &revised, actor, now, Some(note));
        crate::teams::member::refuse_member_write(&history)?;
        let change = write.update(&revised, record.version, &history).await?;
        write.commit().await?;
        self.signal.notify(&change);
        Ok(())
    }

    async fn started(
        &self,
        key: &TicketKey,
        worktree: &Worktree,
        joined: bool,
        warnings: Vec<String>,
        target_created: Option<TargetCreated>,
    ) -> Result<Started, AppError> {
        Ok(Started {
            ticket: self.tickets.get(&key.to_string()).await?.view,
            branch: worktree.branch().as_str().to_owned(),
            worktree: worktree.path().as_str().to_owned(),
            joined,
            warnings,
            target_created,
            cleanup: Vec::new(),
        })
    }
}

/// The ticket read again inside the write; a start meanwhile is still refused.
async fn fresh(
    write: &mut dyn TicketWrite,
    key: &TicketKey,
    force: bool,
) -> Result<Ticket, AppError> {
    let ticket = tickets::load(write, key, None).await?;
    refuse_started(&ticket)?;
    let index = write
        .dependency_index(&ticket.record().depends_on, crate::tickets::Reach::Direct)
        .await?;
    let questions = tickets::open_question_keys(write, ticket.id()).await?;
    check_start(
        &ticket,
        index.open_dependencies(&ticket.record().depends_on),
        questions,
        force,
    )?;
    Ok(ticket)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_join_options_exclude_each_other() {
        assert_eq!(StartMode::of(None, false).unwrap(), StartMode::New);
        assert_eq!(StartMode::of(None, true).unwrap(), StartMode::AutoJoin);
        assert_eq!(
            StartMode::of(Some(String::from("ARC-1")), false).unwrap(),
            StartMode::JoinTicket(String::from("ARC-1"))
        );
        let both = StartMode::of(Some(String::from("ARC-1")), true).unwrap_err();
        assert_eq!(both.code(), "input-invalid");
    }
}
