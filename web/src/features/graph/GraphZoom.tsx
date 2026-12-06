import { IconButton } from '../../shared/ui/IconButton';
import { ZOOM_STEP, type View } from '../markdown/diagramView';

// Zoom out and in, the scale as a button back to 100 %, and fit.
export function GraphZoom({
  view,
  zoomCentered,
  actualSize,
  fit,
}: {
  view: View;
  zoomCentered: (factor: number) => void;
  actualSize: () => void;
  fit: () => void;
}) {
  return (
    <div className="graph-zoom" role="group" aria-label="Zoom">
      <IconButton
        icon="zoomOut"
        label="Zoom out"
        variant="ghost"
        onClick={() => {
          zoomCentered(1 / ZOOM_STEP);
        }}
      />
      <button
        type="button"
        className="graph-zoom-value"
        aria-label="Zoom to 100 %"
        title="Zoom to 100 %"
        onClick={actualSize}
      >
        {Math.round(view.scale * 100)} %
      </button>
      <IconButton
        icon="zoomIn"
        label="Zoom in"
        variant="ghost"
        onClick={() => {
          zoomCentered(ZOOM_STEP);
        }}
      />
      <IconButton icon="fit" label="Fit" variant="ghost" onClick={fit} />
    </div>
  );
}
