import { useEffect, useId, useRef, useState } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { Button } from '../../shared/ui/Button';
import { DiscardPrompt } from '../../shared/ui/DiscardPrompt';
import { EmptyState } from '../../shared/ui/EmptyState';
import { FormError } from '../../shared/ui/FormError';
import { ticketCount } from '../board/boardMessages';
import type { Board } from '../boards/queries';
import { DraftDetail } from './DraftDetail';
import { StepHeading } from './DraftSteps';
import { DraftTiles } from './DraftTiles';
import { addDraft, removeDraft } from './draftEdit';
import { DRAFTS_MAX, canCreate, hasTitle, type DraftRow } from './draftModel';
import { leftOutTitle, type RowProblems } from './messages';
import type { DroppedDraft } from './queries';

// What the person was about to do with edited drafts when the question came up.
export type Leaving = 'close' | 'discard' | 'retry';

const NO_PROBLEMS: ReadonlyMap<string, string> = new Map();

// Shared with the question review: both lists name a suggestion by its place and a reason.
export function LeftOut({ dropped }: { dropped: readonly DroppedDraft[] }) {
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

// A failure no field explains takes the focus when it shows up.
function FocusedError({ message }: { message: string }) {
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    box.current?.focus();
  }, []);
  return (
    <div ref={box} tabIndex={-1}>
      <FormError message={message} />
    </div>
  );
}

// Tiles on the left, the selected draft's fields on the right, stacked on a narrow screen.
export function ReviewStep({
  board,
  rows,
  onRows,
  dropped,
  problem,
  refused,
  pending,
  leaving,
  onDiscard,
  onRetry,
  onLeave,
  onKeep,
  createLabel,
}: {
  board: Board;
  rows: readonly DraftRow[];
  // the person changed a field, or added or removed a draft
  onRows: (rows: DraftRow[]) => void;
  dropped: readonly DroppedDraft[];
  problem: string | null;
  // what the daemon refused in the last Create, by draft id and field
  refused: RowProblems;
  pending: boolean;
  // edited drafts are about to be thrown away: the person is asked first
  leaving: Leaving | null;
  onDiscard: () => void;
  // none hides Try again: the drafts did not come from a run
  onRetry?: (() => void) | undefined;
  onLeave: () => void;
  onKeep: () => void;
  // the whole text of the submit button; the default is Create and the count
  createLabel?: ((count: number) => string) | undefined;
}) {
  const hintId = useId();
  const [selectedId, setSelectedId] = useState<number | null>(null);
  // fields edited since the last refusal: their messages are out of date
  const [edited, setEdited] = useState<{ after: RowProblems; keys: ReadonlySet<string> }>({
    after: refused,
    keys: new Set(),
  });
  const [seen, setSeen] = useState(refused);
  const side = useRef<HTMLDivElement>(null);
  const detail = useRef<HTMLDivElement>(null);
  const empty = useRef<HTMLDivElement>(null);
  const title = useRef<HTMLInputElement>(null);
  // the tile or the title that takes the focus once the rows have changed
  const focusAfter = useRef<'tile' | 'title' | null>(null);
  const asked = useRef(false);

  const found = rows.findIndex((row) => row.id === selectedId);
  const selected = found < 0 ? 0 : found;
  const untitled = rows.filter((row) => !hasTitle(row)).length;
  const full = rows.length >= DRAFTS_MAX;

  // the first refused draft shows with its messages
  if (seen !== refused) {
    setSeen(refused);
    // the daemon names the drafts in the order it found them
    const [first] = [...refused.keys()].filter((id) => rows.some((row) => row.id === id));
    if (first !== undefined) setSelectedId(first);
  }

  const outdated = edited.after === refused ? edited.keys : null;
  function problemsOf(index: number): ReadonlyMap<string, string> {
    const row = rows[index];
    const messages = row === undefined ? undefined : refused.get(row.id);
    if (row === undefined || messages === undefined || outdated === null) {
      return messages ?? NO_PROBLEMS;
    }
    return new Map([...messages].filter(([field]) => !outdated.has(`${String(row.id)}:${field}`)));
  }

  function tiles(): NodeListOf<HTMLElement> | undefined {
    return side.current?.querySelectorAll<HTMLElement>('[data-tile]');
  }

  useEffect(() => {
    const at = focusAfter.current;
    focusAfter.current = null;
    if (at === 'title') {
      title.current?.focus();
    } else if (at === 'tile') {
      const all = tiles();
      if (all === undefined || all.length === 0) empty.current?.focus();
      else all[Math.min(selected, all.length - 1)]?.focus();
    }
  }, [rows, selected]);

  // a refused Create puts the focus on the first field to fix, else on the draft's heading
  useEffect(() => {
    if (pending || refused.size === 0) return;
    const marked = detail.current?.querySelector<HTMLElement>('[aria-invalid="true"]');
    (marked ?? detail.current?.querySelector<HTMLElement>('.draft-detail-title'))?.focus();
  }, [refused, pending]);

  // Keep editing goes back to the selected tile
  useEffect(() => {
    if (leaving !== null) {
      asked.current = true;
    } else if (asked.current) {
      asked.current = false;
      const all = tiles();
      if (all === undefined || all.length === 0) empty.current?.focus();
      else all[selected]?.focus();
    }
  }, [leaving, selected]);

  function edit(next: DraftRow[], field: string) {
    const row = rows[selected];
    if (row !== undefined && refused.size > 0) {
      setEdited({
        after: refused,
        keys: new Set([...(outdated ?? []), `${String(row.id)}:${field}`]),
      });
    }
    onRows(next);
  }

  function add() {
    const next = addDraft(rows);
    const row = next.at(-1);
    if (row === undefined || next.length === rows.length) return;
    setSelectedId(row.id);
    focusAfter.current = 'title';
    onRows(next);
  }

  function remove(index: number) {
    const next = removeDraft(rows, index);
    if (rows[index]?.id === rows[selected]?.id) {
      setSelectedId(next[Math.min(index, next.length - 1)]?.id ?? null);
    }
    focusAfter.current = 'tile';
    onRows(next);
  }

  return (
    <>
      <StepHeading>Review the tickets</StepHeading>
      <LeftOut dropped={dropped} />
      <div className="draft-review">
        <div ref={side} className="draft-side">
          {rows.length === 0 ? (
            <div ref={empty} tabIndex={-1}>
              <EmptyState
                title="No tickets left"
                hint="Add a ticket, try again to write new ones, or discard."
              />
            </div>
          ) : (
            <DraftTiles
              rows={rows}
              selected={selected}
              flagged={(index) => problemsOf(index).size > 0}
              onSelect={(index) => {
                setSelectedId(rows[index]?.id ?? null);
              }}
            />
          )}
          <Button type="button" disabled={pending || full} onClick={add}>
            Add ticket
          </Button>
          {full && <p className="muted draft-cap">At most {String(DRAFTS_MAX)} tickets.</p>}
        </div>
        <div ref={detail} className="draft-pane">
          {rows.length > 0 && (
            <DraftDetail
              key={rows[selected]?.id}
              board={board}
              rows={rows}
              index={selected}
              problems={problemsOf(selected)}
              pending={pending}
              titleRef={title}
              onEdit={edit}
              onRemove={() => {
                remove(selected);
              }}
            />
          )}
        </div>
      </div>
      {problem !== null && refused.size === 0 ? (
        <FocusedError message={problem} />
      ) : (
        <FormError message={problem} />
      )}
      {untitled > 0 && (
        <p id={hintId} className="muted draft-hint">
          {untitled === 1 ? '1 ticket needs' : `${String(untitled)} tickets need`} a title.
        </p>
      )}
      {leaving === null ? (
        <div className="actions">
          <Button
            type="submit"
            variant="primary"
            disabled={!canCreate(rows) || pending}
            {...(untitled > 0 ? { 'aria-describedby': hintId } : {})}
          >
            {createLabel === undefined
              ? `Create ${ticketCount(rows.length)}`
              : createLabel(rows.length)}
          </Button>
          {onRetry !== undefined && (
            <Button type="button" disabled={pending} onClick={onRetry}>
              Try again
            </Button>
          )}
          <Button type="button" variant="ghost" disabled={pending} onClick={onDiscard}>
            Discard
          </Button>
        </div>
      ) : (
        <DiscardPrompt
          message="Discard the edited drafts?"
          label="Discard edited drafts"
          onDiscard={onLeave}
          onKeep={onKeep}
        />
      )}
    </>
  );
}
