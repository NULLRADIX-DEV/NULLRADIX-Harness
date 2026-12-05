//! Splits a directed graph into an acyclic part and the edges that close cycles.

use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// An edge of a directed graph, followed from its source to its target.
pub(crate) trait Link {
    type Node: Ord + Hash + Eq;

    fn source(&self) -> &Self::Node;
    fn target(&self) -> &Self::Node;
}

/// Edges by target, then source, for a stable answer.
pub(crate) fn sorted<E: Link>(mut edges: Vec<E>) -> Vec<E> {
    edges.sort_by(|a, b| {
        a.target()
            .cmp(b.target())
            .then_with(|| a.source().cmp(b.source()))
    });
    edges
}

/// Splits off every edge leading back into the path of a depth-first walk; both come sorted.
pub(crate) fn break_cycles<E>(nodes: &[E::Node], edges: Vec<E>) -> (Vec<E>, Vec<E>)
where
    E: Link + Clone + Eq + Hash,
{
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum State {
        Active,
        Done,
    }
    let edges = sorted(edges);
    let mut out: HashMap<&E::Node, Vec<&E>> = HashMap::new();
    for edge in &edges {
        out.entry(edge.source()).or_default().push(edge);
    }
    let mut starts: Vec<&E::Node> = nodes.iter().collect();
    starts.sort();
    let mut state: HashMap<&E::Node, State> = HashMap::new();
    let mut cut: HashSet<&E> = HashSet::new();
    for start in starts {
        if state.contains_key(start) {
            continue;
        }
        state.insert(start, State::Active);
        // each entry is a node on the current path and the index of its next edge to try
        let mut stack: Vec<(&E::Node, usize)> = vec![(start, 0)];
        while let Some((key, next)) = stack.pop() {
            let Some(edge) = out.get(key).and_then(|list| list.get(next)) else {
                state.insert(key, State::Done);
                continue;
            };
            stack.push((key, next + 1));
            match state.get(edge.target()) {
                Some(State::Active) => {
                    cut.insert(edge);
                }
                Some(State::Done) => {}
                None => {
                    state.insert(edge.target(), State::Active);
                    stack.push((edge.target(), 0));
                }
            }
        }
    }
    let (cycle, kept): (Vec<&E>, Vec<&E>) = edges.iter().partition(|edge| cut.contains(*edge));
    (
        kept.into_iter().cloned().collect(),
        cycle.into_iter().cloned().collect(),
    )
}
