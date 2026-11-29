import { useQuery } from '@tanstack/react-query';
import { useEffect, useEffectEvent, useRef, useState } from 'react';
import { useSearchParams } from 'react-router';
import { boardsQuery } from '../boards/queries';
import { DispatcherIndicator } from '../dispatcher/DispatcherIndicator';
import { NotesDialog } from '../notes/NotesDialog';
import { BoardColumns } from './BoardColumns';
import { BoardMenu, type BoardAction } from './BoardMenu';
import { BoardPicker } from './BoardPicker';
import { BoardRepositoryDialog } from './BoardRepositoryDialog';
import { ticketCount } from './boardMessages';
import { DeleteBoardDialog } from './DeleteBoardDialog';
import { NewBoardDialog } from './NewBoardDialog';
import { RenameBoardDialog } from './RenameBoardDialog';
import { pickBoard } from './boardChoice';
import { chooseBoardId, useBoardChoice } from './useBoardChoice';
import { NewTicketDialog } from './NewTicketDialog';
import { TicketPanel } from './TicketPanel';
import './board.css';
import { Button } from '../../shared/ui/Button';

export const NOTICE_MS = 4000;
export const TICKET_PARAM = 'ticket';
// Opens the page on this board; read once, then dropped from the address.
export const BOARD_PARAM = 'board';
// Opens the notes dialog of the board; read once, then dropped from the address.
export const NOTES_PARAM = 'notes';

function NoBoard({ onCreate }: { onCreate: () => void }) {
  return (
    <div className="state empty">
      <h2>No board yet</h2>
      <p>A board holds the tickets of a project. Make the first one here.</p>
      <Button type="button" variant="primary" onClick={onCreate}>
        New board
      </Button>
    </div>
  );
}

export function BoardPage() {
  const boards = useQuery(boardsQuery());
  const [searchParams, setSearchParams] = useSearchParams();
  const linkedBoard = searchParams.get(BOARD_PARAM);
  // the choice is shared with the board switcher of a theme shell
  const stored = useBoardChoice();
  const choice = linkedBoard ?? stored;
  const [creating, setCreating] = useState(false);
  const [managing, setManaging] = useState<BoardAction | null>(null);
  const [noting, setNoting] = useState(() => searchParams.get(NOTES_PARAM) === '1');
  const [notice, setNotice] = useState<string | null>(null);
  const board = boards.data ? pickBoard(boards.data, choice) : undefined;
  const openKey = searchParams.get(TICKET_PARAM);
  const linkedNotes = searchParams.has(NOTES_PARAM);

  // An inbox link chose the board and the dialog; keep the choice and clear the address.
  useEffect(() => {
    if (linkedBoard === null && !linkedNotes) return;
    if (linkedBoard !== null) chooseBoardId(linkedBoard);
    const next = new URLSearchParams(searchParams);
    next.delete(BOARD_PARAM);
    next.delete(NOTES_PARAM);
    setSearchParams(next, { replace: true });
  }, [linkedBoard, linkedNotes, searchParams, setSearchParams]);

  // Another board, chosen here or by a theme shell, ends what was open for the old one.
  const boardId = board?.id;
  const shownBoard = useRef(boardId);
  const leaveBoard = useEffectEvent(() => {
    setCreating(false);
    setManaging(null);
    setNoting(false);
    if (openKey !== null) closeTicket();
  });
  useEffect(() => {
    const before = shownBoard.current;
    shownBoard.current = boardId;
    if (before !== undefined && before !== boardId) leaveBoard();
  }, [boardId]);

  useEffect(() => {
    if (notice === null) return;
    const timer = setTimeout(() => {
      setNotice(null);
    }, NOTICE_MS);
    return () => {
      clearTimeout(timer);
    };
  }, [notice]);

  function openTicket(key: string) {
    setSearchParams({ [TICKET_PARAM]: key });
  }

  function closeManaging() {
    setManaging(null);
  }

  function closeTicket() {
    setSearchParams({});
  }

  return (
    <div className="page db-board">
      <div className="db-board-head">
        <h1 className="page-title">Board</h1>
        {board && boards.data && (
          <BoardPicker boards={boards.data} value={board.id} onChange={chooseBoardId} />
        )}
        <BoardMenu
          hasBoard={board !== undefined}
          onChoose={(action) => {
            setNotice(null);
            setManaging(action);
          }}
        />
        <div className="db-board-dispatcher">
          <DispatcherIndicator />
        </div>
        <Button
          type="button"
          disabled={!board}
          onClick={() => {
            setNoting(true);
          }}
        >
          Notes
        </Button>
        <Button
          type="button"
          variant="primary"
          disabled={!board}
          onClick={() => {
            setNotice(null);
            setCreating(true);
          }}
        >
          New ticket
        </Button>
      </div>
      {notice !== null && (
        <div className="banner info" role="status">
          {notice}
        </div>
      )}
      {boards.status === 'pending' && <p className="muted">Loading boards...</p>}
      {boards.status === 'error' && <p className="form-error">Could not load the boards.</p>}
      {boards.data?.length === 0 && (
        <NoBoard
          onCreate={() => {
            setNotice(null);
            setManaging('new');
          }}
        />
      )}
      {board && <BoardColumns board={board} onOpen={openTicket} />}
      {creating && board && (
        <NewTicketDialog
          board={board}
          onClose={() => {
            setCreating(false);
          }}
          onCreated={(ticket) => {
            setCreating(false);
            setNotice(`${ticket.key} created.`);
          }}
        />
      )}
      {noting && board && (
        <NotesDialog
          board={board}
          onClose={() => {
            setNoting(false);
          }}
          onOpenTicket={(key) => {
            setNoting(false);
            openTicket(key);
          }}
        />
      )}
      {managing === 'new' && (
        <NewBoardDialog
          currentProjectId={board?.projectId ?? null}
          onClose={closeManaging}
          onCreated={(created) => {
            chooseBoardId(created.id);
            setManaging(null);
            setNotice(
              `Board ${created.name} created. Set its repository under Boards to start work.`,
            );
          }}
        />
      )}
      {managing === 'rename' && board && (
        <RenameBoardDialog
          board={board}
          onClose={closeManaging}
          onRenamed={(renamed) => {
            setManaging(null);
            setNotice(`Board renamed to ${renamed.name}.`);
          }}
        />
      )}
      {managing === 'repository' && board && (
        <BoardRepositoryDialog
          board={board}
          onClose={closeManaging}
          onChanged={(changed) => {
            setManaging(null);
            setNotice(
              typeof changed.repositoryId === 'string'
                ? `Repository of ${changed.name} set.`
                : `Repository of ${changed.name} removed.`,
            );
          }}
        />
      )}
      {managing === 'delete' && board && (
        <DeleteBoardDialog
          board={board}
          onClose={closeManaging}
          onDeleted={(deleted, tickets) => {
            setManaging(null);
            setNotice(`Board ${deleted.name} deleted with ${ticketCount(tickets)}.`);
          }}
        />
      )}
      {openKey !== null && (
        <TicketPanel key={openKey} ticketKey={openKey} onClose={closeTicket} onOpen={openTicket} />
      )}
    </div>
  );
}
