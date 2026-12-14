#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use nullradix_app::dispatcher_config::DispatcherConfigRepository;
use nullradix_app::runs::RunRepository;
use nullradix_domain::{
    AgentKind, DispatchRun, DispatcherConfig, Id, Run, RunKind, RunLabel, RunProfile, RunTrigger,
    Timestamp, Version,
};
use nullradix_store::Store;
use uuid::Uuid;

fn run(n: u128, agent: AgentKind, fallback_from: Option<&str>) -> Run {
    Run::new(
        Id::from_uuid(Uuid::from_u128(n)),
        RunLabel::parse("work ARC-0001").unwrap(),
        Timestamp::from_millis(10),
    )
    .with_dispatch(DispatchRun {
        kind: RunKind::Work,
        trigger: RunTrigger::Dispatcher,
        subject_key: Some(String::from("ARC-0001")),
        profile: RunProfile {
            id: None,
            name: String::from("codex-medium"),
            agent,
            fallback_from: fallback_from.map(str::to_owned),
            model: Some(String::from("default")),
            effort: None,
            max_turns: 80,
            timeout_minutes: 90,
        },
        account: None,
        config_hash: DispatcherConfig::default().fingerprint().hash,
        agent: Some(String::from("worker-1")),
        cwd: String::from("/work"),
        args: Vec::new(),
        prompt: String::from("Implement the ticket."),
    })
}

#[tokio::test]
async fn the_agent_and_the_fallback_of_a_run_are_stored_next_to_its_agent_name() {
    let store = Store::in_memory().await.unwrap();
    let fingerprint = DispatcherConfig::default().fingerprint();
    store
        .record_hash(&fingerprint, Version::INITIAL, Timestamp::from_millis(5))
        .await
        .unwrap();
    let codex = run(1, AgentKind::Codex, Some("medium"));
    let claude = run(2, AgentKind::Claude, None);
    store.insert(&codex).await.unwrap();
    store.insert(&claude).await.unwrap();

    let read = store.get(codex.id()).await.unwrap().unwrap();
    let profile = &read.dispatch().unwrap().profile;
    assert_eq!(profile.agent, AgentKind::Codex);
    assert_eq!(profile.fallback_from.as_deref(), Some("medium"));
    assert_eq!(read.dispatch().unwrap().agent.as_deref(), Some("worker-1"));

    let read = store.get(claude.id()).await.unwrap().unwrap();
    assert_eq!(read.dispatch().unwrap().profile.agent, AgentKind::Claude);
    assert_eq!(read.dispatch().unwrap().profile.fallback_from, None);

    for runs in [store.list(10).await.unwrap(), store.active().await.unwrap()] {
        let kinds: Vec<(AgentKind, Option<String>)> = runs
            .iter()
            .map(|run| {
                let profile = &run.dispatch().unwrap().profile;
                (profile.agent, profile.fallback_from.clone())
            })
            .collect();
        assert_eq!(kinds.len(), 2);
        assert!(kinds.contains(&(AgentKind::Codex, Some(String::from("medium")))));
        assert!(kinds.contains(&(AgentKind::Claude, None)));
    }
}

#[tokio::test]
async fn a_plain_run_without_dispatch_data_reads_back_without_it() {
    let store = Store::in_memory().await.unwrap();
    let plain = Run::new(
        Id::from_uuid(Uuid::from_u128(3)),
        RunLabel::parse("echo").unwrap(),
        Timestamp::from_millis(10),
    );
    store.insert(&plain).await.unwrap();
    assert!(
        store
            .get(plain.id())
            .await
            .unwrap()
            .unwrap()
            .dispatch()
            .is_none()
    );
}
