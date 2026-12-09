import { useLayoutEffect, useRef } from 'react';
import { MarkdownView } from '../markdown/MarkdownView';
import { markHeadings } from './docHeadings';

// The rendered document; its headings get their position as soon as they are in the page.
export function DocMarkdown({ source, title }: { source: string; title: string }) {
  const root = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (root.current !== null) markHeadings(root.current);
  }, [source]);
  return (
    <div ref={root}>
      <MarkdownView source={source} diagramTitle={title} />
    </div>
  );
}
