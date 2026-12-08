//! The ticket templates of a project: prefilled description, acceptance, labels and priority.

use axum::Json;
use axum::extract::{Extension, State};
use axum::http::StatusCode;
use nullradix_app::auth::decision_needs_person;
use nullradix_app::ticket_templates::TemplateState;
use nullradix_domain::{Id, TicketTemplate, TicketTemplateDraft};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::auth::{AgentContext, refuse_agent};
use crate::tickets::PriorityDto;
use crate::{ApiError, ApiJson, ApiPath, ApiQuery, ApiState, Problem};

/// One template; the ticket takes its texts, labels and priority when it is started from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TicketTemplateDto {
    /// 1 to 60 characters; unique in the project ignoring case.
    pub name: String,
    /// Markdown, at most 8000 characters.
    pub description: String,
    /// At most 4000 characters.
    pub acceptance: String,
    /// At most 20, written as ticket labels are.
    pub labels: Vec<String>,
    pub priority: Option<PriorityDto>,
}

impl From<&TicketTemplate> for TicketTemplateDto {
    fn from(template: &TicketTemplate) -> Self {
        Self {
            name: template.name().to_owned(),
            description: template.description().to_owned(),
            acceptance: template.acceptance().to_owned(),
            labels: template.labels().to_vec(),
            priority: template.priority().map(PriorityDto::from),
        }
    }
}

impl From<TicketTemplateDto> for TicketTemplateDraft {
    fn from(template: TicketTemplateDto) -> Self {
        Self {
            name: template.name,
            description: template.description,
            acceptance: template.acceptance,
            labels: template.labels,
            priority: template.priority.map(Into::into),
        }
    }
}

/// The templates of a project in order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TicketTemplatesDto {
    /// At most 20; none when the project saved an empty list.
    pub items: Vec<TicketTemplateDto>,
    /// 0 until the first save; a restore of the built-ins raises it like a save does.
    pub version: i64,
}

impl From<TemplateState> for TicketTemplatesDto {
    fn from(state: TemplateState) -> Self {
        Self {
            items: state
                .templates
                .items()
                .iter()
                .map(TicketTemplateDto::from)
                .collect(),
            version: state.version.map_or(0, nullradix_domain::Version::value),
        }
    }
}

/// Replaces the whole list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PutTicketTemplates {
    /// The version read last; 0 only while nothing was ever saved.
    pub version: i64,
    pub items: Vec<TicketTemplateDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct VersionQuery {
    /// The saved version to remove, from 1.
    version: i64,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct TemplatesPath {
    /// Project id.
    project_id: Uuid,
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/ticket-templates",
    tag = "projects",
    params(TemplatesPath),
    responses(
        (status = 200, description = "The saved templates, or the built-in ones: version 0 until the first save, the version of the restore after one", body = TicketTemplatesDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
    )
)]
pub(crate) async fn ticket_templates(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<TemplatesPath>,
) -> Result<Json<TicketTemplatesDto>, ApiError> {
    let saved = state
        .ticket_templates
        .get(Id::from_uuid(path.project_id))
        .await?;
    Ok(Json(saved.into()))
}

#[utoipa::path(
    put,
    path = "/projects/{projectId}/ticket-templates",
    tag = "projects",
    params(TemplatesPath),
    request_body = PutTicketTemplates,
    responses(
        (status = 200, description = "The new state", body = TicketTemplatesDto),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
        (status = 409, description = "`version-conflict`: something else is saved now", body = Problem),
        (status = 422, description = "`ticket-templates-invalid` with the field problems `items`, `items[i].name`, `.description`, `.acceptance` and `.labels`; `version-invalid` for a negative version", body = Problem),
    )
)]
pub(crate) async fn put_ticket_templates(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TemplatesPath>,
    ApiJson(body): ApiJson<PutTicketTemplates>,
) -> Result<Json<TicketTemplatesDto>, ApiError> {
    refuse_agent(context, || {
        decision_needs_person("changing ticket templates")
    })?;
    let drafts: Vec<TicketTemplateDraft> = body.items.into_iter().map(Into::into).collect();
    let saved = state
        .ticket_templates
        .put(Id::from_uuid(path.project_id), body.version, &drafts)
        .await?;
    Ok(Json(saved.into()))
}

#[utoipa::path(
    delete,
    path = "/projects/{projectId}/ticket-templates",
    tag = "projects",
    params(TemplatesPath, VersionQuery),
    responses(
        (status = 204, description = "The built-in templates show again; the version still rises"),
        (status = 401, body = Problem),
        (status = 403, description = "`decision-needs-person` for a run or session of an agent", body = Problem),
        (status = 404, description = "`project-not-found`", body = Problem),
        (status = 409, description = "`version-conflict`, also when nothing was ever saved", body = Problem),
        (status = 422, description = "`query-invalid` without a version; `version-invalid` for one below 1", body = Problem),
    )
)]
pub(crate) async fn delete_ticket_templates(
    State(state): State<ApiState>,
    Extension(context): Extension<AgentContext>,
    ApiPath(path): ApiPath<TemplatesPath>,
    ApiQuery(query): ApiQuery<VersionQuery>,
) -> Result<StatusCode, ApiError> {
    refuse_agent(context, || {
        decision_needs_person("changing ticket templates")
    })?;
    state
        .ticket_templates
        .clear(Id::from_uuid(path.project_id), query.version)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, header};
    use nullradix_app::Entity;
    use serde_json::{Value, json};
    use uuid::Uuid;

    use crate::tests::{
        TestApi, as_person, bearer, in_run, in_session, local, open_session, send, test_api,
    };

    async fn project(api: &TestApi) -> Uuid {
        api.projects
            .create("ARC", "Arches")
            .await
            .unwrap()
            .id()
            .as_uuid()
    }

    fn path(project: Uuid) -> String {
        format!("/api/v1/projects/{project}/ticket-templates")
    }

    async fn get(api: &TestApi, project: Uuid) -> (u16, Value) {
        let request = bearer(Request::get(path(project)), &api.token)
            .body(Body::empty())
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    async fn put(api: &TestApi, project: Uuid, body: &Value) -> (u16, Value) {
        let request = bearer(Request::put(path(project)), &api.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    async fn delete(api: &TestApi, project: Uuid, query: &str) -> (u16, Value) {
        let request = bearer(
            Request::delete(format!("{}{query}", path(project))),
            &api.token,
        )
        .body(Body::empty())
        .unwrap();
        let (status, _, json) = send(&api.router, request).await;
        (status.as_u16(), json)
    }

    fn template(name: &str) -> Value {
        json!({
            "name": name, "description": "## Why\n", "acceptance": "- done",
            "labels": ["a"], "priority": "high"
        })
    }

    #[tokio::test]
    async fn nothing_saved_answers_the_built_ins_as_version_zero() {
        let api = test_api().await;
        let project = project(&api).await;
        let (status, body) = get(&api, project).await;
        assert_eq!(status, 200, "{body}");
        assert_eq!(body["version"], 0);
        let names: Vec<_> = body["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].clone())
            .collect();
        assert_eq!(names, [json!("Bug"), json!("Feature"), json!("Refactor")]);
        assert_eq!(body["items"][0]["labels"], json!(["bug"]));
        assert_eq!(body["items"][0]["priority"], Value::Null);
    }

    #[tokio::test]
    async fn a_save_answers_the_new_state_and_a_delete_brings_the_built_ins_back() {
        let api = test_api().await;
        let project = project(&api).await;
        let (status, saved) = put(
            &api,
            project,
            &json!({ "version": 0, "items": [template("Chore")] }),
        )
        .await;
        assert_eq!(status, 200, "{saved}");
        assert_eq!(saved, json!({ "items": [template("Chore")], "version": 1 }));
        assert_eq!(get(&api, project).await.1, saved);
        let (status, _) = delete(&api, project, "?version=1").await;
        assert_eq!(status, 204);
        assert_eq!(get(&api, project).await.1["version"], 2);
    }

    #[tokio::test]
    async fn a_stale_version_conflicts_and_a_duplicate_name_names_its_field() {
        let api = test_api().await;
        let project = project(&api).await;
        put(&api, project, &json!({ "version": 0, "items": [] })).await;
        let (status, problem) = put(&api, project, &json!({ "version": 0, "items": [] })).await;
        assert_eq!(
            (status, &problem["code"]),
            (409, &json!("version-conflict"))
        );
        let (status, problem) = put(
            &api,
            project,
            &json!({ "version": 1, "items": [template("Bug"), template("bug")] }),
        )
        .await;
        assert_eq!(
            (status, &problem["code"]),
            (422, &json!("ticket-templates-invalid"))
        );
        assert_eq!(problem["errors"][0]["field"], "items[1].name");
        let (status, problem) = put(&api, project, &json!({ "version": -1, "items": [] })).await;
        assert_eq!((status, &problem["code"]), (422, &json!("version-invalid")));
    }

    #[tokio::test]
    async fn a_body_that_is_not_valid_is_refused() {
        let api = test_api().await;
        let project = project(&api).await;
        for body in [
            json!({ "items": [] }),
            json!({ "version": 0 }),
            json!({ "version": 0, "items": [], "extra": 1 }),
            json!({ "version": 0, "items": [{ "name": "A", "description": "", "acceptance": "", "labels": [], "priority": "soon" }] }),
            json!({ "version": 0, "items": [{ "name": "A", "description": "", "acceptance": "", "labels": [], "priority": null, "title": "x" }] }),
        ] {
            let (status, problem) = put(&api, project, &body).await;
            assert_eq!(status, 422, "{body} {problem}");
        }
        assert_eq!(get(&api, project).await.1["version"], 0);
    }

    #[tokio::test]
    async fn a_delete_needs_a_version_from_one_and_conflicts_when_nothing_is_saved() {
        let api = test_api().await;
        let project = project(&api).await;
        assert_eq!(delete(&api, project, "").await.0, 422);
        assert_eq!(delete(&api, project, "?version=0").await.0, 422);
        let (status, problem) = delete(&api, project, "?version=1").await;
        assert_eq!(
            (status, &problem["code"]),
            (409, &json!("version-conflict"))
        );
    }

    #[tokio::test]
    async fn an_unknown_project_is_not_found_for_every_route() {
        let api = test_api().await;
        let unknown = Uuid::from_u128(0x63);
        assert_eq!(get(&api, unknown).await.1["code"], "project-not-found");
        let (status, problem) = put(&api, unknown, &json!({ "version": 0, "items": [] })).await;
        assert_eq!(
            (status, &problem["code"]),
            (404, &json!("project-not-found"))
        );
        let (status, problem) = delete(&api, unknown, "?version=1").await;
        assert_eq!(
            (status, &problem["code"]),
            (404, &json!("project-not-found"))
        );
    }

    #[tokio::test]
    async fn a_run_or_a_session_of_an_agent_may_read_but_not_change() {
        let api = test_api().await;
        let project = project(&api).await;
        put(
            &api,
            project,
            &json!({ "version": 0, "items": [template("Chore")] }),
        )
        .await;
        let cookie = open_session(&api).await;
        for mark in [in_run, in_session] {
            let request = mark(as_person(Request::get(path(project)), &cookie))
                .body(Body::empty())
                .unwrap();
            let (status, _, body) = send(&api.router, request).await;
            assert_eq!(status, 200, "{body}");
            let request = mark(as_person(Request::put(path(project)), &cookie))
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(json!({ "version": 1, "items": [] }).to_string()))
                .unwrap();
            let (status, _, problem) = send(&api.router, request).await;
            assert_eq!(status, 403);
            assert_eq!(problem["code"], "decision-needs-person");
            let request = mark(as_person(
                Request::delete(format!("{}?version=1", path(project))),
                &cookie,
            ))
            .body(Body::empty())
            .unwrap();
            let (status, _, problem) = send(&api.router, request).await;
            assert_eq!(status, 403);
            assert_eq!(problem["code"], "decision-needs-person");
        }
        let (_, body) = get(&api, project).await;
        assert_eq!(body["version"], 1, "nothing changed");
        assert_eq!(body["items"][0]["name"], "Chore");
    }

    #[tokio::test]
    async fn a_change_enters_the_change_feed_with_the_project_as_entity() {
        let api = test_api().await;
        let project = project(&api).await;
        put(&api, project, &json!({ "version": 0, "items": [] })).await;
        let feed = api.changes.changes_since(0, 1000).await.unwrap();
        assert!(
            feed.iter()
                .any(|change| change.entity == Entity::Setting && change.entity_id == project)
        );
    }

    #[tokio::test]
    async fn the_templates_need_a_login() {
        let api = test_api().await;
        let project = project(&api).await;
        let request = local(Request::get(path(project)))
            .body(Body::empty())
            .unwrap();
        let (status, _, _) = send(&api.router, request).await;
        assert_eq!(status, 401);
    }
}
