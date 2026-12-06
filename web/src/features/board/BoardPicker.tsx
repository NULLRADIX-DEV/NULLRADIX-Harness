import { useQuery } from '@tanstack/react-query';
import { useId, useMemo, useRef, useState } from 'react';
import { ChevronDownIcon } from '../../shared/ui/icons';
import '../../shared/ui/select.css';
import type { Board } from '../boards/queries';
import { projectsQuery } from '../projects/queries';
import { BoardPickerPopover } from './BoardPickerPopover';
import { choiceProjects, pickBoard } from './boardChoice';
import './switcher.css';

// The board choice: a trigger showing project and board, and a popover to search and pick.
export function BoardPicker({
  boards,
  value,
  onChange,
}: {
  boards: readonly Board[];
  value: string;
  onChange: (boardId: string) => void;
}) {
  const known = useQuery(projectsQuery());
  const trigger = useRef<HTMLButtonElement>(null);
  const valueId = useId();
  // The trigger while the popover is open.
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  const projects = useMemo(() => choiceProjects(known.data ?? [], boards), [known.data, boards]);
  const shown = pickBoard(boards, value);
  const name = projects.find((project) => project.key === shown?.projectKey)?.name;

  function close(refocus: boolean) {
    setAnchor(null);
    if (refocus) trigger.current?.focus();
  }

  return (
    <div className="select board-pick">
      <button
        ref={trigger}
        type="button"
        className="select-trigger"
        aria-label="Board"
        aria-describedby={valueId}
        aria-haspopup="dialog"
        aria-expanded={anchor !== null}
        title={shown && `${name ?? shown.projectKey} / ${shown.name}`}
        disabled={shown === undefined}
        onClick={(event) => {
          if (anchor) close(true);
          else setAnchor(event.currentTarget);
        }}
      >
        <span id={valueId} className="select-value">
          {shown && (
            <>
              <span className="board-pick-key">{shown.projectKey}</span>
              {' / '}
              {shown.name}
            </>
          )}
        </span>
        <span className="select-chevron">
          <ChevronDownIcon />
        </span>
      </button>
      {anchor && (
        <BoardPickerPopover
          anchor={anchor}
          projects={projects}
          boards={boards}
          shown={shown}
          onChoose={(boardId) => {
            onChange(boardId);
            close(true);
          }}
          onClose={close}
        />
      )}
    </div>
  );
}
