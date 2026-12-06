import { useMemo } from 'react';
import { GraphCanvas, type NodeLook } from '../graph/GraphCanvas';
import { NODE_HEIGHT, NODE_INSET, NODE_WIDTH, type GraphLayout } from '../graph/layout';
import type { DrawnEdge } from '../graph/view';
import type { Size, View } from '../markdown/diagramView';
import { COLUMN_LABELS } from '../tickets/labels';
import { criticalPairs } from './graphView';
import type { DependencyGraph, GraphNode } from './queries';

const TITLE_CHARS = 26;
const BAR = { y: NODE_HEIGHT - 10, width: NODE_WIDTH - 2 * NODE_INSET, height: 3 };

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
      <text className="dep-graph-steps-text" x={NODE_WIDTH - NODE_INSET} y={25} textAnchor="end">
        {`${String(done)}/${String(total)}`}
      </text>
      <rect
        className="dep-graph-steps-track"
        x={NODE_INSET}
        y={BAR.y}
        width={BAR.width}
        height={BAR.height}
        rx={BAR.height / 2}
      />
      <rect
        className="dep-graph-steps-fill"
        x={NODE_INSET}
        y={BAR.y}
        width={fill}
        height={BAR.height}
        rx={BAR.height / 2}
      />
    </g>
  );
}

function content(node: GraphNode) {
  return (
    <>
      <rect className="dep-graph-stripe" width={4} height={NODE_HEIGHT - 16} y={8} rx={2} />
      <text className="dep-graph-id" x={NODE_INSET} y={25}>
        {node.key}
      </text>
      <text className="dep-graph-title" x={NODE_INSET} y={46}>
        {short(node.title)}
      </text>
      <StepsBar done={node.stepsDone} total={node.stepsTotal} />
    </>
  );
}

function title(node: GraphNode): string {
  const steps = stepsLabel(node);
  return `${node.key} ${node.title}\n${COLUMN_LABELS[node.column]} - board ${node.boardName}${node.spec ? ` - ${node.spec}` : ''}${steps ? `\n${steps}` : ''}`;
}

// The ticket graph: status colored boxes with the critical path and the asked ticket marked.
export function TicketGraph({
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
  const critical = useMemo(() => new Set(graph.criticalPath), [graph.criticalPath]);
  const pairs = useMemo(() => criticalPairs(graph.criticalPath), [graph.criticalPath]);
  const edges = useMemo<DrawnEdge[]>(
    () => [
      ...graph.edges.map((edge) => ({
        ...edge,
        kind: 'normal' as const,
        ...(pairs.has(`${edge.from}>${edge.to}`) ? { look: 'is-critical' } : {}),
      })),
      ...graph.cycleEdges.map((edge) => ({ ...edge, kind: 'cycle' as const })),
    ],
    [graph.edges, graph.cycleEdges, pairs],
  );
  const look = useMemo<NodeLook<GraphNode>>(
    () => ({
      status: (node) => node.column,
      className: (node) => {
        const names: string[] = [];
        if (critical.has(node.key)) names.push('is-critical');
        if (node.external) names.push('is-external');
        if (node.key === current) names.push('is-current');
        return names.join(' ');
      },
      label: (node) => nodeLabel(node, critical.has(node.key)),
      title,
      content,
    }),
    [critical, current],
  );
  return (
    <GraphCanvas
      nodes={graph.nodes}
      edges={edges}
      layout={layout}
      view={view}
      stage={stage}
      look={look}
      label="Dependency graph"
      className="dep-graph"
      onOpen={onOpen}
    />
  );
}
