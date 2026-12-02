import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { Dialog } from '../../shared/ui/Dialog';
import { Button } from '../../shared/ui/Button';
import { ZOOM_STEP } from './diagramView';
import { usePanZoom } from './usePanZoom';

// A diagram filling the window: fitted, zoom by buttons, wheel and + - 0, pan by dragging.
export function DiagramViewer({
  src,
  width,
  height,
  title,
  onClose,
}: {
  src: string;
  width: number;
  height: number;
  title: string;
  onClose: () => void;
}) {
  const titleId = useId();
  const content = useMemo(() => ({ w: width, h: height }), [width, height]);
  const { view, fit, zoomCentered, actualSize, onKeyDown, stageProps } = usePanZoom(content);
  const frame = useRef<HTMLDivElement>(null);
  const [fullscreen, setFullscreen] = useState(false);

  useEffect(() => {
    const onChange = () => {
      setFullscreen(document.fullscreenElement !== null);
      fit();
    };
    document.addEventListener('fullscreenchange', onChange);
    return () => {
      document.removeEventListener('fullscreenchange', onChange);
    };
  }, [fit]);

  function toggleFullscreen() {
    if (document.fullscreenElement) void document.exitFullscreen();
    else void frame.current?.requestFullscreen();
  }

  return (
    <Dialog
      labelledBy={titleId}
      onEscape={onClose}
      onSubmit={(event) => {
        event.preventDefault();
      }}
      className="panel md-viewer"
      plain
    >
      <div ref={frame} className="md-viewer-inner" onKeyDown={onKeyDown}>
        <div className="md-viewer-bar">
          <strong id={titleId}>{title}</strong>
          <Button
            type="button"
            className="small"
            onClick={() => {
              zoomCentered(1 / ZOOM_STEP);
            }}
          >
            Zoom out
          </Button>
          <span className="mono" aria-live="polite">
            {Math.round(view.scale * 100)} %
          </span>
          <Button
            type="button"
            className="small"
            onClick={() => {
              zoomCentered(ZOOM_STEP);
            }}
          >
            Zoom in
          </Button>
          <Button type="button" className="small" onClick={fit}>
            Fit
          </Button>
          <Button type="button" className="small" onClick={actualSize}>
            1:1
          </Button>
          <Button type="button" className="small" onClick={toggleFullscreen}>
            {fullscreen ? 'Leave full screen' : 'Full screen'}
          </Button>
          <Button type="button" className="small" onClick={onClose}>
            Close
          </Button>
        </div>
        <div
          tabIndex={0}
          role="group"
          aria-label="Diagram, + and - zoom, 0 fits, drag to move"
          className="md-viewer-stage"
          {...stageProps}
        >
          <img
            src={src}
            alt={title}
            draggable={false}
            className="md-viewer-canvas"
            width={width}
            height={height}
            style={{
              transform: `translate(${String(view.x)}px, ${String(view.y)}px) scale(${String(view.scale)})`,
            }}
          />
        </div>
      </div>
    </Dialog>
  );
}
