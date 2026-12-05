import { useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
import { EmptyState } from '../../shared/ui/EmptyState';
import { IconButton } from '../../shared/ui/IconButton';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { GraphCanvas, type NodeLook } from '../graph/GraphCanvas';
import { GraphZoom } from '../graph/GraphZoom';
import { NODE_HEIGHT, NODE_INSET, layoutGraph } from '../graph/layout';
import { useGraphView } from '../graph/useGraphView';
import { SEARCH_MAX } from '../graph/view';
import { drawnEdges, findFolder, shortFolder } from './folderGraph';
import { ListFailed, count } from './parts';
import { graphQuery, type CodeGraph, type CodeGraphNode } from './queries';

export const NOT_FOUND = 'No folder in the map matches.';

type FolderNode = CodeGraphNode & { key: string };

function title(node: FolderNode): string {
  const name = node.folder === '.' ? 'Repository root' : node.folder;
  return `${name}\n${count(node.files, 'file')}, ${count(node.symbols, 'symbol')}`;
}

const LOOK: NodeLook<FolderNode> = {
  status: () => 'folder',
  className: () => '',
  label: (node) =>
    `${node.folder === '.' ? 'Repository root' : node.folder}, ${count(node.files, 'file')}, ${count(node.symbols, 'symbol')}`,
  title,
  content: (node) => (
    <>
      <rect className="cm-graph-stripe" width={4} height={NODE_HEIGHT - 16} y={8} rx={2} />
      <text className="cm-graph-path" x={NODE_INSET} y={28}>
        {shortFolder(node.folder)}
      </text>
      <text className="cm-graph-meta" x={NODE_INSET} y={49}>
        {`${count(node.files, 'file')}, ${count(node.symbols, 'symbol')}`}
      </text>
    </>
  ),
};

function Chips({ graph }: { graph: CodeGraph }) {
  const links = graph.edges.length + graph.cycleEdges.length;
  return (
    <div className="graph-chips">
      <span className="graph-chip">{count(graph.nodes.length, 'folder')}</span>
      <span className="graph-chip">{count(links, 'link')}</span>
      {graph.foldersLeftOut > 0 && (
        <span
          className="graph-chip is-quiet"
          title="The map shows the first folders by name; the others are left out"
        >
          {count(graph.foldersLeftOut, 'folder')} left out
        </span>
      )}
      {graph.edgesLeftOut > 0 && (
        <span
          className="graph-chip is-quiet"
          title="A folder keeps the folders it refers to most; the others are left out"
        >
          {count(graph.edgesLeftOut, 'link')} left out
        </span>
      )}
    </div>
  );
}

function Legend() {
  return (
    <div className="graph-legend" role="group" aria-label="Legend">
      <ul aria-label="Edges">
        <li className="graph-legend-title" aria-hidden="true">
          Edges
        </li>
        <li className="legend-upstream" title="While pointing at a folder">
          Dependency
        </li>
        <li className="legend-downstream" title="While pointing at a folder">
          Dependent
        </li>
        <li className="legend-weight" title="Each step is about twice the references">
          More references
        </li>
        <li className="legend-cycle" title="A reference that leads back to a folder on the way">
          Closes a cycle
        </li>
      </ul>
    </div>
  );
}

function FolderGraphView({
  graph,
  onOpenFolder,
  onReload,
}: {
  graph: CodeGraph;
  onOpenFolder: (folder: string) => void;
  onReload: () => void;
}) {
  const [search, setSearch] = useState('');
  const [missed, setMissed] = useState(false);
  const [showLegend, setShowLegend] = useState(true);
  const nodes = useMemo<FolderNode[]>(
    () => graph.nodes.map((node) => ({ ...node, key: node.folder })),
    [graph.nodes],
  );
  const edges = useMemo(() => drawnEdges(graph), [graph]);
  const layout = useMemo(
    () =>
      layoutGraph(
        nodes.map((node) => node.key),
        graph.edges,
      ),
    [nodes, graph.edges],
  );
  const { size, view, fit, zoomCentered, actualSize, focusNode, onKeyDown, stageProps } =
    useGraphView(layout);

  return (
    <div className="cm-graph">
      <div className="cm-graph-head">
        <Chips graph={graph} />
        <div className="graph-tools">
          <form
            role="search"
            onSubmit={(event) => {
              event.preventDefault();
              const folder = findFolder(graph.nodes, search);
              setMissed(folder === null || !focusNode(folder));
            }}
          >
            <input
              className="graph-search"
              maxLength={SEARCH_MAX}
              type="search"
              aria-label="Find a folder"
              placeholder="Find a folder"
              value={search}
              onChange={(event) => {
                setSearch(event.target.value);
                setMissed(false);
              }}
            />
          </form>
          <GraphZoom view={view} zoomCentered={zoomCentered} actualSize={actualSize} fit={fit} />
          <IconButton
            icon="legend"
            label="Legend"
            variant="ghost"
            className={showLegend ? 'on' : ''}
            aria-pressed={showLegend}
            onClick={() => {
              setShowLegend((shown) => !shown);
            }}
          />
          <IconButton icon="refresh" label="Reload" variant="ghost" onClick={onReload} />
        </div>
      </div>
      {showLegend && <Legend />}
      {missed && (
        <p className="muted graph-state" role="status">
          {NOT_FOUND}
        </p>
      )}
      <div
        tabIndex={0}
        className="diagram-viewer-stage graph-stage"
        aria-label="Move and zoom the folder map"
        onKeyDown={onKeyDown}
        {...stageProps}
      >
        <GraphCanvas
          nodes={nodes}
          edges={edges}
          layout={layout}
          view={view}
          stage={size}
          look={LOOK}
          label="Folder map"
          onOpen={onOpenFolder}
        />
      </div>
    </div>
  );
}

// The folders of a repository as a graph: a box each, an arrow from the folder referred to.
export function FolderMap({
  projectId,
  repository,
  onOpenFolder,
}: {
  projectId: string;
  repository: string;
  onOpenFolder: (folder: string) => void;
}) {
  const query = useQuery(graphQuery(projectId, repository));
  const { refetch } = query;
  if (query.data === undefined) {
    return query.status === 'error' ? (
      <ListFailed
        error={query.error}
        what="the folder map"
        onRetry={() => {
          void refetch();
        }}
      />
    ) : (
      <SkeletonGroup label="the folder map" className="skeleton-stack">
        <Skeleton variant="block" height="320px" />
      </SkeletonGroup>
    );
  }
  if (query.data.nodes.length === 0) {
    return <EmptyState title="The map holds no files." hint="Index the repository again." />;
  }
  return (
    <FolderGraphView
      key={repository}
      graph={query.data}
      onOpenFolder={onOpenFolder}
      onReload={() => {
        void refetch();
      }}
    />
  );
}
