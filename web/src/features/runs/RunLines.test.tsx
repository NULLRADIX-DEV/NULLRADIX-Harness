import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { LOG_VIEW_HEIGHT, layOutLog, type LogLayout } from '../../test/logLayout';
import { FakeResizeObserver } from '../../test/resizeObserver';
import { LINE_ESTIMATE, RunLines, WINDOW_FROM } from './RunLines';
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
  return screen.getByRole('log', { name: /^Output/ });
}

function drawn() {
  return log().querySelectorAll('.run-line').length;
}

function listHeight() {
  const list = log().firstElementChild;
  return list instanceof HTMLElement ? Number.parseFloat(list.style.height) : Number.NaN;
}

// jsdom sends no scroll event for a script's own scrolling, as browsers do
function scrollTo(top: number) {
  const view = log();
  view.scrollTop = top;
  fireEvent.scroll(view);
}

let layout: LogLayout;

describe('RunLines', () => {
  beforeEach(() => {
    layout = layOutLog(LINE_ESTIMATE);
  });

  it('draws every line of a log up to the window size as plain text', () => {
    const all = lines(WINDOW_FROM);
    render(<RunLines lines={all} count={WINDOW_FROM} label="Output" />);
    expect(drawn()).toBe(WINDOW_FROM);
    expect(screen.getByText('line 1')).toBeInTheDocument();
    expect(screen.getByText(`line ${String(WINDOW_FROM)}`)).toBeInTheDocument();
    expect(screen.queryByRole('list')).not.toBeInTheDocument();
    expect(screen.queryByRole('listitem')).not.toBeInTheDocument();
    expect(log()).toHaveAccessibleName('Output');
    expect(log().scrollTop).toBe(WINDOW_FROM * LINE_ESTIMATE);
  });

  it('draws only a window of a longer log and says how long it is', () => {
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    expect(log()).toHaveAccessibleName(`Output, ${String(TOTAL)} lines`);
    expect(drawn()).toBeGreaterThan(0);
    expect(drawn()).toBeLessThan(100);
    expect(screen.getByText(`line ${String(TOTAL)}`)).toBeInTheDocument();
    expect(screen.queryByText('line 1')).not.toBeInTheDocument();
    expect(screen.queryByText(/not shown|cut/i)).not.toBeInTheDocument();
    const last = screen.getByText(`line ${String(TOTAL)}`);
    expect(last).toHaveAttribute('role', 'listitem');
    expect(last).toHaveAttribute('aria-posinset', String(TOTAL));
    expect(last).toHaveAttribute('aria-setsize', String(TOTAL));
  });

  it('starts at the end of a long log and reaches its first, middle and last line', () => {
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    expect(log().scrollTop).toBeGreaterThanOrEqual(TOTAL * LINE_ESTIMATE - LOG_VIEW_HEIGHT);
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

  it('places the first line at the top of the list, below the padding of the box', () => {
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    scrollTo(0);
    expect(screen.getByText('line 1').style.transform).toBe('translateY(0px)');
    expect(screen.getByText('line 2').style.transform).toBe(
      `translateY(${String(LINE_ESTIMATE)}px)`,
    );
  });

  it('follows new lines while at the end', () => {
    const all = lines(TOTAL + 500);
    const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
    expect(screen.getByText(`line ${String(TOTAL)}`)).toBeInTheDocument();
    rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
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

  it('keeps following when a growing log crosses the window size', () => {
    const all = lines(WINDOW_FROM + 500);
    const { rerender } = render(<RunLines lines={all} count={WINDOW_FROM} label="Output" />);
    expect(drawn()).toBe(WINDOW_FROM);
    rerender(<RunLines lines={all} count={WINDOW_FROM + 500} label="Output" />);
    expect(drawn()).toBeLessThan(100);
    expect(screen.getByText(`line ${String(WINDOW_FROM + 500)}`)).toBeInTheDocument();
    expect(log()).toHaveAccessibleName(`Output, ${String(WINDOW_FROM + 500)} lines`);
  });

  it('keeps the reader in place when a growing log crosses the window size', () => {
    const all = lines(WINDOW_FROM + 500);
    const { rerender } = render(<RunLines lines={all} count={WINDOW_FROM} label="Output" />);
    // a browser tells the page that the plain log scrolled to its end
    fireEvent.scroll(log());
    const top = LINE_ESTIMATE * 1000;
    scrollTo(top);
    rerender(<RunLines lines={all} count={WINDOW_FROM + 500} label="Output" />);
    expect(log().scrollTop).toBe(top);
    expect(drawn()).toBeLessThan(100);
    expect(screen.getByText('line 1001')).toBeInTheDocument();
    expect(screen.queryByText(`line ${String(WINDOW_FROM + 500)}`)).not.toBeInTheDocument();
  });

  it('estimates from the line height of the styles and again after a font scale change', async () => {
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    expect(listHeight()).toBe(TOTAL * LINE_ESTIMATE);
    layout.lineHeight = 24;
    // the font scale is a data attribute of the root element
    await act(async () => {
      document.documentElement.dataset['fontScale'] = 'large';
      await Promise.resolve();
    });
    delete document.documentElement.dataset['fontScale'];
    // the lines in view are measured, the rest is estimated
    expect(listHeight()).toBeGreaterThan(TOTAL * 24 - 100 * 24);
    expect(listHeight()).toBeLessThanOrEqual(TOTAL * 24);
  });

  it('measures the lines again when the width of the log changes', async () => {
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    const before = listHeight();
    layout.lineHeight = 36;
    layout.width = 200;
    await act(async () => {
      FakeResizeObserver.resize(log());
      await new Promise((resolve) => requestAnimationFrame(resolve));
    });
    // earlier sizes are dropped, the lines in view are measured at the wrapped height
    expect(listHeight()).toBeGreaterThan(before);
  });

  it('writes an event line out as the JSON it was, in the plain and the windowed view', () => {
    const event = { type: 'user', message: { content: [{ type: 'tool_result', id: 'a' }] } };
    const plain: OutputLine[] = [
      { seq: 1, stream: 'stdout', event },
      { seq: 2, stream: 'stdout', text: 'after' },
    ];
    const first = render(<RunLines lines={plain} count={2} label="Output" />);
    expect(screen.getByText(JSON.stringify(event))).toHaveClass('run-line');
    expect(screen.getByText('after')).toBeInTheDocument();
    first.unmount();

    const long: OutputLine[] = Array.from({ length: TOTAL }, (_, at) => ({
      seq: at + 1,
      stream: 'stdout',
      event: { n: at + 1 },
    }));
    render(<RunLines lines={long} count={TOTAL} label="Output" />);
    expect(screen.getByText(`{"n":${String(TOTAL)}}`)).toHaveAttribute('role', 'listitem');
  });

  it('marks the lines of stderr and keeps empty lines', () => {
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
