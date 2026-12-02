import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from 'react';
import {
  DIAGRAM_LIMITS,
  ZOOM_STEP,
  centerView,
  fitView,
  viewOn,
  wheelFactor,
  zoomAt,
  type ScaleLimits,
  type Size,
  type View,
} from './diagramView';

export interface PanZoomOptions {
  limits?: ScaleLimits;
  // A press inside an element matching this stays a click on it and never drags.
  keepPress?: string;
}

// Zoom and pan of a stage: fitted at start and on resize, wheel around the pointer, + - 0, drag.
export function usePanZoom(content: Size, options: PanZoomOptions = {}) {
  const { limits = DIAGRAM_LIMITS, keepPress } = options;
  const stage = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; y: number } | null>(null);
  const [view, setView] = useState<View>({ scale: 1, x: 0, y: 0 });
  const [size, setSize] = useState<Size>({ w: 0, h: 0 });

  const box = useCallback(() => {
    // layout size: an ancestor transform (dialog enter) must not skew the fit
    const node = stage.current;
    const rect = node?.getBoundingClientRect();
    const w = node?.offsetWidth ?? 0;
    const h = node?.offsetHeight ?? 0;
    return { w: w > 0 ? w : (rect?.width ?? 0), h: h > 0 ? h : (rect?.height ?? 0) };
  }, []);
  const fit = useCallback(() => {
    setView(fitView(content, box(), undefined, limits));
  }, [content, box, limits]);

  // lines above the stage come and go; the size follows every change of the stage box
  useEffect(() => {
    const node = stage.current;
    if (!node) return;
    const observer = new ResizeObserver(() => {
      setSize(box());
    });
    observer.observe(node);
    return () => {
      observer.disconnect();
    };
  }, [box]);

  const zoomCentered = (factor: number) => {
    const b = box();
    setView((v) => zoomAt(v, factor, { x: b.w / 2, y: b.h / 2 }, limits));
  };

  const actualSize = () => {
    setView(centerView(content, box(), 1, limits));
  };

  // the point of the content in the middle of the stage at 100 %
  const focusPoint = (point: { x: number; y: number }) => {
    setView(viewOn(point, box(), 1));
  };

  // fitted before the first paint; no 1:1 frame flashes
  useLayoutEffect(() => {
    // eslint-disable-next-line react-hooks/set-state-in-effect -- measured before paint
    fit();
  }, [fit]);

  useEffect(() => {
    window.addEventListener('resize', fit);
    return () => {
      window.removeEventListener('resize', fit);
    };
  }, [fit]);

  // a listener of its own: React wheel handlers are passive and cannot stop the page zoom
  useEffect(() => {
    const node = stage.current;
    if (!node) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const rect = node.getBoundingClientRect();
      const factor = wheelFactor(event.deltaY, event.deltaMode);
      setView((v) =>
        zoomAt(v, factor, { x: event.clientX - rect.left, y: event.clientY - rect.top }, limits),
      );
    };
    node.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      node.removeEventListener('wheel', onWheel);
    };
  }, [limits]);

  // handled keys stay here and never reach the ticket panel
  const onKeyDown = (event: KeyboardEvent<HTMLElement>) => {
    if (event.key === '+' || event.key === '=') zoomCentered(ZOOM_STEP);
    else if (event.key === '-') zoomCentered(1 / ZOOM_STEP);
    else if (event.key === '0') fit();
    else return;
    event.preventDefault();
    event.stopPropagation();
  };

  const endDrag = () => {
    drag.current = null;
  };

  const stageProps = {
    ref: stage,
    onPointerDown: (event: PointerEvent<HTMLDivElement>) => {
      if (keepPress && event.target instanceof Element && event.target.closest(keepPress)) return;
      drag.current = { x: event.clientX, y: event.clientY };
      event.currentTarget.setPointerCapture(event.pointerId);
    },
    onPointerMove: (event: PointerEvent<HTMLDivElement>) => {
      const start = drag.current;
      if (!start) return;
      const dx = event.clientX - start.x;
      const dy = event.clientY - start.y;
      drag.current = { x: event.clientX, y: event.clientY };
      setView((v) => ({ ...v, x: v.x + dx, y: v.y + dy }));
    },
    onPointerUp: endDrag,
    onPointerCancel: endDrag,
    onLostPointerCapture: endDrag,
  };

  return { view, size, fit, zoomCentered, actualSize, focusPoint, onKeyDown, stageProps };
}
