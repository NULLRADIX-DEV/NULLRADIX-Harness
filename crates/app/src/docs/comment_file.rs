//! The JSON of a comments file: the legacy shape plus version, author and who resolved it.

use nullradix_domain::{
    CommentStatus, DocComment, DocCommentId, DocCommentRecord, Timestamp, Version,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::AppError;

/// The text is no comments file this version reads, so it must be left alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("not a comments file")]
pub(super) struct NotACommentsFile;

/// Keys this version does not know; another writer's data survives a rewrite.
type Extra = Map<String, Value>;

#[derive(Serialize, Deserialize)]
struct File {
    /// A file without the key holds no comments, as legacy read it.
    #[serde(default)]
    comments: Vec<Stored>,
    #[serde(flatten)]
    rest: Extra,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StoredStatus {
    Open,
    Resolved,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    id: String,
    status: StoredStatus,
    text: String,
    created_at: String,
    #[serde(default)]
    quote: String,
    #[serde(default)]
    heading: Option<String>,
    #[serde(default)]
    lines: Option<[i64; 2]>,
    #[serde(default)]
    resolution: Option<String>,
    /// Legacy files have none and read as version 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resolved_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    resolved_by: Option<String>,
    #[serde(flatten)]
    rest: Extra,
}

impl Stored {
    fn restore(self) -> Result<(DocComment, Extra), NotACommentsFile> {
        let lines = self
            .lines
            .map(|[start, end]| {
                Ok((
                    usize::try_from(start).map_err(|_| NotACommentsFile)?,
                    usize::try_from(end).map_err(|_| NotACommentsFile)?,
                ))
            })
            .transpose()?;
        let version = self
            .version
            .map_or(Ok(Version::INITIAL), Version::parse)
            .map_err(|_| NotACommentsFile)?;
        let resolved_at = self
            .resolved_at
            .map(|at| Timestamp::parse_rfc3339(&at).ok_or(NotACommentsFile))
            .transpose()?;
        let comment = DocComment::restore(DocCommentRecord {
            id: DocCommentId::parse(&self.id).map_err(|_| NotACommentsFile)?,
            status: match self.status {
                StoredStatus::Open => CommentStatus::Open,
                StoredStatus::Resolved => CommentStatus::Resolved,
            },
            text: self.text,
            quote: self.quote,
            heading: self.heading,
            lines,
            resolution: self.resolution,
            author: self.author,
            created_at: Timestamp::parse_rfc3339(&self.created_at).ok_or(NotACommentsFile)?,
            resolved_at,
            resolved_by: self.resolved_by,
            version,
        });
        Ok((comment, self.rest))
    }

    fn of(comment: &DocComment, rest: &Extra) -> Self {
        let record = comment.record();
        let line = |line: usize| i64::try_from(line).unwrap_or(i64::MAX);
        Self {
            id: record.id.to_string(),
            status: match record.status {
                CommentStatus::Open => StoredStatus::Open,
                CommentStatus::Resolved => StoredStatus::Resolved,
            },
            text: record.text.clone(),
            created_at: record.created_at.to_string(),
            quote: record.quote.clone(),
            heading: record.heading.clone(),
            lines: record.lines.map(|(start, end)| [line(start), line(end)]),
            resolution: record.resolution.clone(),
            version: Some(record.version.value()),
            author: record.author.clone(),
            resolved_at: record.resolved_at.map(|at| at.to_string()),
            resolved_by: record.resolved_by.clone(),
            rest: rest.clone(),
        }
    }
}

/// The comments of one file, in file order, with the keys of other writers that go with them.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Comments {
    items: Vec<DocComment>,
    /// The unknown keys of each comment, at the same index.
    extras: Vec<Extra>,
    /// The unknown keys of the file itself.
    rest: Extra,
}

impl Comments {
    pub(super) fn items(&self) -> &[DocComment] {
        &self.items
    }

    pub(super) fn into_items(self) -> Vec<DocComment> {
        self.items
    }

    pub(super) fn push(&mut self, comment: DocComment) {
        self.items.push(comment);
        self.extras.push(Extra::new());
    }

    /// Swaps in the changed comment; its unknown keys stay.
    pub(super) fn replace(&mut self, at: usize, comment: DocComment) {
        if let Some(slot) = self.items.get_mut(at) {
            *slot = comment;
        }
    }

    pub(super) fn remove(&mut self, at: usize) {
        if at < self.items.len() {
            self.items.remove(at);
            self.extras.remove(at);
        }
    }
}

/// The comments in a file's text, in file order.
pub(super) fn parse(text: &str) -> Result<Comments, NotACommentsFile> {
    let value: Value = serde_json::from_str(text).map_err(|_| NotACommentsFile)?;
    // serde would read a bare array as the fields of the struct
    if !value.is_object() {
        return Err(NotACommentsFile);
    }
    let file: File = serde_json::from_value(value).map_err(|_| NotACommentsFile)?;
    let mut comments = Comments {
        rest: file.rest,
        ..Comments::default()
    };
    for stored in file.comments {
        let (comment, extra) = stored.restore()?;
        comments.items.push(comment);
        comments.extras.push(extra);
    }
    Ok(comments)
}

/// The text of a comments file: pretty-printed with a final newline.
pub(super) fn render(comments: &Comments) -> Result<String, AppError> {
    let file = File {
        comments: comments
            .items
            .iter()
            .zip(&comments.extras)
            .map(|(comment, extra)| Stored::of(comment, extra))
            .collect(),
        rest: comments.rest.clone(),
    };
    let mut text = serde_json::to_string_pretty(&file).map_err(AppError::internal)?;
    text.push('\n');
    Ok(text)
}

#[cfg(test)]
mod tests {
    use nullradix_domain::NewDocComment;

    use super::*;

    const LEGACY: &str = r#"{
  "comments": [
    {
      "id": "K-1a2b3c4d",
      "status": "resolved",
      "text": "Why?",
      "createdAt": "2026-01-02T03:04:05.678Z",
      "quote": "the passage",
      "heading": "Goal",
      "lines": [3, 5],
      "resolution": "Because."
    },
    {
      "id": "K-00000001",
      "status": "open",
      "text": "Hmm",
      "createdAt": "2026-01-02T03:04:06.000Z",
      "quote": "",
      "heading": null,
      "lines": null,
      "resolution": null
    }
  ]
}
"#;

    #[test]
    fn a_legacy_file_reads_as_version_one_without_author() {
        let parsed = parse(LEGACY).unwrap();
        let comments = parsed.items();
        assert_eq!(comments.len(), 2);
        let first = comments[0].record();
        assert_eq!(first.id.to_string(), "K-1a2b3c4d");
        assert_eq!(first.status, CommentStatus::Resolved);
        assert_eq!(first.version, Version::INITIAL);
        assert_eq!(first.author, None);
        assert_eq!(first.lines, Some((3, 5)));
        assert_eq!(first.heading.as_deref(), Some("Goal"));
        assert_eq!(first.resolution.as_deref(), Some("Because."));
        assert_eq!(first.created_at.to_string(), "2026-01-02T03:04:05.678Z");
        assert_eq!(first.resolved_at, None);
        let second = comments[1].record();
        assert_eq!((&second.heading, second.lines), (&None, None));
    }

    #[test]
    fn a_comment_written_and_read_again_is_the_same() {
        let made = DocComment::new(
            DocCommentId::from_bits(9),
            &NewDocComment {
                text: "text",
                quote: "quote",
                heading: Some("Heading"),
                start_line: Some(2),
                end_line: Some(3),
            },
            "anna",
            Timestamp::from_millis(1_700_000_000_123),
        )
        .unwrap();
        let resolved = made
            .resolve(
                Some("done"),
                "claude",
                Timestamp::from_millis(1_700_000_005_000),
            )
            .unwrap();
        let mut written = Comments::default();
        written.push(made.clone());
        written.push(resolved.clone());
        let text = render(&written).unwrap();
        assert!(text.ends_with("}\n"), "{text}");
        assert!(text.contains("\n  \"comments\": [\n    {\n      \"id\": \"K-00000009\""));
        assert_eq!(parse(&text).unwrap().items(), [made, resolved]);
    }

    #[test]
    fn a_comment_without_extras_writes_the_legacy_keys_and_the_version() {
        let made = DocComment::new(
            DocCommentId::from_bits(1),
            &NewDocComment {
                text: "t",
                quote: "",
                heading: None,
                start_line: None,
                end_line: None,
            },
            "anna",
            Timestamp::from_millis(0),
        )
        .unwrap();
        let mut written = Comments::default();
        written.push(made);
        let json: Value = serde_json::from_str(&render(&written).unwrap()).unwrap();
        let keys: Vec<&str> = json["comments"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            [
                "author",
                "createdAt",
                "heading",
                "id",
                "lines",
                "quote",
                "resolution",
                "status",
                "text",
                "version"
            ]
        );
        assert_eq!(json["comments"][0]["heading"], Value::Null);
    }

    #[test]
    fn keys_of_other_writers_survive_a_rewrite_on_the_file_and_on_each_comment() {
        let text = r#"{
  "schema": 3,
  "comments": [
    {"id":"K-00000001","status":"open","text":"one","createdAt":"2026-01-02T03:04:05.000Z","tags":["a","b"]},
    {"id":"K-00000002","status":"open","text":"two","createdAt":"2026-01-02T03:04:05.000Z","reviewer":{"name":"x"}}
  ],
  "owner": "someone"
}"#;
        let mut comments = parse(text).unwrap();
        let edited = comments.items()[0].edit("one, edited").unwrap();
        comments.replace(0, edited);
        let added = DocComment::new(
            DocCommentId::from_bits(3),
            &NewDocComment {
                text: "three",
                quote: "",
                heading: None,
                start_line: None,
                end_line: None,
            },
            "anna",
            Timestamp::from_millis(0),
        )
        .unwrap();
        comments.push(added);
        let json: Value = serde_json::from_str(&render(&comments).unwrap()).unwrap();
        assert_eq!(json["schema"], 3);
        assert_eq!(json["owner"], "someone");
        assert_eq!(json["comments"][0]["tags"], serde_json::json!(["a", "b"]));
        assert_eq!(json["comments"][0]["text"], "one, edited");
        assert_eq!(json["comments"][1]["reviewer"]["name"], "x");
        assert_eq!(json["comments"][2].get("tags"), None);
        assert_eq!(json["comments"][2].get("reviewer"), None);
        // removing the first comment takes its keys along and leaves the second its own
        comments.remove(0);
        let json: Value = serde_json::from_str(&render(&comments).unwrap()).unwrap();
        assert_eq!(json["comments"][0]["reviewer"]["name"], "x");
        assert_eq!(json["comments"][0].get("tags"), None);
        assert_eq!(json["schema"], 3);
    }

    #[test]
    fn a_file_without_comments_or_with_an_empty_list_holds_none() {
        assert_eq!(parse("{}").unwrap().items(), []);
        assert_eq!(parse(r#"{"comments": []}"#).unwrap().items(), []);
        assert_eq!(
            render(&Comments::default()).unwrap(),
            "{\n  \"comments\": []\n}\n"
        );
    }

    #[test]
    fn text_that_is_no_comments_file_is_refused() {
        for bad in [
            "",
            "not json",
            "[]",
            "null",
            "\u{feff}{}",
            r#"{"comments": "x"}"#,
            r#"{"comments": [1]}"#,
            r#"{"comments": [{}]}"#,
            r#"{"comments": [{"id":"K-1","status":"open","text":"t","createdAt":"2026-01-02T03:04:05Z"}]}"#,
            r#"{"comments": [{"id":"K-00000001","status":"done","text":"t","createdAt":"2026-01-02T03:04:05Z"}]}"#,
            r#"{"comments": [{"id":"K-00000001","status":"open","text":"t","createdAt":"yesterday"}]}"#,
            r#"{"comments": [{"id":"K-00000001","status":"open","text":"t","createdAt":"2026-01-02T03:04:05Z","lines":[-1,2]}]}"#,
            r#"{"comments": [{"id":"K-00000001","status":"open","text":"t","createdAt":"2026-01-02T03:04:05Z","version":0}]}"#,
            r#"{"comments": [{"id":"K-00000001","status":"open","text":"t","createdAt":"2026-01-02T03:04:05Z","resolvedAt":"later"}]}"#,
        ] {
            assert_eq!(parse(bad), Err(NotACommentsFile), "{bad}");
        }
    }
}
