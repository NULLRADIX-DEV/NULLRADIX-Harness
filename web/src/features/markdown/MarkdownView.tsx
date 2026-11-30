import { useLayoutEffect, useMemo, useRef, type MouseEvent } from 'react';
import { useNavigate } from 'react-router';
import './markdown.css';
import { MermaidBlock } from './MermaidBlock';
import { renderMarkdown, toggleMark } from './render';

// The text of a list item without the items nested in it.
function ownText(item: Element | null): string {
  if (item === null) return '';
  const own = item.cloneNode(true) as Element;
  for (const nested of Array.from(own.querySelectorAll('ul, ol'))) nested.remove();
  return own.textContent.replace(/\s+/g, ' ').trim();
}

// Rendered Markdown; a ticked box hands the changed text to `onChange`, ticket links open in place.
export function MarkdownView({
  source,
  onChange,
  diagramTitle,
}: {
  source: string;
  // left out, the boxes stay read-only
  onChange?: (next: string) => void;
  diagramTitle?: string | undefined;
}) {
  const { parts, marks } = useMemo(() => renderMarkdown(source), [source]);
  const live = marks !== null && onChange !== undefined;
  const root = useRef<HTMLDivElement>(null);
  const navigate = useNavigate();

  useLayoutEffect(() => {
    const boxes = root.current?.querySelectorAll<HTMLInputElement>('input[data-task]') ?? [];
    for (const box of boxes) {
      box.disabled = !live;
      const item = ownText(box.closest('li'));
      box.setAttribute('aria-label', item === '' ? 'Task' : item);
    }
  }, [parts, live]);

  function onClick(event: MouseEvent<HTMLDivElement>) {
    if (!(event.target instanceof Element)) return;
    const box = event.target.closest('input[data-task]');
    if (box instanceof HTMLInputElement) {
      // the saved text decides the tick, not the click
      event.preventDefault();
      const mark = marks?.[Number(box.dataset['task'])];
      if (live && mark !== undefined) onChange(toggleMark(source, mark));
      return;
    }
    const link = event.target.closest('a[data-ticket]');
    const plain = event.button === 0 && !event.ctrlKey && !event.metaKey && !event.shiftKey;
    if (link instanceof HTMLAnchorElement && plain) {
      event.preventDefault();
      void navigate(link.getAttribute('href') ?? '/board');
    }
  }

  return (
    <div ref={root} className="md" onClick={onClick}>
      {parts.map((part, index) =>
        part.kind === 'mermaid' ? (
          <MermaidBlock key={index} source={part.source} title={diagramTitle} />
        ) : (
          <div key={index} dangerouslySetInnerHTML={{ __html: part.html }} />
        ),
      )}
    </div>
  );
}
