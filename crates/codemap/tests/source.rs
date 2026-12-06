#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use nullradix_app::code_map::{CodeSource, SourceScan};
use nullradix_codemap::FsCodeSource;
use nullradix_domain::{
    CODE_FILE_BYTES_MAX, CODE_FILES_MAX, CodeLanguage, CodeRename, NetworkShares, NpmPackage,
};

fn write(root: &Path, path: &str, content: &str) {
    let file = root.join(path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, content).unwrap();
}

fn paths(scan: &SourceScan) -> Vec<&str> {
    scan.files.iter().map(|file| file.path.as_str()).collect()
}

#[test]
fn the_default_limits_are_the_documented_ones() {
    assert_eq!(
        FsCodeSource::default().limits(),
        (CODE_FILES_MAX, CODE_FILE_BYTES_MAX)
    );
    assert_eq!((CODE_FILES_MAX, CODE_FILE_BYTES_MAX), (20_000, 1_048_576));
}

#[test]
fn only_files_of_a_known_language_are_listed_in_path_order() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "src/b.rs", "fn b() {}");
    write(dir.path(), "src/a.rs", "fn a() {}");
    write(dir.path(), "web/App.tsx", "export const A = 1;");
    write(dir.path(), "web/util.js", "export const u = 1;");
    write(dir.path(), "web/types.d.ts", "export type T = 1;");
    write(dir.path(), "svc/Billing/Biller.cs", "class Biller { }");
    write(dir.path(), "svc/tools/run.py", "def run(): pass");
    write(dir.path(), "svc/tools/run.pyi", "def run() -> None: ...");
    write(dir.path(), "svc/tools/run.pyc", "binary");
    write(dir.path(), "README.md", "# Readme");
    write(dir.path(), "data.json", "{}");
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(
        paths(&scan),
        vec![
            "src/a.rs",
            "src/b.rs",
            "svc/Billing/Biller.cs",
            "svc/tools/run.py",
            "web/App.tsx",
            "web/util.js"
        ]
    );
    assert_eq!(scan.files[2].language, CodeLanguage::CSharp);
    assert_eq!(scan.files[3].language, CodeLanguage::Python);
    assert_eq!(scan.files[4].language, CodeLanguage::Tsx);
    assert_eq!(scan.files[0].size, 9);
    assert_eq!(scan.skipped, 0);
}

#[test]
fn gitignore_and_the_fixed_folders_keep_files_out() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), ".gitignore", "ignored.rs\n/secret/\n*.gen.ts\n");
    write(dir.path(), "kept.rs", "fn k() {}");
    write(dir.path(), "ignored.rs", "fn i() {}");
    write(dir.path(), "secret/s.rs", "fn s() {}");
    write(dir.path(), "x.gen.ts", "export const g = 1;");
    write(dir.path(), "src/nested/ignored.rs", "fn i() {}");
    for folder in [
        "node_modules",
        "target",
        "bin",
        "obj",
        "dist",
        ".sqlx",
        "venv",
        "site-packages",
        ".hidden",
    ] {
        write(dir.path(), &format!("{folder}/skipped.rs"), "fn s() {}");
        write(
            dir.path(),
            &format!("pkg/{folder}/skipped.ts"),
            "export const s = 1;",
        );
    }
    write(dir.path(), "binary/kept.rs", "fn k() {}");
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(paths(&scan), vec!["binary/kept.rs", "kept.rs"]);
    assert_eq!(scan.skipped, 0);
}

#[cfg(unix)]
#[test]
fn symbolic_links_are_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "real/a.rs", "fn a() {}");
    std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("linked")).unwrap();
    std::os::unix::fs::symlink(dir.path().join("real/a.rs"), dir.path().join("b.rs")).unwrap();
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(paths(&scan), vec!["real/a.rs"]);
}

#[test]
fn a_file_just_over_the_size_limit_is_skipped_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "at.rs", &"a".repeat(100));
    write(dir.path(), "over.rs", &"a".repeat(101));
    let source = FsCodeSource::with_limits(10, 100);
    let scan = source.scan(dir.path()).unwrap();
    assert_eq!(paths(&scan), vec!["at.rs"]);
    assert_eq!(scan.skipped, 1);
    assert!(source.read(dir.path(), "at.rs").unwrap().is_some());
    write(dir.path(), "at.rs", &"a".repeat(101));
    assert!(source.read(dir.path(), "at.rs").is_err());
}

#[test]
fn files_beyond_the_file_limit_are_skipped_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a", "b", "c", "d"] {
        write(dir.path(), &format!("{name}.rs"), "fn f() {}");
    }
    let scan = FsCodeSource::with_limits(3, 1000).scan(dir.path()).unwrap();
    assert_eq!(paths(&scan), vec!["a.rs", "b.rs", "c.rs"]);
    assert_eq!(scan.skipped, 1);
    let all = FsCodeSource::with_limits(4, 1000).scan(dir.path()).unwrap();
    assert_eq!((all.files.len(), all.skipped), (4, 0));
}

#[test]
fn generated_and_minified_files_are_skipped_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "kept.ts", "export const k = 1;\n");
    write(
        dir.path(),
        "schema.ts",
        "/** This file was auto-generated by openapi-typescript. Do not make direct changes. */\nexport type S = 1;\n",
    );
    write(
        dir.path(),
        "Designer.cs",
        "// <auto-generated>\n//     This code was generated by a tool.\n// </auto-generated>\nclass D { }\n",
    );
    write(
        dir.path(),
        "service_pb2.py",
        "# Generated by the protocol buffer compiler.  DO NOT EDIT!\nDESCRIPTOR = 1\n",
    );
    write(dir.path(), "gen.rs", "// @generated\nfn g() {}\n");
    write(dir.path(), "bundle.min.js", "var a=1;");
    write(
        dir.path(),
        "late.rs",
        &format!("{}// @generated\nfn l() {{}}\n", "// filler\n".repeat(200)),
    );
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(paths(&scan), vec!["kept.ts", "late.rs"]);
    assert_eq!(scan.skipped, 5);
}

#[test]
fn cargo_manifests_name_the_packages_and_their_folders() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n",
    );
    write(
        dir.path(),
        "crates/app/Cargo.toml",
        "[package]\nname = \"nullradix-app\"\nversion = \"1.0.0\"\n",
    );
    write(dir.path(), "crates/app/src/lib.rs", "fn a() {}");
    write(dir.path(), "crates/broken/Cargo.toml", "not toml [");
    write(dir.path(), "Cargo.toml.bak", "[package]\nname = \"x\"\n");
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(scan.packages.len(), 1);
    assert_eq!(scan.packages[0].dir, "crates/app");
    assert_eq!(scan.packages[0].name, "nullradix-app");
}

#[test]
fn a_missing_root_is_an_error_and_a_missing_file_is_none() {
    let dir = tempfile::tempdir().unwrap();
    let source = FsCodeSource::default();
    assert!(source.scan(&dir.path().join("absent")).is_err());
    assert_eq!(source.read(dir.path(), "gone.rs").unwrap(), None);
    write(dir.path(), "sub/a.rs", "fn a() {}");
    assert_eq!(
        source.read(dir.path(), "sub/a.rs").unwrap(),
        Some(b"fn a() {}".to_vec())
    );
    assert_eq!(source.read(dir.path(), "sub").unwrap(), None);
    assert!(source.read(dir.path(), "../escape.rs").is_err());
    assert!(source.read(dir.path(), "/absolute.rs").is_err());
}

#[test]
fn head_follows_a_branch_a_detached_commit_and_packed_refs() {
    let dir = tempfile::tempdir().unwrap();
    let source = FsCodeSource::default();
    assert!(source.head(dir.path()).is_err());
    let commit = "0123456789abcdef0123456789abcdef01234567";
    let newer = "fedcba9876543210fedcba9876543210fedcba98";
    write(dir.path(), ".git/HEAD", "ref: refs/heads/main\n");
    let unborn = source.head(dir.path()).unwrap();
    assert_eq!(unborn.commit, None);
    write(
        dir.path(),
        ".git/packed-refs",
        &format!("# pack\n{commit} refs/heads/main\n"),
    );
    let packed = source.head(dir.path()).unwrap();
    assert_eq!(packed.commit.as_deref(), Some(commit));
    write(dir.path(), ".git/refs/heads/main", &format!("{newer}\n"));
    let loose = source.head(dir.path()).unwrap();
    assert_eq!(loose.commit.as_deref(), Some(newer));
    assert_ne!(loose.fingerprint, packed.fingerprint);
    write(dir.path(), ".git/HEAD", &format!("{commit}\n"));
    let detached = source.head(dir.path()).unwrap();
    assert_eq!(detached.commit.as_deref(), Some(commit));
    assert_ne!(detached.fingerprint, loose.fingerprint);
}

#[test]
fn the_git_index_moves_the_fingerprint() {
    let dir = tempfile::tempdir().unwrap();
    let source = FsCodeSource::default();
    write(dir.path(), ".git/HEAD", "ref: refs/heads/main\n");
    let before = source.head(dir.path()).unwrap();
    assert_eq!(source.head(dir.path()).unwrap(), before);
    write(dir.path(), ".git/index", "staged");
    let after = source.head(dir.path()).unwrap();
    assert_ne!(after.fingerprint, before.fingerprint);
    assert_eq!(after.commit, before.commit);
}

#[test]
fn a_gitdir_file_points_to_the_real_git_folder() {
    let dir = tempfile::tempdir().unwrap();
    let commit = "0123456789abcdef0123456789abcdef01234567";
    write(dir.path(), "work/meta/HEAD", &format!("{commit}\n"));
    write(dir.path(), "work/.git", "gitdir: meta\n");
    let head = FsCodeSource::default()
        .head(&dir.path().join("work"))
        .unwrap();
    assert_eq!(head.commit.as_deref(), Some(commit));
}

#[test]
fn a_checkout_on_another_machine_is_refused_unless_its_host_is_listed() {
    let source = FsCodeSource::default();
    for root in [
        "//server/share/repo",
        "\\\\server\\share\\repo",
        "//./pipe/x",
    ] {
        let root = Path::new(root);
        for message in [
            source.scan(root).unwrap_err().to_string(),
            source.read(root, "a.rs").unwrap_err().to_string(),
            source.head(root).unwrap_err().to_string(),
        ] {
            assert!(message.contains("another machine"), "{root:?}: {message}");
        }
    }
    let listed = FsCodeSource::default().with_shares(NetworkShares::new(["server"]));
    let message = listed
        .scan(Path::new("//server/share/repo"))
        .unwrap_err()
        .to_string();
    assert!(!message.contains("another machine"), "{message}");
}

/// Makes a link to `target`; a junction on Windows, which needs no special right.
fn link(target: &Path, at: &Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, at);
    #[cfg(windows)]
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(at)
        .arg(target)
        .output()
        .map(|output| output.status)
        .and_then(|status| {
            status
                .success()
                .then_some(())
                .ok_or_else(|| std::io::Error::other("mklink failed"))
        });
    made.is_ok()
}

#[test]
fn a_folder_link_out_of_the_checkout_is_not_walked() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    write(&root, "src/a.rs", "fn a() {}");
    write(dir.path(), "outside/secret.rs", "fn secret() {}");
    // a folder link always works, as a junction on Windows; this cannot pass by skipping
    assert!(
        link(&dir.path().join("outside"), &root.join("linked")),
        "no folder link possible"
    );
    let scan = FsCodeSource::default().scan(&root).unwrap();
    assert_eq!(paths(&scan), vec!["src/a.rs"]);
}

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

fn head_of(root: &Path) -> Option<String> {
    FsCodeSource::default().head(root).unwrap().commit
}

#[test]
fn a_ref_that_leaves_the_git_folder_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    write(dir.path(), "outside.txt", COMMIT);
    write(&root, ".git/refs/heads/main", COMMIT);
    for reference in [
        "../../outside.txt".to_owned(),
        "refs/../../../outside.txt".to_owned(),
        dir.path()
            .join("outside.txt")
            .to_string_lossy()
            .into_owned(),
        r"refs\..\..\..\outside.txt".to_owned(),
        "//server/share/refs/heads/main".to_owned(),
        "heads/main".to_owned(),
    ] {
        write(&root, ".git/HEAD", &format!("ref: {reference}\n"));
        assert_eq!(head_of(&root), None, "{reference}");
    }
    write(&root, ".git/HEAD", "ref: refs/heads/main\n");
    assert_eq!(head_of(&root).as_deref(), Some(COMMIT));
}

#[test]
fn a_gitdir_on_another_machine_or_a_device_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    write(dir.path(), "elsewhere/HEAD", COMMIT);
    write(&root, "meta/HEAD", COMMIT);
    let source = FsCodeSource::default();
    for target in [
        "//server/share/meta",
        r"\\server\share\meta",
        "//./pipe/meta",
    ] {
        write(&root, ".git", &format!("gitdir: {target}\n"));
        assert!(source.head(&root).is_err(), "{target}");
    }
    // inside the checkout, and absolute on this machine, both work
    write(&root, ".git", "gitdir: meta\n");
    assert_eq!(source.head(&root).unwrap().commit.as_deref(), Some(COMMIT));
    let absolute = dir.path().join("elsewhere").to_string_lossy().into_owned();
    write(&root, ".git", &format!("gitdir: {absolute}\n"));
    assert_eq!(source.head(&root).unwrap().commit.as_deref(), Some(COMMIT));
}

#[test]
fn a_gitdir_through_a_folder_link_is_followed_to_its_real_place() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    write(dir.path(), "elsewhere/HEAD", COMMIT);
    fs::create_dir_all(&root).unwrap();
    assert!(
        link(&dir.path().join("elsewhere"), &root.join("meta")),
        "no folder link possible"
    );
    write(&root, ".git", "gitdir: meta\n");
    let head = FsCodeSource::default().head(&root).unwrap();
    assert_eq!(head.commit.as_deref(), Some(COMMIT));
}

#[test]
fn git_files_are_read_up_to_a_bound_only() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    write(root, ".git/HEAD", "ref: refs/heads/main\n");
    // the commit sits behind more blanks than a line of git ever holds
    write(
        root,
        ".git/refs/heads/main",
        &format!("{}{COMMIT}", " ".repeat(5000)),
    );
    assert_eq!(head_of(root), None);
    std::fs::remove_file(root.join(".git/refs/heads/main")).unwrap();
    let filler = "# ".repeat(5 * 1024 * 1024);
    write(
        root,
        ".git/packed-refs",
        &format!("{filler}\n{COMMIT} refs/heads/main\n"),
    );
    assert_eq!(head_of(root), None, "behind the bound of packed-refs");
    write(root, ".git/HEAD", &format!("{}{COMMIT}", " ".repeat(5000)));
    assert_eq!(head_of(root), None);
}

#[test]
fn git_files_that_are_links_or_folders_are_not_read() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    write(dir.path(), "real/HEAD", COMMIT);
    write(&root, ".git/refs/heads/main/inner", "x");
    write(&root, ".git/HEAD", "ref: refs/heads/main\n");
    // a ref that is a folder is no commit
    assert_eq!(head_of(&root), None);
    std::fs::remove_file(root.join(".git/HEAD")).unwrap();
    // a folder link where HEAD should be; a junction on Windows
    assert!(
        link(&dir.path().join("real"), &root.join(".git").join("HEAD")),
        "no folder link possible"
    );
    assert_eq!(head_of(&root), None);
}

#[cfg(unix)]
#[test]
fn a_head_that_is_a_link_to_a_device_does_not_stall_the_reader() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join(".git")).unwrap();
    std::os::unix::fs::symlink("/dev/zero", dir.path().join(".git/HEAD")).unwrap();
    assert_eq!(head_of(dir.path()), None);
}

#[test]
fn bin_folders_below_a_src_folder_hold_sources_and_others_hold_build_output() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "src/bin/tool.rs", "fn main() {}");
    write(dir.path(), "crates/app/src/bin/other.rs", "fn main() {}");
    write(dir.path(), "bin/built.rs", "fn built() {}");
    write(dir.path(), "crates/app/bin/built.rs", "fn built() {}");
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(
        paths(&scan),
        vec!["crates/app/src/bin/other.rs", "src/bin/tool.rs"]
    );
}

fn rename(dir: &str, alias: &str, package: &str) -> CodeRename {
    CodeRename {
        dir: dir.to_owned(),
        alias: alias.to_owned(),
        package: package.to_owned(),
    }
}

#[test]
fn renamed_dependencies_of_every_kind_are_found_also_through_the_workspace() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "Cargo.toml",
        "[workspace]\nmembers = [\"crates/*\"]\n[workspace.dependencies]\nshared = { package = \"real-crate\", path = \"crates/real\" }\nplain = { path = \"crates/plain\" }\n",
    );
    write(
        dir.path(),
        "crates/app/Cargo.toml",
        "[package]\nname = \"app\"\n[dependencies]\nfoo = { package = \"bar\", path = \"../bar\" }\nshared = { workspace = true }\nplain = { workspace = true }\nsame = { package = \"same\", version = \"1\" }\nsimple = \"1\"\n[dev-dependencies]\nbaz-x = { package = \"bar-y\", path = \"../by\" }\n[target.'cfg(unix)'.build-dependencies]\nu = { package = \"unixy\", path = \"../u\" }\n[dependencies.long]\npackage = \"longer\"\npath = \"../l\"\n",
    );
    write(
        dir.path(),
        "crates/other/Cargo.toml",
        "[package]\nname = \"other\"\n[dependencies]\nshared = { workspace = true }\n",
    );
    write(dir.path(), "crates/app/src/lib.rs", "fn a() {}");
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(
        scan.workspace.renames(),
        [
            rename("crates/app", "baz_x", "bar_y"),
            rename("crates/app", "foo", "bar"),
            rename("crates/app", "long", "longer"),
            rename("crates/app", "shared", "real_crate"),
            rename("crates/app", "u", "unixy"),
            rename("crates/other", "shared", "real_crate"),
        ]
    );
    assert_eq!(scan.packages.len(), 2, "the workspace root is no package");
}

#[test]
fn a_repository_has_at_most_so_many_renamed_dependencies() {
    let dir = tempfile::tempdir().unwrap();
    let mut manifest = String::from("[package]\nname = \"many\"\n[dependencies]\n");
    for number in 0..=10_000 {
        writeln!(
            manifest,
            "d{number} = {{ package = \"p{number}\", version = \"1\" }}"
        )
        .unwrap();
    }
    write(dir.path(), "Cargo.toml", &manifest);
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(scan.workspace.renames().len(), 10_000);
}

fn npm(name: &str, entry: &str, subpaths: &[(&str, &str)]) -> NpmPackage {
    NpmPackage {
        name: name.to_owned(),
        entry: entry.to_owned(),
        subpaths: subpaths
            .iter()
            .map(|(key, module)| ((*key).to_owned(), (*module).to_owned()))
            .collect(),
    }
}

#[test]
fn npm_workspace_packages_are_members_listed_by_a_package_json_with_a_source_entry() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{ "name": "root", "workspaces": ["sdk/*", "web", "!sdk/skip", "./libs/"] }"#,
    );
    write(
        dir.path(),
        "sdk/theme/package.json",
        r#"{ "name": "@x/theme-sdk", "main": "./dist/index.js", "types": "./dist/index.d.ts",
            "exports": { ".": { "types": "./dist/index.d.ts", "default": "./dist/index.js" },
                         "./parts": { "types": "./dist/parts.d.ts", "default": "./dist/parts.js" },
                         "./gone": "./dist/gone.js", "./wild/*": "./dist/*.js" } }"#,
    );
    write(dir.path(), "sdk/theme/src/index.ts", "export const a = 1;");
    write(dir.path(), "sdk/theme/src/parts.ts", "export const b = 1;");
    write(
        dir.path(),
        "sdk/skip/package.json",
        r#"{ "name": "@x/skip" }"#,
    );
    write(dir.path(), "sdk/skip/src/index.ts", "export const c = 1;");
    write(
        dir.path(),
        "sdk/empty/package.json",
        r#"{ "name": "@x/empty", "main": "dist/index.js" }"#,
    );
    write(
        dir.path(),
        "tools/other/package.json",
        r#"{ "name": "@x/other" }"#,
    );
    write(
        dir.path(),
        "tools/other/src/index.ts",
        "export const d = 1;",
    );
    write(
        dir.path(),
        "web/package.json",
        r#"{ "name": "web", "main": "src/main.tsx" }"#,
    );
    write(dir.path(), "web/src/main.tsx", "export const e = 1;");
    write(
        dir.path(),
        "libs/lib/package.json",
        r#"{ "name": "lib", "main": "index.js" }"#,
    );
    write(dir.path(), "libs/package.json", r#"{ "name": "libs" }"#);
    write(dir.path(), "libs/index.js", "exports.f = 1;");
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(
        scan.workspace.npm_packages(),
        [
            npm(
                "@x/theme-sdk",
                "sdk/theme/src",
                &[("parts", "sdk/theme/src/parts")]
            ),
            npm("libs", "libs", &[]),
            npm("web", "web/src/main", &[]),
        ]
    );
}

#[test]
fn a_workspaces_object_and_a_default_entry_are_understood() {
    let dir = tempfile::tempdir().unwrap();
    write(
        dir.path(),
        "package.json",
        r#"{ "workspaces": { "packages": ["libs/**"] } }"#,
    );
    write(dir.path(), "libs/a/b/package.json", r#"{ "name": "deep" }"#);
    write(dir.path(), "libs/a/b/src/index.ts", "export const a = 1;");
    write(
        dir.path(),
        "libs/c/package.json",
        r#"{ "name": "src-main", "exports": "./src/x.ts" }"#,
    );
    write(dir.path(), "libs/c/src/x.ts", "export const a = 1;");
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(
        scan.workspace.npm_packages(),
        [
            npm("deep", "libs/a/b/src", &[]),
            npm("src-main", "libs/c/src/x", &[])
        ]
    );
}

#[test]
fn a_workspaces_list_is_read_up_to_its_bound() {
    let list = |matching_at: usize| {
        let mut patterns: Vec<String> = (0..matching_at).map(|n| format!("\"none{n}\"")).collect();
        patterns.push("\"pkg/a\"".to_owned());
        format!("{{ \"workspaces\": [{}] }}", patterns.join(", "))
    };
    let members = |matching_at: usize| {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "package.json", &list(matching_at));
        write(dir.path(), "pkg/a/package.json", r#"{ "name": "a" }"#);
        write(dir.path(), "pkg/a/src/index.ts", "export const a = 1;");
        FsCodeSource::default()
            .scan(dir.path())
            .unwrap()
            .workspace
            .npm_packages()
            .len()
    };
    assert_eq!(members(199), 1);
    assert_eq!(members(200), 0);
}

#[test]
fn a_package_exports_at_most_so_many_subpaths() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "package.json", r#"{ "workspaces": ["p"] }"#);
    let mut exports = Vec::new();
    for number in 0..=1000 {
        exports.push(format!("\"./s{number}\": \"./src/s{number}.ts\""));
        write(
            dir.path(),
            &format!("p/src/s{number}.ts"),
            "export const a = 1;",
        );
    }
    write(dir.path(), "p/src/index.ts", "export const a = 1;");
    write(
        dir.path(),
        "p/package.json",
        &format!(
            "{{ \"name\": \"p\", \"exports\": {{ \".\": \"./src/index.ts\", {} }} }}",
            exports.join(", ")
        ),
    );
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(scan.workspace.npm_packages()[0].subpaths.len(), 1000);
}

#[test]
fn a_manifest_is_read_up_to_a_bound() {
    let dir = tempfile::tempdir().unwrap();
    let filler = "# padding\n".repeat(120_000);
    write(
        dir.path(),
        "Cargo.toml",
        &format!("{filler}[package]\nname = \"late\"\n"),
    );
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert!(scan.packages.is_empty(), "the name sits past the bound");
}

#[test]
fn a_relative_gitdir_may_climb_out_of_the_checkout_like_a_submodule() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "super/.git/modules/sub/HEAD", COMMIT);
    write(
        dir.path(),
        "super/sub/.git",
        "gitdir: ../.git/modules/sub
",
    );
    let head = FsCodeSource::default()
        .head(&dir.path().join("super").join("sub"))
        .unwrap();
    assert_eq!(head.commit.as_deref(), Some(COMMIT));
    // a target that does not exist is no git folder
    write(
        dir.path(),
        "super/lost/.git",
        "gitdir: ../.git/modules/lost
",
    );
    assert!(
        FsCodeSource::default()
            .head(&dir.path().join("super").join("lost"))
            .is_err()
    );
}

#[test]
fn a_linked_worktree_reads_its_branch_from_the_common_folder() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "main/.git/refs/heads/feature", COMMIT);
    write(
        dir.path(),
        "main/.git/worktrees/w/HEAD",
        "ref: refs/heads/feature
",
    );
    write(
        dir.path(),
        "main/.git/worktrees/w/commondir",
        "../..
",
    );
    write(
        dir.path(),
        "linked/.git",
        "gitdir: ../main/.git/worktrees/w
",
    );
    let head = FsCodeSource::default()
        .head(&dir.path().join("linked"))
        .unwrap();
    assert_eq!(head.commit.as_deref(), Some(COMMIT));
    // a commondir on another machine is not followed
    write(
        dir.path(),
        "main/.git/worktrees/w/commondir",
        "//server/share/.git
",
    );
    let head = FsCodeSource::default()
        .head(&dir.path().join("linked"))
        .unwrap();
    assert_eq!(head.commit, None);
}

fn npm_names(dir: &tempfile::TempDir) -> Vec<String> {
    FsCodeSource::default()
        .scan(dir.path())
        .unwrap()
        .workspace
        .npm_packages()
        .iter()
        .map(|package| package.name.clone())
        .collect()
}

#[test]
fn all_patterns_of_a_repository_share_a_budget_of_comparisons() {
    let members = |count: usize| {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "package.json",
            &format!("{{ \"workspaces\": [\"{}\"] }}", "?".repeat(60)),
        );
        for number in 0..count {
            let folder = format!("m{number:04}{}", "x".repeat(55));
            write(
                dir.path(),
                &format!("{folder}/package.json"),
                &format!("{{ \"name\": \"p{number}\" }}"),
            );
            write(
                dir.path(),
                &format!("{folder}/src/index.ts"),
                "export const a = 1;",
            );
        }
        let scan = FsCodeSource::default().scan(dir.path()).unwrap();
        (scan.workspace.npm_packages().len(), scan.skipped)
    };
    assert_eq!(members(268), (268, 0));
    assert_eq!(members(269), (268, 0), "no source file is left out");
    assert_eq!(members(271), (268, 0));
}

#[test]
fn a_workspace_pattern_is_read_up_to_a_length() {
    let members = |stars: usize| {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "package.json",
            &format!("{{ \"workspaces\": [\"{}a\"] }}", "*".repeat(stars)),
        );
        write(dir.path(), "a/package.json", r#"{ "name": "a" }"#);
        write(dir.path(), "a/src/index.ts", "export const a = 1;");
        npm_names(&dir)
    };
    assert_eq!(members(255), ["a"]);
    assert!(members(256).is_empty());
}

#[test]
fn only_so_many_manifests_count_as_workspace_roots() {
    let dir = tempfile::tempdir().unwrap();
    for number in 0..=20 {
        write(
            dir.path(),
            &format!("r{number:02}/package.json"),
            r#"{ "workspaces": ["pkg"] }"#,
        );
        write(
            dir.path(),
            &format!("r{number:02}/pkg/package.json"),
            &format!("{{ \"name\": \"p{number:02}\" }}"),
        );
        write(
            dir.path(),
            &format!("r{number:02}/pkg/src/index.ts"),
            "export const a = 1;",
        );
    }
    let names = npm_names(&dir);
    assert_eq!(names.len(), 20);
    assert!(!names.contains(&"p20".to_owned()));
}

#[test]
fn only_so_many_package_manifests_are_read() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "package.json", r#"{ "workspaces": ["z/*"] }"#);
    for number in 0..2000 {
        write(
            dir.path(),
            &format!("z/{number:04}/package.json"),
            &format!("{{ \"name\": \"p{number:04}\", \"main\": \"i.ts\" }}"),
        );
        write(
            dir.path(),
            &format!("z/{number:04}/i.ts"),
            "export const a = 1;",
        );
    }
    let names = npm_names(&dir);
    assert_eq!(names.len(), 1999, "the root took one of the 2000");
    assert!(!names.contains(&"p1999".to_owned()));
}

#[test]
fn an_export_names_at_most_so_many_files() {
    let entry = |missing: usize| {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "package.json", r#"{ "workspaces": ["p"] }"#);
        let mut files: Vec<String> = (0..missing).map(|n| format!("\"./gone{n}.ts\"")).collect();
        files.push("\"./real.ts\"".to_owned());
        write(
            dir.path(),
            "p/package.json",
            &format!(
                "{{ \"name\": \"p\", \"exports\": {{ \".\": [{}] }} }}",
                files.join(", ")
            ),
        );
        write(dir.path(), "p/real.ts", "export const a = 1;");
        FsCodeSource::default()
            .scan(dir.path())
            .unwrap()
            .workspace
            .npm_import("p")
            .map(str::to_owned)
    };
    assert_eq!(entry(63).as_deref(), Some("p/real"));
    assert_eq!(entry(64), None);
}

#[test]
fn an_entry_outside_the_package_is_not_followed() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "package.json", r#"{ "workspaces": ["p"] }"#);
    write(
        dir.path(),
        "p/package.json",
        r#"{ "name": "p", "main": "../other/src/index.ts" }"#,
    );
    write(dir.path(), "other/src/index.ts", "export const a = 1;");
    assert!(npm_names(&dir).is_empty());
}

#[test]
fn export_conditions_are_tried_in_their_order_not_by_name() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "package.json", r#"{ "workspaces": ["p"] }"#);
    write(
        dir.path(),
        "p/package.json",
        r#"{ "name": "p", "exports": { ".": { "default": "./by_default.ts", "import": "./by_import.ts", "custom": "./by_custom.ts" } } }"#,
    );
    for file in ["by_default", "by_import", "by_custom"] {
        write(dir.path(), &format!("p/{file}.ts"), "export const a = 1;");
    }
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(scan.workspace.npm_import("p"), Some("p/by_import"));
}

#[test]
fn wildcard_exports_take_no_subpath_slot() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), "package.json", r#"{ "workspaces": ["p"] }"#);
    let wildcards: Vec<String> = (0..1000)
        .map(|n| format!("\"./a{n:04}/*\": \"./src/*.ts\""))
        .collect();
    write(
        dir.path(),
        "p/package.json",
        &format!(
            "{{ \"name\": \"p\", \"exports\": {{ \".\": \"./src/index.ts\", {}, \"./real\": \"./src/real.ts\" }} }}",
            wildcards.join(", ")
        ),
    );
    write(dir.path(), "p/src/index.ts", "export const a = 1;");
    write(dir.path(), "p/src/real.ts", "export const b = 1;");
    let scan = FsCodeSource::default().scan(dir.path()).unwrap();
    assert_eq!(scan.workspace.npm_import("p/real"), Some("p/src/real"));
}
