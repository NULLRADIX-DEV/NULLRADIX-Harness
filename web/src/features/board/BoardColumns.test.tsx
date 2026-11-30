import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';
import type { Ticket } from '../tickets/queries';
import { WINDOWED_FROM } from './BoardColumns';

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

function column(name: string) {
  return screen.findByRole('region', { name });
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
});
