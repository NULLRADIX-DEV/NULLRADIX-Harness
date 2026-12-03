import { vi } from 'vitest';

export const LOG_VIEW_HEIGHT = 200;

// jsdom lays nothing out: the log is a window of fixed height and a line a fixed slot.
export function layOutLog(lineHeight: number): void {
  const isLog = (element: HTMLElement) => element.classList.contains('run-lines');
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    if (isLog(this)) return LOG_VIEW_HEIGHT;
    return this.classList.contains('run-line') ? lineHeight : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return isLog(this) ? LOG_VIEW_HEIGHT : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    const list = this.firstElementChild;
    return isLog(this) && list instanceof HTMLElement ? Number.parseFloat(list.style.height) : 0;
  });
}
