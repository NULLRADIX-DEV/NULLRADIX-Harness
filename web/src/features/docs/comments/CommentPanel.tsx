import type { UseQueryResult } from '@tanstack/react-query';
import { useEffect, useRef, useState, type RefObject } from 'react';
import { problemMessage } from '../../../shared/api/problemMessage';
import { Alert } from '../../../shared/ui/Alert';
import { Skeleton, SkeletonGroup } from '../../../shared/ui/Skeleton';
import { Tabs } from '../../../shared/ui/Tabs';
import { useToast } from '../../../shared/ui/Toast';
import { markedHeadings } from '../docHeadings';
import { CommentComposer } from './CommentComposer';
import { CommentItem } from './CommentItem';
import type { CommentDraft } from './draft';
import { clearCurrent, locatePassage, showPassage } from './highlights';
import {
  asNew,
  isCommentsUnreadable,
  useCreateComment,
  useDeleteComment,
  type DocComment,
  type DocCommentList,
} from './queries';
import './comments.css';

type Tab = 'open' | 'resolved';

export const UNREADABLE = 'The comments file of this document cannot be read.';
export const NO_OPEN = 'No open comments. Select text in the document and choose Comment.';
const UNDO_FAILED = 'Could not bring the comment back.';
export const NO_RESOLVED = 'No resolved comments.';

// The comments of the open document, open and resolved ones apart, and the box for a new one.
export function CommentPanel({
  projectId,
  boardId,
  path,
  query,
  draft,
  articleRef,
  onDraftClose,
  onDraftSent,
  onJump,
}: {
  projectId: string;
  boardId: string;
  path: string;
  query: UseQueryResult<DocCommentList>;
  draft: CommentDraft | null;
  articleRef: RefObject<HTMLElement | null>;
  onDraftClose: () => void;
  onDraftSent: () => void;
  // the person went to a passage
  onJump?: () => void;
}) {
  const toast = useToast();
  const del = useDeleteComment();
  const create = useCreateComment();
  const title = useRef<HTMLHeadingElement>(null);
  const [tab, setTab] = useState<Tab>('open');
  const [missing, setMissing] = useState<ReadonlySet<string>>(new Set());
  const items = query.data?.items ?? [];
  const open = items.filter((comment) => comment.status === 'open');
  const resolved = items.filter((comment) => comment.status === 'resolved');
  const shown = tab === 'open' ? open : resolved;

  // the mark of the passage that was looked at goes with the document
  useEffect(() => clearCurrent, [path]);

  function show(comment: DocComment) {
    const article = articleRef.current;
    const text = article?.querySelector('.md') ?? null;
    const range =
      article === null || text === null
        ? null
        : locatePassage(text, markedHeadings(article), comment);
    setMissing((before) => {
      const next = new Set(before);
      if (range === null) next.add(comment.id);
      else next.delete(comment.id);
      return next;
    });
    if (range === null) return;
    showPassage(range);
    onJump?.();
  }

  // deletes the comment; Undo makes it again with the same text, passage and lines
  async function remove(comment: DocComment) {
    await del.mutateAsync({
      projectId,
      boardId,
      id: comment.id,
      path: comment.path,
      version: comment.version,
    });
    toast({
      message: 'Comment deleted.',
      action: {
        label: 'Undo',
        onAction: () => {
          create.mutateAsync({ projectId, boardId, ...asNew(comment) }).catch((error: unknown) => {
            toast({
              message: problemMessage(error, {}, UNDO_FAILED) ?? UNDO_FAILED,
              tone: 'danger',
            });
          });
        },
      },
    });
  }

  function body() {
    if (query.isPending) {
      return (
        <SkeletonGroup label="the comments" className="skeleton-stack">
          <Skeleton variant="block" height="72px" />
        </SkeletonGroup>
      );
    }
    if (query.isError) {
      return isCommentsUnreadable(query.error) ? (
        <p className="muted docs-tools-note">{UNREADABLE}</p>
      ) : (
        <Alert
          tone="danger"
          title="Could not load the comments."
          onRetry={() => {
            void query.refetch();
          }}
        />
      );
    }
    if (shown.length === 0) {
      return <p className="muted docs-tools-note">{tab === 'open' ? NO_OPEN : NO_RESOLVED}</p>;
    }
    return (
      <ul className="docs-comment-list">
        {shown.map((comment) => (
          <CommentItem
            key={comment.id}
            comment={comment}
            projectId={projectId}
            boardId={boardId}
            missing={missing.has(comment.id)}
            onShow={show}
            onRemove={remove}
            onLeave={() => {
              title.current?.focus();
            }}
          />
        ))}
      </ul>
    );
  }

  return (
    <section className="docs-comments" aria-label="Comments">
      <div className="docs-comments-head">
        <h2 ref={title} tabIndex={-1} className="docs-tools-title">
          Comments
        </h2>
        <span role="status" className="docs-comments-count muted">
          {query.data === undefined ? '' : `${String(open.length)} open`}
        </span>
      </div>
      {draft !== null && (
        <CommentComposer
          projectId={projectId}
          draft={draft}
          onClose={onDraftClose}
          onSent={() => {
            setTab('open');
            onDraftSent();
          }}
        />
      )}
      <Tabs
        label="Comment state"
        tabs={[
          { id: 'open', label: `Open ${String(open.length)}` },
          { id: 'resolved', label: `Resolved ${String(resolved.length)}` },
        ]}
        value={tab}
        onChange={setTab}
        className="docs-comments-tabs"
        panelClassName="docs-comments-panel"
      >
        {body()}
      </Tabs>
    </section>
  );
}
