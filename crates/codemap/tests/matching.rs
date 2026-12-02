#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail loudly"
)]

mod support;

use nullradix_domain::{EdgeKind, Resolution};
use support::map;

const ID: &str = "pub struct Id;\nimpl Clone for Id { fn clone(&self) -> Self { Id } }\nimpl Id { pub fn tag(&self) {} }\n";

#[test]
fn a_clone_on_an_unknown_receiver_is_not_the_one_impl_clone_of_the_repository() {
    let mapped = map(&[
        ("crates/app/src/id.rs", ID),
        (
            "crates/store/src/x.rs",
            "fn run(value: Thing) { value.clone(); value.tag(); }\n",
        ),
    ]);
    let run = "nullradix_store::x::run";
    assert_eq!(mapped.target(run, EdgeKind::Calls, "clone"), None);
    // a method of the repository's own type still matches by its name
    assert_eq!(
        mapped.target(run, EdgeKind::Calls, "tag"),
        Some(("nullradix_app::id::Id::tag".to_owned(), Resolution::ByName))
    );
}

#[test]
fn a_typescript_class_extending_error_does_not_extend_a_rust_error() {
    let mapped = map(&[
        ("crates/app/src/error.rs", "pub struct Error;\n"),
        (
            "web/src/failure.ts",
            "export class Failure extends Error {}\n",
        ),
        (
            "crates/app/src/other.rs",
            "use crate::error::Error;\npub trait Failing: Error {}\n",
        ),
    ]);
    assert_eq!(
        mapped.target("web/src/failure::Failure", EdgeKind::Extends, "Error"),
        None
    );
    assert_eq!(
        mapped.target("nullradix_app::other::Failing", EdgeKind::Extends, "Error"),
        Some(("nullradix_app::error::Error".to_owned(), Resolution::Exact))
    );
}

#[test]
fn a_path_into_a_module_that_does_not_exist_stays_open() {
    let mapped = map(&[
        ("crates/app/src/a.rs", "pub fn run() {}\n"),
        (
            "crates/store/src/x.rs",
            "use nullradix_app::gone;\nfn go() { gone::run(); }\n",
        ),
    ]);
    assert_eq!(
        mapped.target("nullradix_store::x::go", EdgeKind::Calls, "run"),
        None
    );
}
