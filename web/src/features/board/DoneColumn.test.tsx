import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, board, boardServer, cardOf, ticket } from '../../test/boardServer';
import { CARD_HEIGHT, layOut } from '../../test/boardLayout';
import { interfaceServer, json } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import type { TicketCard } from '../tickets/queries';
import { WINDOWED_FROM } from './BoardColumns';
import { chooseBoardId } from './useBoardChoice';

const DAY = 24 * 60 * 60 * 1000;
// Local noon, so the day sections do not depend on the zone of the machine.
const NOW = new Date(2026, 11, 7, 12, 0, 0).getTime();
const OTHER_BOARD = '0190a0b0-0000-7000-8000-0000000000b2';

beforeEach(() => {
  vi.useFakeTimers({ toFake: ['Date'] });
  vi.setSystemTime(NOW);
  layOut();
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// A done card finished `ago` milliseconds before the fixed clock.
function done(number: number, ago: number, overrides: Partial<TicketCard> = {}): TicketCard {
  return {
    ...cardOf(ticket({ number, title: `Done ${String(number)}`, status: 'done', column: 'done' })),
    doneAt: NOW - ago,
    ...overrides,
  };
}

async function setup(
  cards: TicketCard[],
  seed: Parameters<typeof interfaceServer>[0] = {},
  path = '/board',
  boards = [board()],
) {
  const settings = interfaceServer({
    foldedColumns: { [BOARD_ID]: [], [OTHER_BOARD]: [] },
    saved: true,
    ...seed,
  });
  const server = boardServer({ boards, entries: [] });
  for (const [route, handler] of Object.entries(settings.routes)) server.api.set(route, handler);
  server.api.set('GET /api/v1/cards', () => json(200, { items: cards }));
  renderApp(path);
  const column = await screen.findByRole('region', { name: 'Done' });
  return { column, settings };
}

function head(column: HTMLElement, name: string) {
  return within(column).getByRole('button', { name });
}

function titlesOf(column: HTMLElement): string[] {
  return within(column)
    .queryAllByText(/^Done \d+$/)
    .map((node) => node.textContent);
}

describe('done sections by time', () => {
  it('groups newest first and starts Older folded', async () => {
    const { column } = await setup([
      done(1, 20 * DAY),
      done(2, 3 * DAY),
      done(3, 60 * 1000),
      done(4, 25 * DAY),
    ]);
    expect(head(column, 'Today (1)')).toHaveAttribute('aria-expanded', 'true');
    expect(head(column, 'Last 7 days (1)')).toHaveAttribute('aria-expanded', 'true');
    expect(head(column, 'Older (2)')).toHaveAttribute('aria-expanded', 'false');
    expect(titlesOf(column)).toEqual(['Done 3', 'Done 2']);
    expect(column.querySelector('.count')).toHaveTextContent('4');
  });

  it('opens and folds a section from its head, without saving anything', async () => {
    const user = userEvent.setup();
    const { column, settings } = await setup([done(1, 20 * DAY), done(2, 60 * 1000)]);
    await user.click(head(column, 'Older (1)'));
    expect(head(column, 'Older (1)')).toHaveAttribute('aria-expanded', 'true');
    expect(titlesOf(column)).toEqual(['Done 2', 'Done 1']);
    await user.click(head(column, 'Today (1)'));
    expect(titlesOf(column)).toEqual(['Done 1']);
    expect(settings.patches).toEqual([]);
  });

  it('lists a card awaiting merge first, whatever its age', async () => {
    const { column } = await setup([
      done(1, 60 * 1000),
      done(2, 90 * DAY, { awaitingMerge: true }),
    ]);
    const heads = within(column)
      .getAllByRole('button', { name: /\(\d+\)$/ })
      .map((button) => button.getAttribute('aria-label'));
    expect(heads).toEqual(['Awaiting merge (1)', 'Today (1)']);
    expect(titlesOf(column)).toEqual(['Done 2', 'Done 1']);
  });

  it('keeps the heads and cards of a long column in one windowed list', async () => {
    const cards = Array.from({ length: WINDOWED_FROM + 20 }, (_, at) =>
      done(at + 1, (at + 1) * 1000),
    );
    const { column } = await setup(cards);
    expect(column.querySelector('.is-windowed')).not.toBeNull();
    expect(head(column, `Today (${String(cards.length)})`)).toBeInTheDocument();
    expect(titlesOf(column).length).toBeLessThan(cards.length);
    expect(titlesOf(column)[0]).toBe('Done 1');
  });
});

describe('done sections by spec', () => {
  it('orders by the newest ticket, puts No spec last and folds a week-old spec', async () => {
    const { column } = await setup(
      [
        done(1, 2 * DAY, { spec: '001-login' }),
        done(2, 60 * 1000),
        done(3, 1 * DAY, { spec: '002-board' }),
        done(4, 9 * DAY, { spec: '003-old' }),
      ],
      { doneGrouping: 'spec' },
    );
    const heads = within(column)
      .getAllByRole('button', { name: /\(\d+\)$/ })
      .map((button) => button.getAttribute('aria-label'));
    expect(heads).toEqual(['002-board (1)', '001-login (1)', '003-old (1)', 'No spec (1)']);
    expect(head(column, '003-old (1)')).toHaveAttribute('aria-expanded', 'false');
    expect(titlesOf(column)).toEqual(['Done 3', 'Done 1', 'Done 2']);
  });

  it('switches from the column menu and saves at once', async () => {
    const user = userEvent.setup();
    const { column, settings } = await setup([
      done(1, 60 * 1000, { spec: '001-login' }),
      done(2, 2 * DAY),
    ]);
    expect(head(column, 'Today (1)')).toBeInTheDocument();
    await user.click(within(column).getByRole('button', { name: 'Done column options' }));
    const menu = screen.getByRole('menu', { name: 'Done column options' });
    expect(within(menu).getByRole('menuitemradio', { name: 'Time' })).toBeChecked();
    await user.click(within(menu).getByRole('menuitemradio', { name: 'Spec' }));
    expect(head(column, '001-login (1)')).toBeInTheDocument();
    expect(head(column, 'No spec (1)')).toBeInTheDocument();
    await waitFor(() => {
      expect(settings.patches).toEqual([{ doneGrouping: 'spec' }]);
    });
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
  });
});

describe('done archive', () => {
  const cards = [
    done(1, 60 * 1000),
    done(2, 10 * DAY),
    done(3, 30 * DAY),
    done(4, 30 * DAY, { awaitingMerge: true }),
  ];

  it('holds back old cards, counts them and keeps cards awaiting merge', async () => {
    const { column } = await setup(cards, { doneArchiveDays: 7 });
    expect(titlesOf(column)).toEqual(['Done 4', 'Done 1']);
    expect(within(column).getByText('2 archived')).toBeInTheDocument();
    expect(column.querySelector('.count')).toHaveTextContent('2');
  });

  it('archives nothing while the setting is 0', async () => {
    const { column } = await setup(cards);
    expect(within(column).queryByText(/archived/)).not.toBeInTheDocument();
    expect(column.querySelector('.count')).toHaveTextContent('4');
  });

  it('shows them from the column menu without storing the choice', async () => {
    const user = userEvent.setup();
    const { column, settings } = await setup(cards, { doneArchiveDays: 7 });
    await user.click(within(column).getByRole('button', { name: 'Done column options' }));
    await user.click(screen.getByRole('menuitemcheckbox', { name: 'Show archived (2)' }));
    expect(within(column).queryByText(/archived/)).not.toBeInTheDocument();
    await user.click(head(column, 'Older (2)'));
    expect(titlesOf(column)).toEqual(['Done 4', 'Done 1', 'Done 2', 'Done 3']);
    expect(settings.patches).toEqual([]);
    await user.click(within(column).getByRole('button', { name: 'Done column options' }));
    expect(screen.getByRole('menuitemcheckbox', { name: 'Show archived' })).toBeChecked();
  });

  it('offers no archive entry when nothing is archived', async () => {
    const user = userEvent.setup();
    const { column } = await setup([done(1, 60 * 1000)], { doneArchiveDays: 7 });
    await user.click(within(column).getByRole('button', { name: 'Done column options' }));
    expect(screen.queryByRole('menuitemcheckbox')).not.toBeInTheDocument();
  });

  it('cuts at the day: exactly the number of days is not archived', async () => {
    const { column } = await setup([done(1, 7 * DAY), done(2, 7 * DAY + 1)], {
      doneArchiveDays: 7,
    });
    expect(within(column).getByText('1 archived')).toBeInTheDocument();
    expect(head(column, 'Older (1)')).toBeInTheDocument();
  });
});

describe('done column and the board filter', () => {
  it('opens every section and finds archived cards', async () => {
    const { column } = await setup(
      [done(1, 60 * 1000), done(2, 20 * DAY), done(3, 40 * DAY)],
      { doneArchiveDays: 7 },
      '/board?q=Done',
    );
    await waitFor(() => {
      expect(titlesOf(column)).toEqual(['Done 1', 'Done 2', 'Done 3']);
    });
    expect(head(column, 'Older (2)')).toHaveAttribute('aria-expanded', 'true');
    expect(within(column).queryByText(/archived/)).not.toBeInTheDocument();
  });

  it('holds the section heads still while it is on', async () => {
    const user = userEvent.setup();
    const { column } = await setup([done(1, 20 * DAY), done(2, 60 * 1000)], {}, '/board?q=Done');
    const older = head(column, 'Older (1)');
    expect(older).toHaveAttribute('aria-disabled', 'true');
    await user.click(older);
    expect(titlesOf(column)).toEqual(['Done 2', 'Done 1']);
  });

  it('shows how many of the done cards match', async () => {
    const { column } = await setup([done(1, 60 * 1000), done(2, 20 * DAY)], {}, '/board?q=Done 2');
    await waitFor(() => {
      expect(column.querySelector('.count')).toHaveTextContent('1 of 2');
    });
  });
});

// A minute passes: the clock is the only thing that changes, the cards stay.
async function pass(minutes: number, at: number) {
  vi.setSystemTime(at);
  await act(async () => {
    await vi.advanceTimersByTimeAsync(minutes * 60 * 1000);
  });
}

describe('done sections follow the clock', () => {
  beforeEach(() => {
    vi.useFakeTimers({ toFake: ['Date', 'setInterval', 'clearInterval'] });
    vi.setSystemTime(NOW);
  });

  it('moves a card from Today to Last 7 days when midnight passes', async () => {
    const { column } = await setup([done(1, 11 * 60 * 60 * 1000)]);
    expect(head(column, 'Today (1)')).toBeInTheDocument();
    await pass(1, new Date(2026, 11, 8, 0, 30, 0).getTime());
    expect(head(column, 'Last 7 days (1)')).toBeInTheDocument();
    expect(within(column).queryByRole('button', { name: /^Today/ })).not.toBeInTheDocument();
  });

  it('moves a card to the archive once the cutoff passes', async () => {
    const { column } = await setup([done(1, 6 * DAY), done(2, 60 * 1000)], { doneArchiveDays: 7 });
    expect(titlesOf(column)).toEqual(['Done 2', 'Done 1']);
    expect(within(column).queryByText(/archived/)).not.toBeInTheDocument();
    await pass(1, NOW + 2 * DAY);
    expect(within(column).getByText('1 archived')).toBeInTheDocument();
    expect(titlesOf(column)).toEqual(['Done 2']);
  });
});

describe('done column details', () => {
  it('keeps a focused section head in a windowed column while it scrolls away', async () => {
    const cards = Array.from({ length: WINDOWED_FROM * 3 }, (_, at) =>
      done(at + 1, (at + 1) * 1000),
    );
    const { column } = await setup(cards);
    const today = head(column, `Today (${String(cards.length)})`);
    act(() => {
      today.focus();
    });
    act(() => {
      column.scrollTop = CARD_HEIGHT * cards.length;
      fireEvent.scroll(column);
    });
    await waitFor(() => {
      expect(within(column).queryByText('Done 1')).not.toBeInTheDocument();
    });
    expect(today).toBeInTheDocument();
    expect(today).toHaveFocus();
  });

  it('numbers the cards among themselves and leaves the heads out of the count', async () => {
    const { column } = await setup([done(1, 20 * DAY), done(2, 2 * DAY), done(3, 60 * 1000)]);
    const list = within(column).getByRole('list', { name: 'Done, 3 tickets' });
    const positions = within(list)
      .getAllByRole('listitem')
      .map((item) => [item.getAttribute('aria-posinset'), item.getAttribute('aria-setsize')]);
    // Today, its card, Last 7 days, its card; Older is folded and its card out of the page
    expect(positions).toEqual([
      [null, null],
      ['1', '3'],
      [null, null],
      ['2', '3'],
      [null, null],
    ]);
  });

  it('keeps the menu inside the window when the column sits at its edge', async () => {
    const user = userEvent.setup();
    const { column } = await setup([done(1, 60 * 1000)]);
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: Element,
    ) {
      return this.tagName === 'BUTTON' && this.getAttribute('aria-label') === 'Done column options'
        ? new DOMRect(window.innerWidth - 24, 40, 24, 24)
        : new DOMRect();
    });
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.classList.contains('menu') ? 160 : 0;
    });
    await user.click(within(column).getByRole('button', { name: 'Done column options' }));
    const menu = screen.getByRole('menu', { name: 'Done column options' });
    expect(menu.style.left).toBe(`${String(window.innerWidth - 160 - 8)}px`);
    expect(menu.style.top).toBe('68px');
  });

  it('drops the count from the archive entry once archived cards show', async () => {
    const user = userEvent.setup();
    const { column } = await setup([done(1, 60 * 1000), done(2, 30 * DAY)], {
      doneArchiveDays: 7,
    });
    await user.click(within(column).getByRole('button', { name: 'Done column options' }));
    await user.click(screen.getByRole('menuitemcheckbox', { name: 'Show archived (1)' }));
    await user.click(within(column).getByRole('button', { name: 'Done column options' }));
    expect(screen.getByRole('menuitemcheckbox', { name: 'Show archived' })).toBeChecked();
  });

  it('offers no archive entry while a board filter is on', async () => {
    const user = userEvent.setup();
    const { column } = await setup(
      [done(1, 60 * 1000), done(2, 30 * DAY)],
      { doneArchiveDays: 7 },
      '/board?q=Done',
    );
    await waitFor(() => {
      expect(titlesOf(column)).toEqual(['Done 1', 'Done 2']);
    });
    await user.click(within(column).getByRole('button', { name: 'Done column options' }));
    expect(screen.getByRole('menu', { name: 'Done column options' })).toBeInTheDocument();
    expect(screen.queryByRole('menuitemcheckbox')).not.toBeInTheDocument();
  });

  it('keeps the archive and the open sections to the board they were chosen on', async () => {
    const user = userEvent.setup();
    const other = board({ id: OTHER_BOARD, name: 'Ops' });
    const cards = [done(1, 60 * 1000), done(2, 30 * DAY)];
    await setup(cards, { doneArchiveDays: 7 }, '/board', [board(), other]);
    const switchTo = async (id: string, name: string) => {
      act(() => {
        chooseBoardId(id);
      });
      await waitFor(() => {
        expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent(name);
      });
      return screen.findByRole('region', { name: 'Done' });
    };
    // both boards are loaded once, so the switch back shows the cards at once
    await switchTo(OTHER_BOARD, 'Ops');
    const first = await switchTo(BOARD_ID, board().name);
    await user.click(within(first).getByRole('button', { name: 'Done column options' }));
    await user.click(screen.getByRole('menuitemcheckbox', { name: 'Show archived (1)' }));
    expect(within(first).queryByText(/archived/)).not.toBeInTheDocument();
    const second = await switchTo(OTHER_BOARD, 'Ops');
    expect(within(second).getByText('1 archived')).toBeInTheDocument();
  });
});
