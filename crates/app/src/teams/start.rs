//! Starting a team for a ticket and starting its orchestrator runs.

use std::path::PathBuf;
use std::sync::Arc;

use nullradix_domain::{
    Id, MemberStep, ProfileChoice, Run, RunKind, RunTrigger, Team, TeamMember, TeamOrigin,
    TeamRole, TeamState, TeamTemplate, TicketKey, TicketRecord, choose_profile, label_overrides,
    run_agent,
};

use super::channel::TeamChannel;
use super::records::TeamRecord;
use super::repository::TeamRepository;
use super::snapshot::{template_json, template_of};
use super::writes::{NewMember, NewTeam, Seating, TeamInsertError};
use crate::dispatch::accounts::{AccountPick, AccountPicker, AccountRequest, PickMode};
use crate::dispatch::merge_git::MergeGit;
use crate::dispatch::runs::{DispatchRuns, StartDispatchRun};
use crate::dispatcher_config::DispatcherConfigService;
use crate::dispatcher_prompts::DispatcherPromptService;
use crate::tickets::TicketService;
use crate::{AppError, ChangeSignal, Clock, IdGenerator};

/// What a team starts from.
#[derive(Debug, Clone)]
pub struct TeamRequest {
    pub ticket: TicketKey,
    pub template: TeamTemplate,
    pub origin: TeamOrigin,
    pub trigger: RunTrigger,
    /// Main checkout of the repository, where the ticket branch is read.
    pub root: String,
}

/// How starting a team ended.
#[derive(Debug, Clone)]
pub enum TeamStarted {
    Started {
        team: Box<TeamRecord>,
        run: Box<Run>,
    },
    /// No account is free for the orchestrator; no team was written.
    WaitsForAccount(String),
}

/// Everything a team service works with.
pub struct TeamParts {
    pub teams: Arc<dyn TeamRepository>,
    pub channel: Arc<TeamChannel>,
    pub tickets: Arc<TicketService>,
    pub config: Arc<DispatcherConfigService>,
    pub accounts: Arc<AccountPicker>,
    pub dispatch: Arc<DispatchRuns>,
    pub prompts: Arc<DispatcherPromptService>,
    pub git: Arc<dyn MergeGit>,
    pub clock: Arc<dyn Clock>,
    pub ids: Arc<dyn IdGenerator>,
    pub signal: ChangeSignal,
}

pub struct TeamService {
    pub(super) parts: TeamParts,
}

impl std::fmt::Debug for TeamService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamService").finish_non_exhaustive()
    }
}

/// The profile a member of a template runs on: its own, else the one the ticket gets.
fn member_choice(
    config: &nullradix_domain::DispatcherConfig,
    record: &TicketRecord,
    member: Option<&TeamMember>,
) -> ProfileChoice {
    let mut choice = choose_profile(config, &record.labels, record.priority, &record.plan, None);
    if let Some(name) = member.and_then(|member| member.profile.as_deref())
        && config.profile(name).is_some()
    {
        name.clone_into(&mut choice.profile);
        choice.why = format!("team profile {name}");
    }
    choice
}

fn start_refused(error: TeamInsertError) -> AppError {
    match error {
        TeamInsertError::ActiveTeam(team) => AppError::conflict(
            "team-active",
            format!("the ticket has an active team ({team}) already"),
        ),
        TeamInsertError::TicketMissing => {
            AppError::not_found("ticket-not-found", "the ticket does not exist")
        }
        TeamInsertError::Store(error) => error,
    }
}

impl TeamService {
    #[must_use]
    pub fn new(parts: TeamParts) -> Self {
        Self { parts }
    }

    /// Starts the team of a placed ticket; no pass is involved, so a manager may call it too.
    pub async fn start(&self, request: &TeamRequest) -> Result<TeamStarted, AppError> {
        request
            .template
            .validate()
            .map_err(|problem| AppError::invalid("team-template-invalid", problem.to_string()))?;
        let text = request.ticket.to_string();
        let detail = self.parts.tickets.get(&text).await?;
        let record = detail.view.ticket.record();
        let branch = record.branch.clone().ok_or_else(unplaced)?;
        let config = self.parts.config.get().await?.config;
        let orchestrator = request.template.members_of(TeamRole::Orchestrator);
        let seat = Seat::of(&config, record, orchestrator.first().copied());
        let Some(chosen) = self.pick(&config, record, &seat).await? else {
            let reason = self.waiting_reason(&config, record, &seat).await;
            return Ok(TeamStarted::WaitsForAccount(reason));
        };
        let tip = self.parts.git.branch_tip(&request.root, &branch).await?;
        let now = self.parts.clock.now();
        let new = NewTeam {
            id: self.parts.ids.next::<Team>(),
            ticket: record.id,
            template_id: None,
            template: template_json(&request.template),
            origin: request.origin,
            max_rounds: request.template.max_rounds,
            base_commit: tip,
            budget_cents: request.template.budget_cents,
            budget_tokens: request.template.budget_tokens,
            at: now,
        };
        let inserted = self
            .parts
            .teams
            .insert_team(&new)
            .await
            .map_err(start_refused)?;
        if let Some(change) = &inserted.change {
            self.parts.signal.notify(change);
        }
        let team = inserted.value;
        let note = format!(
            "Team {} started on {text}; the orchestrator splits the ticket.",
            request.template.name
        );
        self.parts.channel.status(&team, &note).await?;
        let launched = self
            .launch(
                &team,
                &request.template,
                record,
                request.trigger,
                &seat,
                chosen,
            )
            .await;
        match launched {
            Ok(run) => Ok(TeamStarted::Started {
                team: Box::new(team),
                run: Box::new(run),
            }),
            Err(error) => {
                self.give_up(&team).await;
                Err(error)
            }
        }
    }

    /// Starts the orchestrator of the split again; none when no account is free right now.
    pub(super) async fn restart_orchestrator(
        &self,
        team: &TeamRecord,
    ) -> Result<Option<Run>, AppError> {
        let Some(key) = self.parts.teams.ticket_key(team.ticket).await? else {
            return Ok(None);
        };
        let template = template_of(&team.template)?;
        let detail = self.parts.tickets.get(&key.to_string()).await?;
        let record = detail.view.ticket.record();
        let config = self.parts.config.get().await?.config;
        let orchestrator = template.members_of(TeamRole::Orchestrator);
        let seat = Seat::of(&config, record, orchestrator.first().copied());
        let Some(chosen) = self.pick(&config, record, &seat).await? else {
            return Ok(None);
        };
        self.launch(
            team,
            &template,
            record,
            RunTrigger::Dispatcher,
            &seat,
            chosen,
        )
        .await
        .map(Some)
    }

    async fn pick(
        &self,
        config: &nullradix_domain::DispatcherConfig,
        record: &TicketRecord,
        seat: &Seat,
    ) -> Result<Option<crate::dispatch::accounts::Chosen>, AppError> {
        let request = seat.request(config, record);
        Ok(
            match self
                .parts
                .accounts
                .pick(&request, config, PickMode::Start)
                .await?
            {
                AccountPick::Picked(chosen) => Some(chosen),
                AccountPick::Waiting { .. } => None,
            },
        )
    }

    async fn waiting_reason(
        &self,
        config: &nullradix_domain::DispatcherConfig,
        record: &TicketRecord,
        seat: &Seat,
    ) -> String {
        let request = seat.request(config, record);
        match self
            .parts
            .accounts
            .pick(&request, config, PickMode::Preview)
            .await
        {
            Ok(AccountPick::Waiting { reason, .. }) => reason,
            _ => String::from("no account is free for the orchestrator"),
        }
    }

    async fn launch(
        &self,
        team: &TeamRecord,
        template: &TeamTemplate,
        record: &TicketRecord,
        trigger: RunTrigger,
        seat: &Seat,
        chosen: crate::dispatch::accounts::Chosen,
    ) -> Result<Run, AppError> {
        let config = self.parts.config.get().await?.config;
        let branch = record.branch.clone().ok_or_else(unplaced)?;
        let cwd = record.worktree.clone().ok_or_else(unplaced)?;
        let key = record.key.to_string();
        let builders = template.members_of(TeamRole::Builder).len();
        let own = template
            .members_of(TeamRole::Orchestrator)
            .first()
            .and_then(|member| member.prompt.clone());
        let prompt = self
            .parts
            .prompts
            .orchestrate_prompt(&key, &branch, builders, own.as_deref())
            .await?;
        let seating = Seating {
            member: NewMember {
                team: team.id,
                role: TeamRole::Orchestrator,
                slot: 0,
                part: None,
                round: team.round,
                step: MemberStep::Split,
            },
            part: None,
            expected: Some(team.version),
        };
        let run = self
            .parts
            .dispatch
            .start_seated(
                StartDispatchRun {
                    kind: RunKind::Orchestrate,
                    trigger,
                    subject: key,
                    prompt,
                    cwd: PathBuf::from(cwd),
                    profile: Some(seat.choice.profile.clone()),
                    account: Some(chosen.account),
                    extra_tools: Vec::new(),
                    agent: Some(config.team_agent(&record.key.to_string())),
                    overrides: seat.overrides.clone(),
                    resolved: Some(seat.resolved.clone()),
                    fallback_from: None,
                },
                Some(&seating),
            )
            .await?;
        self.parts.accounts.record_start(run.id(), &chosen).await;
        Ok(run)
    }

    /// A team whose first run cannot start is over, so the ticket may start again.
    async fn give_up(&self, team: &TeamRecord) {
        let Ok(Some(fresh)) = self.parts.teams.team(team.id).await else {
            return;
        };
        let now = self.parts.clock.now();
        let mut over = fresh.clone();
        over.state = TeamState::Stopped;
        over.finished_at = Some(now);
        match self.parts.teams.update_team(&over, now).await {
            Ok(Some(written)) => {
                if let Some(change) = &written.change {
                    self.parts.signal.notify(change);
                }
            }
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(team = %team.id, error = %error.message(), "cannot stop team");
            }
        }
    }

    /// The keys of the tickets whose team is not over; each holds one place of the limit.
    pub async fn active_keys(&self) -> Result<std::collections::HashSet<String>, AppError> {
        self.parts.teams.active_ticket_keys().await
    }

    /// The team of the ticket that is not over.
    pub async fn active(
        &self,
        ticket: Id<nullradix_domain::Ticket>,
    ) -> Result<Option<TeamRecord>, AppError> {
        self.parts.teams.active_team(ticket).await
    }
}

fn unplaced() -> AppError {
    AppError::invalid(
        "team-ticket-unplaced",
        "the ticket has no worktree for its team",
    )
}

/// What the profile of a seat comes to: choice, agent and label overrides.
struct Seat {
    choice: ProfileChoice,
    resolved: nullradix_domain::RunAgent,
    overrides: nullradix_domain::LabelOverrides,
}

impl Seat {
    fn of(
        config: &nullradix_domain::DispatcherConfig,
        record: &TicketRecord,
        member: Option<&TeamMember>,
    ) -> Self {
        let choice = member_choice(config, record, member);
        let resolved = run_agent(config, &choice.profile, &record.labels);
        let overrides = label_overrides(config, &record.labels, resolved.agent);
        Self {
            choice,
            resolved,
            overrides,
        }
    }

    fn request(
        &self,
        config: &nullradix_domain::DispatcherConfig,
        record: &TicketRecord,
    ) -> AccountRequest {
        let mut request = AccountRequest::for_ticket(config, &self.choice, &record.labels);
        if let Some(model) = &self.overrides.model {
            request.model = Some(model.clone());
        }
        if let Some(effort) = &self.overrides.effort {
            request.effort = Some(effort.clone());
        }
        request
    }
}
