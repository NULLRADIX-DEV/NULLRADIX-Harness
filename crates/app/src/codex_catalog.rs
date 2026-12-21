//! The Codex models of every Codex account, merged from the model lists in their homes.

use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::{AccountKind, CodexModel, ConfigDir, Timestamp};
use parking_lot::Mutex;

use crate::accounts::AccountRepository;
use crate::usage::{CodexAccounts, CodexCatalogRead};
use crate::{AppError, Clock};

/// How long a merged list stays current.
pub const CATALOG_TTL: Duration = Duration::from_mins(10);

/// The Codex accounts a list was read for, and the list.
struct Cached {
    homes: Vec<String>,
    at: Timestamp,
    models: Vec<CodexModel>,
}

pub struct CodexCatalog {
    accounts: Arc<dyn AccountRepository>,
    codex: Arc<dyn CodexAccounts>,
    clock: Arc<dyn Clock>,
    cached: Mutex<Option<Cached>>,
}

impl std::fmt::Debug for CodexCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexCatalog").finish_non_exhaustive()
    }
}

/// The lists newest first, a model once; the first list to name a slug wins.
fn merge(mut reads: Vec<CodexCatalogRead>) -> Vec<CodexModel> {
    reads.sort_by_key(|read| std::cmp::Reverse(read.fetched_at));
    let mut merged: Vec<CodexModel> = Vec::new();
    for model in reads.into_iter().flat_map(|read| read.models) {
        if !merged.iter().any(|known| known.slug == model.slug) {
            merged.push(model);
        }
    }
    merged
}

impl CodexCatalog {
    #[must_use]
    pub fn new(
        accounts: Arc<dyn AccountRepository>,
        codex: Arc<dyn CodexAccounts>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            accounts,
            codex,
            clock,
            cached: Mutex::new(None),
        }
    }

    /// The models of all Codex accounts; empty without an account or a model list.
    pub async fn models(&self) -> Result<Vec<CodexModel>, AppError> {
        let accounts: Vec<_> = self
            .accounts
            .list()
            .await?
            .into_iter()
            .filter(|account| account.kind() == AccountKind::Codex)
            .collect();
        let mut homes: Vec<String> = accounts
            .iter()
            .map(|account| {
                format!(
                    "{}:{}",
                    account.id().as_uuid(),
                    account.config_dir().map_or("", ConfigDir::as_str)
                )
            })
            .collect();
        homes.sort_unstable();
        let now = self.clock.now();
        if let Some(cached) = &*self.cached.lock()
            && cached.homes == homes
            && now.saturating_since(cached.at) < CATALOG_TTL
        {
            return Ok(cached.models.clone());
        }
        let mut reads = Vec::new();
        for account in &accounts {
            if let Some(read) = self.codex.models(account.config_dir()).await {
                reads.push(read);
            }
        }
        let models = merge(reads);
        *self.cached.lock() = Some(Cached {
            homes,
            at: now,
            models: models.clone(),
        });
        Ok(models)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use async_trait::async_trait;
    use nullradix_domain::{Account, AccountName, AccountSlug, ConfigDir, Id, Version};

    use super::*;
    use crate::Change;
    use crate::usage::{CodexLoginRead, CodexUsage};

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_millis(millis)
    }

    fn model(slug: &str, name: &str) -> CodexModel {
        CodexModel {
            slug: slug.to_owned(),
            name: name.to_owned(),
            efforts: vec![String::from("low")],
            default_effort: None,
        }
    }

    fn read(fetched_at: i64, models: &[(&str, &str)]) -> CodexCatalogRead {
        CodexCatalogRead {
            models: models
                .iter()
                .map(|(slug, name)| model(slug, name))
                .collect(),
            fetched_at: Some(at(fetched_at)),
        }
    }

    fn account(number: u128, kind: AccountKind) -> Account {
        Account::new(
            Id::from_uuid(uuid::Uuid::from_u128(number)),
            AccountSlug::parse(&format!("acc-{number}")).unwrap(),
            AccountName::parse("Account").unwrap(),
            ConfigDir::parse(&format!("/homes/{number}")).unwrap(),
            1,
            at(0),
        )
        .of_kind(kind)
    }

    struct Accounts(Mutex<Vec<Account>>);

    #[async_trait]
    impl AccountRepository for Accounts {
        async fn insert(&self, _account: &Account) -> Result<Change, AppError> {
            unreachable!()
        }

        async fn list(&self) -> Result<Vec<Account>, AppError> {
            Ok(self.0.lock().clone())
        }

        async fn get(&self, _id: Id<Account>) -> Result<Option<Account>, AppError> {
            unreachable!()
        }

        async fn update(&self, _account: &Account, _expected: Version) -> Result<Change, AppError> {
            unreachable!()
        }

        async fn delete(
            &self,
            _id: Id<Account>,
            _expected: Version,
            _at: Timestamp,
        ) -> Result<Change, AppError> {
            unreachable!()
        }
    }

    /// Model lists by home folder; counts how often each one was read.
    struct Homes {
        lists: HashMap<String, CodexCatalogRead>,
        reads: Mutex<u32>,
    }

    #[async_trait]
    impl CodexAccounts for Homes {
        async fn login(&self, _dir: Option<&ConfigDir>) -> CodexLoginRead {
            unreachable!()
        }

        async fn limits(&self, _dir: Option<&ConfigDir>) -> Option<CodexUsage> {
            unreachable!()
        }

        async fn models(&self, dir: Option<&ConfigDir>) -> Option<CodexCatalogRead> {
            *self.reads.lock() += 1;
            self.lists.get(dir?.as_str()).cloned()
        }

        fn folder(&self, _dir: Option<&ConfigDir>) -> String {
            unreachable!()
        }

        async fn ensure_rules(
            &self,
            _dir: Option<&ConfigDir>,
            _content: &str,
        ) -> Result<(), String> {
            unreachable!()
        }
    }

    struct Now(Mutex<Timestamp>);

    impl Clock for Now {
        fn now(&self) -> Timestamp {
            *self.0.lock()
        }
    }

    struct Rig {
        catalog: CodexCatalog,
        accounts: Arc<Accounts>,
        homes: Arc<Homes>,
        now: Arc<Now>,
    }

    fn rig(accounts: Vec<Account>, lists: &[(&str, CodexCatalogRead)]) -> Rig {
        let accounts = Arc::new(Accounts(Mutex::new(accounts)));
        let homes = Arc::new(Homes {
            lists: lists
                .iter()
                .map(|(dir, read)| ((*dir).to_owned(), read.clone()))
                .collect(),
            reads: Mutex::new(0),
        });
        let now = Arc::new(Now(Mutex::new(at(1_000_000))));
        Rig {
            catalog: CodexCatalog::new(accounts.clone(), homes.clone(), now.clone()),
            accounts,
            homes,
            now,
        }
    }

    fn slugs(models: &[CodexModel]) -> Vec<&str> {
        models.iter().map(|model| model.slug.as_str()).collect()
    }

    #[tokio::test]
    async fn the_lists_of_two_homes_are_merged_and_the_newer_one_wins_for_a_shared_slug() {
        let rig = rig(
            vec![
                account(1, AccountKind::Codex),
                account(2, AccountKind::Codex),
            ],
            &[
                (
                    "/homes/1",
                    read(100, &[("gpt-a", "old a"), ("gpt-b", "old b")]),
                ),
                ("/homes/2", read(200, &[("gpt-c", "c"), ("gpt-b", "new b")])),
            ],
        );
        let models = rig.catalog.models().await.unwrap();
        assert_eq!(slugs(&models), ["gpt-c", "gpt-b", "gpt-a"]);
        assert_eq!(models[1].name, "new b");
    }

    #[tokio::test]
    async fn a_list_without_a_time_counts_as_the_oldest() {
        let mut undated = read(0, &[("gpt-a", "undated")]);
        undated.fetched_at = None;
        let rig = rig(
            vec![
                account(1, AccountKind::Codex),
                account(2, AccountKind::Codex),
            ],
            &[
                ("/homes/1", undated),
                ("/homes/2", read(5, &[("gpt-a", "dated")])),
            ],
        );
        assert_eq!(rig.catalog.models().await.unwrap()[0].name, "dated");
    }

    #[tokio::test]
    async fn without_a_codex_account_or_a_list_the_catalog_is_empty() {
        let none = rig(vec![account(1, AccountKind::Claude)], &[]);
        assert_eq!(
            none.catalog.models().await.unwrap(),
            Vec::<CodexModel>::new()
        );
        assert_eq!(*none.homes.reads.lock(), 0);
        let no_file = rig(vec![account(2, AccountKind::Codex)], &[]);
        assert_eq!(
            no_file.catalog.models().await.unwrap(),
            Vec::<CodexModel>::new()
        );
    }

    #[tokio::test]
    async fn the_catalog_is_reused_for_ten_minutes_and_read_again_after() {
        let rig = rig(
            vec![account(1, AccountKind::Codex)],
            &[("/homes/1", read(100, &[("gpt-a", "a")]))],
        );
        rig.catalog.models().await.unwrap();
        *rig.now.0.lock() = at(1_000_000 + 599_000);
        rig.catalog.models().await.unwrap();
        assert_eq!(*rig.homes.reads.lock(), 1);
        *rig.now.0.lock() = at(1_000_000 + 600_000);
        rig.catalog.models().await.unwrap();
        assert_eq!(*rig.homes.reads.lock(), 2);
    }

    #[tokio::test]
    async fn the_catalog_is_read_again_when_the_set_of_codex_accounts_changes() {
        let rig = rig(
            vec![account(1, AccountKind::Codex)],
            &[
                ("/homes/1", read(100, &[("gpt-a", "a")])),
                ("/homes/2", read(200, &[("gpt-b", "b")])),
            ],
        );
        assert_eq!(slugs(&rig.catalog.models().await.unwrap()), ["gpt-a"]);
        // a Claude account does not change the set
        rig.accounts.0.lock().push(account(3, AccountKind::Claude));
        rig.catalog.models().await.unwrap();
        assert_eq!(*rig.homes.reads.lock(), 1);
        rig.accounts.0.lock().push(account(2, AccountKind::Codex));
        assert_eq!(
            slugs(&rig.catalog.models().await.unwrap()),
            ["gpt-b", "gpt-a"]
        );
        assert_eq!(*rig.homes.reads.lock(), 3);
    }
}
