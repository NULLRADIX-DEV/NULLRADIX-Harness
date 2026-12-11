import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react';
import { Button } from '../../shared/ui/Button';
import { ClaudeIcon, EditIcon } from '../../shared/ui/icons';
import { ThemeIcon } from '../../shared/ui/ThemeIcon';
import { Tooltip } from '../../shared/ui/Tooltip';
import { MarkdownView } from '../markdown/MarkdownView';
import { markPassages } from './comments/highlights';
import type { DocComment } from './comments/queries';
import { headingLabel, headingsMatch, markHeadings, markedHeadings } from './docHeadings';
import { markTerm } from './docHighlight';
import { useHeadingTickets } from './progress/HeadingTickets';
import type { DocTicket } from './progress/queries';
import type { DocSection } from './queries';

const NO_TICKETS: readonly DocTicket[] = [];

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

// The rendered document with the term marked; with `onEdit`, h2 and h3 get an edit button.
export function DocMarkdown({
  source,
  title,
  sections,
  term,
  jump = '',
  onEdit,
  onRevise,
  comments,
  tickets,
}: {
  source: string;
  title: string;
  sections: readonly DocSection[];
  term?: string | null | undefined;
  jump?: string | undefined;
  onEdit?: ((index: number) => void) | undefined;
  // with `onRevise` the same headings get a button that hands the section to Claude
  onRevise?: ((index: number) => void) | undefined;
  // open comments, their passages marked where the browser can
  comments?: readonly DocComment[] | undefined;
  // tickets that came from a heading, shown as chips at it
  tickets?: readonly DocTicket[] | undefined;
}) {
  const root = useRef<HTMLDivElement>(null);
  const jumped = useRef<string | null>(null);
  const [spots, setSpots] = useState<readonly Spot[]>([]);
  const editable = onEdit !== undefined;
  const chips = useHeadingTickets(root, source, tickets ?? NO_TICKETS);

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

  // a newer text marks again but keeps the place the person has scrolled to
  useLayoutEffect(() => {
    const text = root.current?.querySelector('.md');
    if (text == null || !term) return undefined;
    const { first, clear } = markTerm(text, term);
    if (first !== null && jumped.current !== jump) {
      jumped.current = jump;
      first.startContainer.parentElement?.scrollIntoView({ block: 'center' });
    }
    return clear;
  }, [source, term, jump]);

  useLayoutEffect(() => {
    const node = root.current;
    const text = node?.querySelector('.md');
    if (node == null || text == null || !comments?.length) return undefined;
    return markPassages(text, markedHeadings(node), comments);
  }, [source, comments]);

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
      {chips}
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
          {onRevise !== undefined && (
            <Tooltip label={`Change with Claude: ${spot.label}`}>
              <Button
                type="button"
                className="action-icon"
                aria-label={`Change with Claude: ${spot.label}`}
                onClick={() => {
                  onRevise(spot.index);
                }}
              >
                <ClaudeIcon />
              </Button>
            </Tooltip>
          )}
        </span>
      ))}
    </div>
  );
}
