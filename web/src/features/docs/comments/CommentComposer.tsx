import { useId, useState, type KeyboardEvent } from 'react';
import { fieldErrors, hasUnplacedProblem } from '../../../shared/api/fieldErrors';
import { problemMessage } from '../../../shared/api/problemMessage';
import { Button } from '../../../shared/ui/Button';
import { ConflictChoice } from '../../../shared/ui/ConflictChoice';
import { FieldError, FormError } from '../../../shared/ui/FormError';
import type { CommentDraft } from './draft';
import { isCommentChanged, useCreateComment, useLoadCurrent } from './queries';

export const COMMENT_TEXT_MAX = 4000;
export const CHANGED = 'Changed meanwhile.';

// A new comment on a passage: the quote above the text box; the typed text stays when a save fails.
export function CommentComposer({
  projectId,
  draft,
  onClose,
  onSent,
}: {
  projectId: string;
  draft: CommentDraft;
  // the person gave up
  onClose: () => void;
  // the comment is saved
  onSent: () => void;
}) {
  const [text, setText] = useState('');
  const create = useCreateComment();
  const current = useLoadCurrent(draft.boardId, draft.path);
  const quoteId = useId();
  const errorId = useId();
  const hintId = useId();
  const changed = isCommentChanged(create.error);
  const empty = text.trim() === '';
  const textProblem = fieldErrors(create.error)['text'];
  const problem =
    changed || !hasUnplacedProblem(create.error, ['text'])
      ? null
      : problemMessage(create.error, {}, 'Could not save the comment.');

  function send() {
    if (empty || create.isPending || changed) return;
    create.mutate(
      {
        projectId,
        boardId: draft.boardId,
        path: draft.path,
        text,
        quote: draft.quote,
        ...(draft.heading === null ? {} : { heading: draft.heading }),
        ...draft.lines,
      },
      { onSuccess: onSent },
    );
  }

  function keys(event: KeyboardEvent<HTMLElement>) {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      send();
      return;
    }
    // an empty box has nothing to lose; one with text is left through Cancel
    if (event.key === 'Escape') {
      event.stopPropagation();
      if (empty) {
        event.preventDefault();
        onClose();
      }
    }
  }

  return (
    <form
      className="docs-composer"
      aria-label="New comment"
      onSubmit={(event) => {
        event.preventDefault();
        send();
      }}
      onKeyDown={keys}
    >
      <blockquote id={quoteId} className="docs-composer-quote">
        {draft.quote}
      </blockquote>
      <label className="field">
        <span>Comment on this passage</span>
        <textarea
          rows={4}
          autoFocus
          maxLength={COMMENT_TEXT_MAX}
          value={text}
          readOnly={create.isPending}
          aria-describedby={`${quoteId} ${hintId}${textProblem === undefined ? '' : ` ${errorId}`}`}
          aria-invalid={textProblem === undefined ? undefined : true}
          onChange={(event) => {
            setText(event.target.value);
          }}
        />
      </label>
      <p id={hintId} className="docs-composer-hint muted">
        Ctrl+Enter adds the comment.
      </p>
      <FieldError id={errorId} message={textProblem} />
      {changed && (
        <ConflictChoice
          label="Comment conflict"
          message={CHANGED}
          reloadLabel="Load current"
          busy={current.busy}
          loaded
          onReload={() => {
            void current.load().then(() => {
              create.reset();
            });
          }}
        />
      )}
      <FormError message={problem} />
      <div className="docs-composer-actions">
        <Button type="button" variant="ghost" className="small" onClick={onClose}>
          Cancel
        </Button>
        <Button
          type="submit"
          variant="primary"
          className="small"
          disabled={empty || create.isPending || changed}
        >
          Add comment
        </Button>
      </div>
    </form>
  );
}
