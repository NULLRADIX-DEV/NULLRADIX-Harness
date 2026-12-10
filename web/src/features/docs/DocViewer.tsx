import type { UseQueryResult } from '@tanstack/react-query';
import { Suspense, lazy, useCallback, useState, type RefObject } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { pickSelection, type Picked } from './docSelection';
import { startOf, targetOf, type EditStart, type EditTarget } from './editTarget';
import type { DocFile, DocItem } from './queries';
import { SectionEditor } from './SectionEditor';
import { SelectionPopover } from './SelectionPopover';

// marked, DOMPurify and Mermaid load with the first document, not with the page.
const DocMarkdown = lazy(() =>
  import('./DocMarkdown').then((module) => ({ default: module.DocMarkdown })),
);

export const TOO_LARGE = 'This document is larger than 2 MiB and is not shown.';

function problemCode(error: unknown): string | null {
  return error instanceof ApiProblemError ? error.code : null;
}

interface Editing {
  start: EditStart;
  target: EditTarget;
}

// The open document: its path, a note when it is read only, and the rendered text.
export function DocViewer({
  projectId,
  boardId,
  path,
  item,
  file,
  articleRef,
}: {
  projectId: string;
  boardId: string;
  path: string;
  item: DocItem | undefined;
  file: UseQueryResult<DocFile>;
  articleRef: RefObject<HTMLElement | null>;
}) {
  if (item?.tooLarge === true) return <EmptyState title={TOO_LARGE} />;
  if (file.isError) {
    const code = problemCode(file.error);
    if (code === 'doc-not-found')
      return <EmptyState title="This document is not there any more." />;
    if (code === 'doc-too-large') return <EmptyState title={TOO_LARGE} />;
    return (
      <Alert
        tone="danger"
        title="Could not load the document."
        onRetry={() => {
          void file.refetch();
        }}
      />
    );
  }
  if (file.data === undefined) {
    return (
      <SkeletonGroup label="the document" className="skeleton-stack">
        <Skeleton variant="line" width="40%" />
        <Skeleton variant="block" height="160px" />
        <Skeleton variant="block" height="160px" />
      </SkeletonGroup>
    );
  }
  return (
    <LoadedDoc
      projectId={projectId}
      boardId={boardId}
      path={path}
      data={file.data}
      articleRef={articleRef}
    />
  );
}

// A document that is read: headings and selections open the section editor where it may be edited.
function LoadedDoc({
  projectId,
  boardId,
  path,
  data,
  articleRef,
}: {
  projectId: string;
  boardId: string;
  path: string;
  data: DocFile;
  articleRef: RefObject<HTMLElement | null>;
}) {
  // the text it was made on, so a newer text of the document drops it
  const [made, setMade] = useState<{ picked: Picked; hash: string } | null>(null);
  const picked = made?.hash === data.hash ? made.picked : null;
  const [editing, setEditing] = useState<Editing | null>(null);
  const closePopover = useCallback(() => {
    setMade(null);
  }, []);

  function open(target: EditTarget) {
    const start = startOf(data, target);
    if (start === null) return;
    setMade(null);
    setEditing({ start, target });
  }

  function capture() {
    const article = articleRef.current;
    const found = article === null ? null : pickSelection(article, data.sections.length);
    setMade(found === null ? null : { picked: found, hash: data.hash });
  }

  return (
    <>
      <article
        ref={articleRef}
        className="docs-doc"
        aria-label={data.title}
        onMouseUp={capture}
        onKeyUp={capture}
      >
        <header className="docs-doc-head">
          <span className="docs-doc-path mono">{path}</span>
          {!data.editable && <Badge size="sm">Read only</Badge>}
        </header>
        <Suspense fallback={<p className="muted">Loading...</p>}>
          <DocMarkdown
            source={data.content}
            title={data.title}
            sections={data.sections}
            onEdit={
              data.editable
                ? (index) => {
                    open(targetOf(data.sections, index, null));
                  }
                : undefined
            }
          />
        </Suspense>
      </article>
      {picked !== null && (
        <SelectionPopover
          anchor={picked.anchor}
          article={articleRef}
          onEdit={
            data.editable && picked.mapped
              ? () => {
                  open(targetOf(data.sections, picked.index, picked.text));
                }
              : undefined
          }
          onClose={closePopover}
        />
      )}
      {editing !== null && (
        <SectionEditor
          projectId={projectId}
          boardId={boardId}
          path={path}
          start={editing.start}
          target={editing.target}
          onClose={() => {
            setEditing(null);
          }}
        />
      )}
    </>
  );
}
