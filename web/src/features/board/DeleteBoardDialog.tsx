import { useQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { settled } from '../../shared/query/settled';
import { FormError } from '../../shared/ui/FormError';
import { useDeleteBoard } from '../boards/manage';
import type { Board } from '../boards/queries';
import { cardsQuery } from '../tickets/queries';
import { deleteBoardProblem, ticketCount } from './boardMessages';
import { Dialog } from '../../shared/ui/Dialog';

// Deleting a board deletes its tickets; open ones only after the person ticks them off.
export function DeleteBoardDialog({
  board,
  onClose,
  onDeleted,
}: {
  board: Board;
  onClose: () => void;
  onDeleted: (board: Board, deletedTickets: number) => void;
}) {
  const tickets = useQuery(cardsQuery(board.id));
  const remove = useDeleteBoard();
  // the tick counts for the number of open tickets it was given for
  const [tickedFor, setTickedFor] = useState<number | null>(null);
  const titleId = useId();
  const bodyId = useId();
  const total = tickets.data?.length;
  const open = board.openTickets;
  const openToo = tickedFor === open;
  const ready = total !== undefined && (open === 0 || openToo);

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!ready || remove.isPending) return;
    void removeBoard();
  }

  // the list drops the board before the call returns: a hook callback would be lost
  async function removeBoard() {
    const deleted = await settled(remove.mutateAsync({ board, deleteOpenTickets: open > 0 }));
    if (deleted !== null) onDeleted(board, deleted.deletedTickets.length);
  }

  return (
    <Dialog
      labelledBy={titleId}
      describedBy={bodyId}
      role="alertdialog"
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={onClose}
    >
      <h2 id={titleId}>Delete {board.name}</h2>
      <div id={bodyId}>
        {tickets.isPending && <p className="muted">Counting the tickets...</p>}
        {tickets.isError && <p className="form-error">Could not count the tickets.</p>}
        {total !== undefined && (
          <p>
            Delete <strong>{board.name}</strong> of {board.projectKey} for good? Its{' '}
            {ticketCount(total)} {total === 1 ? 'goes' : 'go'} with it. This cannot be undone.
          </p>
        )}
      </div>
      {open > 0 && (
        <label className="option-row">
          <input
            type="checkbox"
            checked={openToo}
            onChange={(event) => {
              setTickedFor(event.target.checked ? open : null);
            }}
          />
          <span>
            {open === 1
              ? 'Delete the open ticket too.'
              : `Delete the ${String(open)} open tickets too.`}
          </span>
        </label>
      )}
      <FormError message={deleteBoardProblem(remove.error)} />
      <div className="actions">
        <Button type="submit" variant="danger" disabled={!ready || remove.isPending}>
          Delete board
        </Button>
        <Button type="button" autoFocus disabled={remove.isPending} onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}
