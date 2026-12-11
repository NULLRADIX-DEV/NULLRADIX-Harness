import type { UseQueryResult } from '@tanstack/react-query';
import { Suspense, lazy, useCallback, useState, type RefObject } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { commentTarget, type CommentTarget } from './comments/draft';
import type { DocComment } from './comments/queries';
import { DocOpenMenu, type DocOpener } from './DocOpenMenu';
import { pickSelection, type Picked } from './docSelection';
import { startOf, targetOf, type EditTarget, type Editing } from './editTarget';
import type { DocTicket } from './progress/queries';
import type { DocFile, DocItem } from './queries';
import { SelectionPopover } from './SelectionPopover';

// marked, DOMPurify and Mermaid load with the first document, not with the page.
const DocMarkdown = lazy(() =>
  import('./DocMarkdown').then((module) => ({ default: module.DocMarkdown })),
);

export const TOO_LARGE = 'This document is larger than 2 MiB and is not shown.';

function problemCode(error: unknown): string | null {
  return error instanceof ApiProblemError ? error.code : null;
}

// The open document: its path, a note when it is read only, and the rendered text.
export function DocViewer({
  path,
  item,
  file,
  articleRef,
  opener,
  term,
  jump,
  onEdit,
  onRevise,
  comments,
  tickets,
  onComment,
}: {
  path: string;
  item: DocItem | undefined;
  file: UseQueryResult<DocFile>;
  articleRef: RefObject<HTMLElement | null>;
  opener: DocOpener;
  // a search term to mark, and the visit of the page it belongs to
  term: string | null;
  jump: string;
  // an editor is wanted; the page keeps it, whatever this view shows next
  onEdit: (editing: Editing) => void;
  // Claude is asked to change lines; the page keeps the dialog
  onRevise: (editing: Editing) => void;
  // the open comments, marked in the text, and a comment is wanted on a selection
  comments: readonly DocComment[];
  // the tickets that came from this document, their chips set at the headings
  tickets: readonly DocTicket[];
  onComment: (target: CommentTarget) => void;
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
      path={path}
      data={file.data}
      articleRef={articleRef}
      opener={opener}
      term={term}
      jump={jump}
      onEdit={onEdit}
      onRevise={onRevise}
      comments={comments}
      tickets={tickets}
      onComment={onComment}
    />
  );
}

// A document that is read: headings and selections open the section editor where it may be edited.
function LoadedDoc({
  path,
  data,
  articleRef,
  opener,
  term,
  jump,
  onEdit,
  onRevise,
  comments,
  tickets,
  onComment,
}: {
  path: string;
  data: DocFile;
  articleRef: RefObject<HTMLElement | null>;
  opener: DocOpener;
  term: string | null;
  jump: string;
  onEdit: (editing: Editing) => void;
  onRevise: (editing: Editing) => void;
  comments: readonly DocComment[];
  tickets: readonly DocTicket[];
  onComment: (target: CommentTarget) => void;
}) {
  // the text it was made on, so a newer text of the document drops it
  const [made, setMade] = useState<{ picked: Picked; hash: string } | null>(null);
  const picked = made?.hash === data.hash ? made.picked : null;
  const closePopover = useCallback(() => {
    setMade(null);
  }, []);

  function open(target: EditTarget, want: (editing: Editing) => void = onEdit) {
    const start = startOf(data, target);
    if (start === null) return;
    setMade(null);
    want({ path, start, target });
  }

  function capture() {
    const article = articleRef.current;
    const found = article === null ? null : pickSelection(article, data.sections);
    setMade(found === null ? null : { picked: found, hash: data.hash });
  }

  return (
    <>
      <article
        ref={articleRef}
        className="docs-doc"
        tabIndex={-1}
        aria-label={data.title}
        onMouseUp={capture}
        onKeyUp={(event) => {
          // Escape closes the popover, and the selection is still there
          if (event.key !== 'Escape') capture();
        }}
      >
        <header className="docs-doc-head">
          <span className="docs-doc-path mono">{path}</span>
          <DocOpenMenu opener={opener} path={path} />
          {!data.editable && <Badge size="sm">Read only</Badge>}
        </header>
        <Suspense fallback={<p className="muted">Loading...</p>}>
          <DocMarkdown
            source={data.content}
            title={data.title}
            sections={data.sections}
            term={term}
            jump={jump}
            comments={comments}
            tickets={tickets}
            onEdit={
              data.editable
                ? (index) => {
                    open(targetOf(data.sections, index, null));
                  }
                : undefined
            }
            onRevise={
              data.editable
                ? (index) => {
                    open(targetOf(data.sections, index, null), onRevise);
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
          onRevise={
            data.editable && picked.mapped
              ? () => {
                  open(targetOf(data.sections, picked.index, picked.text), onRevise);
                }
              : undefined
          }
          onComment={() => {
            setMade(null);
            onComment(commentTarget(data, picked));
          }}
          onClose={closePopover}
        />
      )}
    </>
  );
}
