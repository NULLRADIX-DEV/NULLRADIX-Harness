import { useQuery } from '@tanstack/react-query';
import { useId, useState, type SubmitEvent } from 'react';
import { FolderUnavailableError, canPickFolder, pickFolder } from '../../shared/lib/desktop';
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
import { Dialog } from '../../shared/ui/Dialog';

// A pasted path often carries the quotes of "Copy as path".
export function cleanPath(text: string): string {
  const trimmed = text.trim();
  const quote = trimmed[0];
  if (trimmed.length >= 2 && (quote === '"' || quote === "'") && trimmed.endsWith(quote)) {
    return trimmed.slice(1, -1).trim();
  }
  return trimmed;
}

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
  const [typed, setTyped] = useState<string | null>(null);
  const [pickError, setPickError] = useState<string | null>(null);
  // the shell turned the call down: this window cannot ask for a folder
  const [noPicker, setNoPicker] = useState(false);
  const titleId = useId();
  const hintId = useId();
  const labelId = useId();
  const local = runners.data?.find((runner) => runner.local);
  const checkout = repositories.data
    ?.find((repository) => repository.id === board.repositoryId)
    ?.checkouts.find((each) => each.runnerId === local?.id);
  const bound = typeof board.repositoryId === 'string';
  const path = cleanPath(typed ?? checkout?.path ?? '');
  const busy = set.isPending || clear.isPending;
  const error = set.error ?? clear.error;

  let waiting: string | null = null;
  if (runners.isPending) waiting = 'Looking up this machine...';
  else if (runners.isSuccess && !local)
    waiting = 'The daemon has no local machine to take a folder from.';
  else if (runners.isError)
    waiting = 'This machine could not be loaded, so the folder cannot be set.';
  else if (path === '') waiting = 'Enter the folder to set the repository.';

  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    if (!local || path === '' || busy) return;
    clear.reset();
    set.mutate({ board, runnerId: local.id, path }, { onSuccess: onChanged });
  }

  function remove() {
    set.reset();
    clear.mutate(board, { onSuccess: onChanged });
  }

  function browse() {
    setPickError(null);
    pickFolder(path === '' ? null : path)
      .then((chosen) => {
        if (chosen !== null) setTyped(chosen);
      })
      .catch((failure: unknown) => {
        if (failure instanceof FolderUnavailableError) setNoPicker(true);
        else setPickError(failure instanceof Error ? failure.message : 'The folder dialog failed.');
      });
  }

  return (
    <Dialog
      labelledBy={titleId}
      className="panel db-dialog"
      onSubmit={submit}
      onEscape={onClose}
      backdropDirty={typed !== null && path !== (checkout?.path ?? '')}
      backdropPending={busy}
    >
      <h2 id={titleId}>Repository of {board.name}</h2>
      <p className="db-dialog-hint">
        {bound
          ? `Works in ${board.repositoryName ?? 'a repository'}.`
          : 'No repository yet. Tickets of this board cannot start work without one.'}
      </p>
      <div className="field">
        <span id={labelId}>Folder in the checkout</span>
        <div className="form-row">
          <input
            className="mono"
            value={typed ?? checkout?.path ?? ''}
            placeholder="C:/work/arches"
            autoComplete="off"
            spellCheck={false}
            aria-labelledby={labelId}
            aria-describedby={hintId}
            onChange={(event) => {
              setTyped(event.target.value);
            }}
          />
          {canPickFolder() && !noPicker && (
            <Button type="button" disabled={busy} onClick={browse}>
              Browse...
            </Button>
          )}
        </div>
      </div>
      <p id={hintId} className="field-hint muted">
        {waiting ?? 'Any folder inside the checkout works.'}
      </p>
      <FormError message={pickError} />
      <FormError message={repositoryProblem(error)} />
      <div className="actions">
        <Button type="submit" variant="primary" disabled={busy || waiting !== null}>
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
    </Dialog>
  );
}
