import { describe, expect, it } from 'vitest';
import { centerView, fitView, viewOn, wheelFactor, zoomAt } from './diagramView';

describe('diagram view', () => {
  it('fits a diagram into the stage with room around it and centres it', () => {
    expect(fitView({ w: 400, h: 200 }, { w: 448, h: 448 })).toEqual({ scale: 1, x: 24, y: 124 });
    // small diagrams grow, but not past the largest scale
    expect(fitView({ w: 1, h: 1 }, { w: 1000, h: 1000 }).scale).toBe(8);
    expect(centerView({ w: 10, h: 10 }, { w: 100, h: 100 }, Number.NaN)).toEqual({
      scale: 1,
      x: 45,
      y: 45,
    });
  });

  it('keeps the point under the pointer in place and stays within the scale limits', () => {
    const view = zoomAt({ scale: 1, x: 0, y: 0 }, 2, { x: 100, y: 50 });
    expect(view).toEqual({ scale: 2, x: -100, y: -50 });
    expect(zoomAt({ scale: 0.1, x: 0, y: 0 }, 0.5, { x: 0, y: 0 }).scale).toBe(0.1);
    expect(zoomAt({ scale: 8, x: 0, y: 0 }, 2, { x: 0, y: 0 }).scale).toBe(8);
  });

  it('takes other scale limits and centres a point', () => {
    const graph = { min: 0.001, max: 2 };
    expect(fitView({ w: 100_000, h: 10 }, { w: 148, h: 148 }, 24, graph).scale).toBeCloseTo(0.001);
    expect(fitView({ w: 1, h: 1 }, { w: 1000, h: 1000 }, 24, graph).scale).toBe(2);
    expect(zoomAt({ scale: 0.002, x: 0, y: 0 }, 0.25, { x: 0, y: 0 }, graph).scale).toBe(0.001);
    expect(viewOn({ x: 100, y: 50 }, { w: 400, h: 200 }, 1)).toEqual({ scale: 1, x: 100, y: 50 });
  });

  it('turns one wheel notch into 15 percent, lines and pages first into pixels', () => {
    expect(wheelFactor(-100)).toBeCloseTo(1.15);
    expect(wheelFactor(100)).toBeCloseTo(1 / 1.15);
    expect(wheelFactor(-3, 1)).toBeCloseTo(1.15);
    expect(wheelFactor(-1, 2)).toBeCloseTo(1.15);
  });
});
