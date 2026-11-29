use super::{PatchOp, PatchTarget, PatchValue, ProfileField};
use crate::DispatcherConfig;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PatchError {
    /// The value no longer is the one the suggestion was worked out on.
    #[error("{0} changed since the suggestion was made")]
    Changed(String),
    /// The path names nothing in the configuration.
    #[error("{0} does not exist")]
    Missing(String),
    #[error("{0} takes another kind of value")]
    WrongValue(String),
}

fn number(value: &PatchValue, path: &str) -> Result<i64, PatchError> {
    match value {
        PatchValue::Number(number) => Ok(*number),
        PatchValue::Text(_) => Err(PatchError::WrongValue(path.to_owned())),
    }
}

fn text(value: &PatchValue, path: &str) -> Result<String, PatchError> {
    match value {
        PatchValue::Text(text) => Ok(text.clone()),
        PatchValue::Number(_) => Err(PatchError::WrongValue(path.to_owned())),
    }
}

fn replace<T: PartialEq>(slot: &mut T, from: &T, to: T, path: &str) -> Result<(), PatchError> {
    if *slot != *from {
        return Err(PatchError::Changed(path.to_owned()));
    }
    *slot = to;
    Ok(())
}

/// The configuration with the changes; validation is left to the configuration save.
pub fn apply_patch(
    config: &DispatcherConfig,
    ops: &[PatchOp],
) -> Result<DispatcherConfig, PatchError> {
    let mut next = config.clone();
    for op in ops {
        let path = op.target.path();
        match &op.target {
            PatchTarget::Profile { name, field } => {
                let profile = next
                    .profiles
                    .iter_mut()
                    .find(|profile| profile.name == *name)
                    .ok_or_else(|| PatchError::Missing(path.clone()))?;
                let slot = match field {
                    ProfileField::MaxTurns => &mut profile.max_turns,
                    ProfileField::TimeoutMinutes => &mut profile.timeout_minutes,
                };
                replace(
                    slot,
                    &number(&op.from, &path)?,
                    number(&op.to, &path)?,
                    &path,
                )?;
            }
            PatchTarget::DefaultProfile => replace(
                &mut next.default_profile,
                &text(&op.from, &path)?,
                text(&op.to, &path)?,
                &path,
            )?,
            PatchTarget::RuleProfile(index) => {
                let rule = next
                    .rules
                    .get_mut(*index)
                    .ok_or_else(|| PatchError::Missing(path.clone()))?;
                replace(
                    &mut rule.profile,
                    &text(&op.from, &path)?,
                    text(&op.to, &path)?,
                    &path,
                )?;
            }
        }
    }
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turns(name: &str, from: i64, to: i64) -> PatchOp {
        PatchOp {
            target: PatchTarget::Profile {
                name: name.into(),
                field: ProfileField::MaxTurns,
            },
            from: PatchValue::Number(from),
            to: PatchValue::Number(to),
        }
    }

    #[test]
    fn changes_apply_when_the_values_are_still_the_old_ones() {
        let config = DispatcherConfig::default();
        let small = config.profiles.iter().find(|p| p.name == "small").unwrap();
        let rule = config.rules[0].profile.clone();
        let next = apply_patch(
            &config,
            &[
                turns("small", small.max_turns, 99),
                PatchOp {
                    target: PatchTarget::RuleProfile(0),
                    from: PatchValue::Text(rule),
                    to: PatchValue::Text("large".into()),
                },
                PatchOp {
                    target: PatchTarget::DefaultProfile,
                    from: PatchValue::Text(config.default_profile.clone()),
                    to: PatchValue::Text("small".into()),
                },
            ],
        )
        .unwrap();
        assert_eq!(
            next.profiles
                .iter()
                .find(|p| p.name == "small")
                .unwrap()
                .max_turns,
            99
        );
        assert_eq!(next.rules[0].profile, "large");
        assert_eq!(next.default_profile, "small");
    }

    #[test]
    fn a_changed_missing_or_mistyped_value_is_refused() {
        let config = DispatcherConfig::default();
        let small = config
            .profiles
            .iter()
            .find(|p| p.name == "small")
            .unwrap()
            .max_turns;
        assert_eq!(
            apply_patch(&config, &[turns("small", small + 1, 99)]),
            Err(PatchError::Changed("profiles.small.maxTurns".into()))
        );
        assert_eq!(
            apply_patch(&config, &[turns("gone", 1, 2)]),
            Err(PatchError::Missing("profiles.gone.maxTurns".into()))
        );
        let wrong = PatchOp {
            target: PatchTarget::RuleProfile(0),
            from: PatchValue::Number(1),
            to: PatchValue::Number(2),
        };
        assert_eq!(
            apply_patch(&config, &[wrong]),
            Err(PatchError::WrongValue("rules.0.profile".into()))
        );
        let far = PatchOp {
            target: PatchTarget::RuleProfile(999),
            from: PatchValue::Text("x".into()),
            to: PatchValue::Text("y".into()),
        };
        assert!(matches!(
            apply_patch(&config, &[far]),
            Err(PatchError::Missing(_))
        ));
    }
}
