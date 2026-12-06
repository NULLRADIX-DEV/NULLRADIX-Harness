import { describe, expect, it } from 'vitest';
import { EDGE_PX, MAX_STEP_PX, canScroll, edgeStep, scrollAtEdge } from './edgeScroll';

const START = 100;
const END = 500;

function scroller(sizes: Partial<Record<string, number>>) {
  const element = document.createElement('div');
  for (const [name, value] of Object.entries(sizes)) {
    Object.defineProperty(element, name, { configurable: true, writable: true, value });
  }
  return element;
}

describe('edgeStep', () => {
  it('is 0 outside the zone and on its inner border', () => {
    expect(edgeStep(300, START, END)).toBe(0);
    expect(edgeStep(START + EDGE_PX, START, END)).toBe(0);
    expect(edgeStep(END - EDGE_PX, START, END)).toBe(0);
  });

  it('grows with the depth into the zone, toward the end', () => {
    const shallow = edgeStep(END - EDGE_PX + 12, START, END);
    const deeper = edgeStep(END - EDGE_PX + 24, START, END);
    expect(shallow).toBeGreaterThan(0);
    expect(deeper).toBeGreaterThan(shallow);
    expect(deeper).toBe(MAX_STEP_PX / 2);
  });

  it('moves at least a pixel as soon as the finger is in the zone', () => {
    expect(edgeStep(END - EDGE_PX + 0.1, START, END)).toBe(1);
  });

  it('is capped at the edge and beyond it', () => {
    expect(edgeStep(END, START, END)).toBe(MAX_STEP_PX);
    expect(edgeStep(END + 300, START, END)).toBe(MAX_STEP_PX);
  });

  it('is negative at the start edge, mirrored', () => {
    expect(edgeStep(START + EDGE_PX - 24, START, END)).toBe(-MAX_STEP_PX / 2);
    expect(edgeStep(START, START, END)).toBe(-MAX_STEP_PX);
    expect(edgeStep(START - 300, START, END)).toBe(-MAX_STEP_PX);
  });

  it('follows the nearer edge when the zones overlap', () => {
    expect(edgeStep(125, 100, 160)).toBeLessThan(0);
    expect(edgeStep(131, 100, 160)).toBeGreaterThan(0);
  });
});

describe('canScroll', () => {
  it('stops at both ends of a horizontal scroller', () => {
    const element = scroller({ scrollLeft: 0, scrollWidth: 1000, clientWidth: 400 });
    expect(canScroll(element, 'x', -1)).toBe(false);
    expect(canScroll(element, 'x', 1)).toBe(true);
    element.scrollLeft = 600;
    expect(canScroll(element, 'x', -1)).toBe(true);
    expect(canScroll(element, 'x', 1)).toBe(false);
  });

  it('stops at both ends of a vertical scroller', () => {
    const element = scroller({ scrollTop: 0, scrollHeight: 900, clientHeight: 300 });
    expect(canScroll(element, 'y', -1)).toBe(false);
    expect(canScroll(element, 'y', 1)).toBe(true);
    element.scrollTop = 600;
    expect(canScroll(element, 'y', -1)).toBe(true);
    expect(canScroll(element, 'y', 1)).toBe(false);
  });

  it('cannot scroll an element that fits', () => {
    const element = scroller({ scrollLeft: 0, scrollWidth: 400, clientWidth: 400 });
    expect(canScroll(element, 'x', 1)).toBe(false);
    expect(canScroll(element, 'x', -1)).toBe(false);
  });
});

describe('scrollAtEdge', () => {
  it('scrolls by the step of the zone the finger is in', () => {
    const element = scroller({ scrollLeft: 100, scrollWidth: 1000, clientWidth: 400 });
    expect(scrollAtEdge(element, 'x', END, START, END)).toBe(true);
    expect(element.scrollLeft).toBe(100 + MAX_STEP_PX);
    expect(scrollAtEdge(element, 'x', START, START, END)).toBe(true);
    expect(element.scrollLeft).toBe(100);
  });

  it('leaves the element alone outside the zone and at its ends', () => {
    const element = scroller({ scrollTop: 0, scrollHeight: 900, clientHeight: 300 });
    expect(scrollAtEdge(element, 'y', 300, START, END)).toBe(false);
    expect(scrollAtEdge(element, 'y', START, START, END)).toBe(false);
    expect(element.scrollTop).toBe(0);
  });

  it('reports no movement when the browser kept the position', () => {
    const element = scroller({ scrollWidth: 1000, clientWidth: 400 });
    Object.defineProperty(element, 'scrollLeft', {
      configurable: true,
      get: () => 599.5,
      set: () => undefined,
    });
    expect(scrollAtEdge(element, 'x', END, START, END)).toBe(false);
  });
});
