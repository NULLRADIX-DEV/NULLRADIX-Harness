//! Dependency graphs of tickets: scope, broken cycles and the critical path, ported from legacy.

use std::collections::{HashMap, HashSet};

use crate::{Board, Column, Id, Project, TicketKey, TicketStatus};

/// Which tickets a graph shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphScope {
    /// The ticket with everything it needs and everything needing it, across boards.
    Ticket(TicketKey),
    /// The tickets of one spec in a project.
    Spec { project: Id<Project>, spec: String },
    /// The tickets of a board with at least one dependency edge.
    Board(Id<Board>),
}

/// A ticket as the graph reads it; dependencies outside the given tickets only count for waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphTicket {
    pub key: TicketKey,
    pub title: String,
    pub status: TicketStatus,
    pub project: Id<Project>,
    pub board: Id<Board>,
    pub board_name: String,
    pub spec: Option<String>,
    pub steps_done: u32,
    pub steps_total: u32,
    /// Its dependencies in order, each with its status.
    pub depends_on: Vec<(TicketKey, TicketStatus)>,
}

/// A node of the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphNode {
    pub key: TicketKey,
    pub title: String,
    pub status: TicketStatus,
    pub column: Column,
    pub board: Id<Board>,
    pub board_name: String,
    pub spec: Option<String>,
    pub steps_done: u32,
    pub steps_total: u32,
    /// A direct neighbour outside the scope, on another board or in another spec.
    pub external: bool,
}

/// The edge `to` depends on `from`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct GraphEdge {
    pub from: TicketKey,
    pub to: TicketKey,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DependencyGraph {
    pub nodes: Vec<GraphNode>,
    /// Edges free of cycles, sorted by target and then source.
    pub edges: Vec<GraphEdge>,
    /// Open tickets of the longest chain, from the first dependency to the end.
    pub critical_path: Vec<TicketKey>,
    /// Edges closing a cycle; they are missing in `edges`.
    pub cycle_edges: Vec<GraphEdge>,
    /// Board tickets without any edge, shown only in the board scope.
    pub hidden_without_edges: usize,
    /// Done and not needed tickets left out.
    pub hidden_done: usize,
}

type Links = HashMap<TicketKey, Vec<TicketKey>>;

/// The graph of `scope` over `tickets`; dependencies on tickets not given make no edge.
#[must_use]
pub fn dependency_graph(
    tickets: Vec<GraphTicket>,
    scope: &GraphScope,
    include_done: bool,
) -> DependencyGraph {
    let by_key: HashMap<TicketKey, GraphTicket> = tickets
        .into_iter()
        .map(|ticket| (ticket.key.clone(), ticket))
        .collect();
    let mut up: Links = HashMap::new();
    let mut down: Links = HashMap::new();
    for ticket in by_key.values() {
        for (dependency, _) in &ticket.depends_on {
            if dependency == &ticket.key || !by_key.contains_key(dependency) {
                continue;
            }
            up.entry(ticket.key.clone())
                .or_default()
                .push(dependency.clone());
            down.entry(dependency.clone())
                .or_default()
                .push(ticket.key.clone());
        }
    }
    let (members, hidden_without_edges) = members(&by_key, scope, &up, &down);
    let mut external: HashSet<TicketKey> = HashSet::new();
    if !matches!(scope, GraphScope::Ticket(_)) {
        for key in &members {
            let neighbours = up
                .get(key)
                .into_iter()
                .flatten()
                .chain(down.get(key).into_iter().flatten());
            external.extend(
                neighbours
                    .filter(|neighbour| !members.contains(*neighbour))
                    .cloned(),
            );
        }
    }
    let target = match scope {
        GraphScope::Ticket(key) => Some(key),
        _ => None,
    };
    let keep = |key: &TicketKey| {
        include_done
            || target == Some(key)
            || by_key
                .get(key)
                .is_some_and(|ticket| ticket.status.is_open())
    };
    let all = members.len() + external.len();
    let mut visible: Vec<TicketKey> = members
        .iter()
        .chain(external.iter())
        .filter(|key| keep(key))
        .cloned()
        .collect();
    visible.sort();
    let shown: HashSet<&TicketKey> = visible.iter().collect();
    let raw: Vec<GraphEdge> = visible
        .iter()
        .flat_map(|to| {
            up.get(to)
                .into_iter()
                .flatten()
                .filter(|from| shown.contains(from))
                .map(|from| GraphEdge {
                    from: from.clone(),
                    to: to.clone(),
                })
        })
        .collect();
    let mut isolated = 0;
    if matches!(scope, GraphScope::Board(_)) {
        // board tickets whose edges led only to hidden finished ones count as edgeless
        let linked: HashSet<TicketKey> = raw
            .iter()
            .flat_map(|edge| [edge.from.clone(), edge.to.clone()])
            .collect();
        isolated = visible.iter().filter(|key| !linked.contains(*key)).count();
        visible.retain(|key| linked.contains(key));
    }
    let (edges, cycle_edges) = break_cycles(&visible, raw);
    let open: HashSet<&TicketKey> = visible
        .iter()
        .filter(|key| {
            by_key
                .get(*key)
                .is_some_and(|ticket| ticket.status.is_open())
        })
        .collect();
    let critical_path = critical_path(&visible, &edges, &open, target);
    let nodes = visible
        .iter()
        .filter_map(|key| by_key.get(key))
        .map(|ticket| node(ticket, external.contains(&ticket.key)))
        .collect();
    DependencyGraph {
        nodes,
        edges: sorted(edges),
        critical_path,
        cycle_edges: sorted(cycle_edges),
        hidden_without_edges: hidden_without_edges + isolated,
        hidden_done: all - visible.len() - isolated,
    }
}

/// Keys of the scope without outside neighbours, and how many board tickets have no edge.
fn members(
    by_key: &HashMap<TicketKey, GraphTicket>,
    scope: &GraphScope,
    up: &Links,
    down: &Links,
) -> (HashSet<TicketKey>, usize) {
    match scope {
        GraphScope::Ticket(key) => {
            if !by_key.contains_key(key) {
                return (HashSet::new(), 0);
            }
            let mut members = reach(key, up);
            members.extend(reach(key, down));
            (members, 0)
        }
        GraphScope::Spec { project, spec } => (
            by_key
                .values()
                .filter(|ticket| {
                    ticket.project == *project && ticket.spec.as_deref() == Some(spec.as_str())
                })
                .map(|ticket| ticket.key.clone())
                .collect(),
            0,
        ),
        GraphScope::Board(board) => {
            let on_board: Vec<&TicketKey> = by_key
                .values()
                .filter(|ticket| ticket.board == *board)
                .map(|ticket| &ticket.key)
                .collect();
            let linked: HashSet<TicketKey> = on_board
                .iter()
                .filter(|key| up.contains_key(**key) || down.contains_key(**key))
                .map(|key| (*key).clone())
                .collect();
            let hidden = on_board.len() - linked.len();
            (linked, hidden)
        }
    }
}

/// Every key reachable from `start` along `next`, `start` included, walked with a stack.
fn reach(start: &TicketKey, next: &Links) -> HashSet<TicketKey> {
    let mut seen = HashSet::from([start.clone()]);
    let mut stack = vec![start.clone()];
    while let Some(key) = stack.pop() {
        for neighbour in next.get(&key).into_iter().flatten() {
            if seen.insert(neighbour.clone()) {
                stack.push(neighbour.clone());
            }
        }
    }
    seen
}

/// Splits off every edge leading back to a node on the current path of a depth-first walk.
fn break_cycles(nodes: &[TicketKey], edges: Vec<GraphEdge>) -> (Vec<GraphEdge>, Vec<GraphEdge>) {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Active,
        Done,
    }
    let edges = sorted(edges);
    let mut out: HashMap<&TicketKey, Vec<&GraphEdge>> = HashMap::new();
    for edge in &edges {
        out.entry(&edge.from).or_default().push(edge);
    }
    let mut starts: Vec<&TicketKey> = nodes.iter().collect();
    starts.sort();
    let mut state: HashMap<&TicketKey, State> = HashMap::new();
    let mut cut: HashSet<&GraphEdge> = HashSet::new();
    for start in starts {
        if state.contains_key(start) {
            continue;
        }
        state.insert(start, State::Active);
        // each entry is a node on the current path and the index of its next edge to try
        let mut stack: Vec<(&TicketKey, usize)> = vec![(start, 0)];
        while let Some((key, next)) = stack.pop() {
            let Some(edge) = out.get(key).and_then(|list| list.get(next)) else {
                state.insert(key, State::Done);
                continue;
            };
            stack.push((key, next + 1));
            match state.get(&edge.to) {
                Some(State::Active) => {
                    cut.insert(edge);
                }
                Some(State::Done) => {}
                None => {
                    state.insert(&edge.to, State::Active);
                    stack.push((&edge.to, 0));
                }
            }
        }
    }
    let (cycle, kept): (Vec<&GraphEdge>, Vec<&GraphEdge>) =
        edges.iter().partition(|edge| cut.contains(edge));
    (
        kept.into_iter().cloned().collect(),
        cycle.into_iter().cloned().collect(),
    )
}

/// The longest chain of open tickets over acyclic `edges`, ending in `target` when given.
fn critical_path(
    nodes: &[TicketKey],
    edges: &[GraphEdge],
    open: &HashSet<&TicketKey>,
    target: Option<&TicketKey>,
) -> Vec<TicketKey> {
    let mut preds: HashMap<&TicketKey, Vec<&TicketKey>> = HashMap::new();
    let mut succs: HashMap<&TicketKey, Vec<&TicketKey>> = HashMap::new();
    let mut indegree: HashMap<&TicketKey, usize> = nodes.iter().map(|key| (key, 0)).collect();
    for edge in edges {
        if !indegree.contains_key(&edge.from) {
            continue;
        }
        let Some(degree) = indegree.get_mut(&edge.to) else {
            continue;
        };
        *degree += 1;
        preds.entry(&edge.to).or_default().push(&edge.from);
        succs.entry(&edge.from).or_default().push(&edge.to);
    }
    let mut queue: Vec<&TicketKey> = nodes
        .iter()
        .filter(|key| indegree.get(key) == Some(&0))
        .collect();
    queue.sort();
    let mut best: HashMap<&TicketKey, usize> = HashMap::new();
    let mut prev: HashMap<&TicketKey, &TicketKey> = HashMap::new();
    let mut index = 0;
    while let Some(&key) = queue.get(index) {
        index += 1;
        let mut candidates: Vec<&TicketKey> = preds.get(key).cloned().unwrap_or_default();
        candidates.sort();
        let mut pick: Option<(&TicketKey, usize)> = None;
        for candidate in candidates {
            let length = best.get(candidate).copied().unwrap_or(0);
            if pick.is_none_or(|(_, longest)| length > longest) {
                pick = Some((candidate, length));
            }
        }
        best.insert(
            key,
            pick.map_or(0, |(_, length)| length) + usize::from(open.contains(key)),
        );
        if let Some((from, _)) = pick {
            prev.insert(key, from);
        }
        for successor in succs.get(key).into_iter().flatten() {
            if let Some(degree) = indegree.get_mut(successor) {
                *degree -= 1;
                if *degree == 0 {
                    queue.push(successor);
                }
            }
        }
    }
    let end = if let Some(target) = target {
        best.contains_key(target).then_some(target)
    } else {
        let mut sorted: Vec<&TicketKey> = nodes.iter().filter(|key| open.contains(key)).collect();
        sorted.sort();
        let mut end: Option<(&TicketKey, usize)> = None;
        for key in sorted {
            let length = best.get(key).copied().unwrap_or(0);
            if end.is_none_or(|(_, longest)| length > longest) {
                end = Some((key, length));
            }
        }
        end.map(|(key, _)| key)
    };
    let mut path = Vec::new();
    let mut current = end;
    while let Some(key) = current {
        if open.contains(key) {
            path.push(key.clone());
        }
        current = prev.get(key).copied();
    }
    path.reverse();
    path
}

fn node(ticket: &GraphTicket, external: bool) -> GraphNode {
    let waiting = ticket.depends_on.iter().any(|(_, status)| status.is_open());
    GraphNode {
        key: ticket.key.clone(),
        title: ticket.title.clone(),
        status: ticket.status,
        column: Column::of(ticket.status, waiting),
        board: ticket.board,
        board_name: ticket.board_name.clone(),
        spec: ticket.spec.clone(),
        steps_done: ticket.steps_done,
        steps_total: ticket.steps_total,
        external,
    }
}

/// Edges by target, then source, for a stable answer.
fn sorted(mut edges: Vec<GraphEdge>) -> Vec<GraphEdge> {
    edges.sort_by(|a, b| a.to.cmp(&b.to).then_with(|| a.from.cmp(&b.from)));
    edges
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    // key, status, dependencies, board and spec of a test ticket
    type Row<'a> = (&'a str, TicketStatus, &'a [&'a str], u128, Option<&'a str>);

    const DONE: TicketStatus = TicketStatus::Done;
    const PLANNED: TicketStatus = TicketStatus::Planned;

    fn board(n: u128) -> Id<Board> {
        Id::from_uuid(Uuid::from_u128(n))
    }

    fn project(n: u128) -> Id<Project> {
        Id::from_uuid(Uuid::from_u128(100 + n))
    }

    fn key(text: &str) -> TicketKey {
        TicketKey::parse(text).unwrap()
    }

    // Dependency statuses come from the list; unknown ones are planned.
    fn tickets(list: &[Row<'_>]) -> Vec<GraphTicket> {
        let status: HashMap<TicketKey, TicketStatus> = list
            .iter()
            .map(|(text, status, ..)| (key(text), *status))
            .collect();
        list.iter()
            .map(
                |(text, ticket_status, deps, board_number, spec)| GraphTicket {
                    key: key(text),
                    title: format!("Title {text}"),
                    status: *ticket_status,
                    project: project(1),
                    board: board(*board_number),
                    board_name: format!("Board {board_number}"),
                    spec: spec.map(str::to_owned),
                    steps_done: 1,
                    steps_total: 2,
                    depends_on: deps
                        .iter()
                        .map(|dep| (key(dep), status.get(&key(dep)).copied().unwrap_or(PLANNED)))
                        .collect(),
                },
            )
            .collect()
    }

    fn ids(graph: &DependencyGraph) -> Vec<String> {
        graph
            .nodes
            .iter()
            .map(|node| node.key.to_string())
            .collect()
    }

    fn edge(from: &str, to: &str) -> GraphEdge {
        GraphEdge {
            from: key(from),
            to: key(to),
        }
    }

    fn path(graph: &DependencyGraph) -> Vec<String> {
        graph
            .critical_path
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    #[test]
    fn a_ticket_shows_all_dependencies_and_dependents_across_boards() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &[], 1, None),
            ("ARC-2", PLANNED, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &["ARC-2"], 2, None),
            ("ARC-4", PLANNED, &["ARC-3"], 1, None),
            ("ARC-5", PLANNED, &["ARC-1"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Ticket(key("ARC-3")), true);
        assert_eq!(
            ids(&graph),
            ["ARC-0001", "ARC-0002", "ARC-0003", "ARC-0004"]
        );
        assert_eq!(
            graph.edges,
            [
                edge("ARC-1", "ARC-2"),
                edge("ARC-2", "ARC-3"),
                edge("ARC-3", "ARC-4")
            ]
        );
        assert!(graph.nodes.iter().all(|node| !node.external));
        assert_eq!(graph.nodes[2].board_name, "Board 2");
        assert_eq!(
            (graph.nodes[2].steps_done, graph.nodes[2].steps_total),
            (1, 2)
        );
    }

    #[test]
    fn an_unknown_ticket_has_an_empty_graph() {
        let given = tickets(&[("ARC-1", PLANNED, &[], 1, None)]);
        let graph = dependency_graph(given, &GraphScope::Ticket(key("ARC-9")), true);
        assert_eq!(graph.nodes, []);
        assert_eq!(path(&graph), Vec::<String>::new());
    }

    #[test]
    fn a_spec_takes_its_tickets_and_marks_outside_neighbours_external() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &[], 1, Some("002-other")),
            ("ARC-2", PLANNED, &["ARC-1"], 1, Some("001-login")),
            ("ARC-3", PLANNED, &["ARC-2"], 1, Some("001-login")),
            ("ARC-4", PLANNED, &["ARC-3"], 2, None),
            ("ARC-5", PLANNED, &[], 1, Some("003-far")),
        ]);
        let scope = GraphScope::Spec {
            project: project(1),
            spec: "001-login".into(),
        };
        let graph = dependency_graph(given, &scope, true);
        assert_eq!(
            ids(&graph),
            ["ARC-0001", "ARC-0002", "ARC-0003", "ARC-0004"]
        );
        let external: Vec<String> = graph
            .nodes
            .iter()
            .filter(|node| node.external)
            .map(|node| node.key.to_string())
            .collect();
        assert_eq!(external, ["ARC-0001", "ARC-0004"]);
    }

    #[test]
    fn a_spec_of_another_project_stays_empty() {
        let given = tickets(&[("ARC-1", PLANNED, &[], 1, Some("001-login"))]);
        let scope = GraphScope::Spec {
            project: project(2),
            spec: "001-login".into(),
        };
        assert_eq!(dependency_graph(given, &scope, true).nodes, []);
    }

    #[test]
    fn a_board_hides_and_counts_tickets_without_edges() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &[], 1, None),
            ("ARC-2", PLANNED, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &[], 1, None),
            ("ARC-4", PLANNED, &[], 1, None),
            ("ARC-5", PLANNED, &["ARC-2"], 2, None),
            ("ARC-6", PLANNED, &[], 2, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), true);
        assert_eq!(ids(&graph), ["ARC-0001", "ARC-0002", "ARC-0005"]);
        assert_eq!(
            graph.edges,
            [edge("ARC-1", "ARC-2"), edge("ARC-2", "ARC-5")]
        );
        assert!(graph.nodes[2].external);
        assert_eq!(graph.hidden_without_edges, 2);
        assert_eq!(graph.hidden_done, 0);
    }

    #[test]
    fn finished_tickets_hide_on_request_but_the_ticket_itself_stays() {
        let given = tickets(&[
            ("ARC-1", DONE, &[], 1, None),
            ("ARC-2", DONE, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &["ARC-2"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Ticket(key("ARC-2")), false);
        assert_eq!(ids(&graph), ["ARC-0002", "ARC-0003"]);
        assert_eq!(graph.edges, [edge("ARC-2", "ARC-3")]);
        assert_eq!(graph.hidden_done, 1);
    }

    #[test]
    fn a_board_counts_tickets_whose_edges_lead_only_to_hidden_finished_ones_as_edgeless() {
        let given = tickets(&[
            ("ARC-1", DONE, &[], 1, None),
            ("ARC-2", PLANNED, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &[], 1, None),
            ("ARC-4", PLANNED, &[], 1, None),
            ("ARC-5", PLANNED, &["ARC-4"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), false);
        assert_eq!(ids(&graph), ["ARC-0004", "ARC-0005"]);
        assert_eq!(graph.hidden_without_edges, 2);
        assert_eq!(graph.hidden_done, 1);
    }

    #[test]
    fn dependencies_on_tickets_not_given_make_no_edge_but_still_wait() {
        let mut given = tickets(&[("ARC-1", PLANNED, &[], 1, None)]);
        given[0].depends_on = vec![(key("ARC-9"), PLANNED), (key("ARC-1"), PLANNED)];
        let graph = dependency_graph(given, &GraphScope::Ticket(key("ARC-1")), true);
        assert_eq!(ids(&graph), ["ARC-0001"]);
        assert_eq!(graph.edges, []);
        assert_eq!(graph.nodes[0].column, Column::Waiting);
    }

    #[test]
    fn columns_wait_only_on_open_dependencies() {
        let given = tickets(&[
            ("ARC-1", DONE, &[], 1, None),
            ("ARC-2", PLANNED, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &["ARC-2"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), true);
        let columns: Vec<Column> = graph.nodes.iter().map(|node| node.column).collect();
        assert_eq!(columns, [Column::Done, Column::Planned, Column::Waiting]);
    }

    #[test]
    fn a_cycle_ends_the_walk_and_reports_the_closing_edge() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &["ARC-2"], 1, None),
            ("ARC-2", PLANNED, &["ARC-1"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Ticket(key("ARC-2")), true);
        assert_eq!(ids(&graph), ["ARC-0001", "ARC-0002"]);
        assert_eq!(graph.edges, [edge("ARC-1", "ARC-2")]);
        assert_eq!(graph.cycle_edges, [edge("ARC-2", "ARC-1")]);
        assert_eq!(path(&graph), ["ARC-0001", "ARC-0002"]);
    }

    #[test]
    fn a_long_cycle_loses_one_edge_only() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &["ARC-3"], 1, None),
            ("ARC-2", PLANNED, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &["ARC-2"], 1, None),
            ("ARC-4", PLANNED, &["ARC-3", "ARC-1"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), true);
        assert_eq!(graph.cycle_edges, [edge("ARC-3", "ARC-1")]);
        assert_eq!(graph.edges.len(), 4);
    }

    #[test]
    fn the_critical_path_is_the_open_chain_in_dependency_order() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &[], 1, None),
            ("ARC-2", PLANNED, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &["ARC-2"], 1, None),
            ("ARC-4", PLANNED, &["ARC-1"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), true);
        assert_eq!(path(&graph), ["ARC-0001", "ARC-0002", "ARC-0003"]);
    }

    #[test]
    fn the_critical_path_skips_a_finished_link() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &[], 1, None),
            ("ARC-2", DONE, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &["ARC-2"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), true);
        assert_eq!(path(&graph), ["ARC-0001", "ARC-0003"]);
    }

    #[test]
    fn equal_chains_pick_the_smallest_key() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &[], 1, None),
            ("ARC-2", PLANNED, &[], 1, None),
            ("ARC-3", PLANNED, &["ARC-2", "ARC-1"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), true);
        assert_eq!(path(&graph), ["ARC-0001", "ARC-0003"]);
    }

    #[test]
    fn keys_sort_by_number_not_by_text() {
        let given = tickets(&[
            ("ARC-9999", PLANNED, &[], 1, None),
            ("ARC-10000", PLANNED, &[], 1, None),
            ("ARC-10001", PLANNED, &["ARC-9999", "ARC-10000"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), true);
        assert_eq!(ids(&graph), ["ARC-9999", "ARC-10000", "ARC-10001"]);
        assert_eq!(path(&graph), ["ARC-9999", "ARC-10001"]);
    }

    #[test]
    fn the_ticket_scope_ends_the_critical_path_in_the_ticket() {
        let given = tickets(&[
            ("ARC-1", PLANNED, &[], 1, None),
            ("ARC-2", PLANNED, &["ARC-1"], 1, None),
            ("ARC-3", PLANNED, &["ARC-2"], 1, None),
            ("ARC-4", PLANNED, &["ARC-3"], 1, None),
            ("ARC-5", PLANNED, &["ARC-4"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Ticket(key("ARC-3")), true);
        assert_eq!(path(&graph), ["ARC-0001", "ARC-0002", "ARC-0003"]);
    }

    #[test]
    fn the_critical_path_is_empty_when_all_is_done() {
        let given = tickets(&[
            ("ARC-1", DONE, &[], 1, None),
            ("ARC-2", DONE, &["ARC-1"], 1, None),
        ]);
        let graph = dependency_graph(given, &GraphScope::Board(board(1)), true);
        assert_eq!(path(&graph), Vec::<String>::new());
    }

    #[test]
    fn a_chain_of_two_thousand_tickets_is_walked_without_recursion() {
        let keys: Vec<String> = (1..=2000).map(|n| format!("ARC-{n}")).collect();
        let deps: Vec<Vec<&str>> = (0..2000)
            .map(|n| {
                if n == 0 {
                    vec![]
                } else {
                    vec![keys[n - 1].as_str()]
                }
            })
            .collect();
        let list: Vec<Row<'_>> = (0..2000)
            .map(|n| (keys[n].as_str(), PLANNED, deps[n].as_slice(), 1, None))
            .collect();
        let graph = dependency_graph(tickets(&list), &GraphScope::Ticket(key("ARC-1000")), true);
        assert_eq!(graph.nodes.len(), 2000);
        assert_eq!(graph.critical_path.len(), 1000);
        let mut closed: Vec<Row<'_>> = list.clone();
        closed[0].2 = &["ARC-2000"];
        let graph = dependency_graph(tickets(&closed), &GraphScope::Board(board(1)), true);
        assert_eq!(graph.cycle_edges, [edge("ARC-2000", "ARC-1")]);
        assert_eq!(graph.critical_path.len(), 2000);
    }
}
