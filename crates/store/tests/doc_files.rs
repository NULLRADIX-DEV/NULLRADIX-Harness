#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

use nullradix_app::docs::{DocFiles, DocListing, DocRead, DocWrite, ListingState};
use nullradix_domain::doc::doc_hash;
use nullradix_domain::{DOC_BYTES_MAX, DOC_TITLE_BYTES, DOCS_MAX, DocPath};
use nullradix_store::Store;

async fn store() -> Store {
    Store::in_memory().await.unwrap()
}

fn root(dir: &nullradix_testkit::TestDir) -> String {
    dir.path().to_str().unwrap().to_owned()
}

fn put(dir: &nullradix_testkit::TestDir, relative: &str, text: &str) {
    let path = dir.path().join(relative);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

fn paths(listing: &DocListing) -> Vec<&str> {
    listing
        .entries
        .iter()
        .map(|entry| entry.path.as_str())
        .collect()
}

fn doc(path: &str) -> DocPath {
    DocPath::parse(path).unwrap()
}

#[cfg(unix)]
fn make_dir_link(target: &Path, link: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

#[cfg(windows)]
fn make_dir_link(target: &Path, link: &Path) {
    let made = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link.to_str().unwrap().replace('/', "\\"))
        .arg(target.to_str().unwrap().replace('/', "\\"))
        .output()
        .unwrap();
    assert!(made.status.success(), "{made:?}");
}

fn age(dir: &nullradix_testkit::TestDir, relative: &str, seconds: u64) {
    let file = fs::File::options()
        .write(true)
        .open(dir.path().join(relative))
        .unwrap();
    file.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
        .unwrap();
}

#[tokio::test]
async fn every_group_is_listed_and_everything_else_is_left_out() {
    let dir = nullradix_testkit::tempdir();
    put(
        &dir,
        "docs/superpowers/specs/2026-01-02-login-design.md",
        "# Login\n",
    );
    put(&dir, "docs/superpowers/plans/plan.md", "# Plan\n");
    put(&dir, "docs/clarification/map.md", "# Map\n");
    put(&dir, "docs/adr/0001.md", "# ADR\n");
    put(&dir, "GLOSSARY.md", "# Words\n");
    put(&dir, "docs/superpowers/specs/notes.txt", "no");
    put(&dir, "docs/superpowers/specs/sub/x.md", "# deeper");
    put(&dir, "docs/superpowers/specs/bad name.md", "# blank");
    put(&dir, "docs/adr/x.MD", "# upper");
    put(&dir, "docs/other/y.md", "# elsewhere");
    put(&dir, "README.md", "# root");
    let listing = DocFiles::list(&store().await, &root(&dir)).await.unwrap();
    assert_eq!(listing.state, ListingState::Ready);
    assert!(!listing.truncated);
    assert_eq!(
        paths(&listing),
        [
            "GLOSSARY.md",
            "docs/adr/0001.md",
            "docs/clarification/map.md",
            "docs/superpowers/plans/plan.md",
            "docs/superpowers/specs/2026-01-02-login-design.md",
        ]
    );
    let glossary = &listing.entries[0];
    assert_eq!(glossary.head, "# Words\n");
    assert_eq!(glossary.size, 8);
    assert!(glossary.modified_at.as_millis() > 0);
}

#[tokio::test]
async fn a_linked_folder_is_not_listed_and_not_read() {
    let dir = nullradix_testkit::tempdir();
    let outside = nullradix_testkit::tempdir();
    put(&outside, "secret.md", "# Secret");
    put(&outside, "superpowers/specs/deep.md", "# Deep");
    fs::create_dir_all(dir.path().join("docs/superpowers")).unwrap();
    make_dir_link(outside.path(), &dir.path().join("docs/adr"));
    make_dir_link(
        &outside.path().join("superpowers/specs"),
        &dir.path().join("docs/superpowers/specs"),
    );
    let store = store().await;
    let listing = DocFiles::list(&store, &root(&dir)).await.unwrap();
    assert_eq!(paths(&listing), Vec::<&str>::new());
    for path in ["docs/adr/secret.md", "docs/superpowers/specs/deep.md"] {
        assert_eq!(
            DocFiles::read(&store, &root(&dir), &doc(path))
                .await
                .unwrap(),
            DocRead::Gone
        );
    }
}

#[tokio::test]
async fn a_linked_parent_of_the_folders_is_not_followed() {
    let dir = nullradix_testkit::tempdir();
    let outside = nullradix_testkit::tempdir();
    put(&outside, "adr/a.md", "# A");
    make_dir_link(outside.path(), &dir.path().join("docs"));
    let store = store().await;
    let listing = DocFiles::list(&store, &root(&dir)).await.unwrap();
    assert_eq!(paths(&listing), Vec::<&str>::new());
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/a.md"))
            .await
            .unwrap(),
        DocRead::Gone
    );
}

#[cfg(unix)]
#[tokio::test]
async fn a_linked_file_is_not_listed_and_not_read() {
    let dir = nullradix_testkit::tempdir();
    let outside = nullradix_testkit::tempdir();
    put(&outside, "secret.md", "# Secret");
    put(&dir, "docs/adr/real.md", "# Real");
    fs::create_dir_all(dir.path().join("docs/adr")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        dir.path().join("docs/adr/linked.md"),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        dir.path().join("GLOSSARY.md"),
    )
    .unwrap();
    let store = store().await;
    let listing = DocFiles::list(&store, &root(&dir)).await.unwrap();
    assert_eq!(paths(&listing), ["docs/adr/real.md"]);
    for path in ["docs/adr/linked.md", "GLOSSARY.md"] {
        assert_eq!(
            DocFiles::read(&store, &root(&dir), &doc(path))
                .await
                .unwrap(),
            DocRead::Gone
        );
    }
}

#[cfg(windows)]
#[tokio::test]
#[ignore = "creating a file symlink needs the symlink privilege of Windows"]
async fn a_linked_file_is_not_listed_and_not_read() {
    let dir = nullradix_testkit::tempdir();
    let outside = nullradix_testkit::tempdir();
    put(&outside, "secret.md", "# Secret");
    put(&dir, "docs/adr/real.md", "# Real");
    std::os::windows::fs::symlink_file(
        outside.path().join("secret.md"),
        dir.path().join("docs/adr/linked.md"),
    )
    .unwrap();
    let store = store().await;
    let listing = DocFiles::list(&store, &root(&dir)).await.unwrap();
    assert_eq!(paths(&listing), ["docs/adr/real.md"]);
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/linked.md"))
            .await
            .unwrap(),
        DocRead::Gone
    );
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_folder_of_another_case_is_not_the_folder() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "Docs/adr/a.md", "# A");
    put(&dir, "docs/ADR/b.md", "# B");
    put(&dir, "glossary.md", "# G");
    let store = store().await;
    let listing = DocFiles::list(&store, &root(&dir)).await.unwrap();
    assert_eq!(paths(&listing), Vec::<&str>::new());
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/a.md"))
            .await
            .unwrap(),
        DocRead::Gone
    );
}

#[tokio::test]
async fn a_root_that_is_gone_a_file_or_a_link_is_missing() {
    let dir = nullradix_testkit::tempdir();
    let outside = nullradix_testkit::tempdir();
    put(&outside, "GLOSSARY.md", "# G");
    put(&dir, "file", "x");
    make_dir_link(outside.path(), &dir.path().join("linked"));
    let store = store().await;
    for name in ["nothing", "file", "linked"] {
        let listing = DocFiles::list(&store, &format!("{}/{name}", root(&dir)))
            .await
            .unwrap();
        assert_eq!(listing.state, ListingState::Missing, "{name}");
        assert_eq!(listing.entries, Vec::new());
        let read = DocFiles::read(
            &store,
            &format!("{}/{name}", root(&dir)),
            &doc("docs/adr/a.md"),
        )
        .await
        .unwrap();
        assert_eq!(read, DocRead::RootMissing, "{name}");
    }
}

#[tokio::test]
async fn many_documents_are_read_in_one_go_and_the_unreadable_are_left_out() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "docs/adr/a.md", "# A");
    put(&dir, "docs/adr/c.md", "# C");
    std::fs::write(dir.path().join("docs/adr/b.md"), [0xff, b'b']).unwrap();
    let paths = ["a", "b", "c", "none"].map(|name| doc(&format!("docs/adr/{name}.md")));
    let texts = DocFiles::read_many(&store().await, &root(&dir), paths.to_vec())
        .await
        .unwrap();
    let texts: Vec<(&str, &str)> = texts
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    assert_eq!(texts, [("docs/adr/a.md", "# A"), ("docs/adr/c.md", "# C")]);
}

#[tokio::test]
async fn names_that_are_no_markdown_are_not_listed_whatever_they_are() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "docs/adr/a.md", "# A");
    put(&dir, "docs/adr/notes.txt", "n");
    put(&dir, "docs/adr/md", "n");
    let listing = DocFiles::list(&store().await, &root(&dir)).await.unwrap();
    let paths: Vec<&str> = listing.entries.iter().map(|e| e.path.as_str()).collect();
    assert_eq!(paths, ["docs/adr/a.md"]);
}

#[cfg(windows)]
#[tokio::test]
async fn a_document_asked_for_in_another_letter_case_is_gone() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "docs/adr/a.md", "# A");
    let store = store().await;
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/A.md"))
            .await
            .unwrap(),
        DocRead::Gone
    );
}

#[tokio::test]
async fn more_documents_than_the_limit_list_the_newest() {
    let dir = nullradix_testkit::tempdir();
    for number in 0..=DOCS_MAX {
        put(
            &dir,
            &format!("docs/superpowers/specs/s{number:04}.md"),
            "# T",
        );
    }
    age(&dir, "docs/superpowers/specs/s0007.md", 1);
    let listing = DocFiles::list(&store().await, &root(&dir)).await.unwrap();
    assert_eq!(listing.entries.len(), DOCS_MAX);
    assert!(listing.truncated);
    assert!(!paths(&listing).contains(&"docs/superpowers/specs/s0007.md"));
    let mut sorted = paths(&listing);
    sorted.sort_unstable();
    assert_eq!(sorted, paths(&listing));
}

#[tokio::test]
async fn exactly_the_limit_of_documents_is_not_truncated() {
    let dir = nullradix_testkit::tempdir();
    for number in 0..DOCS_MAX {
        put(&dir, &format!("docs/adr/a{number:04}.md"), "# T");
    }
    let listing = DocFiles::list(&store().await, &root(&dir)).await.unwrap();
    assert_eq!(listing.entries.len(), DOCS_MAX);
    assert!(!listing.truncated);
}

#[tokio::test]
async fn a_document_over_the_limit_is_listed_with_its_size_but_not_read() {
    let dir = nullradix_testkit::tempdir();
    let limit = "a".repeat(DOC_BYTES_MAX);
    put(&dir, "docs/adr/limit.md", &limit);
    put(&dir, "docs/adr/big.md", &format!("{limit}b"));
    let store = store().await;
    let listing = DocFiles::list(&store, &root(&dir)).await.unwrap();
    let sizes: Vec<u64> = listing.entries.iter().map(|entry| entry.size).collect();
    assert_eq!(sizes, [DOC_BYTES_MAX as u64 + 1, DOC_BYTES_MAX as u64]);
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/big.md"))
            .await
            .unwrap(),
        DocRead::TooLarge
    );
    let DocRead::Text { text, .. } = DocFiles::read(&store, &root(&dir), &doc("docs/adr/limit.md"))
        .await
        .unwrap()
    else {
        panic!("a document of the limit is read");
    };
    assert_eq!(text.len(), DOC_BYTES_MAX);
}

#[tokio::test]
async fn a_file_that_is_no_text_is_neither_listed_nor_read() {
    let dir = nullradix_testkit::tempdir();
    fs::create_dir_all(dir.path().join("docs/adr")).unwrap();
    fs::write(dir.path().join("docs/adr/binary.md"), [0xff, 0xfe, b'a']).unwrap();
    put(&dir, "docs/adr/text.md", "# Text");
    let store = store().await;
    let listing = DocFiles::list(&store, &root(&dir)).await.unwrap();
    assert_eq!(paths(&listing), ["docs/adr/text.md"]);
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/binary.md"))
            .await
            .unwrap(),
        DocRead::Gone
    );
}

#[tokio::test]
async fn a_folder_named_like_a_document_is_neither_listed_nor_read() {
    let dir = nullradix_testkit::tempdir();
    fs::create_dir_all(dir.path().join("docs/adr/folder.md")).unwrap();
    let store = store().await;
    let listing = DocFiles::list(&store, &root(&dir)).await.unwrap();
    assert_eq!(paths(&listing), Vec::<&str>::new());
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/folder.md"))
            .await
            .unwrap(),
        DocRead::Gone
    );
}

#[tokio::test]
async fn a_read_gives_the_text_and_the_time_of_the_file() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "docs/adr/a.md", "\u{feff}# A\r\nline\r\n");
    age(&dir, "docs/adr/a.md", 5);
    let store = store().await;
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/a.md"))
            .await
            .unwrap(),
        DocRead::Text {
            text: String::from("\u{feff}# A\r\nline\r\n"),
            modified_at: nullradix_domain::Timestamp::from_millis(5000),
        }
    );
    assert_eq!(
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/none.md"))
            .await
            .unwrap(),
        DocRead::Gone
    );
}

fn bytes(dir: &nullradix_testkit::TestDir, relative: &str) -> Vec<u8> {
    fs::read(dir.path().join(relative)).unwrap()
}

#[tokio::test]
async fn a_write_puts_exactly_the_text_in_place_and_reports_the_time_of_the_file() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "docs/adr/a.md", "old");
    put(&dir, "docs/adr/b.md", "other");
    let store = store().await;
    let written = DocFiles::write(
        &store,
        &root(&dir),
        &doc("docs/adr/a.md"),
        String::from("\u{feff}new\r\n"),
        &doc_hash("old"),
    )
    .await
    .unwrap();
    assert_eq!(bytes(&dir, "docs/adr/a.md"), "\u{feff}new\r\n".as_bytes());
    assert_eq!(bytes(&dir, "docs/adr/b.md"), b"other");
    let DocRead::Text { modified_at, .. } =
        DocFiles::read(&store, &root(&dir), &doc("docs/adr/a.md"))
            .await
            .unwrap()
    else {
        panic!("the written document reads");
    };
    assert_eq!(
        written,
        DocWrite::Written {
            modified_at: Some(modified_at)
        }
    );
}

#[tokio::test]
async fn the_hash_is_over_the_text_without_bom_and_with_lf_line_ends() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "docs/adr/a.md", "\u{feff}a\r\nb\r\n");
    let written = DocFiles::write(
        &store().await,
        &root(&dir),
        &doc("docs/adr/a.md"),
        String::from("c"),
        &doc_hash("a\nb\n"),
    )
    .await
    .unwrap();
    assert!(matches!(written, DocWrite::Written { .. }));
    assert_eq!(bytes(&dir, "docs/adr/a.md"), b"c");
}

#[tokio::test]
async fn a_write_after_the_file_changed_is_stale_and_leaves_what_the_other_writer_left() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "docs/adr/a.md", "old");
    let read = doc_hash("old");
    put(&dir, "docs/adr/a.md", "edited elsewhere");
    let written = DocFiles::write(
        &store().await,
        &root(&dir),
        &doc("docs/adr/a.md"),
        String::from("mine"),
        &read,
    )
    .await
    .unwrap();
    assert_eq!(written, DocWrite::Stale);
    assert_eq!(bytes(&dir, "docs/adr/a.md"), b"edited elsewhere");
}

#[tokio::test]
async fn a_file_that_grew_past_the_limit_or_is_no_text_any_more_is_stale() {
    let dir = nullradix_testkit::tempdir();
    fs::create_dir_all(dir.path().join("docs/adr")).unwrap();
    fs::write(
        dir.path().join("docs/adr/big.md"),
        "a".repeat(DOC_BYTES_MAX + 1),
    )
    .unwrap();
    fs::write(dir.path().join("docs/adr/binary.md"), [0xff, 0xfe]).unwrap();
    let store = store().await;
    for name in ["big", "binary"] {
        let written = DocFiles::write(
            &store,
            &root(&dir),
            &doc(&format!("docs/adr/{name}.md")),
            String::from("mine"),
            &doc_hash("old"),
        )
        .await
        .unwrap();
        assert_eq!(written, DocWrite::Stale, "{name}");
    }
    assert_eq!(bytes(&dir, "docs/adr/binary.md"), [0xff, 0xfe]);
}

#[tokio::test]
async fn a_write_to_a_file_that_is_gone_or_a_folder_or_a_link_writes_nothing() {
    let dir = nullradix_testkit::tempdir();
    let outside = nullradix_testkit::tempdir();
    put(&outside, "adr/secret.md", "secret");
    fs::create_dir_all(dir.path().join("docs/adr/folder.md")).unwrap();
    fs::create_dir_all(dir.path().join("docs/superpowers")).unwrap();
    make_dir_link(
        &outside.path().join("adr"),
        &dir.path().join("docs/superpowers/specs"),
    );
    let store = store().await;
    for path in [
        "docs/adr/none.md",
        "docs/adr/folder.md",
        "docs/superpowers/specs/secret.md",
        "docs/clarification/none.md",
    ] {
        let written = DocFiles::write(
            &store,
            &root(&dir),
            &doc(path),
            String::from("mine"),
            &doc_hash("secret"),
        )
        .await
        .unwrap();
        assert_eq!(written, DocWrite::Gone, "{path}");
    }
    assert_eq!(bytes(&outside, "adr/secret.md"), b"secret");
    assert!(!dir.path().join("docs/adr/none.md").exists());
}

#[cfg(unix)]
#[tokio::test]
async fn a_write_to_a_linked_file_leaves_its_target() {
    let dir = nullradix_testkit::tempdir();
    let outside = nullradix_testkit::tempdir();
    put(&outside, "secret.md", "secret");
    fs::create_dir_all(dir.path().join("docs/adr")).unwrap();
    std::os::unix::fs::symlink(
        outside.path().join("secret.md"),
        dir.path().join("docs/adr/linked.md"),
    )
    .unwrap();
    let written = DocFiles::write(
        &store().await,
        &root(&dir),
        &doc("docs/adr/linked.md"),
        String::from("mine"),
        &doc_hash("secret"),
    )
    .await
    .unwrap();
    assert_eq!(written, DocWrite::Gone);
    assert_eq!(bytes(&outside, "secret.md"), b"secret");
}

#[tokio::test]
async fn a_write_below_a_root_that_is_gone_or_a_link_is_root_missing() {
    let dir = nullradix_testkit::tempdir();
    let outside = nullradix_testkit::tempdir();
    put(&outside, "docs/adr/a.md", "old");
    make_dir_link(outside.path(), &dir.path().join("linked"));
    let store = store().await;
    for name in ["nothing", "linked"] {
        let written = DocFiles::write(
            &store,
            &format!("{}/{name}", root(&dir)),
            &doc("docs/adr/a.md"),
            String::from("mine"),
            &doc_hash("old"),
        )
        .await
        .unwrap();
        assert_eq!(written, DocWrite::RootMissing, "{name}");
    }
    assert_eq!(bytes(&outside, "docs/adr/a.md"), b"old");
}

#[tokio::test]
async fn the_head_is_cut_at_the_title_limit_on_a_character_boundary() {
    let dir = nullradix_testkit::tempdir();
    put(
        &dir,
        "docs/adr/a.md",
        &format!("{}\u{e4}rest", "x".repeat(DOC_TITLE_BYTES - 1)),
    );
    let listing = DocFiles::list(&store().await, &root(&dir)).await.unwrap();
    assert_eq!(listing.entries[0].head.len(), DOC_TITLE_BYTES - 1);
}
