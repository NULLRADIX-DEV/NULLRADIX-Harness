//! Team templates, global and per project, and the team by default switch.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use nullradix_app::auth::decision_needs_person;
use nullradix_app::teams::catalog::{
    DefaultChange, GoneProfile, StoredTemplate, TeamSettings, TemplatePatch,
};
use nullradix_domain::{
    Id, LimitChange, ROUNDS_DEFAULT, ReviewFocus, TeamMember, TeamRole, TeamTemplate,
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::teams::TeamRoleDto;
use crate::tickets::present;
use crate::{ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

impl From<TeamRoleDto> for TeamRole {
    fn from(role: TeamRoleDto) -> Self {
        match role {
            TeamRoleDto::Orchestrator => Self::Orchestrator,
            TeamRoleDto::Builder => Self::Builder,
            TeamRoleDto::Reviewer => Self::Reviewer,
        }
    }
}

/// What a reviewer looks at; `custom` uses only the prompt of the seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewFocusDto {
    Correctness,
    Security,
    Custom,
}

impl From<ReviewFocus> for ReviewFocusDto {
    fn from(focus: ReviewFocus) -> Self {
        match focus {
            ReviewFocus::Correctness => Self::Correctness,
            ReviewFocus::Security => Self::Security,
            ReviewFocus::Custom => Self::Custom,
        }
    }
}

impl From<ReviewFocusDto> for ReviewFocus {
    fn from(focus: ReviewFocusDto) -> Self {
        match focus {
            ReviewFocusDto::Correctness => Self::Correctness,
            ReviewFocusDto::Security => Self::Security,
            ReviewFocusDto::Custom => Self::Custom,
        }
    }
}

/// One seat of a template.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TemplateSeatDto {
    pub role: TeamRoleDto,
    /// 0 to 3, unique within the role.
    pub slot: u32,
    /// Name of a profile; left out follows the profile choice of the ticket.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Reviewers only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<ReviewFocusDto>,
    /// Replaces the built-in prompt of the seat, at most 20000 characters; blank means built-in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// Answers only: the profile was deleted and `profile` names it as saved; saving ignores it.
    #[serde(default)]
    #[schema(required = true)]
    pub profile_gone: bool,
}

impl TemplateSeatDto {
    fn from_member(member: &TeamMember, gone: &[GoneProfile]) -> Self {
        let lost = gone
            .iter()
            .find(|lost| lost.role == member.role && lost.slot == member.slot);
        Self {
            role: member.role.into(),
            slot: u32::try_from(member.slot).unwrap_or(u32::MAX),
            profile: lost.map_or_else(|| member.profile.clone(), |lost| Some(lost.name.clone())),
            focus: member.focus.map(Into::into),
            prompt: member.prompt.clone(),
            profile_gone: lost.is_some(),
        }
    }
}

impl From<TemplateSeatDto> for TeamMember {
    fn from(member: TemplateSeatDto) -> Self {
        Self {
            role: member.role.into(),
            slot: usize::try_from(member.slot).unwrap_or(usize::MAX),
            profile: member.profile,
            focus: member.focus.map(Into::into),
            prompt: member.prompt,
        }
    }
}

/// A template of one scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamTemplateDto {
    pub id: Uuid,
    /// The project the template belongs to; none for a global template.
    pub project_id: Option<Uuid>,
    /// 1 to 40 characters from a-z, 0-9 and -; never `single`; unique in the scope.
    pub name: String,
    /// The template a ticket gets without a `team:` label; one per scope.
    pub is_default: bool,
    /// 1 to 5.
    pub max_rounds: u32,
    /// Budget of one team in cents; none means no cap.
    pub budget_cents: Option<i64>,
    /// Token budget of one team; none means no cap.
    pub budget_tokens: Option<i64>,
    /// One orchestrator, one to four builders and up to three reviewers.
    pub members: Vec<TemplateSeatDto>,
    /// Why teams cannot use the template now, such as a deleted profile; none when they can.
    pub problem: Option<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub version: i64,
}

impl From<&StoredTemplate> for TeamTemplateDto {
    fn from(stored: &StoredTemplate) -> Self {
        let template = &stored.template;
        Self {
            id: stored.id.as_uuid(),
            project_id: stored.project.map(|project| project.as_uuid()),
            name: template.name.clone(),
            is_default: stored.is_default,
            max_rounds: template.max_rounds,
            budget_cents: template.budget_cents,
            budget_tokens: template.budget_tokens,
            members: template
                .members
                .iter()
                .map(|member| TemplateSeatDto::from_member(member, &stored.gone))
                .collect(),
            problem: stored.problem().map(|problem| problem.to_string()),
            created_at: stored.created_at.as_millis(),
            updated_at: stored.updated_at.as_millis(),
            version: stored.version.value(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TeamTemplateList {
    /// The project's templates, then the global ones.
    pub items: Vec<TeamTemplateDto>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CreateTeamTemplate {
    /// The project the template is for; left out makes a global template.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    pub name: String,
    /// 1 to 5; left out takes 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rounds: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_cents: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_tokens: Option<i64>,
    pub members: Vec<TemplateSeatDto>,
    /// Makes this the default of its scope; the former default stops being it.
    #[serde(default)]
    pub is_default: bool,
}

/// A change of a template; left out fields stay, `null` removes a budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateTeamTemplate {
    /// Version the change is based on; a newer stored version fails with `version-conflict`.
    pub version: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rounds: Option<u32>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<i64>, nullable)]
    pub budget_cents: Option<Option<i64>>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    #[schema(value_type = Option<i64>, nullable)]
    pub budget_tokens: Option<Option<i64>>,
    /// Replaces every seat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<TemplateSeatDto>>,
    /// `true` moves the scope default here; `false` drops it, which the global one refuses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_default: Option<bool>,
}

#[expect(
    clippy::option_option,
    reason = "missing keeps a budget, null removes it"
)]
fn change_of(sent: Option<Option<i64>>) -> LimitChange<i64> {
    match sent {
        None => LimitChange::Keep,
        Some(None) => LimitChange::Clear,
        Some(Some(value)) => LimitChange::Set(value),
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Path)]
pub(crate) struct TemplatePath {
    /// Id of the template.
    id: Uuid,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct ScopeQuery {
    /// The project; left out reads the global scope.
    project_id: Option<Uuid>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct DeleteTemplateQuery {
    /// Version the deletion is based on.
    version: i64,
}

#[utoipa::path(
    get,
    path = "/team-templates",
    tag = "teams",
    params(ScopeQuery),
    responses(
        (status = 200, body = TeamTemplateList),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
    )
)]
pub(crate) async fn list_team_templates(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<ScopeQuery>,
) -> Result<Json<TeamTemplateList>, ApiError> {
    let rows = state
        .team_templates
        .list(query.project_id.map(Id::from_uuid))
        .await?;
    Ok(Json(TeamTemplateList {
        items: rows.iter().map(TeamTemplateDto::from).collect(),
    }))
}

#[utoipa::path(
    post,
    path = "/team-templates",
    tag = "teams",
    request_body = CreateTeamTemplate,
    responses(
        (status = 201, body = TeamTemplateDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
        (status = 409, description = "`team-template-name-taken`: the scope has a template of this name", body = Problem),
        (status = 422, description = "`team-template-invalid` with the field problems `name`, `maxRounds`, `budgetCents`, `budgetTokens`, `members`, `members[i].profile` (also for a profile that does not exist) and `members[i].prompt` (unknown variables or missing parts); `team-template-limit` when the scope holds 50 templates already", body = Problem),
    )
)]
pub(crate) async fn create_team_template(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiJson(input): ApiJson<CreateTeamTemplate>,
) -> Result<(StatusCode, Json<TeamTemplateDto>), ApiError> {
    refuse_agent(context, || decision_needs_person("changing team templates"))?;
    let template = TeamTemplate {
        name: input.name,
        max_rounds: input.max_rounds.unwrap_or(ROUNDS_DEFAULT),
        budget_cents: input.budget_cents,
        budget_tokens: input.budget_tokens,
        members: input.members.into_iter().map(Into::into).collect(),
    };
    let stored = state
        .team_templates
        .create(
            input.project_id.map(Id::from_uuid),
            template,
            input.is_default,
        )
        .await?;
    Ok((StatusCode::CREATED, Json(TeamTemplateDto::from(&stored))))
}

#[utoipa::path(
    patch,
    path = "/team-templates/{id}",
    tag = "teams",
    params(TemplatePath),
    request_body = UpdateTeamTemplate,
    responses(
        (status = 200, body = TeamTemplateDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`team-template-not-found`", body = Problem),
        (status = 409, description = "`version-conflict`, `team-template-name-taken`, or `team-template-last-default` when the global default is told to stop being one", body = Problem),
        (status = 422, description = "`team-template-invalid` with the field problems of a new template; `version-invalid` for a version below 1", body = Problem),
    )
)]
pub(crate) async fn update_team_template(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TemplatePath>,
    ApiJson(input): ApiJson<UpdateTeamTemplate>,
) -> Result<Json<TeamTemplateDto>, ApiError> {
    refuse_agent(context, || decision_needs_person("changing team templates"))?;
    let change = TemplatePatch {
        name: input.name,
        max_rounds: input.max_rounds,
        budget_cents: change_of(input.budget_cents),
        budget_tokens: change_of(input.budget_tokens),
        members: input
            .members
            .map(|members| members.into_iter().map(Into::into).collect()),
        default: match input.is_default {
            None => DefaultChange::Keep,
            Some(true) => DefaultChange::Make,
            Some(false) => DefaultChange::Drop,
        },
    };
    let stored = state
        .team_templates
        .update(Id::from_uuid(path.id), input.version, change)
        .await?;
    Ok(Json(TeamTemplateDto::from(&stored)))
}

#[utoipa::path(
    delete,
    path = "/team-templates/{id}",
    tag = "teams",
    params(TemplatePath, DeleteTemplateQuery),
    responses(
        (status = 204, description = "Deleted; running teams keep their snapshot"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`team-template-not-found`", body = Problem),
        (status = 409, description = "`version-conflict`, or `team-template-last-default` for the global default", body = Problem),
        (status = 422, description = "`query-invalid` without a version; `version-invalid` for one below 1", body = Problem),
    )
)]
pub(crate) async fn delete_team_template(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TemplatePath>,
    ApiQuery(query): ApiQuery<DeleteTemplateQuery>,
) -> Result<StatusCode, ApiError> {
    refuse_agent(context, || decision_needs_person("changing team templates"))?;
    state
        .team_templates
        .delete(Id::from_uuid(path.id), query.version)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The team by default switch of one scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TeamSettingsDto {
    /// The project; none for the global switch.
    pub project_id: Option<Uuid>,
    /// The value of this scope; none for a project without an override.
    pub by_default: Option<bool>,
    /// What tickets of the project get: its override, else the global switch.
    pub effective: bool,
    /// 0 while the scope has no row; the version to send when saving otherwise.
    pub version: i64,
}

impl From<&TeamSettings> for TeamSettingsDto {
    fn from(settings: &TeamSettings) -> Self {
        Self {
            project_id: settings.project.map(|project| project.as_uuid()),
            by_default: settings.by_default,
            effective: settings.effective,
            version: settings.version.map_or(0, nullradix_domain::Version::value),
        }
    }
}

/// Sets or removes the switch of a scope.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PutTeamSettings {
    /// The project to override the switch for; left out sets the global switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<Uuid>,
    /// `null` or left out removes the override of a project; the global switch needs a value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by_default: Option<bool>,
    /// The version read last; 0 only while the scope has no row.
    pub version: i64,
}

#[utoipa::path(
    get,
    path = "/team-settings",
    tag = "teams",
    params(ScopeQuery),
    responses(
        (status = 200, body = TeamSettingsDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
    )
)]
pub(crate) async fn get_team_settings(
    State(state): State<ApiState>,
    ApiQuery(query): ApiQuery<ScopeQuery>,
) -> Result<Json<TeamSettingsDto>, ApiError> {
    let settings = state
        .team_templates
        .settings(query.project_id.map(Id::from_uuid))
        .await?;
    Ok(Json(TeamSettingsDto::from(&settings)))
}

#[utoipa::path(
    put,
    path = "/team-settings",
    tag = "teams",
    request_body = PutTeamSettings,
    responses(
        (status = 200, description = "The switch as it reads now", body = TeamSettingsDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
        (status = 409, description = "`version-conflict`", body = Problem),
        (status = 422, description = "`team-settings-invalid` for the global switch without a value; `version-invalid` for a negative version", body = Problem),
    )
)]
pub(crate) async fn put_team_settings(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiJson(input): ApiJson<PutTeamSettings>,
) -> Result<Json<TeamSettingsDto>, ApiError> {
    refuse_agent(context, || {
        decision_needs_person("changing the team setting")
    })?;
    let settings = state
        .team_templates
        .put_settings(
            input.project_id.map(Id::from_uuid),
            input.by_default,
            input.version,
        )
        .await?;
    Ok(Json(TeamSettingsDto::from(&settings)))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, header};
    use serde_json::{Value, json};
    use uuid::Uuid;

    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, local, open_session, send, test_api,
    };

    async fn call(api: &TestApi, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let request = bearer(Request::builder().method(method).uri(path), &api.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    async fn project(api: &TestApi) -> Uuid {
        api.projects
            .create("ARC", "Arches")
            .await
            .unwrap()
            .id()
            .as_uuid()
    }

    fn members() -> Value {
        json!([
            { "role": "orchestrator", "slot": 0, "profile": "medium" },
            { "role": "builder", "slot": 0 },
            { "role": "reviewer", "slot": 0, "profile": "medium", "focus": "security" },
        ])
    }

    fn input(name: &str, project: Option<Uuid>) -> Value {
        json!({ "projectId": project, "name": name, "members": members() })
    }

    #[tokio::test]
    async fn the_seeded_default_is_listed_and_a_template_round_trips() {
        let api = test_api().await;
        let project = project(&api).await;
        let (status, list) = call(&api, "GET", "/api/v1/team-templates", None).await;
        assert_eq!(status, 200, "{list}");
        let items = list["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["name"], "default");
        assert_eq!(items[0]["isDefault"], true);
        assert_eq!(items[0]["projectId"], Value::Null);
        assert_eq!(items[0]["maxRounds"], 3);
        assert_eq!(items[0]["problem"], Value::Null);
        assert_eq!(items[0]["members"].as_array().unwrap().len(), 5);
        assert_eq!(items[0]["members"][0]["profile"], "medium");

        let (status, created) = call(
            &api,
            "POST",
            "/api/v1/team-templates",
            Some(input("fast", Some(project))),
        )
        .await;
        assert_eq!(status, 201, "{created}");
        assert_eq!(created["projectId"], json!(project));
        assert_eq!(created["maxRounds"], 3);
        assert_eq!(created["version"], 1);
        let id = created["id"].as_str().unwrap().to_owned();

        let url = format!("/api/v1/team-templates?projectId={project}");
        let (_, list) = call(&api, "GET", &url, None).await;
        let names: Vec<&str> = list["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["fast", "default"]);

        let (status, patched) = call(
            &api,
            "PATCH",
            &format!("/api/v1/team-templates/{id}"),
            Some(json!({
                "version": 1, "maxRounds": 5, "budgetCents": 900, "isDefault": true
            })),
        )
        .await;
        assert_eq!(status, 200, "{patched}");
        assert_eq!(
            (
                &patched["maxRounds"],
                &patched["budgetCents"],
                &patched["isDefault"]
            ),
            (&json!(5), &json!(900), &json!(true))
        );
        assert_eq!(patched["version"], 2);
        let (_, patched) = call(
            &api,
            "PATCH",
            &format!("/api/v1/team-templates/{id}"),
            Some(json!({ "version": 2, "budgetCents": null })),
        )
        .await;
        assert_eq!(patched["budgetCents"], Value::Null);
        assert_eq!(patched["maxRounds"], 5);

        let (status, _) = call(
            &api,
            "DELETE",
            &format!("/api/v1/team-templates/{id}?version=3"),
            None,
        )
        .await;
        assert_eq!(status, 204);
        let (_, list) = call(&api, "GET", &url, None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn refusals_carry_their_codes() {
        let api = test_api().await;
        let post = |body: Value| call(&api, "POST", "/api/v1/team-templates", Some(body));
        let (status, taken) = {
            post(input("dup", None)).await;
            post(input("dup", None)).await
        };
        assert_eq!(
            (status, &taken["code"]),
            (409, &json!("team-template-name-taken"))
        );
        let (status, bad) = post(input("single", None)).await;
        assert_eq!(
            (status, &bad["code"]),
            (422, &json!("team-template-invalid"))
        );
        assert_eq!(bad["errors"][0]["field"], "name");
        let (status, bad) = post(json!({
            "name": "odd",
            "members": [
                { "role": "orchestrator", "slot": 0, "profile": "nowhere" },
                { "role": "builder", "slot": 0 },
            ]
        }))
        .await;
        assert_eq!(
            (status, &bad["code"]),
            (422, &json!("team-template-invalid"))
        );
        assert_eq!(bad["errors"][0]["field"], "members[0].profile");
        let (status, bad) = post(json!({
            "name": "odd",
            "members": [
                { "role": "orchestrator", "slot": 0 },
                { "role": "builder", "slot": 0, "prompt": "Build {{ticketId}} {{bogus}}" },
            ]
        }))
        .await;
        assert_eq!(status, 422, "{bad}");
        assert_eq!(bad["errors"][0]["field"], "members[1].prompt");
        let (status, missing) = post(input("x", Some(Uuid::from_u128(9)))).await;
        assert_eq!(
            (status, &missing["code"]),
            (404, &json!("project-not-found"))
        );

        let id = Uuid::from_u128(5);
        let (status, gone) = call(
            &api,
            "PATCH",
            &format!("/api/v1/team-templates/{id}"),
            Some(json!({ "version": 1 })),
        )
        .await;
        assert_eq!(
            (status, &gone["code"]),
            (404, &json!("team-template-not-found"))
        );
        let (_, list) = call(&api, "GET", "/api/v1/team-templates", None).await;
        let default = list["items"][0]["id"].as_str().unwrap().to_owned();
        let (status, refused) = call(
            &api,
            "DELETE",
            &format!("/api/v1/team-templates/{default}?version=1"),
            None,
        )
        .await;
        assert_eq!(
            (status, &refused["code"]),
            (409, &json!("team-template-last-default"))
        );
        let (status, stale) = call(
            &api,
            "PATCH",
            &format!("/api/v1/team-templates/{default}"),
            Some(json!({ "version": 4, "maxRounds": 2 })),
        )
        .await;
        assert_eq!((status, &stale["code"]), (409, &json!("version-conflict")));
        let (status, bad) = call(
            &api,
            "GET",
            &format!("/api/v1/team-templates?projectId={}", Uuid::from_u128(9)),
            None,
        )
        .await;
        assert_eq!((status, &bad["code"]), (404, &json!("project-not-found")));
    }

    #[tokio::test]
    async fn the_switch_is_read_set_and_removed_per_scope() {
        let api = test_api().await;
        let project = project(&api).await;
        let (status, global) = call(&api, "GET", "/api/v1/team-settings", None).await;
        assert_eq!(status, 200, "{global}");
        assert_eq!(
            (
                &global["byDefault"],
                &global["effective"],
                &global["version"]
            ),
            (&json!(false), &json!(false), &json!(1))
        );
        let (_, on) = call(
            &api,
            "PUT",
            "/api/v1/team-settings",
            Some(json!({ "byDefault": true, "version": 1 })),
        )
        .await;
        assert_eq!(
            (&on["byDefault"], &on["version"]),
            (&json!(true), &json!(2))
        );
        let url = format!("/api/v1/team-settings?projectId={project}");
        let (_, own) = call(&api, "GET", &url, None).await;
        assert_eq!(
            (&own["byDefault"], &own["effective"], &own["version"]),
            (&Value::Null, &json!(true), &json!(0))
        );
        let (status, off) = call(
            &api,
            "PUT",
            "/api/v1/team-settings",
            Some(json!({ "projectId": project, "byDefault": false, "version": 0 })),
        )
        .await;
        assert_eq!(status, 200, "{off}");
        assert_eq!(
            (&off["byDefault"], &off["effective"]),
            (&json!(false), &json!(false))
        );
        let (status, stale) = call(
            &api,
            "PUT",
            "/api/v1/team-settings",
            Some(json!({ "projectId": project, "byDefault": true, "version": 0 })),
        )
        .await;
        assert_eq!((status, &stale["code"]), (409, &json!("version-conflict")));
        let (status, removed) = call(
            &api,
            "PUT",
            "/api/v1/team-settings",
            Some(json!({ "projectId": project, "byDefault": null, "version": 1 })),
        )
        .await;
        assert_eq!(status, 200, "{removed}");
        assert_eq!(
            (
                &removed["byDefault"],
                &removed["effective"],
                &removed["version"]
            ),
            (&Value::Null, &json!(true), &json!(0))
        );
        let (status, bad) = call(
            &api,
            "PUT",
            "/api/v1/team-settings",
            Some(json!({ "byDefault": null, "version": 2 })),
        )
        .await;
        assert_eq!(
            (status, &bad["code"]),
            (422, &json!("team-settings-invalid"))
        );
    }

    #[tokio::test]
    async fn a_run_or_a_session_of_an_agent_may_read_but_not_change() {
        let api = test_api().await;
        let cookie = open_session(&api).await;
        for mark in [in_run, in_session] {
            let request = mark(as_person(Request::get("/api/v1/team-templates"), &cookie))
                .body(Body::empty())
                .unwrap();
            let (status, _, body) = send(&api.router, request).await;
            assert_eq!(status, 200, "{body}");
            let writes = [
                (
                    "POST",
                    "/api/v1/team-templates".to_owned(),
                    input("sneaky", None),
                ),
                (
                    "PUT",
                    "/api/v1/team-settings".to_owned(),
                    json!({ "byDefault": true, "version": 1 }),
                ),
                (
                    "PATCH",
                    format!("/api/v1/team-templates/{}", Uuid::from_u128(1)),
                    json!({ "version": 1 }),
                ),
            ];
            for (method, url, body) in writes {
                let request = mark(as_person(
                    Request::builder().method(method).uri(url),
                    &cookie,
                ))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
                let (status, _, problem) = send(&api.router, request).await;
                assert_eq!(status, 403, "{method}");
                assert_eq!(problem["code"], "decision-needs-person");
            }
            let request = mark(as_person(
                Request::delete(format!(
                    "/api/v1/team-templates/{}?version=1",
                    Uuid::from_u128(1)
                )),
                &cookie,
            ))
            .body(Body::empty())
            .unwrap();
            let (status, _, problem) = send(&api.router, request).await;
            assert_eq!(status, 403);
            assert_eq!(problem["code"], "decision-needs-person");
        }
        let (_, list) = call(&api, "GET", "/api/v1/team-templates", None).await;
        assert_eq!(list["items"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn the_templates_need_a_login() {
        let api = test_api().await;
        for url in ["/api/v1/team-templates", "/api/v1/team-settings"] {
            let request = local(Request::get(url)).body(Body::empty()).unwrap();
            let (status, _, _) = send(&api.router, request).await;
            assert_eq!(status, 401, "{url}");
        }
    }
}
