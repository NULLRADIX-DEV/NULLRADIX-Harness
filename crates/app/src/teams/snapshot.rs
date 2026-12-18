//! The template a team started with, kept as JSON on the team.

use nullradix_domain::{ReviewFocus, TeamMember, TeamRole, TeamTemplate};
use serde_json::{Value, json};

use crate::AppError;

/// The template as the JSON a team stores.
#[must_use]
pub fn template_json(template: &TeamTemplate) -> String {
    let members: Vec<Value> = template
        .members
        .iter()
        .map(|member| {
            json!({
                "role": member.role.as_str(),
                "slot": member.slot,
                "profile": member.profile,
                "focus": member.focus.map(ReviewFocus::as_str),
                "prompt": member.prompt,
            })
        })
        .collect();
    json!({
        "name": template.name,
        "maxRounds": template.max_rounds,
        "budgetCents": template.budget_cents,
        "budgetTokens": template.budget_tokens,
        "members": members,
    })
    .to_string()
}

fn corrupt(what: &str) -> AppError {
    AppError::internal(std::io::Error::other(format!(
        "the template of a team has no valid {what}"
    )))
}

fn text(value: &Value, name: &str) -> Option<String> {
    value.get(name)?.as_str().map(str::to_owned)
}

fn member(value: &Value) -> Result<TeamMember, AppError> {
    let role: TeamRole = text(value, "role")
        .and_then(|role| role.parse().ok())
        .ok_or_else(|| corrupt("role"))?;
    let slot = value
        .get("slot")
        .and_then(Value::as_u64)
        .and_then(|slot| usize::try_from(slot).ok())
        .ok_or_else(|| corrupt("slot"))?;
    let focus = match text(value, "focus") {
        Some(focus) => Some(focus.parse().map_err(|_| corrupt("focus"))?),
        None => None,
    };
    Ok(TeamMember {
        role,
        slot,
        profile: text(value, "profile"),
        focus,
        prompt: text(value, "prompt"),
    })
}

/// The template a team stored; a stored text that is no template is a fault of the store.
pub fn template_of(stored: &str) -> Result<TeamTemplate, AppError> {
    let value: Value = serde_json::from_str(stored).map_err(|_| corrupt("JSON"))?;
    let members = value
        .get("members")
        .and_then(Value::as_array)
        .ok_or_else(|| corrupt("members"))?
        .iter()
        .map(member)
        .collect::<Result<Vec<_>, _>>()?;
    let number = |name: &str| value.get(name).and_then(Value::as_i64);
    Ok(TeamTemplate {
        name: text(&value, "name").ok_or_else(|| corrupt("name"))?,
        max_rounds: number("maxRounds")
            .and_then(|rounds| u32::try_from(rounds).ok())
            .ok_or_else(|| corrupt("rounds"))?,
        budget_cents: number("budgetCents"),
        budget_tokens: number("budgetTokens"),
        members,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_template_survives_its_snapshot() {
        let template = nullradix_domain::team::default_template();
        let stored = template_json(&template);
        assert_eq!(template_of(&stored).unwrap(), template);
    }

    #[test]
    fn a_text_that_is_no_template_is_refused() {
        assert!(template_of("{}").is_err());
        assert!(template_of("nope").is_err());
    }
}
