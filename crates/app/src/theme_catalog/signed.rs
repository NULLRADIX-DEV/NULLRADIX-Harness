//! Sources with a public key: every file must carry a valid minisign signature.

use nullradix_domain::{DEFAULT_SOURCE_URL, MAX_SIGNATURE_BYTES, OFFICIAL_KEY};

use super::tests::{self, PACKAGE_URL, SOURCE, World, entry, index, night_blue, world, world_with};
use super::*;
use crate::ErrorKind;
use crate::test_signing::TestKey;

const INDEX_SIG: &str = "https://themes.example.com/index.json.minisig";
const PACKAGE_SIG: &str = "https://themes.example.com/night-blue.nullradix.minisig";
const PACKAGE_FILE: &str = "night-blue.nullradix";

struct Signed {
    world: World,
    key: TestKey,
    source: String,
    index: Vec<u8>,
    package: Vec<u8>,
}

async fn signed() -> Signed {
    let world = world(Reach::Public);
    let key = TestKey::new(1);
    let source = world
        .service
        .add_keyed_source(SOURCE, Some(&key.public()))
        .await
        .unwrap();
    let package = night_blue();
    let index = index(&[entry("1.0.0", &package)]).unwrap();
    world.fetcher.answer(SOURCE, Ok(index.clone()));
    world
        .fetcher
        .answer(INDEX_SIG, Ok(key.sign(&index, "index.json")));
    world.fetcher.answer(PACKAGE_URL, Ok(package.clone()));
    world
        .fetcher
        .answer(PACKAGE_SIG, Ok(key.sign(&package, PACKAGE_FILE)));
    Signed {
        world,
        key,
        source: source.id().to_string(),
        index,
        package,
    }
}

impl Signed {
    async fn problem(&self) -> SourceProblem {
        let catalog = self.world.service.browse().await.unwrap();
        assert_eq!(catalog.themes.len(), 0);
        catalog.sources[0].problem.clone().unwrap()
    }

    fn asked(&self) -> Vec<String> {
        self.world
            .fetcher
            .asked
            .lock()
            .iter()
            .map(|(url, _)| url.clone())
            .collect()
    }

    async fn install(&self) -> Result<crate::themes::Installed, AppError> {
        self.world
            .service
            .install(&self.source, "night-blue", false, None, true)
            .await
    }

    async fn installed(&self) -> usize {
        self.world.themes.list().await.unwrap().themes.len()
    }
}

#[tokio::test]
async fn a_signed_index_is_verified_and_an_unsigned_source_is_not() {
    let world = signed().await;
    world
        .world
        .service
        .add_source("https://plain.example.com/i.json")
        .await
        .unwrap();
    let package = night_blue();
    world.world.fetcher.answer(
        "https://plain.example.com/i.json",
        index(&[entry("1.0.0", &package)]),
    );
    let catalog = world.world.service.browse().await.unwrap();
    assert_eq!(catalog.themes.len(), 2);
    for theme in &catalog.themes {
        assert_eq!(theme.verified, theme.source.as_str() == world.source);
    }
    // the unsigned source never asks for a signature
    assert!(
        !world
            .asked()
            .iter()
            .any(|url| url.contains("plain") && url.ends_with(".minisig"))
    );
}

#[tokio::test]
async fn a_missing_index_signature_refuses_the_whole_index() {
    let world = signed().await;
    world
        .world
        .fetcher
        .answer(INDEX_SIG, Err(FetchError::Status(404)));
    assert_eq!(world.problem().await.code, "catalog-signature-missing");
    let error = world.install().await.unwrap_err();
    assert_eq!(error.code(), "catalog-signature-missing");
    assert_eq!(error.kind(), ErrorKind::Invalid);
    assert_eq!(world.installed().await, 0);
}

#[tokio::test]
async fn an_unreachable_signature_is_not_taken_for_a_signed_index() {
    let world = signed().await;
    world
        .world
        .fetcher
        .answer(INDEX_SIG, Err(FetchError::Unreachable));
    assert_eq!(world.problem().await.code, "catalog-unreachable");
}

#[tokio::test]
async fn an_oversized_signature_is_refused_with_a_small_cap() {
    let world = signed().await;
    world
        .world
        .fetcher
        .answer(INDEX_SIG, Err(FetchError::TooLarge));
    assert_eq!(world.problem().await.code, "catalog-signature-invalid");
    let asked = world.world.fetcher.asked.lock().clone();
    assert!(asked.contains(&(INDEX_SIG.to_owned(), MAX_SIGNATURE_BYTES)));
    assert_eq!(MAX_SIGNATURE_BYTES, 4096);
}

#[tokio::test]
async fn a_signature_of_another_key_is_refused_without_a_second_try() {
    let world = signed().await;
    let other = TestKey::new(2);
    world
        .world
        .fetcher
        .answer(INDEX_SIG, Ok(other.sign(&world.index, "index.json")));
    let problem = world.problem().await;
    assert_eq!(problem.code, "catalog-signature-invalid");
    assert!(
        problem.message.contains("another key"),
        "{}",
        problem.message
    );
    assert_eq!(world.asked(), [SOURCE, INDEX_SIG]);
}

#[tokio::test]
async fn a_legacy_signature_is_refused() {
    let world = signed().await;
    let comment = format!("file:index.json sha256:{}", sha256_hex(&world.index));
    let legacy = world.key.sign_with_comment(&world.index, &comment, true);
    world.world.fetcher.answer(INDEX_SIG, Ok(legacy));
    let problem = world.problem().await;
    assert_eq!(problem.code, "catalog-signature-invalid");
    assert!(problem.message.contains("legacy"), "{}", problem.message);
}

#[tokio::test]
async fn a_garbage_signature_is_refused_without_a_second_try() {
    let world = signed().await;
    world.world.fetcher.answer(INDEX_SIG, Ok(b"hello".to_vec()));
    assert_eq!(world.problem().await.code, "catalog-signature-invalid");
    assert_eq!(world.asked().len(), 2);
}

#[tokio::test]
async fn tampered_index_bytes_are_refused_after_one_more_pair() {
    let world = signed().await;
    let mut tampered = world.index.clone();
    tampered.extend_from_slice(b" ");
    world.world.fetcher.answer(SOURCE, Ok(tampered));
    assert_eq!(world.problem().await.code, "catalog-signature-invalid");
    assert_eq!(world.asked(), [SOURCE, INDEX_SIG, SOURCE, INDEX_SIG]);
}

#[tokio::test]
async fn the_trusted_comment_must_name_the_index_and_its_digest() {
    let world = signed().await;
    world
        .world
        .fetcher
        .answer(INDEX_SIG, Ok(world.key.sign(&world.index, "other.json")));
    assert_eq!(world.problem().await.code, "catalog-signature-invalid");
    let wrong = format!("file:index.json sha256:{}", "0".repeat(64));
    world.world.fetcher.answer(
        INDEX_SIG,
        Ok(world.key.sign_with_comment(&world.index, &wrong, false)),
    );
    let problem = world.problem().await;
    assert_eq!(problem.code, "catalog-signature-invalid");
    assert!(
        problem.message.contains("other content"),
        "{}",
        problem.message
    );
}

#[tokio::test]
async fn a_swap_between_the_two_downloads_is_settled_by_asking_for_the_pair_again() {
    let world = signed().await;
    let package = night_blue();
    let newer = index(&[entry("1.1.0", &package)]).unwrap();
    // the index came after the swap and the signature before it
    world.world.fetcher.answer_next(SOURCE, Ok(newer.clone()));
    world
        .world
        .fetcher
        .answer_next(INDEX_SIG, Ok(world.key.sign(&world.index, "index.json")));
    world.world.fetcher.answer_next(SOURCE, Ok(newer.clone()));
    world
        .world
        .fetcher
        .answer_next(INDEX_SIG, Ok(world.key.sign(&newer, "index.json")));
    let catalog = world.world.service.browse().await.unwrap();
    assert!(catalog.sources[0].problem.is_none());
    assert_eq!(catalog.themes[0].entry.version, "1.1.0");
    assert!(catalog.themes[0].verified);
    assert_eq!(world.asked(), [SOURCE, INDEX_SIG, SOURCE, INDEX_SIG]);
}

#[tokio::test]
async fn the_signature_address_keeps_the_query_of_the_index() {
    let world = world(Reach::Public);
    let key = TestKey::new(1);
    let url = "https://themes.example.com/index.json?t=7";
    let source = world
        .service
        .add_keyed_source(url, Some(&key.public()))
        .await
        .unwrap();
    let package = night_blue();
    let bytes = index(&[entry("1.0.0", &package)]).unwrap();
    world.fetcher.answer(url, Ok(bytes.clone()));
    world.fetcher.answer(
        "https://themes.example.com/index.json.minisig?t=7",
        Ok(key.sign(&bytes, "index.json")),
    );
    let catalog = world.service.browse().await.unwrap();
    assert_eq!(catalog.themes.len(), 1, "{:?}", catalog.sources[0].problem);
    assert_eq!(catalog.themes[0].source, *source.id());
}

#[tokio::test]
async fn a_signed_package_is_installed() {
    let world = signed().await;
    world.install().await.unwrap();
    assert_eq!(world.installed().await, 1);
    assert!(world.asked().contains(&PACKAGE_SIG.to_owned()));
}

#[tokio::test]
async fn a_package_without_a_signature_is_not_installed() {
    let world = signed().await;
    world
        .world
        .fetcher
        .answer(PACKAGE_SIG, Err(FetchError::Status(404)));
    let error = world.install().await.unwrap_err();
    assert_eq!(error.code(), "catalog-signature-missing");
    assert_eq!(error.kind(), ErrorKind::Invalid);
    assert_eq!(world.installed().await, 0);
}

#[tokio::test]
async fn a_package_signed_by_another_key_is_not_installed() {
    let world = signed().await;
    let other = TestKey::new(2);
    world
        .world
        .fetcher
        .answer(PACKAGE_SIG, Ok(other.sign(&world.package, PACKAGE_FILE)));
    let error = world.install().await.unwrap_err();
    assert_eq!(error.code(), "catalog-signature-invalid");
    assert_eq!(error.kind(), ErrorKind::Invalid);
    assert_eq!(world.installed().await, 0);
}

#[tokio::test]
async fn changed_package_bytes_fail_the_signature_before_the_checksum() {
    let world = signed().await;
    world
        .world
        .fetcher
        .answer(PACKAGE_URL, Ok(b"tampered".to_vec()));
    let error = world.install().await.unwrap_err();
    assert_eq!(error.code(), "catalog-signature-invalid");
    assert_eq!(error.kind(), ErrorKind::Invalid);
}

#[tokio::test]
async fn a_package_signature_must_name_the_asset() {
    let world = signed().await;
    world.world.fetcher.answer(
        PACKAGE_SIG,
        Ok(world.key.sign(&world.package, "other.nullradix")),
    );
    let error = world.install().await.unwrap_err();
    assert_eq!(error.code(), "catalog-signature-invalid");
    assert_eq!(error.kind(), ErrorKind::Invalid);
    assert!(
        error.message().contains("another file name"),
        "{}",
        error.message()
    );
}

#[tokio::test]
async fn a_package_signature_must_carry_the_checksum_of_the_index() {
    let world = signed().await;
    // valid for these bytes, but not the digest the index states
    let other = format!("file:{PACKAGE_FILE} sha256:{}", "1".repeat(64));
    world.world.fetcher.answer(
        PACKAGE_SIG,
        Ok(world.key.sign_with_comment(&world.package, &other, false)),
    );
    let error = world.install().await.unwrap_err();
    assert_eq!(error.code(), "catalog-signature-invalid");
    assert_eq!(error.kind(), ErrorKind::Invalid);
    assert!(
        error.message().contains("other content"),
        "{}",
        error.message()
    );
}

#[tokio::test]
async fn an_unsigned_source_installs_without_asking_for_a_signature() {
    let world = world(Reach::Public);
    let bytes = night_blue();
    let source = super::tests::ready(&world, &bytes).await;
    world
        .service
        .install(&source, "night-blue", false, None, true)
        .await
        .unwrap();
    let asked = world.fetcher.asked.lock().clone();
    assert!(asked.iter().all(|(url, _)| !url.ends_with(".minisig")));
}

#[tokio::test]
async fn keys_are_checked_when_a_source_is_added() {
    let world = world(Reach::Public);
    for bad in [
        "",
        "RW",
        "not a key",
        "RWSbZumEsE5Wt2V7vh9CiH3DRp/bOQp8sIO/ExEj6/2PJQCw/qyKvdM",
    ] {
        let error = world
            .service
            .add_keyed_source(SOURCE, Some(bad))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-key-invalid", "{bad}");
        assert_eq!(error.fields()[0].field, "publicKey");
    }
    assert_eq!(world.service.sources().await.unwrap().sources.len(), 0);
}

#[tokio::test]
async fn the_official_address_takes_no_key_of_the_person() {
    let world = world(Reach::Public);
    let error = world
        .service
        .add_keyed_source(DEFAULT_SOURCE_URL, Some(&TestKey::new(1).public()))
        .await
        .unwrap_err();
    assert_eq!(error.code(), "catalog-key-invalid");
    assert_eq!(error.fields()[0].field, "publicKey");
    let added = world.service.add_source(DEFAULT_SOURCE_URL).await.unwrap();
    assert_eq!(added.key().map(CatalogKey::as_str), Some(OFFICIAL_KEY));
}

#[tokio::test]
async fn the_official_source_accepts_only_what_the_official_key_signed() {
    let world = world(Reach::Public);
    world.service.add_source(DEFAULT_SOURCE_URL).await.unwrap();
    let package = night_blue();
    let bytes = index(&[entry("1.0.0", &package)]).unwrap();
    let impostor = TestKey::new(9);
    world.fetcher.answer(DEFAULT_SOURCE_URL, Ok(bytes.clone()));
    world.fetcher.answer(
        &format!("{DEFAULT_SOURCE_URL}.minisig"),
        Ok(impostor.sign(&bytes, "index.json")),
    );
    let catalog = world.service.browse().await.unwrap();
    assert_eq!(catalog.themes.len(), 0);
    assert_eq!(
        catalog.sources[0].problem.as_ref().map(|p| p.code),
        Some("catalog-signature-invalid")
    );
}

#[test]
fn stored_keys_round_trip_and_old_json_without_a_key_still_reads() {
    let key = TestKey::new(3).public();
    let url = CatalogUrl::parse(SOURCE, Reach::Public).unwrap();
    let source = CatalogSource::signed(
        url,
        CatalogKey::parse(&key).unwrap(),
        Timestamp::from_millis(5),
    )
    .unwrap();
    let text = sources_json(std::slice::from_ref(&source)).to_string();
    assert!(text.contains("publicKey"));
    assert_eq!(parse_sources(&text), Some(vec![source]));

    let old = format!(r#"[{{"url":"{SOURCE}","addedAt":5}}]"#);
    let parsed = parse_sources(&old).unwrap();
    assert_eq!(parsed.len(), 1);
    assert!(parsed[0].key().is_none());
    let broken = format!(r#"[{{"url":"{SOURCE}","addedAt":5,"publicKey":"nope"}}]"#);
    assert!(parse_sources(&broken).is_none());
}

#[test]
fn the_official_source_keeps_the_built_in_key_whatever_is_stored() {
    let stored = TestKey::new(4).public();
    let text = format!(r#"[{{"url":"{DEFAULT_SOURCE_URL}","addedAt":0,"publicKey":"{stored}"}}]"#);
    let parsed = parse_sources(&text).unwrap();
    assert_eq!(parsed[0].key().map(CatalogKey::as_str), Some(OFFICIAL_KEY));
    assert!(!sources_json(&parsed).to_string().contains("publicKey"));
    let bare = format!(r#"[{{"url":"{DEFAULT_SOURCE_URL}","addedAt":0}}]"#);
    let parsed = parse_sources(&bare).unwrap();
    assert_eq!(parsed[0].key().map(CatalogKey::as_str), Some(OFFICIAL_KEY));
}

#[tokio::test]
async fn an_address_without_a_file_name_cannot_carry_a_signature() {
    let world = signed().await;
    let key = TestKey::new(1);
    let url = CatalogUrl::parse("https://themes.example.com/dir/", Reach::Public).unwrap();
    world.world.fetcher.answer(
        "https://themes.example.com/dir/.minisig",
        Ok(key.sign(b"x", "x")),
    );
    let key = CatalogKey::parse(&key.public()).unwrap();
    let result = verify_download(
        world.world.fetcher.as_ref(),
        Reach::Public,
        &key,
        &url,
        b"x".to_vec(),
        None,
    )
    .await;
    assert_eq!(result, Err(SignedError::Bad(SignatureError::NoFileName)));
}

#[tokio::test]
async fn every_spelling_of_the_official_address_is_pinned_to_the_official_key() {
    let world = world(Reach::Public);
    let own = TestKey::new(1).public();
    for variant in [
        format!("{DEFAULT_SOURCE_URL}?"),
        format!("{DEFAULT_SOURCE_URL}?x=1"),
        DEFAULT_SOURCE_URL.replace("NULLRADIX", "nullradix"),
        DEFAULT_SOURCE_URL.replace("index", "%69ndex"),
        DEFAULT_SOURCE_URL.replace("github.com", "github.com."),
        DEFAULT_SOURCE_URL.replace("github.com", "www.github.com"),
        DEFAULT_SOURCE_URL.replace("download/catalog", "latest/download"),
        DEFAULT_SOURCE_URL.replace("github.com/", "github.com//"),
        DEFAULT_SOURCE_URL.replace("catalog/index", "v1/index"),
    ] {
        let error = world
            .service
            .add_keyed_source(&variant, Some(&own))
            .await
            .unwrap_err();
        assert_eq!(error.code(), "catalog-key-invalid", "{variant}");
        let added = world.service.add_source(&variant).await.unwrap();
        assert_eq!(
            added.key().map(CatalogKey::as_str),
            Some(OFFICIAL_KEY),
            "{variant}"
        );
    }
}

/// Holds the first index fetch until released; later fetches pass.
struct FirstHeld {
    inner: std::sync::OnceLock<Arc<tests::FakeFetcher>>,
    held: std::sync::atomic::AtomicBool,
    entered: tokio::sync::Semaphore,
    release: tokio::sync::Semaphore,
}

impl FirstHeld {
    fn new() -> Self {
        Self {
            inner: std::sync::OnceLock::new(),
            held: std::sync::atomic::AtomicBool::new(false),
            entered: tokio::sync::Semaphore::new(0),
            release: tokio::sync::Semaphore::new(0),
        }
    }
}

#[async_trait]
impl CatalogFetcher for FirstHeld {
    async fn fetch(&self, url: &CatalogUrl, max_bytes: u64) -> Result<Vec<u8>, FetchError> {
        if !self.held.swap(true, std::sync::atomic::Ordering::SeqCst) {
            self.entered.add_permits(1);
            self.release.acquire().await.unwrap().forget();
        }
        let inner = self.inner.get().unwrap();
        inner.fetch(url, max_bytes).await
    }
}

#[tokio::test]
async fn an_index_read_before_a_source_was_replaced_is_not_remembered() {
    let gate = Arc::new(FirstHeld::new());
    let front = gate.clone();
    let world = world_with(Reach::Public, move |fake| {
        let _ = front.inner.set(fake);
        front
    });
    let package = night_blue();
    let mut offered = entry("1.0.0", &package);
    offered["preview"] = serde_json::json!("https://themes.example.com/night-blue.png");
    world
        .fetcher
        .answer(SOURCE, Ok(serde_json::to_vec(&[offered]).unwrap()));
    let source = world.service.add_source(SOURCE).await.unwrap();
    let theme = ThemeId::parse("night-blue").unwrap();

    // the first reader holds the read of the source, the second waits behind it
    let first = tokio::spawn({
        let service = world.service.clone();
        let id = source.id().to_string();
        async move { service.preview_of(&id, "night-blue").await }
    });
    gate.entered.acquire().await.unwrap().forget();
    let second = tokio::spawn({
        let service = world.service.clone();
        let id = source.id().to_string();
        async move { service.preview_of(&id, "night-blue").await }
    });
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }

    // the person swaps the source for one with a key while both are in flight
    let version = world.service.sources().await.unwrap().version;
    world
        .service
        .remove_source(source.id().as_str(), version)
        .await
        .unwrap();
    let key = TestKey::new(1).public();
    world
        .service
        .add_keyed_source(SOURCE, Some(&key))
        .await
        .unwrap();
    gate.release.add_permits(1);
    let _ = first.await.unwrap();
    // the second read started from the old source and must not be remembered either
    let _ = second.await.unwrap();
    let error = world
        .service
        .offered_preview(source.id(), &theme)
        .await
        .unwrap_err();
    assert_eq!(error.code(), "catalog-theme-not-found");
}
