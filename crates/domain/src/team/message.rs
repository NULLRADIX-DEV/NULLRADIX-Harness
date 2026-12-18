use strum::{EnumString, IntoStaticStr};

/// Marks the ids of teams.
#[derive(Debug, Clone, Copy)]
pub struct Team;

/// Marks the ids of channel messages.
#[derive(Debug, Clone, Copy)]
pub struct TeamMessage;

/// Who wrote a channel message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum MessageAuthor {
    Member,
    Person,
    System,
}

impl MessageAuthor {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// What a channel message is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum MessageKind {
    Chat,
    Finding,
    Report,
    Status,
}

impl MessageKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}
