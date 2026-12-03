import { fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { LOG_VIEW_HEIGHT, layOutLog } from '../../test/logLayout';
import { LINE_ESTIMATE, RunLines } from './RunLines';
import type { OutputLine } from './queries';

const TOTAL = 20_000;

function lines(count: number): OutputLine[] {
  return Array.from({ length: count }, (_, at) => ({
    seq: at + 1,
    stream: at % 100 === 0 ? 'stderr' : 'stdout',
    text: `line ${String(at + 1)}`,
  }));
}

function log() {
  return screen.getByRole('log', { name: 'Output' });
}

function drawn() {
  return log().querySelectorAll('.run-line').length;
}

// jsdom sends no scroll event for a script's own scrolling, as browsers do
function scrollTo(top: number) {
  const view = log();
  view.scrollTop = top;
  fireEvent.scroll(view);
}

function followEnd() {
  fireEvent.scroll(log());
}

describe('RunLines', () => {
  beforeEach(() => {
    layOutLog(LINE_ESTIMATE);
  });

  it('draws only a window of a long log and follows its end', () => {
    const all = lines(TOTAL);
    render(<RunLines lines={all} count={TOTAL} label="Output" />);
    expect(log().scrollTop).toBe(TOTAL * LINE_ESTIMATE);
    followEnd();
    expect(drawn()).toBeGreaterThan(0);
    expect(drawn()).toBeLessThan(100);
    expect(screen.getByText(`line ${String(TOTAL)}`)).toBeInTheDocument();
    expect(screen.queryByText('line 1')).not.toBeInTheDocument();
    expect(screen.queryByText(/not shown|cut/i)).not.toBeInTheDocument();
  });

  it('reaches the first line, the middle and the last line of the log', () => {
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    scrollTo(0);
    expect(screen.getByText('line 1')).toBeInTheDocument();
    expect(screen.queryByText(`line ${String(TOTAL)}`)).not.toBeInTheDocument();
    expect(drawn()).toBeLessThan(100);
    scrollTo(LINE_ESTIMATE * (TOTAL / 2));
    expect(screen.getByText(`line ${String(TOTAL / 2 + 1)}`)).toBeInTheDocument();
    expect(screen.queryByText('line 1')).not.toBeInTheDocument();
    scrollTo(LINE_ESTIMATE * TOTAL - LOG_VIEW_HEIGHT);
    expect(screen.getByText(`line ${String(TOTAL)}`)).toBeInTheDocument();
  });

  it('follows new lines while at the end', () => {
    const all = lines(TOTAL + 500);
    const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
    followEnd();
    expect(screen.getByText(`line ${String(TOTAL)}`)).toBeInTheDocument();
    rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
    expect(log().scrollTop).toBe((TOTAL + 500) * LINE_ESTIMATE);
    followEnd();
    expect(screen.getByText(`line ${String(TOTAL + 500)}`)).toBeInTheDocument();
  });

  it('keeps the reader in place when lines arrive while scrolled up', () => {
    const all = lines(TOTAL + 500);
    const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
    const top = LINE_ESTIMATE * 5000;
    scrollTo(top);
    expect(screen.getByText('line 5001')).toBeInTheDocument();
    rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
    expect(log().scrollTop).toBe(top);
    expect(screen.getByText('line 5001')).toBeInTheDocument();
    expect(screen.queryByText(`line ${String(TOTAL + 500)}`)).not.toBeInTheDocument();
  });

  it('marks the lines of stderr and keeps empty lines in the text', () => {
    const all: OutputLine[] = [
      { seq: 1, stream: 'stdout', text: 'out' },
      { seq: 2, stream: 'stderr', text: 'err' },
      { seq: 3, stream: 'stdout', text: '' },
    ];
    render(<RunLines lines={all} count={3} label="Output" />);
    expect(screen.getByText('err')).toHaveClass('stderr');
    expect(screen.getByText('out')).not.toHaveClass('stderr');
    expect(drawn()).toBe(3);
  });
});
