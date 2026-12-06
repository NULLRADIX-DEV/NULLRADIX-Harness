import { vi } from 'vitest';

export const COLUMN_HEIGHT = 600;
export const CARD_HEIGHT = 100;

// jsdom lays nothing out: a column is a window of fixed height, a card a fixed slot
export function layOut() {
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.classList.contains('db-column') ? COLUMN_HEIGHT : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.classList.contains('db-card') ? CARD_HEIGHT : 0;
  });
}
