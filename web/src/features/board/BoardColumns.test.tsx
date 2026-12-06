import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, board, boardServer, cardOf, entry, ticket } from '../../test/boardServer';
import { json } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';
import type { Ticket } from '../tickets/queries';
import { WINDOWED_FROM } from './BoardColumns';
import { scrollKey } from './boardScroll';
import { chooseBoardId } from './useBoardChoice';

const COLUMN_HEIGHT = 600;
const CARD_HEIGHT = 100;

function key(number: number): string {
  return `ARC-${String(number).padStart(4, '0')}`;
}

function many(count: number, overrides: Partial<Ticket>) {
  return Array.from({ length: count }, (_, at) =>
    entry(
      ticket({ number: at + 1, key: key(at + 1), title: `Ticket ${String(at + 1)}`, ...overrides }),
    ),
  );
}

const WIDTHS = 'nullradix-column-widths';
const TEMPLATE = '--db-columns-template';
const FLEX = 'minmax(180px, 1fr)';
const OTHER_BOARD = '0190a0b0-0000-7000-8000-0000000000b2';

function column(name: string) {
  return screen.findByRole('region', { name });
}

function template(node: HTMLElement | null) {
  return node?.style.getPropertyValue(TEMPLATE);
}

// jsdom lays nothing out: the Backlog column is 300 px wide
function measureBacklog() {
  vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (this: Element) {
    return this.getAttribute('aria-label') === 'Backlog'
      ? new DOMRect(0, 0, 300, 600)
      : new DOMRect();
  });
}

// jsdom lays nothing out: a column is a window of fixed height, a card a fixed slot
function layOut() {
  vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.classList.contains('db-column') ? COLUMN_HEIGHT : 0;
  });
  vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.classList.contains('db-card') ? CARD_HEIGHT : 0;
  });
}

describe('BoardColumns', () => {
  beforeEach(() => {
    layOut();
  });

  it('folds the done column away with its count and opens it on request', async () => {
    boardServer({
      entries: [
        ...many(3, { status: 'done', column: 'done' }),
        entry(ticket({ number: 4, key: key(4), title: 'Still open' })),
      ],
    });
    renderApp('/board');
    const done = await column('Done');
    expect(within(done).getByText('3')).toBeInTheDocument();
    expect(within(done).queryByText('Ticket 1')).not.toBeInTheDocument();
    const fold = within(done).getByRole('button', { name: 'Show 3' });
    expect(fold).toHaveAttribute('aria-expanded', 'false');
    expect(await screen.findByText('Still open')).toBeInTheDocument();

    await userEvent.click(fold);
    expect(fold).toHaveAttribute('aria-expanded', 'true');
    const list = within(done).getByRole('list', { name: 'Done, 3 tickets' });
    expect(within(list).getAllByRole('listitem')).toHaveLength(3);
    await userEvent.click(within(done).getByRole('button', { name: 'Hide' }));
    expect(within(done).queryByText('Ticket 1')).not.toBeInTheDocument();
  });

  it('puts only the cards in view of a long column into the page and counts them all', async () => {
    const total = WINDOWED_FROM * 5;
    boardServer({ entries: many(total, { status: 'planned', column: 'planned' }) });
    renderApp('/board');
    const planned = await column('Planned');
    const list = await within(planned).findByRole('list', {
      name: `Planned, ${String(total)} tickets`,
    });
    const items = await within(list).findAllByRole('listitem');
    expect(items.length).toBeGreaterThan(0);
    expect(items.length).toBeLessThan(WINDOWED_FROM);
    expect(items[0]).toHaveAttribute('aria-posinset', '1');
    expect(items[0]).toHaveAttribute('aria-setsize', String(total));
    expect(within(list).getByText('Ticket 1')).toBeInTheDocument();
    expect(within(list).queryByText(`Ticket ${String(total)}`)).not.toBeInTheDocument();
    expect(within(planned).getByText(String(total))).toBeInTheDocument();
  });

  it('keeps the open card and the focused card in the page while the column scrolls', async () => {
    const total = WINDOWED_FROM * 5;
    boardServer({ entries: many(total, { status: 'planned', column: 'planned' }) });
    renderApp(`/board?ticket=${key(total)}`);
    const planned = await column('Planned');
    const list = await within(planned).findByRole('list');
    expect(await within(list).findByText(`Ticket ${String(total)}`)).toBeInTheDocument();
    const last = within(list)
      .getByText(`Ticket ${String(total)}`)
      .closest('[role="listitem"]');
    expect(last).toHaveAttribute('aria-posinset', String(total));

    const first = await within(list).findByRole('button', { name: /Ticket 1$/ });
    act(() => {
      first.focus();
    });
    act(() => {
      planned.scrollTop = CARD_HEIGHT * (total / 2);
      fireEvent.scroll(planned);
    });
    // the window moved far down, the focused first card stays and its neighbour went
    await waitFor(() => {
      const shown = within(list)
        .getAllByRole('listitem')
        .map((item) => Number(item.getAttribute('aria-posinset')));
      expect(shown.some((at) => at > total / 3)).toBe(true);
    });
    expect(first).toBeInTheDocument();
    expect(first).toHaveFocus();
    expect(within(list).queryByText('Ticket 2')).not.toBeInTheDocument();
  });

  it('hands focus back to the opened card after the column scrolled it away', async () => {
    const total = WINDOWED_FROM * 5;
    boardServer({ entries: many(total, { status: 'planned', column: 'planned' }) });
    renderApp('/board');
    const planned = await column('Planned');
    const list = await within(planned).findByRole('list');
    const first = await within(list).findByRole('button', { name: /Ticket 1$/ });
    await userEvent.click(first);
    const panel = await screen.findByRole('dialog', { name: `Ticket ${key(1)}` });
    act(() => {
      planned.scrollTop = CARD_HEIGHT * (total / 2);
      fireEvent.scroll(planned);
    });
    await waitFor(() => {
      expect(within(list).queryByText('Ticket 2')).not.toBeInTheDocument();
    });

    await userEvent.keyboard('{Escape}');
    await waitFor(() => {
      expect(panel).not.toBeInTheDocument();
    });
    expect(first).toBeInTheDocument();
    expect(first).toHaveFocus();
  });

  // themes count cards with nth-child as they did when the cards sat in the column after its head
  it('keeps each card at the child position themes count, short or windowed', async () => {
    const total = WINDOWED_FROM * 5;
    boardServer({
      entries: [
        ...many(total, { status: 'planned', column: 'planned' }),
        ...many(3, { status: 'backlog', column: 'backlog' }).map((item, at) =>
          entry({ ...item.ticket, number: total + at + 1, key: key(total + at + 1) }),
        ),
      ],
    });
    renderApp('/board');
    const positions = (region: HTMLElement) =>
      within(region)
        .getAllByRole('listitem')
        .map((item) => {
          const index = Number(item.getAttribute('aria-posinset')) - 1;
          const position = [...(item.parentElement?.children ?? [])].indexOf(item) + 1;
          return (position - index - 2) % 6;
        });
    const backlog = await column('Backlog');
    await within(backlog).findAllByRole('listitem');
    expect(positions(backlog)).toEqual([0, 0, 0]);

    const planned = await column('Planned');
    await within(planned).findAllByRole('listitem');
    const first = await within(planned).findByRole('button', { name: /Ticket 1$/ });
    act(() => {
      first.focus();
    });
    act(() => {
      planned.scrollTop = CARD_HEIGHT * (total / 2) + CARD_HEIGHT / 3;
      fireEvent.scroll(planned);
    });
    await waitFor(() => {
      expect(within(planned).queryByText('Ticket 2')).not.toBeInTheDocument();
    });
    const shown = positions(planned);
    expect(shown.length).toBeGreaterThan(1);
    expect(new Set(shown)).toEqual(new Set([0]));
  });

  it('folds the not-needed column away too', async () => {
    boardServer({ entries: many(2, { status: 'not-needed', column: 'not-needed' }) });
    renderApp('/board');
    const dropped = await column('Not needed');
    expect(within(dropped).getByRole('button', { name: 'Show 2' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    expect(within(dropped).queryByText('Ticket 1')).not.toBeInTheDocument();
  });
  describe('widths', () => {
    function backlogHandle() {
      return screen.findByRole('separator', { name: 'Resize the Backlog column' });
    }

    it('uses the stored widths on the columns and on the loading skeleton', async () => {
      window.localStorage.setItem(WIDTHS, '{"backlog":300,"planned":250}');
      const server = boardServer();
      const held = gate();
      server.api.set('GET /api/v1/cards', async () => {
        await held.opened;
        return json(200, { items: [] });
      });
      renderApp('/board');
      const expected = ['300px', FLEX, FLEX, '250px', FLEX, FLEX, FLEX, FLEX].join(' ');

      const loading = (await screen.findByText('Loading tickets')).parentElement;
      expect(template(loading)).toBe(expected);
      held.open();
      const backlog = await column('Backlog');
      expect(template(backlog.parentElement)).toBe(expected);
    });

    it('keeps every column flexible without a stored width', async () => {
      boardServer();
      renderApp('/board');
      const backlog = await column('Backlog');
      expect(template(backlog.parentElement)).toBe(Array(8).fill(FLEX).join(' '));
    });

    it.each(['junk', '{"backlog":9999}', '{"backlog":100}', '{"sideways":300}'])(
      'ignores %j in the storage',
      async (raw) => {
        window.localStorage.setItem(WIDTHS, raw);
        boardServer();
        renderApp('/board');
        const backlog = await column('Backlog');
        expect(template(backlog.parentElement)).toBe(Array(8).fill(FLEX).join(' '));
      },
    );

    it('stores 16 px more than the column measures on ArrowRight', async () => {
      measureBacklog();
      boardServer();
      renderApp('/board');
      const backlog = await column('Backlog');
      const handle = await backlogHandle();
      expect(handle).toHaveAttribute('aria-valuetext', 'Automatic width');
      handle.focus();
      await userEvent.keyboard('{ArrowRight}');
      expect(window.localStorage.getItem(WIDTHS)).toBe('{"backlog":316}');
      expect(template(backlog.parentElement)).toBe(
        ['316px', FLEX, FLEX, FLEX, FLEX, FLEX, FLEX, FLEX].join(' '),
      );
      expect(handle).toHaveAttribute('aria-valuenow', '316');
    });

    it('returns the column to the flexible width on Enter', async () => {
      window.localStorage.setItem(WIDTHS, '{"backlog":300,"planned":250}');
      boardServer();
      renderApp('/board');
      const backlog = await column('Backlog');
      const handle = await backlogHandle();
      handle.focus();
      await userEvent.keyboard('{Enter}');
      expect(window.localStorage.getItem(WIDTHS)).toBe('{"planned":250}');
      expect(template(backlog.parentElement)).toBe(
        [FLEX, FLEX, FLEX, '250px', FLEX, FLEX, FLEX, FLEX].join(' '),
      );
    });

    it('removes the key when the last stored width is reset', async () => {
      window.localStorage.setItem(WIDTHS, '{"backlog":300}');
      boardServer();
      renderApp('/board');
      (await backlogHandle()).focus();
      await userEvent.keyboard('{Enter}');
      expect(window.localStorage.getItem(WIDTHS)).toBeNull();
    });

    it('writes a drag to the columns without storing it until the pointer is released', async () => {
      measureBacklog();
      Element.prototype.setPointerCapture = vi.fn();
      boardServer();
      renderApp('/board');
      const backlog = await column('Backlog');
      const handle = await backlogHandle();
      fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 100 });
      fireEvent.pointerMove(handle, { pointerId: 1, clientX: 160 });
      expect(template(backlog.parentElement)?.startsWith('360px ')).toBe(true);
      expect(window.localStorage.getItem(WIDTHS)).toBeNull();
      fireEvent.pointerUp(handle, { pointerId: 1, clientX: 160 });
      expect(window.localStorage.getItem(WIDTHS)).toBe('{"backlog":360}');
    });

    it('uses a width stored on one board on another board too', async () => {
      measureBacklog();
      const other = board({ id: OTHER_BOARD, name: 'Ops' });
      boardServer({ boards: [board(), other], entries: [entry(ticket())] });
      renderApp('/board');
      (await backlogHandle()).focus();
      await userEvent.keyboard('{ArrowRight}');

      act(() => {
        chooseBoardId(OTHER_BOARD);
      });
      await waitFor(() => {
        expect(screen.getByRole('combobox', { name: 'Board' })).toHaveTextContent('Ops');
      });
      const backlog = await column('Backlog');
      expect(template(backlog.parentElement)).toBe(
        ['316px', FLEX, FLEX, FLEX, FLEX, FLEX, FLEX, FLEX].join(' '),
      );
    });

    it('resizes a folded column too', async () => {
      boardServer({ entries: many(2, { status: 'done', column: 'done' }) });
      renderApp('/board');
      const done = await column('Done');
      expect(done).toHaveAttribute('data-folded', 'true');
      const handle = within(done).getByRole('separator', { name: 'Resize the Done column' });
      handle.focus();
      await userEvent.keyboard('{End}');
      expect(window.localStorage.getItem(WIDTHS)).toBe('{"done":640}');
    });
  });
});

describe('BoardColumns scroll', () => {
  const HEAD = 40;
  // the height jsdom reports for the column head; a test may raise it
  let headHeight = HEAD;
  const PLANNED = { status: 'planned', column: 'planned' } as const;

  function store(boardId: string, scroll: unknown) {
    window.localStorage.setItem(scrollKey(boardId), JSON.stringify(scroll));
  }

  function stored(boardId: string): unknown {
    return JSON.parse(window.localStorage.getItem(scrollKey(boardId)) ?? 'null') as unknown;
  }

  function onOther(count: number, overrides: Partial<Ticket>) {
    return Array.from({ length: count }, (_, at) =>
      entry(
        ticket({
          number: 1000 + at,
          key: key(1000 + at),
          title: `Other ${String(at + 1)}`,
          boardId: OTHER_BOARD,
          ...overrides,
        }),
      ),
    );
  }

  // jsdom lays nothing out: a card sits at its place in the list below a 40 px head
  beforeEach(() => {
    headHeight = HEAD;
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.classList.contains('db-column') ? COLUMN_HEIGHT : 0;
    });
    vi.spyOn(HTMLElement.prototype, 'scrollHeight', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.classList.contains('db-column') ? 100_000 : 0;
    });
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      if (this.classList.contains('db-card')) return CARD_HEIGHT;
      return this.classList.contains('column-head') ? headHeight : 0;
    });
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: Element,
    ) {
      if (this.classList.contains('column-head')) return new DOMRect(0, 0, 300, headHeight);
      const at = this.getAttribute('aria-posinset');
      if (at === null) return new DOMRect();
      const scrolled = this.closest('.db-column')?.scrollTop ?? 0;
      return new DOMRect(
        0,
        headHeight + (Number(at) - 1) * CARD_HEIGHT - scrolled,
        300,
        CARD_HEIGHT,
      );
    });
    Object.defineProperty(HTMLElement.prototype, 'scrollTo', {
      configurable: true,
      writable: true,
      value(this: HTMLElement, options: ScrollToOptions) {
        this.scrollTop = options.top ?? 0;
        // a browser reports the scroll in a later frame
        window.setTimeout(() => {
          fireEvent.scroll(this);
        });
      },
    });
    return () => {
      Reflect.deleteProperty(HTMLElement.prototype, 'scrollTo');
    };
  });

  describe('restoring', () => {
    it('brings the stored card of a long column to the top of the column', async () => {
      const total = WINDOWED_FROM * 5;
      store(BOARD_ID, { left: 0, columns: { planned: { key: key(150), top: 14_900 } } });
      boardServer({ entries: many(total, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      expect(await within(planned).findByText('Ticket 150')).toBeInTheDocument();
      // the card is at index 149; unmeasured cards count as 112 px until they are in view
      expect(planned.scrollTop).toBeGreaterThan(CARD_HEIGHT * 140);
      expect(planned.scrollTop).toBeGreaterThan(CARD_HEIGHT * 140);
      expect(planned.scrollTop).toBeLessThan(CARD_HEIGHT * 170);
    });

    it('keeps the stored card of a long column below a taller head', async () => {
      const total = WINDOWED_FROM * 5;
      async function restoredTop(): Promise<number> {
        store(BOARD_ID, { left: 0, columns: { planned: { key: key(150), top: 14_900 } } });
        boardServer({ entries: many(total, PLANNED) });
        const view = renderApp('/board');
        const planned = await column('Planned');
        await within(planned).findByText('Ticket 150');
        const top = planned.scrollTop;
        view.unmount();
        return top;
      }
      const low = await restoredTop();
      headHeight = HEAD + 50;
      // the card stops 50 px earlier, so it still starts right below the taller head
      expect(await restoredTop()).toBe(low - 50);
    });

    it('puts the stored card of a short column right below the head', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: key(20), top: 12 } } });
      boardServer({ entries: many(30, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 20');
      expect(planned.scrollTop).toBe(CARD_HEIGHT * 19);
    });

    it('scrolls a short column to the stored pixels without an anchor', async () => {
      store(BOARD_ID, { left: 0, columns: { backlog: { key: null, top: 120 } } });
      boardServer({ entries: many(3, {}) });
      renderApp('/board');
      const backlog = await column('Backlog');
      expect(backlog.scrollTop).toBe(120);
    });

    it('scrolls the row of columns sideways', async () => {
      store(BOARD_ID, { left: 240, columns: {} });
      boardServer();
      renderApp('/board');
      const backlog = await column('Backlog');
      expect(backlog.parentElement?.scrollLeft).toBe(240);
    });

    it('leaves a board without a record at the top', async () => {
      boardServer({ entries: many(30, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 1');
      expect(planned.scrollTop).toBe(0);
      expect(planned.parentElement?.scrollLeft).toBe(0);
      expect(window.localStorage.getItem(scrollKey(BOARD_ID))).toBeNull();
    });

    it('uses the pixels when a filter hides the anchor card', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: key(20), top: 777 } } });
      boardServer({ entries: many(30, PLANNED) });
      renderApp('/board?q=Ticket 3');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 30');
      expect(within(planned).queryByText('Ticket 20')).not.toBeInTheDocument();
      expect(planned.scrollTop).toBe(777);
    });

    it('uses the pixels when the anchor card moved to another column', async () => {
      store(BOARD_ID, { left: 0, columns: { backlog: { key: key(5), top: 90 } } });
      boardServer({ entries: [...many(3, {}), ...many(30, PLANNED).slice(4, 5)] });
      renderApp('/board');
      const backlog = await column('Backlog');
      expect(backlog.scrollTop).toBe(90);
    });

    it('skips a folded column and keeps its entry', async () => {
      const saved = { left: 0, columns: { done: { key: key(2), top: 400 } } };
      store(BOARD_ID, saved);
      boardServer({ entries: many(3, { status: 'done', column: 'done' }) });
      renderApp('/board');
      const done = await column('Done');
      expect(done).toHaveAttribute('data-folded', 'true');
      expect(done.scrollTop).toBe(0);
      await userEvent.click(within(done).getByRole('button', { name: 'Show 3' }));
      expect(done.scrollTop).toBe(0);
      expect(stored(BOARD_ID)).toEqual(saved);
    });

    it.each([
      'junk',
      '{"left":-5,"columns":{}}',
      '{"left":0,"columns":{"planned":{"key":"ARC-0002","top":-1}}}',
    ])('ignores %j in the storage', async (raw) => {
      window.localStorage.setItem(scrollKey(BOARD_ID), raw);
      boardServer({ entries: many(30, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 1');
      expect(planned.scrollTop).toBe(0);
    });

    it('shows the board without a restore when the storage is blocked', async () => {
      vi.spyOn(Storage.prototype, 'getItem').mockImplementation((name) => {
        if (name === scrollKey(BOARD_ID)) throw new DOMException('blocked', 'SecurityError');
        return null;
      });
      boardServer({ entries: many(30, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 1');
      expect(planned.scrollTop).toBe(0);
    });

    it('moves no focus and starts no drag or selection', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: key(20), top: 12 } } });
      boardServer({ entries: many(30, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 20');
      expect(document.body).toHaveFocus();
      expect(planned).not.toHaveAttribute('data-drop');
      expect(within(planned).queryByRole('checkbox', { checked: true })).not.toBeInTheDocument();
    });

    it('does not reset a column the viewer scrolled since when the cards are fetched again', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: key(20), top: 12 } } });
      const server = boardServer({ entries: many(30, PLANNED) });
      const { queryClient } = renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 20');
      act(() => {
        planned.scrollTop = 700;
      });

      // a ticket arrives, so the column holds other cards than the ones restored for
      server.api.set('GET /api/v1/cards', () =>
        json(200, { items: many(31, PLANNED).map((item) => cardOf(item.ticket)) }),
      );
      await act(async () => {
        await queryClient.invalidateQueries();
      });
      await within(planned).findByText('Ticket 31');
      expect(planned.scrollTop).toBe(700);
    });

    it('does not reset a column the viewer scrolled since when the filter changes', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: key(20), top: 12 } } });
      boardServer({ entries: many(30, PLANNED) });
      const { router } = renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 20');
      act(() => {
        planned.scrollTop = 700;
      });

      await act(async () => {
        await router.navigate('/board?q=Ticket 2');
      });
      await waitFor(() => {
        expect(within(planned).queryByText('Ticket 3')).not.toBeInTheDocument();
      });
      expect(planned.scrollTop).toBe(700);
    });

    it('does not restore again when the columns come back after a filter without matches', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: key(20), top: 12 } } });
      boardServer({ entries: many(30, PLANNED) });
      const { router } = renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 20');
      expect(planned.scrollTop).toBe(CARD_HEIGHT * 19);

      await act(async () => {
        await router.navigate('/board?q=nothing');
      });
      await screen.findByText('No tickets match these filters');
      await act(async () => {
        await router.navigate('/board');
      });
      const again = await column('Planned');
      await within(again).findByText('Ticket 1');
      expect(again.scrollTop).toBe(0);
    });
  });

  describe('saving', () => {
    it('stores the anchor card and the pixels of a column when its scrolling ends', async () => {
      boardServer({ entries: many(30, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 1');

      act(() => {
        planned.scrollTop = 250;
        fireEvent.scroll(planned);
      });
      expect(stored(BOARD_ID)).toBeNull();
      fireEvent(planned, new Event('scrollend'));
      expect(stored(BOARD_ID)).toEqual({
        left: 0,
        columns: { planned: { key: key(3), top: 250 } },
      });
    });

    it('stores the anchor card of a long column', async () => {
      boardServer({ entries: many(WINDOWED_FROM * 5, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 1');

      act(() => {
        planned.scrollTop = CARD_HEIGHT * 100;
        fireEvent.scroll(planned);
      });
      await waitFor(() => {
        expect(within(planned).queryByText('Ticket 1')).not.toBeInTheDocument();
      });
      // the list settles on the measured card heights, so the stop is wherever it landed
      const top = planned.scrollTop;
      fireEvent(planned, new Event('scrollend'));
      expect(stored(BOARD_ID)).toEqual({
        left: 0,
        columns: { planned: { key: key(Math.floor(top / CARD_HEIGHT) + 1), top } },
      });
    });

    it('stores the sideways scroll of the row when its scrolling ends', async () => {
      boardServer();
      renderApp('/board');
      const row = (await column('Backlog')).parentElement;
      if (row === null) throw new Error('the columns have no row');

      act(() => {
        row.scrollLeft = 180;
        fireEvent.scroll(row);
      });
      expect(stored(BOARD_ID)).toBeNull();
      fireEvent(row, new Event('scrollend'));
      expect(stored(BOARD_ID)).toEqual({ left: 180, columns: {} });
    });

    it('forgets a column that is scrolled back to the top', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: key(20), top: 12 } } });
      boardServer({ entries: many(30, PLANNED) });
      renderApp('/board');
      const planned = await column('Planned');
      await within(planned).findByText('Ticket 20');

      act(() => {
        planned.scrollTop = 0;
      });
      fireEvent(planned, new Event('scrollend'));
      expect(stored(BOARD_ID)).toBeNull();
    });
  });

  describe('switching boards', () => {
    const OTHER = board({ id: OTHER_BOARD, name: 'Ops' });

    function twoBoards() {
      boardServer({
        boards: [board(), OTHER],
        entries: [...many(30, PLANNED), ...onOther(30, PLANNED)],
      });
    }

    async function choose(id: string, name: string) {
      act(() => {
        chooseBoardId(id);
      });
      await waitFor(() => {
        expect(screen.getByRole('combobox', { name: 'Board' })).toHaveTextContent(name);
      });
      const planned = await column('Planned');
      await within(planned).findByText(id === OTHER_BOARD ? 'Other 1' : 'Ticket 1');
      return planned;
    }

    it('restores the record of the other board and never writes into its key', async () => {
      const mine = { left: 0, columns: { planned: { key: null, top: 300 } } };
      const theirs = { left: 0, columns: { planned: { key: null, top: 150 } } };
      store(BOARD_ID, mine);
      store(OTHER_BOARD, theirs);
      twoBoards();
      renderApp('/board');
      const first = await column('Planned');
      await within(first).findByText('Ticket 1');
      expect(first.scrollTop).toBe(300);

      const second = await choose(OTHER_BOARD, 'Ops');
      expect(second.scrollTop).toBe(150);
      expect(stored(BOARD_ID)).toEqual(mine);
      expect(stored(OTHER_BOARD)).toEqual(theirs);

      act(() => {
        second.scrollTop = 170;
      });
      fireEvent(second, new Event('scrollend'));
      expect(stored(BOARD_ID)).toEqual(mine);
      expect(stored(OTHER_BOARD)).toEqual({
        left: 0,
        columns: { planned: { key: key(1001), top: 170 } },
      });
    });

    it('restores a board again when it comes back', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: null, top: 300 } } });
      twoBoards();
      renderApp('/board');
      await choose(BOARD_ID, 'Main');
      const other = await choose(OTHER_BOARD, 'Ops');
      expect(other.scrollTop).toBe(0);

      const back = await choose(BOARD_ID, 'Main');
      expect(back.scrollTop).toBe(300);
    });

    it('starts a board without a record at the top even when the columns stay in the page', async () => {
      store(BOARD_ID, { left: 0, columns: { planned: { key: null, top: 300 } } });
      twoBoards();
      renderApp('/board');
      await choose(OTHER_BOARD, 'Ops');
      const mine = await choose(BOARD_ID, 'Main');
      expect(mine.scrollTop).toBe(300);

      const other = await choose(OTHER_BOARD, 'Ops');
      expect(other.scrollTop).toBe(0);
      expect(stored(OTHER_BOARD)).toBeNull();
    });
  });
});
