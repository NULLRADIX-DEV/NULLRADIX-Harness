import { useEffect, useRef, useState } from 'react';

export type BoardAction = 'new' | 'rename' | 'repository' | 'delete';

const ITEMS: readonly { action: BoardAction; label: string; needsBoard: boolean }[] = [
  { action: 'new', label: 'New board', needsBoard: false },
  { action: 'rename', label: 'Rename board', needsBoard: true },
  { action: 'repository', label: 'Repository', needsBoard: true },
  { action: 'delete', label: 'Delete board', needsBoard: true },
];

// The ways to change the boards; the items of the shown board wait for one to exist.
export function BoardMenu({
  hasBoard,
  onChoose,
}: {
  hasBoard: boolean;
  onChoose: (action: BoardAction) => void;
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    if (!open) return undefined;
    function outside(event: PointerEvent) {
      if (event.target instanceof Node && !root.current?.contains(event.target)) setOpen(false);
    }
    document.addEventListener('pointerdown', outside);
    return () => {
      document.removeEventListener('pointerdown', outside);
    };
  }, [open]);

  return (
    <div
      ref={root}
      className="db-board-menu"
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || !open) return;
        event.stopPropagation();
        setOpen(false);
        trigger.current?.focus();
      }}
    >
      <button
        ref={trigger}
        type="button"
        className="btn"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => {
          setOpen(!open);
        }}
      >
        Boards
      </button>
      {open && (
        <div className="db-board-menu-list" role="menu" aria-label="Boards">
          {ITEMS.map(({ action, label, needsBoard }) => (
            <button
              key={action}
              type="button"
              role="menuitem"
              className="btn"
              disabled={needsBoard && !hasBoard}
              onClick={() => {
                setOpen(false);
                // the dialog hands the focus back to the button once it closes
                trigger.current?.focus();
                onChoose(action);
              }}
            >
              {label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
