import type { RefObject } from 'react';
import { headingFor, headingLabel, markedHeadings } from './docHeadings';
import type { DocSection } from './queries';

// The sections of the open document; a click scrolls to the heading.
export function DocContents({
  sections,
  articleRef,
  onJump,
}: {
  sections: readonly DocSection[];
  articleRef: RefObject<HTMLElement | null>;
  // the person went to a heading
  onJump?: () => void;
}) {
  const top = Math.min(...sections.map((section) => section.level));

  function jump(index: number) {
    const root = articleRef.current;
    if (root === null) return;
    headingFor(markedHeadings(root), sections, index)?.scrollIntoView({ block: 'start' });
    onJump?.();
  }

  return (
    <nav aria-label="Contents" className="docs-contents">
      <h2 className="docs-tools-title">Contents</h2>
      {sections.length === 0 ? (
        <p className="muted docs-tools-note">This document has no headings.</p>
      ) : (
        <ul>
          {sections.map((section, index) => (
            <li key={section.startLine}>
              <button
                type="button"
                className="docs-contents-link"
                style={{ paddingLeft: `${String(8 + (section.level - top) * 12)}px` }}
                onClick={() => {
                  jump(index);
                }}
              >
                {headingLabel(section.heading)}
              </button>
            </li>
          ))}
        </ul>
      )}
    </nav>
  );
}
