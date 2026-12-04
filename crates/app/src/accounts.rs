//! Claude accounts runs are spread over, each with its own Claude folder and run token.

use std::collections::HashMap;
use std::fmt::Display;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Account, AccountChanges, AccountError, AccountKind, AccountName, AccountSlug, ConfigDir, Id,
    Limit, RunToken, Timestamp, Version,
};
use parking_lot::Mutex;
use zeroize::Zeroizing;

use crate::auth::CommandRefusal;
use crate::repositories::refusal_on;
use crate::secrets::repository::SecretWrite;
use crate::secrets::service::{SecretVault, VaultStatus, vault_changed};
use crate::secrets::vault::SecretPurpose;
use crate::secrets::{SecretStore, SecretValue};
use crate::usage::LoginRenewal;
use crate::{AppError, Change, ChangeSignal, Clock, IdGenerator};

#[async_trait]
pub trait AccountRepository: Send + Sync {
    /// Fails with [`slug_taken`] when another account uses the slug.
    async fn insert(&self, account: &Account) -> Result<Change, AppError>;
    /// In `position` order, the default account first.
    async fn list(&self) -> Result<Vec<Account>, AppError>;
    async fn get(&self, id: Id<Account>) -> Result<Option<Account>, AppError>;
    /// Stores `account` if the stored row still has version `expected`.
    async fn update(&self, account: &Account, expected: Version) -> Result<Change, AppError>;
    /// The change may be the dispatcher config change when the account was named there.
    async fn delete(
        &self,
        id: Id<Account>,
        expected: Version,
        at: Timestamp,
    ) -> Result<Change, AppError>;
}

/// Claude's folders on the machine the daemon runs on.
#[async_trait]
pub trait AccountFolders: Send + Sync {
    /// Folder where new accounts get their own subfolders.
    fn root(&self) -> String;
    /// Creates the folder of a new account below [`root`](Self::root).
    async fn create(&self, slug: &AccountSlug) -> Result<ConfigDir, AppError>;
    /// Refuses a typed folder not absolute or not existing.
    async fn check(&self, dir: &ConfigDir) -> Result<(), AppError>;
    /// Comparable spelling of a typed folder; equal keys mean the same folder.
    fn key(&self, dir: &ConfigDir) -> String;
    /// Comparable spelling of the folder a new account with this slug would get.
    fn slug_key(&self, slug: &AccountSlug) -> String;
    /// Whether the folder lies below [`root`](Self::root); only then may it be deleted.
    fn owns(&self, dir: &ConfigDir) -> bool;
    /// Deletes the folder with everything in it.
    async fn remove(&self, dir: &ConfigDir) -> Result<(), AppError>;
}

/// Something ending before an account is removed, such as its running login.
#[async_trait]
pub trait RemovalHook: Send + Sync {
    /// Called once every check passed, with the account's lock held.
    async fn removing(&self, account: &Account);
}

/// A removal with nothing to end first.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHook;

#[async_trait]
impl RemovalHook for NoHook {
    async fn removing(&self, _account: &Account) {}
}

fn invalid(error: &AccountError) -> AppError {
    match error {
        AccountError::Slug | AccountError::Limit(_) | AccountError::Kind => {
            AppError::invalid("account-invalid", error.to_string())
        }
        AccountError::Name(text) | AccountError::ConfigDir(text) => {
            AppError::text(*text, "account-invalid", error.to_string())
        }
        AccountError::Token => AppError::invalid("run-token-invalid", error.to_string()),
    }
}

#[must_use]
pub fn not_found(id: impl Display) -> AppError {
    AppError::not_found("account-not-found", format!("account {id} does not exist"))
}

#[must_use]
pub fn slug_taken(slug: &AccountSlug) -> AppError {
    AppError::conflict(
        "account-exists",
        format!("another account already uses the id {slug}"),
    )
}

#[must_use]
pub fn default_stays() -> AppError {
    AppError::invalid(
        "account-invalid",
        "the default account can only be disabled, not removed",
    )
}

fn purpose_unsupported(purpose: SecretPurpose) -> AppError {
    AppError::invalid(
        "secret-purpose-invalid",
        format!("accounts take no {} yet", purpose.as_str()),
    )
}

fn kind_without(kind: AccountKind, purpose: SecretPurpose) -> AppError {
    AppError::invalid(
        "secret-purpose-invalid",
        format!("a {} account has no {}", kind.as_str(), purpose.as_str()),
    )
}

#[must_use]
pub fn dir_taken(dir: &ConfigDir, other: &AccountSlug) -> AppError {
    AppError::conflict(
        "account-dir-taken",
        format!(
            "the folder {} already belongs to account {other}",
            dir.as_str()
        ),
    )
}

#[must_use]
pub fn dir_not_owned(dir: &ConfigDir, root: &str) -> AppError {
    AppError::invalid(
        "account-invalid",
        format!(
            "the folder {} is not below {root}, delete it yourself",
            dir.as_str()
        ),
    )
}

#[must_use]
pub fn folder_relative(dir: &ConfigDir) -> AppError {
    AppError::invalid(
        "account-invalid",
        format!(
            "the folder {} must be an absolute path or start with ~",
            dir.as_str()
        ),
    )
}

#[must_use]
pub fn folder_missing(dir: &ConfigDir) -> AppError {
    AppError::invalid(
        "account-invalid",
        format!("the folder {} does not exist", dir.as_str()),
    )
}

#[must_use]
pub fn unavailable(slug: &AccountSlug, reason: &str) -> AppError {
    AppError::conflict(
        "account-unavailable",
        format!("account {slug} cannot be used: {reason}"),
    )
}

/// A change as a client sends it, before the values are checked.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountPatch {
    pub name: Option<String>,
    pub enabled: Option<bool>,
    pub fallback: Option<bool>,
    #[allow(
        clippy::option_option,
        reason = "missing keeps the limit, none removes it"
    )]
    pub limit_five_hour: Option<Option<i64>>,
    #[allow(
        clippy::option_option,
        reason = "missing keeps the limit, none removes it"
    )]
    pub limit_week: Option<Option<i64>>,
}

impl AccountPatch {
    fn checked(self) -> Result<AccountChanges, AppError> {
        let limit = |value: Option<Option<i64>>, window| {
            value
                .map(|value| {
                    value
                        .map(|percent| Limit::parse(percent, window))
                        .transpose()
                })
                .transpose()
                .map_err(|error| invalid(&error))
        };
        Ok(AccountChanges {
            name: self
                .name
                .as_deref()
                .map(AccountName::parse)
                .transpose()
                .map_err(|error| invalid(&error))?,
            enabled: self.enabled,
            fallback: self.fallback,
            limit_five_hour: limit(self.limit_five_hour, "5 hours")?,
            limit_week: limit(self.limit_week, "the week")?,
        })
    }
}

pub struct AccountService {
    repository: Arc<dyn AccountRepository>,
    /// Only for run tokens kept here before the vault; they are read and cleaned up, never written.
    secrets: Arc<dyn SecretStore>,
    vault: Arc<SecretVault>,
    folders: Arc<dyn AccountFolders>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
    renewal: Option<Arc<dyn LoginRenewal>>,
    /// One lock per account; token and row changes of an account never interleave.
    locks: Mutex<HashMap<Id<Account>, Arc<tokio::sync::Mutex<()>>>>,
}

impl std::fmt::Debug for AccountService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountService").finish_non_exhaustive()
    }
}

/// Key of an account's run token in the platform secret store before the vault.
fn token_key(id: Id<Account>) -> String {
    format!("account-token/{id}")
}

/// Every key an old run token may sit under: the one by id, and the row's own reference.
pub(crate) fn legacy_refs(id: Id<Account>, account: &Account) -> Vec<String> {
    let key = token_key(id);
    match account.token_ref() {
        Some(reference) if reference != key => vec![key, reference.to_owned()],
        _ => vec![key],
    }
}

impl AccountService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn AccountRepository>,
        secrets: Arc<dyn SecretStore>,
        vault: Arc<SecretVault>,
        folders: Arc<dyn AccountFolders>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            secrets,
            vault,
            folders,
            clock,
            ids,
            signal,
            renewal: None,
            locks: Mutex::new(HashMap::new()),
        }
    }

    /// Lets removals wait for a login renewal of the folder and drop what it kept.
    #[must_use]
    pub fn with_renewal(mut self, renewal: Arc<dyn LoginRenewal>) -> Self {
        self.renewal = Some(renewal);
        self
    }

    /// Folder where new accounts get their own subfolders.
    #[must_use]
    pub fn accounts_dir(&self) -> String {
        self.folders.root()
    }

    pub async fn list(&self) -> Result<Vec<Account>, AppError> {
        self.repository.list().await
    }

    pub async fn get(&self, id: Id<Account>) -> Result<Account, AppError> {
        self.repository.get(id).await?.ok_or_else(|| not_found(id))
    }

    /// The account with this slug.
    pub async fn find(&self, slug: &str) -> Result<Account, AppError> {
        self.repository
            .list()
            .await?
            .into_iter()
            .find(|account| account.slug().as_str() == slug)
            .ok_or_else(|| not_found(slug))
    }

    /// Adds a Claude account, and `commands` guards a folder outside the accounts folder.
    pub async fn create(
        &self,
        name: &str,
        config_dir: Option<&str>,
        commands: Option<CommandRefusal>,
    ) -> Result<Account, AppError> {
        self.create_of_kind(name, config_dir, AccountKind::Claude, commands)
            .await
    }

    /// Like [`create`](Self::create) for an account of `kind`, which stays as it is.
    pub async fn create_of_kind(
        &self,
        name: &str,
        config_dir: Option<&str>,
        kind: AccountKind,
        commands: Option<CommandRefusal>,
    ) -> Result<Account, AppError> {
        let name = AccountName::parse(name).map_err(|error| invalid(&error))?;
        let given = config_dir
            .map(str::trim)
            .filter(|dir| !dir.is_empty())
            .map(ConfigDir::parse)
            .transpose()
            .map_err(|error| invalid(&error))?;
        let existing = self.repository.list().await?;
        if let Some(dir) = &given {
            if let Some(refusal) = commands
                && !self.folders.owns(dir)
            {
                return Err(refusal.error(&["configDir"]));
            }
            self.folders
                .check(dir)
                .await
                .map_err(|error| refusal_on(error, "configDir"))?;
            let key = self.folders.key(dir);
            let other = existing.iter().find(|account| {
                account
                    .config_dir()
                    .is_some_and(|other| self.folders.key(other) == key)
            });
            if let Some(other) = other {
                return Err(dir_taken(dir, other.slug()));
            }
        }
        let own_folder = given.is_none();
        let slug = AccountSlug::from_name(name.as_str()).unique(|slug| {
            existing
                .iter()
                .any(|account| account.slug().as_str() == slug)
                || (own_folder && self.folder_taken(slug, &existing))
        });
        let dir = match given {
            Some(dir) => dir,
            None => self.folders.create(&slug).await?,
        };
        let position = existing
            .iter()
            .map(Account::position)
            .max()
            .map_or(0, |last| last.saturating_add(1));
        let account = Account::new(
            self.ids.as_ref().next(),
            slug,
            name,
            dir,
            position,
            self.clock.now(),
        )
        .of_kind(kind);
        let change = self.repository.insert(&account).await?;
        self.signal.notify(&change);
        Ok(account)
    }

    /// Changes the account; a change altering nothing returns it as it is.
    pub async fn update(
        &self,
        id: Id<Account>,
        patch: AccountPatch,
        expected: Version,
    ) -> Result<Account, AppError> {
        let changes = patch.checked()?;
        let _guard = self.lock(id).await;
        let current = self.current(id, expected).await?;
        let Some(next) = current.changed(changes, self.clock.now()) else {
            return Ok(current);
        };
        let change = self.repository.update(&next, expected).await?;
        self.signal.notify(&change);
        Ok(next)
    }

    /// Removes an account and its token (`delete_dir`: its folder too); `commands` refuses first.
    pub async fn remove(
        &self,
        id: Id<Account>,
        expected: Version,
        delete_dir: bool,
        commands: Option<CommandRefusal>,
    ) -> Result<(), AppError> {
        self.remove_with(id, expected, delete_dir, commands, &NoHook)
            .await
    }

    /// Like [`remove`](Self::remove); `hook` runs after all refusals, before anything is deleted.
    pub async fn remove_with(
        &self,
        id: Id<Account>,
        expected: Version,
        delete_dir: bool,
        commands: Option<CommandRefusal>,
        hook: &dyn RemovalHook,
    ) -> Result<(), AppError> {
        if let Some(refusal) = commands {
            return Err(refusal.error(&["account"]));
        }
        let _guard = self.lock(id).await;
        let current = self.current(id, expected).await?;
        if current.is_default() {
            return Err(default_stays());
        }
        let folder = current.config_dir().filter(|_| delete_dir);
        if let Some(dir) = folder
            && !self.folders.owns(dir)
        {
            return Err(dir_not_owned(dir, &self.folders.root()));
        }
        hook.removing(&current).await;
        let _renewing = match &self.renewal {
            Some(renewal) => Some(renewal.hold(current.config_dir()).await),
            None => None,
        };
        // the folder goes first: if it cannot go, the account stays whole
        if let Some(dir) = folder
            && self.folders.remove(dir).await.is_err()
        {
            // a login renewal may have written a file meanwhile: once more
            self.folders.remove(dir).await?;
        }
        let change = self
            .repository
            .delete(id, expected, self.clock.now())
            .await?;
        self.signal.notify(&change);
        self.drop_legacy_token(&current).await;
        self.locks.lock().remove(&id);
        Ok(())
    }

    /// Stores the token of `claude setup-token`; `commands` refuses a writer that may not.
    pub async fn set_token(
        &self,
        id: Id<Account>,
        token: &str,
        expected: Version,
        commands: Option<CommandRefusal>,
    ) -> Result<Account, AppError> {
        self.set_secret(id, SecretPurpose::RunToken, token, expected, commands)
            .await
    }

    /// Forgets the token, as `set_token` guards; runs use the login in the folder again.
    pub async fn clear_token(
        &self,
        id: Id<Account>,
        expected: Version,
        commands: Option<CommandRefusal>,
    ) -> Result<Account, AppError> {
        self.clear_secret(id, SecretPurpose::RunToken, expected, commands)
            .await
    }

    /// Seals a secret of the account in the vault; the account row moves in the same transaction.
    pub async fn set_secret(
        &self,
        id: Id<Account>,
        purpose: SecretPurpose,
        value: &str,
        expected: Version,
        commands: Option<CommandRefusal>,
    ) -> Result<Account, AppError> {
        if let Some(refusal) = commands {
            return Err(refusal.error(&["token"]));
        }
        let plaintext = Zeroizing::new(match purpose {
            SecretPurpose::RunToken => RunToken::parse(value)
                .map_err(|error| invalid(&error))?
                .expose()
                .to_owned(),
            SecretPurpose::ApiKey | SecretPurpose::OauthCredentials => {
                return Err(purpose_unsupported(purpose));
            }
        });
        let _guard = self.lock(id).await;
        let current = self.current(id, expected).await?;
        if current.kind() != AccountKind::Claude {
            return Err(kind_without(current.kind(), purpose));
        }
        let next = current
            .secret_changed(self.clock.now())
            .with_sealed_run_token(true)
            .without_token_ref();
        match self
            .vault
            .put(&next, purpose, plaintext.as_bytes(), expected)
            .await?
        {
            SecretWrite::Applied(change) => {
                self.signal.notify(&change);
                self.drop_legacy_token(&current).await;
                Ok(next)
            }
            SecretWrite::Stale | SecretWrite::Absent => {
                Err(AppError::version_conflict("account", id))
            }
            SecretWrite::NoAccount => Err(not_found(id)),
            SecretWrite::VaultChanged => Err(vault_changed()),
        }
    }

    /// Removes a secret of the account, and with it a run token still in the platform store.
    pub async fn clear_secret(
        &self,
        id: Id<Account>,
        purpose: SecretPurpose,
        expected: Version,
        commands: Option<CommandRefusal>,
    ) -> Result<Account, AppError> {
        if let Some(refusal) = commands {
            return Err(refusal.error(&["token"]));
        }
        if purpose != SecretPurpose::RunToken {
            return Err(purpose_unsupported(purpose));
        }
        let _guard = self.lock(id).await;
        let current = self.current(id, expected).await?;
        let next = current
            .secret_changed(self.clock.now())
            .with_sealed_run_token(false)
            .without_token_ref();
        let account = if self.vault.has(id, purpose).await? {
            match self.vault.delete(&next, purpose, expected).await? {
                SecretWrite::Applied(change) => {
                    self.signal.notify(&change);
                    next
                }
                SecretWrite::Stale | SecretWrite::Absent => {
                    return Err(AppError::version_conflict("account", id));
                }
                SecretWrite::NoAccount => return Err(not_found(id)),
                SecretWrite::VaultChanged => return Err(vault_changed()),
            }
        } else if current.token_ref().is_some() {
            let change = self.repository.update(&next, expected).await?;
            self.signal.notify(&change);
            next
        } else {
            current.clone()
        };
        self.drop_legacy_token(&current).await;
        Ok(account)
    }

    /// How far the vault is, found by reading the database and the key store; creates nothing.
    pub async fn secrets_status(&self) -> VaultStatus {
        self.vault.status().await
    }

    /// What the last use of the vault found; none before the first. Does no I/O.
    #[must_use]
    pub fn secrets_last_known(&self) -> Option<VaultStatus> {
        self.vault.last_known()
    }

    /// Name of the place the data key is kept in.
    #[must_use]
    pub fn secrets_backend(&self) -> &'static str {
        self.vault.backend()
    }

    /// Deletes every secret and starts a new vault with a new key; returns the holders moved.
    pub async fn reset_secrets(&self, commands: Option<CommandRefusal>) -> Result<usize, AppError> {
        if let Some(refusal) = commands {
            return Err(refusal.error(&["secrets"]));
        }
        let now = self.clock.now();
        let mut holders = Vec::new();
        for id in self.vault.holders().await? {
            match self.get(id).await {
                Ok(account) => {
                    let expected = account.version();
                    let next = account.secret_changed(now).with_sealed_run_token(false);
                    holders.push((next, expected));
                }
                Err(error) if error.kind() == crate::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        let Some(changes) = self.vault.reset(&holders).await? else {
            return Err(AppError::conflict(
                "secret-reset-conflict",
                "an account changed while the secrets were reset; try again",
            ));
        };
        for change in &changes {
            self.signal.notify(change);
        }
        Ok(holders.len())
    }

    /// The token runs start with, from the vault or else the platform store; none without one.
    pub async fn run_token(&self, id: Id<Account>) -> Result<Option<SecretValue>, AppError> {
        let account = self.get(id).await?;
        if !account.enabled() {
            return Err(unavailable(account.slug(), "it is disabled"));
        }
        if let Some(token) = self.vault.reveal(&account, SecretPurpose::RunToken).await? {
            let text = std::str::from_utf8(token.expose()).map_err(AppError::internal)?;
            return Ok(Some(SecretValue::new(text)));
        }
        let Some(reference) = account.token_ref() else {
            return Ok(None);
        };
        match self.secrets.get(reference).await? {
            Some(token) => Ok(Some(token)),
            None => Err(unavailable(
                account.slug(),
                "its token is missing from the secret store",
            )),
        }
    }

    /// Deletes a run token left in the platform store; a failure leaves only the stale entry.
    async fn drop_legacy_token(&self, account: &Account) {
        for reference in legacy_refs(account.id(), account) {
            if let Err(error) = self.secrets.delete(&reference).await {
                tracing::warn!(account = %account.slug(), code = error.code(), "token left in the secret store");
            }
        }
    }

    async fn lock(&self, id: Id<Account>) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = Arc::clone(self.locks.lock().entry(id).or_default());
        lock.lock_owned().await
    }

    /// Whether the folder of a new account named `slug` is one an account already uses.
    fn folder_taken(&self, slug: &str, existing: &[Account]) -> bool {
        let Ok(slug) = AccountSlug::parse(slug) else {
            return false;
        };
        let key = self.folders.slug_key(&slug);
        existing
            .iter()
            .filter_map(Account::config_dir)
            .any(|dir| self.folders.key(dir) == key)
    }

    async fn current(&self, id: Id<Account>, expected: Version) -> Result<Account, AppError> {
        let current = match self.get(id).await {
            Ok(current) => current,
            Err(error) => {
                if error.kind() == crate::ErrorKind::NotFound {
                    self.locks.lock().remove(&id);
                }
                return Err(error);
            }
        };
        if current.version() == expected {
            Ok(current)
        } else {
            Err(AppError::version_conflict("account", id))
        }
    }
}

#[cfg(test)]
mod tests {
    use nullradix_domain::TextError;

    use super::*;

    #[test]
    fn maps_validation_errors_to_stable_codes() {
        assert_eq!(invalid(&AccountError::Slug).code(), "account-invalid");
        assert_eq!(
            invalid(&AccountError::Name(TextError::Empty)).code(),
            "account-invalid"
        );
        assert_eq!(
            invalid(&AccountError::Name(TextError::TooLong(60))).code(),
            "value-too-long"
        );
        assert_eq!(
            invalid(&AccountError::ConfigDir(TextError::Empty)).code(),
            "account-invalid"
        );
        assert_eq!(
            invalid(&AccountError::Limit("week")).code(),
            "account-invalid"
        );
        assert_eq!(invalid(&AccountError::Token).code(), "run-token-invalid");
    }

    #[test]
    fn refusals_have_stable_codes_and_kinds() {
        let slug = AccountSlug::parse("max").unwrap();
        let dir = ConfigDir::parse("/a").unwrap();
        let cases = [
            (
                not_found("max"),
                "account-not-found",
                crate::ErrorKind::NotFound,
            ),
            (
                slug_taken(&slug),
                "account-exists",
                crate::ErrorKind::Conflict,
            ),
            (
                default_stays(),
                "account-invalid",
                crate::ErrorKind::Invalid,
            ),
            (
                dir_taken(&dir, &slug),
                "account-dir-taken",
                crate::ErrorKind::Conflict,
            ),
            (
                dir_not_owned(&dir, "/root"),
                "account-invalid",
                crate::ErrorKind::Invalid,
            ),
            (
                unavailable(&slug, "off"),
                "account-unavailable",
                crate::ErrorKind::Conflict,
            ),
        ];
        for (error, code, kind) in cases {
            assert_eq!((error.code(), error.kind()), (code, kind));
        }
    }

    #[test]
    fn patches_are_checked_before_anything_changes() {
        let patch = AccountPatch {
            limit_week: Some(Some(101)),
            ..AccountPatch::default()
        };
        assert_eq!(patch.checked().unwrap_err().code(), "account-invalid");
        let patch = AccountPatch {
            name: Some(String::from(" ")),
            ..AccountPatch::default()
        };
        assert_eq!(patch.checked().unwrap_err().code(), "account-invalid");
        let patch = AccountPatch {
            limit_five_hour: Some(None),
            limit_week: Some(Some(80)),
            ..AccountPatch::default()
        };
        let changes = patch.checked().unwrap();
        assert_eq!(changes.limit_five_hour, Some(None));
        assert_eq!(changes.limit_week.flatten().map(Limit::percent), Some(80));
    }

    #[test]
    fn token_keys_are_built_from_the_account_id() {
        let id = Id::from_uuid(uuid::Uuid::from_u128(7));
        assert_eq!(token_key(id), format!("account-token/{id}"));
    }
}
