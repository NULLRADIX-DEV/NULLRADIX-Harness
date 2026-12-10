import { useQuery } from '@tanstack/react-query';
import { useMemo, useState } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { EmptyState } from '../../shared/ui/EmptyState';
import { IconButton } from '../../shared/ui/IconButton';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { GraphCanvas, type NodeLook } from '../graph/GraphCanvas';
import { GraphSearch } from '../graph/GraphSearch';
import { GraphZoom } from '../graph/GraphZoom';
import { NODE_HEIGHT, NODE_INSET, NODE_WIDTH } from '../graph/layout';
import { useForceLayout } from '../graph/useForceLayout';
import { useGraphView } from '../graph/useGraphView';
import { KIND_LABELS, KINDS, isFiltering, type MemoryFilter } from './filter';
import {
  ENTRY_SEARCH_MAX,
  areaOf,
  drawnReferences,
  entryLabel,
  findEntry,
  shortTitle,
  shownGraph,
  type GraphEntryNode,
} from './graph';
import { memoryProblem } from './messages';
import { memoryGraphQuery, type MemoryGraph as Graph } from './queries';

export const NOT_FOUND = 'No entry in the graph matches.';

function plural(amount: number, one: string, many: string): string {
  return `${String(amount)} ${amount === 1 ? one : many}`;
}

function nodeClass(node: GraphEntryNode): string {
  const names: string[] = [];
  if (node.state === 'proposed') names.push('mem-proposed');
  if (node.always) names.push('mem-always');
  return names.join(' ');
}

function meta(node: GraphEntryNode): string {
  return `${KIND_LABELS[node.kind]}, ${areaOf(node)}`;
}

// The box of an entry: a stripe in the color of its kind, the title, and kind and area below.
const LOOK: NodeLook<GraphEntryNode> = {
  status: (node) => node.kind,
  className: nodeClass,
  label: entryLabel,
  title: (node) => `${node.title}\n${meta(node)}${node.always ? '\nAlways in the prompt' : ''}`,
  content: (node) => (
    <>
      <rect className="mem-graph-stripe" width={4} height={NODE_HEIGHT - 16} y={8} rx={2} />
      <text className="mem-graph-title" x={NODE_INSET} y={28}>
        {shortTitle(node.title)}
      </text>
      <text className="mem-graph-meta" x={NODE_INSET} y={49}>
        {meta(node)}
      </text>
      {node.always && (
        <text className="mem-graph-always" x={NODE_WIDTH - NODE_INSET} y={49} textAnchor="end">
          always
        </text>
      )}
    </>
  ),
};

function Chips({ graph, loose }: { graph: Graph; loose: number }) {
  return (
    <div className="graph-chips">
      <span className="graph-chip">{plural(graph.nodes.length, 'entry', 'entries')}</span>
      <span className="graph-chip">{plural(graph.edges.length, 'reference', 'references')}</span>
      <span className="graph-chip" title="Entries that no entry refers to and that refer to none">
        {plural(loose, 'entry', 'entries')} without references
      </span>
      {graph.unresolved > 0 && (
        <span className="graph-chip is-quiet" title="Links that name no entry you can see">
          {plural(graph.unresolved, 'link', 'links')} without a target
        </span>
      )}
      {graph.truncated && (
        <span
          className="graph-chip is-quiet"
          title="More entries match; the graph holds the newest ones"
        >
          Newest {graph.nodes.length} shown
        </span>
      )}
      {graph.edgesTruncated && (
        <span
          className="graph-chip is-quiet"
          title="An entry keeps a limited number of references; the others are left out"
        >
          Some references left out
        </span>
      )}
      {graph.lookupTruncated && (
        <span
          className="graph-chip is-quiet"
          title="So many entries are visible that links to the oldest ones may count as links without a target"
        >
          Links to old entries may be missing
        </span>
      )}
    </div>
  );
}

function Legend() {
  return (
    <div className="graph-legend" role="group" aria-label="Legend">
      <ul aria-label="Kinds">
        <li className="graph-legend-title" aria-hidden="true">
          Kind
        </li>
        {KINDS.map((kind) => (
          <li key={kind} className="mem-legend-kind" data-status={kind}>
            <span className="mem-legend-dot" aria-hidden="true" />
            {KIND_LABELS[kind]}
          </li>
        ))}
      </ul>
      <ul aria-label="Marks">
        <li className="graph-legend-title" aria-hidden="true">
          Marks
        </li>
        <li className="mem-legend-proposed" title="Not decided yet">
          Proposed
        </li>
        <li className="mem-legend-always" title="Always in the prompt">
          Always
        </li>
      </ul>
      <ul aria-label="Edges">
        <li className="graph-legend-title" aria-hidden="true">
          Edges
        </li>
        <li className="legend-link" title="A [[name]] or a Markdown link to a file">
          Link
        </li>
        <li className="legend-mention" title="The id of an entry in the text">
          Mention
        </li>
        <li className="legend-upstream" title="While pointing at an entry">
          Refers to it
        </li>
        <li className="legend-downstream" title="While pointing at an entry">
          Referred to
        </li>
      </ul>
    </div>
  );
}

function GraphView({
  graph,
  selectedId,
  onOpen,
}: {
  graph: Graph;
  selectedId: string | null;
  onOpen: (id: string) => void;
}) {
  const [missed, setMissed] = useState(false);
  const [showLegend, setShowLegend] = useState(true);
  const [hideLoose, setHideLoose] = useState(false);
  const shown = useMemo(() => shownGraph(graph, hideLoose), [graph, hideLoose]);
  const edges = useMemo(() => drawnReferences(graph), [graph]);
  const keys = useMemo(() => shown.nodes.map((node) => node.key), [shown.nodes]);
  const layout = useForceLayout(keys, graph.edges);
  // the open entry is marked; the look changes with it, the layers draw again
  const look = useMemo<NodeLook<GraphEntryNode>>(
    () => ({
      ...LOOK,
      className: (node) =>
        [nodeClass(node), node.id === selectedId ? 'is-selected' : ''].join(' ').trim(),
    }),
    [selectedId],
  );
  const { size, view, fit, zoomCentered, actualSize, focusNode, onKeyDown, stageProps } =
    useGraphView(layout);

  return (
    <div className="mem-graph">
      <div className="mem-graph-head">
        <Chips graph={graph} loose={shown.loose} />
        <div className="graph-tools">
          <GraphSearch
            label="Find an entry"
            maxLength={ENTRY_SEARCH_MAX}
            find={(query) => findEntry(shown.nodes, query)}
            focusNode={focusNode}
            onMissed={setMissed}
          />
          <GraphZoom view={view} zoomCentered={zoomCentered} actualSize={actualSize} fit={fit} />
          <IconButton
            icon="legend"
            label="Legend"
            variant="ghost"
            className={showLegend ? 'on' : ''}
            aria-pressed={showLegend}
            onClick={() => {
              setShowLegend((on) => !on);
            }}
          />
        </div>
      </div>
      <label className="check mem-graph-loose">
        <input
          type="checkbox"
          checked={hideLoose}
          onChange={(event) => {
            setHideLoose(event.target.checked);
          }}
        />
        <span>Hide entries without references ({shown.loose})</span>
      </label>
      {showLegend && <Legend />}
      {missed && (
        <p className="muted graph-state" role="status">
          {NOT_FOUND}
        </p>
      )}
      {shown.nodes.length === 0 ? (
        <EmptyState
          title="No entry has a reference."
          hint="Show the entries without references to see all of them."
        />
      ) : (
        <div
          tabIndex={0}
          className="diagram-viewer-stage graph-stage"
          aria-label="Move and zoom the memory graph"
          onKeyDown={onKeyDown}
          {...stageProps}
        >
          <GraphCanvas
            nodes={shown.nodes}
            edges={edges}
            layout={layout}
            view={view}
            stage={size}
            look={look}
            label="Memory graph"
            className="mem-graph-canvas"
            onOpen={onOpen}
          />
        </div>
      )}
    </div>
  );
}

// The entries of the filter as a graph, a line from each to those it refers to; no search words.
export function MemoryGraph({
  filter,
  selectedId,
  onOpen,
}: {
  filter: MemoryFilter;
  selectedId: string | null;
  onOpen: (id: string) => void;
}) {
  const query = useQuery(memoryGraphQuery(filter));
  const { refetch } = query;
  // a failed refetch keeps the graph it has and says so above it
  const problem =
    query.status === 'error' ? (
      <Alert
        tone="danger"
        title={memoryProblem(query.error, 'Could not load the memory graph.') ?? ''}
        onRetry={() => {
          void refetch();
        }}
      />
    ) : null;
  if (query.data === undefined) {
    return (
      problem ?? (
        <SkeletonGroup label="the memory graph" className="skeleton-stack">
          <Skeleton variant="block" height="320px" />
        </SkeletonGroup>
      )
    );
  }
  if (query.data.nodes.length === 0) {
    // search words are no filter here
    const narrowed = isFiltering({ ...filter, q: '' });
    return (
      <>
        {problem}
        <EmptyState
          title={narrowed ? 'No entries match these filters.' : `No ${filter.state} entries.`}
          hint={narrowed ? 'Clear a filter to see more.' : 'Add one with New entry.'}
        />
      </>
    );
  }
  return (
    <>
      {problem}
      <GraphView graph={query.data} selectedId={selectedId} onOpen={onOpen} />
    </>
  );
}
