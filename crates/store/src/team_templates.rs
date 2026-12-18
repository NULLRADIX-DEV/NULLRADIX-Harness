//! Team templates with their seats, and the team by default switch.

use std::collections::HashMap;

use async_trait::async_trait;
use nullradix_app::teams::catalog::{
    DefaultChange, DeleteOutcome, GoneProfile, NewTemplate, Saved, SettingsOutcome, SettingsRow,
    SettingsWrite, StoredSettings, StoredTemplate, TEMPLATES_PER_SCOPE_MAX, TeamTemplateRepository,
    TemplateEdit, WriteOutcome,
};
use nullradix_app::{AppError, Change, ChangeOp, Entity};
use nullradix_domain::{
    Id, Project, ReviewFocus, TeamMember, TeamRole, TeamTemplate, Timestamp, Version,
};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::error::{database, foreign_key_violation, unique_violation};
use crate::teams::{corrupt, parsed, small};
use crate::{Store, StoreError, change_feed};

struct TemplateRow {
    id: Uuid,
    project_id: Option<Uuid>,
    name: String,
    is_default: i64,
    max_rounds: i64,
    budget_cents: Option<i64>,
    budget_tokens: Option<i64>,
    created_at: i64,
    updated_at: i64,
    version: i64,
}

struct MemberRow {
    template_id: Uuid,
    role: String,
    slot: i64,
    profile_id: Option<Uuid>,
    /// The name the profile has now.
    current_name: Option<String>,
    /// The name it had when the template was saved.
    saved_name: Option<String>,
    focus: Option<String>,
    prompt: Option<String>,
}

impl TemplateRow {
    fn into_stored(self, members: Vec<MemberRow>) -> Result<StoredTemplate, StoreError> {
        let mut seats = Vec::with_capacity(members.len());
        let mut gone = Vec::new();
        for row in members {
            let role: TeamRole = parsed(&row.role, "template role")?;
            let slot = usize::try_from(row.slot).map_err(|_| corrupt("template slot"))?;
            let profile = match (row.profile_id, row.current_name) {
                (Some(_), Some(name)) => Some(name),
                _ => None,
            };
            if let (None, None, Some(name)) = (&profile, row.profile_id, row.saved_name) {
                gone.push(GoneProfile { role, slot, name });
            }
            seats.push(TeamMember {
                role,
                slot,
                profile,
                focus: row
                    .focus
                    .as_deref()
                    .map(|focus| parsed::<ReviewFocus>(focus, "template focus"))
                    .transpose()?,
                prompt: row.prompt,
            });
        }
        Ok(StoredTemplate {
            id: Id::from_uuid(self.id),
            project: self.project_id.map(Id::from_uuid),
            is_default: self.is_default != 0,
            template: TeamTemplate {
                name: self.name,
                max_rounds: small(self.max_rounds, "template rounds")?,
                budget_cents: self.budget_cents,
                budget_tokens: self.budget_tokens,
                members: seats,
            },
            gone,
            created_at: Timestamp::from_millis(self.created_at),
            updated_at: Timestamp::from_millis(self.updated_at),
            version: Version::from_stored(self.version),
        })
    }
}

fn assemble(
    rows: Vec<TemplateRow>,
    members: Vec<MemberRow>,
) -> Result<Vec<StoredTemplate>, StoreError> {
    let mut by_template: HashMap<Uuid, Vec<MemberRow>> = HashMap::new();
    for member in members {
        by_template
            .entry(member.template_id)
            .or_default()
            .push(member);
    }
    rows.into_iter()
        .map(|row| {
            let seats = by_template.remove(&row.id).unwrap_or_default();
            row.into_stored(seats)
        })
        .collect()
}

/// The templates of a project and the global ones, the project's first.
async fn load_scope(
    connection: &mut SqliteConnection,
    project: Option<Uuid>,
) -> Result<Vec<StoredTemplate>, AppError> {
    let rows = sqlx::query_as!(
        TemplateRow,
        r#"SELECT id AS "id: Uuid", project_id AS "project_id: Uuid", name, is_default,
                  max_rounds, budget_cents, budget_tokens, created_at, updated_at, version
           FROM team_templates
           WHERE project_id IS NULL OR project_id = ?1
           ORDER BY project_id IS NULL, name"#,
        project,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    let members = sqlx::query_as!(
        MemberRow,
        r#"SELECT m.template_id AS "template_id: Uuid", m.role, m.slot,
                  m.profile_id AS "profile_id: Uuid", p.name AS "current_name?",
                  m.profile_name AS saved_name, m.focus, m.prompt
           FROM team_template_members m
           JOIN team_templates t ON t.id = m.template_id
           LEFT JOIN dispatch_profiles p ON p.id = m.profile_id
           WHERE t.project_id IS NULL OR t.project_id = ?1
           ORDER BY m.template_id,
                    CASE m.role WHEN 'orchestrator' THEN 0 WHEN 'builder' THEN 1 ELSE 2 END,
                    m.slot"#,
        project,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    Ok(assemble(rows, members)?)
}

async fn load_one(
    connection: &mut SqliteConnection,
    id: Uuid,
) -> Result<Option<StoredTemplate>, AppError> {
    let rows = sqlx::query_as!(
        TemplateRow,
        r#"SELECT id AS "id: Uuid", project_id AS "project_id: Uuid", name, is_default,
                  max_rounds, budget_cents, budget_tokens, created_at, updated_at, version
           FROM team_templates WHERE id = ?"#,
        id,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    let members = sqlx::query_as!(
        MemberRow,
        r#"SELECT m.template_id AS "template_id: Uuid", m.role, m.slot,
                  m.profile_id AS "profile_id: Uuid", p.name AS "current_name?",
                  m.profile_name AS saved_name, m.focus, m.prompt
           FROM team_template_members m
           LEFT JOIN dispatch_profiles p ON p.id = m.profile_id
           WHERE m.template_id = ?
           ORDER BY CASE m.role WHEN 'orchestrator' THEN 0 WHEN 'builder' THEN 1 ELSE 2 END,
                    m.slot"#,
        id,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    Ok(assemble(rows, members)?.pop())
}

/// The first profile name of the seats that no profile has.
async fn unknown_profile(
    connection: &mut SqliteConnection,
    members: &[TeamMember],
) -> Result<Option<String>, AppError> {
    for name in members
        .iter()
        .filter_map(|member| member.profile.as_deref())
    {
        let found = sqlx::query_scalar!("SELECT 1 FROM dispatch_profiles WHERE name = ?", name)
            .fetch_optional(&mut *connection)
            .await
            .map_err(database)?;
        if found.is_none() {
            return Ok(Some(name.to_owned()));
        }
    }
    Ok(None)
}

async fn write_members(
    connection: &mut SqliteConnection,
    template: Uuid,
    members: &[TeamMember],
) -> Result<(), AppError> {
    for member in members {
        let role = member.role.as_str();
        let slot = i64::try_from(member.slot).map_err(|_| corrupt("template slot"))?;
        let focus = member.focus.map(ReviewFocus::as_str);
        let profile = member.profile.as_deref();
        sqlx::query!(
            "INSERT INTO team_template_members
               (template_id, role, slot, profile_id, profile_name, focus, prompt)
             VALUES (?1, ?2, ?3, (SELECT id FROM dispatch_profiles WHERE name = ?4), ?4, ?5, ?6)",
            template,
            role,
            slot,
            profile,
            focus,
            member.prompt,
        )
        .execute(&mut *connection)
        .await
        .map_err(database)?;
    }
    Ok(())
}

/// Ends the default of the scope other than `keep`, one change per template.
async fn demote(
    connection: &mut SqliteConnection,
    project: Option<Uuid>,
    keep: Uuid,
    at: Timestamp,
) -> Result<Vec<Change>, AppError> {
    let millis = at.as_millis();
    let demoted = sqlx::query_scalar!(
        r#"UPDATE team_templates
           SET is_default = 0, updated_at = ?3, version = version + 1
           WHERE is_default = 1 AND id <> ?2 AND project_id IS ?1
           RETURNING id AS "id: Uuid""#,
        project,
        keep,
        millis,
    )
    .fetch_all(&mut *connection)
    .await
    .map_err(database)?;
    let mut changes = Vec::with_capacity(demoted.len());
    for id in demoted {
        changes.push(
            change_feed::record(
                &mut *connection,
                Entity::TeamTemplate,
                id,
                ChangeOp::Update,
                at,
            )
            .await?,
        );
    }
    Ok(changes)
}

fn name_taken(error: &sqlx::Error) -> bool {
    unique_violation(error, "team_templates.name")
}

/// Reads the saved template back and closes the write.
async fn saved(
    mut write: sqlx::Transaction<'static, sqlx::Sqlite>,
    id: Uuid,
    changes: Vec<Change>,
) -> Result<WriteOutcome, AppError> {
    let template = load_one(&mut write, id)
        .await?
        .ok_or_else(|| corrupt("template row"))?;
    write.commit().await.map_err(database)?;
    Ok(WriteOutcome::Saved(Box::new(Saved { template, changes })))
}

#[async_trait]
impl TeamTemplateRepository for Store {
    async fn list(&self, project: Option<Id<Project>>) -> Result<Vec<StoredTemplate>, AppError> {
        let project = project.map(|project| project.as_uuid());
        // one snapshot keeps the templates and their seats together
        let mut read = self.reader.begin().await.map_err(database)?;
        load_scope(&mut read, project).await
    }

    async fn get(&self, id: Id<TeamTemplate>) -> Result<Option<StoredTemplate>, AppError> {
        let mut read = self.reader.begin().await.map_err(database)?;
        load_one(&mut read, id.as_uuid()).await
    }

    async fn insert(&self, new: &NewTemplate) -> Result<WriteOutcome, AppError> {
        let id = new.id.as_uuid();
        let project = new.project.map(|project| project.as_uuid());
        let template = &new.template;
        let mut write = self.begin().await?;
        if let Some(name) = unknown_profile(&mut write, &template.members).await? {
            return Ok(WriteOutcome::UnknownProfile(name));
        }
        let held = sqlx::query_scalar!(
            "SELECT count(*) FROM team_templates WHERE project_id IS ?",
            project
        )
        .fetch_one(&mut *write)
        .await
        .map_err(database)?;
        if held >= TEMPLATES_PER_SCOPE_MAX {
            return Ok(WriteOutcome::LimitReached);
        }
        let mut changes = Vec::new();
        if new.make_default {
            changes.extend(demote(&mut write, project, id, new.at).await?);
        }
        let millis = new.at.as_millis();
        let rounds = i64::from(template.max_rounds);
        let inserted = sqlx::query!(
            "INSERT INTO team_templates
               (id, project_id, name, is_default, max_rounds, budget_cents, budget_tokens,
                created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
            id,
            project,
            template.name,
            new.make_default,
            rounds,
            template.budget_cents,
            template.budget_tokens,
            millis,
        )
        .execute(&mut *write)
        .await;
        match inserted {
            Ok(_) => {}
            Err(error) if name_taken(&error) => return Ok(WriteOutcome::NameTaken),
            Err(error) if foreign_key_violation(&error) => return Ok(WriteOutcome::NoProject),
            Err(error) => return Err(database(error)),
        }
        write_members(&mut write, id, &template.members).await?;
        changes.push(
            change_feed::record(
                &mut write,
                Entity::TeamTemplate,
                id,
                ChangeOp::Insert,
                new.at,
            )
            .await?,
        );
        saved(write, id, changes).await
    }

    async fn update(&self, edit: &TemplateEdit) -> Result<WriteOutcome, AppError> {
        let id = edit.id.as_uuid();
        let mut write = self.begin().await?;
        let current = sqlx::query!(
            r#"SELECT project_id AS "project_id: Uuid", is_default, version
               FROM team_templates WHERE id = ?"#,
            id,
        )
        .fetch_optional(&mut *write)
        .await
        .map_err(database)?;
        let Some(current) = current else {
            return Ok(WriteOutcome::Missing);
        };
        if current.version != edit.expected.value() {
            return Ok(WriteOutcome::Stale);
        }
        if let Some(members) = &edit.members
            && let Some(name) = unknown_profile(&mut write, members).await?
        {
            return Ok(WriteOutcome::UnknownProfile(name));
        }
        let was_default = current.is_default != 0;
        let mut changes = Vec::new();
        let is_default = match edit.default {
            DefaultChange::Keep => was_default,
            DefaultChange::Make => {
                changes.extend(demote(&mut write, current.project_id, id, edit.at).await?);
                true
            }
            DefaultChange::Drop => {
                if was_default && current.project_id.is_none() {
                    return Ok(WriteOutcome::LastDefault);
                }
                false
            }
        };
        let millis = edit.at.as_millis();
        let rounds = i64::from(edit.max_rounds);
        let expected = edit.expected.value();
        let updated = sqlx::query!(
            "UPDATE team_templates
             SET name = ?, max_rounds = ?, budget_cents = ?, budget_tokens = ?, is_default = ?,
                 updated_at = ?, version = version + 1
             WHERE id = ? AND version = ?",
            edit.name,
            rounds,
            edit.budget_cents,
            edit.budget_tokens,
            is_default,
            millis,
            id,
            expected,
        )
        .execute(&mut *write)
        .await;
        match updated {
            Ok(done) if done.rows_affected() == 1 => {}
            Ok(_) => return Ok(WriteOutcome::Stale),
            Err(error) if name_taken(&error) => return Ok(WriteOutcome::NameTaken),
            Err(error) => return Err(database(error)),
        }
        if let Some(members) = &edit.members {
            sqlx::query!(
                "DELETE FROM team_template_members WHERE template_id = ?",
                id
            )
            .execute(&mut *write)
            .await
            .map_err(database)?;
            write_members(&mut write, id, members).await?;
        }
        changes.push(
            change_feed::record(
                &mut write,
                Entity::TeamTemplate,
                id,
                ChangeOp::Update,
                edit.at,
            )
            .await?,
        );
        saved(write, id, changes).await
    }

    async fn delete(
        &self,
        id: Id<TeamTemplate>,
        expected: Version,
        at: Timestamp,
    ) -> Result<DeleteOutcome, AppError> {
        let id = id.as_uuid();
        let mut write = self.begin().await?;
        let current = sqlx::query!(
            r#"SELECT project_id AS "project_id: Uuid", is_default, version
               FROM team_templates WHERE id = ?"#,
            id,
        )
        .fetch_optional(&mut *write)
        .await
        .map_err(database)?;
        let Some(current) = current else {
            return Ok(DeleteOutcome::Missing);
        };
        if current.version != expected.value() {
            return Ok(DeleteOutcome::Stale);
        }
        if current.is_default != 0 && current.project_id.is_none() {
            return Ok(DeleteOutcome::LastDefault);
        }
        // teams keep their snapshot; their link to the template has no foreign key to clear it
        sqlx::query!(
            "UPDATE teams SET template_id = NULL WHERE template_id = ?",
            id
        )
        .execute(&mut *write)
        .await
        .map_err(database)?;
        sqlx::query!("DELETE FROM team_templates WHERE id = ?", id)
            .execute(&mut *write)
            .await
            .map_err(database)?;
        let change =
            change_feed::record(&mut write, Entity::TeamTemplate, id, ChangeOp::Delete, at).await?;
        write.commit().await.map_err(database)?;
        Ok(DeleteOutcome::Deleted(vec![change]))
    }

    async fn settings(&self, project: Option<Id<Project>>) -> Result<StoredSettings, AppError> {
        let project = project.map(|project| project.as_uuid());
        let rows = sqlx::query!(
            r#"SELECT project_id AS "project_id: Uuid", by_default, version
               FROM team_settings WHERE project_id IS NULL OR project_id = ?"#,
            project,
        )
        .fetch_all(&self.reader)
        .await
        .map_err(database)?;
        let mut found = StoredSettings::default();
        for row in rows {
            let settings = SettingsRow {
                by_default: row.by_default != 0,
                version: Version::from_stored(row.version),
            };
            if row.project_id.is_some() {
                found.project = Some(settings);
            } else {
                found.global = Some(settings);
            }
        }
        Ok(found)
    }

    async fn put_settings(
        &self,
        project: Option<Id<Project>>,
        write: SettingsWrite,
        expected: Option<Version>,
        at: Timestamp,
    ) -> Result<SettingsOutcome, AppError> {
        let scope = project.map(|project| project.as_uuid());
        let millis = at.as_millis();
        let mut tx = self.begin().await?;
        let stored = sqlx::query_scalar!(
            "SELECT version FROM team_settings WHERE project_id IS ?",
            scope
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(database)?;
        let op = match (write, stored, expected) {
            (SettingsWrite::Set(value), None, None) => {
                let inserted = sqlx::query!(
                    "INSERT INTO team_settings (project_id, by_default, updated_at)
                     VALUES (?, ?, ?)",
                    scope,
                    value,
                    millis,
                )
                .execute(&mut *tx)
                .await;
                match inserted {
                    Ok(_) => ChangeOp::Insert,
                    Err(error) if foreign_key_violation(&error) => {
                        return Ok(SettingsOutcome::NoProject);
                    }
                    Err(error) => return Err(database(error)),
                }
            }
            (SettingsWrite::Set(value), Some(stored), Some(expected))
                if stored == expected.value() =>
            {
                sqlx::query!(
                    "UPDATE team_settings
                     SET by_default = ?, updated_at = ?, version = version + 1
                     WHERE project_id IS ?",
                    value,
                    millis,
                    scope,
                )
                .execute(&mut *tx)
                .await
                .map_err(database)?;
                ChangeOp::Update
            }
            (SettingsWrite::Clear, Some(stored), Some(expected)) if stored == expected.value() => {
                sqlx::query!("DELETE FROM team_settings WHERE project_id IS ?", scope)
                    .execute(&mut *tx)
                    .await
                    .map_err(database)?;
                ChangeOp::Delete
            }
            (SettingsWrite::Clear, None, None) => return Ok(SettingsOutcome::Saved(None)),
            _ => return Ok(SettingsOutcome::Stale),
        };
        let entity_id = scope.unwrap_or_else(Uuid::nil);
        let change = change_feed::record(&mut tx, Entity::TeamTemplate, entity_id, op, at).await?;
        tx.commit().await.map_err(database)?;
        Ok(SettingsOutcome::Saved(Some(change)))
    }
}
