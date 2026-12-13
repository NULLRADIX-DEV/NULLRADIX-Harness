#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod support;

use nullradix_domain::{ParsedFile, symbol_body_hash};
use support::parse;

fn hash_of(file: &ParsedFile, name: &str) -> String {
    file.symbols
        .iter()
        .find(|symbol| symbol.name == name)
        .unwrap_or_else(|| panic!("no symbol {name}"))
        .body_hash
        .clone()
}

/// Two definitions `alpha` and `beta` in one file; the text of each is given in full.
struct Case {
    path: &'static str,
    alpha: &'static str,
    alpha_changed: &'static str,
    beta: &'static str,
    beta_changed: &'static str,
}

fn file(case: &Case, alpha: &str, beta: &str, lead: &str) -> ParsedFile {
    let code = match case.path.rsplit('.').next() {
        Some("cs") => format!("{lead}class Box\n{{\n{alpha}\n{beta}\n}}\n"),
        _ => format!("{lead}{alpha}\n\n{beta}\n"),
    };
    parse(case.path, &code)
}

fn check(case: &Case) {
    let base = file(case, case.alpha, case.beta, "");
    // the hash is the SHA-256 of the bytes of the definition
    assert_eq!(
        hash_of(&base, "alpha"),
        symbol_body_hash(case.alpha.trim().as_bytes()),
        "{}",
        case.path
    );
    assert_ne!(hash_of(&base, "alpha"), hash_of(&base, "beta"));

    let alpha_edited = file(case, case.alpha_changed, case.beta, "");
    assert_ne!(
        hash_of(&base, "alpha"),
        hash_of(&alpha_edited, "alpha"),
        "{}: a changed body changes the hash",
        case.path
    );
    assert_eq!(
        hash_of(&base, "beta"),
        hash_of(&alpha_edited, "beta"),
        "{}: another symbol changing leaves the hash alone",
        case.path
    );

    let beta_edited = file(case, case.alpha, case.beta_changed, "");
    assert_eq!(hash_of(&base, "alpha"), hash_of(&beta_edited, "alpha"));
    assert_ne!(hash_of(&base, "beta"), hash_of(&beta_edited, "beta"));

    // lines added above move the definition and keep its hash
    let moved = file(case, case.alpha, case.beta, "\n\n");
    assert_eq!(hash_of(&base, "alpha"), hash_of(&moved, "alpha"));
    assert_eq!(hash_of(&base, "beta"), hash_of(&moved, "beta"));
}

#[test]
fn rust_body_hashes_follow_the_body_of_each_definition() {
    check(&Case {
        path: "src/lib.rs",
        alpha: "fn alpha() -> u32 {\n    1\n}",
        alpha_changed: "fn alpha() -> u32 {\n    2\n}",
        beta: "fn beta() -> u32 {\n    3\n}",
        beta_changed: "fn beta() -> u32 {\n    4\n}",
    });
}

#[test]
fn script_body_hashes_follow_the_body_of_each_definition() {
    check(&Case {
        path: "src/box.ts",
        alpha: "function alpha() {\n  return 1;\n}",
        alpha_changed: "function alpha() {\n  return 2;\n}",
        beta: "function beta() {\n  return 3;\n}",
        beta_changed: "function beta() {\n  return 4;\n}",
    });
}

#[test]
fn csharp_body_hashes_follow_the_body_of_each_definition() {
    check(&Case {
        path: "src/Box.cs",
        alpha: "    public int alpha()\n    {\n        return 1;\n    }",
        alpha_changed: "    public int alpha()\n    {\n        return 2;\n    }",
        beta: "    public int beta()\n    {\n        return 3;\n    }",
        beta_changed: "    public int beta()\n    {\n        return 4;\n    }",
    });
}

#[test]
fn python_body_hashes_follow_the_body_of_each_definition() {
    check(&Case {
        path: "src/acme/box.py",
        alpha: "def alpha():\n    return 1",
        alpha_changed: "def alpha():\n    return 2",
        beta: "def beta():\n    return 3",
        beta_changed: "def beta():\n    return 4",
    });
}

#[test]
fn a_container_hash_covers_the_definitions_inside() {
    let before = parse(
        "src/lib.rs",
        "mod outer {\n    fn inner() -> u32 {\n        1\n    }\n}\n",
    );
    let after = parse(
        "src/lib.rs",
        "mod outer {\n    fn inner() -> u32 {\n        2\n    }\n}\n",
    );
    assert_ne!(hash_of(&before, "outer"), hash_of(&after, "outer"));
    assert_ne!(hash_of(&before, "inner"), hash_of(&after, "inner"));
}
