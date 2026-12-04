import { onTestFinished, vi } from 'vitest';

export const TIMELINE_VIEW_HEIGHT = 300;

export interface TimelineLayout {
  stepHeight: number;
}

// jsdom lays nothing out: the timeline is a window of fixed height and a step a fixed slot.
export function layOutTimeline(stepHeight: number): TimelineLayout {
  const layout: TimelineLayout = { stepHeight };
  const isScroll = (element: Element) => element.classList.contains('rt-scroll');
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    if (isScroll(this)) return TIMELINE_VIEW_HEIGHT;
    return this.classList.contains('rt-row') ? layout.stepHeight : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return isScroll(this) ? TIMELINE_VIEW_HEIGHT : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return isScroll(this) ? 400 : 0;
  });
  // a windowed list sets its height, a plain one is as tall as its steps
  vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    const list = this.firstElementChild;
    if (!isScroll(this) || !(list instanceof HTMLElement)) return 0;
    const set = Number.parseFloat(list.style.height);
    return Number.isFinite(set) ? set : list.childElementCount * layout.stepHeight;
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
