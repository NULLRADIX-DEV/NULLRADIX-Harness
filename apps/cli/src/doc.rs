use std::process::ExitCode;

use clap::Subcommand;
use nullradix_api::{DocCommentFilterDto, DocCommentListDto, DocDto, DocGroupDto};
use nullradix_client::{Client, ClientError};
use nullradix_domain::DocPath;
use uuid::Uuid;

use crate::selection::BoardChoice;

const COMMENTS_AFTER: &str = "A document is a path or a topic; a topic names the spec and the \
plan of that topic. Without one, the comments on every document of the board.

Examples:
  nullradix doc comments
  nullradix doc comments login --all
  nullradix doc comments docs/superpowers/specs/2026-01-02-login-design.md";

const RESOLVE_AFTER: &str =
    "Example:\n  nullradix doc resolve K-1a2b3c4d \"Goal sharpened in section 2\"";

#[derive(Subcommand)]
pub(crate) enum DocCommand {
    /// List the open comments on the documents of the board
    #[command(after_help = COMMENTS_AFTER)]
    Comments {
        /// A document path or a topic; every document of the board when left out
        document: Option<String>,
        /// Resolved comments too
        #[arg(long)]
        all: bool,
        /// Board; by default the repository's, else the active one
        #[arg(long)]
        board: Option<Uuid>,
        /// Print JSON instead of text
        #[arg(long)]
        json: bool,
    },
    /// Mark a comment as resolved and keep what was done about it
    #[command(after_help = RESOLVE_AFTER)]
    Resolve {
        /// Comment id such as K-1a2b3c4d
        id: String,
        /// What was done about it
        answer: String,
        /// Board; by default the repository's, else the active one
        #[arg(long)]
        board: Option<Uuid>,
        /// Print JSON instead of text
        #[arg(long)]
        json: bool,
    },
}

pub(crate) fn run(
    command: DocCommand,
    client: &Client,
    choice: &BoardChoice,
) -> anyhow::Result<ExitCode> {
    match command {
        DocCommand::Comments {
            document,
            all,
            board,
            json,
        } => {
            let board = choice.board(client, board)?;
            let status = if all { "all" } else { "open" };
            let list = match document.as_deref() {
                None => client.doc_comments(board.project_id, board.id, None, status)?,
                Some(document) => {
                    document_comments(client, board.project_id, board.id, document, status)?
                }
            };
            if json {
                println!("{}", serde_json::to_string_pretty(&list)?);
            } else {
                println!("{}", comment_lines(&list, all));
            }
            for path in &list.unreadable {
                eprintln!("note: the comments file of {path} cannot be read");
            }
            if list.truncated {
                eprintln!("note: more comments exist than are listed; ask for one document");
            }
        }
        DocCommand::Resolve {
            id,
            answer,
            board,
            json,
        } => {
            let board = choice.board(client, board)?;
            let read = client.doc_comment(board.project_id, board.id, &id)?;
            let done = client.resolve_doc_comment(
                board.project_id,
                board.id,
                &id,
                read.version,
                &answer,
            )?;
            if json {
                println!("{}", serde_json::to_string_pretty(&done)?);
            } else {
                println!("Comment {} resolved.", done.id);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// The comments of a path, or of the spec and plan of a topic.
fn document_comments(
    client: &Client,
    project: Uuid,
    board: Uuid,
    document: &str,
    status: &str,
) -> anyhow::Result<DocCommentListDto> {
    if DocPath::parse(document).is_err() {
        let docs = client.docs(project, board)?;
        let paths = topic_paths(&docs.items, document);
        if !paths.is_empty() {
            return per_path(&paths, |path| {
                client.doc_comments(project, board, Some(path), status)
            });
        }
    }
    // a path is checked by the daemon, which also names a document that is none
    Ok(client.doc_comments(project, board, Some(document), status)?)
}

/// Each document asked for on its own, as one list by path; an unreadable one is named, not fatal.
fn per_path(
    paths: &[&str],
    mut fetch: impl FnMut(&str) -> Result<DocCommentListDto, ClientError>,
) -> anyhow::Result<DocCommentListDto> {
    let mut sorted = paths.to_vec();
    sorted.sort_unstable();
    let mut all = DocCommentListDto {
        items: Vec::new(),
        unreadable: Vec::new(),
        truncated: false,
    };
    for path in sorted {
        let list = match fetch(path) {
            Ok(list) => list,
            Err(ClientError::Refused { code, .. }) if code == "doc-comments-unreadable" => {
                all.unreadable.push(path.to_owned());
                continue;
            }
            Err(error) => return Err(error.into()),
        };
        all.items.extend(list.items);
        all.unreadable.extend(list.unreadable);
        all.truncated |= list.truncated;
    }
    Ok(all)
}

/// The specs and plans of the topic `topic`; another topic with the same start is none of them.
fn topic_paths<'a>(docs: &'a [DocDto], topic: &str) -> Vec<&'a str> {
    docs.iter()
        .filter(|doc| matches!(doc.group, DocGroupDto::Spec | DocGroupDto::Plan))
        .filter(|doc| doc.topic == topic)
        .map(|doc| doc.path.as_str())
        .collect()
}

/// The comments as the plan describes them, or what to say when there are none.
fn comment_lines(list: &DocCommentListDto, all: bool) -> String {
    if list.items.is_empty() {
        let filter = if all {
            DocCommentFilterDto::All
        } else {
            DocCommentFilterDto::Open
        };
        return nullradix_api::no_comments(filter).to_owned();
    }
    list.items
        .iter()
        .map(nullradix_api::comment_text)
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use clap::Parser;
    use nullradix_api::{DocCommentDto, DocCommentStatusDto};

    use super::*;

    #[derive(Parser)]
    struct Wrapper {
        #[command(subcommand)]
        command: DocCommand,
    }

    fn parse(args: &[&str]) -> Result<DocCommand, clap::Error> {
        Wrapper::try_parse_from(std::iter::once("doc").chain(args.iter().copied()))
            .map(|wrapper| wrapper.command)
    }

    fn doc(path: &str, topic: &str, group: DocGroupDto) -> DocDto {
        DocDto {
            path: path.to_owned(),
            title: topic.to_owned(),
            group,
            editable: false,
            date: None,
            topic: topic.to_owned(),
            modified_at: 0,
            size: 0,
            too_large: false,
            spec_names: Vec::new(),
        }
    }

    fn comment(heading: Option<&str>, line: Option<u32>) -> DocCommentDto {
        DocCommentDto {
            id: String::from("K-1a2b3c4d"),
            path: String::from("docs/superpowers/specs/2026-01-02-login-design.md"),
            status: DocCommentStatusDto::Open,
            text: String::from("Please sharpen the goal."),
            quote: String::from("The board keeps tickets."),
            heading: heading.map(str::to_owned),
            start_line: line,
            end_line: line,
            resolution: None,
            author: None,
            created_at: 0,
            resolved_at: None,
            resolved_by: None,
            version: 1,
        }
    }

    fn list(items: Vec<DocCommentDto>) -> DocCommentListDto {
        DocCommentListDto {
            items,
            unreadable: Vec::new(),
            truncated: false,
        }
    }

    #[test]
    fn comments_takes_a_document_and_flags() {
        let board = Uuid::from_u128(7).to_string();
        let args = ["comments", "login", "--all", "--board", &board, "--json"];
        let Ok(DocCommand::Comments {
            document,
            all,
            board: chosen,
            json,
        }) = parse(&args)
        else {
            panic!("comments did not parse");
        };
        assert_eq!(document.as_deref(), Some("login"));
        assert!(all && json);
        assert_eq!(chosen, Some(Uuid::from_u128(7)));
        let Ok(DocCommand::Comments { document, all, .. }) = parse(&["comments"]) else {
            panic!("comments did not parse");
        };
        assert!(document.is_none() && !all);
    }

    #[test]
    fn resolve_needs_a_comment_and_an_answer() {
        assert!(matches!(
            parse(&["resolve", "K-1a2b3c4d", "Done"]),
            Ok(DocCommand::Resolve { .. })
        ));
        assert!(parse(&["resolve", "K-1a2b3c4d"]).is_err());
        assert!(parse(&["resolve"]).is_err());
        assert!(parse(&["resolve", "K-1a2b3c4d", "Done", "--board", "main"]).is_err());
    }

    #[test]
    fn a_comment_is_printed_with_heading_and_line() {
        let text = comment_lines(&list(vec![comment(Some("Goal"), Some(5))]), false);
        assert_eq!(
            text,
            "K-1a2b3c4d  docs/superpowers/specs/2026-01-02-login-design.md  section \"Goal\"  line 5\n  \
             Quote: \"The board keeps tickets.\"\n  Comment: Please sharpen the goal."
        );
    }

    #[test]
    fn a_comment_without_a_heading_or_line_leaves_them_out() {
        let text = comment_lines(&list(vec![comment(None, None)]), false);
        assert_eq!(
            text.lines().next(),
            Some("K-1a2b3c4d  docs/superpowers/specs/2026-01-02-login-design.md")
        );
    }

    #[test]
    fn an_empty_list_says_so() {
        assert_eq!(comment_lines(&list(Vec::new()), false), "No open comments.");
        assert_eq!(comment_lines(&list(Vec::new()), true), "No comments.");
    }

    #[test]
    fn json_holds_the_items_and_what_the_list_left_out() {
        let json = serde_json::to_value(list(vec![comment(Some("Goal"), Some(5))])).unwrap();
        assert_eq!(json["items"][0]["startLine"], 5);
        assert_eq!(json["unreadable"], serde_json::json!([]));
        assert_eq!(json["truncated"], false);
    }

    #[test]
    fn a_topic_asks_for_each_of_its_documents_and_joins_the_answers_by_path() {
        let plan = "docs/superpowers/plans/2026-01-02-login.md";
        let spec = "docs/superpowers/specs/2026-01-02-login-design.md";
        let mut asked = Vec::new();
        let joined = per_path(&[spec, plan], |path| {
            asked.push(path.to_owned());
            let mut one = comment(None, None);
            one.path = path.to_owned();
            Ok(DocCommentListDto {
                items: vec![one],
                unreadable: if path == plan {
                    vec![String::from("docs/broken.md")]
                } else {
                    Vec::new()
                },
                truncated: path == spec,
            })
        })
        .unwrap();
        assert_eq!(asked, [plan, spec]);
        let paths: Vec<&str> = joined.items.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, [plan, spec]);
        assert_eq!(joined.unreadable, ["docs/broken.md"]);
        assert!(joined.truncated);
        let failed = per_path(&[spec], |_| Err(refused("doc-not-found")));
        assert!(failed.is_err());
    }

    fn refused(code: &str) -> ClientError {
        ClientError::Refused {
            status: 422,
            code: code.to_owned(),
            detail: String::from("the daemon said no"),
        }
    }

    #[test]
    fn an_unreadable_comments_file_of_a_topic_is_named_and_the_others_are_listed() {
        let plan = "docs/superpowers/plans/2026-01-02-login.md";
        let spec = "docs/superpowers/specs/2026-01-02-login-design.md";
        let mut asked = Vec::new();
        let joined = per_path(&[spec, plan], |path| {
            asked.push(path.to_owned());
            if path == plan {
                return Err(refused("doc-comments-unreadable"));
            }
            let mut one = comment(None, None);
            one.path = path.to_owned();
            Ok(list(vec![one]))
        })
        .unwrap();
        assert_eq!(asked, [plan, spec]);
        assert_eq!(joined.unreadable, [plan]);
        assert_eq!(joined.items.len(), 1);
        assert_eq!(joined.items[0].path, spec);
        assert!(!joined.truncated);
        let other = per_path(&[spec, plan], |path| {
            if path == plan {
                Ok(list(Vec::new()))
            } else {
                Err(refused("doc-not-found"))
            }
        });
        assert!(other.is_err());
    }

    #[test]
    fn a_topic_names_the_spec_and_the_plan_and_no_other_topic() {
        let docs = [
            doc(
                "docs/superpowers/specs/2026-01-02-login-design.md",
                "login",
                DocGroupDto::Spec,
            ),
            doc(
                "docs/superpowers/plans/2026-01-02-login.md",
                "login",
                DocGroupDto::Plan,
            ),
            doc(
                "docs/superpowers/specs/2026-01-03-login-flow-design.md",
                "login-flow",
                DocGroupDto::Spec,
            ),
            doc(
                "docs/superpowers/specs/2026-01-04-logout-design.md",
                "logout",
                DocGroupDto::Spec,
            ),
            doc("docs/adr/login.md", "login", DocGroupDto::Adr),
        ];
        assert_eq!(
            topic_paths(&docs, "login"),
            [
                "docs/superpowers/specs/2026-01-02-login-design.md",
                "docs/superpowers/plans/2026-01-02-login.md"
            ]
        );
        assert_eq!(topic_paths(&docs, "log"), [] as [&str; 0]);
        assert_eq!(topic_paths(&docs, "Login"), [] as [&str; 0]);
    }
}
