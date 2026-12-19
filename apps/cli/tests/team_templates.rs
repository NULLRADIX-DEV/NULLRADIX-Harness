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

    // a template of the project shows with --project and nowhere else
    let arc = serde_json::from_slice::<serde_json::Value>(
        &run(home.path(), &["project", "list", "--json"]).stdout,
    )
    .unwrap();
    let project_id: uuid::Uuid = arc[0]["id"].as_str().unwrap().parse().unwrap();
    let seat = |role, slot| nullradix_api::TemplateSeatDto {
        role,
        slot,
        profile: None,
        focus: None,
        prompt: None,
        profile_gone: false,
    };
    let made = common::local_client(home.path())
        .create_team_template(&nullradix_api::CreateTeamTemplate {
            project_id: Some(project_id),
            name: String::from("arc-only"),
            max_rounds: None,
            budget_cents: None,
            budget_tokens: None,
            members: vec![
                seat(nullradix_api::TeamRoleDto::Orchestrator, 0),
                seat(nullradix_api::TeamRoleDto::Builder, 0),
            ],
            is_default: false,
        })
        .unwrap();
    assert_eq!(made.project_id, Some(project_id));
    assert!(!stdout(&global).contains("arc-only"));
    assert!(!stdout(&table).contains("arc-only"));
    let names = |args: &[&str]| -> Vec<String> {
        let output = run(home.path(), args);
        assert!(output.status.success(), "{}", stderr(&output));
        let items: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        items
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(names(&["team", "templates", "--json"]), ["default"]);
    for wanted in ["ARC", "arc", "Arches", &project_id.to_string()] {
        // the project's templates come first, then the global ones
        assert_eq!(
            names(&["team", "templates", "--project", wanted, "--json"]),
            ["arc-only", "default"],
            "{wanted}"
        );
    }
    let unknown = run(home.path(), &["team", "templates", "--project", "NOPE"]);
    assert!(!unknown.status.success());
    assert!(stderr(&unknown).contains("no project has the key NOPE"));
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
    assert_eq!(stdout(&on), "The global team switch is on.\n");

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
