//! How far the tickets of a spec are: each ticket counts in exactly one group.

use std::collections::BTreeMap;

use crate::{Board, Column, Id};

/// The group a column counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bucket {
    Done,
    Blocked,
    Waiting,
    InProgress,
    Open,
    /// Left out of the total.
    NotNeeded,
}

/// Planning counts as in progress; the backlog and planned tickets are open.
#[must_use]
pub const fn bucket(column: Column) -> Bucket {
    match column {
        Column::Done => Bucket::Done,
        Column::Blocked => Bucket::Blocked,
        Column::Waiting => Bucket::Waiting,
        Column::InPlanning | Column::InProgress => Bucket::InProgress,
        Column::Backlog | Column::Planned => Bucket::Open,
        Column::NotNeeded => Bucket::NotNeeded,
    }
}

/// The tickets of one spec by group; `total` leaves the not needed ones out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpecProgress {
    pub spec: String,
    pub total: usize,
    pub done: usize,
    pub blocked: usize,
    pub waiting: usize,
    pub in_progress: usize,
    pub open: usize,
    pub not_needed: usize,
}

impl SpecProgress {
    fn of(spec: String) -> Self {
        Self {
            spec,
            ..Self::default()
        }
    }

    fn count(&mut self, column: Column) {
        let group = match bucket(column) {
            Bucket::Done => &mut self.done,
            Bucket::Blocked => &mut self.blocked,
            Bucket::Waiting => &mut self.waiting,
            Bucket::InProgress => &mut self.in_progress,
            Bucket::Open => &mut self.open,
            Bucket::NotNeeded => {
                self.not_needed += 1;
                return;
            }
        };
        *group += 1;
        self.total += 1;
    }
}

/// A ticket with a spec as the count reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecedTicket {
    pub spec: String,
    pub board: Id<Board>,
    pub column: Column,
}

/// Progress by spec; a board lists only its specs but they count every board's tickets.
#[must_use]
pub fn spec_progress(
    tickets: impl IntoIterator<Item = SpecedTicket>,
    board: Option<Id<Board>>,
) -> Vec<SpecProgress> {
    let mut specs: BTreeMap<String, (SpecProgress, bool)> = BTreeMap::new();
    for ticket in tickets {
        let (progress, on_board) = specs
            .entry(ticket.spec.clone())
            .or_insert_with(|| (SpecProgress::of(ticket.spec), false));
        progress.count(ticket.column);
        *on_board |= board.is_none_or(|board| board == ticket.board);
    }
    specs
        .into_values()
        .filter_map(|(progress, on_board)| on_board.then_some(progress))
        .collect()
}

#[cfg(test)]
mod tests {
    use strum::IntoEnumIterator;
    use uuid::Uuid;

    use super::*;

    fn board(number: u128) -> Id<Board> {
        Id::from_uuid(Uuid::from_u128(number))
    }

    fn ticket(spec: &str, board: Id<Board>, column: Column) -> SpecedTicket {
        SpecedTicket {
            spec: spec.to_owned(),
            board,
            column,
        }
    }

    #[test]
    fn every_column_counts_in_its_group() {
        let expected = [
            (Column::Backlog, Bucket::Open),
            (Column::Waiting, Bucket::Waiting),
            (Column::InPlanning, Bucket::InProgress),
            (Column::Planned, Bucket::Open),
            (Column::InProgress, Bucket::InProgress),
            (Column::Blocked, Bucket::Blocked),
            (Column::Done, Bucket::Done),
            (Column::NotNeeded, Bucket::NotNeeded),
        ];
        assert_eq!(expected.len(), Column::iter().count());
        for (column, group) in expected {
            assert_eq!(bucket(column), group, "{column:?}");
        }
    }

    #[test]
    fn a_ticket_counts_once_and_not_needed_stays_out_of_the_total() {
        let board = board(1);
        let columns = Column::iter().map(|column| ticket("a", board, column));
        let [progress] = spec_progress(columns, None).try_into().unwrap();
        assert_eq!(
            progress,
            SpecProgress {
                spec: String::from("a"),
                total: 7,
                done: 1,
                blocked: 1,
                waiting: 1,
                in_progress: 2,
                open: 2,
                not_needed: 1,
            }
        );
    }

    #[test]
    fn specs_come_sorted_by_name() {
        let board = board(1);
        let found = spec_progress(
            [
                ticket("b", board, Column::Done),
                ticket("a", board, Column::Done),
                ticket("B", board, Column::Done),
            ],
            None,
        );
        let names: Vec<&str> = found
            .iter()
            .map(|progress| progress.spec.as_str())
            .collect();
        assert_eq!(names, ["B", "a", "b"]);
    }

    #[test]
    fn a_board_lists_its_specs_but_counts_every_board() {
        let (main, side) = (board(1), board(2));
        let tickets = [
            ticket("shared", main, Column::Done),
            ticket("shared", side, Column::Blocked),
            ticket("side-only", side, Column::Backlog),
        ];
        let on_main = spec_progress(tickets.clone(), Some(main));
        assert_eq!(on_main.len(), 1);
        assert_eq!((on_main[0].spec.as_str(), on_main[0].total), ("shared", 2));
        assert_eq!(on_main[0].blocked, 1);
        let on_side = spec_progress(tickets.clone(), Some(side));
        assert_eq!(on_side.len(), 2);
        assert_eq!(spec_progress(tickets, Some(board(3))), []);
    }
}
