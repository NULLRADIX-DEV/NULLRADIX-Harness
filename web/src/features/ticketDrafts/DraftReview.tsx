import { useEffect, useId, useRef } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { EmptyState } from '../../shared/ui/EmptyState';
import { FieldError, FormError } from '../../shared/ui/FormError';
import { IconButton } from '../../shared/ui/IconButton';
import { ticketCount } from '../board/boardMessages';
import { afterText, firstCriterion, removeDraft, type DraftRow } from './draftModel';
import { leftOutTitle } from './messages';
import type { DroppedDraft } from './queries';
import { StepHeading } from './DraftSteps';

function LeftOut({ dropped }: { dropped: readonly DroppedDraft[] }) {
  if (dropped.length === 0) return null;
  return (
    <Alert tone="info" title={leftOutTitle(dropped.length)}>
      <ul className="draft-left-out">
        {dropped.map((note, at) => (
          <li key={`${String(note.index)}:${String(at)}`}>
            Suggestion {note.index + 1}: {note.reason}
          </li>
        ))}
      </ul>
    </Alert>
  );
}

function DraftRowView({
  row,
  number,
  problem,
  disabled,
  onRemove,
}: {
  row: DraftRow;
  number: number;
  problem: string | undefined;
  disabled: boolean;
  onRemove: () => void;
}) {
  const errorId = useId();
  const criterion = firstCriterion(row.acceptance);
  return (
    <li
      className="draft-row"
      data-invalid={problem === undefined ? undefined : 'true'}
      aria-describedby={problem === undefined ? undefined : errorId}
    >
      <span className="draft-number">#{number}</span>
      <div className="draft-main">
        <strong className="draft-title">{row.title}</strong>
        {criterion !== '' && <span className="muted draft-criterion">{criterion}</span>}
        {(row.dependsOn.length > 0 || row.labels.length > 0) && (
          <span className="draft-meta">
            {row.dependsOn.length > 0 && <span className="muted">{afterText(row.dependsOn)}</span>}
            {row.labels.map((label) => (
              <Badge key={label} size="sm">
                {label}
              </Badge>
            ))}
          </span>
        )}
        <FieldError id={errorId} message={problem} />
      </div>
      <IconButton
        icon="close"
        label={`Remove draft #${String(number)}`}
        disabled={disabled}
        data-remove=""
        onClick={onRemove}
      />
    </li>
  );
}

export function ReviewStep({
  rows,
  onRows,
  dropped,
  problem,
  rowProblems,
  pending,
  onDiscard,
  onRetry,
}: {
  rows: readonly DraftRow[];
  onRows: (rows: DraftRow[]) => void;
  dropped: readonly DroppedDraft[];
  problem: string | null;
  rowProblems: ReadonlyMap<number, string>;
  pending: boolean;
  onDiscard: () => void;
  onRetry: () => void;
}) {
  const list = useRef<HTMLUListElement>(null);
  const empty = useRef<HTMLDivElement>(null);
  // the row that took the place of a removed one gets the focus
  const focusAt = useRef<number | null>(null);
  useEffect(() => {
    const at = focusAt.current;
    if (at === null) return;
    focusAt.current = null;
    const buttons = list.current?.querySelectorAll<HTMLElement>('[data-remove]');
    if (buttons === undefined || buttons.length === 0) empty.current?.focus();
    else buttons[Math.min(at, buttons.length - 1)]?.focus();
  }, [rows]);

  return (
    <>
      <StepHeading>Review the tickets</StepHeading>
      <LeftOut dropped={dropped} />
      {rows.length === 0 ? (
        <div ref={empty} tabIndex={-1}>
          <EmptyState title="No tickets left" hint="Try again to write new ones, or discard." />
        </div>
      ) : (
        <ul ref={list} className="draft-list" aria-label="Tickets">
          {rows.map((row, index) => (
            <DraftRowView
              key={row.id}
              row={row}
              number={index + 1}
              problem={rowProblems.get(index)}
              disabled={pending}
              onRemove={() => {
                onRows(removeDraft(rows, index));
                focusAt.current = index;
              }}
            />
          ))}
        </ul>
      )}
      <FormError message={problem} />
      <div className="actions">
        <Button type="submit" variant="primary" disabled={rows.length === 0 || pending}>
          Create {ticketCount(rows.length)}
        </Button>
        <Button type="button" disabled={pending} onClick={onRetry}>
          Try again
        </Button>
        <Button type="button" variant="ghost" disabled={pending} onClick={onDiscard}>
          Discard
        </Button>
      </div>
    </>
  );
}
