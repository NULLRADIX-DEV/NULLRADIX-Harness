import { useLayoutEffect, useMemo, useRef, type MouseEvent } from 'react';
import { useNavigate } from 'react-router';
import './markdown.css';
import { MermaidBlock } from './MermaidBlock';
import { renderMarkdown } from './render';
import { taskMarks } from './tasks';

// Rendered Markdown; task boxes tick through `onToggleTask` and ticket links open in place.
export function MarkdownView({
  source,
  onToggleTask,
  diagramTitle,
}: {
  source: string;
  // left out, the boxes stay read-only
  onToggleTask?: (index: number) => void;
  diagramTitle?: string | undefined;
}) {
  const parts = useMemo(() => renderMarkdown(source), [source]);
  // a box is only tickable when every rendered box matches a box in the source
  const tickable = useMemo(() => {
    const rendered = parts.reduce((sum, part) => sum + (part.kind === 'html' ? part.tasks : 0), 0);
    return rendered > 0 && rendered === taskMarks(source).length;
  }, [parts, source]);
  const live = tickable && onToggleTask !== undefined;
  const root = useRef<HTMLDivElement>(null);
  const navigate = useNavigate();

  useLayoutEffect(() => {
    const boxes = root.current?.querySelectorAll<HTMLInputElement>('input[data-task]') ?? [];
    for (const box of boxes) box.disabled = !live;
  }, [parts, live]);

  function onClick(event: MouseEvent<HTMLDivElement>) {
    if (!(event.target instanceof Element)) return;
    const box = event.target.closest('input[data-task]');
    if (box instanceof HTMLInputElement) {
      // the saved text decides the tick, not the click
      event.preventDefault();
      if (live) onToggleTask(Number(box.dataset['task']));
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
