import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  type KeyboardEvent,
  type PointerEvent,
} from 'react';
import { ZOOM_STEP, centerOn, fitView, zoomAt, type Size, type View } from './graphView';

const PAN_STEP = 48;

function measure(node: HTMLElement | null): Size {
  return node ? { w: node.clientWidth, h: node.clientHeight } : { w: 0, h: 0 };
}

// Pan by dragging free space, zoom by wheel, buttons and keys; a new graph size fits anew.
export function usePanZoom(graph: Size) {
  const stage = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<Size>({ w: 0, h: 0 });
  const [view, setView] = useState<View>({ x: 0, y: 0, scale: 1 });
  const drag = useRef<{ id: number; x: number; y: number } | null>(null);
  const fitted = fitView(graph, size);
  const minScale = fitted.scale;
  const measured = size.w > 0 && size.h > 0;

  useLayoutEffect(() => {
    const update = () => {
      setSize(measure(stage.current));
    };
    update();
    window.addEventListener('resize', update);
    return () => {
      window.removeEventListener('resize', update);
    };
  }, []);

  // only a new graph size or the first measure fits; new data of the same size keeps the view
  useEffect(() => {
    if (measured) setView(fitView({ w: graph.w, h: graph.h }, measure(stage.current)));
  }, [graph.w, graph.h, measured]);

  const zoomBy = useCallback(
    (factor: number, point?: { x: number; y: number }) => {
      setView((current) =>
        zoomAt(current, factor, point ?? { x: size.w / 2, y: size.h / 2 }, minScale),
      );
    },
    [size.w, size.h, minScale],
  );

  // only a listener marked not passive may cancel the page scroll
  useEffect(() => {
    const node = stage.current;
    if (!node) return;
    const onWheel = (event: WheelEvent) => {
      event.preventDefault();
      const box = node.getBoundingClientRect();
      zoomBy(event.deltaY < 0 ? ZOOM_STEP : 1 / ZOOM_STEP, {
        x: event.clientX - box.left,
        y: event.clientY - box.top,
      });
    };
    node.addEventListener('wheel', onWheel, { passive: false });
    return () => {
      node.removeEventListener('wheel', onWheel);
    };
  }, [zoomBy]);

  const fit = useCallback(() => {
    setView(fitView(graph, size));
  }, [graph, size]);

  const actualSize = useCallback(() => {
    zoomBy(1 / view.scale);
  }, [zoomBy, view.scale]);

  const focusPoint = useCallback(
    (point: { x: number; y: number }) => {
      setView(centerOn(point, size, 1));
    },
    [size],
  );

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (event.target !== event.currentTarget) return;
    const moves: Record<string, [number, number]> = {
      ArrowLeft: [PAN_STEP, 0],
      ArrowRight: [-PAN_STEP, 0],
      ArrowUp: [0, PAN_STEP],
      ArrowDown: [0, -PAN_STEP],
    };
    const move = moves[event.key];
    if (move) {
      setView((current) => ({ ...current, x: current.x + move[0], y: current.y + move[1] }));
    } else if (event.key === '+' || event.key === '=') zoomBy(ZOOM_STEP);
    else if (event.key === '-') zoomBy(1 / ZOOM_STEP);
    else if (event.key === '0') fit();
    else return;
    event.preventDefault();
  }

  // a press on a node stays a click on the node
  function onPointerDown(event: PointerEvent<HTMLDivElement>) {
    if (event.button !== 0 || (event.target as Element).closest('[data-key]')) return;
    drag.current = { id: event.pointerId, x: event.clientX, y: event.clientY };
    event.currentTarget.setPointerCapture(event.pointerId);
  }

  function onPointerMove(event: PointerEvent<HTMLDivElement>) {
    const start = drag.current;
    if (start?.id !== event.pointerId) return;
    const dx = event.clientX - start.x;
    const dy = event.clientY - start.y;
    drag.current = { id: start.id, x: event.clientX, y: event.clientY };
    setView((current) => ({ ...current, x: current.x + dx, y: current.y + dy }));
  }

  function onPointerUp(event: PointerEvent<HTMLDivElement>) {
    if (drag.current?.id === event.pointerId) drag.current = null;
  }

  return {
    stage,
    size,
    view,
    fit,
    zoomBy,
    actualSize,
    focusPoint,
    stageProps: {
      onKeyDown,
      onPointerDown,
      onPointerMove,
      onPointerUp,
      onPointerCancel: onPointerUp,
    },
  };
}
