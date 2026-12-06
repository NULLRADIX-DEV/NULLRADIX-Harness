import { useSyncExternalStore } from 'react';
import { createPortal } from 'react-dom';
import './drag.css';
import { attachGhost } from './ghostPlace';
import { dragStore } from './dragStore';

// What a finger carries while a card is dragged by touch: the key, the title and how many more.
export function DragGhost() {
  const card = useSyncExternalStore(dragStore.subscribe, () => dragStore.current());
  const group = useSyncExternalStore(dragStore.subscribe, () => dragStore.group());
  const more = group.length - 1;
  return createPortal(
    <div className="db-drag-ghost" aria-hidden="true" ref={attachGhost}>
      {card !== null && (
        <>
          <span className="db-drag-ghost-key">{card.key}</span>
          <span className="db-drag-ghost-title">{card.title}</span>
          {more > 0 && <span className="db-drag-ghost-more">+{more}</span>}
        </>
      )}
    </div>,
    document.body,
  );
}
