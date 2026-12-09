//! The graph of memory entries and the references between them, read from their text.

use std::collections::HashMap;

use nullradix_domain::{
    BodyReferences, GRAPH_NODES_MAX, GraphEntry, GraphSource, Id, MemoryEdge, MemoryEntry,
    MemoryKind, MemoryScope, MemoryState, Timestamp, memory_edges, memory_references,
};

use super::{MemoryActor, MemoryService, ScopeFilter};
use crate::AppError;

/// Entries whose bodies one read loads at once: at most 4 MiB of text.
const BODY_CHUNK: usize = 16;

/// Which entries a graph holds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GraphFilter {
    pub kind: Option<MemoryKind>,
    /// Entries in one of these states; any state when empty.
    pub states: Vec<MemoryState>,
    pub tag: Option<String>,
    pub scope: ScopeFilter,
    /// Only active entries valid at this moment.
    pub in_force_at: Option<Timestamp>,
}

/// An entry as a graph shows it: no text, but where its file comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphNode {
    pub id: Id<MemoryEntry>,
    pub scope: MemoryScope,
    pub project_key: Option<String>,
    pub kind: MemoryKind,
    pub state: MemoryState,
    pub title: String,
    pub tags: Vec<String>,
    pub always: bool,
    pub source: Option<GraphSource>,
}

/// The nodes a filter matches, newest change first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GraphRows {
    /// At most the limit asked for.
    pub items: Vec<GraphNode>,
    /// More entries matched than the limit.
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryGraph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<MemoryEdge>,
    /// Links whose target is no node.
    pub unresolved: u64,
    /// More entries matched than the graph holds.
    pub truncated: bool,
    /// References or edges were left out by a cap.
    pub edges_truncated: bool,
}

impl MemoryService {
    /// The entries of `filter`, newest change first, and what they refer to; never writes.
    ///
    /// Agents see only entries in force, whatever the filter asks for.
    pub async fn graph(
        &self,
        actor: &MemoryActor,
        filter: &GraphFilter,
    ) -> Result<MemoryGraph, AppError> {
        let mut filter = filter.clone();
        if let MemoryActor::Agent { .. } = actor {
            filter.states = vec![MemoryState::Active];
            filter.in_force_at = Some(self.clock.now());
        }
        let rows = self
            .repository
            .graph_nodes(&filter, GRAPH_NODES_MAX)
            .await?;
        let mut read: Vec<(Id<MemoryEntry>, BodyReferences)> = Vec::with_capacity(rows.items.len());
        for chunk in rows.items.chunks(BODY_CHUNK) {
            let ids: Vec<Id<MemoryEntry>> = chunk.iter().map(|node| node.id).collect();
            let bodies = self.repository.bodies(&ids).await?;
            let parsed = tokio::task::spawn_blocking(move || {
                bodies
                    .into_iter()
                    .map(|(id, body)| (id, memory_references(&body)))
                    .collect::<Vec<_>>()
            })
            .await
            .map_err(AppError::internal)?;
            read.extend(parsed);
        }
        let mut references: HashMap<Id<MemoryEntry>, BodyReferences> = read.into_iter().collect();
        // an entry deleted since the nodes were read has no body and refers to nothing
        let entries: Vec<GraphEntry> = rows
            .items
            .iter()
            .map(|node| GraphEntry {
                id: node.id,
                scope: node.scope,
                title: node.title.clone(),
                source: node.source.clone(),
                references: references.remove(&node.id).unwrap_or_default(),
            })
            .collect();
        let edges = tokio::task::spawn_blocking(move || memory_edges(&entries))
            .await
            .map_err(AppError::internal)?;
        Ok(MemoryGraph {
            nodes: rows.items,
            edges: edges.edges,
            unresolved: edges.unresolved,
            truncated: rows.more,
            edges_truncated: edges.truncated,
        })
    }
}
