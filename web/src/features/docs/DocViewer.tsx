import type { UseQueryResult } from '@tanstack/react-query';
import { Suspense, lazy, type RefObject } from 'react';
import { ApiProblemError } from '../../shared/api/errors';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { EmptyState } from '../../shared/ui/EmptyState';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import type { DocFile, DocItem } from './queries';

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
}: {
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
  const { data } = file;
  return (
    <article ref={articleRef} className="docs-doc" aria-label={data.title}>
      <header className="docs-doc-head">
        <span className="docs-doc-path mono">{path}</span>
        {!data.editable && <Badge size="sm">Read only</Badge>}
      </header>
      <Suspense fallback={<p className="muted">Loading...</p>}>
        <DocMarkdown source={data.content} title={data.title} />
      </Suspense>
    </article>
  );
}
