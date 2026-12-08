import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { Dialog } from '../../shared/ui/Dialog';
import { Select } from '../../shared/ui/Select';
import type { Board } from '../boards/queries';
import type { Ticket } from '../tickets/queries';

export const OTHER_REPOSITORY = 'Runs in another repository';

export interface MoveTarget {
  board: Board;
  disabled: boolean;
}

// The other boards of the ticket's project; a started ticket stays in its repository.
export function moveTargets(ticket: Ticket, boards: readonly Board[]): MoveTarget[] {
  const repository = boards.find((board) => board.id === ticket.boardId)?.repositoryId ?? null;
  return boards
    .filter((board) => board.projectId === ticket.projectId && board.id !== ticket.boardId)
    .map((board) => ({
      board,
      disabled:
        typeof ticket.branch === 'string' &&
        ticket.branch !== '' &&
        (board.repositoryId ?? null) !== repository,
    }));
}

export function MoveTicketDialog({
  ticket,
  targets,
  busy,
  onMove,
  onCancel,
}: {
  ticket: Ticket;
  targets: readonly MoveTarget[];
  busy: boolean;
  onMove: (board: Board) => void;
  onCancel: () => void;
}) {
  const titleId = useId();
  const noteId = useId();
  const [chosen, setChosen] = useState<string | null>(null);
  const enabled = targets.filter((target) => !target.disabled);
  const target =
    enabled.find((each) => each.board.id === chosen) ??
    (enabled.length > 0 ? enabled[0] : undefined);

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (target !== undefined && !busy) onMove(target.board);
  }

  return (
    <Dialog
      labelledBy={titleId}
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={() => {
        if (!busy) onCancel();
      }}
      backdropPending={busy}
    >
      <h2 id={titleId}>Move {ticket.key} to another board</h2>
      {targets.length === 0 ? (
        <p className="muted">No other board in this project.</p>
      ) : (
        <>
          <label className="field">
            <span>Board</span>
            <Select
              value={target?.board.id ?? ''}
              disabled={busy}
              aria-describedby={ticket.branch ? noteId : undefined}
              placeholder="No board can take this ticket"
              options={targets.map((each) => ({
                value: each.board.id,
                label: each.disabled ? `${each.board.name} - ${OTHER_REPOSITORY}` : each.board.name,
                disabled: each.disabled,
              }))}
              onChange={setChosen}
            />
          </label>
          {ticket.branch ? (
            <p id={noteId} className="muted">
              The work of this ticket stays in its repository.
            </p>
          ) : null}
        </>
      )}
      <div className="actions">
        {targets.length > 0 && (
          <Button type="submit" variant="primary" disabled={target === undefined || busy}>
            Move
          </Button>
        )}
        <Button type="button" disabled={busy} onClick={onCancel}>
          {targets.length === 0 ? 'Close' : 'Cancel'}
        </Button>
      </div>
    </Dialog>
  );
}
