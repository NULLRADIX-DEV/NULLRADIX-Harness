//! The rule that a member of a team never changes the status of its ticket.

use std::future::Future;

use nullradix_domain::HistoryEntry;

use crate::AppError;

tokio::task_local! {
    static MEMBER_REQUEST: ();
}

/// The ticket fields a member run leaves to the team.
const TEAM_FIELDS: [&str; 12] = [
    "status",
    "assignee",
    "blockedReason",
    "plan",
    "branch",
    "worktree",
    "acceptance",
    "handbook",
    "targetBranch",
    "needsPlanning",
    "plannedBy",
    "planningClaimBy",
];

/// Runs `work` as the request of a team member run; its ticket writes refuse those fields.
pub async fn as_member<F: Future>(work: F) -> F::Output {
    MEMBER_REQUEST.scope((), work).await
}

fn acting() -> bool {
    MEMBER_REQUEST.try_with(|()| ()).is_ok()
}

/// Refuses a member request before anything with side effects, for the routes that move status.
pub(crate) fn refuse_member() -> Result<(), AppError> {
    if acting() {
        return Err(refused());
    }
    Ok(())
}

/// Refuses a write that changes status, assignee, blocked reason, plan or link for a member.
pub(crate) fn refuse_member_write(history: &[HistoryEntry]) -> Result<(), AppError> {
    if acting()
        && history
            .iter()
            .any(|entry| TEAM_FIELDS.contains(&entry.field))
    {
        return Err(refused());
    }
    Ok(())
}

fn refused() -> AppError {
    AppError::forbidden(
        "team-member-status-refused",
        "a member of a team does not change the status of its ticket; the team does",
    )
}

#[cfg(test)]
mod tests {
    use nullradix_domain::{Id, Timestamp};
    use uuid::Uuid;

    use super::*;

    fn entry(field: &'static str) -> HistoryEntry {
        HistoryEntry {
            id: Id::from_uuid(Uuid::from_u128(1)),
            ticket: Id::from_uuid(Uuid::from_u128(2)),
            actor: Id::from_uuid(Uuid::from_u128(3)),
            at: Timestamp::from_millis(1),
            field,
            from: None,
            to: None,
            note: None,
        }
    }

    #[tokio::test]
    async fn only_a_member_request_is_refused_and_only_for_the_fields_of_the_team() {
        for field in TEAM_FIELDS {
            assert!(refuse_member_write(&[entry(field)]).is_ok(), "{field}");
        }
        as_member(async {
            for field in TEAM_FIELDS {
                let error = refuse_member_write(&[entry(field)]).unwrap_err();
                assert_eq!(error.code(), "team-member-status-refused", "{field}");
            }
            assert!(refuse_member_write(&[entry("title"), entry("priority")]).is_ok());
        })
        .await;
    }
}
