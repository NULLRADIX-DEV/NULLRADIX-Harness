import {
  memo,
  useMemo,
  useState,
  type FocusEvent,
  type KeyboardEvent,
  type MouseEvent,
  type ReactNode,
} from 'react';
import type { Size, View } from '../markdown/diagramView';
import { NODE_HEIGHT, NODE_WIDTH, type GraphLayout, type NodeBox } from './layout';
import {
  DETAIL_NODES,
  DETAIL_SCALE,
  covers,
  cullRect,
  edgeGroups,
  neighboursOf,
  nodesIn,
  type DrawnEdge,
  type Rect,
} from './view';
import './graph.css';

const REDRAW_ZOOM = 1.5;

export interface GraphNodeBase {
  key: string;
}

// How a graph draws its nodes; the caller keeps one object per data, as the layers memoize on it.
export interface NodeLook<N extends GraphNodeBase> {
  // sets data-status, which the styles read for a color
  status: (node: N) => string;
  // marks of the node that do not depend on the pointer
  className: (node: N) => string;
  label: (node: N) => string;
  title: (node: N) => string;
  // what a node shows on top of its box once zoomed in
  content: (node: N) => ReactNode;
}

interface Marks {
  hovered: string | null;
  neighbours: ReadonlySet<string>;
}

const NO_MARKS: Marks = { hovered: null, neighbours: new Set() };

function nodeClass<N extends GraphNodeBase>(
  node: N,
  look: NodeLook<N>,
  marks: Marks,
  base: string,
): string {
  const names = [base];
  const own = look.className(node);
  if (own) names.push(own);
  if (marks.hovered === node.key) names.push('is-hovered');
  else if (marks.hovered !== null) {
    names.push(marks.neighbours.has(node.key) ? 'is-neighbor' : 'is-dimmed');
  }
  return names.join(' ');
}

function DetailNode<N extends GraphNodeBase>({
  node,
  box,
  look,
  marks,
}: {
  node: N;
  box: NodeBox;
  look: NodeLook<N>;
  marks: Marks;
}) {
  return (
    <g
      className={nodeClass(node, look, marks, 'graph-node')}
      data-status={look.status(node)}
      data-key={node.key}
      transform={`translate(${String(box.x)} ${String(box.y)})`}
      role="button"
      tabIndex={0}
      aria-label={look.label(node)}
    >
      <title>{look.title(node)}</title>
      <rect className="graph-box" width={NODE_WIDTH} height={NODE_HEIGHT} rx={8} />
      {look.content(node)}
    </g>
  );
}

// Far out the nodes of one look merge into one path: a few elements however large the graph.
function BoxLayerOf<N extends GraphNodeBase>({
  nodes,
  layout,
  look,
  marks,
}: {
  nodes: readonly N[];
  layout: GraphLayout;
  look: NodeLook<N>;
  marks: Marks;
}) {
  const groups = new Map<string, { status: string; className: string; boxes: string[] }>();
  for (const node of nodes) {
    const box = layout.nodes.get(node.key);
    if (!box) continue;
    const className = nodeClass(node, look, marks, 'graph-dot');
    const status = look.status(node);
    const id = `${status} ${className}`;
    const group = groups.get(id) ?? { status, className, boxes: [] };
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
          data-status={group.status}
          d={group.boxes.join(' ')}
        />
      ))}
    </>
  );
}

const BoxLayer = memo(BoxLayerOf) as typeof BoxLayerOf;

function NodeLayerOf<N extends GraphNodeBase>({
  nodes,
  layout,
  detail,
  look,
  marks,
}: {
  nodes: readonly N[];
  layout: GraphLayout;
  detail: boolean;
  look: NodeLook<N>;
  marks: Marks;
}) {
  // far out the boxes carry no text; zoom or the graph search reach a node
  if (!detail) {
    return <BoxLayer nodes={nodes} layout={layout} look={look} marks={NO_MARKS} />;
  }
  return (
    <>
      {nodes.map((node) => {
        const box = layout.nodes.get(node.key);
        return box && <DetailNode key={node.key} node={node} box={box} look={look} marks={marks} />;
      })}
    </>
  );
}

const NodeLayer = memo(NodeLayerOf) as typeof NodeLayerOf;

function keyOf(target: EventTarget): string | null {
  return target instanceof Element
    ? (target.closest('[data-key]')?.getAttribute('data-key') ?? null)
    : null;
}

// A graph as SVG: only what is near the screen is drawn, far out without text.
export function GraphCanvas<N extends GraphNodeBase>({
  nodes,
  edges,
  layout,
  view,
  stage,
  look,
  label,
  className,
  onOpen,
}: {
  nodes: readonly N[];
  edges: readonly DrawnEdge[];
  layout: GraphLayout;
  view: View;
  stage: Size;
  look: NodeLook<N>;
  label: string;
  className?: string;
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
  const ids = useMemo(() => nodes.map((node) => node.key), [nodes]);
  const visible = useMemo(() => {
    const keys = new Set(nodesIn(layout, ids, drawn.rect));
    return nodes.filter((node) => keys.has(node.key));
  }, [layout, ids, drawn.rect, nodes]);
  const detail = close && visible.length <= DETAIL_NODES;
  const groups = useMemo(
    () => edgeGroups(edges, layout, drawn.rect, hovered),
    [edges, layout, drawn.rect, hovered],
  );
  const marks = useMemo<Marks>(
    () => ({ hovered, neighbours: neighboursOf(hovered, edges) }),
    [hovered, edges],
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

  const names = ['graph'];
  if (className) names.push(className);
  if (hovered) names.push('has-hover');
  return (
    <svg
      className={names.join(' ')}
      width={stage.w}
      height={stage.h}
      role="group"
      aria-label={label}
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
              className={group.className.replace('graph-edge', 'graph-arrow')}
              d={group.heads}
            />
          </g>
        ))}
        <NodeLayer nodes={visible} layout={layout} detail={detail} look={look} marks={marks} />
      </g>
    </svg>
  );
}
