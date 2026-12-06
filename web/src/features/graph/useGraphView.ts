import { useEffect, useMemo, useRef } from 'react';
import type { ScaleLimits } from '../markdown/diagramView';
import { usePanZoom } from '../markdown/usePanZoom';
import { NODE_HEIGHT, NODE_WIDTH, type GraphLayout } from './layout';

// 2000 nodes in one chain fit at about 0.2 %; past 200 % a node only grows.
const GRAPH_LIMITS: ScaleLimits = { min: 0.001, max: 2 };

// Pan and zoom of a laid out graph, and a way to bring one node to the middle and focus it.
export function useGraphView(layout: GraphLayout) {
  const size = useMemo(
    () => ({ w: Math.max(1, layout.width), h: Math.max(1, layout.height) }),
    [layout.width, layout.height],
  );
  const pan = usePanZoom(size, { limits: GRAPH_LIMITS, keepPress: '[data-key]' });
  const stage = pan.stageProps.ref;
  // a found node waits here until it is drawn at full size
  const pendingFocus = useRef<string | null>(null);
  const { focusPoint } = pan;

  useEffect(() => {
    const key = pendingFocus.current;
    if (key === null) return;
    const node = stage.current?.querySelector<SVGGElement>(`g[data-key="${CSS.escape(key)}"]`);
    if (!node) return;
    node.focus();
    pendingFocus.current = null;
  });

  // false when the graph does not hold the node
  function focusNode(key: string): boolean {
    const box = layout.nodes.get(key);
    if (!box) return false;
    focusPoint({ x: box.x + NODE_WIDTH / 2, y: box.y + NODE_HEIGHT / 2 });
    pendingFocus.current = key;
    return true;
  }

  return { ...pan, focusNode };
}
