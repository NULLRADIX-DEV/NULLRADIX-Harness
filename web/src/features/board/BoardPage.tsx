import { useQuery } from '@tanstack/react-query';
import { useCallback, useEffect, useEffectEvent, useMemo, useRef, useState } from 'react';
import { useLocation, useSearchParams } from 'react-router';
import { boardsQuery } from '../boards/queries';
import { useBoardCards } from '../tickets/pendingDeletes';
import { usePendingDeleteKeys } from '../tickets/pendingStore';
import { DispatcherIndicator } from '../dispatcher/DispatcherIndicator';
import { DependencyGraphDialog } from '../dependencies/DependencyGraphDialog';
import { DispatcherOverview } from '../dispatcher/DispatcherOverview';
import { NotesDialog } from '../notes/NotesDialog';
import { BoardColumns } from './BoardColumns';
import { BoardFilterBar } from './BoardFilterBar';
import { filterCards, NO_FILTER, readFilter, writeFilter, type BoardFilter } from './boardFilter';
import { BoardDialogs, type BoardDialogState } from './BoardDialogs';
import { BoardManagerDialog } from './BoardManagerDialog';
import { BoardMenu } from './BoardMenu';
import { BoardPicker } from './BoardPicker';
import { fetchSources } from './fetchSources';
import { pickBoard } from './boardChoice';
import { chooseBoardId, useBoardChoice } from './useBoardChoice';
import { NewTicketDialog, type TicketPrefill } from './NewTicketDialog';
import { TicketPanel } from './TicketPanel';
import { columnNeighbours } from './columnNeighbours';
import './board.css';
import { Alert } from '../../shared/ui/Alert';
import { Skeleton, SkeletonGroup } from '../../shared/ui/Skeleton';
import { Button } from '../../shared/ui/Button';
import { IconButton } from '../../shared/ui/IconButton';
import { Segmented } from '../../shared/ui/Segmented';
import { useShortcut } from '../palette/shortcuts';
import { DENSITIES, DENSITY_LABELS, useDensity, useSetDensity } from './density';

export const NOTICE_MS = 4000;
export const TICKET_PARAM = 'ticket';
// A comment of the open ticket the panel scrolls to; it goes with the ticket.
export const COMMENT_PARAM = 'comment';
// With `notes`, the number of the note the dialog shows; read once, then dropped.
export const NOTE_PARAM = 'note';
// Opens the page on this board; read once, then dropped from the address.
export const BOARD_PARAM = 'board';
// Opens the notes dialog of the board; read once, then dropped from the address.
export const NOTES_PARAM = 'notes';
// Opens the new ticket dialog, also on a page already shown; read once, then dropped.
export const NEW_PARAM = 'new';
// Open the new board dialog and the dispatcher overview the same way.
export const NEW_BOARD_PARAM = 'newBoard';
export const OVERVIEW_PARAM = 'overview';
// Opens the repository dialog of the shown board the same way.
export const REPOSITORY_PARAM = 'repository';
// Opens the tickets from text dialog of the shown board the same way.
export const FROM_TEXT_PARAM = 'fromText';
const DIALOG_PARAMS = [
  NEW_PARAM,
  NOTES_PARAM,
  NEW_BOARD_PARAM,
  OVERVIEW_PARAM,
  REPOSITORY_PARAM,
  FROM_TEXT_PARAM,
] as const;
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
  const density = useDensity();
  const setDensity = useSetDensity();
  useShortcut({
    keys: 'd',
    label: 'Switch between comfortable and compact cards',
    group: 'Board',
    run: () => {
      setDensity(density === 'compact' ? 'comfortable' : 'compact');
    },
  });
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
  const [prefill, setPrefill] = useState<TicketPrefill | null>(null);
  const [dialog, setDialog] = useState<BoardDialogState | null>(null);
  const [managing, setManaging] = useState(false);
  // the first board replaces the button of its dialog
  const refocus = useRef(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const [noting, setNoting] = useState(false);
  const [noteNumber, setNoteNumber] = useState<number | null>(null);
  const [overview, setOverview] = useState(false);
  const [graphing, setGraphing] = useState(false);
  const [notice, setNotice] = useState<string | null>(null);
  const board = boards.data ? pickBoard(boards.data, choice) : undefined;
  // a ticket waiting to be deleted has no panel, however the address came to name it
  const hidden = usePendingDeleteKeys();
  const requested = searchParams.get(TICKET_PARAM);
  const openKey = requested !== null && hidden.has(requested) ? null : requested;
  const filter = useMemo(() => readFilter(searchParams), [searchParams]);
  const setFilter = useCallback(
    (next: BoardFilter) => {
      setSearchParams((prev) => writeFilter(prev, next), { replace: true });
    },
    [setSearchParams],
  );
  const cards = useBoardCards(board?.id ?? '', board !== undefined);
  const visible = useMemo(
    () => (cards.data ? filterCards(cards.data, filter) : undefined),
    [cards.data, filter],
  );
  // a ticket the filter hides keeps the neighbours of the whole column
  const inView = visible?.some((card) => card.key === openKey) === true;
  const neighbours = columnNeighbours(inView ? visible : cards.data, openKey);
  // a dialog asked for by link waits until the boards are known, then opens once per visit
  const [opened, setOpened] = useState<string | null>(null);
  const asked = (param: string) => searchParams.get(param) === '1' && boards.data !== undefined;
  const linked = DIALOG_PARAMS.filter(
    (param) => searchParams.has(param) && (asked(param) || boards.status !== 'pending'),
  );
  if (opened !== location.key && DIALOG_PARAMS.some(asked)) {
    setOpened(location.key);
    if (asked(NEW_PARAM) && board) setCreating(true);
    if (asked(NEW_PARAM) && !board) setNotice(NO_BOARD_NOTICE);
    if (asked(NOTES_PARAM) && board) {
      setNoting(true);
      const number = Number(searchParams.get(NOTE_PARAM));
      setNoteNumber(Number.isSafeInteger(number) && number > 0 ? number : null);
    }
    if (asked(NEW_BOARD_PARAM)) setDialog({ kind: 'new', projectId: board?.projectId ?? null });
    if (asked(OVERVIEW_PARAM)) setOverview(true);
    if (asked(REPOSITORY_PARAM) && board) setDialog({ kind: 'repository', boardId: board.id });
    if (asked(FROM_TEXT_PARAM) && board) setDialog({ kind: 'drafts', boardId: board.id });
  }
  const newFailed = searchParams.get(NEW_PARAM) === '1' && boards.status === 'error';
  if (newFailed && notice !== NEW_WITHOUT_BOARDS_NOTICE) setNotice(NEW_WITHOUT_BOARDS_NOTICE);
  const linkedKey = linked.join(',');

  // A link chose the board or a dialog; keep the choice and clear the address.
  useEffect(() => {
    if (linkedBoard === null && linkedKey === '') return;
    if (linkedBoard !== null) chooseBoardId(linkedBoard);
    const next = new URLSearchParams(searchParams);
    next.delete(BOARD_PARAM);
    for (const param of linkedKey.split(',')) next.delete(param);
    // the note number waits for its dialog, which opens once the boards are known
    if (linkedKey.split(',').includes(NOTES_PARAM)) next.delete(NOTE_PARAM);
    setSearchParams(next, { replace: true });
  }, [linkedBoard, linkedKey, searchParams, setSearchParams]);

  // Another board, chosen here or by a theme shell, ends what was open for the old one.
  const boardId = board?.id;
  const shownBoard = useRef(boardId);
  const leaveBoard = useEffectEvent(() => {
    setCreating(false);
    setPrefill(null);
    setDialog(null);
    setNoting(false);
    setGraphing(false);
    // one change of the address: two would both start from the old one, and the last would win
    setSearchParams(
      (prev) => {
        const next = writeFilter(prev, NO_FILTER);
        next.delete(TICKET_PARAM);
        next.delete(COMMENT_PARAM);
        return next;
      },
      { replace: true },
    );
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
    setSearchParams((prev) => {
      const next = new URLSearchParams(prev);
      next.set(TICKET_PARAM, key);
      next.delete(COMMENT_PARAM);
      return next;
    });
  }

  function closeTicket(replace = false) {
    setSearchParams(
      (prev) => {
        const next = new URLSearchParams(prev);
        next.delete(TICKET_PARAM);
        next.delete(COMMENT_PARAM);
        return next;
      },
      { replace },
    );
  }

  function choose(id: string) {
    setVisiting(null);
    chooseBoardId(id);
  }

  return (
    <div className="page db-board">
      <div className="db-board-head">
        <h1
          ref={heading}
          tabIndex={-1}
          className="page-title"
          aria-label={board ? `${board.projectKey} board` : undefined}
        >
          {board ? board.projectKey : 'Board'}
        </h1>
        {board && boards.data && (
          <BoardPicker boards={boards.data} value={board.id} onChange={choose} />
        )}
        <BoardMenu
          hasBoard={board !== undefined}
          canFetch={board !== undefined && fetchSources(board, boards.data ?? []).length > 0}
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
          disabled={!board}
          onClick={() => {
            setGraphing(true);
          }}
        >
          Dependencies
        </Button>
        <IconButton
          icon="add"
          label="New ticket"
          shortcut="C"
          type="button"
          variant="primary"
          disabled={!board}
          onClick={() => {
            setNotice(null);
            setCreating(true);
          }}
        />
      </div>
      {notice !== null && (
        <div className="banner info" role="status">
          {notice}
        </div>
      )}
      {boards.status === 'pending' && (
        <SkeletonGroup label="boards">
          <Skeleton variant="block" height="48px" />
        </SkeletonGroup>
      )}
      {boards.status === 'error' && (
        <Alert
          tone="danger"
          title="Could not load the boards."
          onRetry={() => {
            void boards.refetch();
          }}
        />
      )}
      {boards.data?.length === 0 && (
        <NoBoard
          onCreate={() => {
            setNotice(null);
            setDialog({ kind: 'new', projectId: null });
          }}
        />
      )}
      {board && (
        <div className="db-toolbar-row">
          <BoardFilterBar filter={filter} cards={cards.data} onChange={setFilter} />
          <Segmented
            label="Card density"
            value={density}
            options={DENSITIES.map((value) => ({ value, label: DENSITY_LABELS[value] }))}
            onChange={setDensity}
          />
        </div>
      )}
      {board && (
        <BoardColumns
          board={board}
          openKey={openKey}
          onOpen={openTicket}
          filter={filter}
          onClearFilter={() => {
            setFilter(NO_FILTER);
          }}
          onMore={(next) => {
            setNotice(null);
            setPrefill(next);
            setCreating(true);
          }}
        />
      )}
      {creating && board && (
        <NewTicketDialog
          board={board}
          prefill={prefill}
          onClose={() => {
            setCreating(false);
            setPrefill(null);
          }}
          onCreated={(ticket) => {
            setCreating(false);
            setPrefill(null);
            setNotice(`${ticket.key} created.`);
          }}
        />
      )}
      {noting && board && (
        <NotesDialog
          board={board}
          shownNumber={noteNumber}
          onClose={() => {
            setNoting(false);
          }}
          onOpenTicket={(key) => {
            setNoting(false);
            openTicket(key);
          }}
        />
      )}
      {graphing && board && (
        <DependencyGraphDialog
          projectId={board.projectId}
          scopes={[{ label: 'Board', scope: { kind: 'board', boardId: board.id } }]}
          onClose={() => {
            setGraphing(false);
          }}
          onOpenTicket={(key) => {
            setGraphing(false);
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
      {overview && (
        <DispatcherOverview
          boardId={board?.id ?? null}
          onClose={() => {
            setOverview(false);
          }}
        />
      )}
      {managing && (
        <BoardManagerDialog
          onClose={() => {
            setManaging(false);
          }}
        />
      )}
      {openKey !== null && (
        <TicketPanel
          key={openKey}
          ticketKey={openKey}
          commentId={searchParams.get(COMMENT_PARAM)}
          neighbours={neighbours}
          onClose={() => {
            closeTicket();
          }}
          onRemoved={() => {
            closeTicket(true);
          }}
          onOpen={openTicket}
        />
      )}
    </div>
  );
}
