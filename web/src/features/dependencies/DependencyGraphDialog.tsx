import { useQuery } from '@tanstack/react-query';
import { useEffect, useId, useMemo, useRef, useState, type ReactNode } from 'react';
import { problemMessage } from '../../shared/api/problemMessage';
import { Dialog } from '../../shared/ui/Dialog';
import { COLUMN_LABELS } from '../tickets/labels';
import type { Column } from '../tickets/queries';
import { GraphCanvas } from './GraphCanvas';
import { NODE_HEIGHT, NODE_WIDTH, layoutGraph } from './graphLayout';
import { ZOOM_STEP, type ScaleLimits } from '../markdown/diagramView';
import { usePanZoom } from '../markdown/usePanZoom';
import { findNode } from './graphView';
import { SEARCH_MAX } from './picker';
import {
  dependencyGraphQuery,
  scopeKey,
  type DependencyGraph,
  type GraphScopeOption,
} from './queries';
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
// 2000 tickets in one chain fit at about 0.2 %; past 200 % a node only grows.
const GRAPH_LIMITS: ScaleLimits = { min: 0.001, max: 2 };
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
    <div className="dep-graph-chips">
      <span className="dep-graph-chip">
        {graph.nodes.length === 1 ? '1 ticket' : `${String(graph.nodes.length)} tickets`}
      </span>
      {graph.criticalPath.length > 0 && (
        <span className="dep-graph-chip is-critical">
          <span className="dep-graph-chip-line" aria-hidden="true" />
          Critical path: {graph.criticalPath.length} open
        </span>
      )}
      {graph.hiddenWithoutEdges > 0 && (
        <span className="dep-graph-chip is-quiet" title="Tickets without dependencies are left out">
          {graph.hiddenWithoutEdges} without dependencies hidden
        </span>
      )}
      {graph.hiddenDone > 0 && (
        <span className="dep-graph-chip is-quiet">{graph.hiddenDone} finished hidden</span>
      )}
    </div>
  );
}

function Legend() {
  return (
    <div className="dep-graph-legend" role="group" aria-label="Legend">
      <ul aria-label="Status">
        <li className="dep-graph-legend-title" aria-hidden="true">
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
        <li className="dep-graph-legend-title" aria-hidden="true">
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
  // a found node waits here until it is drawn at full size
  const pendingFocus = useRef<string | null>(null);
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
  const size = useMemo(
    () => ({ w: Math.max(1, layout.width), h: Math.max(1, layout.height) }),
    [layout.width, layout.height],
  );
  const {
    size: stageSize,
    view,
    fit,
    zoomCentered,
    actualSize,
    focusPoint,
    onKeyDown,
    stageProps,
  } = usePanZoom(size, { limits: GRAPH_LIMITS, keepPress: '[data-key]' });
  const stage = stageProps.ref;

  useEffect(() => {
    const key = pendingFocus.current;
    if (key === null) return;
    const node = stage.current?.querySelector<SVGGElement>(`g[data-key="${CSS.escape(key)}"]`);
    if (!node) return;
    node.focus();
    pendingFocus.current = null;
  });

  function choose(index: number) {
    setChosen(index);
    setShowDone(scopes[index]?.scope.kind !== 'board');
  }

  function find() {
    const key = graph ? findNode(graph.nodes, search) : null;
    const box = key === null ? undefined : layout.nodes.get(key);
    setMissed(box === undefined);
    if (key === null || !box) return;
    focusPoint({ x: box.x + NODE_WIDTH / 2, y: box.y + NODE_HEIGHT / 2 });
    pendingFocus.current = key;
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
        <div className="dep-graph-tools">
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
            className="dep-graph-search"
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
          <div className="dep-graph-zoom" role="group" aria-label="Zoom">
            <button
              type="button"
              className="icon-btn"
              aria-label="Zoom out"
              title="Zoom out"
              onClick={() => {
                zoomCentered(1 / ZOOM_STEP);
              }}
            >
              <Icon>
                <path d="M5 12h14" />
              </Icon>
            </button>
            <button
              type="button"
              className="dep-graph-zoom-value"
              aria-label="Zoom to 100 %"
              title="Zoom to 100 %"
              onClick={actualSize}
            >
              {Math.round(view.scale * 100)} %
            </button>
            <button
              type="button"
              className="icon-btn"
              aria-label="Zoom in"
              title="Zoom in"
              onClick={() => {
                zoomCentered(ZOOM_STEP);
              }}
            >
              <Icon>
                <path d="M12 5v14" />
                <path d="M5 12h14" />
              </Icon>
            </button>
            <button type="button" className="icon-btn" aria-label="Fit" title="Fit" onClick={fit}>
              <Icon>
                <path d="M8 3H5a2 2 0 0 0-2 2v3" />
                <path d="M21 8V5a2 2 0 0 0-2-2h-3" />
                <path d="M3 16v3a2 2 0 0 0 2 2h3" />
                <path d="M16 21h3a2 2 0 0 0 2-2v-3" />
              </Icon>
            </button>
          </div>
          <button
            type="button"
            className={showLegend ? 'icon-btn on' : 'icon-btn'}
            aria-pressed={showLegend}
            aria-label="Legend"
            title="Legend"
            onClick={() => {
              setShowLegend((shown) => !shown);
            }}
          >
            <Icon size={18}>
              <path d="M10 6h10" />
              <path d="M10 12h10" />
              <path d="M10 18h10" />
              <path d="M4 6h1M4 12h1M4 18h1" />
            </Icon>
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Reload"
            title="Reload"
            onClick={() => {
              void query.refetch();
            }}
          >
            <Icon size={18}>
              <path d="M21 12a9 9 0 1 1-2.6-6.4" />
              <path d="M21 3v6h-6" />
            </Icon>
          </button>
          <button
            type="button"
            className="icon-btn"
            aria-label="Close"
            title="Close"
            onClick={onClose}
          >
            <Icon size={18}>
              <path d="M18 6 6 18" />
              <path d="M6 6l12 12" />
            </Icon>
          </button>
        </div>
      </header>
      {showLegend && <Legend />}
      {missed && (
        <p className="muted dep-graph-state" role="status">
          {NOT_FOUND}
        </p>
      )}
      {graph && graph.cycleEdges.length > 0 && (
        <p className="banner dep-graph-state" role="alert">
          {cycleText(graph)}
        </p>
      )}
      {(query.status === 'pending' || query.isPlaceholderData) && (
        <p className="muted dep-graph-state">Loading the graph...</p>
      )}
      {failed !== null && (
        <p className="banner dep-graph-state" role="alert">
          {failed}
        </p>
      )}
      {graph?.nodes.length === 0 && !query.isPlaceholderData && (
        <p className="muted dep-graph-state">{EMPTY_GRAPH}</p>
      )}
      <div
        tabIndex={0}
        className="diagram-viewer-stage dep-graph-stage"
        aria-label="Move and zoom the graph"
        onKeyDown={onKeyDown}
        {...stageProps}
      >
        {graph && graph.nodes.length > 0 && (
          <GraphCanvas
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
