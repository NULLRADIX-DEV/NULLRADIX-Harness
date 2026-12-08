import { useQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { Alert } from '../../shared/ui/Alert';
import { Badge } from '../../shared/ui/Badge';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { FormError } from '../../shared/ui/FormError';
import { Select } from '../../shared/ui/Select';
import type { Board } from '../boards/queries';
import { byColumn, COLUMN_LABELS, PRIORITY_LABELS, PRIORITY_TONE } from '../tickets/labels';
import { cardsQuery, useImportTickets, type Column, type TicketCard } from '../tickets/queries';
import { fetchTicketsProblem } from './boardMessages';
import { fetchSources } from './fetchSources';

// The most tickets one request moves; the ticket-imports route refuses more.
export const MAX_FETCHED_TICKETS = 200;
export const TOO_MANY_MESSAGE = `At most ${String(MAX_FETCHED_TICKETS)} tickets at once.`;

// Columns that start folded: little is left to fetch there.
const FOLDED_AT_START: readonly Column[] = ['done', 'not-needed'];

interface Choice {
  sourceId: string | null;
  picked: ReadonlySet<string>;
  opened: Readonly<Partial<Record<Column, boolean>>>;
  error: string | null;
}

function fresh(sourceId: string | null): Choice {
  return { sourceId, picked: new Set(), opened: {}, error: null };
}

interface Group {
  column: Column;
  cards: TicketCard[];
}

// The cards of a board by column in board order; columns without a card are left out.
function groupsOf(cards: readonly TicketCard[]): Group[] {
  return Array.from(byColumn(cards), ([column, inColumn]) => ({ column, cards: inColumn })).filter(
    (group) => group.cards.length > 0,
  );
}

function ColumnGroup({
  group,
  open,
  picked,
  busy,
  onFold,
  onMark,
}: {
  group: Group;
  open: boolean;
  picked: ReadonlySet<string>;
  busy: boolean;
  onFold: () => void;
  onMark: (keys: readonly string[], on: boolean) => void;
}) {
  const label = COLUMN_LABELS[group.column];
  const keys = group.cards.map((card) => card.key);
  const listId = useId();
  return (
    <section className="fetch-column">
      <div className="fetch-column-head">
        <Button
          variant="ghost"
          className="fetch-fold"
          aria-expanded={open}
          aria-controls={listId}
          onClick={onFold}
        >
          <span className="fold-caret" aria-hidden="true" />
          {label} ({group.cards.length})
        </Button>
        <Button
          variant="ghost"
          className="small"
          aria-label={`Select all in ${label}`}
          disabled={busy}
          onClick={() => {
            onMark(keys, true);
          }}
        >
          Select all
        </Button>
        <Button
          variant="ghost"
          className="small"
          aria-label={`Select none in ${label}`}
          disabled={busy}
          onClick={() => {
            onMark(keys, false);
          }}
        >
          None
        </Button>
      </div>
      {open && (
        <ul id={listId} className="fetch-list" aria-label={label}>
          {group.cards.map((card) => (
            <li key={card.key}>
              <label className="option-row">
                <input
                  type="checkbox"
                  aria-label={`${card.key} ${card.title}`}
                  checked={picked.has(card.key)}
                  disabled={busy}
                  onChange={(event) => {
                    onMark([card.key], event.target.checked);
                  }}
                />
                <span className="card-id">{card.key}</span>
                <span className="fetch-title">{card.title}</span>
                {typeof card.assignee === 'string' && <Badge size="sm">@{card.assignee}</Badge>}
                {card.priority !== 'normal' && (
                  <Badge
                    size="sm"
                    tone={PRIORITY_TONE[card.priority]}
                    className={`prio-${card.priority}`}
                  >
                    {PRIORITY_LABELS[card.priority]}
                  </Badge>
                )}
              </label>
            </li>
          ))}
        </ul>
      )}
    </section>
  );
}

// Fetch tickets from another board of the project: tick them by column and bring them here.
export function FetchTicketsDialog({
  board,
  boards,
  onClose,
  onFetched,
}: {
  board: Board;
  boards: readonly Board[];
  onClose: () => void;
  onFetched: (count: number) => void;
}) {
  const sources = fetchSources(board, boards);
  const [chosen, setChosen] = useState<string | null>(null);
  const source = sources.find((entry) => entry.id === chosen) ?? sources[0];
  // the board that was chosen is gone: another one takes its place
  const gone = chosen !== null && source !== undefined && source.id !== chosen;
  const sourceId = source?.id ?? null;
  const [choice, setChoice] = useState(() => fresh(sourceId));
  // another source, chosen or fallen back to, starts the choice over
  if (choice.sourceId !== sourceId) setChoice(fresh(sourceId));
  const cards = useQuery({ ...cardsQuery(sourceId ?? ''), enabled: sourceId !== null });
  const imports = useImportTickets();
  const titleId = useId();
  const tooManyId = useId();
  const groups = groupsOf(cards.data ?? []);
  // what is no longer on the source drops out of the choice
  const keys = groups.flatMap((group) => group.cards.map((card) => card.key));
  const ordered = keys.filter((key) => choice.picked.has(key));
  const tooMany = ordered.length > MAX_FETCHED_TICKETS;
  const busy = imports.isPending;
  const ready = ordered.length > 0 && !tooMany && !busy;

  function mark(marked: readonly string[], on: boolean) {
    const picked = new Set(choice.picked);
    for (const key of marked) {
      if (on) picked.add(key);
      else picked.delete(key);
    }
    setChoice({ ...choice, picked });
  }

  function isOpen(column: Column): boolean {
    return choice.opened[column] ?? !FOLDED_AT_START.includes(column);
  }

  function cancel() {
    if (!busy) onClose();
  }

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!ready) return;
    setChoice({ ...choice, error: null });
    imports.mutate(
      { projectId: board.projectId, boardId: board.id, ticketKeys: ordered },
      {
        onSuccess: (done) => {
          onFetched(done.moved.length);
        },
        onError: (error) => {
          setChoice((now) =>
            now.sourceId === sourceId ? { ...now, error: fetchTicketsProblem(error) } : now,
          );
        },
      },
    );
  }

  return (
    <Dialog
      labelledBy={titleId}
      className="panel db-modal fetch-dialog"
      onSubmit={submit}
      onEscape={cancel}
      backdropDirty={ordered.length > 0}
      backdropPending={busy}
    >
      <h2 id={titleId}>Fetch tickets from another board</h2>
      {source === undefined ? (
        <p className="muted">No other board in this project.</p>
      ) : (
        <>
          <label className="field">
            <span>Source board</span>
            <Select
              value={source.id}
              disabled={busy}
              options={sources.map((entry) => ({ value: entry.id, label: entry.name }))}
              onChange={setChosen}
            />
          </label>
          {gone && (
            <p className="muted" role="status">
              That board is gone; showing {source.name}.
            </p>
          )}
          {cards.isPending && <p className="muted">Loading the tickets...</p>}
          {cards.isError && (
            <Alert
              tone="danger"
              title="Could not load the tickets."
              onRetry={() => {
                void cards.refetch();
              }}
            />
          )}
          {cards.isSuccess && groups.length === 0 && (
            <p className="muted">No tickets on this board.</p>
          )}
          <div className="fetch-columns">
            {groups.map((group) => (
              <ColumnGroup
                key={group.column}
                group={group}
                open={isOpen(group.column)}
                picked={choice.picked}
                busy={busy}
                onFold={() => {
                  setChoice({
                    ...choice,
                    opened: { ...choice.opened, [group.column]: !isOpen(group.column) },
                  });
                }}
                onMark={mark}
              />
            ))}
          </div>
        </>
      )}
      {tooMany && (
        <p id={tooManyId} className="muted">
          {TOO_MANY_MESSAGE}
        </p>
      )}
      <FormError message={choice.error} />
      <div className="actions">
        <Button
          type="submit"
          variant="primary"
          disabled={!ready}
          {...(tooMany ? { 'aria-describedby': tooManyId } : {})}
        >
          Fetch ({ordered.length})
        </Button>
        <Button type="button" disabled={busy} onClick={cancel}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}
