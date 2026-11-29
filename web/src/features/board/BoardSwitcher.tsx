import { useQuery } from '@tanstack/react-query';
import { boardsQuery } from '../boards/queries';
import { BoardPicker } from './BoardPicker';
import { ManageBoardsButton } from './ManageBoardsButton';
import { pickBoard } from './boardChoice';
import { chooseBoardId, useBoardChoice } from './useBoardChoice';

// The board choice for a theme shell, with the pencil to manage the boards; the pages follow it.
export function BoardSwitcher() {
  const boards = useQuery(boardsQuery());
  const choice = useBoardChoice();
  const board = boards.data ? pickBoard(boards.data, choice) : undefined;
  return (
    <div className="board-switcher">
      {boards.data && board && (
        <BoardPicker boards={boards.data} value={board.id} onChange={chooseBoardId} />
      )}
      <ManageBoardsButton iconOnly />
    </div>
  );
}
