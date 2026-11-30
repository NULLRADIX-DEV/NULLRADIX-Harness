//! The dependency graph of a board, a spec or a ticket of one project.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::{
    Board, DependencyGraph, GraphScope, GraphTicket, Id, Project, SPEC_MAX, TicketKey,
    dependency_graph, required_text,
};

use crate::AppError;

/// What the store found for a scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphSource {
    /// The tickets of the scope and their direct neighbours.
    Tickets(Vec<GraphTicket>),
    NoProject,
    /// The board or ticket of the scope is missing or belongs to another project.
    NoScope,
}

#[async_trait]
pub trait DependencyGraphRepository: Send + Sync {
    async fn graph_tickets(
        &self,
        project: Id<Project>,
        scope: &GraphScope,
    ) -> Result<GraphSource, AppError>;
}

/// The scope as a request names it; exactly one of the three is set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphRequest {
    pub board: Option<Id<Board>>,
    pub spec: Option<String>,
    pub ticket: Option<String>,
    /// Whether finished tickets show; by default only outside the board scope, as in legacy.
    pub include_done: Option<bool>,
}

pub struct DependencyGraphService {
    repository: Arc<dyn DependencyGraphRepository>,
}

impl std::fmt::Debug for DependencyGraphService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DependencyGraphService")
            .finish_non_exhaustive()
    }
}

fn scope_invalid() -> AppError {
    AppError::invalid(
        "graph-scope-invalid",
        "name exactly one of boardId, spec and ticketKey",
    )
}

fn scope(project: Id<Project>, request: GraphRequest) -> Result<GraphScope, AppError> {
    match (request.board, request.spec, request.ticket) {
        (Some(board), None, None) => Ok(GraphScope::Board(board)),
        (None, Some(spec), None) => {
            let spec = required_text(&spec, SPEC_MAX).map_err(|error| {
                AppError::text(error, "graph-scope-invalid", format!("spec: {error}"))
            })?;
            Ok(GraphScope::Spec {
                project,
                spec: spec.to_owned(),
            })
        }
        (None, None, Some(ticket)) => TicketKey::parse(&ticket)
            .map(GraphScope::Ticket)
            .map_err(|error| crate::tickets::invalid(&error)),
        _ => Err(scope_invalid()),
    }
}

impl DependencyGraphService {
    #[must_use]
    pub fn new(repository: Arc<dyn DependencyGraphRepository>) -> Self {
        Self { repository }
    }

    pub async fn graph(
        &self,
        project: Id<Project>,
        request: GraphRequest,
    ) -> Result<DependencyGraph, AppError> {
        let requested = request.include_done;
        let scope = scope(project, request)?;
        let include_done = requested.unwrap_or(!matches!(scope, GraphScope::Board(_)));
        match self.repository.graph_tickets(project, &scope).await? {
            GraphSource::Tickets(tickets) => Ok(dependency_graph(tickets, &scope, include_done)),
            GraphSource::NoProject => Err(crate::projects::not_found(project)),
            GraphSource::NoScope => match scope {
                GraphScope::Board(board) => Err(crate::boards::not_found(board)),
                GraphScope::Ticket(key) => Err(crate::tickets::not_found(&key)),
                // a spec exists through its tickets; none means an empty graph
                GraphScope::Spec { .. } => Ok(dependency_graph(Vec::new(), &scope, include_done)),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use nullradix_domain::TicketStatus;
    use uuid::Uuid;

    use super::*;
    use crate::ErrorKind;

    #[derive(Default)]
    struct Fake {
        answer: Mutex<Option<GraphSource>>,
        asked: Mutex<Vec<GraphScope>>,
    }

    #[async_trait]
    impl DependencyGraphRepository for Fake {
        async fn graph_tickets(
            &self,
            _project: Id<Project>,
            scope: &GraphScope,
        ) -> Result<GraphSource, AppError> {
            self.asked.lock().unwrap().push(scope.clone());
            Ok(self
                .answer
                .lock()
                .unwrap()
                .take()
                .unwrap_or(GraphSource::Tickets(Vec::new())))
        }
    }

    fn project() -> Id<Project> {
        Id::from_uuid(Uuid::from_u128(1))
    }

    fn board() -> Id<Board> {
        Id::from_uuid(Uuid::from_u128(2))
    }

    fn service(answer: Option<GraphSource>) -> (DependencyGraphService, Arc<Fake>) {
        let fake = Arc::new(Fake {
            answer: Mutex::new(answer),
            ..Fake::default()
        });
        (DependencyGraphService::new(fake.clone()), fake)
    }

    fn code(error: &AppError) -> (ErrorKind, &'static str) {
        (error.kind(), error.code())
    }

    #[tokio::test]
    async fn exactly_one_scope_is_accepted() {
        let (graphs, fake) = service(None);
        for request in [
            GraphRequest::default(),
            GraphRequest {
                board: Some(board()),
                ticket: Some("ARC-1".into()),
                ..GraphRequest::default()
            },
            GraphRequest {
                spec: Some("001".into()),
                ticket: Some("ARC-1".into()),
                ..GraphRequest::default()
            },
        ] {
            let error = graphs.graph(project(), request).await.unwrap_err();
            assert_eq!(code(&error), (ErrorKind::Invalid, "graph-scope-invalid"));
        }
        assert_eq!(fake.asked.lock().unwrap().len(), 0);
    }

    #[tokio::test]
    async fn the_spec_is_trimmed_and_bounded() {
        let (graphs, fake) = service(None);
        let spec = |text: &str| GraphRequest {
            spec: Some(text.into()),
            ..GraphRequest::default()
        };
        graphs.graph(project(), spec(" 001-login ")).await.unwrap();
        assert_eq!(
            fake.asked.lock().unwrap()[0],
            GraphScope::Spec {
                project: project(),
                spec: "001-login".into()
            }
        );
        let blank = graphs.graph(project(), spec(" ")).await.unwrap_err();
        assert_eq!(code(&blank), (ErrorKind::Invalid, "graph-scope-invalid"));
        let long = graphs
            .graph(project(), spec(&"s".repeat(SPEC_MAX + 1)))
            .await
            .unwrap_err();
        assert_eq!(code(&long), (ErrorKind::Invalid, "value-too-long"));
        graphs
            .graph(project(), spec(&"s".repeat(SPEC_MAX)))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_ticket_key_is_parsed_and_checked() {
        let (graphs, _) = service(None);
        let ticket = |text: &str| GraphRequest {
            ticket: Some(text.into()),
            ..GraphRequest::default()
        };
        let error = graphs.graph(project(), ticket("nope")).await.unwrap_err();
        assert_eq!(code(&error), (ErrorKind::Invalid, "ticket-id-invalid"));
        let (graphs, _) = service(Some(GraphSource::NoScope));
        let error = graphs.graph(project(), ticket("arc-7")).await.unwrap_err();
        assert_eq!(code(&error), (ErrorKind::NotFound, "ticket-not-found"));
    }

    #[tokio::test]
    async fn missing_projects_and_boards_are_not_found() {
        let request = GraphRequest {
            board: Some(board()),
            ..GraphRequest::default()
        };
        let (graphs, _) = service(Some(GraphSource::NoProject));
        let error = graphs.graph(project(), request.clone()).await.unwrap_err();
        assert_eq!(code(&error), (ErrorKind::NotFound, "project-not-found"));
        let (graphs, _) = service(Some(GraphSource::NoScope));
        let error = graphs.graph(project(), request).await.unwrap_err();
        assert_eq!(code(&error), (ErrorKind::NotFound, "board-not-found"));
    }

    #[tokio::test]
    async fn finished_tickets_show_by_default_except_on_the_board() {
        let key = |text: &str| TicketKey::parse(text).unwrap();
        let ticket = |text: &str, status, deps: Vec<(TicketKey, TicketStatus)>| GraphTicket {
            key: key(text),
            title: text.into(),
            status,
            project: project(),
            board: board(),
            board_name: "Main".into(),
            spec: Some("001".into()),
            steps_done: 0,
            steps_total: 0,
            depends_on: deps,
        };
        let tickets = vec![
            ticket("ARC-1", TicketStatus::Done, Vec::new()),
            ticket(
                "ARC-2",
                TicketStatus::Planned,
                vec![(key("ARC-1"), TicketStatus::Done)],
            ),
        ];
        let nodes = |request: GraphRequest| {
            let tickets = tickets.clone();
            async move {
                let (graphs, _) = service(Some(GraphSource::Tickets(tickets)));
                graphs.graph(project(), request).await.unwrap().nodes.len()
            }
        };
        let on_board = GraphRequest {
            board: Some(board()),
            ..GraphRequest::default()
        };
        let in_spec = GraphRequest {
            spec: Some("001".into()),
            ..GraphRequest::default()
        };
        let around = GraphRequest {
            ticket: Some("ARC-2".into()),
            ..GraphRequest::default()
        };
        assert_eq!(nodes(on_board.clone()).await, 0);
        assert_eq!(nodes(in_spec).await, 2);
        assert_eq!(nodes(around).await, 2);
        let with_done = GraphRequest {
            include_done: Some(true),
            ..on_board
        };
        assert_eq!(nodes(with_done).await, 2);
    }

    #[tokio::test]
    async fn a_spec_without_tickets_is_an_empty_graph() {
        let (graphs, _) = service(Some(GraphSource::NoScope));
        let request = GraphRequest {
            spec: Some("009-none".into()),
            ..GraphRequest::default()
        };
        let graph = graphs.graph(project(), request).await.unwrap();
        assert_eq!(graph.nodes, []);
    }

    #[tokio::test]
    async fn found_tickets_become_the_graph_with_finished_ones_hidden_on_request() {
        let key = |text: &str| TicketKey::parse(text).unwrap();
        let ticket = |text: &str, status, deps: &[&str]| GraphTicket {
            key: key(text),
            title: text.into(),
            status,
            project: project(),
            board: board(),
            board_name: "Main".into(),
            spec: None,
            steps_done: 0,
            steps_total: 0,
            depends_on: deps
                .iter()
                .map(|dep| (key(dep), TicketStatus::Done))
                .collect(),
        };
        let tickets = vec![
            ticket("ARC-1", TicketStatus::Done, &[]),
            ticket("ARC-2", TicketStatus::Planned, &["ARC-1"]),
        ];
        let request = |include_done| GraphRequest {
            board: Some(board()),
            include_done: Some(include_done),
            ..GraphRequest::default()
        };
        let (graphs, _) = service(Some(GraphSource::Tickets(tickets.clone())));
        let graph = graphs.graph(project(), request(true)).await.unwrap();
        assert_eq!(graph.nodes.len(), 2);
        let (graphs, _) = service(Some(GraphSource::Tickets(tickets)));
        let graph = graphs.graph(project(), request(false)).await.unwrap();
        assert_eq!(graph.nodes.len(), 0);
        assert_eq!((graph.hidden_done, graph.hidden_without_edges), (1, 1));
    }
}
