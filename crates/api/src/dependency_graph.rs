use axum::Json;
use axum::extract::State;
use nullradix_app::dependency_graph::GraphRequest;
use nullradix_domain::{DependencyGraph, GraphEdge, GraphNode, Id};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::tickets::{ColumnDto, TicketStatusDto};
use crate::{ApiError, ApiPath, ApiQuery, ApiState, Problem};

/// A ticket in a dependency graph.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphNodeDto {
    pub key: String,
    pub title: String,
    pub status: TicketStatusDto,
    pub column: ColumnDto,
    pub board_id: Uuid,
    pub board_name: String,
    pub spec: Option<String>,
    pub steps_done: u32,
    pub steps_total: u32,
    /// A direct neighbour outside the scope, on another board or in another spec.
    pub external: bool,
}

impl From<GraphNode> for GraphNodeDto {
    fn from(node: GraphNode) -> Self {
        Self {
            key: node.key.to_string(),
            title: node.title,
            status: node.status.into(),
            column: node.column.into(),
            board_id: node.board.as_uuid(),
            board_name: node.board_name,
            spec: node.spec,
            steps_done: node.steps_done,
            steps_total: node.steps_total,
            external: node.external,
        }
    }
}

/// The edge `to` depends on `from`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdgeDto {
    pub from: String,
    pub to: String,
}

impl From<GraphEdge> for GraphEdgeDto {
    fn from(edge: GraphEdge) -> Self {
        Self {
            from: edge.from.to_string(),
            to: edge.to.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DependencyGraphDto {
    pub nodes: Vec<GraphNodeDto>,
    /// Edges free of cycles, by target and then source.
    pub edges: Vec<GraphEdgeDto>,
    /// Open tickets of the longest chain, from the first dependency to the end.
    pub critical_path: Vec<String>,
    /// Edges closing a cycle in the stored data; they are missing in `edges`.
    pub cycle_edges: Vec<GraphEdgeDto>,
    /// Board tickets without any edge, left out of the board scope.
    pub hidden_without_edges: usize,
    /// Done and not needed tickets left out.
    pub hidden_done: usize,
}

impl From<DependencyGraph> for DependencyGraphDto {
    fn from(graph: DependencyGraph) -> Self {
        Self {
            nodes: graph.nodes.into_iter().map(GraphNodeDto::from).collect(),
            edges: graph.edges.into_iter().map(GraphEdgeDto::from).collect(),
            critical_path: graph
                .critical_path
                .iter()
                .map(ToString::to_string)
                .collect(),
            cycle_edges: graph
                .cycle_edges
                .into_iter()
                .map(GraphEdgeDto::from)
                .collect(),
            hidden_without_edges: graph.hidden_without_edges,
            hidden_done: graph.hidden_done,
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Path, rename_all = "camelCase")]
pub(crate) struct GraphPath {
    /// Project id.
    project_id: Uuid,
}

/// Exactly one of `boardId`, `spec` and `ticketKey` names the scope.
#[derive(Debug, Default, Deserialize, IntoParams)]
#[serde(rename_all = "camelCase")]
#[into_params(parameter_in = Query, rename_all = "camelCase")]
pub(crate) struct GraphQuery {
    /// The tickets of this board with at least one edge.
    board_id: Option<Uuid>,
    /// The tickets of this spec in the project.
    spec: Option<String>,
    /// This ticket with everything it needs and everything needing it, across boards.
    ticket_key: Option<String>,
    /// Whether done and not needed tickets show; by default off for a board, on otherwise.
    include_done: Option<bool>,
}

#[utoipa::path(
    get,
    path = "/projects/{projectId}/dependency-graph",
    tag = "tickets",
    params(GraphPath, GraphQuery),
    responses(
        (status = 200, body = DependencyGraphDto),
        (status = 401, body = Problem),
        (status = 404, description = "The project, board or ticket does not exist", body = Problem),
        (status = 422, description = "`graph-scope-invalid`: not exactly one scope or a blank spec; `ticket-id-invalid`: no ticket key; `value-too-long`: the spec is too long", body = Problem),
    )
)]
pub(crate) async fn dependency_graph(
    State(state): State<ApiState>,
    ApiPath(path): ApiPath<GraphPath>,
    ApiQuery(query): ApiQuery<GraphQuery>,
) -> Result<Json<DependencyGraphDto>, ApiError> {
    let request = GraphRequest {
        board: query.board_id.map(Id::from_uuid),
        spec: query.spec,
        ticket: query.ticket_key,
        include_done: query.include_done,
    };
    let graph = state
        .dependency_graph
        .graph(Id::from_uuid(path.project_id), request)
        .await?;
    Ok(Json(graph.into()))
}
