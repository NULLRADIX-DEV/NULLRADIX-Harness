//! The folders of a repository as a graph: who refers to whom, cycles split off, bounded.

use std::collections::HashSet;

use crate::cycles::{Link, break_cycles, sorted};
use crate::{ModuleCount, ModuleLinks};

/// Folders one graph shows at most; the rest is counted.
pub const GRAPH_FOLDERS_MAX: u32 = 2000;
/// Referred-to folders one folder keeps in the graph at most, the most referred to first.
pub const GRAPH_LINKS_PER_FOLDER: u32 = 16;

/// A folder refers to another by its files; the edge leads from the folder referred to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FolderEdge {
    /// The folder referred to, which the other one depends on.
    pub from: String,
    /// The folder with the files that refer to `from`.
    pub to: String,
    /// Exact references from the files of `to` into `from`.
    pub references: u64,
}

impl Link for FolderEdge {
    type Node = String;

    fn source(&self) -> &String {
        &self.from
    }

    fn target(&self) -> &String {
        &self.to
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderGraph {
    /// By folder name.
    pub nodes: Vec<ModuleCount>,
    /// Free of cycles, sorted by `to` and then `from`.
    pub edges: Vec<FolderEdge>,
    /// Edges closing a cycle; they are missing in `edges`.
    pub cycle_edges: Vec<FolderEdge>,
    /// Folders beyond [`GRAPH_FOLDERS_MAX`] that are not in `nodes`.
    pub folders_left_out: u64,
    /// Edges between shown folders beyond [`GRAPH_LINKS_PER_FOLDER`] per folder.
    pub edges_left_out: u64,
}

impl FolderGraph {
    /// The graph of `counts`, the first folders by name; `total` is how many folders the map has.
    #[must_use]
    pub fn build(mut counts: Vec<ModuleCount>, total: u64, links: ModuleLinks) -> Self {
        counts.sort_by(|a, b| a.folder.cmp(&b.folder));
        counts.dedup_by(|a, b| a.folder == b.folder);
        counts.truncate(GRAPH_FOLDERS_MAX as usize);
        let shown: HashSet<&str> = counts.iter().map(|count| count.folder.as_str()).collect();
        let raw: Vec<FolderEdge> = links
            .links
            .into_iter()
            .filter(|link| {
                link.from != link.to
                    && shown.contains(link.from.as_str())
                    && shown.contains(link.to.as_str())
            })
            .map(|link| FolderEdge {
                from: link.to,
                to: link.from,
                references: link.edges,
            })
            .collect();
        let names: Vec<String> = counts.iter().map(|count| count.folder.clone()).collect();
        let (edges, cycle_edges) = break_cycles(&names, raw);
        Self {
            folders_left_out: total.saturating_sub(u64::try_from(counts.len()).unwrap_or(u64::MAX)),
            nodes: counts,
            edges: sorted(edges),
            cycle_edges: sorted(cycle_edges),
            edges_left_out: links.left_out,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ModuleLink;

    fn count(folder: &str) -> ModuleCount {
        ModuleCount {
            folder: folder.to_owned(),
            files: 1,
            symbols: 2,
        }
    }

    // `from` refers to `to`
    fn link(from: &str, to: &str, edges: u64) -> ModuleLink {
        ModuleLink {
            from: from.to_owned(),
            to: to.to_owned(),
            edges,
        }
    }

    fn links(list: Vec<ModuleLink>) -> ModuleLinks {
        ModuleLinks {
            links: list,
            left_out: 0,
        }
    }

    fn pairs(edges: &[FolderEdge]) -> Vec<(&str, &str, u64)> {
        edges
            .iter()
            .map(|edge| (edge.from.as_str(), edge.to.as_str(), edge.references))
            .collect()
    }

    #[test]
    fn an_edge_leads_from_the_folder_referred_to_to_the_one_referring() {
        let graph = FolderGraph::build(
            vec![count("b"), count("a")],
            2,
            links(vec![link("a", "b", 3)]),
        );
        let names: Vec<&str> = graph
            .nodes
            .iter()
            .map(|node| node.folder.as_str())
            .collect();
        assert_eq!(names, ["a", "b"]);
        assert_eq!(pairs(&graph.edges), [("b", "a", 3)]);
        assert_eq!(pairs(&graph.cycle_edges), []);
    }

    #[test]
    fn a_two_way_reference_leaves_one_edge_and_splits_off_the_other() {
        let graph = FolderGraph::build(
            vec![count("a"), count("b")],
            2,
            links(vec![link("a", "b", 1), link("b", "a", 5)]),
        );
        assert_eq!(graph.edges.len(), 1);
        assert_eq!(graph.cycle_edges.len(), 1);
        // the walk starts at "a" and follows a -> b first
        assert_eq!(pairs(&graph.edges), [("a", "b", 5)]);
        assert_eq!(pairs(&graph.cycle_edges), [("b", "a", 1)]);
    }

    #[test]
    fn a_longer_cycle_is_cut_once_and_the_rest_stays_acyclic() {
        // c refers to b refers to a refers to c
        let graph = FolderGraph::build(
            vec![count("a"), count("b"), count("c")],
            3,
            links(vec![
                link("c", "b", 1),
                link("b", "a", 1),
                link("a", "c", 1),
            ]),
        );
        assert_eq!(graph.edges.len(), 2);
        assert_eq!(graph.cycle_edges.len(), 1);
    }

    #[test]
    fn edges_to_folders_left_out_and_to_themselves_are_dropped() {
        let graph = FolderGraph::build(
            vec![count("a"), count("b")],
            5,
            links(vec![
                link("a", "a", 9),
                link("a", "gone", 1),
                link("gone", "b", 1),
                link("a", "b", 2),
            ]),
        );
        assert_eq!(pairs(&graph.edges), [("b", "a", 2)]);
        assert_eq!(graph.folders_left_out, 3);
    }

    #[test]
    fn folders_beyond_the_cap_are_cut_and_counted() {
        let many: Vec<ModuleCount> = (0..GRAPH_FOLDERS_MAX + 5)
            .map(|at| count(&format!("f{at:05}")))
            .collect();
        let graph = FolderGraph::build(many, u64::from(GRAPH_FOLDERS_MAX) + 7, links(Vec::new()));
        assert_eq!(graph.nodes.len(), GRAPH_FOLDERS_MAX as usize);
        assert_eq!(graph.folders_left_out, 7);
        assert_eq!(
            graph.nodes.last().map(|node| node.folder.as_str()),
            Some("f01999")
        );
    }

    #[test]
    fn the_edges_left_out_are_passed_on_and_the_order_is_stable() {
        let a = vec![
            link("c", "a", 1),
            link("b", "a", 2),
            link("c", "b", 3),
            link("a", "d", 4),
        ];
        let mut b = a.clone();
        b.reverse();
        let nodes = || vec![count("d"), count("c"), count("b"), count("a")];
        let first = FolderGraph::build(
            nodes(),
            4,
            ModuleLinks {
                links: a,
                left_out: 6,
            },
        );
        let second = FolderGraph::build(
            nodes(),
            4,
            ModuleLinks {
                links: b,
                left_out: 6,
            },
        );
        assert_eq!(first, second);
        assert_eq!(first.edges_left_out, 6);
        let order: Vec<(&str, &str)> = first
            .edges
            .iter()
            .map(|edge| (edge.to.as_str(), edge.from.as_str()))
            .collect();
        assert_eq!(order, [("a", "d"), ("b", "a"), ("c", "a"), ("c", "b")]);
    }
}
