//! State rules of a ticket: each takes the current state and a request and returns the next state.

use crate::{
    BLOCKED_REASON_MAX, Board, HUMAN_INTERACTION, Id, StatusLock, Ticket, TicketError, TicketKey,
    TicketRecord, TicketStatus, Timestamp, optional_text, strip_fence,
};

/// Why a claim for an agent is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ClaimError {
    #[error("{key} is already assigned to {assignee}; take the next free ticket")]
    Assigned { key: TicketKey, assignee: String },
    #[error(transparent)]
    Locked(#[from] StatusLock),
}

/// The ticket is not blocked on a person.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{key} waits for no acceptance; only blocked with \"{HUMAN_INTERACTION} ...\"")]
pub struct AcceptError {
    pub key: TicketKey,
}

/// Another agent plans the ticket right now.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{owner} is planning {key} right now")]
pub struct PlanningClaimed {
    pub owner: String,
    pub key: TicketKey,
}

/// Why a ticket cannot go to another board.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BoardMoveError {
    #[error("{key} is on board {board} already")]
    AlreadyThere { key: TicketKey, board: String },
    #[error("board {0} belongs to another project; tickets move only within one")]
    OtherProject(Id<Board>),
    #[error(
        "{key} runs on branch {branch} in another repository; merge it or clear its branch link first"
    )]
    WorktreeElsewhere { key: TicketKey, branch: String },
}

/// What a plan writes; a text left out stays as it is.
#[derive(Debug, Clone, Copy)]
pub struct PlanChange<'a> {
    pub plan: Option<&'a str>,
    pub handbook: Option<&'a str>,
    pub diagram: Option<&'a str>,
    pub acceptance: Option<&'a str>,
    pub status: TicketStatus,
    pub by: &'a str,
    pub at: Timestamp,
}

impl TicketRecord {
    /// The block reason after a change: it lives only in blocked, and a new one needs blocked.
    pub fn blocked_reason_after(
        &self,
        status: TicketStatus,
        given: Option<Option<&str>>,
    ) -> Result<Option<String>, TicketError> {
        match given {
            Some(Some(text)) => {
                let reason = optional_text(text, BLOCKED_REASON_MAX)
                    .map(|text| text.map(str::to_owned))
                    .map_err(TicketError::BlockedReason)?;
                if reason.is_some() && status != TicketStatus::Blocked {
                    return Err(TicketError::BlockedReasonNotBlocked);
                }
                Ok(reason)
            }
            None if status == TicketStatus::Blocked && self.status == TicketStatus::Blocked => {
                Ok(self.blocked_reason.clone())
            }
            Some(None) | None => Ok(None),
        }
    }

    /// Keeps a block reason only from blocked to blocked.
    fn reason_kept(mut self, before: TicketStatus) -> Self {
        if self.status != TicketStatus::Blocked || before != TicketStatus::Blocked {
            self.blocked_reason = None;
        }
        self
    }

    /// The state on `target`, another board of the same project; `from` is the current board.
    pub fn on_board(&self, from: &Board, target: &Board) -> Result<Self, BoardMoveError> {
        if self.board == target.id() {
            return Err(BoardMoveError::AlreadyThere {
                key: self.key.clone(),
                board: target.name().as_str().to_owned(),
            });
        }
        if self.project != target.project() {
            return Err(BoardMoveError::OtherProject(target.id()));
        }
        if let Some(branch) = &self.branch
            && from.repository() != target.repository()
        {
            return Err(BoardMoveError::WorktreeElsewhere {
                key: self.key.clone(),
                branch: branch.clone(),
            });
        }
        Ok(Self {
            board: target.id(),
            ..self.clone()
        })
    }
}

impl Ticket {
    /// Moves to a column; the reason of blocked stays only in blocked.
    #[must_use]
    pub fn moved(&self, status: TicketStatus, acceptance: Option<&str>) -> TicketRecord {
        let mut after = self.record().clone();
        after.status = status;
        if let Some(acceptance) = acceptance {
            acceptance.clone_into(&mut after.acceptance);
        }
        after.reason_kept(self.record().status)
    }

    /// The claim checks needing no reads: taken already, and not needed for agents.
    pub fn claim_precheck(&self, status: TicketStatus, force: bool) -> Result<(), ClaimError> {
        if force {
            return Ok(());
        }
        let record = self.record();
        // even the same name: several sessions often share one, only this keeps a claim exclusive
        if let Some(current) = &record.assignee {
            return Err(ClaimError::Assigned {
                key: record.key.clone(),
                assignee: current.clone(),
            });
        }
        if status == TicketStatus::NotNeeded {
            return Err(StatusLock::NotNeededByPeople.into());
        }
        Ok(())
    }

    /// Hands the ticket to an agent; the locks of the new status are checked by the caller.
    #[must_use]
    pub fn claimed(&self, assignee: String, status: TicketStatus) -> TicketRecord {
        let mut after = self.record().clone();
        after.assignee = Some(assignee);
        after.status = status;
        after.reason_kept(self.record().status)
    }

    /// Clears the assignee and applies a given status; the caller checks its locks.
    #[must_use]
    pub fn released(&self, status: Option<TicketStatus>) -> TicketRecord {
        let mut after = self.record().clone();
        after.assignee = None;
        after.status = status.unwrap_or(after.status);
        after.reason_kept(self.record().status)
    }

    /// Finishes a ticket blocked on a person.
    pub fn accepted(&self) -> Result<TicketRecord, AcceptError> {
        let record = self.record();
        if !record.awaits_a_person() {
            return Err(AcceptError {
                key: record.key.clone(),
            });
        }
        let mut after = record.clone();
        after.status = TicketStatus::Done;
        after.blocked_reason = None;
        Ok(after)
    }

    /// Writes the plan; the planning claim ends and the ticket no longer needs planning.
    #[must_use]
    pub fn planned(&self, change: &PlanChange<'_>) -> TicketRecord {
        let mut after = self.record().clone();
        if let Some(plan) = change.plan {
            plan.clone_into(&mut after.plan);
        }
        if let Some(handbook) = change.handbook {
            handbook.clone_into(&mut after.handbook);
        }
        if let Some(diagram) = change.diagram {
            after.diagram = strip_fence(diagram);
        }
        if let Some(acceptance) = change.acceptance.filter(|text| !text.trim().is_empty()) {
            acceptance.clone_into(&mut after.acceptance);
        }
        after.status = change.status;
        after.needs_planning = false;
        after.planning_claim = None;
        after.planned = Some((change.by.to_owned(), change.at));
        after.reason_kept(self.record().status)
    }

    /// Starts a planning claim for `agent`; another agent's live claim refuses it.
    pub fn planning_claimed(
        &self,
        agent: String,
        now: Timestamp,
    ) -> Result<TicketRecord, PlanningClaimed> {
        let record = self.record();
        if let Some((owner, _)) = &record.planning_claim
            && *owner != agent
            && crate::planning_claim_alive(record, now)
        {
            return Err(PlanningClaimed {
                owner: owner.clone(),
                key: record.key.clone(),
            });
        }
        let mut after = record.clone();
        after.planning_claim = Some((agent, now));
        Ok(after)
    }

    /// Ends the planning claim of `agent`; none when someone else holds it or nobody does.
    #[must_use]
    pub fn planning_released(&self, agent: &str) -> Option<TicketRecord> {
        let record = self.record();
        let owner = record
            .planning_claim
            .as_ref()
            .map(|(owner, _)| owner.as_str());
        (owner == Some(agent)).then(|| TicketRecord {
            planning_claim: None,
            ..record.clone()
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::{
        BoardName, HUMAN_INTERACTION, Priority, TicketDraft, TicketTitle, Version,
        planning_claim_alive,
    };

    fn id<T>(value: u128) -> Id<T> {
        Id::from_uuid(uuid::Uuid::from_u128(value))
    }

    fn board(board: u128, project: u128, name: &str) -> Board {
        Board::new(
            id(board),
            id(project),
            BoardName::parse(name).unwrap(),
            id(3),
            Timestamp::from_millis(5),
        )
    }

    fn ticket(status: TicketStatus) -> Ticket {
        let draft = TicketDraft {
            title: TicketTitle::parse("Fix it").unwrap(),
            description: String::new(),
            acceptance: String::new(),
            status,
            priority: Priority::Normal,
            labels: Vec::new(),
            depends_on: Vec::new(),
            needs_planning: true,
            target_branch: None,
            spec: None,
            spec_task: None,
            touches: Vec::new(),
            consumes: Vec::new(),
            produces: Vec::new(),
        };
        Ticket::new(
            id(4),
            TicketKey::parse("ARC-7").unwrap(),
            &board(1, 2, "Main"),
            draft,
            id(3),
            Timestamp::from_millis(9),
        )
    }

    fn blocked(reason: &str) -> Ticket {
        let mut record = ticket(TicketStatus::Blocked).record().clone();
        record.blocked_reason = Some(reason.to_owned());
        Ticket::restore(record)
    }

    fn key(text: &str) -> TicketKey {
        TicketKey::parse(text).unwrap()
    }

    #[test]
    fn a_started_ticket_stays_in_its_repository_and_the_refusal_names_the_way_out() {
        let at = Timestamp::from_millis(6);
        let source = board(1, 2, "Main")
            .with_repository(Some(id(10)), at)
            .unwrap();
        let other = board(5, 2, "Other")
            .with_repository(Some(id(11)), at)
            .unwrap();
        let mut record = ticket(TicketStatus::Backlog).record().clone();
        record.branch = Some(String::from("ticket/ARC-7"));
        let error = record.on_board(&source, &other).unwrap_err();
        assert!(matches!(error, BoardMoveError::WorktreeElsewhere { .. }));
        assert_eq!(
            error.to_string(),
            "ARC-0007 runs on branch ticket/ARC-7 in another repository; \
             merge it or clear its branch link first"
        );
        record.clear_link();
        assert_eq!(record.on_board(&source, &other).unwrap().board, other.id());
    }

    #[test]
    fn moving_out_of_blocked_drops_the_reason_and_staying_keeps_it() {
        let ticket = blocked("Merge: conflict");
        let planned = ticket.moved(TicketStatus::Planned, None);
        assert_eq!(planned.status, TicketStatus::Planned);
        assert_eq!(planned.blocked_reason, None);
        let still = ticket.moved(TicketStatus::Blocked, None);
        assert_eq!(still.blocked_reason.as_deref(), Some("Merge: conflict"));
    }

    #[test]
    fn a_move_writes_the_acceptance_only_when_given() {
        let ticket = ticket(TicketStatus::Backlog);
        assert_eq!(
            ticket
                .moved(TicketStatus::Planned, Some("it works"))
                .acceptance,
            "it works"
        );
        assert_eq!(ticket.moved(TicketStatus::Planned, None).acceptance, "");
        let mut record = ticket.record().clone();
        record.acceptance = String::from("old");
        let written = Ticket::restore(record).moved(TicketStatus::Planned, Some(""));
        assert_eq!(written.acceptance, "");
    }

    #[test]
    fn a_patch_without_a_reason_drops_it_when_leaving_blocked() {
        let record = blocked("Merge: conflict").record().clone();
        let leave = |status, given| record.blocked_reason_after(status, given);
        assert_eq!(leave(TicketStatus::Planned, None), Ok(None));
        assert_eq!(
            leave(TicketStatus::Blocked, None),
            Ok(Some(String::from("Merge: conflict")))
        );
        assert_eq!(
            leave(TicketStatus::Blocked, Some(Some("  later "))),
            Ok(Some(String::from("later")))
        );
        assert_eq!(leave(TicketStatus::Blocked, Some(None)), Ok(None));
        assert_eq!(leave(TicketStatus::Blocked, Some(Some("  "))), Ok(None));
    }

    #[test]
    fn a_reason_outside_blocked_is_refused_and_a_stale_one_goes() {
        let mut record = ticket(TicketStatus::Planned).record().clone();
        record.blocked_reason = Some(String::from("odd"));
        for status in [TicketStatus::Planned, TicketStatus::Done] {
            assert_eq!(record.blocked_reason_after(status, None), Ok(None));
            assert_eq!(
                record.blocked_reason_after(status, Some(Some("new"))),
                Err(TicketError::BlockedReasonNotBlocked)
            );
            assert_eq!(record.blocked_reason_after(status, Some(None)), Ok(None));
            assert_eq!(
                record.blocked_reason_after(status, Some(Some(" "))),
                Ok(None)
            );
        }
    }

    #[test]
    fn a_stale_reason_does_not_come_back_on_the_way_into_blocked() {
        let mut record = ticket(TicketStatus::Planned).record().clone();
        record.blocked_reason = Some(String::from("Human Interaction: old"));
        assert_eq!(
            record.blocked_reason_after(TicketStatus::Blocked, None),
            Ok(None)
        );
        let stale = Ticket::restore(record);
        let plan = PlanChange {
            plan: Some("plan"),
            handbook: None,
            diagram: None,
            acceptance: None,
            status: TicketStatus::Blocked,
            by: "tristan",
            at: Timestamp::from_millis(50),
        };
        for after in [
            stale.moved(TicketStatus::Blocked, None),
            stale.claimed(String::from("max"), TicketStatus::Blocked),
            stale.released(Some(TicketStatus::Blocked)),
            stale.planned(&plan),
        ] {
            assert_eq!(after.blocked_reason, None);
            assert!(!after.awaits_a_person());
        }
        let kept = blocked("Merge: conflict").moved(TicketStatus::Blocked, None);
        assert_eq!(kept.blocked_reason.as_deref(), Some("Merge: conflict"));
    }

    #[test]
    fn a_too_long_reason_is_refused() {
        let record = ticket(TicketStatus::Blocked).record().clone();
        let long = "x".repeat(BLOCKED_REASON_MAX + 1);
        assert!(matches!(
            record.blocked_reason_after(TicketStatus::Blocked, Some(Some(&long))),
            Err(TicketError::BlockedReason(_))
        ));
    }

    #[test]
    fn tickets_move_only_to_another_board_of_their_project() {
        let record = ticket(TicketStatus::Backlog).record().clone();
        let main = board(1, 2, "Main");
        let next = record.on_board(&main, &board(10, 2, "Other")).unwrap();
        assert_eq!(next.board, id(10));
        assert_eq!(next.status, record.status);
        assert_eq!(
            record.on_board(&main, &board(1, 2, "Main")),
            Err(BoardMoveError::AlreadyThere {
                key: key("ARC-7"),
                board: String::from("Main"),
            })
        );
        assert_eq!(
            record.on_board(&main, &board(11, 5, "Foreign")),
            Err(BoardMoveError::OtherProject(id(11)))
        );
    }

    fn on_repository(board: Board, repository: Option<u128>) -> Board {
        match repository {
            Some(repository) => board
                .with_repository(Some(id(repository)), Timestamp::from_millis(6))
                .unwrap(),
            None => board,
        }
    }

    fn started() -> TicketRecord {
        let mut record = ticket(TicketStatus::InProgress).record().clone();
        record.branch = Some(String::from("ticket/ARC-0007-fix-it"));
        record.worktree = Some(String::from("worktrees/ARC-0007"));
        record
    }

    #[test]
    fn a_started_ticket_stays_in_its_repository() {
        let from = on_repository(board(1, 2, "Main"), Some(100));
        let elsewhere = on_repository(board(10, 2, "Other"), Some(101));
        assert_eq!(
            started().on_board(&from, &elsewhere),
            Err(BoardMoveError::WorktreeElsewhere {
                key: key("ARC-7"),
                branch: String::from("ticket/ARC-0007-fix-it"),
            })
        );
        let without = board(11, 2, "Bare");
        assert!(started().on_board(&from, &without).is_err());
        assert!(started().on_board(&without, &from).is_err());
    }

    #[test]
    fn a_started_ticket_moves_between_boards_of_one_repository() {
        let from = on_repository(board(1, 2, "Main"), Some(100));
        let same = on_repository(board(10, 2, "Other"), Some(100));
        assert_eq!(started().on_board(&from, &same).unwrap().board, id(10));
        let bare = board(1, 2, "Main");
        let also_bare = board(10, 2, "Other");
        assert_eq!(started().on_board(&bare, &also_bare).unwrap().board, id(10));
    }

    #[test]
    fn an_unstarted_ticket_moves_between_repositories() {
        let from = on_repository(board(1, 2, "Main"), Some(100));
        let elsewhere = on_repository(board(10, 2, "Other"), Some(101));
        let record = ticket(TicketStatus::Backlog).record().clone();
        assert_eq!(record.on_board(&from, &elsewhere).unwrap().board, id(10));
    }

    #[test]
    fn the_older_board_errors_come_before_the_worktree_rule() {
        let from = on_repository(board(1, 2, "Main"), Some(100));
        assert_eq!(
            started().on_board(&from, &from),
            Err(BoardMoveError::AlreadyThere {
                key: key("ARC-7"),
                board: String::from("Main"),
            })
        );
        let foreign = on_repository(board(11, 5, "Foreign"), Some(101));
        assert_eq!(
            started().on_board(&from, &foreign),
            Err(BoardMoveError::OtherProject(id(11)))
        );
    }

    #[test]
    fn a_claim_sets_the_assignee_and_status() {
        let after =
            ticket(TicketStatus::Planned).claimed(String::from("claude"), TicketStatus::InProgress);
        assert_eq!(after.assignee.as_deref(), Some("claude"));
        assert_eq!(after.status, TicketStatus::InProgress);
    }

    #[test]
    fn a_claim_is_exclusive_unless_forced() {
        let mut record = ticket(TicketStatus::Planned).record().clone();
        record.assignee = Some(String::from("claude"));
        let ticket = Ticket::restore(record);
        assert_eq!(
            ticket.claim_precheck(TicketStatus::InProgress, false),
            Err(ClaimError::Assigned {
                key: key("ARC-7"),
                assignee: String::from("claude"),
            })
        );
        assert_eq!(
            ticket.claim_precheck(TicketStatus::InProgress, true),
            Ok(())
        );
    }

    #[test]
    fn a_claim_refuses_not_needed_unless_forced() {
        let ticket = ticket(TicketStatus::Planned);
        assert_eq!(
            ticket.claim_precheck(TicketStatus::NotNeeded, false),
            Err(StatusLock::NotNeededByPeople.into())
        );
        assert_eq!(ticket.claim_precheck(TicketStatus::NotNeeded, true), Ok(()));
        assert_eq!(ticket.claim_precheck(TicketStatus::Done, false), Ok(()));
    }

    #[test]
    fn the_first_refusal_wins_when_several_apply() {
        let mut record = ticket(TicketStatus::Planned).record().clone();
        record.assignee = Some(String::from("claude"));
        let assigned = Ticket::restore(record);
        assert_eq!(
            assigned.claim_precheck(TicketStatus::NotNeeded, false),
            Err(ClaimError::Assigned {
                key: key("ARC-7"),
                assignee: String::from("claude"),
            })
        );
    }

    #[test]
    fn a_claim_out_of_blocked_drops_the_reason() {
        let claim = |status| blocked("Merge: conflict").claimed(String::from("claude"), status);
        assert_eq!(claim(TicketStatus::InProgress).blocked_reason, None);
        assert_eq!(
            claim(TicketStatus::Blocked).blocked_reason.as_deref(),
            Some("Merge: conflict")
        );
    }

    #[test]
    fn a_release_clears_the_assignee_and_keeps_the_status_unless_given() {
        let mut record = ticket(TicketStatus::InProgress).record().clone();
        record.assignee = Some(String::from("claude"));
        let ticket = Ticket::restore(record);
        let kept = ticket.released(None);
        assert_eq!(
            (kept.assignee, kept.status),
            (None, TicketStatus::InProgress)
        );
        let moved = ticket.released(Some(TicketStatus::Planned));
        assert_eq!(
            (moved.assignee, moved.status),
            (None, TicketStatus::Planned)
        );
    }

    #[test]
    fn a_release_out_of_blocked_drops_the_reason() {
        let ticket = blocked("Merge: conflict");
        assert_eq!(
            ticket.released(None).blocked_reason.as_deref(),
            Some("Merge: conflict")
        );
        let planned = ticket.released(Some(TicketStatus::Planned));
        assert_eq!(planned.blocked_reason, None);
    }

    #[test]
    fn accepting_needs_a_block_that_waits_for_a_person() {
        let after = blocked("Human Interaction: Review before merge")
            .accepted()
            .unwrap();
        assert_eq!(after.status, TicketStatus::Done);
        assert_eq!(after.blocked_reason, None);
        for ticket in [blocked("Merge: conflict"), ticket(TicketStatus::Planned), {
            let mut record = ticket(TicketStatus::Planned).record().clone();
            record.blocked_reason = Some(String::from(HUMAN_INTERACTION));
            Ticket::restore(record)
        }] {
            assert_eq!(ticket.accepted(), Err(AcceptError { key: key("ARC-7") }));
        }
        assert!(
            AcceptError { key: key("ARC-7") }
                .to_string()
                .contains(HUMAN_INTERACTION)
        );
    }

    #[test]
    fn a_plan_writes_the_given_texts_and_ends_the_planning() {
        let mut record = ticket(TicketStatus::InPlanning).record().clone();
        record.plan = String::from("old plan");
        record.handbook = String::from("old handbook");
        record.acceptance = String::from("old acceptance");
        record.planning_claim = Some((String::from("planner"), Timestamp::from_millis(1)));
        let ticket = Ticket::restore(record);
        let at = Timestamp::from_millis(50);
        let change = PlanChange {
            plan: Some("new plan"),
            handbook: None,
            diagram: Some("```mermaid\ngraph TD\n```"),
            acceptance: Some("  "),
            status: TicketStatus::Planned,
            by: "tristan",
            at,
        };
        let after = ticket.planned(&change);
        assert_eq!(after.plan, "new plan");
        assert_eq!(after.handbook, "old handbook");
        assert_eq!(after.diagram, "graph TD");
        assert_eq!(after.acceptance, "old acceptance");
        assert_eq!(after.status, TicketStatus::Planned);
        assert!(!after.needs_planning);
        assert_eq!(after.planning_claim, None);
        assert_eq!(after.planned, Some((String::from("tristan"), at)));
        let with_acceptance = ticket.planned(&PlanChange {
            acceptance: Some("done when green"),
            ..change
        });
        assert_eq!(with_acceptance.acceptance, "done when green");
    }

    #[test]
    fn a_plan_out_of_blocked_drops_the_reason() {
        let change = PlanChange {
            plan: Some("plan"),
            handbook: None,
            diagram: None,
            acceptance: None,
            status: TicketStatus::Planned,
            by: "tristan",
            at: Timestamp::from_millis(50),
        };
        let ticket = blocked("Merge: conflict");
        assert_eq!(ticket.planned(&change).blocked_reason, None);
        let stays = PlanChange {
            status: TicketStatus::Blocked,
            ..change
        };
        assert_eq!(
            ticket.planned(&stays).blocked_reason.as_deref(),
            Some("Merge: conflict")
        );
    }

    #[test]
    fn another_agents_live_planning_claim_refuses_a_claim() {
        let start = Timestamp::from_millis(1_000);
        let mut record = ticket(TicketStatus::Backlog).record().clone();
        record.planning_claim = Some((String::from("planner"), start));
        let ticket = Ticket::restore(record);
        let later = |minutes: u64| start.checked_add(Duration::from_mins(minutes)).unwrap();
        assert_eq!(
            ticket.planning_claimed(String::from("other"), later(14)),
            Err(PlanningClaimed {
                owner: String::from("planner"),
                key: key("ARC-7"),
            })
        );
        // the owner renews, and an expired claim goes to anyone
        let renewed = ticket
            .planning_claimed(String::from("planner"), later(14))
            .unwrap();
        assert_eq!(
            renewed.planning_claim,
            Some((String::from("planner"), later(14)))
        );
        let taken = ticket
            .planning_claimed(String::from("other"), later(15))
            .unwrap();
        assert!(planning_claim_alive(&taken, later(15)));
        assert_eq!(
            taken.planning_claim,
            Some((String::from("other"), later(15)))
        );
        assert_eq!(taken.status, TicketStatus::Backlog);
    }

    #[test]
    fn only_the_owner_releases_a_planning_claim() {
        let mut record = ticket(TicketStatus::Backlog).record().clone();
        assert_eq!(
            Ticket::restore(record.clone()).planning_released("planner"),
            None
        );
        record.planning_claim = Some((String::from("planner"), Timestamp::from_millis(1)));
        let ticket = Ticket::restore(record);
        assert_eq!(ticket.planning_released("other"), None);
        let released = ticket.planning_released("planner").unwrap();
        assert_eq!(released.planning_claim, None);
        assert_eq!(released.version, Version::INITIAL);
    }
}
