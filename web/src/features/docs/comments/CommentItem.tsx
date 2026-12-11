import { useEffect, useId, useRef, useState, type KeyboardEvent } from 'react';
import { fieldErrors, hasUnplacedProblem } from '../../../shared/api/fieldErrors';
import { problemMessage } from '../../../shared/api/problemMessage';
import { Button } from '../../../shared/ui/Button';
import { ConflictChoice } from '../../../shared/ui/ConflictChoice';
import { FieldError, FormError } from '../../../shared/ui/FormError';
import { IconButton } from '../../../shared/ui/IconButton';
import { CHANGED, COMMENT_TEXT_MAX } from './CommentComposer';
import {
  isCommentChanged,
  useEditComment,
  useLoadCurrent,
  useReopenComment,
  useResolveComment,
  type DocComment,
} from './queries';

const WHEN = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

type Mode = 'view' | 'edit' | 'resolve';

// How much of the quote a button label repeats.
const LABEL_CHARS = 40;

export const MISSING = 'Passage not found any more.';

function shortQuote(quote: string): string {
  return quote.length > LABEL_CHARS ? `${quote.slice(0, LABEL_CHARS)}...` : quote;
}

function When({ at }: { at: number }) {
  return (
    <time dateTime={new Date(at).toISOString()} title={WHEN.format(at)}>
      {WHEN.format(at)}
    </time>
  );
}

// One comment: its passage, text and answer, and the actions that fit its state.
export function CommentItem({
  comment,
  projectId,
  boardId,
  missing,
  onShow,
  onRemove,
  onLeave,
}: {
  comment: DocComment;
  projectId: string;
  boardId: string;
  // the passage was looked for and is not in the text any more
  missing: boolean;
  onShow: (comment: DocComment) => void;
  // deletes the comment and offers to bring it back
  onRemove: (comment: DocComment) => Promise<void>;
  // the comment left the list it was in, so the focus has to go elsewhere
  onLeave: () => void;
}) {
  const root = useRef<HTMLLIElement>(null);
  const back = useRef<string | null>(null);
  const [mode, setMode] = useState<Mode>('view');
  const [text, setText] = useState(comment.text);
  const [answer, setAnswer] = useState('');
  const [working, setWorking] = useState(false);
  const [failure, setFailure] = useState<unknown>(null);
  const edit = useEditComment();
  const resolve = useResolveComment();
  const reopen = useReopenComment();
  const current = useLoadCurrent(boardId, comment.path);
  const errorId = useId();
  const open = comment.status === 'open';
  const changed = isCommentChanged(failure);
  const field = mode === 'edit' ? 'text' : mode === 'resolve' ? 'resolution' : null;
  const fieldProblem = field === null ? undefined : fieldErrors(failure)[field];
  const problem =
    failure === null || changed || (field !== null && !hasUnplacedProblem(failure, [field]))
      ? null
      : problemMessage(failure, {}, 'Could not change the comment.');

  // after a form closes the focus goes back to the button that opened it
  useEffect(() => {
    if (mode !== 'view' || back.current === null) return;
    root.current?.querySelector<HTMLElement>(`[data-action="${back.current}"]`)?.focus();
    back.current = null;
  }, [mode]);

  async function run(task: () => Promise<unknown>, done: () => void) {
    setWorking(true);
    setFailure(null);
    try {
      await task();
      done();
    } catch (error) {
      setFailure(error);
    } finally {
      setWorking(false);
    }
  }

  function close(action: string) {
    back.current = action;
    setFailure(null);
    setMode('view');
  }

  function save() {
    const next = text.trim();
    if (working || changed || next === '') return;
    if (next === comment.text) {
      close('edit');
      return;
    }
    void run(
      () =>
        edit.mutateAsync({ projectId, boardId, id: comment.id, version: comment.version, text }),
      () => {
        close('edit');
      },
    );
  }

  function finish() {
    if (working || changed) return;
    const resolution = answer.trim();
    void run(
      () =>
        resolve.mutateAsync({
          projectId,
          boardId,
          id: comment.id,
          version: comment.version,
          resolution: resolution === '' ? null : resolution,
        }),
      () => {
        setAnswer('');
        setMode('view');
        onLeave();
      },
    );
  }

  function undo() {
    void run(
      () => reopen.mutateAsync({ projectId, boardId, id: comment.id, version: comment.version }),
      onLeave,
    );
  }

  function remove() {
    void run(() => onRemove(comment), onLeave);
  }

  function keys(event: KeyboardEvent<HTMLFormElement>) {
    if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
      event.preventDefault();
      if (mode === 'edit') save();
      else finish();
      return;
    }
    if (event.key !== 'Escape') return;
    // the page closes its drawer on Escape; this form only closes itself
    event.stopPropagation();
    event.preventDefault();
    close(mode);
  }

  const notice = (
    <>
      {changed && (
        <ConflictChoice
          label="Comment conflict"
          message={CHANGED}
          reloadLabel="Load current"
          busy={current.busy}
          loaded
          onReload={() => {
            void current.load().then(() => {
              setFailure(null);
            });
          }}
        />
      )}
      <FormError message={problem} />
    </>
  );

  const form =
    mode === 'view' ? null : (
      <form
        className="docs-comment-form"
        onSubmit={(event) => {
          event.preventDefault();
          if (mode === 'edit') save();
          else finish();
        }}
        onKeyDown={keys}
      >
        <label className="field">
          <span>{mode === 'edit' ? 'Edit comment' : 'Answer (optional)'}</span>
          <textarea
            rows={3}
            autoFocus
            maxLength={COMMENT_TEXT_MAX}
            value={mode === 'edit' ? text : answer}
            readOnly={working}
            aria-describedby={fieldProblem === undefined ? undefined : errorId}
            aria-invalid={fieldProblem === undefined ? undefined : true}
            onChange={(event) => {
              if (mode === 'edit') setText(event.target.value);
              else setAnswer(event.target.value);
            }}
          />
        </label>
        <FieldError id={errorId} message={fieldProblem} />
        {notice}
        <div className="docs-comment-form-actions">
          <Button
            type="button"
            variant="ghost"
            className="small"
            onClick={() => {
              close(mode);
            }}
          >
            Cancel
          </Button>
          <Button
            type="submit"
            variant="primary"
            className="small"
            disabled={working || changed || (mode === 'edit' && text.trim() === '')}
          >
            {mode === 'edit' ? 'Save' : 'Resolve'}
          </Button>
        </div>
      </form>
    );

  return (
    <li ref={root} className="docs-comment" data-status={comment.status}>
      <button
        type="button"
        className="docs-comment-quote"
        onClick={() => {
          onShow(comment);
        }}
      >
        {comment.quote}
      </button>
      {missing && (
        <p className="docs-comment-missing" role="status">
          {MISSING}
        </p>
      )}
      {comment.heading != null && comment.heading !== '' && (
        <p className="docs-comment-where muted">In {comment.heading}</p>
      )}
      {mode === 'edit' ? null : <p className="docs-comment-text">{comment.text}</p>}
      {mode === 'edit' || comment.resolution == null || comment.resolution === '' ? null : (
        <p className="docs-comment-answer">Answer: {comment.resolution}</p>
      )}
      <p className="docs-comment-meta muted">
        {comment.author != null && comment.author !== '' && <span>{comment.author}</span>}
        <When at={comment.createdAt} />
      </p>
      {!open && comment.resolvedAt != null && (
        <p className="docs-comment-meta muted">
          <span>Resolved{comment.resolvedBy == null ? '' : ` by ${comment.resolvedBy}`}</span>
          <When at={comment.resolvedAt} />
        </p>
      )}
      {form}
      {mode === 'view' && (
        <>
          {notice}
          <div
            className="docs-comment-actions"
            role="group"
            aria-label={`Actions for the comment on ${shortQuote(comment.quote)}`}
          >
            {open ? (
              <IconButton
                icon="check"
                label="Resolve"
                variant="ghost"
                disabled={working}
                data-action="resolve"
                onClick={() => {
                  setFailure(null);
                  setMode('resolve');
                }}
              />
            ) : (
              <IconButton
                icon="refresh"
                label="Reopen"
                variant="ghost"
                disabled={working}
                data-action="reopen"
                onClick={undo}
              />
            )}
            <IconButton
              icon="edit"
              label="Edit"
              variant="ghost"
              disabled={working}
              data-action="edit"
              onClick={() => {
                setFailure(null);
                setText(comment.text);
                setMode('edit');
              }}
            />
            <IconButton
              icon="remove"
              label="Delete"
              variant="ghost"
              disabled={working}
              data-action="delete"
              onClick={remove}
            />
          </div>
        </>
      )}
    </li>
  );
}
