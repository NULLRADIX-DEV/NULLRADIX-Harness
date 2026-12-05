import { useQuery } from '@tanstack/react-query';
import { IconButton } from '../../shared/ui/IconButton';
import { useId, useMemo, useState, type ReactNode } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Dialog } from '../../shared/ui/Dialog';
import { GraphZoom } from '../graph/GraphZoom';
import { layoutGraph } from '../graph/layout';
import { useGraphView } from '../graph/useGraphView';
import { SEARCH_MAX } from '../graph/view';
import { COLUMN_LABELS } from '../tickets/labels';
import type { Column } from '../tickets/queries';
import { findNode } from './graphView';
import {
  dependencyGraphQuery,
  scopeKey,
  type DependencyGraph,
  type GraphScopeOption,
} from './queries';
import { TicketGraph } from './TicketGraph';
import './dependencies.css';

const LEGEND: readonly Column[] = [
  'backlog',
  'waiting',
  'in-planning',
  'planned',
  'in-progress',
  'blocked',
  'done',
  'not-needed',
];

export const EMPTY_GRAPH = 'No tickets with dependencies.';
export const NOT_FOUND = 'No ticket in the graph matches.';

function Icon({ size = 16, children }: { size?: number; children: ReactNode }) {
  return (
    <svg
      aria-hidden="true"
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={2}
      strokeLinecap="round"
      strokeLinejoin="round"
    >
      {children}
    </svg>
  );
}

// A cycle can only come from data written around the rules; it is named and drawn dashed.
export function cycleText(graph: DependencyGraph): string {
  const pairs = graph.cycleEdges.map((edge) => `${edge.to} depends on ${edge.from}`);
  return `Cycle in the data: ${pairs.join('; ')}. Drawn dashed in red.`;
}

function Chips({ graph }: { graph: DependencyGraph }) {
  return (
    <div className="graph-chips">
      <span className="graph-chip">
        {graph.nodes.length === 1 ? '1 ticket' : `${String(graph.nodes.length)} tickets`}
      </span>
      {graph.criticalPath.length > 0 && (
        <span className="graph-chip is-critical">
          <span className="dep-graph-chip-line" aria-hidden="true" />
          Critical path: {graph.criticalPath.length} open
        </span>
      )}
      {graph.hiddenWithoutEdges > 0 && (
        <span className="graph-chip is-quiet" title="Tickets without dependencies are left out">
          {graph.hiddenWithoutEdges} without dependencies hidden
        </span>
      )}
      {graph.hiddenDone > 0 && (
        <span className="graph-chip is-quiet">{graph.hiddenDone} finished hidden</span>
      )}
    </div>
  );
}

function Legend() {
  return (
    <div className="graph-legend" role="group" aria-label="Legend">
      <ul aria-label="Status">
        <li className="graph-legend-title" aria-hidden="true">
          Status
        </li>
        {LEGEND.map((column) => (
          <li key={column} data-status={column}>
            <span className="column-dot" aria-hidden="true" />
            {COLUMN_LABELS[column]}
          </li>
        ))}
      </ul>
      <ul aria-label="Edges">
        <li className="graph-legend-title" aria-hidden="true">
          Edges
        </li>
        <li className="legend-critical">Critical path</li>
        <li className="legend-upstream" title="While pointing at a ticket">
          Dependency
        </li>
        <li className="legend-downstream" title="While pointing at a ticket">
          Dependent
        </li>
        <li className="legend-external">Other board or spec</li>
        <li className="legend-cycle">Cycle</li>
      </ul>
    </div>
  );
}

// Dependency graph of a ticket, spec or board in a dialog; a node opens its ticket.
export function DependencyGraphDialog({
  projectId,
  scopes,
  initial = 0,
  onClose,
  onOpenTicket,
}: {
  projectId: string;
  scopes: readonly [GraphScopeOption, ...GraphScopeOption[]];
  initial?: number;
  onClose: () => void;
  onOpenTicket: (key: string) => void;
}) {
  const titleId = useId();
  const [chosen, setChosen] = useState(Math.min(initial, scopes.length - 1));
  const { scope } = scopes[chosen] ?? scopes[0];
  const [showDone, setShowDone] = useState(scope.kind !== 'board');
  const [showLegend, setShowLegend] = useState(true);
  const [search, setSearch] = useState('');
  const [missed, setMissed] = useState(false);
  const query = useQuery(dependencyGraphQuery(projectId, scope, showDone));
  const graph = query.data;
  const layout = useMemo(
    () =>
      layoutGraph(
        (graph?.nodes ?? []).map((node) => node.key),
        graph?.edges ?? [],
      ),
    [graph],
  );
  const {
    size: stageSize,
    view,
    fit,
    zoomCentered,
    actualSize,
    focusNode,
    onKeyDown,
    stageProps,
  } = useGraphView(layout);

  function choose(index: number) {
    setChosen(index);
    setShowDone(scopes[index]?.scope.kind !== 'board');
  }

  function find() {
    const key = graph ? findNode(graph.nodes, search) : null;
    setMissed(key === null || !focusNode(key));
  }

  const current = scope.kind === 'ticket' ? scope.key : undefined;
  const failed =
    query.status === 'error' ? problemMessage(query.error, {}, 'Could not load the graph.') : null;

  return (
    <Dialog
      labelledBy={titleId}
      onEscape={onClose}
      onSubmit={(event) => {
        event.preventDefault();
        find();
      }}
      size="lg"
      className="panel db-modal diagram-viewer dep-graph-dialog"
    >
      <header className="dep-graph-head">
        <div className="dep-graph-heading">
          <div className="dep-graph-name">
            <span className="dep-graph-logo" aria-hidden="true">
              <Icon size={18}>
                <rect x="3" y="3" width="6" height="6" rx="1" />
                <rect x="15" y="9" width="6" height="6" rx="1" />
                <rect x="3" y="15" width="6" height="6" rx="1" />
                <path d="M9 6h3a2 2 0 0 1 2 2v2" />
                <path d="M9 18h3a2 2 0 0 0 2-2v-2" />
              </Icon>
            </span>
            <h2 id={titleId}>Dependencies</h2>
          </div>
          {graph && <Chips graph={graph} />}
        </div>
        <div className="graph-tools">
          {scopes.length > 1 && (
            <div className="segmented" role="group" aria-label="Scope">
              {scopes.map((each, index) => (
                <button
                  key={scopeKey(each.scope)}
                  type="button"
                  className={index === chosen ? 'on' : undefined}
                  aria-pressed={index === chosen}
                  onClick={() => {
                    choose(index);
                  }}
                >
                  {each.label}
                </button>
              ))}
            </div>
          )}
          <label className="dep-graph-switch">
            <input
              type="checkbox"
              role="switch"
              checked={showDone}
              onChange={(event) => {
                setShowDone(event.target.checked);
              }}
            />
            <span className="dep-graph-switch-track" aria-hidden="true" />
            Finished
          </label>
          <input
            className="graph-search"
            maxLength={SEARCH_MAX}
            type="search"
            aria-label="Find a ticket"
            placeholder="Find a ticket"
            value={search}
            onChange={(event) => {
              setSearch(event.target.value);
              setMissed(false);
            }}
          />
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
          <IconButton
            icon="refresh"
            label="Reload"
            variant="ghost"
            onClick={() => {
              void query.refetch();
            }}
          />
          <IconButton icon="close" label="Close" variant="ghost" onClick={onClose} />
        </div>
      </header>
      {showLegend && <Legend />}
      {missed && (
        <p className="muted graph-state" role="status">
          {NOT_FOUND}
        </p>
      )}
      {graph && graph.cycleEdges.length > 0 && (
        <p className="banner graph-state" role="alert">
          {cycleText(graph)}
        </p>
      )}
      {(query.status === 'pending' || query.isPlaceholderData) && (
        <p className="muted graph-state">Loading the graph...</p>
      )}
      {failed !== null && (
        <p className="banner graph-state" role="alert">
          {failed}
        </p>
      )}
      {graph?.nodes.length === 0 && !query.isPlaceholderData && (
        <p className="muted graph-state">{EMPTY_GRAPH}</p>
      )}
      <div
        tabIndex={0}
        className="diagram-viewer-stage graph-stage"
        aria-label="Move and zoom the graph"
        onKeyDown={onKeyDown}
        {...stageProps}
      >
        {graph && graph.nodes.length > 0 && (
          <TicketGraph
            graph={graph}
            layout={layout}
            view={view}
            stage={stageSize}
            current={current}
            onOpen={onOpenTicket}
          />
        )}
      </div>
    </Dialog>
  );
}
