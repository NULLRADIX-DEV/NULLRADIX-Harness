import { useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { Button } from '../../shared/ui/Button';

export type BoardAction =
  'new' | 'rename' | 'repository' | 'fetch' | 'drafts' | 'specs' | 'delete' | 'manage';

const ITEMS: readonly {
  action: BoardAction;
  label: string;
  needsBoard: boolean;
  needsSource?: boolean;
}[] = [
  { action: 'new', label: 'New board', needsBoard: false },
  { action: 'rename', label: 'Rename board', needsBoard: true },
  { action: 'repository', label: 'Repository', needsBoard: true },
  {
    action: 'fetch',
    label: 'Fetch tickets from another board',
    needsBoard: true,
    needsSource: true,
  },
  { action: 'drafts', label: 'Tickets from text', needsBoard: true },
  { action: 'specs', label: 'Specs', needsBoard: true },
  { action: 'delete', label: 'Delete board', needsBoard: true },
  { action: 'manage', label: 'All boards', needsBoard: false },
];

// The ways to change the boards; the items of the shown board wait for one to exist.
export function BoardMenu({
  hasBoard,
  canFetch,
  onChoose,
}: {
  hasBoard: boolean;
  // The project of the shown board has another board.
  canFetch: boolean;
  onChoose: (action: BoardAction) => void;
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);

  function items(): HTMLButtonElement[] {
    const found = root.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]');
    return Array.from(found ?? []).filter((item) => !item.disabled);
  }

  function trigger(): HTMLElement | null {
    return root.current?.querySelector<HTMLElement>('button') ?? null;
  }

  useEffect(() => {
    if (!open) return undefined;
    items()[0]?.focus();
    function outside(event: PointerEvent) {
      if (event.target instanceof Node && !root.current?.contains(event.target)) setOpen(false);
    }
    document.addEventListener('pointerdown', outside);
    return () => {
      document.removeEventListener('pointerdown', outside);
    };
  }, [open]);

  function close() {
    setOpen(false);
    trigger()?.focus();
  }

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (!open) return;
    if (event.key === 'Escape') {
      event.stopPropagation();
      close();
      return;
    }
    // leaving by Tab closes the menu and goes on from its button
    if (event.key === 'Tab') {
      close();
      return;
    }
    const entries = items();
    const at = entries.findIndex((item) => item === document.activeElement);
    const last = entries.length - 1;
    const target = {
      ArrowDown: entries[at < last ? at + 1 : 0],
      ArrowUp: entries[at > 0 ? at - 1 : last],
      Home: entries[0],
      End: entries[last],
    }[event.key];
    if (target === undefined) return;
    event.preventDefault();
    target.focus();
  }

  return (
    <div ref={root} className="db-board-menu" onKeyDown={onKeyDown}>
      <Button
        aria-expanded={open}
        onClick={() => {
          setOpen(!open);
        }}
      >
        Boards
      </Button>
      {open && (
        <div className="menu" role="menu" aria-label="Boards">
          {ITEMS.map(({ action, label, needsBoard, needsSource = false }) => (
            <button
              key={action}
              type="button"
              role="menuitem"
              className="btn"
              disabled={(needsBoard && !hasBoard) || (needsSource && !canFetch)}
              onClick={() => {
                // the dialog hands the focus back to the button once it closes
                close();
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
