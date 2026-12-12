import { onTestFinished, vi } from 'vitest';

export const LOG_VIEW_HEIGHT = 200;
export const LOG_PADDING_TOP = 12;

export interface LogLayout {
  lineHeight: number;
  width: number;
  // the drawn height of one line; a wrapped line is taller than the rest
  heightOf: (line: HTMLElement) => number;
}

// jsdom lays nothing out: the log is a window of fixed height and a line a fixed slot.
export function layOutLog(lineHeight: number): LogLayout {
  const layout: LogLayout = { lineHeight, width: 400, heightOf: () => layout.lineHeight };
  const isLog = (element: Element) => element.classList.contains('run-lines');
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    if (isLog(this)) return LOG_VIEW_HEIGHT;
    return this.classList.contains('run-line') ? layout.heightOf(this) : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return isLog(this) ? LOG_VIEW_HEIGHT : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return isLog(this) ? layout.width : 0;
  });
  // a windowed list sets its height, a plain one is as tall as its lines
  vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    const list = this.firstElementChild;
    if (!isLog(this) || !(list instanceof HTMLElement)) return 0;
    const set = Number.parseFloat(list.style.height);
    if (Number.isFinite(set)) return set;
    return Array.from(list.children).reduce(
      (sum, line) => sum + (line instanceof HTMLElement ? layout.heightOf(line) : 0),
      0,
    );
  });
  // a line of the plain log sits below the padding and the lines before it, in the scrolled box
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    let top = 0;
    let height = 0;
    if (this.classList.contains('run-line') && this.parentElement?.parentElement) {
      const scrolled = this.parentElement.parentElement.scrollTop;
      top = LOG_PADDING_TOP - scrolled;
      for (const before of Array.from(this.parentElement.children)) {
        if (before === this) break;
        top += before instanceof HTMLElement ? layout.heightOf(before) : 0;
      }
      height = layout.heightOf(this);
    }
    return new DOMRect(0, top, 0, height);
  });
  // the styles of the log box, as a browser computes them
  const real = window.getComputedStyle.bind(window);
  vi.spyOn(window, 'getComputedStyle').mockImplementation((element, pseudo) => {
    const style = real(element, pseudo);
    if (!isLog(element)) return style;
    const own: Record<string, string> = {
      lineHeight: `${String(layout.lineHeight)}px`,
      paddingTop: `${String(LOG_PADDING_TOP)}px`,
    };
    return new Proxy(style, {
      get(target, name) {
        const mine = typeof name === 'string' ? own[name] : undefined;
        if (mine !== undefined) return mine;
        const value: unknown = Reflect.get(target, name);
        return typeof value === 'function' ? (value as () => unknown).bind(target) : value;
      },
    });
  });
  // jsdom has no scrollTo; a browser scrolls and, if the offset changed, tells the page
  const original = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollTo');
  Object.defineProperty(Element.prototype, 'scrollTo', {
    configurable: true,
    writable: true,
    value(this: Element, options?: ScrollToOptions) {
      const top = options?.top ?? 0;
      if (top === this.scrollTop) return;
      this.scrollTop = top;
      this.dispatchEvent(new Event('scroll'));
    },
  });
  onTestFinished(() => {
    if (original) Object.defineProperty(Element.prototype, 'scrollTo', original);
    else Reflect.deleteProperty(Element.prototype, 'scrollTo');
  });
  return layout;
}
