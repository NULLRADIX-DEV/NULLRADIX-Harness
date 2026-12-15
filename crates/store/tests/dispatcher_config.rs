#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::sync::Arc;

use nullradix_app::accounts::AccountRepository;
use nullradix_app::dispatcher_config::{
    ConfigSave, DispatcherConfigRepository, DispatcherConfigService, SaveOutcome,
};
use nullradix_app::{
    AppError, ChangeFeed, ChangeOp, ChangeSignal, Entity, ErrorKind, SystemClock, UuidV7Generator,
};
use nullradix_domain::{
    Account, AccountName, AccountSlug, AgentKind, CodexSettings, ConfigDir, DispatcherConfig, Id,
    JoinWorktrees, Level, MergeStrategy, PromptKind, RuleCondition, Thinking, TimeWindow, Version,
    WorktreeSetupStep, default_template,
};
use nullradix_store::Store;
use uuid::Uuid;

struct Fixture {
    config: DispatcherConfigService,
    store: Arc<Store>,
    signal: ChangeSignal,
}

async fn fixture() -> Fixture {
    let store = Arc::new(Store::in_memory().await.unwrap());
    let signal = ChangeSignal::new();
    let config = DispatcherConfigService::new(
        store.clone(),
        store.clone(),
        Arc::new(SystemClock),
        Arc::new(UuidV7Generator),
        signal.clone(),
    );
    Fixture {
        config,
        store,
        signal,
    }
}

impl Fixture {
    async fn add_account(&self, slug: &str) {
        let account = Account::new(
            Id::from_uuid(Uuid::now_v7()),
            AccountSlug::parse(slug).unwrap(),
            AccountName::parse(slug).unwrap(),
            ConfigDir::from_stored(format!("/accounts/{slug}")),
            1,
            nullradix_app::Clock::now(&SystemClock),
        );
        self.store.insert(&account).await.unwrap();
    }

    async fn ops(&self) -> Vec<(Entity, ChangeOp)> {
        self.store
            .changes_since(0, 100)
            .await
            .unwrap()
            .into_iter()
            .map(|change| (change.entity, change.op))
            .collect()
    }

    async fn remove_account(&self, slug: &str) {
        let accounts = self.store.list().await.unwrap();
        let account = accounts
            .iter()
            .find(|account| account.slug().as_str() == slug)
            .unwrap();
        self.store
            .delete(
                account.id(),
                account.version(),
                nullradix_app::Clock::now(&SystemClock),
            )
            .await
            .unwrap();
    }

    async fn stored_hash(&self) -> String {
        self.store.load().await.unwrap().hash
    }

    async fn current(&self) -> DispatcherConfig {
        self.config.get().await.unwrap().config
    }
}

fn code(error: &AppError) -> (ErrorKind, &'static str) {
    (error.kind(), error.code())
}

fn fields(error: &AppError) -> Vec<String> {
    error
        .fields()
        .iter()
        .map(|issue| issue.field.clone())
        .collect()
}

#[tokio::test]
async fn a_fresh_store_holds_the_default_configuration() {
    let f = fixture().await;
    let view = f.config.get().await.unwrap();
    assert_eq!(
        view.config.clone().without_ids(),
        DispatcherConfig::default()
    );
    assert!(
        view.config
            .profiles
            .iter()
            .all(|profile| profile.id.is_some())
    );
    assert!(view.config.rules.iter().all(|rule| rule.id.is_some()));
    assert_eq!(view.version, Version::INITIAL);
    assert_eq!(view.hash, DispatcherConfig::default().fingerprint().hash);
    assert!(view.updated_at.as_millis() > 1_767_225_600_000);
}

#[tokio::test]
async fn reading_never_writes_and_the_startup_sync_keeps_the_default_as_a_version_once() {
    let f = fixture().await;
    assert_eq!(f.config.versions().await.unwrap(), vec![]);
    let first = f.config.get().await.unwrap();
    f.config.get().await.unwrap();
    assert_eq!(f.config.versions().await.unwrap(), vec![]);
    assert_eq!(f.ops().await, vec![]);
    assert_eq!(f.stored_hash().await, "");

    f.config.sync_hash().await.unwrap();
    f.config.sync_hash().await.unwrap();
    let versions = f.config.versions().await.unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].hash, first.hash);
    assert_eq!(
        versions[0].content,
        DispatcherConfig::default().fingerprint().content
    );
    assert_eq!(f.stored_hash().await, first.hash);
    assert_eq!(f.config.get().await.unwrap().version, Version::INITIAL);
    assert_eq!(f.ops().await, vec![]);
}

#[tokio::test]
async fn an_update_is_stored_versioned_announced_and_read_back() {
    let f = fixture().await;
    let head = f.signal.subscribe();
    let mut draft = f.current().await;
    draft.enabled = true;
    draft.wip = 3;
    draft.window = Some(TimeWindow {
        from: String::from("18:00"),
        to: String::from("07:00"),
    });
    draft.opt_in_label = None;
    draft.merge_strategy = MergeStrategy::Squash;
    draft.join_worktrees = JoinWorktrees::SameSpec;
    draft
        .claude
        .allowed_tools
        .push(String::from("Bash(cargo:*)"));
    draft.claude.extra_args = vec![String::from("--add-dir"), String::from("../x")];
    draft.claude.effort = Some(String::from("high"));
    draft.claude.git_bash_path = Some(String::from("C:/Git/bin/bash.exe"));
    draft.research.profile = Some(String::from("large"));
    draft.planning.profile = Some(String::from("small"));
    draft.autopilot.except_label = None;
    draft.account_strategy = nullradix_domain::AccountStrategy::Order;

    let saved = f
        .config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    assert_eq!(saved.version, Version::from_stored(2));
    assert_eq!(saved.config, f.current().await);
    let read = f.config.get().await.unwrap();
    assert_eq!(read.config.without_ids(), draft.clone().without_ids());
    assert_eq!(read.version, Version::from_stored(2));
    assert_eq!(read.hash, saved.hash);
    assert_eq!(
        f.ops().await,
        vec![(Entity::DispatcherConfig, ChangeOp::Update)]
    );
    assert!(head.has_changed().unwrap());
}

#[tokio::test]
async fn a_version_row_appears_only_when_the_effective_hash_changes() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.wip = 4;
    let view = f
        .config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    assert_eq!(f.config.versions().await.unwrap().len(), 1);
    assert_eq!(view.hash, DispatcherConfig::default().fingerprint().hash);

    draft.profiles[0].max_turns = 41;
    let view = f
        .config
        .update(draft.clone(), view.version, None)
        .await
        .unwrap();
    let versions = f.config.versions().await.unwrap();
    assert_eq!(versions.len(), 2);
    assert!(versions.iter().any(|version| version.hash == view.hash));

    draft.profiles[0].max_turns = 40;
    f.config.update(draft, view.version, None).await.unwrap();
    assert_eq!(f.config.versions().await.unwrap().len(), 2);
}

#[tokio::test]
async fn a_draft_that_changes_nothing_keeps_the_version_and_stays_quiet() {
    let f = fixture().await;
    let view = f
        .config
        .update(f.current().await, Version::INITIAL, None)
        .await
        .unwrap();
    assert_eq!(view.version, Version::INITIAL);
    assert_eq!(f.ops().await, vec![]);
}

#[tokio::test]
async fn a_stale_version_is_refused_and_changes_nothing() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.wip = 2;
    f.config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    draft.wip = 5;
    let error = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap_err();
    assert_eq!(code(&error), (ErrorKind::Conflict, "version-conflict"));
    assert_eq!(f.current().await.wip, 2);
    assert_eq!(f.ops().await.len(), 1);
}

#[tokio::test]
async fn an_invalid_draft_reports_every_field_and_stores_nothing() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.wip = -1;
    draft.default_profile = String::from("giant");
    draft.research.wip = 6;
    let error = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::Invalid, "dispatcher-config-invalid")
    );
    assert_eq!(fields(&error), ["wip", "defaultProfile", "research.wip"]);
    assert_eq!(f.current().await.without_ids(), DispatcherConfig::default());
    assert_eq!(f.ops().await, vec![]);
}

#[tokio::test]
async fn accounts_must_exist_and_keep_their_order() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.profiles[2].accounts = vec![String::from("max"), String::from("ghost")];
    draft.rules[0].accounts = vec![String::from("nobody")];
    let error = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap_err();
    assert_eq!(
        code(&error),
        (ErrorKind::Invalid, "dispatcher-config-invalid")
    );
    assert_eq!(
        fields(&error),
        [
            "profiles[2].accounts[0]",
            "profiles[2].accounts[1]",
            "rules[0].accounts[0]"
        ]
    );

    f.add_account("max").await;
    f.add_account("work").await;
    let mut draft = f.current().await;
    draft.profiles[2].accounts = vec![
        String::from("work"),
        String::from("default"),
        String::from("max"),
    ];
    draft.rules[0].accounts = vec![String::from("max")];
    let saved = f
        .config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    assert_eq!(
        saved.config.profiles[2].accounts,
        ["work", "default", "max"]
    );
    let read = f.current().await;
    assert_eq!(read.profiles[2].accounts, ["work", "default", "max"]);
    assert_eq!(read.rules[0].accounts, ["max"]);
    assert_eq!(read, draft);
}

#[tokio::test]
async fn an_unchanged_save_of_renamed_profiles_writes_no_new_version() {
    let f = fixture().await;
    let mut draft = f.current().await;
    let renamed = [("small", "tiny"), ("medium", "normal"), ("large", "huge")];
    let new_name = |old: &str| {
        renamed
            .iter()
            .find(|pair| pair.0 == old)
            .unwrap()
            .1
            .to_owned()
    };
    for profile in &mut draft.profiles {
        profile.name = new_name(&profile.name);
    }
    draft.default_profile = new_name(&draft.default_profile);
    draft.ladder = draft.ladder.iter().map(|name| new_name(name)).collect();
    for rule in &mut draft.rules {
        rule.profile = new_name(&rule.profile);
    }
    let saved = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    assert_eq!(saved.version, Version::from_stored(2));
    assert_eq!(
        saved.config.levels.get(nullradix_domain::Level::Light),
        None
    );
    let again = f.current().await;
    let same = f.config.update(again, saved.version, None).await.unwrap();
    assert_eq!(same.version, saved.version);
}

#[tokio::test]
async fn profiles_rules_and_the_ladder_are_replaced_as_a_whole() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.profiles.remove(0);
    draft.profiles[0].name = String::from("regular");
    draft.profiles.push(nullradix_domain::Profile {
        id: None,
        name: String::from("huge"),
        model: None,
        effort: None,
        max_turns: 300,
        timeout_minutes: 200,
        accounts: Vec::new(),
        agent: nullradix_domain::AgentKind::Claude,
        fallback: None,
        thinking: nullradix_domain::Thinking::Default,
    });
    draft.default_profile = String::from("regular");
    draft.ladder = vec![String::from("huge"), String::from("regular")];
    draft.rules = vec![
        nullradix_domain::Rule {
            id: None,
            when: RuleCondition {
                plan_min_chars: Some(2000),
                ..RuleCondition::default()
            },
            profile: String::from("huge"),
            accounts: Vec::new(),
        },
        nullradix_domain::Rule {
            id: None,
            when: RuleCondition {
                labels: Some(vec![String::from("quick")]),
                priorities: Some(vec![String::from("low"), String::from("normal")]),
                ..RuleCondition::default()
            },
            profile: String::from("regular"),
            accounts: Vec::new(),
        },
    ];
    draft.research.profile = Some(String::from("huge"));
    draft.levels = nullradix_domain::LevelProfiles::for_profiles(["regular", "large", "huge"]);
    draft.stale_minutes = 230;
    let saved = f
        .config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    assert_eq!(saved.config.without_ids(), draft.clone().without_ids());
    let read = f.current().await;
    assert_eq!(read.clone().without_ids(), draft.without_ids());
    assert_eq!(
        read.profiles
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["regular", "large", "huge"]
    );
    assert_eq!(read.ladder, ["huge", "regular"]);
    assert_eq!(read.rules.len(), 2);
}

/// An own template: the default with a last line.
fn own(kind: PromptKind, last: &str) -> String {
    format!("{}\n{last}", default_template(kind))
}

#[tokio::test]
async fn setup_steps_and_own_templates_round_trip_and_clear() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.worktree_setup = vec![
        WorktreeSetupStep {
            cwd: String::from("."),
            run: String::from("npm ci"),
        },
        WorktreeSetupStep {
            cwd: String::from("web/app"),
            run: String::from("npm run build"),
        },
    ];
    draft
        .prompts
        .set(PromptKind::Work, Some(own(PromptKind::Work, "now")));
    draft
        .prompts
        .set(PromptKind::Merge, Some(own(PromptKind::Merge, "then stop")));
    draft.prompt_extra = String::from("be kind");
    let saved = f
        .config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    let read = f.current().await;
    assert_eq!(read, draft);

    let mut next = read.clone();
    next.worktree_setup.pop();
    next.prompts.set(PromptKind::Work, None);
    next.prompts
        .set(PromptKind::Plan, Some(own(PromptKind::Plan, "plan it")));
    let after = f
        .config
        .update(next.clone(), saved.version, None)
        .await
        .unwrap();
    assert_eq!(after.version, Version::from_stored(3));
    let read = f.current().await;
    assert_eq!(read, next);
    assert_eq!(read.prompts.entries().len(), 2);
}

#[tokio::test]
async fn removing_an_account_drops_it_from_the_configuration_and_records_the_change() {
    let f = fixture().await;
    f.add_account("max").await;
    let mut draft = f.current().await;
    draft.profiles[2].accounts = vec![String::from("max")];
    draft.rules[0].accounts = vec![String::from("max")];
    let saved = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    f.remove_account("max").await;

    let view = f.config.get().await.unwrap();
    assert_eq!(view.config.profiles[2].accounts, Vec::<String>::new());
    assert_eq!(view.config.rules[0].accounts, Vec::<String>::new());
    assert_ne!(view.hash, saved.hash);
    assert_eq!(view.version, saved.version.next());
    assert_eq!(f.stored_hash().await, view.hash);
    assert!(
        f.config
            .versions()
            .await
            .unwrap()
            .iter()
            .any(|v| v.hash == view.hash)
    );
    assert_eq!(
        f.ops().await,
        vec![
            (Entity::Account, ChangeOp::Insert),
            (Entity::DispatcherConfig, ChangeOp::Update),
            (Entity::Account, ChangeOp::Delete),
            (Entity::DispatcherConfig, ChangeOp::Update),
        ]
    );
}

#[tokio::test]
async fn removing_an_account_the_configuration_does_not_name_leaves_it_alone() {
    let f = fixture().await;
    f.add_account("max").await;
    f.remove_account("max").await;
    assert_eq!(f.config.get().await.unwrap().version, Version::INITIAL);
    assert_eq!(
        f.ops().await,
        vec![
            (Entity::Account, ChangeOp::Insert),
            (Entity::Account, ChangeOp::Delete),
        ]
    );
}

#[tokio::test]
async fn racing_updates_let_exactly_one_win() {
    let f = Arc::new(fixture().await);
    let draft = |wip: i64| {
        let f = f.clone();
        async move {
            let mut draft = f.current().await;
            draft.wip = wip;
            f.config.update(draft, Version::INITIAL, None).await
        }
    };
    let (first, second) = tokio::join!(tokio::spawn(draft(2)), tokio::spawn(draft(3)));
    let results = [first.unwrap(), second.unwrap()];
    assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
    let refused = results
        .iter()
        .find_map(|result| result.as_ref().err())
        .unwrap();
    assert_eq!(code(refused), (ErrorKind::Conflict, "version-conflict"));
}

#[tokio::test]
async fn renamed_and_reordered_rows_keep_their_ids() {
    let f = fixture().await;
    let before = f.current().await;
    let mut draft = before.clone();
    draft.profiles[0].name = String::from("tiny");
    draft.default_profile = String::from("medium");
    draft.ladder = vec![
        String::from("tiny"),
        String::from("medium"),
        String::from("large"),
    ];
    draft.rules[0].profile = String::from("tiny");
    draft.profiles.reverse();
    draft.rules.reverse();
    f.config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();

    let after = f.current().await;
    let ids = |config: &DispatcherConfig| {
        config
            .profiles
            .iter()
            .map(|profile| (profile.name.clone(), profile.id))
            .collect::<std::collections::HashMap<_, _>>()
    };
    let (old, new) = (ids(&before), ids(&after));
    assert_eq!(new["tiny"], old["small"]);
    assert_eq!(new["medium"], old["medium"]);
    assert_eq!(new["large"], old["large"]);
    assert_eq!(
        after
            .profiles
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        ["large", "medium", "tiny"]
    );
    let rule_ids: Vec<_> = before.rules.iter().rev().map(|rule| rule.id).collect();
    assert_eq!(
        after.rules.iter().map(|rule| rule.id).collect::<Vec<_>>(),
        rule_ids
    );
}

#[tokio::test]
async fn profiles_swap_names_by_id_and_a_replacement_may_reuse_a_name() {
    let f = fixture().await;
    let before = f.current().await;
    let mut draft = before.clone();
    draft.profiles[0].name = String::from("large");
    draft.profiles[2].name = String::from("small");
    draft.ladder = vec![
        String::from("large"),
        String::from("medium"),
        String::from("small"),
    ];
    draft.rules.clear();
    f.config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    let after = f.current().await;
    assert_eq!(after.profiles[0].name, "large");
    assert_eq!(after.profiles[0].id, before.profiles[0].id);
    assert_eq!(after.profiles[2].id, before.profiles[2].id);
}

#[tokio::test]
async fn a_draft_without_ids_is_matched_by_name_and_position() {
    let f = fixture().await;
    let before = f.current().await;
    let mut draft = before.clone().without_ids();
    draft.profiles[1].max_turns = 81;
    draft.rules[1].when.labels = Some(vec![String::from("big")]);
    f.config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    let after = f.current().await;
    for (old, new) in before.profiles.iter().zip(&after.profiles) {
        assert_eq!(old.id, new.id);
    }
    for (old, new) in before.rules.iter().zip(&after.rules) {
        assert_eq!(old.id, new.id);
    }
}

#[tokio::test]
async fn the_store_names_a_stale_version_and_a_vanished_account_without_error_codes() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.wip = 2;
    let fingerprint = draft.fingerprint();
    let save = |config: &DispatcherConfig, expected: Version| {
        let config = config.clone();
        let fingerprint = fingerprint.clone();
        let store = f.store.clone();
        async move {
            store
                .save(&ConfigSave {
                    config: &config,
                    fingerprint: &fingerprint,
                    expected,
                    at: nullradix_app::Clock::now(&SystemClock),
                    ids: &UuidV7Generator,
                })
                .await
                .unwrap()
        }
    };
    assert_eq!(
        save(&draft, Version::from_stored(9)).await,
        SaveOutcome::Stale
    );
    draft.profiles[0].accounts = vec![String::from("gone")];
    match save(&draft, Version::INITIAL).await {
        SaveOutcome::UnknownAccount(problem) => {
            assert_eq!(problem.field, "profiles[0].accounts[0]");
        }
        other => panic!("unexpected outcome {other:?}"),
    }
    assert_eq!(f.current().await.wip, 1);
    assert_eq!(f.ops().await, vec![]);
}

#[tokio::test]
async fn a_new_profile_may_take_the_name_a_renamed_one_left() {
    let f = fixture().await;
    let before = f.current().await;
    let old_name = before.profiles[0].name.clone();
    let mut draft = before.clone();
    draft.profiles[0].name = String::from("tiny");
    draft.ladder[0] = String::from("tiny");
    draft.rules.clear();
    let mut fresh = draft.profiles[0].clone();
    fresh.id = None;
    fresh.name = old_name.clone();
    draft.profiles.push(fresh);
    f.config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    let after = f.current().await;
    let renamed = after.profiles.iter().find(|p| p.name == "tiny").unwrap();
    assert_eq!(renamed.id, before.profiles[0].id);
    let added = after.profiles.iter().find(|p| p.name == old_name).unwrap();
    assert!(added.id.is_some());
    assert!(before.profiles.iter().all(|p| p.id != added.id));
}

#[tokio::test]
async fn a_deleted_rule_and_a_new_one_do_not_share_an_id() {
    let f = fixture().await;
    let before = f.current().await;
    let mut draft = before.clone();
    let mut fresh = draft.rules.pop().unwrap();
    fresh.id = None;
    fresh.when.labels = Some(vec![String::from("new")]);
    draft.rules.push(fresh);
    f.config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    let after = f.current().await;
    let ids: Vec<_> = after.rules.iter().map(|rule| rule.id).collect();
    let old: Vec<_> = before.rules.iter().map(|rule| rule.id).collect();
    assert_eq!(ids[..ids.len() - 1], old[..old.len() - 1]);
    assert!(ids.last().unwrap().is_some());
    assert_ne!(ids.last(), old.last());
}

#[tokio::test]
async fn a_profile_named_like_a_renamed_rows_hex_id_is_kept() {
    let f = fixture().await;
    let before = f.current().await;
    let hex = before.profiles[0].id.unwrap().simple().to_string();
    let mut draft = before.clone();
    draft.profiles[0].name = String::from("tiny");
    draft.ladder[0] = String::from("tiny");
    draft.rules.clear();
    let mut fresh = draft.profiles[1].clone();
    fresh.id = None;
    fresh.name = hex.clone();
    draft.profiles.push(fresh);
    f.config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    let after = f.current().await;
    assert!(after.profiles.iter().any(|p| p.name == hex));
    assert!(after.profiles.iter().any(|p| p.name == "tiny"));
}

fn codex_profile(draft: &DispatcherConfig, name: &str) -> nullradix_domain::Profile {
    let mut profile = draft.profiles[0].clone();
    profile.id = None;
    name.clone_into(&mut profile.name);
    profile.agent = AgentKind::Codex;
    profile.model = Some(String::from("gpt-6.2-sol"));
    profile.effort = Some(String::from("max"));
    profile
}

#[tokio::test]
async fn agents_fallbacks_and_codex_settings_round_trip() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.profiles.push(codex_profile(&draft, "codex-small"));
    draft.profiles[0].fallback = Some(String::from("codex-small"));
    draft.codex = CodexSettings {
        command: String::from("/opt/codex"),
        model: Some(String::from("gpt-6.2-sol")),
        effort: Some(String::from("high")),
        extra_args: vec![String::from("--add-dir"), String::from("../x")],
    };
    let saved = f
        .config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    let read = f.current().await;
    assert_eq!(read.clone().without_ids(), draft.clone().without_ids());
    assert_eq!(read.profiles[3].agent, AgentKind::Codex);
    assert_eq!(read.profiles[0].fallback.as_deref(), Some("codex-small"));
    assert_eq!(read.codex.extra_args, ["--add-dir", "../x"]);
    assert_eq!(saved.hash, draft.fingerprint().hash);
    assert_ne!(saved.hash, DispatcherConfig::default().fingerprint().hash);
}

#[tokio::test]
async fn removing_a_fallback_profile_with_its_link_keeps_the_other_profiles() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.profiles.push(codex_profile(&draft, "codex-small"));
    draft.profiles[0].fallback = Some(String::from("codex-small"));
    let view = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    let mut draft = view.config.clone();
    draft.profiles.pop();
    draft.profiles[0].fallback = None;
    f.config.update(draft, view.version, None).await.unwrap();
    let read = f.current().await;
    assert_eq!(read.profiles.len(), 3);
    assert!(
        read.profiles
            .iter()
            .all(|profile| profile.fallback.is_none())
    );
}

#[tokio::test]
async fn only_the_agent_or_only_the_fallback_of_a_profile_changes_the_stored_hash() {
    let f = fixture().await;
    let mut draft = f.current().await;
    let mut alt = draft.profiles[0].clone();
    alt.id = None;
    alt.name = String::from("alt");
    alt.model = None;
    draft.profiles.push(alt);
    let mut hashes = Vec::new();
    let mut version = Version::INITIAL;
    for step in 0..3 {
        match step {
            1 => draft.profiles[3].agent = AgentKind::Codex,
            2 => draft.profiles[3].fallback = Some(String::from("small")),
            _ => {}
        }
        let view = f.config.update(draft.clone(), version, None).await.unwrap();
        assert_eq!(view.hash, f.stored_hash().await);
        hashes.push(view.hash);
        version = view.version;
    }
    hashes.sort();
    hashes.dedup();
    assert_eq!(hashes.len(), 3);
}

#[tokio::test]
async fn the_codex_command_and_arguments_need_the_step_up_but_the_model_does_not() {
    use nullradix_app::auth::CommandRefusal;
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.codex.model = Some(String::from("gpt-6.2-sol"));
    draft.codex.effort = Some(String::from("high"));
    let view = f
        .config
        .update(draft, Version::INITIAL, Some(CommandRefusal::NeedsStepUp))
        .await
        .unwrap();
    assert_eq!(view.version, Version::from_stored(2));
    let mut command = view.config.clone();
    command.codex.command = String::from("/opt/codex");
    let mut args = view.config.clone();
    args.codex.extra_args = vec![String::from("--x")];
    for (field, draft) in [("codex.command", command), ("codex.extraArgs", args)] {
        for refusal in [CommandRefusal::NeedsStepUp, CommandRefusal::NeedsPerson] {
            let error = f
                .config
                .update(draft.clone(), view.version, Some(refusal))
                .await
                .unwrap_err();
            assert_eq!(error.kind(), ErrorKind::Forbidden);
            assert_eq!(fields(&error), [field]);
        }
        assert_eq!(f.current().await.codex, view.config.codex);
    }
}

#[tokio::test]
async fn renaming_a_fallback_target_in_the_same_save_keeps_the_link_to_its_row() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.profiles[1].fallback = Some(String::from("small"));
    let view = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    let small = view.config.profiles[0].id;

    let mut draft = view.config.clone();
    draft.profiles[0].name = String::from("tiny");
    draft.ladder[0] = String::from("tiny");
    draft.rules[0].profile = String::from("tiny");
    draft.profiles[1].fallback = Some(String::from("tiny"));
    f.config.update(draft, view.version, None).await.unwrap();

    let after = f.current().await;
    assert_eq!(after.profiles[0].id, small);
    assert_eq!(after.profiles[0].name, "tiny");
    assert_eq!(after.profiles[1].fallback.as_deref(), Some("tiny"));
}

#[tokio::test]
async fn the_estimator_levels_and_thinking_round_trip_and_move_the_version() {
    let f = fixture().await;
    let seeded = f.current().await;
    assert_eq!(
        seeded.estimator,
        nullradix_domain::EstimatorSettings::default()
    );
    assert_eq!(seeded.levels.get(Level::Light), Some("small"));
    assert_eq!(seeded.levels.get(Level::Medium), Some("medium"));
    assert_eq!(seeded.levels.get(Level::Strong), Some("large"));
    assert!(
        seeded
            .profiles
            .iter()
            .all(|p| p.thinking == Thinking::Default)
    );

    let mut draft = seeded.clone();
    draft.estimator = nullradix_domain::EstimatorSettings {
        enabled: false,
        agent: AgentKind::Codex,
        model: Some(String::from("default")),
        effort: Some(String::from("low")),
        timeout_minutes: 7,
        wip: 4,
        buffer_percent: 250,
        similar_min: 12,
    };
    draft.levels.light = Some(String::from("medium"));
    draft.levels.medium = None;
    draft.levels.strong = Some(String::from("small"));
    let view = f
        .config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    assert_eq!(view.version, Version::from_stored(2));
    let read = f.current().await;
    assert_eq!(read.estimator, draft.estimator);
    assert_eq!(read.levels, draft.levels);
    assert!(
        read.profiles
            .iter()
            .all(|p| p.thinking == Thinking::Default)
    );
    assert_ne!(view.hash, seeded.fingerprint().hash);
    assert_eq!(read.fingerprint().hash, view.hash);
}

#[tokio::test]
async fn a_level_loses_its_profile_when_the_profile_leaves_the_configuration() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.profiles.remove(0);
    draft.ladder.remove(0);
    draft.rules.remove(0);
    draft.levels.light = Some(String::from("small"));
    f.config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap();
    let read = f.current().await;
    assert_eq!(read.levels.get(Level::Light), None);
    assert_eq!(read.levels.get(Level::Medium), Some("medium"));
}

#[tokio::test]
async fn thinking_off_on_a_codex_profile_is_refused() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.profiles[0].agent = AgentKind::Codex;
    draft.profiles[0].model = Some(String::from("default"));
    draft.profiles[0].thinking = Thinking::Off;
    let error = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap_err();
    assert_eq!(fields(&error), ["profiles[0].thinking"]);
    assert_eq!(f.current().await.profiles[0].thinking, Thinking::Default);
}

#[tokio::test]
async fn thinking_off_on_a_claude_profile_is_refused() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.profiles[0].thinking = Thinking::Off;
    let error = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap_err();
    assert_eq!(fields(&error), ["profiles[0].thinking"]);
    assert_eq!(f.current().await.profiles[0].thinking, Thinking::Default);
}

#[tokio::test]
async fn a_stale_save_of_the_estimator_changes_nothing() {
    let f = fixture().await;
    let mut draft = f.current().await;
    draft.estimator.wip = 5;
    f.config
        .update(draft.clone(), Version::INITIAL, None)
        .await
        .unwrap();
    draft.estimator.wip = 3;
    let error = f
        .config
        .update(draft, Version::INITIAL, None)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "version-conflict");
    assert_eq!(f.current().await.estimator.wip, 5);
}
