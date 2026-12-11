import { SpecsDialog } from '../docs/progress/SpecsDialog';
import type { Board } from '../boards/queries';
import { BoardRepositoryDialog } from './BoardRepositoryDialog';
import { ticketCount } from './boardMessages';
import { DeleteBoardDialog } from './DeleteBoardDialog';
import { FetchTicketsDialog } from './FetchTicketsDialog';
import { NewBoardDialog } from './NewBoardDialog';
import { RenameBoardDialog } from './RenameBoardDialog';
import { TicketDraftDialog } from '../ticketDrafts/TicketDraftDialog';
import { chooseBoardId } from './useBoardChoice';

export type BoardDialogState =
  | { kind: 'new'; projectId: string | null }
  | { kind: 'rename' | 'repository' | 'fetch' | 'drafts' | 'specs' | 'delete'; boardId: string };

// The dialog of one board change. A new board becomes the shown one.
export function BoardDialogs({
  state,
  boards,
  onClose,
  onDone,
}: {
  state: BoardDialogState | null;
  boards: readonly Board[];
  onClose: () => void;
  onDone: (message: string) => void;
}) {
  if (state === null) return null;
  if (state.kind === 'new') {
    return (
      <NewBoardDialog
        currentProjectId={state.projectId}
        onClose={onClose}
        onCreated={(created) => {
          chooseBoardId(created.id);
          onClose();
          onDone(`Board ${created.name} created. Set its repository to start work.`);
        }}
      />
    );
  }
  const board = boards.find((entry) => entry.id === state.boardId);
  if (board === undefined) return null;
  switch (state.kind) {
    case 'rename':
      return (
        <RenameBoardDialog
          board={board}
          onClose={onClose}
          onRenamed={(renamed) => {
            onClose();
            onDone(`Board renamed to ${renamed.name}.`);
          }}
        />
      );
    case 'repository':
      return (
        <BoardRepositoryDialog
          board={board}
          onClose={onClose}
          onChanged={(changed) => {
            onClose();
            onDone(
              typeof changed.repositoryId === 'string'
                ? `Repository of ${changed.name} set.`
                : `Repository of ${changed.name} removed.`,
            );
          }}
        />
      );
    case 'fetch':
      return (
        <FetchTicketsDialog
          board={board}
          boards={boards}
          onClose={onClose}
          onFetched={(count) => {
            onClose();
            onDone(`${ticketCount(count)} fetched.`);
          }}
        />
      );
    case 'drafts':
      return <TicketDraftDialog board={board} onClose={onClose} />;
    case 'specs':
      return <SpecsDialog board={board} onClose={onClose} />;
    case 'delete':
      return (
        <DeleteBoardDialog
          board={board}
          onClose={onClose}
          onDeleted={(deleted, tickets) => {
            onClose();
            onDone(`Board ${deleted.name} deleted with ${ticketCount(tickets)}.`);
          }}
        />
      );
  }
}
