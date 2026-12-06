import {
  useEffect,
  useEffectEvent,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type CSSProperties,
  type FocusEvent,
  type KeyboardEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { POPOVER_CLASS } from '../../shared/ui/popover';
import type { Board } from '../boards/queries';
import { matchBoards, type ChoiceProject } from './boardChoice';
import './switcher.css';

// Window margin, gap to the trigger and widest popover.
const MARGIN = 16;
const GAP = 4;
const WIDTH = 480;

// Below the trigger, or above when there is more room, kept inside the window.
function placement(anchor: HTMLElement): CSSProperties {
  const rect = anchor.getBoundingClientRect();
  const width = Math.min(WIDTH, window.innerWidth - 2 * MARGIN);
  const left = Math.max(MARGIN, Math.min(rect.left, window.innerWidth - width - MARGIN));
  const below = window.innerHeight - rect.bottom - GAP - MARGIN;
  const above = rect.top - GAP - MARGIN;
  if (above > below) {
    return { left, width, bottom: window.innerHeight - rect.top + GAP, maxHeight: above };
  }
  return { left, width, top: rect.bottom + GAP, maxHeight: below };
}

// Moves the focus to the next or previous button of a list, around its ends.
function stepFocus(list: HTMLElement | null, step: 1 | -1) {
  const items = Array.from(list?.querySelectorAll('button') ?? []);
  if (items.length === 0) return;
  const at = items.findIndex((item) => item === document.activeElement);
  items.at((at + step) % items.length)?.focus();
}

function countText(total: number): string {
  return `${String(total)} ${total === 1 ? 'board' : 'boards'}`;
}

export interface BoardPickerPopoverProps {
  anchor: HTMLElement;
  projects: readonly ChoiceProject[];
  boards: readonly Board[];
  shown: Board | undefined;
  onChoose: (boardId: string) => void;
  // Whether the focus goes back to the trigger.
  onClose: (refocus: boolean) => void;
}

// Search over projects and boards, projects on the left and the boards of one of them on the right.
export function BoardPickerPopover({
  anchor,
  projects,
  boards,
  shown,
  onChoose,
  onClose,
}: BoardPickerPopoverProps) {
  const ids = useId();
  const projectsId = `${ids}-projects`;
  const boardsId = `${ids}-boards`;
  const root = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const projectList = useRef<HTMLUListElement>(null);
  const boardList = useRef<HTMLUListElement>(null);
  const [query, setQuery] = useState('');
  const [preview, setPreview] = useState(shown?.projectKey);
  const [place, setPlace] = useState<CSSProperties>({});
  const matches = matchBoards(projects, boards, query);
  const active = matches.find((match) => match.project.key === preview) ?? matches[0];
  // The board column keeps the height of the project with the most boards.
  const rows = matches.reduce((most, match) => Math.max(most, match.boards.length), 1);

  useLayoutEffect(() => {
    function reposition() {
      setPlace(placement(anchor));
    }
    function follow(event: Event) {
      const target = event.target;
      if (!(target instanceof Node && root.current?.contains(target))) reposition();
    }
    reposition();
    window.addEventListener('resize', reposition);
    window.addEventListener('scroll', follow, true);
    return () => {
      window.removeEventListener('resize', reposition);
      window.removeEventListener('scroll', follow, true);
    };
  }, [anchor]);

  // The search takes the focus on open and again when a live update removes the focused item.
  useEffect(() => {
    if (!root.current?.contains(document.activeElement)) search.current?.focus();
  }, [boards, projects]);

  const dismiss = useEffectEvent(onClose);
  useEffect(() => {
    let pressedOutside = false;
    function outside(event: Event): boolean {
      const target = event.target;
      return target instanceof Node && !root.current?.contains(target) && !anchor.contains(target);
    }
    function press(event: PointerEvent) {
      pressedOutside = outside(event);
    }
    function click(event: MouseEvent) {
      const dismissed = pressedOutside && outside(event);
      pressedOutside = false;
      if (dismissed) dismiss(true);
    }
    document.addEventListener('pointerdown', press, true);
    document.addEventListener('click', click, true);
    return () => {
      document.removeEventListener('pointerdown', press, true);
      document.removeEventListener('click', click, true);
    };
  }, [anchor]);

  function onRootKey(event: KeyboardEvent<HTMLDivElement>) {
    if (event.key !== 'Escape') return;
    // a dialog or panel around the trigger closes only on the next Escape
    event.preventDefault();
    event.stopPropagation();
    onClose(true);
  }

  function onFocusLeave(event: FocusEvent<HTMLDivElement>) {
    const next = event.relatedTarget;
    if (!(next instanceof Node)) return;
    if (!event.currentTarget.contains(next) && !anchor.contains(next)) onClose(false);
  }

  function onSearchKey(event: KeyboardEvent<HTMLInputElement>) {
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      projectList.current?.querySelector('button')?.focus();
    } else if (event.key === 'Enter') {
      event.preventDefault();
      const first = active?.boards[0];
      if (first) onChoose(first.id);
    }
  }

  function onProjectKey(event: KeyboardEvent<HTMLUListElement>) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      stepFocus(projectList.current, event.key === 'ArrowDown' ? 1 : -1);
    } else if (event.key === 'ArrowRight') {
      event.preventDefault();
      boardList.current?.querySelector('button')?.focus();
    }
  }

  function onBoardKey(event: KeyboardEvent<HTMLUListElement>) {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
      event.preventDefault();
      stepFocus(boardList.current, event.key === 'ArrowDown' ? 1 : -1);
    } else if (event.key === 'ArrowLeft') {
      event.preventDefault();
      projectList.current?.querySelector<HTMLElement>('.is-previewed')?.focus();
    }
  }

  return createPortal(
    <div
      ref={root}
      role="dialog"
      aria-label="Choose board"
      className={`board-pop ${POPOVER_CLASS}`}
      style={place}
      onKeyDown={onRootKey}
      onBlur={onFocusLeave}
    >
      <input
        ref={search}
        type="search"
        className="board-pop-search"
        aria-label="Search projects and boards"
        placeholder="Search projects and boards"
        autoComplete="off"
        value={query}
        onChange={(event) => {
          setQuery(event.target.value);
        }}
        onKeyDown={onSearchKey}
      />
      {active === undefined ? (
        <p className="board-pop-empty">Nothing found.</p>
      ) : (
        <div className="board-pop-cols">
          <div className="board-pop-col">
            <span id={projectsId} className="board-pop-title">
              Projects
            </span>
            <ul
              ref={projectList}
              className="board-pop-list"
              aria-labelledby={projectsId}
              onKeyDown={onProjectKey}
            >
              {matches.map(({ project, boards: own, total }) => {
                const previewed = project.key === active.project.key;
                const first = own[0];
                return (
                  <li key={project.key}>
                    <button
                      type="button"
                      className={previewed ? 'board-pop-item is-previewed' : 'board-pop-item'}
                      aria-current={project.key === shown?.projectKey ? 'true' : undefined}
                      tabIndex={previewed ? 0 : -1}
                      title={project.name}
                      onFocus={() => {
                        setPreview(project.key);
                      }}
                      onMouseEnter={() => {
                        setPreview(project.key);
                      }}
                      onClick={() => {
                        if (first) onChoose(first.id);
                      }}
                    >
                      <span className="board-pop-key">{project.key}</span>{' '}
                      {project.name !== project.key && (
                        <>
                          <span className="board-pop-name">{project.name}</span>{' '}
                        </>
                      )}
                      <span className="board-pop-count" aria-hidden="true">
                        {total}
                      </span>
                      <span className="visually-hidden">{countText(total)}</span>
                    </button>
                  </li>
                );
              })}
            </ul>
          </div>
          <div className="board-pop-col">
            <span id={boardsId} className="board-pop-title">
              Boards in {active.project.key}
            </span>
            <div className="board-pop-boards" style={{ '--board-rows': rows } as CSSProperties}>
              {active.boards.length === 0 ? (
                <p className="board-pop-none">No board yet. Create one under Manage boards.</p>
              ) : (
                <ul
                  ref={boardList}
                  className="board-pop-list"
                  aria-labelledby={boardsId}
                  onKeyDown={onBoardKey}
                >
                  {active.boards.map((board, at) => (
                    <li key={board.id}>
                      <button
                        type="button"
                        className="board-pop-item board-pop-board"
                        aria-current={board.id === shown?.id ? 'true' : undefined}
                        tabIndex={at === 0 ? 0 : -1}
                        title={board.name}
                        onClick={() => {
                          onChoose(board.id);
                        }}
                      >
                        <span className="board-pop-name">{board.name}</span>{' '}
                        <span className="board-pop-meta">
                          {board.ownerName} - {board.openTickets} open
                        </span>
                      </button>
                    </li>
                  ))}
                </ul>
              )}
            </div>
          </div>
        </div>
      )}
    </div>,
    document.body,
  );
}
