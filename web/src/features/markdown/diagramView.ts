// A view is the scale and the stage position of the diagram's top left corner, in pixels.
export interface View {
  scale: number;
  x: number;
  y: number;
}

export interface Size {
  w: number;
  h: number;
}

// The smallest and largest scale a view may take.
export interface ScaleLimits {
  min: number;
  max: number;
}

export const DIAGRAM_LIMITS: ScaleLimits = { min: 0.1, max: 8 };
// Room to the stage edge when fitting, in pixels.
const FIT_PADDING = 24;
// One step of a button or key.
export const ZOOM_STEP = 1.25;

function clampScale(scale: number, limits: ScaleLimits): number {
  if (!Number.isFinite(scale)) return 1;
  return Math.min(limits.max, Math.max(limits.min, scale));
}

export function centerView(content: Size, box: Size, scale: number, limits = DIAGRAM_LIMITS): View {
  const s = clampScale(scale, limits);
  return { scale: s, x: (box.w - content.w * s) / 2, y: (box.h - content.h * s) / 2 };
}

// Fully visible and centred; small diagrams grow up to the largest scale.
export function fitView(
  content: Size,
  box: Size,
  padding = FIT_PADDING,
  limits = DIAGRAM_LIMITS,
): View {
  const w = Math.max(1, box.w - 2 * padding);
  const h = Math.max(1, box.h - 2 * padding);
  const scale = Math.min(w / Math.max(1, content.w), h / Math.max(1, content.h));
  return centerView(content, box, scale, limits);
}

// Zooms around a stage point; what lies under the point stays there.
export function zoomAt(
  view: View,
  factor: number,
  point: { x: number; y: number },
  limits = DIAGRAM_LIMITS,
): View {
  const scale = clampScale(view.scale * factor, limits);
  const ratio = scale / view.scale;
  return {
    scale,
    x: point.x - (point.x - view.x) * ratio,
    y: point.y - (point.y - view.y) * ratio,
  };
}

// One wheel notch of 100 px is 15 %; lines and pages count as pixels first.
export function wheelFactor(deltaY: number, deltaMode = 0): number {
  const px = deltaMode === 1 ? deltaY * (100 / 3) : deltaMode === 2 ? deltaY * 100 : deltaY;
  return 1.15 ** (-px / 100);
}

// Puts a content point in the middle of the stage at `scale`.
export function viewOn(point: { x: number; y: number }, box: Size, scale: number): View {
  return { scale, x: box.w / 2 - point.x * scale, y: box.h / 2 - point.y * scale };
}
