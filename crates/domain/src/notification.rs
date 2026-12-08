//! Notification channels that need a sealed secret.

use strum::{EnumIter, EnumString, IntoStaticStr};

/// A notification channel beyond the desktop; each keeps one secret in the vault.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString, EnumIter)]
#[strum(serialize_all = "kebab-case")]
pub enum RemoteChannel {
    Ntfy,
    Telegram,
    Discord,
}

impl RemoteChannel {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use strum::IntoEnumIterator;

    use super::*;

    #[test]
    fn channels_use_their_kebab_case_names() {
        let names: Vec<&str> = RemoteChannel::iter().map(RemoteChannel::as_str).collect();
        assert_eq!(names, ["ntfy", "telegram", "discord"]);
    }

    #[test]
    fn a_name_parses_back_and_unknown_names_fail() {
        for channel in RemoteChannel::iter() {
            assert_eq!(RemoteChannel::from_str(channel.as_str()), Ok(channel));
        }
        assert!(RemoteChannel::from_str("slack").is_err());
        assert!(RemoteChannel::from_str("Ntfy").is_err());
    }
}
