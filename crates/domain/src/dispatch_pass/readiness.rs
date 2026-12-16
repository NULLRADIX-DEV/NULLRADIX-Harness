use std::fmt;

use crate::dispatcher_config::{opt_in_missing, opted_out};
use crate::{
    AccountSlug, DispatcherConfig, EstimateState, Level, TeamTemplate, TicketKey, TicketStatus,
    template_not_ready,
};

use super::account_choice::{ACCOUNT_LABEL_PREFIX, account_label};
use super::escalation::label_level;
use super::profile_choice::PROFILE_LABEL_PREFIX;
use super::team_label::TEAM_LABEL_PREFIX;

/// Where the board's repository stands on the machine the run would start on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepositoryFact {
    /// The board points to no repository.
    Missing,
    /// The repository has no checkout on this machine.
    NoCheckout,
    /// The checkout folder is gone.
    FolderGone(String),
    Present,
}

/// What a build takes from the estimate: the level it runs at and the time it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuildEstimate {
    pub level: Level,
    pub minutes: Option<i64>,
    pub budget_minutes: Option<i64>,
}

/// What readiness knows of the estimate of a ticket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EstimateFacts {
    /// The stored state; none while the ticket has no estimate.
    pub state: Option<EstimateState>,
    /// The project of the ticket asks a person to confirm estimates.
    pub project_confirm: bool,
    /// The level and budget of a current proposed or confirmed estimate.
    pub build: Option<BuildEstimate>,
}

/// What readiness looks at of a ticket and its surroundings.
#[derive(Debug, Clone)]
pub struct ReadinessFacts<'a> {
    pub status: TicketStatus,
    pub assignee: Option<&'a str>,
    pub needs_planning: bool,
    pub labels: &'a [String],
    pub plan: &'a str,
    pub handbook: &'a str,
    pub acceptance: &'a str,
    pub depends_open: &'a [TicketKey],
    /// Done dependencies still carrying a branch.
    pub depends_unmerged: &'a [TicketKey],
    pub open_questions: &'a [String],
    pub board_dispatch: bool,
    pub repository: RepositoryFact,
    pub estimate: EstimateFacts,
    /// Why the agent of the build cannot start now, e.g. its program is missing.
    pub agent_held: Option<&'a str>,
    /// The templates a `team:<name>` label may name.
    pub team_templates: &'a [TeamTemplate],
}

/// The first thing keeping the dispatcher from taking a ticket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotReady {
    NotPlanned,
    Assigned(String),
    NeedsPlanning,
    OptedOut(String),
    OptInMissing(String),
    NoPlan,
    NoHandbook,
    NoAcceptance,
    WaitsFor(Vec<TicketKey>),
    WaitsForMerge(Vec<TicketKey>),
    WaitsForQuestions(Vec<String>),
    UnknownProfile {
        name: String,
        known: Vec<String>,
    },
    BadLabel(String),
    /// The text after `account:` is no account id.
    BadAccountLabel(String),
    /// The agent of the run cannot start; the text says why and until when.
    AgentHeld(String),
    BoardOff,
    NoRepository,
    NoCheckout,
    FolderGone(String),
    /// A budget of the ticket's project is reached; the text says which.
    BudgetReached(String),
    /// The estimate is missing or belongs to an older plan.
    EstimateMissing,
    /// An estimate run of the ticket is still going; the pass waits for its answer.
    EstimateRunning,
    /// The estimate is made and a person has to confirm it.
    EstimateAwaitsPerson,
    /// The template named by the `team:` label does not exist.
    TeamTemplateUnknown(String),
    /// The template of the team is refused; the text says why.
    TeamTemplateInvalid(String),
    /// The ticket has a team that is not over; it is never taken a second time.
    TeamActive,
}

impl NotReady {
    /// Tickets it waits for, also for their merge; questions do not count.
    #[must_use]
    pub fn waits_on(&self) -> &[TicketKey] {
        match self {
            Self::WaitsFor(keys) | Self::WaitsForMerge(keys) => keys,
            _ => &[],
        }
    }

    /// Waits only for an estimate, which the pass may start or settle.
    #[must_use]
    pub fn is_estimate_wait(&self) -> bool {
        matches!(
            self,
            Self::EstimateMissing | Self::EstimateRunning | Self::EstimateAwaitsPerson
        )
    }
}

fn keys(keys: &[TicketKey]) -> String {
    keys.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(", ")
}

impl fmt::Display for NotReady {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotPlanned => f.write_str("status is not planned"),
            Self::Assigned(name) => write!(f, "already assigned to {name}"),
            Self::NeedsPlanning => f.write_str("the planning flag is still set"),
            Self::OptedOut(label) => write!(f, "label \"{label}\""),
            Self::OptInMissing(label) => write!(f, "label \"{label}\" is missing"),
            Self::NoPlan => f.write_str("no plan"),
            Self::NoHandbook => f.write_str("no handbook"),
            Self::NoAcceptance => f.write_str("no acceptance criteria"),
            Self::WaitsFor(open) => write!(f, "waits for {}", keys(open)),
            Self::WaitsForMerge(open) => write!(f, "waits for the merge of {}", keys(open)),
            Self::WaitsForQuestions(open) => write!(f, "waits for question {}", open.join(", ")),
            Self::UnknownProfile { name, known } => write!(
                f,
                "label {PROFILE_LABEL_PREFIX}{name} - there is no such profile ({})",
                known.join(", ")
            ),
            Self::BadLabel(problem) => f.write_str(problem),
            Self::BadAccountLabel(slug) => write!(
                f,
                "label {ACCOUNT_LABEL_PREFIX}{slug} - not a valid account id"
            ),
            Self::BoardOff => f.write_str("the dispatcher is off for the board"),
            Self::NoRepository => f.write_str("the board has no repository"),
            Self::NoCheckout => f.write_str("the repository has no checkout on this machine"),
            Self::FolderGone(path) => write!(f, "the repository folder {path} does not exist"),
            Self::AgentHeld(text) | Self::BudgetReached(text) => f.write_str(text),
            Self::EstimateMissing => f.write_str("no estimate yet"),
            Self::EstimateRunning => f.write_str("estimate running"),
            Self::EstimateAwaitsPerson => f.write_str("estimate waits for confirmation"),
            Self::TeamTemplateUnknown(name) => write!(
                f,
                "label {TEAM_LABEL_PREFIX}{name} - there is no such team template"
            ),
            Self::TeamTemplateInvalid(reason) => {
                write!(f, "the team template is invalid: {reason}")
            }
            Self::TeamActive => f.write_str("the ticket has an active team"),
        }
    }
}

/// Who starts the run; a person skips the opt labels and the board switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadinessMode {
    Dispatcher,
    Person,
}

/// The first missing point in a fixed order, or `None` when the run may start.
#[must_use]
pub fn not_ready(
    config: &DispatcherConfig,
    facts: &ReadinessFacts<'_>,
    mode: ReadinessMode,
) -> Option<NotReady> {
    let dispatcher = mode == ReadinessMode::Dispatcher;
    if facts.status != TicketStatus::Planned {
        return Some(NotReady::NotPlanned);
    }
    if let Some(assignee) = facts.assignee {
        return Some(NotReady::Assigned(assignee.to_owned()));
    }
    if facts.needs_planning {
        return Some(NotReady::NeedsPlanning);
    }
    if dispatcher && let Some(label) = opted_out(config, facts.labels) {
        return Some(NotReady::OptedOut(label.to_owned()));
    }
    if dispatcher && let Some(label) = opt_in_missing(config, facts.labels) {
        return Some(NotReady::OptInMissing(label.to_owned()));
    }
    if facts.plan.trim().is_empty() {
        return Some(NotReady::NoPlan);
    }
    if facts.handbook.trim().is_empty() {
        return Some(NotReady::NoHandbook);
    }
    if facts.acceptance.trim().is_empty() {
        return Some(NotReady::NoAcceptance);
    }
    if !facts.depends_open.is_empty() {
        return Some(NotReady::WaitsFor(facts.depends_open.to_vec()));
    }
    // done is not enough: only a merged dependency has its code in the new branch
    if !facts.depends_unmerged.is_empty() {
        return Some(NotReady::WaitsForMerge(facts.depends_unmerged.to_vec()));
    }
    if !facts.open_questions.is_empty() {
        return Some(NotReady::WaitsForQuestions(facts.open_questions.to_vec()));
    }
    if let Some(name) = profile_label(facts.labels)
        && config.profile(name).is_none()
    {
        return Some(NotReady::UnknownProfile {
            name: name.to_owned(),
            known: config.profiles.iter().map(|p| p.name.clone()).collect(),
        });
    }
    if let Some(problem) = super::escalation::label_problem(config, facts.labels) {
        return Some(NotReady::BadLabel(problem));
    }
    if let Some(reason) = template_not_ready(facts.labels, facts.team_templates) {
        return Some(reason);
    }
    if let Some(slug) = account_label(facts.labels)
        && AccountSlug::parse(slug).is_err()
    {
        return Some(NotReady::BadAccountLabel(slug.to_owned()));
    }
    if dispatcher && !facts.board_dispatch {
        return Some(NotReady::BoardOff);
    }
    match &facts.repository {
        RepositoryFact::Missing => return Some(NotReady::NoRepository),
        RepositoryFact::NoCheckout => return Some(NotReady::NoCheckout),
        RepositoryFact::FolderGone(path) => return Some(NotReady::FolderGone(path.clone())),
        RepositoryFact::Present => {}
    }
    // a person starting by hand needs no estimate
    if dispatcher && let Some(wait) = estimate_wait(config, facts) {
        return Some(wait);
    }
    // the build's agent is judged last: the estimate decides its level, and so its profile
    facts
        .agent_held
        .map(|text| NotReady::AgentHeld(text.to_owned()))
}

/// Whether estimates are made at all: the estimator is on, whatever its agent.
#[must_use]
pub fn estimator_runs(config: &DispatcherConfig) -> bool {
    config.estimator.enabled
}

/// A level or `profile:` label fixes the level, so nobody has to confirm the estimate.
#[must_use]
pub fn level_fixed(labels: &[String]) -> bool {
    label_level(labels).is_some() || profile_label(labels).is_some()
}

/// Whether a person confirms the estimate: autopilot, a label or the project switch may skip it.
fn estimate_gate(config: &DispatcherConfig, facts: &ReadinessFacts<'_>) -> bool {
    facts.estimate.project_confirm
        && !config.autopilot_applies(facts.labels)
        && !level_fixed(facts.labels)
}

/// What the estimate keeps from the build; a proposal nobody has to confirm is taken by the pass.
fn estimate_wait(config: &DispatcherConfig, facts: &ReadinessFacts<'_>) -> Option<NotReady> {
    if !estimator_runs(config) {
        return None;
    }
    match facts.estimate.state {
        None | Some(EstimateState::Stale) => Some(NotReady::EstimateMissing),
        Some(EstimateState::Running) => Some(NotReady::EstimateRunning),
        Some(EstimateState::Proposed | EstimateState::Failed) if estimate_gate(config, facts) => {
            Some(NotReady::EstimateAwaitsPerson)
        }
        Some(_) => None,
    }
}

/// The profile named by the first `profile:` label.
pub(super) fn profile_label(labels: &[String]) -> Option<&str> {
    labels
        .iter()
        .find_map(|label| label.strip_prefix(PROFILE_LABEL_PREFIX))
        .map(str::trim)
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AgentKind;

    fn key(text: &str) -> TicketKey {
        TicketKey::parse(text).unwrap()
    }

    #[test]
    fn a_ticket_waits_on_open_and_unmerged_tickets_but_not_on_questions() {
        let open = vec![key("ARC-1")];
        assert_eq!(NotReady::WaitsFor(open.clone()).waits_on(), open.as_slice());
        let unmerged = vec![key("ARC-2"), key("ARC-3")];
        assert_eq!(
            NotReady::WaitsForMerge(unmerged.clone()).waits_on(),
            unmerged.as_slice()
        );
        let none: &[TicketKey] = &[];
        assert_eq!(
            NotReady::WaitsForQuestions(vec![String::from("ARC-Q1")]).waits_on(),
            none
        );
        assert_eq!(NotReady::NoPlan.waits_on(), none);
    }

    struct Parts {
        labels: Vec<String>,
        open: Vec<TicketKey>,
        unmerged: Vec<TicketKey>,
        questions: Vec<String>,
    }

    fn parts() -> Parts {
        Parts {
            labels: vec![String::from("auto")],
            open: Vec::new(),
            unmerged: Vec::new(),
            questions: Vec::new(),
        }
    }

    fn facts(parts: &Parts) -> ReadinessFacts<'_> {
        ReadinessFacts {
            status: TicketStatus::Planned,
            assignee: None,
            needs_planning: false,
            labels: &parts.labels,
            plan: "Plan",
            handbook: "Handbook",
            acceptance: "Works",
            depends_open: &parts.open,
            depends_unmerged: &parts.unmerged,
            open_questions: &parts.questions,
            board_dispatch: true,
            repository: RepositoryFact::Present,
            estimate: EstimateFacts {
                state: Some(EstimateState::Confirmed),
                project_confirm: true,
                build: None,
            },
            agent_held: None,
            team_templates: &[],
        }
    }

    fn config() -> DispatcherConfig {
        DispatcherConfig::default()
    }

    #[test]
    fn a_held_agent_keeps_the_ticket_back_with_its_reason_and_a_person_too() {
        let parts = parts();
        let mut ticket = facts(&parts);
        ticket.agent_held = Some("the Codex CLI was not found");
        for mode in [ReadinessMode::Dispatcher, ReadinessMode::Person] {
            assert_eq!(
                not_ready(&config(), &ticket, mode).unwrap().to_string(),
                "the Codex CLI was not found"
            );
        }
        ticket.agent_held = None;
        assert_eq!(not_ready(&config(), &ticket, ReadinessMode::Person), None);
    }

    #[test]
    fn a_complete_opted_in_ticket_is_taken() {
        let parts = parts();
        assert_eq!(
            not_ready(&config(), &facts(&parts), ReadinessMode::Dispatcher),
            None
        );
    }

    #[test]
    fn the_first_missing_point_is_named_in_order() {
        let mut parts = parts();
        let config = config();
        let mut ticket = facts(&parts);
        ticket.status = TicketStatus::Backlog;
        ticket.assignee = Some("worker-ARC-1");
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::NotPlanned)
        );
        ticket.status = TicketStatus::Planned;
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher)
                .unwrap()
                .to_string(),
            "already assigned to worker-ARC-1"
        );
        ticket.assignee = None;
        ticket.needs_planning = true;
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::NeedsPlanning)
        );
        ticket.needs_planning = false;
        ticket.plan = " ";
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::NoPlan)
        );
        ticket.plan = "p";
        ticket.handbook = "";
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::NoHandbook)
        );
        ticket.handbook = "h";
        ticket.acceptance = "";
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::NoAcceptance)
        );
        parts.open = vec![key("ARC-2")];
        parts.unmerged = vec![key("ARC-3")];
        assert_eq!(
            not_ready(&config, &facts(&parts), ReadinessMode::Dispatcher)
                .unwrap()
                .to_string(),
            "waits for ARC-0002"
        );
        parts.open = Vec::new();
        assert_eq!(
            not_ready(&config, &facts(&parts), ReadinessMode::Dispatcher)
                .unwrap()
                .to_string(),
            "waits for the merge of ARC-0003"
        );
        parts.unmerged = Vec::new();
        parts.questions = vec![String::from("ARC-Q0001")];
        assert_eq!(
            not_ready(&config, &facts(&parts), ReadinessMode::Dispatcher)
                .unwrap()
                .to_string(),
            "waits for question ARC-Q0001"
        );
    }

    #[test]
    fn the_opt_labels_decide_before_the_content() {
        let mut parts = parts();
        let config = config();
        parts.labels = vec![String::from("docs")];
        assert_eq!(
            not_ready(&config, &facts(&parts), ReadinessMode::Dispatcher),
            Some(NotReady::OptInMissing(String::from("auto")))
        );
        parts.labels = vec![String::from("auto"), String::from("manual")];
        assert_eq!(
            not_ready(&config, &facts(&parts), ReadinessMode::Dispatcher),
            Some(NotReady::OptedOut(String::from("manual")))
        );
        let open = DispatcherConfig {
            opt_in_label: None,
            ..config
        };
        parts.labels = vec![String::from("docs")];
        assert_eq!(
            not_ready(&open, &facts(&parts), ReadinessMode::Dispatcher),
            None
        );
    }

    #[test]
    fn an_account_label_must_look_like_an_account_id() {
        let mut parts = parts();
        parts.labels = vec![String::from("auto"), String::from("account:Max Private")];
        let reason = not_ready(&config(), &facts(&parts), ReadinessMode::Dispatcher).unwrap();
        assert_eq!(
            reason.to_string(),
            "label account:Max Private - not a valid account id"
        );
        parts.labels = vec![String::from("auto"), String::from("account:max")];
        assert_eq!(
            not_ready(&config(), &facts(&parts), ReadinessMode::Dispatcher),
            None
        );
    }

    #[test]
    fn a_model_or_effort_label_must_be_valid() {
        let mut parts = parts();
        parts.labels = vec![String::from("auto"), String::from("model:gpt")];
        let reason = not_ready(&config(), &facts(&parts), ReadinessMode::Dispatcher).unwrap();
        assert!(matches!(reason, NotReady::BadLabel(_)));
        assert!(
            reason
                .to_string()
                .starts_with("label model:gpt - unknown model")
        );
        parts.labels = vec![
            String::from("auto"),
            String::from("model:haiku"),
            String::from("effort:low"),
        ];
        assert_eq!(
            not_ready(&config(), &facts(&parts), ReadinessMode::Dispatcher),
            None
        );
    }

    #[test]
    fn a_profile_label_must_name_a_profile() {
        let mut parts = parts();
        parts.labels = vec![String::from("auto"), String::from("profile:huge")];
        let reason = not_ready(&config(), &facts(&parts), ReadinessMode::Dispatcher).unwrap();
        assert_eq!(
            reason.to_string(),
            "label profile:huge - there is no such profile (small, medium, large)"
        );
        parts.labels = vec![String::from("auto"), String::from("profile:large")];
        assert_eq!(
            not_ready(&config(), &facts(&parts), ReadinessMode::Dispatcher),
            None
        );
    }

    #[test]
    fn the_repository_is_checked_last() {
        let parts = parts();
        let config = config();
        let mut ticket = facts(&parts);
        ticket.repository = RepositoryFact::Missing;
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::NoRepository)
        );
        ticket.repository = RepositoryFact::NoCheckout;
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::NoCheckout)
        );
        ticket.repository = RepositoryFact::FolderGone(String::from("/gone"));
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher)
                .unwrap()
                .to_string(),
            "the repository folder /gone does not exist"
        );
        ticket.board_dispatch = false;
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::BoardOff)
        );
    }

    #[test]
    fn a_person_ignores_both_opt_labels() {
        let mut parts = parts();
        parts.labels = vec![String::from("manual")];
        let config = config();
        assert_eq!(
            not_ready(&config, &facts(&parts), ReadinessMode::Person),
            None
        );
        assert_eq!(
            not_ready(&config, &facts(&parts), ReadinessMode::Dispatcher),
            Some(NotReady::OptedOut(String::from("manual")))
        );
    }

    #[test]
    fn a_person_ignores_the_board_switch() {
        let parts = parts();
        let mut ticket = facts(&parts);
        ticket.board_dispatch = false;
        assert_eq!(not_ready(&config(), &ticket, ReadinessMode::Person), None);
        assert_eq!(
            not_ready(&config(), &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::BoardOff)
        );
    }

    #[test]
    fn an_estimate_level_on_a_codex_profile_holds_nothing() {
        let parts = parts();
        let mut config = config();
        config.profiles[2].agent = AgentKind::Codex;
        let mut ticket = facts(&parts);
        assert_eq!(not_ready(&config, &ticket, ReadinessMode::Dispatcher), None);
        ticket.estimate.build = Some(BuildEstimate {
            level: Level::Strong,
            minutes: Some(30),
            budget_minutes: Some(45),
        });
        assert_eq!(not_ready(&config, &ticket, ReadinessMode::Dispatcher), None);
    }

    #[test]
    fn a_team_label_naming_no_template_keeps_the_ticket_back() {
        let mut parts = parts();
        parts.labels.push(String::from("team:ghost"));
        let known = [crate::team::default_template()];
        let mut ticket = facts(&parts);
        assert_eq!(
            not_ready(&config(), &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::TeamTemplateUnknown(String::from("ghost")))
        );
        ticket.team_templates = &known;
        assert_eq!(
            not_ready(&config(), &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::TeamTemplateUnknown(String::from("ghost")))
        );
        let mut named = self::parts();
        named.labels.push(String::from("team:default"));
        let mut ticket = facts(&named);
        ticket.team_templates = &known;
        assert_eq!(
            not_ready(&config(), &ticket, ReadinessMode::Dispatcher),
            None
        );
    }

    #[test]
    fn a_person_still_needs_a_plan() {
        let parts = parts();
        let mut ticket = facts(&parts);
        ticket.plan = "";
        assert_eq!(
            not_ready(&config(), &ticket, ReadinessMode::Person),
            Some(NotReady::NoPlan)
        );
    }

    fn at(state: Option<EstimateState>, project_confirm: bool) -> EstimateFacts {
        EstimateFacts {
            state,
            project_confirm,
            build: None,
        }
    }

    fn waits(
        parts: &Parts,
        config: &DispatcherConfig,
        estimate: EstimateFacts,
    ) -> Option<NotReady> {
        let mut ticket = facts(parts);
        ticket.estimate = estimate;
        not_ready(config, &ticket, ReadinessMode::Dispatcher)
    }

    #[test]
    fn the_estimate_is_checked_after_the_repository_and_names_its_state() {
        let parts = parts();
        let config = config();
        let wait = |state| waits(&parts, &config, at(state, true));
        assert_eq!(wait(None), Some(NotReady::EstimateMissing));
        assert_eq!(
            wait(Some(EstimateState::Stale)),
            Some(NotReady::EstimateMissing)
        );
        assert_eq!(
            wait(Some(EstimateState::Running)),
            Some(NotReady::EstimateRunning)
        );
        for state in [EstimateState::Proposed, EstimateState::Failed] {
            let reason = wait(Some(state)).unwrap();
            assert_eq!(reason, NotReady::EstimateAwaitsPerson);
            assert_eq!(reason.to_string(), "estimate waits for confirmation");
        }
        assert_eq!(wait(Some(EstimateState::Confirmed)), None);
        assert_eq!(NotReady::EstimateMissing.to_string(), "no estimate yet");
        assert_eq!(NotReady::EstimateRunning.to_string(), "estimate running");
        // the repository is named first
        let mut ticket = facts(&parts);
        ticket.estimate = at(None, true);
        ticket.repository = RepositoryFact::Missing;
        assert_eq!(
            not_ready(&config, &ticket, ReadinessMode::Dispatcher),
            Some(NotReady::NoRepository)
        );
    }

    #[test]
    fn the_project_switch_autopilot_and_level_labels_skip_the_confirmation_only() {
        let mut parts = parts();
        let mut config = config();
        let proposed = |parts: &Parts, config: &DispatcherConfig, confirm| {
            waits(parts, config, at(Some(EstimateState::Proposed), confirm))
        };
        assert_eq!(
            proposed(&parts, &config, true),
            Some(NotReady::EstimateAwaitsPerson)
        );
        assert_eq!(proposed(&parts, &config, false), None);
        // the estimate itself is still awaited
        assert_eq!(
            waits(&parts, &config, at(None, false)),
            Some(NotReady::EstimateMissing)
        );
        config.autopilot.enabled = true;
        assert_eq!(proposed(&parts, &config, true), None);
        config.autopilot.enabled = false;
        for label in ["effort:light", "effort:strong", "profile:large"] {
            parts.labels = vec![String::from("auto"), String::from(label)];
            assert_eq!(proposed(&parts, &config, true), None, "{label}");
        }
        // a Claude effort is no level
        parts.labels = vec![String::from("auto"), String::from("effort:high")];
        assert_eq!(
            proposed(&parts, &config, true),
            Some(NotReady::EstimateAwaitsPerson)
        );
        assert!(level_fixed(&[String::from("effort:medium")]));
        assert!(!level_fixed(&[String::from("effort:max")]));
    }

    #[test]
    fn a_person_and_a_switched_off_estimator_need_no_estimate() {
        let parts = parts();
        let mut ticket = facts(&parts);
        ticket.estimate = at(None, true);
        assert_eq!(not_ready(&config(), &ticket, ReadinessMode::Person), None);
        let mut off = config();
        off.estimator.enabled = false;
        assert_eq!(not_ready(&off, &ticket, ReadinessMode::Dispatcher), None);
        assert!(NotReady::EstimateRunning.is_estimate_wait());
        assert!(!NotReady::NoPlan.is_estimate_wait());
    }

    #[test]
    fn the_estimate_waits_before_a_held_agent_and_the_hold_then_stops_the_build() {
        let parts = parts();
        let config = config();
        let held = "Codex was not found";
        let wait = |state| {
            let mut ticket = facts(&parts);
            ticket.estimate = at(state, true);
            ticket.agent_held = Some(held);
            not_ready(&config, &ticket, ReadinessMode::Dispatcher)
        };
        assert_eq!(wait(None), Some(NotReady::EstimateMissing));
        assert_eq!(
            wait(Some(EstimateState::Running)),
            Some(NotReady::EstimateRunning)
        );
        assert_eq!(
            wait(Some(EstimateState::Proposed)),
            Some(NotReady::EstimateAwaitsPerson)
        );
        assert_eq!(
            wait(Some(EstimateState::Confirmed)),
            Some(NotReady::AgentHeld(held.to_owned()))
        );
    }

    #[test]
    fn a_codex_estimator_gates_like_a_claude_one() {
        let parts = parts();
        let mut config = config();
        assert!(estimator_runs(&config));
        let claude = waits(&parts, &config, at(None, true));
        assert_eq!(claude, Some(NotReady::EstimateMissing));
        config.estimator.agent = AgentKind::Codex;
        assert!(estimator_runs(&config));
        assert_eq!(waits(&parts, &config, at(None, true)), claude);
        config.estimator.enabled = false;
        assert!(!estimator_runs(&config));
        assert_eq!(waits(&parts, &config, at(None, true)), None);
    }

    #[test]
    fn a_failed_estimate_waits_for_a_person_only_where_the_gate_holds() {
        let mut parts = parts();
        let mut config = config();
        let failed = |parts: &Parts, config: &DispatcherConfig, confirm| {
            waits(parts, config, at(Some(EstimateState::Failed), confirm))
        };
        assert_eq!(
            failed(&parts, &config, true),
            Some(NotReady::EstimateAwaitsPerson)
        );
        assert_eq!(failed(&parts, &config, false), None);
        parts.labels = vec![String::from("auto"), String::from("effort:light")];
        assert_eq!(failed(&parts, &config, true), None);
        parts.labels = vec![String::from("auto")];
        config.autopilot.enabled = true;
        assert_eq!(failed(&parts, &config, true), None);
    }
}
