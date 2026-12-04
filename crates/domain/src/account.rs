use std::fmt;
use std::str::FromStr;

use strum::{EnumString, IntoStaticStr};

use crate::worktree::slug_from;
use crate::{Id, TextError, Timestamp, Version, required_text};

/// Slug of the account following the server's own Claude login.
pub const DEFAULT_SLUG: &str = "default";
pub const ACCOUNT_NAME_MAX: usize = 60;
pub const ACCOUNT_SLUG_MAX: usize = 40;
pub const CONFIG_DIR_MAX: usize = 1000;
/// Start of the long-lived tokens `claude setup-token` prints.
pub const TOKEN_PREFIX: &str = "sk-ant-oat";

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AccountError {
    #[error(
        "an account id uses 1 to 40 characters of a-z, 0-9 and -, starting with a letter or digit"
    )]
    Slug,
    #[error("the account name {0}")]
    Name(TextError),
    #[error("the folder {0}")]
    ConfigDir(TextError),
    #[error("the limit for {0} must be a whole number from 1 to 100")]
    Limit(&'static str),
    #[error("a run token starts with {TOKEN_PREFIX} and has no spaces")]
    Token,
    #[error("an account kind is claude, codex or openrouter")]
    Kind,
}

/// Provider an account belongs to; fixed when the account is created.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, IntoStaticStr, EnumString)]
#[strum(serialize_all = "kebab-case")]
pub enum AccountKind {
    Claude,
    Codex,
    Openrouter,
}

impl AccountKind {
    pub fn parse(text: &str) -> Result<Self, AccountError> {
        Self::from_str(text).map_err(|_| AccountError::Kind)
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        self.into()
    }
}

/// Identifier of an account in labels and on the command line, such as `max-private`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountSlug(String);

impl AccountSlug {
    pub fn parse(text: &str) -> Result<Self, AccountError> {
        let valid = (1..=ACCOUNT_SLUG_MAX).contains(&text.len())
            && text.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
            && text
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        valid
            .then(|| Self(text.to_owned()))
            .ok_or(AccountError::Slug)
    }

    /// Short form of a name, or `account` when nothing usable is left.
    #[must_use]
    pub fn from_name(name: &str) -> Self {
        let base = slug_from(name, ACCOUNT_SLUG_MAX);
        Self(if base.is_empty() {
            String::from("account")
        } else {
            base
        })
    }

    /// The slug itself when `taken` allows it, else with `-2`, `-3` and so on.
    #[must_use]
    pub fn unique(&self, taken: impl Fn(&str) -> bool) -> Self {
        if !taken(&self.0) {
            return self.clone();
        }
        let short: String = self.0.chars().take(ACCOUNT_SLUG_MAX - 4).collect();
        let short = short.trim_end_matches('-');
        (2_u32..=u32::MAX)
            .map(|number| format!("{short}-{number}"))
            .find(|candidate| !taken(candidate))
            .map_or_else(|| self.clone(), Self)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn is_default(&self) -> bool {
        self.0 == DEFAULT_SLUG
    }
}

impl fmt::Display for AccountSlug {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountName(String);

impl AccountName {
    pub fn parse(text: &str) -> Result<Self, AccountError> {
        required_text(text, ACCOUNT_NAME_MAX)
            .map(|name| Self(name.to_owned()))
            .map_err(AccountError::Name)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Folder of Claude's own files for an account, as typed; `~` stands for the home folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigDir(String);

impl ConfigDir {
    pub fn parse(text: &str) -> Result<Self, AccountError> {
        required_text(text, CONFIG_DIR_MAX)
            .map(|dir| Self(dir.to_owned()))
            .map_err(AccountError::ConfigDir)
    }

    /// Trusts a value read back from storage.
    #[must_use]
    pub fn from_stored(text: String) -> Self {
        Self(text)
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A usage ceiling in percent; above it the dispatcher leaves the account alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Limit(u8);

impl Limit {
    pub fn parse(value: i64, window: &'static str) -> Result<Self, AccountError> {
        u8::try_from(value)
            .ok()
            .filter(|percent| (1..=100).contains(percent))
            .map(Self)
            .ok_or(AccountError::Limit(window))
    }

    #[must_use]
    pub const fn percent(self) -> u8 {
        self.0
    }
}

/// Long-lived Claude token; it is only ever held in memory and in the secret store.
#[derive(Clone, PartialEq, Eq)]
pub struct RunToken(String);

impl RunToken {
    pub fn parse(text: &str) -> Result<Self, AccountError> {
        let token = text.trim();
        let valid = token.starts_with(TOKEN_PREFIX)
            && token.len() > TOKEN_PREFIX.len()
            && !token.chars().any(char::is_whitespace);
        valid
            .then(|| Self(token.to_owned()))
            .ok_or(AccountError::Token)
    }

    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for RunToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("RunToken(..)")
    }
}

/// A change of an account; left out fields stay.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountChanges {
    pub name: Option<AccountName>,
    pub enabled: Option<bool>,
    pub fallback: Option<bool>,
    #[allow(
        clippy::option_option,
        reason = "missing keeps the limit, none removes it"
    )]
    pub limit_five_hour: Option<Option<Limit>>,
    #[allow(
        clippy::option_option,
        reason = "missing keeps the limit, none removes it"
    )]
    pub limit_week: Option<Option<Limit>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    id: Id<Account>,
    slug: AccountSlug,
    kind: AccountKind,
    name: AccountName,
    config_dir: Option<ConfigDir>,
    enabled: bool,
    fallback: bool,
    position: i64,
    limit_five_hour: Option<Limit>,
    limit_week: Option<Limit>,
    token_ref: Option<String>,
    sealed_run_token: bool,
    created_at: Timestamp,
    updated_at: Timestamp,
    version: Version,
}

impl Account {
    #[must_use]
    pub fn new(
        id: Id<Self>,
        slug: AccountSlug,
        name: AccountName,
        config_dir: ConfigDir,
        position: i64,
        now: Timestamp,
    ) -> Self {
        Self {
            id,
            slug,
            kind: AccountKind::Claude,
            name,
            config_dir: Some(config_dir),
            enabled: true,
            fallback: false,
            position,
            limit_five_hour: None,
            limit_week: None,
            token_ref: None,
            sealed_run_token: false,
            created_at: now,
            updated_at: now,
            version: Version::INITIAL,
        }
    }

    /// The new account of a provider other than Claude; the kind is fixed from here on.
    #[must_use]
    pub fn of_kind(mut self, kind: AccountKind) -> Self {
        self.kind = kind;
        self
    }

    /// The account marked as holding a sealed run token or not; the row itself does not change.
    #[must_use]
    pub fn with_sealed_run_token(mut self, sealed: bool) -> Self {
        self.sealed_run_token = sealed;
        self
    }

    /// Rebuilds a stored account; only persistence adapters call this.
    #[must_use]
    #[allow(clippy::too_many_arguments, reason = "mirrors the stored columns")]
    pub fn restore(
        id: Id<Self>,
        (slug, kind): (AccountSlug, AccountKind),
        name: AccountName,
        config_dir: Option<ConfigDir>,
        enabled: bool,
        fallback: bool,
        position: i64,
        limits: (Option<Limit>, Option<Limit>),
        token_ref: Option<String>,
        times: (Timestamp, Timestamp),
        version: Version,
    ) -> Self {
        Self {
            id,
            slug,
            kind,
            name,
            config_dir,
            enabled,
            fallback,
            position,
            limit_five_hour: limits.0,
            limit_week: limits.1,
            token_ref,
            sealed_run_token: false,
            created_at: times.0,
            updated_at: times.1,
            version,
        }
    }

    /// The account after `changes`, or `None` when nothing differs.
    #[must_use]
    pub fn changed(&self, changes: AccountChanges, now: Timestamp) -> Option<Self> {
        let mut next = self.clone();
        if let Some(name) = changes.name {
            next.name = name;
        }
        if let Some(enabled) = changes.enabled {
            next.enabled = enabled;
        }
        if let Some(fallback) = changes.fallback {
            next.fallback = fallback;
        }
        if let Some(limit) = changes.limit_five_hour {
            next.limit_five_hour = limit;
        }
        if let Some(limit) = changes.limit_week {
            next.limit_week = limit;
        }
        (next != *self).then(|| next.stamped(now))
    }

    /// The account pointing at a stored token, or at none; `None` when it already does.
    #[must_use]
    pub fn with_token_ref(&self, token_ref: Option<String>, now: Timestamp) -> Option<Self> {
        (token_ref != self.token_ref).then(|| {
            Self {
                token_ref,
                ..self.clone()
            }
            .stamped(now)
        })
    }

    /// The account after a change of its secrets, which live outside the row.
    #[must_use]
    pub fn secret_changed(&self, now: Timestamp) -> Self {
        self.clone().stamped(now)
    }

    fn stamped(mut self, now: Timestamp) -> Self {
        self.updated_at = now.max(self.updated_at);
        self.version = self.version.next();
        self
    }

    #[must_use]
    pub const fn id(&self) -> Id<Self> {
        self.id
    }

    #[must_use]
    pub const fn slug(&self) -> &AccountSlug {
        &self.slug
    }

    #[must_use]
    pub const fn kind(&self) -> AccountKind {
        self.kind
    }

    #[must_use]
    pub const fn name(&self) -> &AccountName {
        &self.name
    }

    /// `None` for the default account; it uses the server's own environment.
    #[must_use]
    pub const fn config_dir(&self) -> Option<&ConfigDir> {
        self.config_dir.as_ref()
    }

    #[must_use]
    pub const fn enabled(&self) -> bool {
        self.enabled
    }

    #[must_use]
    pub const fn fallback(&self) -> bool {
        self.fallback
    }

    #[must_use]
    pub const fn position(&self) -> i64 {
        self.position
    }

    #[must_use]
    pub const fn limit_five_hour(&self) -> Option<Limit> {
        self.limit_five_hour
    }

    #[must_use]
    pub const fn limit_week(&self) -> Option<Limit> {
        self.limit_week
    }

    /// The account without a reference to an old token; version and time stay.
    #[must_use]
    pub fn without_token_ref(mut self) -> Self {
        self.token_ref = None;
        self
    }

    /// Whether runs start with a run token: a sealed one, or one still in the platform store.
    #[must_use]
    pub fn has_run_token(&self) -> bool {
        self.sealed_run_token || self.token_ref.is_some()
    }

    /// Key of the token in the platform secret store, when an old token is still there.
    #[must_use]
    pub fn token_ref(&self) -> Option<&str> {
        self.token_ref.as_deref()
    }

    #[must_use]
    pub const fn created_at(&self) -> Timestamp {
        self.created_at
    }

    #[must_use]
    pub const fn updated_at(&self) -> Timestamp {
        self.updated_at
    }

    #[must_use]
    pub const fn version(&self) -> Version {
        self.version
    }

    #[must_use]
    pub fn is_default(&self) -> bool {
        self.slug.is_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn account() -> Account {
        Account::new(
            Id::from_uuid(uuid::Uuid::from_u128(1)),
            AccountSlug::parse("max").unwrap(),
            AccountName::parse("Max").unwrap(),
            ConfigDir::parse("/data/accounts/max").unwrap(),
            1,
            Timestamp::from_millis(5),
        )
    }

    #[test]
    fn kinds_use_their_kebab_case_names() {
        for (kind, name) in [
            (AccountKind::Claude, "claude"),
            (AccountKind::Codex, "codex"),
            (AccountKind::Openrouter, "openrouter"),
        ] {
            assert_eq!(kind.as_str(), name);
            assert_eq!(AccountKind::parse(name), Ok(kind));
        }
        for bad in ["", "Claude", "open-router", "claude "] {
            assert_eq!(AccountKind::parse(bad), Err(AccountError::Kind), "{bad}");
        }
    }

    #[test]
    fn new_accounts_are_claude_accounts_and_keep_their_kind() {
        let original = account();
        assert_eq!(original.kind(), AccountKind::Claude);
        let changed = original
            .with_token_ref(Some(String::from("t")), Timestamp::from_millis(6))
            .unwrap();
        assert_eq!(changed.kind(), AccountKind::Claude);
    }

    #[test]
    fn an_account_of_another_kind_keeps_it_through_every_change() {
        let codex = account().of_kind(AccountKind::Codex);
        assert_eq!(codex.kind(), AccountKind::Codex);
        let changed = codex
            .changed(
                AccountChanges {
                    enabled: Some(false),
                    ..AccountChanges::default()
                },
                Timestamp::from_millis(6),
            )
            .unwrap();
        assert_eq!(changed.kind(), AccountKind::Codex);
        let sealed = codex
            .secret_changed(Timestamp::from_millis(7))
            .with_sealed_run_token(true);
        assert_eq!(sealed.kind(), AccountKind::Codex);
    }

    #[test]
    fn a_run_token_is_sealed_or_still_in_the_platform_store() {
        let plain = account();
        assert!(!plain.has_run_token());
        assert!(plain.clone().with_sealed_run_token(true).has_run_token());
        let legacy = plain
            .with_token_ref(Some(String::from("t")), Timestamp::from_millis(6))
            .unwrap();
        assert!(legacy.has_run_token());
        assert!(
            !legacy
                .with_token_ref(None, Timestamp::from_millis(7))
                .unwrap()
                .has_run_token()
        );
    }

    #[test]
    fn slugs_follow_the_legacy_pattern() {
        for good in ["default", "pro-1", "a", "0x"] {
            assert_eq!(AccountSlug::parse(good).unwrap().as_str(), good);
        }
        for bad in ["", "-start", "Boese", "a b", "a_b", &"a".repeat(41)] {
            assert_eq!(AccountSlug::parse(bad), Err(AccountError::Slug), "{bad}");
        }
        assert!(AccountSlug::parse(&"a".repeat(40)).is_ok());
    }

    #[test]
    fn slugs_come_from_names() {
        assert_eq!(
            AccountSlug::from_name("Max (private)").as_str(),
            "max-private"
        );
        assert_eq!(AccountSlug::from_name("Gr\u{fc}n").as_str(), "gruen");
        assert_eq!(AccountSlug::from_name("!!!").as_str(), "account");
        assert_eq!(
            AccountSlug::from_name(&"word ".repeat(20)).as_str().len(),
            39
        );
    }

    #[test]
    fn taken_slugs_get_a_number() {
        let base = AccountSlug::parse("max").unwrap();
        assert_eq!(base.unique(|_| false).as_str(), "max");
        let taken = ["max", "max-2"];
        assert_eq!(base.unique(|slug| taken.contains(&slug)).as_str(), "max-3");
        let long = AccountSlug::parse(&"a".repeat(40)).unwrap();
        let fitted = long.unique(|slug| slug.len() == 40);
        assert_eq!(fitted.as_str().len(), 38);
        assert!(fitted.as_str().ends_with("-2"));
    }

    #[test]
    fn names_and_folders_are_trimmed_and_bounded() {
        assert_eq!(AccountName::parse(" Max ").unwrap().as_str(), "Max");
        assert_eq!(
            AccountName::parse(" "),
            Err(AccountError::Name(TextError::Empty))
        );
        assert!(AccountName::parse(&"x".repeat(60)).is_ok());
        assert_eq!(
            AccountName::parse(&"x".repeat(61)),
            Err(AccountError::Name(TextError::TooLong(60)))
        );
        assert_eq!(ConfigDir::parse(" ~/a ").unwrap().as_str(), "~/a");
        assert_eq!(
            ConfigDir::parse(""),
            Err(AccountError::ConfigDir(TextError::Empty))
        );
    }

    #[test]
    fn limits_are_whole_percentages() {
        assert_eq!(Limit::parse(1, "week").unwrap().percent(), 1);
        assert_eq!(Limit::parse(100, "week").unwrap().percent(), 100);
        for bad in [0, 101, -5, 256, i64::MAX] {
            assert_eq!(Limit::parse(bad, "week"), Err(AccountError::Limit("week")));
        }
    }

    #[test]
    fn tokens_look_like_claude_run_tokens() {
        let token = RunToken::parse("  sk-ant-oat01-abc\n").unwrap();
        assert_eq!(token.expose(), "sk-ant-oat01-abc");
        for bad in [
            "",
            "sk-ant-api03-key",
            "sk-ant-oat01 abc",
            "sk-ant-oat",
            "oat",
        ] {
            assert_eq!(RunToken::parse(bad), Err(AccountError::Token), "{bad}");
        }
    }

    #[test]
    fn tokens_never_show_in_debug_output() {
        let token = RunToken::parse("sk-ant-oat01-secret").unwrap();
        assert_eq!(format!("{token:?}"), "RunToken(..)");
    }

    #[test]
    fn new_accounts_start_enabled_without_limits() {
        let account = account();
        assert!(account.enabled());
        assert!(!account.fallback());
        assert_eq!(account.limit_week(), None);
        assert_eq!(account.version(), Version::INITIAL);
        assert!(!account.is_default());
    }

    #[test]
    fn changes_bump_version_and_time() {
        let original = account();
        let changed = original
            .changed(
                AccountChanges {
                    enabled: Some(false),
                    limit_week: Some(Some(Limit::parse(80, "week").unwrap())),
                    ..AccountChanges::default()
                },
                Timestamp::from_millis(9),
            )
            .unwrap();
        assert!(!changed.enabled());
        assert_eq!(changed.limit_week().map(Limit::percent), Some(80));
        assert_eq!(changed.version(), original.version().next());
        assert_eq!(changed.updated_at(), Timestamp::from_millis(9));
        assert_eq!(changed.created_at(), original.created_at());
    }

    #[test]
    fn removing_a_limit_is_a_change() {
        let limited = account()
            .changed(
                AccountChanges {
                    limit_five_hour: Some(Some(Limit::parse(50, "5 hours").unwrap())),
                    ..AccountChanges::default()
                },
                Timestamp::from_millis(6),
            )
            .unwrap();
        let cleared = limited
            .changed(
                AccountChanges {
                    limit_five_hour: Some(None),
                    ..AccountChanges::default()
                },
                Timestamp::from_millis(7),
            )
            .unwrap();
        assert_eq!(cleared.limit_five_hour(), None);
    }

    #[test]
    fn unchanged_values_change_nothing() {
        let original = account();
        let same = AccountChanges {
            name: Some(AccountName::parse("Max").unwrap()),
            enabled: Some(true),
            fallback: Some(false),
            limit_five_hour: Some(None),
            limit_week: None,
        };
        assert_eq!(original.changed(same, Timestamp::from_millis(9)), None);
    }

    #[test]
    fn the_clock_never_moves_updated_at_backwards() {
        let changed = account()
            .changed(
                AccountChanges {
                    fallback: Some(true),
                    ..AccountChanges::default()
                },
                Timestamp::from_millis(1),
            )
            .unwrap();
        assert_eq!(changed.updated_at(), Timestamp::from_millis(5));
    }

    #[test]
    fn a_secret_change_moves_version_and_time_but_never_the_clock_back() {
        let original = account();
        let later = original.secret_changed(Timestamp::from_millis(9));
        assert_eq!(later.version(), original.version().next());
        assert_eq!(later.updated_at(), Timestamp::from_millis(9));
        let earlier = original.secret_changed(Timestamp::from_millis(1));
        assert_eq!(earlier.version(), original.version().next());
        assert_eq!(earlier.updated_at(), original.updated_at());
        assert_eq!(later.created_at(), original.created_at());
        assert_eq!(later.token_ref(), original.token_ref());
    }

    #[test]
    fn token_references_are_set_and_cleared() {
        let original = account();
        let set = original
            .with_token_ref(
                Some(String::from("account-token/1")),
                Timestamp::from_millis(6),
            )
            .unwrap();
        assert_eq!(set.token_ref(), Some("account-token/1"));
        assert_eq!(set.version(), original.version().next());
        assert_eq!(
            set.with_token_ref(
                Some(String::from("account-token/1")),
                Timestamp::from_millis(7)
            ),
            None
        );
        let cleared = set.with_token_ref(None, Timestamp::from_millis(8)).unwrap();
        assert_eq!(cleared.token_ref(), None);
    }
}
