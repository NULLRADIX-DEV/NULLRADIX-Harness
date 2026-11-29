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

export const MIN_SCALE = 0.1;
export const MAX_SCALE = 8;
// Room to the stage edge when fitting, in pixels.
export const FIT_PADDING = 24;
// One step of a button or key.
export const ZOOM_STEP = 1.25;

export function clampScale(scale: number): number {
  if (!Number.isFinite(scale)) return 1;
  return Math.min(MAX_SCALE, Math.max(MIN_SCALE, scale));
}

export function centerView(content: Size, box: Size, scale: number): View {
  const s = clampScale(scale);
  return { scale: s, x: (box.w - content.w * s) / 2, y: (box.h - content.h * s) / 2 };
}

// Fully visible and centred; small diagrams grow up to MAX_SCALE.
export function fitView(content: Size, box: Size, padding = FIT_PADDING): View {
  const w = Math.max(1, box.w - 2 * padding);
  const h = Math.max(1, box.h - 2 * padding);
  return centerView(content, box, Math.min(w / Math.max(1, content.w), h / Math.max(1, content.h)));
}

// Zooms around a stage point; what lies under the point stays there.
export function zoomAt(view: View, factor: number, point: { x: number; y: number }): View {
  const scale = clampScale(view.scale * factor);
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
