use super::template::TeamTemplate;
use crate::{EstimateMode, NotReady, TEAM_LABEL_PREFIX, TEAM_SINGLE, team_label};

/// Whether a ticket gets a team and with which template.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TeamChoice {
    Single,
    /// The template named by a label; none takes the default template.
    Team {
        template: Option<String>,
    },
}

/// `team:single`, `team:<name>`, a confirmed team estimate, the default switch; else single.
#[must_use]
pub fn choose_team(
    labels: &[String],
    confirmed_estimate: Option<EstimateMode>,
    team_by_default: bool,
) -> TeamChoice {
    match team_label(labels) {
        Some(TEAM_SINGLE) => TeamChoice::Single,
        Some(name) => TeamChoice::Team {
            template: Some(name.to_owned()),
        },
        None if confirmed_estimate == Some(EstimateMode::Team) || team_by_default => {
            TeamChoice::Team { template: None }
        }
        None => TeamChoice::Single,
    }
}

/// The readiness reason of a `team:` label naming a template that is missing or refused.
#[must_use]
pub fn template_not_ready(labels: &[String], templates: &[TeamTemplate]) -> Option<NotReady> {
    let name = team_label(labels).filter(|name| *name != TEAM_SINGLE)?;
    let Some(template) = templates.iter().find(|template| template.name == name) else {
        return Some(NotReady::TeamTemplateUnknown(name.to_owned()));
    };
    let problem = template.validate().err()?;
    Some(NotReady::TeamTemplateInvalid(problem.to_string()))
}

/// The `team:` labels to offer: `single`, then one per template name.
#[must_use]
pub fn team_label_keywords(template_names: &[String]) -> Vec<String> {
    let mut keywords = vec![format!("{TEAM_LABEL_PREFIX}{TEAM_SINGLE}")];
    for name in template_names {
        let keyword = format!("{TEAM_LABEL_PREFIX}{name}");
        if !keywords.contains(&keyword) {
            keywords.push(keyword);
        }
    }
    keywords
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::team::{TeamRole, default_template};

    fn labels(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn team(template: Option<&str>) -> TeamChoice {
        TeamChoice::Team {
            template: template.map(str::to_owned),
        }
    }

    #[test]
    fn a_ticket_stays_single_without_a_reason_for_a_team() {
        assert_eq!(
            choose_team(&labels(&["auto"]), None, false),
            TeamChoice::Single
        );
        let single = Some(EstimateMode::Single);
        assert_eq!(choose_team(&[], single, false), TeamChoice::Single);
    }

    #[test]
    fn a_team_label_names_the_template() {
        assert_eq!(
            choose_team(&labels(&["team:fast"]), None, false),
            team(Some("fast"))
        );
        assert_eq!(
            choose_team(
                &labels(&["team:default"]),
                Some(EstimateMode::Single),
                false
            ),
            team(Some("default"))
        );
    }

    #[test]
    fn a_confirmed_estimate_for_a_team_takes_the_default_template() {
        assert_eq!(
            choose_team(&[], Some(EstimateMode::Team), false),
            team(None)
        );
    }

    #[test]
    fn team_single_beats_estimate_mode_team_and_the_default_switch() {
        let single = labels(&["team:single"]);
        assert_eq!(
            choose_team(&single, Some(EstimateMode::Team), false),
            TeamChoice::Single
        );
        assert_eq!(choose_team(&single, None, true), TeamChoice::Single);
        assert_eq!(
            choose_team(&single, Some(EstimateMode::Team), true),
            TeamChoice::Single
        );
    }

    #[test]
    fn team_by_default_gives_a_team_without_a_label() {
        assert_eq!(choose_team(&[], None, true), team(None));
        assert_eq!(
            choose_team(&labels(&["auto"]), Some(EstimateMode::Single), true),
            team(None)
        );
        assert_eq!(
            choose_team(&labels(&["team:fast"]), None, true),
            team(Some("fast"))
        );
    }

    #[test]
    fn an_unknown_template_name_is_a_readiness_reason() {
        let known = [default_template()];
        let reason = template_not_ready(&labels(&["team:nope"]), &known).unwrap();
        assert_eq!(reason, NotReady::TeamTemplateUnknown(String::from("nope")));
        assert_eq!(
            reason.to_string(),
            "label team:nope - there is no such team template"
        );
        assert_eq!(template_not_ready(&labels(&["team:default"]), &known), None);
        assert_eq!(template_not_ready(&labels(&["team:single"]), &known), None);
        assert_eq!(template_not_ready(&labels(&["auto"]), &known), None);
    }

    #[test]
    fn a_refused_template_is_a_readiness_reason_with_its_rule() {
        let mut broken = default_template();
        broken
            .members
            .retain(|member| member.role != TeamRole::Orchestrator);
        let reason = template_not_ready(&labels(&["team:default"]), &[broken]).unwrap();
        assert_eq!(
            reason,
            NotReady::TeamTemplateInvalid(String::from(
                "a team has one orchestrator, this one has 0"
            ))
        );
        assert_eq!(
            reason.to_string(),
            "the team template is invalid: a team has one orchestrator, this one has 0"
        );
    }

    #[test]
    fn team_single_wins_in_any_position_and_blank_labels_hide_nothing() {
        let single = |names: &[&str]| choose_team(&labels(names), Some(EstimateMode::Team), true);
        assert_eq!(single(&["team:fast", "team:single"]), TeamChoice::Single);
        assert_eq!(single(&["team: ", "team:single"]), TeamChoice::Single);
        assert_eq!(
            choose_team(&labels(&["team: ", "team:fast"]), None, false),
            team(Some("fast"))
        );
        let known = [default_template()];
        assert_eq!(
            template_not_ready(&labels(&["team:nope", "team:single"]), &known),
            None
        );
    }

    #[test]
    fn the_offered_labels_start_with_single_and_read_back() {
        let names = [
            String::from("default"),
            String::from("fast"),
            String::from("default"),
        ];
        let keywords = team_label_keywords(&names);
        assert_eq!(keywords, ["team:single", "team:default", "team:fast"]);
        for keyword in &keywords {
            let read = choose_team(std::slice::from_ref(keyword), None, false);
            assert_eq!(keyword == "team:single", read == TeamChoice::Single);
        }
    }
}
