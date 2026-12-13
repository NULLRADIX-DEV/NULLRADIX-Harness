#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::fs;

use nullradix_app::docs::{DocFiles, SidecarRead, SidecarScan, SidecarWrite};
use nullradix_domain::{DocPath, SIDECAR_BYTES_MAX, sidecar_hash};
use nullradix_store::Store;

const SIDECAR: &str = "docs/adr/a.comments.json";
const DOC: &str = "docs/adr/a.md";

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

fn doc(path: &str) -> DocPath {
    DocPath::parse(path).unwrap()
}

fn on_disk(dir: &nullradix_testkit::TestDir) -> String {
    fs::read_to_string(dir.path().join(SIDECAR)).unwrap()
}

async fn read(dir: &nullradix_testkit::TestDir) -> SidecarRead {
    DocFiles::read_sidecar(&store().await, &root(dir), &doc(DOC))
        .await
        .unwrap()
}

async fn write(
    dir: &nullradix_testkit::TestDir,
    text: &str,
    expected: Option<&str>,
) -> SidecarWrite {
    DocFiles::write_sidecar(
        &store().await,
        &root(dir),
        &doc(DOC),
        text.to_owned(),
        expected,
    )
    .await
    .unwrap()
}

#[tokio::test]
async fn a_document_without_a_comments_file_reads_as_missing_and_one_with_it_gives_text_and_hash() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, DOC, "# A\n");
    assert_eq!(read(&dir).await, SidecarRead::Missing);
    let text = "{\"comments\": []}\r\n";
    put(&dir, SIDECAR, text);
    assert_eq!(
        read(&dir).await,
        SidecarRead::Text {
            text: text.to_owned(),
            hash: sidecar_hash(text),
        }
    );
}

#[tokio::test]
async fn a_comments_file_over_the_limit_or_without_utf8_or_that_is_a_folder_is_unreadable() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, DOC, "# A\n");
    put(&dir, SIDECAR, &" ".repeat(SIDECAR_BYTES_MAX + 1));
    assert_eq!(read(&dir).await, SidecarRead::Unreadable);
    put(&dir, SIDECAR, &" ".repeat(SIDECAR_BYTES_MAX));
    assert!(matches!(read(&dir).await, SidecarRead::Text { .. }));
    fs::write(dir.path().join(SIDECAR), [0xff, 0xfe, 0x00]).unwrap();
    assert_eq!(read(&dir).await, SidecarRead::Unreadable);
    fs::remove_file(dir.path().join(SIDECAR)).unwrap();
    fs::create_dir(dir.path().join(SIDECAR)).unwrap();
    assert_eq!(read(&dir).await, SidecarRead::Unreadable);
}

#[tokio::test]
async fn a_comments_file_is_not_read_for_a_missing_document_or_a_missing_root() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, SIDECAR, "{}");
    assert_eq!(read(&dir).await, SidecarRead::DocGone);
    let missing = dir.path().join("missing");
    assert_eq!(
        DocFiles::read_sidecar(&store().await, missing.to_str().unwrap(), &doc(DOC))
            .await
            .unwrap(),
        SidecarRead::RootMissing
    );
}

#[tokio::test]
async fn a_comments_file_is_written_only_over_what_the_writer_read() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, DOC, "# A\n");
    // a writer that read no file may not replace one that appeared
    assert_eq!(write(&dir, "one", None).await, SidecarWrite::Written);
    assert_eq!(on_disk(&dir), "one");
    assert_eq!(write(&dir, "two", None).await, SidecarWrite::Stale);
    assert_eq!(on_disk(&dir), "one");
    // nor one that read another text
    let other = sidecar_hash("other");
    assert_eq!(write(&dir, "two", Some(&other)).await, SidecarWrite::Stale);
    assert_eq!(on_disk(&dir), "one");
    let one = sidecar_hash("one");
    assert_eq!(write(&dir, "two", Some(&one)).await, SidecarWrite::Written);
    assert_eq!(on_disk(&dir), "two");
    // a writer that read a file may not recreate one that is gone
    fs::remove_file(dir.path().join(SIDECAR)).unwrap();
    let two = sidecar_hash("two");
    assert_eq!(write(&dir, "three", Some(&two)).await, SidecarWrite::Stale);
    assert!(!dir.path().join(SIDECAR).exists());
}

#[tokio::test]
async fn a_comments_file_that_is_no_text_is_never_written_over() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, DOC, "# A\n");
    fs::write(dir.path().join(SIDECAR), [0xff, 0xfe]).unwrap();
    let empty = sidecar_hash("");
    for expected in [None, Some(empty.as_str())] {
        assert_eq!(write(&dir, "x", expected).await, SidecarWrite::Stale);
    }
    assert_eq!(fs::read(dir.path().join(SIDECAR)).unwrap(), [0xff, 0xfe]);
}

#[tokio::test]
async fn a_comments_file_over_the_limit_is_refused_and_one_at_the_limit_is_written() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, DOC, "# A\n");
    let over = " ".repeat(SIDECAR_BYTES_MAX + 1);
    assert_eq!(write(&dir, &over, None).await, SidecarWrite::TooLarge);
    assert!(!dir.path().join(SIDECAR).exists());
    let at = " ".repeat(SIDECAR_BYTES_MAX);
    assert_eq!(write(&dir, &at, None).await, SidecarWrite::Written);
}

#[tokio::test]
async fn no_comments_file_is_written_for_a_missing_document_or_root() {
    let dir = nullradix_testkit::tempdir();
    fs::create_dir_all(dir.path().join("docs/adr")).unwrap();
    assert_eq!(write(&dir, "x", None).await, SidecarWrite::DocGone);
    assert!(!dir.path().join(SIDECAR).exists());
    let missing = dir.path().join("missing");
    assert_eq!(
        DocFiles::write_sidecar(
            &store().await,
            missing.to_str().unwrap(),
            &doc(DOC),
            String::new(),
            None
        )
        .await
        .unwrap(),
        SidecarWrite::RootMissing
    );
}

#[tokio::test]
async fn a_scan_gives_the_files_that_exist_in_order_and_stops_when_the_budget_is_spent() {
    let dir = nullradix_testkit::tempdir();
    for name in ["a", "b", "c", "d"] {
        put(&dir, &format!("docs/adr/{name}.md"), "# T\n");
    }
    put(&dir, "docs/adr/a.comments.json", "aaaa");
    put(&dir, "docs/adr/c.comments.json", "cc");
    put(&dir, "docs/adr/d.comments.json", "d");
    let paths: Vec<DocPath> = ["a", "b", "c", "d"]
        .iter()
        .map(|name| doc(&format!("docs/adr/{name}.md")))
        .collect();
    let (store, root) = (store().await, root(&dir));
    let scan = |budget| DocFiles::read_sidecars(&store, &root, paths.clone(), budget);
    let SidecarScan { files, truncated } = scan(7).await.unwrap();
    let texts: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, read)| match read {
            SidecarRead::Text { text, .. } => (path.file_name(), text.as_str()),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(texts, [("a.md", "aaaa"), ("c.md", "cc"), ("d.md", "d")]);
    assert!(!truncated);
    let SidecarScan { files, truncated } = scan(6).await.unwrap();
    assert_eq!(files.len(), 2);
    assert!(truncated);
}

#[tokio::test]
async fn a_scan_names_a_comments_file_that_cannot_be_read_and_goes_on() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, "docs/adr/a.md", "# T\n");
    put(&dir, "docs/adr/b.md", "# T\n");
    fs::write(dir.path().join("docs/adr/a.comments.json"), [0xff]).unwrap();
    put(&dir, "docs/adr/b.comments.json", "{}");
    let paths = vec![doc("docs/adr/a.md"), doc("docs/adr/b.md")];
    let scan = DocFiles::read_sidecars(&store().await, &root(&dir), paths, 100)
        .await
        .unwrap();
    assert_eq!(scan.files.len(), 2);
    assert_eq!(scan.files[0].1, SidecarRead::Unreadable);
    assert!(matches!(scan.files[1].1, SidecarRead::Text { .. }));
}

#[cfg(unix)]
#[tokio::test]
async fn a_comments_file_that_is_a_link_is_unreadable_and_never_written_through() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, DOC, "# A\n");
    put(&dir, "outside.json", "{\"comments\": []}");
    let link = dir.path().join(SIDECAR);
    std::os::unix::fs::symlink(dir.path().join("outside.json"), &link).unwrap();
    assert_eq!(read(&dir).await, SidecarRead::Unreadable);
    let hash = sidecar_hash("{\"comments\": []}");
    for expected in [None, Some(hash.as_str())] {
        assert_eq!(write(&dir, "mine", expected).await, SidecarWrite::Stale);
    }
    assert_eq!(
        fs::read_to_string(dir.path().join("outside.json")).unwrap(),
        "{\"comments\": []}"
    );
    assert!(
        fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink()
    );
}

#[tokio::test]
async fn a_comments_file_of_another_letter_case_is_never_read_or_written_over() {
    let dir = nullradix_testkit::tempdir();
    put(&dir, DOC, "# A\n");
    let other = "docs/adr/A.comments.json";
    put(&dir, other, "other");
    // a folder that ignores letter case sees one file, any other sees two names
    assert!(matches!(
        read(&dir).await,
        SidecarRead::Missing | SidecarRead::Unreadable
    ));
    assert!(matches!(
        write(&dir, "mine", None).await,
        SidecarWrite::Written | SidecarWrite::Stale
    ));
    assert_eq!(fs::read_to_string(dir.path().join(other)).unwrap(), "other");
}
