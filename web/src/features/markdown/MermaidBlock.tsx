import { useEffect, useState } from 'react';
import { useHostColorScheme } from '../../app/host/hostScheme';
import { Button } from '../../shared/ui/Button';
import { useMermaidLook } from '../../shared/ui/useMermaidLook';
import { DiagramViewer } from './DiagramViewer';
import { drawDiagram, svgAddress } from './mermaid';

type Drawing =
  | { state: 'drawing' }
  | { state: 'drawn'; src: string; width: number; height: number }
  | { state: 'failed'; message: string };

// A Mermaid diagram drawn as an image; the old one stays until a redraw is done.
export function MermaidBlock({
  source,
  title = 'Diagram',
}: {
  source: string;
  title?: string | undefined;
}) {
  const { scheme, mode } = useHostColorScheme();
  const look = useMermaidLook();
  const [drawing, setDrawing] = useState<Drawing>({ state: 'drawing' });
  const [open, setOpen] = useState(false);

  useEffect(() => {
    let current = true;
    drawDiagram(source, { dark: scheme === 'dark', look: look() }).then(
      (svg) => {
        if (current) setDrawing({ state: 'drawn', src: svgAddress(svg.xml), ...svg });
      },
      (error: unknown) => {
        if (current) {
          setDrawing({
            state: 'failed',
            message: error instanceof Error ? error.message : String(error),
          });
        }
      },
    );
    return () => {
      current = false;
    };
  }, [source, scheme, mode, look]);

  if (drawing.state === 'drawing') return <p className="muted">Drawing the diagram...</p>;
  if (drawing.state === 'failed') {
    return (
      <div role="alert" className="md-diagram-error">
        <strong>The diagram cannot be drawn</strong>
        <p>{drawing.message}</p>
        <pre>{source}</pre>
      </div>
    );
  }
  return (
    <figure className="md-diagram">
      <Button
        type="button"
        className="small md-diagram-open"
        aria-label={`Open ${title} full size`}
        onClick={() => {
          setOpen(true);
        }}
      >
        Full size
      </Button>
      <img src={drawing.src} alt={title} width={drawing.width} height={drawing.height} />
      {open && (
        <DiagramViewer
          src={drawing.src}
          width={drawing.width}
          height={drawing.height}
          title={title}
          onClose={() => {
            setOpen(false);
          }}
        />
      )}
    </figure>
  );
}
