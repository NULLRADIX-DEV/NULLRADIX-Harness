//! How far the specs of a project are, counted from the tickets that name them.

use axum::Json;
use axum::extract::State;
use nullradix_domain::{Id, SpecProgress};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{ApiError, ApiPath, ApiQuery, ApiState, Problem};

/// The tickets of one spec by group; every ticket is in one group.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpecProgressDto {
    pub spec: String,
    /// Every group but `notNeeded`.
    pub total: u32,
    pub done: u32,
    pub blocked: u32,
    /// Still ahead of the work and waiting on a dependency that is open.
    pub waiting: u32,
    /// In planning or in progress.
    pub in_progress: u32,
    /// In the backlog or planned, with every dependency met.
    pub open: u32,
    pub not_needed: u32,
}

fn count(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

impl From<SpecProgress> for SpecProgressDto {
    fn from(progress: SpecProgress) -> Self {
        Self {
            spec: progress.spec,
            total: count(progress.total),
            done: count(progress.done),
            blocked: count(progress.blocked),
            waiting: count(progress.waiting),
            in_progress: count(progress.in_progress),
            open: count(progress.open),
            not_needed: count(progress.not_needed),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpecProgressListDto {
    /// By spec.
    pub items: Vec<SpecProgressDto>,
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct SpecProgressPath {
    /// Project id.
    project_id: Uuid,
}

#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct SpecProgressQuery {
    /// Lists only the specs with a ticket on this board; the counts stay project-wide.
    board_id: Option<Uuid>,
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/spec-progress",
    tag = "docs",
    params(SpecProgressPath, SpecProgressQuery),
    responses(
        (status = 200, body = SpecProgressListDto),
        (status = 401, body = Problem),
        (status = 404, description = "`project-not-found`, `board-not-found` for a board of another project", body = Problem),
        (status = 422, description = "`path-invalid` or `query-invalid` for an id that is no UUID", body = Problem),
    )
)]
pub(crate) async fn spec_progress(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<SpecProgressPath>,
    ApiQuery(query): ApiQuery<SpecProgressQuery>,
) -> Result<Json<SpecProgressListDto>, ApiError> {
    let items = state
        .spec_progress
        .project(
            Id::from_uuid(path.project_id),
            query.board_id.map(Id::from_uuid),
        )
        .await?;
    Ok(Json(SpecProgressListDto {
        items: items.into_iter().map(Into::into).collect(),
    }))
}

#[cfg(test)]
mod tests {
    use axum::body::Body;
    use axum::http::{Request, header};
    use nullradix_domain::Board;
    use serde_json::{Value, json};

    use crate::tests::{TestApi, bearer, send, test_api};

    const SPEC: &str = "docs/superpowers/specs/2026-01-02-login-design.md";

    fn get(api: &TestApi, url: &str) -> Request<Body> {
        bearer(Request::get(url), &api.token)
            .body(Body::empty())
            .unwrap()
    }

    async fn ticket(api: &TestApi, board: &str, body: Value) {
        let request = bearer(Request::post(format!("{board}/tickets")), &api.token)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap();
        let (status, _, answer) = send(&api.router, request).await;
        assert_eq!(status, 201, "{answer}");
    }

    async fn code(api: &TestApi, url: &str) -> (u16, Option<String>) {
        let (status, _, problem) = send(&api.router, get(api, url)).await;
        (status.as_u16(), problem["code"].as_str().map(str::to_owned))
    }

    /// Two boards with four tickets, and a board of another project.
    struct Seeded {
        api: TestApi,
        project: String,
        main: String,
        side: Board,
        foreign: Board,
    }

    async fn seeded() -> Seeded {
        let api = test_api().await;
        let project = api.projects.create("ARC", "Arches").await.unwrap();
        let person = &api.person;
        let main = api
            .boards
            .create(project.id(), "Main", person)
            .await
            .unwrap();
        let side = api
            .boards
            .create(project.id(), "Side", person)
            .await
            .unwrap();
        let other = api.projects.create("WEB", "Web").await.unwrap();
        let foreign = api.boards.create(other.id(), "Web", person).await.unwrap();
        let project = format!("/api/v1/projects/{}", project.id().as_uuid());
        let board = |board: &Board| format!("{project}/boards/{}", board.id().as_uuid());
        let (main, side_url) = (board(&main.board), board(&side.board));
        let source = format!("Build it.\n\nSource: {SPEC} > Flow (lines 9-12)");
        let planned =
            |title: &str, spec: &str| json!({ "title": title, "spec": spec, "status": "planned" });
        let mut first = planned("A", "login");
        first["description"] = json!(source);
        ticket(&api, &main, first).await;
        let done = json!({ "title": "B", "spec": "2026-01-02-login-design", "status": "done",
                           "acceptance": "works" });
        ticket(&api, &side_url, done).await;
        let mut waiting = planned("C", "login");
        waiting["dependsOn"] = json!(["ARC-1"]);
        ticket(&api, &main, waiting).await;
        ticket(&api, &side_url, planned("D", "x")).await;
        Seeded {
            api,
            project,
            main,
            side: side.board,
            foreign: foreign.board,
        }
    }

    #[tokio::test]
    async fn the_progress_counts_every_board_and_lists_the_specs_of_one() {
        let Seeded {
            api, project, side, ..
        } = seeded().await;

        let (status, _, all) =
            send(&api.router, get(&api, &format!("{project}/spec-progress"))).await;
        assert_eq!(status, 200);
        assert_eq!(
            all,
            json!({ "items": [
                { "spec": "2026-01-02-login-design", "total": 1, "done": 1, "blocked": 0,
                  "waiting": 0, "inProgress": 0, "open": 0, "notNeeded": 0 },
                { "spec": "login", "total": 2, "done": 0, "blocked": 0,
                  "waiting": 1, "inProgress": 0, "open": 1, "notNeeded": 0 },
                { "spec": "x", "total": 1, "done": 0, "blocked": 0,
                  "waiting": 0, "inProgress": 0, "open": 1, "notNeeded": 0 },
            ] })
        );
        let url = format!("{project}/spec-progress?boardId={}", side.id().as_uuid());
        let (_, _, on_side) = send(&api.router, get(&api, &url)).await;
        let specs: Vec<&str> = on_side["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["spec"].as_str().unwrap())
            .collect();
        assert_eq!(specs, ["2026-01-02-login-design", "x"]);
    }

    #[tokio::test]
    async fn the_progress_refuses_an_unknown_project_and_a_board_of_another_project() {
        let Seeded {
            api,
            project,
            foreign,
            ..
        } = seeded().await;

        let url = format!("{project}/spec-progress?boardId={}", foreign.id().as_uuid());
        assert_eq!(
            code(&api, &url).await,
            (404, Some(String::from("board-not-found")))
        );
        let nowhere = "/api/v1/projects/00000000-0000-7000-8000-000000000000/spec-progress";
        assert_eq!(
            code(&api, nowhere).await,
            (404, Some(String::from("project-not-found")))
        );
    }

    #[tokio::test]
    async fn a_document_lists_its_tickets_with_the_place_they_came_from() {
        let Seeded { api, main, .. } = seeded().await;

        let url = format!("{main}/docs/tickets?path={SPEC}");
        let (status, _, found) = send(&api.router, get(&api, &url)).await;

        assert_eq!(status, 200);
        assert_eq!(
            found,
            json!({ "truncated": false, "items": [
                { "key": "ARC-0001", "title": "A", "status": "planned", "column": "planned",
                  "heading": "Flow", "startLine": 9, "endLine": 12 },
                { "key": "ARC-0002", "title": "B", "status": "done", "column": "done",
                  "heading": null, "startLine": null, "endLine": null },
                { "key": "ARC-0003", "title": "C", "status": "planned", "column": "waiting",
                  "heading": null, "startLine": null, "endLine": null },
            ] })
        );
    }

    #[tokio::test]
    async fn the_tickets_of_a_document_refuse_a_foreign_board_a_bad_path_and_no_path() {
        let Seeded {
            api,
            project,
            main,
            foreign,
            ..
        } = seeded().await;

        let foreign = format!(
            "{project}/boards/{}/docs/tickets?path={SPEC}",
            foreign.id().as_uuid()
        );
        assert_eq!(
            code(&api, &foreign).await,
            (404, Some(String::from("board-not-found")))
        );
        let bad = format!("{main}/docs/tickets?path=README.md");
        assert_eq!(
            code(&api, &bad).await,
            (404, Some(String::from("doc-not-found")))
        );
        let none = format!("{main}/docs/tickets");
        assert_eq!(
            code(&api, &none).await,
            (422, Some(String::from("query-invalid")))
        );
    }
}
