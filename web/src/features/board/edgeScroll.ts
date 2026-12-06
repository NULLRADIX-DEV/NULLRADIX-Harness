/** How close to an edge a finger must be, in pixels, before the board scrolls. */
export const EDGE_PX = 48;
/** The most pixels one frame scrolls, reached at the edge. */
export const MAX_STEP_PX = 18;

export type Axis = 'x' | 'y';

// Pixels to scroll this frame: negative near the start, positive near the end, 0 elsewhere.
export function edgeStep(position: number, start: number, end: number): number {
  const towardStart = start + EDGE_PX - position;
  const towardEnd = position - (end - EDGE_PX);
  if (towardStart <= 0 && towardEnd <= 0) return 0;
  const depth = Math.min(Math.max(towardStart, towardEnd), EDGE_PX);
  // at least one pixel, so a browser that keeps whole pixels still moves
  const step = Math.ceil((MAX_STEP_PX * depth) / EDGE_PX);
  return towardStart > towardEnd ? -step : step;
}

// Whether the element has room left in that direction (-1 toward the start, 1 toward the end).
export function canScroll(element: HTMLElement, axis: Axis, sign: -1 | 1): boolean {
  const horizontal = axis === 'x';
  const at = horizontal ? element.scrollLeft : element.scrollTop;
  if (sign < 0) return at > 0;
  const size = horizontal ? element.clientWidth : element.clientHeight;
  return at < (horizontal ? element.scrollWidth : element.scrollHeight) - size;
}

// Scrolls the element toward the edge the finger is in; tells whether it moved.
export function scrollAtEdge(
  element: HTMLElement,
  axis: Axis,
  position: number,
  start: number,
  end: number,
): boolean {
  const step = edgeStep(position, start, end);
  if (step === 0 || !canScroll(element, axis, step < 0 ? -1 : 1)) return false;
  if (axis === 'x') {
    const before = element.scrollLeft;
    element.scrollLeft = before + step;
    return element.scrollLeft !== before;
  }
  const before = element.scrollTop;
  element.scrollTop = before + step;
  return element.scrollTop !== before;
}
