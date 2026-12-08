//! Ticket templates per project, kept as one settings row each.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Id, Priority, Project, TicketTemplateDraft, TicketTemplates, Timestamp, Version,
};
use serde_json::{Value, json};

use crate::projects::{ProjectRepository, not_found};
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem};

/// Stored in place of a list after a restore, so the row keeps counting its versions.
pub const BUILTIN_MARKER: &str = "null";

/// How a write ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOutcome {
    /// The change and the version now stored.
    Applied(Change, Version),
    /// The stored version is not the expected one.
    Stale,
    NoProject,
}

#[async_trait]
pub trait TicketTemplateRepository: Send + Sync {
    /// The stored JSON and its version; none until the first save.
    async fn read(&self, project: Id<Project>) -> Result<Option<(String, Version)>, AppError>;
    /// Saves `text` when the stored version is `expected`; none expects an unsaved row.
    async fn write(
        &self,
        project: Id<Project>,
        text: &str,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<WriteOutcome, AppError>;
}

/// The templates of a project as they read now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateState {
    pub templates: TicketTemplates,
    /// None while nothing was ever saved; a restore leaves the marker's version.
    pub version: Option<Version>,
}

#[must_use]
pub fn templates_invalid(fields: Vec<FieldProblem>) -> AppError {
    AppError::invalid(
        "ticket-templates-invalid",
        "the ticket templates are not valid",
    )
    .with_fields(fields)
}

fn stale(project: Id<Project>) -> AppError {
    AppError::conflict(
        "version-conflict",
        format!(
            "the ticket templates of project {project} were changed by someone else, reload and try again"
        ),
    )
}

fn nothing_saved(project: Id<Project>) -> AppError {
    AppError::conflict(
        "version-conflict",
        format!("project {project} has no saved ticket templates to restore, reload and try again"),
    )
}

/// The templates as the stored JSON object.
#[must_use]
pub fn stored_json(templates: &TicketTemplates) -> String {
    let items: Vec<Value> = templates
        .items()
        .iter()
        .map(|template| {
            json!({
                "name": template.name(),
                "description": template.description(),
                "acceptance": template.acceptance(),
                "labels": template.labels(),
                "priority": template.priority().map(Priority::as_str),
            })
        })
        .collect();
    json!({ "items": items }).to_string()
}

fn text_of(entry: &Value, key: &str) -> Option<String> {
    entry.get(key)?.as_str().map(str::to_owned)
}

/// One stored entry, or `None` when it is not shaped like a template.
fn draft_of(entry: &Value) -> Option<TicketTemplateDraft> {
    let labels = entry
        .get("labels")?
        .as_array()?
        .iter()
        .map(|label| label.as_str().map(str::to_owned))
        .collect::<Option<Vec<_>>>()?;
    let priority = match entry.get("priority")? {
        Value::Null => None,
        Value::String(text) => Some(text.parse::<Priority>().ok()?),
        _ => return None,
    };
    Some(TicketTemplateDraft {
        name: text_of(entry, "name")?,
        description: text_of(entry, "description")?,
        acceptance: text_of(entry, "acceptance")?,
        labels,
        priority,
    })
}

/// The stored entries; the delete marker reads as none, another shape is an error.
fn read_entries(text: &str) -> Result<Vec<Value>, &'static str> {
    if text == BUILTIN_MARKER {
        return Ok(Vec::new());
    }
    let Ok(Value::Object(mut object)) = serde_json::from_str::<Value>(text) else {
        return Err("a stored ticket template row is not a JSON object");
    };
    match object.remove("items") {
        Some(Value::Array(entries)) => Ok(entries),
        _ => Err("a stored ticket template row has no list of items"),
    }
}

fn stored_entries(project: Id<Project>, text: &str) -> Vec<Value> {
    read_entries(text).unwrap_or_else(|reason| {
        tracing::warn!(project = %project, "{reason}");
        Vec::new()
    })
}

/// Reads the stored object: an entry that fails the rules now is skipped and logged.
#[must_use]
pub fn parse_stored(project: Id<Project>, text: &str) -> TicketTemplates {
    let entries = stored_entries(project, text);
    let mut drafts = Vec::with_capacity(entries.len());
    let mut unshaped = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        match draft_of(entry) {
            Some(draft) => drafts.push((index, draft)),
            None => unshaped.push(index),
        }
    }
    let only_drafts: Vec<_> = drafts.iter().map(|(_, draft)| draft.clone()).collect();
    let (kept, dropped) = TicketTemplates::keep_valid(&only_drafts);
    let skipped = unshaped
        .into_iter()
        .chain(dropped.into_iter().map(|position| drafts[position].0));
    for index in skipped {
        tracing::warn!(project = %project, index, "skipped a stored ticket template that does not fit the rules");
    }
    kept
}

fn state_of(project: Id<Project>, stored: Option<(String, Version)>) -> TemplateState {
    match stored {
        Some((text, version)) => TemplateState {
            templates: if text == BUILTIN_MARKER {
                TicketTemplates::builtin()
            } else {
                parse_stored(project, &text)
            },
            version: Some(version),
        },
        None => TemplateState {
            templates: TicketTemplates::builtin(),
            version: None,
        },
    }
}

pub struct TicketTemplateService {
    repository: Arc<dyn TicketTemplateRepository>,
    projects: Arc<dyn ProjectRepository>,
    clock: Arc<dyn Clock>,
    signal: ChangeSignal,
}

impl std::fmt::Debug for TicketTemplateService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TicketTemplateService")
            .finish_non_exhaustive()
    }
}

impl TicketTemplateService {
    #[must_use]
    pub fn new(
        repository: Arc<dyn TicketTemplateRepository>,
        projects: Arc<dyn ProjectRepository>,
        clock: Arc<dyn Clock>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            projects,
            clock,
            signal,
        }
    }

    /// The saved templates, or the built-in ones (version 0 until the first save).
    pub async fn get(&self, project: Id<Project>) -> Result<TemplateState, AppError> {
        if self.projects.get(project).await?.is_none() {
            return Err(not_found(project));
        }
        Ok(state_of(project, self.repository.read(project).await?))
    }

    /// Replaces the whole list; `version` 0 means nothing is saved yet.
    pub async fn put(
        &self,
        project: Id<Project>,
        version: i64,
        drafts: &[TicketTemplateDraft],
    ) -> Result<TemplateState, AppError> {
        let expected = match version {
            0 => None,
            other => Some(AppError::client_version(other)?),
        };
        let templates = TicketTemplates::parse(drafts).map_err(|errors| {
            templates_invalid(
                errors
                    .into_iter()
                    .map(|error| FieldProblem {
                        field: error.field,
                        message: error.message,
                    })
                    .collect(),
            )
        })?;
        let text = stored_json(&templates);
        match self
            .repository
            .write(project, &text, expected, self.clock.now())
            .await?
        {
            WriteOutcome::Applied(change, version) => {
                self.signal.notify(&change);
                Ok(TemplateState {
                    templates,
                    version: Some(version),
                })
            }
            WriteOutcome::Stale => Err(stale(project)),
            WriteOutcome::NoProject => Err(not_found(project)),
        }
    }

    /// Brings the built-in templates back; the row stays as a marker so its version keeps rising.
    pub async fn clear(&self, project: Id<Project>, version: i64) -> Result<(), AppError> {
        let expected = AppError::client_version(version)?;
        match self
            .repository
            .write(project, BUILTIN_MARKER, Some(expected), self.clock.now())
            .await?
        {
            WriteOutcome::Applied(change, _) => {
                self.signal.notify(&change);
                Ok(())
            }
            WriteOutcome::Stale if self.repository.read(project).await?.is_none() => {
                Err(nothing_saved(project))
            }
            WriteOutcome::Stale => Err(stale(project)),
            WriteOutcome::NoProject => Err(not_found(project)),
        }
    }
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn project() -> Id<Project> {
        Id::from_uuid(Uuid::from_u128(7))
    }

    fn names(templates: &TicketTemplates) -> Vec<&str> {
        templates
            .items()
            .iter()
            .map(nullradix_domain::TicketTemplate::name)
            .collect()
    }

    #[test]
    fn the_stored_object_reads_back_as_written() {
        let drafts = [TicketTemplateDraft {
            name: String::from("Bug"),
            description: String::from("## What\n"),
            acceptance: String::from("- fixed"),
            labels: vec![String::from("bug")],
            priority: Some(Priority::Urgent),
        }];
        let templates = TicketTemplates::parse(&drafts).unwrap();
        let text = stored_json(&templates);
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(value["items"][0]["priority"], "urgent");
        assert_eq!(value["items"][0]["labels"], json!(["bug"]));
        assert_eq!(parse_stored(project(), &text), templates);
        let none = TicketTemplates::parse(&[TicketTemplateDraft {
            priority: None,
            ..drafts[0].clone()
        }])
        .unwrap();
        let value: Value = serde_json::from_str(&stored_json(&none)).unwrap();
        assert_eq!(value["items"][0]["priority"], Value::Null);
    }

    #[test]
    fn an_entry_that_is_misshapen_or_breaks_a_rule_is_skipped() {
        let long = "d".repeat(8001);
        let text = json!({ "items": [
            { "name": "One", "description": "", "acceptance": "", "labels": [], "priority": null },
            { "name": "Misshapen", "description": 3, "acceptance": "", "labels": [], "priority": null },
            { "name": "Unknown priority", "description": "", "acceptance": "", "labels": [], "priority": "soon" },
            { "name": "Too long", "description": long, "acceptance": "", "labels": [], "priority": null },
            { "name": "one", "description": "", "acceptance": "", "labels": [], "priority": null },
            { "name": "Two", "description": "", "acceptance": "", "labels": ["a"], "priority": "low" },
        ]})
        .to_string();
        assert_eq!(names(&parse_stored(project(), &text)), ["One", "Two"]);
    }

    #[test]
    fn a_stored_text_that_is_not_a_list_reads_as_an_empty_one() {
        for junk in ["", "[]", "7", "{", r#"{"items": 3}"#, r"{}"] {
            assert!(parse_stored(project(), junk).is_empty(), "{junk}");
        }
    }

    #[test]
    fn the_delete_marker_reads_as_an_empty_list_without_a_complaint() {
        assert!(parse_stored(project(), "null").is_empty());
        assert_eq!(read_entries(BUILTIN_MARKER), Ok(Vec::new()));
        assert!(read_entries("7").is_err());
        assert!(read_entries("{}").is_err());
    }
}
