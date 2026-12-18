use strum::{EnumString, IntoStaticStr};

use super::problem::FieldProblem;
use crate::{BUDGET_CENTS_MAX, BUDGET_TOKENS_MAX, PROFILE_NAME_MAX, TextError, required_text};

/// Longest template name.
pub const TEAM_TEMPLATE_NAME_MAX: usize = 40;
pub const BUILDERS_MIN: usize = 1;
pub const BUILDERS_MAX: usize = 4;
pub const REVIEWERS_MAX: usize = 3;
/// Members of one role have the slots `0..SLOTS_MAX`.
pub const SLOTS_MAX: usize = 4;
pub const ROUNDS_MIN: u32 = 1;
pub const ROUNDS_MAX: u32 = 5;
pub const ROUNDS_DEFAULT: u32 = 3;
/// Longest prompt a template member replaces the built-in one with.
pub const TEAM_PROMPT_MAX: usize = 20_000;

/// Stands in for the profile of a seat whose profile was deleted; saved templates never hold it.
pub const PROFILE_GONE: &str = "";

const DEFAULT_NAME: &str = "default";
/// `team:single` keeps a ticket with one agent, so no template may take the name.
const RESERVED_NAME: &str = crate::TEAM_SINGLE;

/// What a member of a team does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum TeamRole {
    Orchestrator,
    Builder,
    Reviewer,
}

impl TeamRole {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// What a reviewer looks at; `custom` uses only the prompt of the template.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum ReviewFocus {
    Correctness,
    Security,
    Custom,
}

impl ReviewFocus {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// One seat of a template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMember {
    pub role: TeamRole,
    pub slot: usize,
    /// None follows the profile choice of the ticket.
    pub profile: Option<String>,
    /// Reviewers only.
    pub focus: Option<ReviewFocus>,
    /// None takes the built-in prompt of the role.
    pub prompt: Option<String>,
}

impl TeamMember {
    fn seat(role: TeamRole, slot: usize) -> Self {
        Self {
            role,
            slot,
            profile: None,
            focus: None,
            prompt: None,
        }
    }

    fn on(mut self, profile: &str) -> Self {
        self.profile = Some(profile.to_owned());
        self
    }

    fn looking_at(mut self, focus: ReviewFocus) -> Self {
        self.focus = Some(focus);
        self
    }
}

/// The people of a team and its limits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamTemplate {
    pub name: String,
    pub max_rounds: u32,
    pub budget_cents: Option<i64>,
    pub budget_tokens: Option<i64>,
    pub members: Vec<TeamMember>,
}

/// Why a template is refused; the text names the rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TemplateProblem {
    #[error("the name has 1 to {TEAM_TEMPLATE_NAME_MAX} characters of a-z, 0-9 and -")]
    Name,
    #[error("the name {RESERVED_NAME} is taken by the label team:{RESERVED_NAME}")]
    ReservedName,
    #[error("a team has one orchestrator, this one has {0}")]
    Orchestrators(usize),
    #[error("a team has {BUILDERS_MIN} to {BUILDERS_MAX} builders, this one has {0}")]
    Builders(usize),
    #[error("a team has at most {REVIEWERS_MAX} reviewers, this one has {0}")]
    Reviewers(usize),
    #[error("the {role} slot {slot} is out of range or used twice")]
    Slot { role: &'static str, slot: usize },
    #[error("a reviewer needs a focus")]
    ReviewerFocus,
    #[error("only reviewers have a focus")]
    FocusOutsideReviewer,
    #[error("a custom reviewer needs a prompt")]
    CustomPrompt,
    #[error("the profile of the {role} slot {slot} was deleted")]
    ProfileGone { role: &'static str, slot: usize },
    #[error("a member {field} {problem}")]
    Member {
        field: &'static str,
        problem: FieldProblem,
    },
    #[error("max rounds is {ROUNDS_MIN} to {ROUNDS_MAX}, not {0}")]
    Rounds(u32),
    #[error("the {0} budget must be above zero and within the limit")]
    Budget(&'static str),
}

impl TeamTemplate {
    /// The members of one role in slot order.
    #[must_use]
    pub fn members_of(&self, role: TeamRole) -> Vec<&TeamMember> {
        let mut found: Vec<&TeamMember> = self.members.iter().filter(|m| m.role == role).collect();
        found.sort_by_key(|member| member.slot);
        found
    }

    /// Applies every rule of a template; the first broken one is the error.
    pub fn validate(&self) -> Result<(), TemplateProblem> {
        check_name(&self.name)?;
        self.check_counts()?;
        for member in &self.members {
            self.check_member(member)?;
        }
        self.check_limits()
    }

    fn check_counts(&self) -> Result<(), TemplateProblem> {
        let count = |role| self.members.iter().filter(|m| m.role == role).count();
        let orchestrators = count(TeamRole::Orchestrator);
        if orchestrators != 1 {
            return Err(TemplateProblem::Orchestrators(orchestrators));
        }
        let builders = count(TeamRole::Builder);
        if !(BUILDERS_MIN..=BUILDERS_MAX).contains(&builders) {
            return Err(TemplateProblem::Builders(builders));
        }
        let reviewers = count(TeamRole::Reviewer);
        if reviewers > REVIEWERS_MAX {
            return Err(TemplateProblem::Reviewers(reviewers));
        }
        Ok(())
    }

    fn check_member(&self, member: &TeamMember) -> Result<(), TemplateProblem> {
        let twins = self
            .members
            .iter()
            .filter(|other| other.role == member.role && other.slot == member.slot)
            .count();
        if member.slot >= SLOTS_MAX || twins != 1 {
            return Err(TemplateProblem::Slot {
                role: member.role.as_str(),
                slot: member.slot,
            });
        }
        check_focus(member)?;
        if member.profile.as_deref() == Some(PROFILE_GONE) {
            return Err(TemplateProblem::ProfileGone {
                role: member.role.as_str(),
                slot: member.slot,
            });
        }
        // a text that is set must not be blank; none means the default
        let named = |field, text: Option<&str>, max| {
            text.map_or(Ok(()), |text| {
                required_text(text, max)
                    .map(|_| ())
                    .map_err(|error: TextError| TemplateProblem::Member {
                        field,
                        problem: error.into(),
                    })
            })
        };
        named("profile", member.profile.as_deref(), PROFILE_NAME_MAX)?;
        named("prompt", member.prompt.as_deref(), TEAM_PROMPT_MAX)?;
        // the store counts characters only up to a NUL, so control characters stay out
        let stray = |text: &str| {
            text.chars()
                .any(|letter| letter.is_control() && !matches!(letter, '\n' | '\r' | '\t'))
        };
        if member.prompt.as_deref().is_some_and(stray) {
            return Err(TemplateProblem::Member {
                field: "prompt",
                problem: FieldProblem::Invalid("holds a control character"),
            });
        }
        Ok(())
    }

    fn check_limits(&self) -> Result<(), TemplateProblem> {
        if !(ROUNDS_MIN..=ROUNDS_MAX).contains(&self.max_rounds) {
            return Err(TemplateProblem::Rounds(self.max_rounds));
        }
        let fits = |limit: Option<i64>, max| limit.is_none_or(|value| (1..=max).contains(&value));
        if !fits(self.budget_cents, BUDGET_CENTS_MAX) {
            return Err(TemplateProblem::Budget("cents"));
        }
        if !fits(self.budget_tokens, BUDGET_TOKENS_MAX) {
            return Err(TemplateProblem::Budget("tokens"));
        }
        Ok(())
    }
}

fn check_name(name: &str) -> Result<(), TemplateProblem> {
    let plain = |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-';
    if name.is_empty() || name.len() > TEAM_TEMPLATE_NAME_MAX || !name.bytes().all(plain) {
        return Err(TemplateProblem::Name);
    }
    if name == RESERVED_NAME {
        return Err(TemplateProblem::ReservedName);
    }
    Ok(())
}

fn check_focus(member: &TeamMember) -> Result<(), TemplateProblem> {
    match (member.role, member.focus) {
        (TeamRole::Reviewer, None) => Err(TemplateProblem::ReviewerFocus),
        (TeamRole::Reviewer, Some(ReviewFocus::Custom))
            if member.prompt.as_deref().is_none_or(|p| p.trim().is_empty()) =>
        {
            Err(TemplateProblem::CustomPrompt)
        }
        (TeamRole::Orchestrator | TeamRole::Builder, Some(_)) => {
            Err(TemplateProblem::FocusOutsideReviewer)
        }
        _ => Ok(()),
    }
}

/// The template teams use until templates are stored: two builders, two reviewers.
#[must_use]
pub fn default_template() -> TeamTemplate {
    let members = vec![
        TeamMember::seat(TeamRole::Orchestrator, 0).on("medium"),
        TeamMember::seat(TeamRole::Builder, 0),
        TeamMember::seat(TeamRole::Builder, 1),
        TeamMember::seat(TeamRole::Reviewer, 0)
            .on("medium")
            .looking_at(ReviewFocus::Correctness),
        TeamMember::seat(TeamRole::Reviewer, 1)
            .on("medium")
            .looking_at(ReviewFocus::Security),
    ];
    TeamTemplate {
        name: DEFAULT_NAME.to_owned(),
        max_rounds: ROUNDS_DEFAULT,
        budget_cents: None,
        budget_tokens: None,
        members,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(role: TeamRole, slot: usize) -> TeamMember {
        TeamMember::seat(role, slot)
    }

    fn with_builders(count: usize) -> TeamTemplate {
        let mut template = default_template();
        template.members.retain(|m| m.role != TeamRole::Builder);
        template
            .members
            .extend((0..count).map(|slot| member(TeamRole::Builder, slot)));
        template
    }

    #[test]
    fn the_default_template_is_valid_and_has_the_documented_seats() {
        let template = default_template();
        assert_eq!(template.validate(), Ok(()));
        assert_eq!(template.name, "default");
        assert_eq!(template.max_rounds, 3);
        assert_eq!(template.members_of(TeamRole::Builder).len(), 2);
        let focus: Vec<_> = template
            .members_of(TeamRole::Reviewer)
            .iter()
            .map(|reviewer| (reviewer.focus, reviewer.profile.as_deref()))
            .collect();
        assert_eq!(
            focus,
            [
                (Some(ReviewFocus::Correctness), Some("medium")),
                (Some(ReviewFocus::Security), Some("medium"))
            ]
        );
        let builders = template.members_of(TeamRole::Builder);
        assert!(builders.iter().all(|builder| builder.profile.is_none()));
    }

    #[test]
    fn exactly_one_orchestrator_and_one_to_four_builders() {
        let mut none = default_template();
        none.members.retain(|m| m.role != TeamRole::Orchestrator);
        assert_eq!(none.validate(), Err(TemplateProblem::Orchestrators(0)));
        let mut two = default_template();
        two.members.push(member(TeamRole::Orchestrator, 1));
        assert_eq!(two.validate(), Err(TemplateProblem::Orchestrators(2)));
        assert_eq!(
            with_builders(0).validate(),
            Err(TemplateProblem::Builders(0))
        );
        assert_eq!(with_builders(4).validate(), Ok(()));
        assert_eq!(
            with_builders(5).validate(),
            Err(TemplateProblem::Builders(5))
        );
    }

    #[test]
    fn at_most_three_reviewers_each_with_a_focus() {
        let mut template = default_template();
        template
            .members
            .push(member(TeamRole::Reviewer, 2).looking_at(ReviewFocus::Correctness));
        assert_eq!(template.validate(), Ok(()));
        template
            .members
            .push(member(TeamRole::Reviewer, 3).looking_at(ReviewFocus::Security));
        assert_eq!(template.validate(), Err(TemplateProblem::Reviewers(4)));
        let mut plain = default_template();
        plain.members.push(member(TeamRole::Reviewer, 2));
        assert_eq!(plain.validate(), Err(TemplateProblem::ReviewerFocus));
        let mut builder = default_template();
        builder.members[1].focus = Some(ReviewFocus::Security);
        assert_eq!(
            builder.validate(),
            Err(TemplateProblem::FocusOutsideReviewer)
        );
    }

    #[test]
    fn a_custom_reviewer_needs_a_prompt() {
        let mut template = default_template();
        template.members[3].focus = Some(ReviewFocus::Custom);
        assert_eq!(template.validate(), Err(TemplateProblem::CustomPrompt));
        template.members[3].prompt = Some(String::from("  "));
        assert_eq!(template.validate(), Err(TemplateProblem::CustomPrompt));
        template.members[3].prompt = Some(String::from("Look at the docs."));
        assert_eq!(template.validate(), Ok(()));
        template.members[3].prompt = Some(String::from("Look\tat the\r\ndocs."));
        assert_eq!(template.validate(), Ok(()));
        template.members[3].prompt = Some(String::from("\u{0}Look at the docs."));
        assert_eq!(
            template.validate(),
            Err(TemplateProblem::Member {
                field: "prompt",
                problem: FieldProblem::Invalid("holds a control character"),
            })
        );
    }

    #[test]
    fn slots_are_unique_per_role_and_below_four() {
        let mut twice = default_template();
        twice.members[2].slot = 0;
        assert_eq!(
            twice.validate(),
            Err(TemplateProblem::Slot {
                role: "builder",
                slot: 0
            })
        );
        let mut high = default_template();
        high.members[2].slot = SLOTS_MAX;
        assert!(matches!(high.validate(), Err(TemplateProblem::Slot { .. })));
    }

    #[test]
    fn names_are_plain_and_single_is_reserved() {
        let named = |name: &str| TeamTemplate {
            name: name.to_owned(),
            ..default_template()
        };
        assert_eq!(named("fast-2").validate(), Ok(()));
        assert_eq!(named("").validate(), Err(TemplateProblem::Name));
        assert_eq!(named("Fast").validate(), Err(TemplateProblem::Name));
        assert_eq!(named("a b").validate(), Err(TemplateProblem::Name));
        assert_eq!(
            named(&"a".repeat(41)).validate(),
            Err(TemplateProblem::Name)
        );
        assert_eq!(named(&"a".repeat(40)).validate(), Ok(()));
        assert_eq!(
            named("single").validate(),
            Err(TemplateProblem::ReservedName)
        );
    }

    #[test]
    fn rounds_and_budgets_stay_within_their_limits() {
        let mut template = default_template();
        for rounds in [0, 6] {
            template.max_rounds = rounds;
            assert_eq!(template.validate(), Err(TemplateProblem::Rounds(rounds)));
        }
        template.max_rounds = ROUNDS_MAX;
        assert_eq!(template.validate(), Ok(()));
        template.budget_cents = Some(0);
        assert_eq!(template.validate(), Err(TemplateProblem::Budget("cents")));
        template.budget_cents = Some(BUDGET_CENTS_MAX);
        template.budget_tokens = Some(BUDGET_TOKENS_MAX + 1);
        assert_eq!(template.validate(), Err(TemplateProblem::Budget("tokens")));
    }

    #[test]
    fn a_seat_of_a_deleted_profile_is_refused_by_name() {
        let mut template = default_template();
        template.members[0].profile = Some(PROFILE_GONE.to_owned());
        assert_eq!(
            template.validate(),
            Err(TemplateProblem::ProfileGone {
                role: "orchestrator",
                slot: 0
            })
        );
    }

    #[test]
    fn member_texts_have_bounds() {
        let mut template = default_template();
        template.members[1].prompt = Some("x".repeat(TEAM_PROMPT_MAX + 1));
        assert_eq!(
            template.validate(),
            Err(TemplateProblem::Member {
                field: "prompt",
                problem: FieldProblem::TooLong(TEAM_PROMPT_MAX)
            })
        );
        template.members[1].prompt = Some(String::from("  "));
        assert_eq!(
            template.validate(),
            Err(TemplateProblem::Member {
                field: "prompt",
                problem: FieldProblem::Empty
            })
        );
        template.members[1].prompt = None;
        template.members[1].profile = Some(String::from("  "));
        assert_eq!(
            template.validate(),
            Err(TemplateProblem::Member {
                field: "profile",
                problem: FieldProblem::Empty
            })
        );
        template.members[1].profile = Some("p".repeat(PROFILE_NAME_MAX + 1));
        assert!(matches!(
            template.validate(),
            Err(TemplateProblem::Member {
                field: "profile",
                ..
            })
        ));
    }
}
