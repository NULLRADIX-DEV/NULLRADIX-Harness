import type { Column, TicketCard } from '../tickets/queries';
import { canDrop } from './dragRules';

export type DropState = 'none' | 'source' | 'ok' | 'no' | 'over';

// The card in flight; kept outside React so a pointer move re-renders nothing.
class DragStore {
  private card: TicketCard | null = null;
  private over: Column | null = null;
  private listeners = new Set<() => void>();

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  current(): TicketCard | null {
    return this.card;
  }

  stateOf(column: Column): DropState {
    const card = this.card;
    if (card === null) return 'none';
    if (column === card.column) return 'source';
    if (!canDrop(card, column)) return 'no';
    return this.over === column ? 'over' : 'ok';
  }

  start(card: TicketCard) {
    this.card = card;
    this.over = null;
    this.publish();
  }

  end() {
    if (this.card === null) return;
    this.card = null;
    this.over = null;
    this.publish();
  }

  hover(column: Column | null) {
    if (this.over === column) return;
    this.over = column;
    this.publish();
  }

  private publish() {
    for (const listener of this.listeners) listener();
  }
}

export const dragStore = new DragStore();
