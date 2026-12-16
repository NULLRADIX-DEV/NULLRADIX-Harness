//! Team templates per project and global, and the team by default switch.

use std::collections::HashSet;
use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Id, LimitChange, PROFILE_GONE, Project, RolePrompt, TeamMember, TeamRole, TeamTemplate,
    TemplateProblem, Timestamp, Version, missing_role_parts, size_problem,
    unknown_role_placeholders,
};
use uuid::Uuid;

use super::source::TeamTemplateSource;
use crate::projects::{self, ProjectRepository};
use crate::{AppError, Change, ChangeSignal, Clock, FieldProblem, IdGenerator};

/// Most templates one scope holds.
pub const TEMPLATES_PER_SCOPE_MAX: i64 = 50;

/// A seat whose profile was deleted after the template was saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GoneProfile {
    pub role: TeamRole,
    pub slot: usize,
    /// The name the profile had when the template was saved.
    pub name: String,
}

/// A template as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredTemplate {
    pub id: Id<TeamTemplate>,
    /// None for a global template.
    pub project: Option<Id<Project>>,
    pub is_default: bool,
    /// A seat of a deleted profile has no profile here; see `gone`.
    pub template: TeamTemplate,
    pub gone: Vec<GoneProfile>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    pub version: Version,
}

impl StoredTemplate {
    /// The template as teams read it: a seat of a deleted profile fails the rules.
    #[must_use]
    pub fn effective(&self) -> TeamTemplate {
        let mut template = self.template.clone();
        for gone in &self.gone {
            let seat = template
                .members
                .iter_mut()
                .find(|member| member.role == gone.role && member.slot == gone.slot);
            if let Some(member) = seat {
                member.profile = Some(PROFILE_GONE.to_owned());
            }
        }
        template
    }

    /// Why teams cannot use the template now; none when they can.
    #[must_use]
    pub fn problem(&self) -> Option<TemplateProblem> {
        self.effective().validate().err()
    }
}

/// A template to insert.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTemplate {
    pub id: Id<TeamTemplate>,
    pub project: Option<Id<Project>>,
    pub template: TeamTemplate,
    /// Takes the default of the scope over.
    pub make_default: bool,
    pub at: Timestamp,
}

/// What an edit does with the default of the scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DefaultChange {
    Keep,
    /// The template becomes the default of its scope; the former one stops being it.
    Make,
    /// The template stops being the default; a global default is only ever moved.
    Drop,
}

/// The stored fields to write; members left out stay as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateEdit {
    pub id: Id<TeamTemplate>,
    pub expected: Version,
    pub name: String,
    pub max_rounds: u32,
    pub budget_cents: Option<i64>,
    pub budget_tokens: Option<i64>,
    pub members: Option<Vec<TeamMember>>,
    pub default: DefaultChange,
    pub at: Timestamp,
}

/// A saved template and the changes the write made, the moved default included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub template: StoredTemplate,
    pub changes: Vec<Change>,
}

/// How an insert or an update ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOutcome {
    Saved(Box<Saved>),
    NameTaken,
    NoProject,
    /// The scope holds `TEMPLATES_PER_SCOPE_MAX` templates already.
    LimitReached,
    /// No profile has this name.
    UnknownProfile(String),
    Missing,
    Stale,
    /// The only default of the global scope cannot stop being one.
    LastDefault,
}

/// How a delete ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteOutcome {
    Deleted(Vec<Change>),
    Missing,
    Stale,
    /// The global default must be moved before it can go.
    LastDefault,
}

/// One row of the team by default switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingsRow {
    pub by_default: bool,
    pub version: Version,
}

/// The rows of the global scope and of one project.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StoredSettings {
    pub global: Option<SettingsRow>,
    pub project: Option<SettingsRow>,
}

/// What a settings write does to the row of its scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingsWrite {
    Set(bool),
    /// Removes the row; only a project can do without one.
    Clear,
}

/// How a settings write ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SettingsOutcome {
    /// The change, none when there was nothing to remove.
    Saved(Option<Change>),
    NoProject,
    Stale,
}

#[async_trait]
pub trait TeamTemplateRepository: Send + Sync {
    /// The templates of the project and the global ones; only the global ones for none.
    async fn list(&self, project: Option<Id<Project>>) -> Result<Vec<StoredTemplate>, AppError>;
    async fn get(&self, id: Id<TeamTemplate>) -> Result<Option<StoredTemplate>, AppError>;
    async fn insert(&self, new: &NewTemplate) -> Result<WriteOutcome, AppError>;
    /// Writes in one transaction; the version guards the row.
    async fn update(&self, edit: &TemplateEdit) -> Result<WriteOutcome, AppError>;
    async fn delete(
        &self,
        id: Id<TeamTemplate>,
        expected: Version,
        at: Timestamp,
    ) -> Result<DeleteOutcome, AppError>;
    /// The row of the global scope and, for a project, its own.
    async fn settings(&self, project: Option<Id<Project>>) -> Result<StoredSettings, AppError>;
    /// `expected` none means the row does not exist yet.
    async fn put_settings(
        &self,
        project: Option<Id<Project>>,
        write: SettingsWrite,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<SettingsOutcome, AppError>;
}

/// A change of a template; what is left out stays.
#[derive(Debug, Clone, PartialEq)]
pub struct TemplatePatch {
    pub name: Option<String>,
    pub max_rounds: Option<u32>,
    pub budget_cents: LimitChange<i64>,
    pub budget_tokens: LimitChange<i64>,
    /// Replaces every seat.
    pub members: Option<Vec<TeamMember>>,
    pub default: DefaultChange,
}

/// The switch of one scope and what it comes to for a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TeamSettings {
    pub project: Option<Id<Project>>,
    /// The value of the scope itself; none for a project without an override.
    pub by_default: Option<bool>,
    /// What a ticket of the project gets: the override, else the global switch.
    pub effective: bool,
    /// The version of the row of the scope; none while there is no row.
    pub version: Option<Version>,
}

#[must_use]
pub fn template_not_found(id: Id<TeamTemplate>) -> AppError {
    AppError::not_found(
        "team-template-not-found",
        format!("there is no team template {id}"),
    )
}

fn name_taken(name: &str) -> AppError {
    AppError::conflict(
        "team-template-name-taken",
        format!("a team template named {name} exists in this scope"),
    )
}

fn last_default() -> AppError {
    AppError::conflict(
        "team-template-last-default",
        "the global default template stays; make another one the default first",
    )
}

fn invalid(fields: Vec<FieldProblem>) -> AppError {
    AppError::invalid("team-template-invalid", "the team template is not valid").with_fields(fields)
}

fn field(name: impl Into<String>, message: impl Into<String>) -> FieldProblem {
    FieldProblem {
        field: name.into(),
        message: message.into(),
    }
}

/// The field a refused rule belongs to.
fn field_of(problem: TemplateProblem) -> &'static str {
    match problem {
        TemplateProblem::Name | TemplateProblem::ReservedName => "name",
        TemplateProblem::Rounds(_) => "maxRounds",
        TemplateProblem::Budget("cents") => "budgetCents",
        TemplateProblem::Budget(_) => "budgetTokens",
        _ => "members",
    }
}

fn prompt_role(role: TeamRole) -> RolePrompt {
    match role {
        TeamRole::Orchestrator => RolePrompt::Orchestrate,
        TeamRole::Builder => RolePrompt::Build,
        TeamRole::Reviewer => RolePrompt::Review,
    }
}

/// What is wrong with the own prompts of the seats, as problems of `members[i].prompt`.
fn prompt_problems(members: &[TeamMember]) -> Vec<FieldProblem> {
    let mut problems = Vec::new();
    for (index, member) in members.iter().enumerate() {
        let Some(prompt) = member.prompt.as_deref() else {
            continue;
        };
        let name = format!("members[{index}].prompt");
        if let Some(message) = size_problem(prompt) {
            problems.push(field(name, message));
            continue;
        }
        let role = prompt_role(member.role);
        let unknown = unknown_role_placeholders(role, prompt);
        if !unknown.is_empty() {
            let names: Vec<String> = unknown
                .iter()
                .map(|text| format!("{{{{{text}}}}}"))
                .collect();
            problems.push(field(
                name.clone(),
                format!("uses unknown placeholders {}", names.join(", ")),
            ));
        }
        let missing: Vec<&str> = missing_role_parts(role, prompt)
            .iter()
            .map(|part| part.label)
            .collect();
        if !missing.is_empty() {
            problems.push(field(name, format!("lacks {}", missing.join("; "))));
        }
    }
    problems
}

/// The rules of a template to save; every refused one is a field problem.
fn check(template: &TeamTemplate) -> Result<(), AppError> {
    let blank = template
        .members
        .iter()
        .position(|member| member.profile.as_deref() == Some(PROFILE_GONE));
    if let Some(index) = blank {
        return Err(invalid(vec![field(
            format!("members[{index}].profile"),
            "is empty",
        )]));
    }
    if let Err(problem) = template.validate() {
        return Err(invalid(vec![field(field_of(problem), problem.to_string())]));
    }
    let problems = prompt_problems(&template.members);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(invalid(problems))
    }
}

/// The templates a `team:<name>` label may name, the default first; project ones shadow global.
#[must_use]
pub fn resolve(rows: &[StoredTemplate]) -> Vec<TeamTemplate> {
    let own: HashSet<&str> = rows
        .iter()
        .filter(|row| row.project.is_some())
        .map(|row| row.template.name.as_str())
        .collect();
    let default_of = |project: bool| {
        rows.iter()
            .find(|row| row.project.is_some() == project && row.is_default)
            .map(|row| row.template.name.as_str())
    };
    let default = default_of(true).or_else(|| default_of(false));
    let mut found: Vec<TeamTemplate> = rows
        .iter()
        .filter(|row| row.project.is_some() || !own.contains(row.template.name.as_str()))
        .map(StoredTemplate::effective)
        .collect();
    found.sort_by_key(|template| Some(template.name.as_str()) != default);
    found
}

#[async_trait]
impl TeamTemplateSource for TeamCatalog {
    async fn templates(&self, project: Id<Project>) -> Result<Vec<TeamTemplate>, AppError> {
        Self::templates(self, project).await
    }

    async fn by_default(&self, project: Id<Project>) -> Result<bool, AppError> {
        Self::by_default(self, project).await
    }

    async fn template_id(
        &self,
        project: Id<Project>,
        template: &TeamTemplate,
    ) -> Result<Option<Uuid>, AppError> {
        self.template_id_of(project, template).await
    }
}

pub struct TeamCatalog {
    repository: Arc<dyn TeamTemplateRepository>,
    projects: Arc<dyn ProjectRepository>,
    clock: Arc<dyn Clock>,
    ids: Arc<dyn IdGenerator>,
    signal: ChangeSignal,
}

impl std::fmt::Debug for TeamCatalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TeamCatalog").finish_non_exhaustive()
    }
}

impl TeamCatalog {
    #[must_use]
    pub fn new(
        repository: Arc<dyn TeamTemplateRepository>,
        projects: Arc<dyn ProjectRepository>,
        clock: Arc<dyn Clock>,
        ids: Arc<dyn IdGenerator>,
        signal: ChangeSignal,
    ) -> Self {
        Self {
            repository,
            projects,
            clock,
            ids,
            signal,
        }
    }

    /// The templates a `team:<name>` label may name for the project, the default first.
    pub async fn templates(&self, project: Id<Project>) -> Result<Vec<TeamTemplate>, AppError> {
        Ok(resolve(&self.repository.list(Some(project)).await?))
    }

    /// Whether tickets of the project get a team without a label: its own switch, else the global.
    pub async fn by_default(&self, project: Id<Project>) -> Result<bool, AppError> {
        let rows = self.repository.settings(Some(project)).await?;
        Ok(effective(rows))
    }

    /// The id of the stored template the snapshot is, by name and content; none once it changed.
    pub async fn template_id_of(
        &self,
        project: Id<Project>,
        template: &TeamTemplate,
    ) -> Result<Option<Uuid>, AppError> {
        let rows = self.repository.list(Some(project)).await?;
        let own = |row: &&StoredTemplate| row.template.name == template.name;
        let found = rows
            .iter()
            .filter(own)
            .find(|row| row.project.is_some())
            .or_else(|| rows.iter().find(own));
        Ok(found
            .filter(|row| row.effective() == *template)
            .map(|row| row.id.as_uuid()))
    }

    async fn project_exists(&self, project: Option<Id<Project>>) -> Result<(), AppError> {
        match project {
            Some(project) if self.projects.get(project).await?.is_none() => {
                Err(projects::not_found(project))
            }
            _ => Ok(()),
        }
    }

    /// The rows of the project and the global ones, or only the global ones.
    pub async fn list(
        &self,
        project: Option<Id<Project>>,
    ) -> Result<Vec<StoredTemplate>, AppError> {
        self.project_exists(project).await?;
        self.repository.list(project).await
    }

    pub async fn get(&self, id: Id<TeamTemplate>) -> Result<StoredTemplate, AppError> {
        self.repository
            .get(id)
            .await?
            .ok_or_else(|| template_not_found(id))
    }

    fn notify(&self, changes: &[Change]) {
        for change in changes {
            self.signal.notify(change);
        }
    }

    /// Saves a new template in a scope; `make_default` takes the default of the scope over.
    pub async fn create(
        &self,
        project: Option<Id<Project>>,
        mut template: TeamTemplate,
        make_default: bool,
    ) -> Result<StoredTemplate, AppError> {
        normalize(&mut template);
        check(&template)?;
        let new = NewTemplate {
            id: Id::from_uuid(self.ids.next_uuid()),
            project,
            template,
            make_default,
            at: self.clock.now(),
        };
        let outcome = self.repository.insert(&new).await?;
        self.saved(outcome, &new.template, project, new.id)
    }

    /// Changes a template; the version must be the stored one.
    pub async fn update(
        &self,
        id: Id<TeamTemplate>,
        version: i64,
        patch: TemplatePatch,
    ) -> Result<StoredTemplate, AppError> {
        let expected = AppError::client_version(version)?;
        let current = self.get(id).await?;
        if current.version != expected {
            return Err(AppError::version_conflict("team template", id));
        }
        let mut merged = current.template.clone();
        if let Some(name) = patch.name {
            merged.name = name;
        }
        if let Some(rounds) = patch.max_rounds {
            merged.max_rounds = rounds;
        }
        merged.budget_cents = changed(merged.budget_cents, patch.budget_cents);
        merged.budget_tokens = changed(merged.budget_tokens, patch.budget_tokens);
        if let Some(members) = patch.members.as_ref() {
            merged.members.clone_from(members);
        }
        normalize(&mut merged);
        check(&merged)?;
        let edit = TemplateEdit {
            id,
            expected,
            name: merged.name.clone(),
            max_rounds: merged.max_rounds,
            budget_cents: merged.budget_cents,
            budget_tokens: merged.budget_tokens,
            members: patch.members.map(|_| merged.members.clone()),
            default: patch.default,
            at: self.clock.now(),
        };
        let outcome = self.repository.update(&edit).await?;
        self.saved(outcome, &merged, current.project, id)
    }

    fn saved(
        &self,
        outcome: WriteOutcome,
        template: &TeamTemplate,
        project: Option<Id<Project>>,
        id: Id<TeamTemplate>,
    ) -> Result<StoredTemplate, AppError> {
        match outcome {
            WriteOutcome::Saved(saved) => {
                self.notify(&saved.changes);
                Ok(saved.template)
            }
            WriteOutcome::NameTaken => Err(name_taken(&template.name)),
            WriteOutcome::NoProject => {
                Err(project
                    .map_or_else(|| AppError::internal(std::fmt::Error), projects::not_found))
            }
            WriteOutcome::LimitReached => Err(AppError::invalid(
                "team-template-limit",
                format!("a scope holds at most {TEMPLATES_PER_SCOPE_MAX} team templates"),
            )),
            WriteOutcome::UnknownProfile(name) => Err(unknown_profile(template, &name)),
            WriteOutcome::Missing => Err(template_not_found(id)),
            WriteOutcome::Stale => Err(AppError::version_conflict("team template", id)),
            WriteOutcome::LastDefault => Err(last_default()),
        }
    }

    /// Removes a template; a global default cannot go while it is the default.
    pub async fn delete(&self, id: Id<TeamTemplate>, version: i64) -> Result<(), AppError> {
        let expected = AppError::client_version(version)?;
        match self
            .repository
            .delete(id, expected, self.clock.now())
            .await?
        {
            DeleteOutcome::Deleted(changes) => {
                self.notify(&changes);
                Ok(())
            }
            DeleteOutcome::Missing => Err(template_not_found(id)),
            DeleteOutcome::Stale => Err(AppError::version_conflict("team template", id)),
            DeleteOutcome::LastDefault => Err(last_default()),
        }
    }

    /// The switch of the global scope, or of a project with what it comes to.
    pub async fn settings(&self, project: Option<Id<Project>>) -> Result<TeamSettings, AppError> {
        self.project_exists(project).await?;
        let rows = self.repository.settings(project).await?;
        let own = if project.is_some() {
            rows.project
        } else {
            rows.global
        };
        Ok(TeamSettings {
            project,
            by_default: own.map(|row| row.by_default),
            effective: effective(rows),
            version: own.map(|row| row.version),
        })
    }

    /// Sets a scope's switch, none removes a project override; version 0 expects no row.
    pub async fn put_settings(
        &self,
        project: Option<Id<Project>>,
        by_default: Option<bool>,
        version: i64,
    ) -> Result<TeamSettings, AppError> {
        let write = match (by_default, project) {
            (Some(value), _) => SettingsWrite::Set(value),
            (None, Some(_)) => SettingsWrite::Clear,
            (None, None) => {
                return Err(AppError::invalid(
                    "team-settings-invalid",
                    "the global switch is on or off, it cannot be removed",
                )
                .with_fields(vec![field("byDefault", "is needed for the global switch")]));
            }
        };
        let expected = match version {
            0 => None,
            other => Some(AppError::client_version(other)?),
        };
        self.project_exists(project).await?;
        match self
            .repository
            .put_settings(project, write, expected, self.clock.now())
            .await?
        {
            SettingsOutcome::Saved(change) => {
                if let Some(change) = change {
                    self.signal.notify(&change);
                }
            }
            SettingsOutcome::NoProject => {
                return Err(project
                    .map_or_else(|| AppError::internal(std::fmt::Error), projects::not_found));
            }
            SettingsOutcome::Stale => {
                return Err(AppError::conflict(
                    "version-conflict",
                    "the team setting was changed by someone else, reload and try again",
                ));
            }
        }
        self.settings(project).await
    }
}

fn effective(rows: StoredSettings) -> bool {
    rows.project
        .or(rows.global)
        .is_some_and(|row| row.by_default)
}

/// Profile names and own prompts lose surrounding blanks; a blank prompt is none.
fn normalize(template: &mut TeamTemplate) {
    for member in &mut template.members {
        if let Some(profile) = member.profile.as_mut() {
            *profile = profile.trim().to_owned();
        }
        if let Some(prompt) = member.prompt.as_mut() {
            *prompt = prompt.trim().to_owned();
        }
        if member.prompt.as_deref() == Some("") {
            member.prompt = None;
        }
    }
}

fn changed(current: Option<i64>, change: LimitChange<i64>) -> Option<i64> {
    match change {
        LimitChange::Keep => current,
        LimitChange::Clear => None,
        LimitChange::Set(value) => Some(value),
    }
}

fn unknown_profile(template: &TeamTemplate, name: &str) -> AppError {
    let index = template
        .members
        .iter()
        .position(|member| member.profile.as_deref() == Some(name))
        .unwrap_or_default();
    invalid(vec![field(
        format!("members[{index}].profile"),
        format!("no profile is named {name}"),
    )])
}

#[cfg(test)]
mod tests {
    use nullradix_domain::team::default_template;
    use uuid::Uuid;

    use super::*;

    fn row(project: Option<u128>, name: &str, is_default: bool) -> StoredTemplate {
        let mut template = default_template();
        template.name = name.to_owned();
        StoredTemplate {
            id: Id::from_uuid(Uuid::from_u128(1)),
            project: project.map(|value| Id::from_uuid(Uuid::from_u128(value))),
            is_default,
            template,
            gone: Vec::new(),
            created_at: Timestamp::from_millis(0),
            updated_at: Timestamp::from_millis(0),
            version: Version::INITIAL,
        }
    }

    fn names(templates: &[TeamTemplate]) -> Vec<&str> {
        templates
            .iter()
            .map(|template| template.name.as_str())
            .collect()
    }

    #[test]
    fn the_global_default_comes_first_without_a_project_default() {
        // the store lists the project's templates first
        let rows = [
            row(Some(7), "mine", false),
            row(None, "default", true),
            row(None, "fast", false),
        ];
        assert_eq!(names(&resolve(&rows)), ["default", "mine", "fast"]);
    }

    #[test]
    fn the_project_default_beats_the_global_one() {
        let rows = [
            row(Some(7), "mine", true),
            row(Some(7), "other", false),
            row(None, "default", true),
        ];
        assert_eq!(names(&resolve(&rows)), ["mine", "other", "default"]);
    }

    #[test]
    fn a_project_template_shadows_a_global_one_of_the_same_name() {
        let mut own = row(Some(7), "default", false);
        own.template.max_rounds = 5;
        let rows = [own, row(None, "default", true)];
        let found = resolve(&rows);
        assert_eq!(names(&found), ["default"]);
        assert_eq!(found[0].max_rounds, 5);
    }

    #[test]
    fn a_seat_of_a_deleted_profile_makes_the_template_invalid() {
        let mut stored = row(None, "default", true);
        stored.template.members[0].profile = None;
        stored.gone.push(GoneProfile {
            role: TeamRole::Orchestrator,
            slot: 0,
            name: String::from("old"),
        });
        assert_eq!(stored.template.validate(), Ok(()));
        assert!(matches!(
            stored.problem(),
            Some(TemplateProblem::ProfileGone { .. })
        ));
        let labels = vec![String::from("team:default")];
        let reason = nullradix_domain::template_not_ready(&labels, &resolve(&[stored]));
        assert!(matches!(
            reason,
            Some(nullradix_domain::NotReady::TeamTemplateInvalid(_))
        ));
    }

    fn fields_of(error: &AppError) -> Vec<(&str, &str)> {
        error
            .fields()
            .iter()
            .map(|problem| (problem.field.as_str(), problem.message.as_str()))
            .collect()
    }

    #[test]
    fn an_own_prompt_is_checked_for_variables_and_required_parts() {
        let mut template = default_template();
        template.members[1].prompt = Some(String::from("Build {{ticketId}} with {{bogus}}"));
        let error = check(&template).unwrap_err();
        assert_eq!(error.code(), "team-template-invalid");
        let problems = fields_of(&error);
        assert!(
            problems
                .iter()
                .all(|(name, _)| *name == "members[1].prompt")
        );
        assert!(problems.iter().any(|(_, text)| text.contains("{{bogus}}")));
        assert!(
            problems
                .iter()
                .any(|(_, text)| text.contains("team_report"))
        );
    }

    #[test]
    fn a_broken_rule_names_its_field() {
        let mut template = default_template();
        template.name = String::from("Bad Name");
        assert_eq!(fields_of(&check(&template).unwrap_err())[0].0, "name");
        let mut template = default_template();
        template.max_rounds = 9;
        assert_eq!(fields_of(&check(&template).unwrap_err())[0].0, "maxRounds");
        let mut template = default_template();
        template.budget_tokens = Some(0);
        assert_eq!(
            fields_of(&check(&template).unwrap_err())[0].0,
            "budgetTokens"
        );
        let mut template = default_template();
        template.members[1].profile = Some(String::new());
        assert_eq!(
            fields_of(&check(&template).unwrap_err())[0].0,
            "members[1].profile"
        );
        assert_eq!(check(&default_template()).map_err(|e| e.code()), Ok(()));
    }
}
