import {
  memo,
  useMemo,
  useState,
  type FocusEvent,
  type KeyboardEvent,
  type MouseEvent,
} from 'react';
import { COLUMN_LABELS } from '../tickets/labels';
import { NODE_HEIGHT, NODE_WIDTH, type GraphLayout, type NodeBox } from './graphLayout';
import {
  DETAIL_NODES,
  DETAIL_SCALE,
  covers,
  criticalPairs,
  cullRect,
  edgeGroups,
  neighboursOf,
  nodesIn,
  type DrawnEdge,
  type Rect,
} from './graphView';
import type { Size, View } from '../markdown/diagramView';
import type { DependencyGraph, GraphNode } from './queries';

const TITLE_CHARS = 26;
const REDRAW_ZOOM = 1.5;
const INSET = 16;
const BAR = { y: NODE_HEIGHT - 10, width: NODE_WIDTH - 2 * INSET, height: 3 };

function short(text: string): string {
  return text.length > TITLE_CHARS ? `${text.slice(0, TITLE_CHARS - 1)}...` : text;
}

function stepsLabel(node: GraphNode): string {
  return node.stepsTotal > 0
    ? `${String(node.stepsDone)} of ${String(node.stepsTotal)} steps done`
    : '';
}

export function nodeLabel(node: GraphNode, critical: boolean): string {
  const parts = [`${node.key} ${node.title}`, COLUMN_LABELS[node.column]];
  if (critical) parts.push('critical path');
  const steps = stepsLabel(node);
  if (steps) parts.push(steps);
  if (node.external) parts.push(`board ${node.boardName}`);
  return parts.join(', ');
}

function StepsBar({ done, total }: { done: number; total: number }) {
  if (total <= 0) return null;
  const fill = Math.round((BAR.width * Math.min(done, total)) / total);
  return (
    <g className={done >= total ? 'dep-graph-steps is-complete' : 'dep-graph-steps'}>
      <text className="dep-graph-steps-text" x={NODE_WIDTH - INSET} y={25} textAnchor="end">
        {`${String(done)}/${String(total)}`}
      </text>
      <rect
        className="dep-graph-steps-track"
        x={INSET}
        y={BAR.y}
        width={BAR.width}
        height={BAR.height}
        rx={BAR.height / 2}
      />
      <rect
        className="dep-graph-steps-fill"
        x={INSET}
        y={BAR.y}
        width={fill}
        height={BAR.height}
        rx={BAR.height / 2}
      />
    </g>
  );
}

interface Marks {
  critical: ReadonlySet<string>;
  current: string | undefined;
  hovered: string | null;
  neighbours: ReadonlySet<string>;
}

function nodeClass(node: GraphNode, marks: Marks, base: string): string {
  const names = [base];
  if (marks.critical.has(node.key)) names.push('is-critical');
  if (node.external) names.push('is-external');
  if (node.key === marks.current) names.push('is-current');
  if (marks.hovered === node.key) names.push('is-hovered');
  else if (marks.hovered !== null) {
    names.push(marks.neighbours.has(node.key) ? 'is-neighbor' : 'is-dimmed');
  }
  return names.join(' ');
}

function DetailNode({ node, box, marks }: { node: GraphNode; box: NodeBox; marks: Marks }) {
  const where = ` - board ${node.boardName}`;
  const steps = stepsLabel(node);
  return (
    <g
      className={nodeClass(node, marks, 'dep-graph-node')}
      data-status={node.column}
      data-key={node.key}
      transform={`translate(${String(box.x)} ${String(box.y)})`}
      role="button"
      tabIndex={0}
      aria-label={nodeLabel(node, marks.critical.has(node.key))}
    >
      <title>{`${node.key} ${node.title}\n${COLUMN_LABELS[node.column]}${where}${node.spec ? ` - ${node.spec}` : ''}${steps ? `\n${steps}` : ''}`}</title>
      <rect className="dep-graph-box" width={NODE_WIDTH} height={NODE_HEIGHT} rx={8} />
      <rect className="dep-graph-stripe" width={4} height={NODE_HEIGHT - 16} y={8} rx={2} />
      <text className="dep-graph-id" x={INSET} y={25}>
        {node.key}
      </text>
      <text className="dep-graph-title" x={INSET} y={46}>
        {short(node.title)}
      </text>
      <StepsBar done={node.stepsDone} total={node.stepsTotal} />
    </g>
  );
}

// Far out the nodes of one look merge into one path: a few elements however large the graph.
const BoxLayer = memo(function BoxLayer({
  nodes,
  layout,
  marks,
}: {
  nodes: readonly GraphNode[];
  layout: GraphLayout;
  marks: Marks;
}) {
  const groups = new Map<string, { column: string; className: string; boxes: string[] }>();
  for (const node of nodes) {
    const box = layout.nodes.get(node.key);
    if (!box) continue;
    const className = nodeClass(node, marks, 'dep-graph-dot');
    const id = `${node.column} ${className}`;
    const group = groups.get(id) ?? { column: node.column, className, boxes: [] };
    group.boxes.push(
      `M ${String(box.x)} ${String(box.y)} h ${String(NODE_WIDTH)} v ${String(NODE_HEIGHT)} h ${String(-NODE_WIDTH)} Z`,
    );
    groups.set(id, group);
  }
  return (
    <>
      {[...groups.entries()].map(([id, group]) => (
        <path
          key={id}
          className={group.className}
          data-status={group.column}
          d={group.boxes.join(' ')}
        />
      ))}
    </>
  );
});

const NodeLayer = memo(function NodeLayer({
  nodes,
  layout,
  detail,
  marks,
}: {
  nodes: readonly GraphNode[];
  layout: GraphLayout;
  detail: boolean;
  marks: Marks;
}) {
  // far out the boxes carry no text; zoom or the graph search reach a node
  if (!detail)
    return <BoxLayer nodes={nodes} layout={layout} marks={{ ...marks, hovered: null }} />;
  return (
    <>
      {nodes.map((node) => {
        const box = layout.nodes.get(node.key);
        return box && <DetailNode key={node.key} node={node} box={box} marks={marks} />;
      })}
    </>
  );
});

function keyOf(target: EventTarget): string | null {
  return target instanceof Element
    ? (target.closest('[data-key]')?.getAttribute('data-key') ?? null)
    : null;
}

// The graph as SVG: only what is near the screen is drawn, far out without text.
export function GraphCanvas({
  graph,
  layout,
  view,
  stage,
  current,
  onOpen,
}: {
  graph: DependencyGraph;
  layout: GraphLayout;
  view: View;
  stage: Size;
  current?: string | undefined;
  onOpen: (key: string) => void;
}) {
  const [hovered, setHovered] = useState<string | null>(null);
  const close = view.scale >= DETAIL_SCALE;
  const [drawn, setDrawn] = useState<{ rect: Rect; close: boolean; scale: number }>(() => ({
    rect: cullRect(view, stage),
    close,
    scale: view.scale,
  }));
  // a pan inside the drawn area changes only the transform; zooming in far draws less again
  if (
    drawn.close !== close ||
    view.scale > drawn.scale * REDRAW_ZOOM ||
    !covers(drawn.rect, view, stage)
  ) {
    setDrawn({ rect: cullRect(view, stage), close, scale: view.scale });
  }
  const ids = useMemo(() => graph.nodes.map((node) => node.key), [graph.nodes]);
  const edges = useMemo<DrawnEdge[]>(
    () => [
      ...graph.edges.map((edge) => ({ ...edge, kind: 'normal' as const })),
      ...graph.cycleEdges.map((edge) => ({ ...edge, kind: 'cycle' as const })),
    ],
    [graph.edges, graph.cycleEdges],
  );
  const pairs = useMemo(() => criticalPairs(graph.criticalPath), [graph.criticalPath]);
  const critical = useMemo(() => new Set(graph.criticalPath), [graph.criticalPath]);
  const visible = useMemo(() => {
    const keys = new Set(nodesIn(layout, ids, drawn.rect));
    return graph.nodes.filter((node) => keys.has(node.key));
  }, [layout, ids, drawn.rect, graph.nodes]);
  const detail = close && visible.length <= DETAIL_NODES;
  const groups = useMemo(
    () => edgeGroups(edges, layout, drawn.rect, hovered, pairs),
    [edges, layout, drawn.rect, hovered, pairs],
  );
  const marks = useMemo<Marks>(
    () => ({ critical, current, hovered, neighbours: neighboursOf(hovered, edges) }),
    [critical, current, hovered, edges],
  );

  function onClick(event: MouseEvent<SVGSVGElement>) {
    const key = keyOf(event.target);
    if (key) onOpen(key);
  }

  function onKeyDown(event: KeyboardEvent<SVGSVGElement>) {
    if (event.key !== 'Enter' && event.key !== ' ') return;
    const key = keyOf(event.target);
    if (!key) return;
    event.preventDefault();
    onOpen(key);
  }

  function leave(event: MouseEvent<SVGSVGElement> | FocusEvent<SVGSVGElement>) {
    const key = keyOf(event.target);
    setHovered((was) => (was === key ? null : was));
  }

  return (
    <svg
      className={hovered ? 'dep-graph has-hover' : 'dep-graph'}
      width={stage.w}
      height={stage.h}
      role="group"
      aria-label="Dependency graph"
      onClick={onClick}
      onKeyDown={onKeyDown}
      onMouseOver={(event) => {
        setHovered(keyOf(event.target));
      }}
      onMouseOut={leave}
      onFocus={(event) => {
        setHovered(keyOf(event.target));
      }}
      onBlur={leave}
    >
      <g transform={`translate(${String(view.x)} ${String(view.y)}) scale(${String(view.scale)})`}>
        {groups.map((group) => (
          <g key={group.className}>
            <path className={group.className} d={group.lines} />
            <path
              className={group.className.replace('dep-graph-edge', 'dep-graph-arrow')}
              d={group.heads}
            />
          </g>
        ))}
        <NodeLayer nodes={visible} layout={layout} detail={detail} marks={marks} />
      </g>
    </svg>
  );
}
