import { fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { boardServer, cardOf, entry, ticket } from '../../test/boardServer';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { renderWithQuery as render } from '../../test/renderWithQuery';
import type { Ticket } from '../tickets/queries';
import { TicketCard } from './TicketCard';
import { cardEdit } from './editStore';

afterEach(() => {
  cardEdit.stop('ARC-0001');
});

const PATCH = 'PATCH /api/v1/tickets/ARC-0001';

async function setup(overrides: Partial<Ticket> = {}) {
  const server = boardServer({
    entries: [entry(ticket({ number: 1, title: 'Rename me', priority: 'high', ...overrides }))],
  });
  renderApp('/board');
  const title = await screen.findByText('Rename me');
  const card = title.closest<HTMLElement>('article');
  if (card === null) throw new Error('no card');
  return { server, card, title };
}

async function startRename(
  user: ReturnType<typeof userEvent.setup>,
  card: HTMLElement,
  keys = 'e',
) {
  within(card)
    .getByRole('button', { name: /Rename me/ })
    .focus();
  await user.keyboard(keys);
}

function savedTitle(server: ReturnType<typeof boardServer>) {
  return server.entries.get('ARC-0001')?.ticket.title;
}

describe('editing the title on the card', () => {
  it('saves a new title on Enter with the ticket version and opens nothing', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    await startRename(user, card);
    const input = within(card).getByRole('textbox', { name: 'Title of ARC-0001' });
    expect(input).toHaveFocus();
    await user.clear(input);
    await user.type(input, 'Renamed here{Enter}');
    expect(await within(card).findByText('Renamed here')).toBeInTheDocument();
    expect(savedTitle(server)).toBe('Renamed here');
    expect(screen.queryByRole('dialog')).toBeNull();
    expect(within(card).getByRole('button', { name: /Renamed here/ })).toHaveFocus();
  });

  it('keeps the old title on Escape and sends nothing', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    const patch = vi.fn();
    server.api.set(PATCH, () => {
      patch();
      return problem(500, 'boom', 'no');
    });
    await startRename(user, card);
    await user.type(within(card).getByRole('textbox'), ' changed{Escape}');
    expect(await within(card).findByText('Rename me')).toBeInTheDocument();
    expect(within(card).queryByRole('textbox')).toBeNull();
    expect(patch).not.toHaveBeenCalled();
  });

  it('saves a changed title when the field loses focus, but not an unchanged one', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    const patch = vi.fn();
    const real = server.api.get(PATCH);
    server.api.set(PATCH, (request) => {
      patch();
      return real?.(request) ?? problem(500, 'boom', 'no');
    });
    await startRename(user, card);
    await user.click(document.body);
    expect(within(card).queryByRole('textbox')).toBeNull();
    expect(patch).not.toHaveBeenCalled();
    await startRename(user, card, '{F2}');
    await user.type(within(card).getByRole('textbox'), ' too');
    await user.click(document.body);
    expect(await within(card).findByText('Rename me too')).toBeInTheDocument();
    expect(savedTitle(server)).toBe('Rename me too');
  });

  it('keeps the old title and shows a danger toast on a version conflict', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    server.api.set(PATCH, () => problem(409, 'version-conflict', 'the ticket changed'));
    await startRename(user, card);
    await user.type(within(card).getByRole('textbox'), ' lost{Enter}');
    expect(await screen.findByRole('alert')).toHaveTextContent('changed in the meantime');
    expect(await within(card).findByText('Rename me')).toBeInTheDocument();
    expect(savedTitle(server)).toBe('Rename me');
  });

  it('does not save an empty title', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    await startRename(user, card);
    await user.clear(within(card).getByRole('textbox'));
    await user.keyboard('{Enter}');
    expect(await within(card).findByText('Rename me')).toBeInTheDocument();
    expect(savedTitle(server)).toBe('Rename me');
  });

  it.each(['{F2}', 'e'])('starts on %s while the card is focused', async (keys) => {
    const user = userEvent.setup();
    const { card } = await setup();
    within(card)
      .getByRole('button', { name: /Rename me/ })
      .focus();
    await user.keyboard(keys);
    expect(await within(card).findByRole('textbox', { name: 'Title of ARC-0001' })).toHaveFocus();
  });

  it('does not take the E key while typing in the field', async () => {
    const user = userEvent.setup();
    const { card } = await setup();
    await startRename(user, card);
    await user.type(within(card).getByRole('textbox'), 'e');
    expect(within(card).getByRole('textbox')).toHaveValue('Rename mee');
  });
});

describe('the title click on a card', () => {
  it('opens at once on a single click, with no timer to wait for', () => {
    const onOpen = vi.fn();
    const edit = {
      rename: vi.fn(),
      setPriority: vi.fn(),
      setLabels: vi.fn(),
      knownLabels: () => [],
    };
    render(<TicketCard ticket={cardOf(ticket())} onOpen={onOpen} edit={edit} />);
    fireEvent.click(screen.getByText('Show the board'));
    expect(onOpen).toHaveBeenCalledOnce();
  });
});

describe('the priority badge on a card', () => {
  it('sets the priority from a menu with the usual toast and Undo, opening nothing', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    await user.click(within(card).getByRole('button', { name: 'Priority High, change' }));
    expect(screen.queryByRole('dialog')).toBeNull();
    const menu = screen.getByRole('menu', { name: 'Priority of ARC-0001' });
    expect(within(menu).getAllByRole('menuitemradio')).toHaveLength(4);
    await user.click(within(menu).getByRole('menuitemradio', { name: 'Low' }));
    await screen.findAllByText('ARC-0001 priority set to Low');
    expect(server.entries.get('ARC-0001')?.ticket.priority).toBe('low');
    expect(await within(card).findByText('Low')).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).toBeNull();
    await user.click(screen.getByRole('button', { name: 'Undo' }));
    await waitFor(() => {
      expect(server.entries.get('ARC-0001')?.ticket.priority).toBe('high');
    });
  });

  it('keeps the menu inside the window when the badge sits at its edge', async () => {
    const user = userEvent.setup();
    const { card } = await setup();
    vi.spyOn(Element.prototype, 'getBoundingClientRect').mockImplementation(function (
      this: Element,
    ) {
      return this.tagName === 'BUTTON' && this.classList.contains('card-prio')
        ? new DOMRect(window.innerWidth - 40, 10, 40, 20)
        : new DOMRect();
    });
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.classList.contains('menu') ? 120 : 0;
    });
    await user.click(within(card).getByRole('button', { name: 'Priority High, change' }));
    const menu = screen.getByRole('menu', { name: 'Priority of ARC-0001' });
    expect(menu.style.left).toBe(`${String(window.innerWidth - 120 - 8)}px`);
  });

  it('closes on Escape without a change and hands the focus back', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    const badge = within(card).getByRole('button', { name: 'Priority High, change' });
    await user.click(badge);
    expect(
      within(screen.getByRole('menu')).getByRole('menuitemradio', { name: 'High' }),
    ).toHaveFocus();
    await user.keyboard('{Escape}');
    expect(screen.queryByRole('menu')).toBeNull();
    expect(badge).toHaveFocus();
    expect(server.entries.get('ARC-0001')?.ticket.priority).toBe('high');
  });

  it('keeps the priority and shows a danger toast on a conflict', async () => {
    const user = userEvent.setup();
    const { server, card } = await setup();
    server.api.set(PATCH, () => problem(409, 'version-conflict', 'the ticket changed'));
    await user.click(within(card).getByRole('button', { name: 'Priority High, change' }));
    await user.click(screen.getByRole('menuitemradio', { name: 'Urgent' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('changed in the meantime');
    expect(within(card).getByText('High')).toBeInTheDocument();
  });

  it('is not selecting or dragging the card', async () => {
    const user = userEvent.setup();
    const { card } = await setup();
    const badge = within(card).getByRole('button', { name: 'Priority High, change' });
    await user.keyboard('{Control>}');
    await user.click(badge);
    await user.keyboard('{/Control}');
    expect(card).not.toHaveAttribute('data-selected');
  });
});
