import { useMemo, useState } from 'react';
import { forceLayout, layoutSignature } from './forceLayout';
import type { GraphLayout, LayoutEdge } from './layout';

interface Input {
  signature: string;
  ids: readonly string[];
  edges: readonly LayoutEdge[];
}

// The layout of a graph; it is computed again only when the nodes or the joined pairs change.
export function useForceLayout(ids: readonly string[], edges: readonly LayoutEdge[]): GraphLayout {
  const next = useMemo<Input>(
    () => ({ signature: layoutSignature(ids, edges), ids, edges }),
    [ids, edges],
  );
  const [kept, setKept] = useState(next);
  // a new array of the same graph keeps the old input, and with it the layout
  const input = kept.signature === next.signature ? kept : next;
  if (input !== kept) setKept(input);
  return useMemo(() => forceLayout(input.ids, input.edges), [input]);
}
