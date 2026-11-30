// jsdom lays nothing out; this observer reports each element when observed, as browsers do.
export class FakeResizeObserver {
  static instances = new Set<FakeResizeObserver>();
  private readonly callback: ResizeObserverCallback;
  private readonly observed = new Set<Element>();

  constructor(callback: ResizeObserverCallback) {
    this.callback = callback;
    FakeResizeObserver.instances.add(this);
  }

  // Reports a new size of `target` to every observer watching it.
  static resize(target: Element): void {
    for (const observer of FakeResizeObserver.instances) {
      if (observer.observed.has(target)) observer.report(target);
    }
  }

  observe(target: Element): void {
    this.observed.add(target);
    queueMicrotask(() => {
      if (this.observed.has(target)) this.report(target);
    });
  }

  unobserve(target: Element): void {
    this.observed.delete(target);
  }

  disconnect(): void {
    this.observed.clear();
    FakeResizeObserver.instances.delete(this);
  }

  private report(target: Element): void {
    const entry = { target, contentRect: target.getBoundingClientRect() } as ResizeObserverEntry;
    this.callback([entry], this);
  }
}
