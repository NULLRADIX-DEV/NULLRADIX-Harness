import { afterEach, describe, expect, it, vi } from 'vitest';
import { announceShellResize, onShellResize, type ShellResizePhase } from './shellResize';

afterEach(() => {
  vi.useRealTimers();
});

describe('shell resize', () => {
  it('tells start at once and end once the sidebar settled', () => {
    vi.useFakeTimers();
    const phases: ShellResizePhase[] = [];
    const stop = onShellResize((phase) => phases.push(phase));
    announceShellResize();
    expect(phases).toEqual(['start']);
    vi.advanceTimersByTime(400);
    expect(phases).toEqual(['start', 'end']);
    stop();
  });

  it('ends once after quick toggles', () => {
    vi.useFakeTimers();
    const phases: ShellResizePhase[] = [];
    const stop = onShellResize((phase) => phases.push(phase));
    announceShellResize();
    vi.advanceTimersByTime(100);
    announceShellResize();
    vi.advanceTimersByTime(400);
    expect(phases).toEqual(['start', 'start', 'end']);
    stop();
    announceShellResize();
    vi.advanceTimersByTime(400);
    expect(phases).toHaveLength(3);
  });
});
