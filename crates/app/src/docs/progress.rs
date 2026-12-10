//! How far the specs of a project are, and the tickets that came from one document.

use std::sync::Arc;

use async_trait::async_trait;
use nullradix_domain::doc::parse_source;
use nullradix_domain::{
    Board, Column, DependencyIndex, DocPath, DocSource, Id, Project, SpecProgress, SpecedTicket,
    TicketKey, TicketStatus, spec_progress,
};

use super::doc_not_found;
use crate::AppError;

/// Tickets of one document the answer lists at most; the lowest numbers come first.
pub const DOC_TICKETS_MAX: usize = 500;

/// A ticket with a spec, as the count reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecRow {
    pub spec: String,
    pub board: Id<Board>,
    pub status: TicketStatus,
    pub depends_on: Vec<TicketKey>,
}

/// A ticket whose spec names a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocTicketRow {
    pub key: TicketKey,
    pub title: String,
    pub status: TicketStatus,
    pub description: String,
    pub depends_on: Vec<TicketKey>,
}

/// Rows with the statuses of their dependencies, read at the same moment.
#[derive(Debug, Clone, Default)]
pub struct SpecSnapshot<T> {
    pub rows: Vec<T>,
    /// Only the statuses of the rows' dependencies: no dependents, no unlocks.
    pub index: DependencyIndex,
}

/// What the store found.
#[derive(Debug, Clone)]
pub enum SpecRead<T> {
    Found(SpecSnapshot<T>),
    NoProject,
    /// The board is missing or belongs to another project.
    NoBoard(Id<Board>),
}

#[async_trait]
pub trait SpecProgressRepository: Send + Sync {
    /// Every ticket of the project with a spec; a board only has to belong to the project.
    async fn spec_rows(
        &self,
        project: Id<Project>,
        board: Option<Id<Board>>,
    ) -> Result<SpecRead<SpecRow>, AppError>;

    /// Tickets of the project with a spec in `specs`, lowest numbers first, at most `limit`.
    async fn doc_ticket_rows(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        specs: &[String],
        limit: usize,
    ) -> Result<SpecRead<DocTicketRow>, AppError>;
}

/// A ticket of a document with the place it came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocTicket {
    pub key: TicketKey,
    pub title: String,
    pub status: TicketStatus,
    pub column: Column,
    /// From the last `Source:` line of its description.
    pub source: Option<DocSource>,
}

pub struct SpecProgressService {
    repository: Arc<dyn SpecProgressRepository>,
}

impl std::fmt::Debug for SpecProgressService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpecProgressService")
            .finish_non_exhaustive()
    }
}

fn found<T>(read: SpecRead<T>, project: Id<Project>) -> Result<SpecSnapshot<T>, AppError> {
    match read {
        SpecRead::Found(snapshot) => Ok(snapshot),
        SpecRead::NoProject => Err(crate::projects::not_found(project)),
        SpecRead::NoBoard(board) => Err(crate::boards::not_found(board)),
    }
}

/// Only a ticket still ahead of the work waits, and only on a dependency that is still open.
fn column(status: TicketStatus, depends_on: &[TicketKey], index: &DependencyIndex) -> Column {
    Column::of(status, !index.open_dependencies(depends_on).is_empty())
}

impl SpecProgressService {
    #[must_use]
    pub fn new(repository: Arc<dyn SpecProgressRepository>) -> Self {
        Self { repository }
    }

    /// The progress of every spec; with a board only its specs, still counted project-wide.
    pub async fn project(
        &self,
        project: Id<Project>,
        board: Option<Id<Board>>,
    ) -> Result<Vec<SpecProgress>, AppError> {
        let read = self.repository.spec_rows(project, board).await?;
        let snapshot = found(read, project)?;
        let index = snapshot.index;
        let tickets = snapshot.rows.into_iter().map(|row| SpecedTicket {
            column: column(row.status, &row.depends_on, &index),
            spec: row.spec,
            board: row.board,
        });
        Ok(spec_progress(tickets, board))
    }

    /// The tickets of the project whose spec points at the document, by start line and key.
    pub async fn document_tickets(
        &self,
        project: Id<Project>,
        board: Id<Board>,
        path: &str,
    ) -> Result<Vec<DocTicket>, AppError> {
        let path = DocPath::parse(path).map_err(|_| doc_not_found())?;
        let read = self
            .repository
            .doc_ticket_rows(project, board, &path.spec_names(), DOC_TICKETS_MAX)
            .await?;
        let snapshot = found(read, project)?;
        let mut tickets: Vec<DocTicket> = snapshot
            .rows
            .into_iter()
            .map(|row| DocTicket {
                column: column(row.status, &row.depends_on, &snapshot.index),
                source: parse_source(&row.description),
                key: row.key,
                title: row.title,
                status: row.status,
            })
            .collect();
        tickets.sort_by(|left, right| {
            // a ticket without a source goes last
            let start = |ticket: &DocTicket| {
                ticket
                    .source
                    .as_ref()
                    .map_or(usize::MAX, |source| source.start_line)
            };
            start(left)
                .cmp(&start(right))
                .then_with(|| left.key.cmp(&right.key))
        });
        Ok(tickets)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use nullradix_domain::ProjectKey;
    use uuid::Uuid;

    use super::*;
    use crate::ErrorKind;

    const PATH: &str = "docs/superpowers/specs/2026-01-02-login-design.md";

    fn key(number: u32) -> TicketKey {
        TicketKey::new(ProjectKey::parse("ARC").unwrap(), number)
    }

    fn project() -> Id<Project> {
        Id::from_uuid(Uuid::from_u128(1))
    }

    fn board(number: u128) -> Id<Board> {
        Id::from_uuid(Uuid::from_u128(number))
    }

    #[derive(Default)]
    struct Fake {
        specs: Mutex<Option<SpecRead<SpecRow>>>,
        docs: Mutex<Option<SpecRead<DocTicketRow>>>,
        asked: Mutex<Vec<(Vec<String>, usize)>>,
    }

    #[async_trait]
    impl SpecProgressRepository for Fake {
        async fn spec_rows(
            &self,
            _project: Id<Project>,
            _board: Option<Id<Board>>,
        ) -> Result<SpecRead<SpecRow>, AppError> {
            Ok(self.specs.lock().unwrap().take().unwrap())
        }

        async fn doc_ticket_rows(
            &self,
            _project: Id<Project>,
            _board: Id<Board>,
            specs: &[String],
            limit: usize,
        ) -> Result<SpecRead<DocTicketRow>, AppError> {
            self.asked.lock().unwrap().push((specs.to_vec(), limit));
            Ok(self.docs.lock().unwrap().take().unwrap())
        }
    }

    fn docs(read: SpecRead<DocTicketRow>) -> (SpecProgressService, Arc<Fake>) {
        let fake = Arc::new(Fake {
            docs: Mutex::new(Some(read)),
            ..Fake::default()
        });
        (SpecProgressService::new(fake.clone()), fake)
    }

    fn progress(read: SpecRead<SpecRow>) -> SpecProgressService {
        SpecProgressService::new(Arc::new(Fake {
            specs: Mutex::new(Some(read)),
            ..Fake::default()
        }))
    }

    fn row(number: u32, description: &str) -> DocTicketRow {
        DocTicketRow {
            key: key(number),
            title: format!("T{number}"),
            status: TicketStatus::Planned,
            description: description.to_owned(),
            depends_on: Vec::new(),
        }
    }

    fn found_rows(rows: Vec<DocTicketRow>) -> SpecRead<DocTicketRow> {
        SpecRead::Found(SpecSnapshot {
            rows,
            index: DependencyIndex::default(),
        })
    }

    async fn tickets(service: &SpecProgressService) -> Vec<DocTicket> {
        service
            .document_tickets(project(), board(2), PATH)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_ticket_shows_the_heading_and_lines_of_its_source_line() {
        let description = "Build it.\n\nSource: docs/adr/x.md > Flow > Steps (lines 7-12)\n";
        let (service, _) = docs(found_rows(vec![row(1, description)]));
        let found = tickets(&service).await;
        assert_eq!(
            found[0].source,
            Some(DocSource {
                path: String::from("docs/adr/x.md"),
                heading: Some(String::from("Flow > Steps")),
                start_line: 7,
                end_line: 12,
            })
        );
    }

    #[tokio::test]
    async fn the_legacy_german_source_line_is_read() {
        let line = "Quelle: docs/adr/x.md \u{203a} Ziel (Z. 3\u{2013}9)";
        let (service, _) = docs(found_rows(vec![row(1, line)]));
        let source = tickets(&service).await[0].source.clone().unwrap();
        assert_eq!(
            (
                source.heading.as_deref(),
                source.start_line,
                source.end_line
            ),
            (Some("Ziel"), 3, 9)
        );
    }

    #[tokio::test]
    async fn tickets_come_by_start_line_then_key_and_those_without_a_source_last() {
        let at = |line: u32| format!("Source: docs/adr/a.md > H (lines {line}-{line})");
        let (service, _) = docs(found_rows(vec![
            row(9, "no source"),
            row(7, &at(20)),
            row(10, &at(20)),
            row(3, "no source either"),
            row(8, &at(4)),
        ]));
        let keys: Vec<u32> = tickets(&service)
            .await
            .iter()
            .map(|ticket| ticket.key.number())
            .collect();
        assert_eq!(keys, [8, 7, 10, 3, 9]);
    }

    #[tokio::test]
    async fn a_document_asks_for_its_spec_names_with_the_limit() {
        let (service, fake) = docs(found_rows(Vec::new()));
        tickets(&service).await;
        let names = vec![
            String::from(PATH),
            String::from("2026-01-02-login-design"),
            String::from("login"),
        ];
        assert_eq!(*fake.asked.lock().unwrap(), [(names, DOC_TICKETS_MAX)]);
    }

    #[tokio::test]
    async fn a_path_that_is_no_document_asks_nothing_and_is_not_found() {
        let (service, fake) = docs(found_rows(Vec::new()));
        for path in ["README.md", "../GLOSSARY.md", "docs/adr/a.txt", ""] {
            let error = service
                .document_tickets(project(), board(2), path)
                .await
                .unwrap_err();
            assert_eq!(
                (error.kind(), error.code()),
                (ErrorKind::NotFound, "doc-not-found")
            );
        }
        assert!(fake.asked.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_missing_project_or_board_is_not_found() {
        for (read, code) in [
            (SpecRead::NoProject, "project-not-found"),
            (SpecRead::NoBoard(board(2)), "board-not-found"),
        ] {
            let (service, _) = docs(read);
            let error = service
                .document_tickets(project(), board(2), PATH)
                .await
                .unwrap_err();
            assert_eq!((error.kind(), error.code()), (ErrorKind::NotFound, code));
        }
        for (read, code) in [
            (SpecRead::NoProject, "project-not-found"),
            (SpecRead::NoBoard(board(2)), "board-not-found"),
        ] {
            let error = progress(read)
                .project(project(), Some(board(2)))
                .await
                .unwrap_err();
            assert_eq!((error.kind(), error.code()), (ErrorKind::NotFound, code));
        }
    }

    #[tokio::test]
    async fn a_ticket_waits_only_on_a_dependency_that_is_still_open() {
        let mut waiting = row(1, "");
        waiting.depends_on = vec![key(2), key(3)];
        let mut met = row(4, "");
        met.depends_on = vec![key(3)];
        let mut blocked = row(5, "");
        blocked.status = TicketStatus::Blocked;
        blocked.depends_on = vec![key(2)];
        let index = DependencyIndex::new([
            (key(2), TicketStatus::InProgress, Vec::new()),
            (key(3), TicketStatus::Done, Vec::new()),
        ]);
        let (service, _) = docs(SpecRead::Found(SpecSnapshot {
            rows: vec![waiting, met, blocked],
            index,
        }));
        let columns: Vec<Column> = tickets(&service)
            .await
            .iter()
            .map(|ticket| ticket.column)
            .collect();
        assert_eq!(columns, [Column::Waiting, Column::Planned, Column::Blocked]);
    }

    #[tokio::test]
    async fn the_progress_counts_a_waiting_ticket_and_lists_the_specs_of_the_board() {
        let on = |board_number: u128, spec: &str, status, depends_on: Vec<TicketKey>| SpecRow {
            spec: spec.to_owned(),
            board: board(board_number),
            status,
            depends_on,
        };
        let service = progress(SpecRead::Found(SpecSnapshot {
            rows: vec![
                on(2, "a", TicketStatus::Planned, vec![key(9)]),
                on(3, "a", TicketStatus::Done, Vec::new()),
                on(3, "b", TicketStatus::Done, Vec::new()),
            ],
            index: DependencyIndex::new([(key(9), TicketStatus::Backlog, Vec::new())]),
        }));
        let found = service.project(project(), Some(board(2))).await.unwrap();
        assert_eq!(found.len(), 1);
        let a = &found[0];
        assert_eq!(
            (a.spec.as_str(), a.total, a.waiting, a.done),
            ("a", 2, 1, 1)
        );
    }
}
