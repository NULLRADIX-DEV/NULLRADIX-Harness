#![allow(clippy::unwrap_used, reason = "integration tests fail loudly")]

use std::path::Path;
use std::process::Output;

mod common;

use common::{Daemon, nullradix};

fn run(home: &Path, args: &[&str]) -> Output {
    nullradix(home).args(args).output().unwrap()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

#[test]
fn templates_list_the_global_ones_and_those_of_a_project_by_key_or_name() {
    let home = nullradix_testkit::tempdir();
    let _daemon = Daemon::start(home.path());
    assert!(
        run(home.path(), &["project", "create", "ARC", "Arches"])
            .status
            .success()
    );

    let global = run(home.path(), &["team", "templates", "--json"]);
    assert!(global.status.success(), "{}", stderr(&global));
    let items: serde_json::Value = serde_json::from_slice(&global.stdout).unwrap();
    assert_eq!(items[0]["name"], "default");
    assert_eq!(items[0]["isDefault"], true);
    assert!(items[0]["projectId"].is_null());

    let table = run(home.path(), &["team", "templates"]);
    assert!(table.status.success(), "{}", stderr(&table));
    let text = stdout(&table);
    assert!(text.starts_with("NAME"), "{text}");
    assert!(text.contains("default  global  yes"), "{text}");

    for wanted in ["arc", "Arches"] {
        let output = run(home.path(), &["team", "templates", "--project", wanted]);
        assert!(output.status.success(), "{wanted}: {}", stderr(&output));
        assert!(stdout(&output).contains("default"), "{wanted}");
    }
    let unknown = run(home.path(), &["team", "templates", "--project", "NOPE"]);
    assert!(!unknown.status.success());
    assert!(stderr(&unknown).contains("no project has the id, key or name NOPE"));
}

#[test]
fn by_default_sets_the_global_switch_and_a_project_override_and_removes_it() {
    let home = nullradix_testkit::tempdir();
    let _daemon = Daemon::start(home.path());
    assert!(
        run(home.path(), &["project", "create", "ARC", "Arches"])
            .status
            .success()
    );

    let on = run(home.path(), &["team", "by-default", "on"]);
    assert!(on.status.success(), "{}", stderr(&on));
    assert_eq!(
        stdout(&on),
        "Team by default for all projects: on; tickets get a team.\n"
    );

    let off = run(
        home.path(),
        &["team", "by-default", "off", "--project", "ARC"],
    );
    assert!(off.status.success(), "{}", stderr(&off));
    assert_eq!(
        stdout(&off),
        "Team by default for ARC: off; tickets get one agent.\n"
    );

    let inherit = run(
        home.path(),
        &["team", "by-default", "inherit", "--project", "arc"],
    );
    assert!(inherit.status.success(), "{}", stderr(&inherit));
    assert_eq!(
        stdout(&inherit),
        "Team by default for ARC: inherited; tickets get a team.\n"
    );

    let global = run(home.path(), &["team", "by-default", "inherit"]);
    assert!(!global.status.success());
    assert!(stderr(&global).contains("inherit needs --project"));
}
