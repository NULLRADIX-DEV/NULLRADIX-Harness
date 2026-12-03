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
    // not even a method of the repository's own type is reached by its bare name
    assert_eq!(mapped.target(run, EdgeKind::Calls, "tag"), None);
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

#[test]
fn a_len_on_an_unknown_receiver_stays_open_while_self_len_resolves_exactly() {
    let files = [
        (
            "crates/app/src/flights.rs",
            "pub struct Flights;
impl Flights {
    pub fn len(&self) -> usize { 0 }
    pub fn size(&self) -> usize { self.len() }
}
",
        ),
        (
            "crates/store/src/x.rs",
            "fn run(values: Vec<u8>) -> usize { values.len() }
",
        ),
    ];
    let mapped = map(&files);
    assert_eq!(
        mapped.target("nullradix_store::x::run", EdgeKind::Calls, "len"),
        None
    );
    assert_eq!(
        mapped.target(
            "nullradix_app::flights::Flights::size",
            EdgeKind::Calls,
            "len"
        ),
        Some((
            "nullradix_app::flights::Flights::len".to_owned(),
            Resolution::Exact
        ))
    );
    // the call on the unknown receiver is kept by its bare name, with no path
    let parsed = support::parse(files[1].0, files[1].1);
    assert_eq!(
        support::edges(&parsed, "nullradix_store::x::run", EdgeKind::Calls),
        vec![support::edge("len", None)]
    );
}

#[test]
fn a_typescript_set_field_has_does_not_bind_to_the_has_of_its_own_class() {
    let code = "export class Store {
  selected = new Set<number>();
  has(id: number) { return this.selected.has(id); }
  check() { return this.has(1); }
}
";
    let parsed = support::parse("web/src/store.ts", code);
    assert_eq!(
        support::edges(&parsed, "web/src/store::Store::has", EdgeKind::Calls),
        vec![support::edge("has", None)]
    );
    let mapped = map(&[("web/src/store.ts", code)]);
    assert_eq!(
        mapped.target("web/src/store::Store::has", EdgeKind::Calls, "has"),
        None
    );
    // the receiver `this` itself is the class
    assert_eq!(
        mapped.target("web/src/store::Store::check", EdgeKind::Calls, "has"),
        Some(("web/src/store::Store::has".to_owned(), Resolution::Exact))
    );
}

#[test]
fn an_impl_of_a_foreign_trait_named_like_a_local_one_is_no_by_name_target() {
    let mapped = map(&[
        (
            "crates/app/src/visit.rs",
            "pub trait Visit { fn go(&self); }
",
        ),
        (
            "crates/store/src/probe.rs",
            "impl tracing::field::Visit for Probe { fn record_str(&self) {} }
",
        ),
        (
            "crates/store/src/user.rs",
            "use super::*;
fn run() { record_str(); }
",
        ),
    ]);
    assert_eq!(
        mapped.target("nullradix_store::user::run", EdgeKind::Calls, "record_str"),
        None
    );
}
