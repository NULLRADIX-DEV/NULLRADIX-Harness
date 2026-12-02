import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import { useRenameBoard } from '../boards/manage';
import type { Board } from '../boards/queries';
import { BOARD_NAME_MAX_LENGTH, boardNameProblem, renameBoardProblem } from './boardMessages';
import { Dialog } from '../../shared/ui/Dialog';

export function RenameBoardDialog({
  board,
  onClose,
  onRenamed,
}: {
  board: Board;
  onClose: () => void;
  onRenamed: (board: Board) => void;
}) {
  const [name, setName] = useState(board.name);
  const rename = useRenameBoard();
  const titleId = useId();
  const trimmed = name.trim();
  const unchanged = trimmed === '' || trimmed === board.name;

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (unchanged || rename.isPending) return;
    rename.mutate({ board, name }, { onSuccess: onRenamed });
  }

  return (
    <Dialog
      labelledBy={titleId}
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={onClose}
      backdropDirty={name !== board.name}
      backdropPending={rename.isPending}
    >
      <h2 id={titleId}>Rename {board.name}</h2>
      <label className="field">
        <span>Name</span>
        <input
          value={name}
          maxLength={BOARD_NAME_MAX_LENGTH}
          autoComplete="off"
          onChange={(event) => {
            setName(event.target.value);
          }}
        />
      </label>
      <FormError message={boardNameProblem(rename.error)} />
      <FormError message={renameBoardProblem(rename.error)} />
      <div className="actions">
        <Button type="submit" variant="primary" disabled={unchanged || rename.isPending}>
          Rename
        </Button>
        <Button type="button" disabled={rename.isPending} onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Dialog>
  );
}
