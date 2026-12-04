import {
  useEffect,
  useId,
  useRef,
  useState,
  type KeyboardEvent,
  type RefObject,
  type SubmitEvent,
} from 'react';
import { createPortal } from 'react-dom';
import { Button } from '../../shared/ui/Button';
import { isModalOpen } from '../../shared/ui/Dialog';
import { useShortcut } from '../palette/shortcuts';
import { COLUMN_LABELS, PRIORITIES, PRIORITY_LABELS } from '../tickets/labels';
import type { Priority, TicketCard, TicketStatus } from '../tickets/queries';
import { BulkDeleteDialog } from './BulkDeleteDialog';
import { moveOptions } from './bulkRules';
import { selection, useSelectedKeys } from './selectionStore';
import { useBulk } from './useBulk';
import './bulk.css';

interface MenuItem {
  value: string;
  label: string;
  disabled?: boolean;
}

// Closes the popup on a press outside of `root` while `open`.
function useOutsidePress(open: boolean, root: RefObject<HTMLElement | null>, close: () => void) {
  useEffect(() => {
    if (!open) return undefined;
    function outside(event: PointerEvent) {
      if (event.target instanceof Node && !root.current?.contains(event.target)) close();
    }
    document.addEventListener('pointerdown', outside);
    return () => {
      document.removeEventListener('pointerdown', outside);
    };
  }, [open, root, close]);
}

// A short list of choices opening above its button; arrows move, Escape closes.
function BarMenu({
  label,
  items,
  disabled,
  onPick,
}: {
  label: string;
  items: readonly MenuItem[];
  disabled: boolean;
  onPick: (value: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null);

  function enabled(): HTMLButtonElement[] {
    const found = root.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]');
    return Array.from(found ?? []).filter((item) => !item.disabled);
  }
  function close() {
    setOpen(false);
    root.current?.querySelector<HTMLElement>('button')?.focus();
  }
  useEffect(() => {
    if (open) enabled()[0]?.focus();
  }, [open]);
  useOutsidePress(open, root, () => {
    setOpen(false);
  });

  function onKeyDown(event: KeyboardEvent<HTMLDivElement>) {
    if (!open) return;
    if (event.key === 'Escape') {
      event.stopPropagation();
      close();
      return;
    }
    if (event.key === 'Tab') {
      close();
      return;
    }
    const entries = enabled();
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
    <div ref={root} className="db-bulk-menu" onKeyDown={onKeyDown}>
      <Button
        disabled={disabled}
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => {
          setOpen(!open);
        }}
      >
        {label}
      </Button>
      {open && (
        <div className="menu db-bulk-popup" role="menu" aria-label={label}>
          {items.map((item) => (
            <button
              key={item.value}
              type="button"
              role="menuitem"
              className="btn"
              disabled={item.disabled === true}
              onClick={() => {
                close();
                onPick(item.value);
              }}
            >
              {item.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

// A small field with the labels already on the board to pick from.
function LabelMenu({
  known,
  disabled,
  onAdd,
}: {
  known: readonly string[];
  disabled: boolean;
  onAdd: (label: string) => void;
}) {
  const [open, setOpen] = useState(false);
  const [text, setText] = useState('');
  const root = useRef<HTMLDivElement>(null);
  const listId = useId();
  useEffect(() => {
    if (open) root.current?.querySelector<HTMLElement>('input')?.focus();
  }, [open]);
  useOutsidePress(open, root, () => {
    setOpen(false);
  });
  function submit(event: SubmitEvent<HTMLFormElement>) {
    event.preventDefault();
    const label = text.trim();
    if (label === '') return;
    setOpen(false);
    setText('');
    onAdd(label);
  }
  return (
    <div
      ref={root}
      className="db-bulk-menu"
      onKeyDown={(event) => {
        if (event.key !== 'Escape' || !open) return;
        event.stopPropagation();
        setOpen(false);
        root.current?.querySelector<HTMLElement>('button')?.focus();
      }}
    >
      <Button
        disabled={disabled}
        aria-expanded={open}
        onClick={() => {
          setOpen(!open);
        }}
      >
        Add label
      </Button>
      {open && (
        <form className="menu db-bulk-popup db-bulk-label" onSubmit={submit}>
          <input
            type="text"
            aria-label="Label"
            list={listId}
            value={text}
            placeholder="Label"
            maxLength={40}
            onChange={(event) => {
              setText(event.target.value);
            }}
          />
          <datalist id={listId}>
            {known.map((label) => (
              <option key={label} value={label} />
            ))}
          </datalist>
          <Button type="submit" variant="primary" disabled={text.trim() === ''}>
            Add
          </Button>
        </form>
      )}
    </div>
  );
}

// The actions on the selected cards, at the bottom of the window while any is selected.
export function BulkBar({
  boardId,
  cards,
}: {
  boardId: string;
  cards: readonly TicketCard[] | undefined;
}) {
  const keys = useSelectedKeys();
  const bulk = useBulk(boardId);
  const [busy, setBusy] = useState(false);
  const [deleting, setDeleting] = useState(false);
  const selecting = keys.length > 0;
  useShortcut({
    keys: '',
    label: 'Clear the selection',
    group: 'Board',
    shown: ['Esc'],
    enabled: selecting,
  });
  useEffect(() => {
    if (!selecting) return undefined;
    function onKey(event: globalThis.KeyboardEvent) {
      if (event.key !== 'Escape' || event.defaultPrevented || isModalOpen()) return;
      selection.clear();
    }
    document.addEventListener('keydown', onKey);
    return () => {
      document.removeEventListener('keydown', onKey);
    };
  }, [selecting]);
  if (!selecting && !deleting) return null;

  const chosen = (cards ?? []).filter((card) => keys.includes(card.key));
  const known = [...new Set((cards ?? []).flatMap((card) => card.labels))].sort();

  async function busyWith(work: Promise<unknown>) {
    setBusy(true);
    try {
      await work;
    } finally {
      setBusy(false);
    }
  }

  const moves: MenuItem[] = moveOptions(chosen).map(({ status, open }) => ({
    value: status,
    label: COLUMN_LABELS[status],
    disabled: !open,
  }));
  const priorities: MenuItem[] = PRIORITIES.map((priority) => ({
    value: priority,
    label: PRIORITY_LABELS[priority],
    disabled: chosen.every((card) => card.priority === priority),
  }));

  return createPortal(
    <>
      {selecting && (
        <div className="db-bulkbar" role="toolbar" aria-label="Bulk actions">
          <span className="db-bulk-count" role="status" aria-live="polite">
            {keys.length} selected
          </span>
          <BarMenu
            label="Move to"
            items={moves}
            disabled={busy}
            onPick={(status) => {
              void busyWith(bulk.moveTo(keys, status as TicketStatus));
            }}
          />
          <BarMenu
            label="Priority"
            items={priorities}
            disabled={busy}
            onPick={(priority) => {
              void busyWith(bulk.setPriority(keys, priority as Priority));
            }}
          />
          <LabelMenu
            known={known}
            disabled={busy}
            onAdd={(label) => {
              void busyWith(bulk.addLabel(keys, label));
            }}
          />
          <Button
            variant="danger"
            disabled={busy}
            onClick={() => {
              setDeleting(true);
            }}
          >
            Delete
          </Button>
          <Button
            variant="ghost"
            onClick={() => {
              selection.clear();
            }}
          >
            Clear
          </Button>
        </div>
      )}
      {deleting && (
        <BulkDeleteDialog
          keys={keys}
          onClose={() => {
            setDeleting(false);
          }}
          onConfirm={() => {
            setDeleting(false);
            void busyWith(bulk.deleteAll(keys));
          }}
        />
      )}
    </>,
    document.body,
  );
}
