import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Button } from '../../shared/ui/Button';
import { EditIcon } from '../../shared/ui/icons';
import { ThemeIcon } from '../../shared/ui/ThemeIcon';
import { Tooltip } from '../../shared/ui/Tooltip';
import { MarkdownView } from '../markdown/MarkdownView';
import { headingLabel, headingsMatch, markHeadings, markedHeadings } from './docHeadings';
import type { DocSection } from './queries';

interface Spot {
  index: number;
  top: number;
  label: string;
}

function same(a: readonly Spot[], b: readonly Spot[]): boolean {
  return (
    a.length === b.length &&
    a.every((spot, at) => spot.index === b[at]?.index && spot.top === b[at].top)
  );
}

// The rendered document; with `onEdit`, its h2 and h3 headings get an edit button.
export function DocMarkdown({
  source,
  title,
  sections,
  onEdit,
}: {
  source: string;
  title: string;
  sections: readonly DocSection[];
  onEdit?: ((index: number) => void) | undefined;
}) {
  const root = useRef<HTMLDivElement>(null);
  const [spots, setSpots] = useState<readonly Spot[]>([]);
  const editable = onEdit !== undefined;

  const place = useCallback(() => {
    const node = root.current;
    if (node === null) return;
    const headings = markedHeadings(node);
    const next: Spot[] = [];
    if (editable && headingsMatch(headings, sections)) {
      const top = node.getBoundingClientRect().top;
      for (const [index, heading] of headings.entries()) {
        const section = sections[index];
        if (section?.level !== 2 && section?.level !== 3) continue;
        const box = heading.getBoundingClientRect();
        next.push({
          index,
          top: box.top - top + box.height / 2,
          label: headingLabel(section.heading),
        });
      }
    }
    setSpots((before) => (same(before, next) ? before : next));
  }, [editable, sections]);

  useLayoutEffect(() => {
    if (root.current !== null) markHeadings(root.current);
    place();
  }, [source, place]);

  // diagrams and images change the height after the first paint
  useEffect(() => {
    const node = root.current;
    if (node === null) return;
    const watcher = new ResizeObserver(place);
    watcher.observe(node);
    return () => {
      watcher.disconnect();
    };
  }, [place]);

  return (
    <div ref={root} className={editable ? 'docs-md is-editable' : 'docs-md'}>
      <MarkdownView source={source} diagramTitle={title} />
      {spots.map((spot) => (
        <span key={spot.index} className="docs-heading-edit" style={{ top: spot.top }}>
          <Tooltip label={`Edit section: ${spot.label}`}>
            <Button
              type="button"
              className="action-icon"
              aria-label={`Edit section: ${spot.label}`}
              onClick={() => {
                onEdit?.(spot.index);
              }}
            >
              <ThemeIcon name="edit">
                <EditIcon />
              </ThemeIcon>
            </Button>
          </Tooltip>
        </span>
      ))}
    </div>
  );
}
