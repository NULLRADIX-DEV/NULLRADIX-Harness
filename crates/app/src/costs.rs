//! Dollars and tokens of the runs over a range of days, grouped and named.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Account, CostGroupBy, CostReport, CostRun, CostsError, Id, Project, ProjectKey, QuestionKey,
    STATS_MAX_RUNS, StatsError, StatsRange, TicketKey, Timestamp, cost_report, history_first_day,
    local_day_of, wants_history,
};

use crate::accounts::{self, AccountRepository};
use crate::dispatch::local_time::{LocalTime, local_day_start};
use crate::dispatch::titles::SubjectTitles;
use crate::projects::{self, ProjectRepository};
use crate::{AppError, Clock, tickets};

/// Which runs to read.
#[derive(Debug, Clone)]
pub struct CostsQuery {
    /// Runs created from here on.
    pub from: Timestamp,
    /// Runs created before this moment.
    pub until: Timestamp,
    pub account: Option<Id<Account>>,
    /// Runs whose subject key starts with `<KEY>-`.
    pub project: Option<ProjectKey>,
    /// Runs of this ticket only.
    pub ticket: Option<TicketKey>,
    /// Most rows to return; which are left out beyond it is not set.
    pub limit: u32,
}

#[async_trait]
pub trait CostsRepository: Send + Sync {
    /// Runs Claude ran, of every kind, in no set order, with `offset_minutes` left 0.
    async fn runs(&self, query: &CostsQuery) -> Result<Vec<CostRun>, AppError>;
}

/// What the caller asks for; text as it came in.
#[derive(Debug, Clone, Copy, Default)]
pub struct CostsRequest<'a> {
    pub from: Option<&'a str>,
    pub to: Option<&'a str>,
    pub group_by: Option<&'a str>,
    pub project: Option<Id<Project>>,
    pub account: Option<Id<Account>>,
    pub ticket: Option<&'a str>,
}

pub struct CostsService {
    repository: Arc<dyn CostsRepository>,
    projects: Arc<dyn ProjectRepository>,
    accounts: Arc<dyn AccountRepository>,
    titles: Arc<dyn SubjectTitles>,
    clock: Arc<dyn Clock>,
    local: Arc<dyn LocalTime>,
}

impl std::fmt::Debug for CostsService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CostsService").finish_non_exhaustive()
    }
}

fn bad_range(error: &StatsError) -> AppError {
    AppError::invalid("costs-range-invalid", error.to_string())
}

fn bad_group(error: &CostsError) -> AppError {
    AppError::invalid("costs-group-invalid", error.to_string())
}

impl CostsService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn CostsRepository>,
        projects: Arc<dyn ProjectRepository>,
        accounts: Arc<dyn AccountRepository>,
        titles: Arc<dyn SubjectTitles>,
        clock: Arc<dyn Clock>,
        local: Arc<dyn LocalTime>,
    ) -> Self {
        Self {
            repository,
            projects,
            accounts,
            titles,
            clock,
            local,
        }
    }

    /// The filters asked for, checked to exist.
    async fn filters(
        &self,
        request: &CostsRequest<'_>,
    ) -> Result<(Option<ProjectKey>, Option<TicketKey>), AppError> {
        let ticket = request
            .ticket
            .map(|text| TicketKey::parse(text).map_err(|error| tickets::invalid(&error)))
            .transpose()?;
        let project = match request.project {
            Some(id) => Some(
                self.projects
                    .get(id)
                    .await?
                    .ok_or_else(|| projects::not_found(id))?
                    .key()
                    .clone(),
            ),
            None => None,
        };
        if let Some(id) = request.account
            && self.accounts.get(id).await?.is_none()
        {
            return Err(accounts::not_found(id));
        }
        if let Some(key) = &ticket
            && !self
                .titles
                .titles(std::slice::from_ref(key), &[])
                .await?
                .contains_key(&key.to_string())
        {
            return Err(tickets::not_found(key));
        }
        Ok((project, ticket))
    }

    /// Names the groups the store has only keys for; a gone project or account keeps its key.
    async fn name(&self, report: &mut CostReport) -> Result<(), AppError> {
        let names: HashMap<String, String> = match report.group_by {
            CostGroupBy::Project => self
                .projects
                .list()
                .await?
                .iter()
                .map(|project| {
                    (
                        project.key().to_string(),
                        project.name().as_str().to_owned(),
                    )
                })
                .collect(),
            CostGroupBy::Account => self
                .accounts
                .list()
                .await?
                .iter()
                .map(|account| (account.id().to_string(), account.name().as_str().to_owned()))
                .collect(),
            CostGroupBy::Ticket => {
                let tickets: Vec<TicketKey> = report
                    .items
                    .iter()
                    .filter_map(|group| TicketKey::parse(&group.key).ok())
                    .collect();
                let questions: Vec<QuestionKey> = report
                    .items
                    .iter()
                    .filter_map(|group| QuestionKey::parse(&group.key).ok())
                    .collect();
                self.titles.titles(&tickets, &questions).await?
            }
            CostGroupBy::Day | CostGroupBy::Model | CostGroupBy::Team => HashMap::new(),
        };
        for group in &mut report.items {
            if let Some(name) = names.get(&group.key) {
                name.clone_into(&mut group.label);
            }
        }
        Ok(())
    }

    /// The costs of the runs created on the days asked for, in local time.
    pub async fn get(&self, request: CostsRequest<'_>) -> Result<CostReport, AppError> {
        let group_by = CostGroupBy::parse(request.group_by).map_err(|error| bad_group(&error))?;
        let now = self.clock.now();
        let today_offset = self.local.offset_minutes(now).await;
        let today = local_day_of(now, today_offset);
        let history = wants_history(request.ticket.is_some(), request.from, request.to);
        let range = if history {
            None
        } else {
            Some(
                StatsRange::resolve_month(request.from, request.to, today)
                    .map_err(|error| bad_range(&error))?,
            )
        };
        let (project, ticket) = self.filters(&request).await?;
        let from = match range {
            Some(range) => {
                local_day_start(self.local.as_ref(), range.first_day(), today_offset).await
            }
            None => Timestamp::from_millis(0),
        };
        let until = local_day_start(
            self.local.as_ref(),
            range.map_or(today, StatsRange::last_day) + 1,
            today_offset,
        )
        .await;
        let limit = u32::try_from(STATS_MAX_RUNS + 1).unwrap_or(u32::MAX);
        let mut runs = self
            .repository
            .runs(&CostsQuery {
                from,
                until,
                account: request.account,
                project,
                ticket,
                limit,
            })
            .await?;
        if runs.len() > STATS_MAX_RUNS {
            let advice = if history {
                "the ticket has too many runs"
            } else {
                "choose fewer days"
            };
            return Err(AppError::invalid(
                "costs-range-too-busy",
                format!("more than {STATS_MAX_RUNS} runs match, {advice}"),
            ));
        }
        let moments: Vec<Timestamp> = runs.iter().map(|run| run.created_at).collect();
        for (run, offset) in runs.iter_mut().zip(self.local.offsets(&moments).await) {
            run.offset_minutes = offset;
        }
        let (first_day, last_day) = match range {
            Some(range) => (range.first_day(), range.last_day()),
            None => (history_first_day(&runs, today), today),
        };
        let mut report = cost_report(&runs, first_day, last_day, group_by);
        self.name(&mut report).await?;
        Ok(report)
    }
}
