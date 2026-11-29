import { useQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { Button } from '../../shared/ui/Button';
import { FormError } from '../../shared/ui/FormError';
import {
  repositoriesQuery,
  runnersQuery,
  useClearBoardRepository,
  useSetBoardRepository,
} from '../boards/manage';
import type { Board } from '../boards/queries';
import { repositoryProblem } from './boardMessages';
import { Modal } from './Modal';

// The repository a board's work happens in: the folder of its checkout on this machine.
export function BoardRepositoryDialog({
  board,
  onClose,
  onChanged,
}: {
  board: Board;
  onClose: () => void;
  onChanged: (board: Board) => void;
}) {
  const runners = useQuery(runnersQuery());
  const repositories = useQuery(repositoriesQuery());
  const set = useSetBoardRepository();
  const clear = useClearBoardRepository();
  const [path, setPath] = useState('');
  const titleId = useId();
  const local = runners.data?.find((runner) => runner.local);
  const checkout = repositories.data
    ?.find((repository) => repository.id === board.repositoryId)
    ?.checkouts.find((each) => each.runnerId === local?.id);
  const bound = typeof board.repositoryId === 'string';
  const busy = set.isPending || clear.isPending;
  const error = set.error ?? clear.error;

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!local || path.trim() === '' || busy) return;
    clear.reset();
    set.mutate({ board, runnerId: local.id, path: path.trim() }, { onSuccess: onChanged });
  }

  function remove() {
    set.reset();
    clear.mutate(board, { onSuccess: onChanged });
  }

  return (
    <Modal labelledBy={titleId} className="panel db-dialog" onSubmit={submit} onEscape={onClose}>
      <h2 id={titleId}>Repository of {board.name}</h2>
      <p className="db-dialog-hint">
        {bound
          ? `Works in ${board.repositoryName ?? 'a repository'}${checkout ? ` at ${checkout.path}` : ''}.`
          : 'No repository yet. Tickets of this board cannot start work without one.'}
      </p>
      {runners.isError && <p className="form-error">Could not load the machine.</p>}
      <label className="field">
        <span>Folder in the checkout</span>
        <input
          className="mono"
          value={path}
          placeholder="C:/work/arches"
          autoComplete="off"
          spellCheck={false}
          onChange={(event) => {
            setPath(event.target.value);
          }}
        />
      </label>
      <FormError message={repositoryProblem(error)} />
      <div className="actions">
        <Button type="submit" variant="primary" disabled={busy || !local || path.trim() === ''}>
          Set repository
        </Button>
        {bound && (
          <Button type="button" variant="danger" disabled={busy} onClick={remove}>
            Remove repository
          </Button>
        )}
        <Button type="button" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
      </div>
    </Modal>
  );
}
