import { useMemo, useState } from 'react';
import { IconButton } from '../../shared/ui/IconButton';
import { GraphCanvas, type NodeLook } from '../graph/GraphCanvas';
import { GraphSearch } from '../graph/GraphSearch';
import { GraphZoom } from '../graph/GraphZoom';
import { NODE_HEIGHT, NODE_INSET, layoutGraph } from '../graph/layout';
import { useGraphView } from '../graph/useGraphView';
import { siteRef } from './deps';
import { count } from './parts';
import type { CodeDeps } from './queries';
import {
  SYMBOL_SEARCH_MAX,
  findSymbol,
  shortName,
  symbolGraph,
  type SymbolNode,
} from './symbolGraph';

export const BEHIND_BY_NAME = 'behind a by-name step';
// the folder map may stand beside it with a legend of its own
const LEGEND = 'Legend of the references';
export const NO_SYMBOL = 'No symbol in the graph matches.';

function place(node: SymbolNode): string {
  return `${node.site.kind} at ${siteRef(node.site)}`;
}

const LOOK: NodeLook<SymbolNode> = {
  status: () => 'symbol',
  className: (node) => (node.asked ? 'cm-asked' : node.proven ? '' : 'cm-unproven'),
  label: (node) =>
    `${node.site.qualifiedName}, ${place(node)}${node.proven ? '' : `, ${BEHIND_BY_NAME}`}`,
  title: (node) =>
    `${node.site.qualifiedName}\n${place(node)}${node.proven ? '' : `\nNot proven: ${BEHIND_BY_NAME}`}`,
  content: (node) => (
    <>
      <rect className="cm-graph-stripe" width={4} height={NODE_HEIGHT - 16} y={8} rx={2} />
      <text className="cm-graph-path" x={NODE_INSET} y={28}>
        {shortName(node.site.qualifiedName)}
      </text>
      <text className="cm-graph-meta" x={NODE_INSET} y={49}>
        {`${node.site.kind} ${shortName(siteRef(node.site))}`}
      </text>
    </>
  ),
};

function Legend() {
  return (
    <div className="graph-legend" role="group" aria-label={LEGEND}>
      <ul aria-label="Edges">
        <li className="graph-legend-title" aria-hidden="true">
          Edges
        </li>
        <li className="legend-upstream" title="While pointing at a symbol">
          Dependency
        </li>
        <li className="legend-downstream" title="While pointing at a symbol">
          Dependent
        </li>
        <li className="legend-by-name" title="Found by its name alone; not proven">
          Matched by name only
        </li>
        <li className="legend-cycle" title="A reference that leads back to a symbol on the way">
          Closes a cycle
        </li>
      </ul>
      <ul aria-label="Symbols">
        <li className="graph-legend-title" aria-hidden="true">
          Symbols
        </li>
        <li className="legend-asked">Asked symbol</li>
        <li className="legend-unproven" title="An earlier step was matched by name only">
          Behind a by-name step
        </li>
      </ul>
    </div>
  );
}

// The asked symbol with its users and what it uses, drawn like the folder map.
export function SymbolGraphView({
  found,
  onSelect,
}: {
  found: CodeDeps;
  onSelect: (ref: string, id: number) => void;
}) {
  const [showLegend, setShowLegend] = useState(true);
  const [missed, setMissed] = useState(false);
  const graph = useMemo(() => symbolGraph(found), [found]);
  const layout = useMemo(
    () =>
      layoutGraph(
        graph.nodes.map((node) => node.key),
        graph.layoutEdges,
      ),
    [graph],
  );
  const { size, view, fit, zoomCentered, actualSize, focusNode, onKeyDown, stageProps } =
    useGraphView(layout);
  const byKey = useMemo(() => new Map(graph.nodes.map((node) => [node.key, node])), [graph]);

  return (
    <div className="cm-graph cm-symbol-graph">
      <div className="cm-graph-head">
        <div className="graph-chips">
          <span className="graph-chip">{count(graph.nodes.length, 'symbol')}</span>
          <span className="graph-chip">{count(graph.edges.length, 'link')}</span>
          {graph.outside > 0 && (
            <span
              className="graph-chip is-quiet"
              title="External, name-only and unresolved references lead to no symbol; the list shows them"
            >
              {count(graph.outside, 'reference')} without a symbol
            </span>
          )}
        </div>
        <div className="graph-tools">
          <GraphSearch
            label="Find a symbol"
            maxLength={SYMBOL_SEARCH_MAX}
            find={(query) => findSymbol(graph.nodes, query)}
            focusNode={focusNode}
            onMissed={setMissed}
          />
          <GraphZoom view={view} zoomCentered={zoomCentered} actualSize={actualSize} fit={fit} />
          <IconButton
            icon="legend"
            label={LEGEND}
            variant="ghost"
            className={showLegend ? 'on' : ''}
            aria-pressed={showLegend}
            onClick={() => {
              setShowLegend((shown) => !shown);
            }}
          />
        </div>
      </div>
      {showLegend && <Legend />}
      {missed && (
        <p className="muted graph-state" role="status">
          {NO_SYMBOL}
        </p>
      )}
      <div
        tabIndex={0}
        className="diagram-viewer-stage graph-stage"
        aria-label="Move and zoom the reference graph"
        onKeyDown={onKeyDown}
        {...stageProps}
      >
        <GraphCanvas
          nodes={graph.nodes}
          edges={graph.edges}
          layout={layout}
          view={view}
          stage={size}
          look={LOOK}
          label="Reference graph"
          onOpen={(key) => {
            const node = byKey.get(key);
            if (node === undefined) return;
            // the asked symbol is open already; its box comes to the middle
            if (node.asked) focusNode(key);
            else onSelect(siteRef(node.site), node.site.id);
          }}
        />
      </div>
    </div>
  );
}
