import { useQuery } from '@tanstack/react-query';
import { useEffect, useEffectEvent, useRef, useState } from 'react';
import { useLocation, useSearchParams } from 'react-router';
import { boardsQuery } from '../boards/queries';
import { DispatcherIndicator } from '../dispatcher/DispatcherIndicator';
import { NotesDialog } from '../notes/NotesDialog';
import { BoardColumns } from './BoardColumns';
import { BoardDialogs, type BoardDialogState } from './BoardDialogs';
import { BoardManagerDialog } from './BoardManagerDialog';
import { BoardMenu } from './BoardMenu';
import { BoardPicker } from './BoardPicker';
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
// Opens the new ticket dialog, also on a page already shown; read once, then dropped.
export const NEW_PARAM = 'new';
export const NO_BOARD_NOTICE = 'A ticket needs a board; create a board first.';
export const NEW_WITHOUT_BOARDS_NOTICE =
  'The boards could not be loaded, so no new ticket was started. Try again.';

// A link from outside shows its board without changing the board chosen here.
export interface BoardVisit {
  visitBoard: string;
}

function visitedBoard(state: unknown): string | null {
  if (typeof state !== 'object' || state === null || !('visitBoard' in state)) return null;
  return typeof state.visitBoard === 'string' ? state.visitBoard : null;
}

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
  const location = useLocation();
  // the choice is shared with the board switcher of a theme shell
  const stored = useBoardChoice();
  const [visiting, setVisiting] = useState(() => visitedBoard(location.state));
  // a board chosen anywhere ends the visit
  const [seenStored, setSeenStored] = useState(stored);
  if (stored !== seenStored) {
    setSeenStored(stored);
    setVisiting(null);
  }
  const choice = linkedBoard ?? visiting ?? stored;
  const [creating, setCreating] = useState(false);
  const [dialog, setDialog] = useState<BoardDialogState | null>(null);
  const [managing, setManaging] = useState(false);
  // the first board replaces the button of its dialog
  const refocus = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const [noting, setNoting] = useState(() => searchParams.get(NOTES_PARAM) === '1');
  const [notice, setNotice] = useState<string | null>(null);
  const board = boards.data ? pickBoard(boards.data, choice) : undefined;
  const openKey = searchParams.get(TICKET_PARAM);
  const linkedNotes = searchParams.has(NOTES_PARAM);
  // a new ticket asked for by link waits until the boards are known
  const askedNew = searchParams.get(NEW_PARAM) === '1' && boards.data !== undefined;
  const linkedNew = searchParams.has(NEW_PARAM) && (askedNew || boards.status !== 'pending');
  if (askedNew && board && !creating) setCreating(true);
  if (askedNew && !board && notice !== NO_BOARD_NOTICE) setNotice(NO_BOARD_NOTICE);
  const newFailed = searchParams.get(NEW_PARAM) === '1' && boards.status === 'error';
  if (newFailed && notice !== NEW_WITHOUT_BOARDS_NOTICE) setNotice(NEW_WITHOUT_BOARDS_NOTICE);

  // A link chose the board or a dialog; keep the choice and clear the address.
  useEffect(() => {
    if (linkedBoard === null && !linkedNotes && !linkedNew) return;
    if (linkedBoard !== null) chooseBoardId(linkedBoard);
    const next = new URLSearchParams(searchParams);
    next.delete(BOARD_PARAM);
    next.delete(NOTES_PARAM);
    if (linkedNew) next.delete(NEW_PARAM);
    setSearchParams(next, { replace: true });
  }, [linkedBoard, linkedNotes, linkedNew, searchParams, setSearchParams]);

  // Another board, chosen here or by a theme shell, ends what was open for the old one.
  const boardId = board?.id;
  const shownBoard = useRef(boardId);
  const leaveBoard = useEffectEvent(() => {
    setCreating(false);
    setDialog(null);
    setNoting(false);
    if (openKey !== null) closeTicket();
  });
  useEffect(() => {
    const before = shownBoard.current;
    shownBoard.current = boardId;
    if (before !== undefined && before !== boardId) leaveBoard();
  }, [boardId]);

  useEffect(() => {
    if (!refocus.current || board === undefined) return;
    heading.current?.focus();
    refocus.current = false;
  }, [board]);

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

  function closeTicket() {
    setSearchParams({});
  }

  function choose(id: string) {
    setVisiting(null);
    chooseBoardId(id);
  }

  return (
    <div className="page db-board">
      <div className="db-board-head">
        <h1 ref={heading} tabIndex={-1} className="page-title">
          Board
        </h1>
        {board && boards.data && (
          <BoardPicker boards={boards.data} value={board.id} onChange={choose} />
        )}
        <BoardMenu
          hasBoard={board !== undefined}
          onChoose={(action) => {
            setNotice(null);
            if (action === 'manage') setManaging(true);
            else if (action === 'new')
              setDialog({ kind: 'new', projectId: board?.projectId ?? null });
            else if (board) setDialog({ kind: action, boardId: board.id });
          }}
        />
        <div className="db-board-dispatcher">
          <DispatcherIndicator boardId={board?.id ?? null} />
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
            setDialog({ kind: 'new', projectId: null });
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
      <BoardDialogs
        state={dialog}
        boards={boards.data ?? []}
        onClose={() => {
          setDialog(null);
        }}
        onDone={(message) => {
          refocus.current = board === undefined;
          setNotice(message);
        }}
      />
      {managing && (
        <BoardManagerDialog
          onClose={() => {
            setManaging(false);
          }}
        />
      )}
      {openKey !== null && (
        <TicketPanel key={openKey} ticketKey={openKey} onClose={closeTicket} onOpen={openTicket} />
      )}
    </div>
  );
}
