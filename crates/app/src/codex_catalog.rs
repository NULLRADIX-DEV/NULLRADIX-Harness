//! The Codex models of every Codex account, merged from the model lists in their homes.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use nullradix_domain::{
    AccountKind, AgentKind, CodexModel, ConfigDir, Timestamp, agent_model_problem,
};
use parking_lot::Mutex;

use crate::accounts::AccountRepository;
use crate::usage::{CodexAccounts, CodexCatalogRead};
use crate::{AppError, Clock};

/// How long a merged list stays current.
pub const CATALOG_TTL: Duration = Duration::from_mins(10);
/// How long it stays current when the list of an account could not be read.
pub const RETRY_TTL: Duration = Duration::from_secs(15);

/// The Codex accounts a list was read for, and the list.
struct Cached {
    homes: Vec<String>,
    at: Timestamp,
    ttl: Duration,
    models: Vec<CodexModel>,
}

impl Cached {
    /// A clock set back ends it too, as its age is then unknown.
    fn current(&self, homes: &[String], now: Timestamp) -> bool {
        self.homes == homes && now >= self.at && now.saturating_since(self.at) < self.ttl
    }
}

#[derive(Default)]
struct State {
    cached: Option<Cached>,
    /// The last list read of each account, by id and folder.
    reads: HashMap<String, CodexCatalogRead>,
}

pub struct CodexCatalog {
    accounts: Arc<dyn AccountRepository>,
    codex: Arc<dyn CodexAccounts>,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
}

impl std::fmt::Debug for CodexCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodexCatalog").finish_non_exhaustive()
    }
}

/// The offered models of all lists, newest list first; the first list to offer a slug wins.
fn merge(mut reads: Vec<CodexCatalogRead>) -> Vec<CodexModel> {
    reads.sort_by_key(|read| std::cmp::Reverse(read.fetched_at));
    let mut seen: HashSet<String> = HashSet::new();
    reads
        .into_iter()
        .flat_map(|read| read.models)
        // before the merge, so a list that hides a model does not hide it for the others
        .filter(offered)
        .filter(|model| seen.insert(model.slug.clone()))
        .collect()
}

/// Whether a person may pick the model: Codex lists it and the dispatcher takes its name.
fn offered(model: &CodexModel) -> bool {
    model.listed && agent_model_problem(AgentKind::Codex, &model.slug, false).is_none()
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
            state: Mutex::default(),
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
            .map(|account| {
                let home = format!(
                    "{}:{}",
                    account.id().as_uuid(),
                    account.config_dir().map_or("", ConfigDir::as_str)
                );
                (home, account)
            })
            .collect();
        let mut homes: Vec<String> = accounts.iter().map(|(home, _)| home.clone()).collect();
        homes.sort_unstable();
        // the time after the lock, or the list of a parallel read looks like a clock set back
        if let Some(cached) = &self.state.lock().cached
            && cached.current(&homes, self.clock.now())
        {
            return Ok(cached.models.clone());
        }
        let mut fresh = Vec::new();
        for (home, account) in &accounts {
            fresh.push((home, self.codex.models(account.config_dir()).await));
        }
        let mut state = self.state.lock();
        let mut ttl = CATALOG_TTL;
        for (home, read) in fresh {
            match read {
                Some(read) => {
                    state.reads.insert(home.clone(), read);
                }
                // the last good list stays, and the account is tried again soon
                None => ttl = RETRY_TTL,
            }
        }
        state.reads.retain(|home, _| homes.contains(home));
        let kept = accounts
            .iter()
            .filter_map(|(home, _)| state.reads.get(home).cloned())
            .collect();
        let models = merge(kept);
        state.cached = Some(Cached {
            homes,
            // after the reads, so a slow home does not use up the pause
            at: self.clock.now(),
            ttl,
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
            listed: true,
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
        lists: Mutex<HashMap<String, CodexCatalogRead>>,
        reads: Mutex<u32>,
        /// Milliseconds one read takes on the clock of the rig.
        takes: Mutex<i64>,
        now: Arc<Now>,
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
            let mut now = self.now.0.lock();
            *now = at(now.as_millis() + *self.takes.lock());
            self.lists.lock().get(dir?.as_str()).cloned()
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
        let now = Arc::new(Now(Mutex::new(at(1_000_000))));
        let homes = Arc::new(Homes {
            lists: Mutex::new(
                lists
                    .iter()
                    .map(|(dir, read)| ((*dir).to_owned(), read.clone()))
                    .collect(),
            ),
            reads: Mutex::new(0),
            takes: Mutex::new(0),
            now: now.clone(),
        });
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

    #[tokio::test]
    async fn a_model_is_offered_when_any_account_lists_it() {
        let mut older = read(
            100,
            &[("gpt-a", "old a"), ("gpt-b", "old b"), ("gpt-c", "c")],
        );
        older.models[1].listed = false;
        older.models[2].listed = false;
        let mut newer = read(
            200,
            &[("gpt-a", "new a"), ("gpt-b", "new b"), ("gpt-c", "c")],
        );
        newer.models[0].listed = false;
        newer.models[2].listed = false;
        let rig = rig(
            vec![
                account(1, AccountKind::Codex),
                account(2, AccountKind::Codex),
            ],
            &[("/homes/1", older), ("/homes/2", newer)],
        );
        let models = rig.catalog.models().await.unwrap();
        let offered: Vec<_> = models
            .iter()
            .map(|model| (model.slug.as_str(), model.name.as_str()))
            .collect();
        assert_eq!(offered, [("gpt-b", "new b"), ("gpt-a", "old a")]);
    }

    #[tokio::test]
    async fn a_slug_the_dispatcher_refuses_is_not_offered() {
        let listed = [
            ("opus", "opus"),
            ("gpt a", "spaced"),
            ("GPT-6", "capitals"),
            ("gpt-ok", "ok"),
        ];
        let rig = rig(
            vec![account(1, AccountKind::Codex)],
            &[("/homes/1", read(100, &listed))],
        );
        assert_eq!(slugs(&rig.catalog.models().await.unwrap()), ["gpt-ok"]);
    }

    #[tokio::test]
    async fn a_list_that_could_not_be_read_is_tried_again_after_fifteen_seconds() {
        let rig = rig(vec![account(1, AccountKind::Codex)], &[]);
        assert_eq!(rig.catalog.models().await.unwrap(), Vec::new());
        rig.homes
            .lists
            .lock()
            .insert(String::from("/homes/1"), read(100, &[("gpt-a", "a")]));
        *rig.now.0.lock() = at(1_000_000 + 14_000);
        assert_eq!(rig.catalog.models().await.unwrap(), Vec::new());
        *rig.now.0.lock() = at(1_000_000 + 15_000);
        assert_eq!(slugs(&rig.catalog.models().await.unwrap()), ["gpt-a"]);
    }

    #[tokio::test]
    async fn the_pause_after_a_failed_read_starts_when_the_reads_are_done() {
        let rig = rig(vec![account(1, AccountKind::Codex)], &[]);
        *rig.homes.takes.lock() = 20_000;
        rig.catalog.models().await.unwrap();
        rig.catalog.models().await.unwrap();
        assert_eq!(*rig.homes.reads.lock(), 1);
    }

    /// A clock that, asked while the cache is free, lets a parallel read store its list just after.
    #[derive(Default)]
    struct Racing(std::sync::OnceLock<std::sync::Weak<CodexCatalog>>);

    impl Clock for Racing {
        fn now(&self) -> Timestamp {
            if let Some(catalog) = self.0.get().and_then(std::sync::Weak::upgrade)
                && let Some(mut state) = catalog.state.try_lock()
                && let Some(cached) = &mut state.cached
            {
                cached.at = at(1_000_001);
            }
            at(1_000_000)
        }
    }

    #[tokio::test]
    async fn a_list_a_parallel_read_just_stored_counts_as_current() {
        let rig = rig(
            vec![account(1, AccountKind::Codex)],
            &[("/homes/1", read(100, &[("gpt-a", "a")]))],
        );
        let clock = Arc::new(Racing::default());
        let catalog = Arc::new(CodexCatalog::new(
            rig.accounts.clone(),
            rig.homes.clone(),
            clock.clone(),
        ));
        clock.0.set(Arc::downgrade(&catalog)).unwrap();
        catalog.models().await.unwrap();
        catalog.models().await.unwrap();
        assert_eq!(*rig.homes.reads.lock(), 1);
    }

    #[tokio::test]
    async fn a_read_list_survives_a_later_read_that_fails() {
        let rig = rig(
            vec![account(1, AccountKind::Codex)],
            &[("/homes/1", read(100, &[("gpt-a", "a")]))],
        );
        rig.catalog.models().await.unwrap();
        rig.homes.lists.lock().clear();
        *rig.now.0.lock() = at(1_000_000 + 600_000);
        assert_eq!(slugs(&rig.catalog.models().await.unwrap()), ["gpt-a"]);
        assert_eq!(*rig.homes.reads.lock(), 2);
    }

    #[tokio::test]
    async fn the_list_of_a_removed_account_is_forgotten() {
        let rig = rig(
            vec![account(1, AccountKind::Codex)],
            &[("/homes/1", read(100, &[("gpt-a", "a")]))],
        );
        rig.catalog.models().await.unwrap();
        rig.accounts.0.lock().clear();
        assert_eq!(rig.catalog.models().await.unwrap(), Vec::new());
        rig.homes.lists.lock().clear();
        rig.accounts.0.lock().push(account(1, AccountKind::Codex));
        assert_eq!(rig.catalog.models().await.unwrap(), Vec::new());
    }

    #[tokio::test]
    async fn a_clock_set_back_reads_the_lists_again() {
        let rig = rig(
            vec![account(1, AccountKind::Codex)],
            &[("/homes/1", read(100, &[("gpt-a", "a")]))],
        );
        rig.catalog.models().await.unwrap();
        *rig.now.0.lock() = at(999_999);
        rig.catalog.models().await.unwrap();
        assert_eq!(*rig.homes.reads.lock(), 2);
    }
}
