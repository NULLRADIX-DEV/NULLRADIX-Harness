import type { Column, TicketCard } from '../tickets/queries';
import { canDrop } from './dragRules';

export type DropState = 'none' | 'source' | 'ok' | 'no' | 'over';

// The card in flight; kept outside React so a pointer move re-renders nothing.
class DragStore {
  private card: TicketCard | null = null;
  private cards: readonly TicketCard[] = [];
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

  // The cards that move together: the dragged one, or its whole selection.
  group(): readonly TicketCard[] {
    return this.cards;
  }

  accepts(column: Column): boolean {
    return this.cards.some((card) => canDrop(card, column));
  }

  stateOf(column: Column): DropState {
    const card = this.card;
    if (card === null) return 'none';
    if (column === card.column) return 'source';
    if (!this.accepts(column)) return 'no';
    return this.over === column ? 'over' : 'ok';
  }

  start(card: TicketCard, group: readonly TicketCard[] = [card]) {
    this.card = card;
    this.cards = group;
    this.over = null;
    this.publish();
  }

  end() {
    if (this.card === null) return;
    this.card = null;
    this.cards = [];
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
