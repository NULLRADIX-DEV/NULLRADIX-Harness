import { act, fireEvent, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest';
import { LOG_PADDING_TOP, LOG_VIEW_HEIGHT, layOutLog, type LogLayout } from '../../test/logLayout';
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

// lets the measuring of the first draw finish, so only the change under test can redraw the log
async function settle() {
  for (let frame = 0; frame < 2; frame += 1) {
    await act(async () => {
      await new Promise((resolve) => requestAnimationFrame(resolve));
    });
  }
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
    expect(log()).toHaveAccessibleName('Output');
    expect(log()).toHaveAccessibleDescription(`${String(TOTAL)} lines`);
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
  });

  it('keeps the reader in place when a growing log crosses the window size', () => {
    const all = lines(WINDOW_FROM + 500);
    const { rerender } = render(<RunLines lines={all} count={WINDOW_FROM} label="Output" />);
    // a browser tells the page that the plain log scrolled to its end
    fireEvent.scroll(log());
    const top = LINE_ESTIMATE * 1000;
    scrollTo(top);
    rerender(<RunLines lines={all} count={WINDOW_FROM + 500} label="Output" />);
    // the line at the top stays, a part of it may scroll out
    expect(Math.abs(log().scrollTop - top)).toBeLessThan(LINE_ESTIMATE);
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

  it('estimates again when a stylesheet is added to the head', async () => {
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    await settle();
    layout.lineHeight = 24;
    const sheet = document.createElement('style');
    onTestFinished(() => {
      sheet.remove();
    });
    expect(listHeight()).toBe(TOTAL * LINE_ESTIMATE);
    await act(async () => {
      document.head.append(sheet);
      await Promise.resolve();
    });
    expect(listHeight()).toBeGreaterThan(TOTAL * 24 - 100 * 24);
  });

  it('estimates again when a stylesheet in the head changes', async () => {
    const sheet = document.createElement('style');
    document.head.append(sheet);
    onTestFinished(() => {
      sheet.remove();
    });
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    await settle();
    layout.lineHeight = 24;
    expect(listHeight()).toBe(TOTAL * LINE_ESTIMATE);
    await act(async () => {
      sheet.textContent = '.run-lines { line-height: 24px; }';
      await Promise.resolve();
    });
    expect(listHeight()).toBeGreaterThan(TOTAL * 24 - 100 * 24);
  });

  it('estimates again when a linked stylesheet has loaded', async () => {
    const link = document.createElement('link');
    link.rel = 'stylesheet';
    link.href = 'data:text/css,';
    document.head.append(link);
    onTestFinished(() => {
      link.remove();
    });
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    await settle();
    layout.lineHeight = 24;
    expect(listHeight()).toBe(TOTAL * LINE_ESTIMATE);
    await act(async () => {
      link.dispatchEvent(new Event('load'));
      await Promise.resolve();
    });
    expect(listHeight()).toBeGreaterThan(TOTAL * 24 - 100 * 24);
  });

  it('ignores a change of the head that touches no stylesheet', async () => {
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    await settle();
    layout.lineHeight = 24;
    const meta = document.createElement('meta');
    onTestFinished(() => {
      meta.remove();
    });
    await act(async () => {
      document.head.append(meta);
      meta.setAttribute('name', 'other');
      await Promise.resolve();
    });
    expect(listHeight()).toBe(TOTAL * LINE_ESTIMATE);
  });

  it('estimates again when a font has loaded', async () => {
    const fonts = new EventTarget();
    Object.defineProperty(document, 'fonts', { configurable: true, value: fonts });
    onTestFinished(() => {
      Reflect.deleteProperty(document, 'fonts');
    });
    render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    await settle();
    layout.lineHeight = 24;
    expect(listHeight()).toBe(TOTAL * LINE_ESTIMATE);
    await act(async () => {
      fonts.dispatchEvent(new Event('loadingdone'));
      await Promise.resolve();
    });
    expect(listHeight()).toBeGreaterThan(TOTAL * 24 - 100 * 24);
  });

  it('stops watching the styles once the log is gone', async () => {
    const fonts = new EventTarget();
    Object.defineProperty(document, 'fonts', { configurable: true, value: fonts });
    const link = document.createElement('link');
    link.rel = 'stylesheet';
    link.href = 'data:text/css,';
    const sheet = document.createElement('style');
    onTestFinished(() => {
      Reflect.deleteProperty(document, 'fonts');
      link.remove();
      sheet.remove();
    });
    const { unmount } = render(<RunLines lines={lines(TOTAL)} count={TOTAL} label="Output" />);
    await settle();
    unmount();
    const styles = vi.spyOn(window, 'getComputedStyle');
    styles.mockClear();
    await act(async () => {
      document.head.append(sheet, link);
      sheet.textContent = '.run-lines { line-height: 24px; }';
      link.dispatchEvent(new Event('load'));
      fonts.dispatchEvent(new Event('loadingdone'));
      document.documentElement.dataset['fontScale'] = 'large';
      await Promise.resolve();
    });
    delete document.documentElement.dataset['fontScale'];
    expect(styles).not.toHaveBeenCalled();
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

  it('keeps the name of a long log and puts the changing count in its description', () => {
    const all = lines(TOTAL + 500);
    const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
    expect(log()).toHaveAccessibleName('Output');
    expect(log()).toHaveAccessibleDescription(`${String(TOTAL)} lines`);
    // the count is a hidden element outside the log, not part of its name or its lines
    const count = screen.getByText(`${String(TOTAL)} lines`);
    expect(count).toHaveClass('visually-hidden');
    expect(log()).not.toContainElement(count);
    expect(log()).toHaveAttribute('aria-describedby', count.id);
    expect(log()).not.toHaveAttribute('aria-description');
    rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
    expect(log()).toHaveAccessibleName('Output');
    expect(log()).toHaveAccessibleDescription(`${String(TOTAL + 500)} lines`);
  });

  it('keeps a line in its row when the lines around it move', () => {
    const all = lines(TOTAL);
    const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
    const last = screen.getByText(`line ${String(TOTAL)}`);
    // a row is keyed by the seq of its line, so a shifted index keeps the element of the line
    const shifted = [{ seq: 0, stream: 'stdout' as const, text: 'line 0' }, ...all];
    rerender(<RunLines lines={shifted} count={TOTAL + 1} label="Output" />);
    expect(screen.getByText(`line ${String(TOTAL)}`)).toBe(last);
  });

  describe('when the reader scrolls up while pages arrive', () => {
    const gestures = {
      wheel: () => fireEvent.wheel(log(), { deltaY: -3 }),
      touch: () => {
        fireEvent.touchStart(log(), { touches: [{ clientX: 50, clientY: 100 }] });
        fireEvent.touchMove(log(), { touches: [{ clientX: 52, clientY: 110 }] });
      },
      'arrow key': () => fireEvent.keyDown(log(), { key: 'ArrowUp' }),
      'page key': () => fireEvent.keyDown(log(), { key: 'PageUp' }),
      'home key': () => fireEvent.keyDown(log(), { key: 'Home' }),
      'shift and space': () => fireEvent.keyDown(log(), { key: ' ', shiftKey: true }),
    };

    // the scroll event of the move comes after the next page, so only the gesture itself is seen
    it.each(Object.entries(gestures))('stops following on %s', (_name, gesture) => {
      const all = lines(TOTAL + 500);
      const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
      const end = log().scrollTop;
      act(() => {
        gesture();
      });
      rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
      expect(log().scrollTop).toBe(end);
      expect(screen.queryByText(`line ${String(TOTAL + 500)}`)).not.toBeInTheDocument();
    });

    it('stops following a plain log on a wheel up', () => {
      const all = lines(WINDOW_FROM);
      const { rerender } = render(
        <RunLines lines={all} count={WINDOW_FROM - 100} label="Output" />,
      );
      const end = log().scrollTop;
      fireEvent.wheel(log(), { deltaY: -3 });
      rerender(<RunLines lines={all} count={WINDOW_FROM} label="Output" />);
      expect(log().scrollTop).toBe(end);
    });

    it('keeps following on a move down', () => {
      const all = lines(TOTAL + 500);
      const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
      fireEvent.wheel(log(), { deltaY: 3 });
      fireEvent.touchStart(log(), { touches: [{ clientX: 50, clientY: 110 }] });
      fireEvent.touchMove(log(), { touches: [{ clientX: 50, clientY: 100 }] });
      fireEvent.keyDown(log(), { key: 'ArrowDown' });
      fireEvent.keyDown(log(), { key: ' ' });
      fireEvent.keyDown(log(), { key: 'PageDown' });
      rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
      expect(screen.getByText(`line ${String(TOTAL + 500)}`)).toBeInTheDocument();
    });

    it('does not follow again after a step up that stays within the slack of the end', () => {
      const all = lines(TOTAL + 500);
      const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
      const end = log().scrollTop;
      scrollTo(end);
      // the wheel is seen first; the scroll event of its step follows the next page in a browser
      fireEvent.wheel(log(), { deltaY: -3 });
      scrollTo(end - 3);
      rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
      expect(log().scrollTop).toBe(end - 3);
    });

    it('keeps following on a Ctrl and wheel up, which zooms', () => {
      const all = lines(TOTAL + 500);
      const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
      fireEvent.wheel(log(), { deltaY: -3, ctrlKey: true });
      rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
      expect(screen.getByText(`line ${String(TOTAL + 500)}`)).toBeInTheDocument();
    });

    const jitter = {
      'a tap': () => {
        fireEvent.touchStart(log(), { touches: [{ clientX: 50, clientY: 100 }] });
        fireEvent.touchEnd(log());
      },
      'a shake of a few pixels': () => {
        fireEvent.touchStart(log(), { touches: [{ clientX: 50, clientY: 100 }] });
        fireEvent.touchMove(log(), { touches: [{ clientX: 50, clientY: 106 }] });
      },
      'a swipe sideways': () => {
        fireEvent.touchStart(log(), { touches: [{ clientX: 50, clientY: 100 }] });
        fireEvent.touchMove(log(), { touches: [{ clientX: 150, clientY: 120 }] });
      },
      'a pinch': () => {
        const fingers = [
          { clientX: 50, clientY: 100 },
          { clientX: 90, clientY: 100 },
        ];
        fireEvent.touchStart(log(), { touches: fingers });
        fireEvent.touchMove(log(), {
          touches: [
            { clientX: 50, clientY: 140 },
            { clientX: 90, clientY: 100 },
          ],
        });
      },
      'a move that reports two fingers': () => {
        fireEvent.touchStart(log(), { touches: [{ clientX: 50, clientY: 100 }] });
        fireEvent.touchMove(log(), {
          touches: [
            { clientX: 50, clientY: 140 },
            { clientX: 90, clientY: 100 },
          ],
        });
      },
      'a second finger that joins a drag': () => {
        fireEvent.touchStart(log(), { touches: [{ clientX: 50, clientY: 100 }] });
        fireEvent.touchStart(log(), {
          touches: [
            { clientX: 50, clientY: 100 },
            { clientX: 90, clientY: 100 },
          ],
        });
        fireEvent.touchMove(log(), { touches: [{ clientX: 50, clientY: 140 }] });
      },
    };

    it.each(Object.entries(jitter))('keeps following on %s', (_name, touch) => {
      const all = lines(TOTAL + 500);
      const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
      touch();
      rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
      expect(screen.getByText(`line ${String(TOTAL + 500)}`)).toBeInTheDocument();
    });

    it.each(Object.entries(gestures))(
      'changes nothing at the top of a log on %s',
      (_name, gesture) => {
        const all = lines(100);
        const { rerender } = render(<RunLines lines={all} count={50} label="Output" />);
        // a log that does not fill its box is not scrolled, and a move up has nowhere to go
        log().scrollTop = 0;
        act(() => {
          gesture();
        });
        rerender(<RunLines lines={all} count={100} label="Output" />);
        expect(log().scrollTop).toBe(100 * LINE_ESTIMATE);
      },
    );

    it('does not follow again on a scroll event that steps up to the end, with no wheel', () => {
      const all = lines(WINDOW_FROM);
      const { rerender } = render(
        <RunLines lines={all} count={WINDOW_FROM - 100} label="Output" />,
      );
      const end = log().scrollTop;
      scrollTo(end);
      scrollTo(end - 800);
      // fewer lines shrink the list; a browser clamps the offset up to the new end and says so
      rerender(<RunLines lines={all} count={WINDOW_FROM - 150} label="Output" />);
      scrollTo(end - 50 * LINE_ESTIMATE);
      rerender(<RunLines lines={all} count={WINDOW_FROM} label="Output" />);
      expect(log().scrollTop).toBe(end - 50 * LINE_ESTIMATE);
    });

    it('follows again when the reader returns to the end', () => {
      const all = lines(TOTAL + 500);
      const { rerender } = render(<RunLines lines={all} count={TOTAL} label="Output" />);
      const end = log().scrollTop;
      scrollTo(end);
      scrollTo(end - 1000);
      scrollTo(end);
      rerender(<RunLines lines={all} count={TOTAL + 500} label="Output" />);
      expect(screen.getByText(`line ${String(TOTAL + 500)}`)).toBeInTheDocument();
    });
  });

  describe('when a growing log crosses the window size with the reader scrolled up', () => {
    const WRAPPED = 3;

    // some lines are drawn taller in the plain log than the window estimates them
    function wrapped(from: number): OutputLine[] {
      return lines(WINDOW_FROM + 500).map((line) =>
        line.seq > from ? { ...line, text: `wrapped ${String(line.seq)}` } : line,
      );
    }

    function heightsOf(line: HTMLElement) {
      return line.textContent.startsWith('wrapped')
        ? layout.lineHeight * WRAPPED
        : layout.lineHeight;
    }

    // the text of the line that covers the top edge of the box
    function lineAtTop(): string {
      const edge = log().scrollTop;
      const plain = log().firstElementChild?.getAttribute('role') !== 'list';
      let start = LOG_PADDING_TOP;
      for (const row of log().querySelectorAll<HTMLElement>('.run-line')) {
        if (!plain)
          start =
            LOG_PADDING_TOP + Number.parseFloat(/-?[\d.]+/.exec(row.style.transform)?.[0] ?? '0');
        if (start <= edge && edge < start + heightsOf(row)) return row.textContent;
        start += heightsOf(row);
      }
      return '';
    }

    it('keeps the line at the top of the view', () => {
      layout.heightOf = heightsOf;
      const all = wrapped(1000);
      const { rerender } = render(<RunLines lines={all} count={WINDOW_FROM} label="Output" />);
      fireEvent.scroll(log());
      scrollTo(30_000);
      const seen = lineAtTop();
      expect(seen).toMatch(/^wrapped /);
      rerender(<RunLines lines={all} count={WINDOW_FROM + 1} label="Output" />);
      expect(drawn()).toBeLessThan(100);
      expect(lineAtTop()).toBe(seen);
    });

    it('keeps the reader away from the end', () => {
      layout.heightOf = heightsOf;
      const all = wrapped(4500);
      const { rerender } = render(<RunLines lines={all} count={WINDOW_FROM} label="Output" />);
      fireEvent.scroll(log());
      // the window estimates the wrapped lines shorter, so the same offset would be near its end
      scrollTo(log().scrollHeight - LOG_VIEW_HEIGHT - 5000);
      rerender(<RunLines lines={all} count={WINDOW_FROM + 1} label="Output" />);
      const place = log().scrollTop;
      rerender(<RunLines lines={all} count={WINDOW_FROM + 500} label="Output" />);
      expect(log().scrollTop).toBe(place);
      expect(screen.queryByText(`wrapped ${String(WINDOW_FROM + 500)}`)).not.toBeInTheDocument();
    });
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
