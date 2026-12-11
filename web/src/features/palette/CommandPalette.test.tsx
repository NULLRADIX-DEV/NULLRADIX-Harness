import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, board, boardServer, cardOf, entry, ticket } from '../../test/boardServer';
import { configView, statusDto } from '../../test/dispatcherFixture';
import { json, problem } from '../../test/fakeApi';
import { gate } from '../../test/gate';
import { renderApp } from '../../test/renderApp';

const OTHER_BOARD = '0190a0b0-0000-7000-8000-0000000000b9';

function server() {
  const result = boardServer({
    boards: [board(), board({ id: OTHER_BOARD, name: 'Side' })],
    entries: [
      entry(ticket({ number: 7, title: 'Style the login', labels: ['frontend'] })),
      entry(ticket({ number: 8, title: 'Price list', boardId: OTHER_BOARD })),
    ],
  });
  result.api.set('GET /api/v1/dispatcher', () => json(200, statusDto()));
  result.api.set('GET /api/v1/dispatcher/config', () => json(200, configView()));
  // an empty inbox keeps the page from showing its own failure beside the one a test expects
  result.api.set('GET /api/v1/me/inbox', () =>
    json(200, {
      items: [],
      counts: { merge: 0, setup: 0, question: 0, accept: 0, blocked: 0, planning: 0, note: 0 },
      total: 0,
      orderVersion: 1,
    }),
  );
  return result;
}

function palette() {
  return screen.queryByRole('dialog', { name: 'Search and commands' });
}

function field() {
  return screen.getByRole('combobox', { name: 'Search boards, tickets, settings and actions' });
}

async function openWithKeys(keys = '{Control>}k{/Control}') {
  await userEvent.keyboard(keys);
  expect(palette()).toBeInTheDocument();
}

function results() {
  return within(screen.getByRole('listbox', { name: 'Results' }));
}

function selected() {
  return results().getByRole('option', { selected: true });
}

beforeEach(() => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Windows NT 10.0)');
});

describe('CommandPalette', () => {
  it('describes the search field with the keys and the ticket hint', async () => {
    server();
    renderApp('/inbox');
    await screen.findByRole('link', { name: 'Inbox' });
    await openWithKeys();
    expect(field()).toHaveAccessibleDescription(
      'Tickets show after typing. \u2191 \u2193 Select Enter Open Esc Close',
    );
  });

  it('opens on Ctrl+K with the field focused and gives the focus back on Escape', async () => {
    server();
    renderApp('/inbox');
    const inbox = await screen.findByRole('link', { name: 'Inbox' });
    inbox.focus();
    await openWithKeys();
    expect(field()).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(palette()).toBeNull();
    expect(inbox).toHaveFocus();

    // off Apple systems Cmd+K is not the shortcut
    await userEvent.keyboard('{Meta>}k{/Meta}');
    expect(palette()).toBeNull();
  });

  it('opens from the search button of the sidebar and gives the focus back to it', async () => {
    server();
    renderApp('/inbox');
    const button = await screen.findByRole('button', { name: /^Search/ });
    expect(button).toHaveAttribute('aria-keyshortcuts', 'Control+K');
    expect(button).toHaveTextContent('Ctrl K');
    await userEvent.click(button);
    expect(field()).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(button).toHaveFocus();
  });

  it('is a combobox over a grouped listbox with the active option as descendant', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    const input = field();
    expect(input).toHaveAttribute('aria-autocomplete', 'list');
    const list = screen.getByRole('listbox', { name: 'Results' });
    expect(input).toHaveAttribute('aria-controls', list.id);
    expect(input).toHaveAttribute('aria-expanded', 'true');
    expect(within(list).getByRole('group', { name: 'Actions' })).toBeInTheDocument();
    expect(within(list).getByRole('group', { name: 'Settings' })).toBeInTheDocument();
    expect(input).toHaveAttribute('aria-activedescendant', selected().id);
  });

  it('moves with the arrows, wrapping at both ends', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'dispatcher');
    const options = results().getAllByRole('option');
    expect(selected()).toBe(options[0]);
    await userEvent.keyboard('{ArrowUp}');
    expect(selected()).toBe(options.at(-1));
    expect(field()).toHaveAttribute('aria-activedescendant', options.at(-1)?.id);
    await userEvent.keyboard('{ArrowDown}');
    expect(selected()).toBe(options[0]);
    await userEvent.keyboard('{ArrowDown}');
    expect(selected()).toBe(options[1]);
  });

  it('loads the ticket lists of every board only once the query has a word', async () => {
    const { api } = server();
    renderApp('/inbox');
    await openWithKeys();
    await results().findByRole('option', { name: /Side/ });
    expect(api.requests('GET /api/v1/cards')).toHaveLength(0);
    await userEvent.type(field(), 'price');
    expect(await results().findByRole('option', { name: /ARC-0008/ })).toHaveTextContent(
      'Side - Backlog',
    );
    const boards = api
      .requests('GET /api/v1/cards')
      .map((request) => new URL(request.url).searchParams.get('boardId'));
    expect(boards.sort()).toEqual([board().id, OTHER_BOARD].sort());
  });

  it('opens a ticket found by its label with Enter', async () => {
    server();
    const { router } = renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'frontend');
    await results().findByRole('option', { name: /ARC-0007/ });
    await userEvent.keyboard('{Enter}');
    expect(palette()).toBeNull();
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/board');
    });
    expect(await screen.findByRole('textbox', { name: 'Title' })).toHaveValue('Style the login');
  });

  it('finds a ticket by its board and title and highlights both matches', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'price side');

    const option = await screen.findByRole('option', { name: /Price list.*ARC-0008.*Side/ });
    expect(option).toHaveTextContent(/^Price list/);
    expect(Array.from(option.querySelectorAll('mark'), (hit) => hit.textContent)).toEqual([
      'Price',
      'Side',
    ]);
  });

  it('opens a hit on a click', async () => {
    server();
    const { router } = renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'dispatcher prompts');
    await userEvent.click(results().getByRole('option', { name: /Dispatcher: Prompts/ }));
    expect(palette()).toBeNull();
    expect(router.state.location.pathname).toBe('/settings');
    expect(router.state.location.hash).toBe('#dispatcher/prompts');
  });

  it('pauses the dispatcher through the mutation of its button and closes', async () => {
    const { api } = server();
    api.set('POST /api/v1/dispatcher/pause', () => json(200, statusDto({ state: 'paused' })));
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'pause');
    await results().findByRole('option', { name: /Pause the dispatcher for 1 h/ });
    await userEvent.keyboard('{Enter}');
    await waitFor(() => {
      expect(palette()).toBeNull();
    });
    expect(await api.requests('POST /api/v1/dispatcher/pause')[0]?.json()).toEqual({
      minutes: 60,
    });
  });

  it('offers resume while paused', async () => {
    const { api } = server();
    api.set('GET /api/v1/dispatcher', () => json(200, statusDto({ state: 'paused' })));
    api.set('POST /api/v1/dispatcher/resume', () => json(200, statusDto()));
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'dispatcher');
    const resume = await results().findByRole('option', { name: /Resume the dispatcher/ });
    expect(results().queryByRole('option', { name: /Pause the dispatcher/ })).toBeNull();
    await userEvent.click(resume);
    await waitFor(() => {
      expect(api.requests('POST /api/v1/dispatcher/resume')).toHaveLength(1);
    });
  });

  it('shows the refusal of the daemon and stays open with the focus in the field', async () => {
    const { api } = server();
    api.set('POST /api/v1/dispatcher/passes', () =>
      problem(403, 'pass-needs-person', 'Only a person may start a pass.'),
    );
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'pass now');
    await userEvent.click(
      await results().findByRole('option', { name: /Run a dispatcher pass now/ }),
    );
    expect(await screen.findByRole('alert')).toHaveTextContent('Only a person may start a pass.');
    expect(palette()).toBeInTheDocument();
    expect(field()).toHaveFocus();
  });

  it('asks before it leaves unsent settings, as the links do', async () => {
    server();
    const { router } = renderApp('/settings#dispatcher');
    const form = await screen.findByRole('form', { name: 'Dispatcher configuration' });
    await userEvent.type(
      within(form).getByRole('combobox', { name: 'Never tickets with label' }),
      'x',
    );
    await openWithKeys();
    await userEvent.type(field(), 'inbox');
    await userEvent.keyboard('{Enter}');
    expect(palette()).toBeNull();
    const question = await screen.findByRole('alertdialog', { name: 'Leave without saving?' });
    await userEvent.click(within(question).getByRole('button', { name: 'Stay' }));
    expect(router.state.location.pathname).toBe('/settings');
  });

  it('opens the new board dialog through the board page', async () => {
    const { api } = server();
    api.set('GET /api/v1/projects', () => json(200, { items: [] }));
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'new board');
    await userEvent.keyboard('{Enter}');
    expect(await screen.findByRole('dialog', { name: 'New board' })).toBeInTheDocument();
  });

  it('says when nothing matches', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'zzzz');
    expect(await screen.findByText('Nothing found.')).toBeInTheDocument();
    // the only way left is the search page
    const options = within(screen.getByRole('listbox', { name: 'Results' })).getAllByRole('option');
    expect(options.map((option) => option.getAttribute('aria-label'))).toEqual([
      'Search everywhere for "zzzz"',
    ]);
    await userEvent.clear(field());
    // inside the scope of the tickets there is no text search and so no way out
    await userEvent.type(field(), '#zzzz');
    expect(await screen.findByText('Nothing found.')).toBeInTheDocument();
    expect(field()).toHaveAttribute('aria-expanded', 'false');
    expect(field()).not.toHaveAttribute('aria-activedescendant');
    await userEvent.keyboard('{Enter}');
    expect(palette()).toBeInTheDocument();
  });

  it('closes on a click on the backdrop but not after a drag out of the dialog', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    const dialog = palette();
    const backdrop = dialog?.parentElement;
    if (!dialog || !backdrop) throw new Error('the palette is not shown');
    fireEvent.pointerDown(dialog);
    fireEvent.click(backdrop);
    expect(palette()).toBeInTheDocument();
    fireEvent.pointerDown(backdrop);
    fireEvent.click(backdrop);
    expect(palette()).toBeNull();
  });

  it('caps the length of the query', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    expect(field()).toHaveAttribute('maxlength', '200');
  });

  it('opens again after a page change with an empty query', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'questions');
    await userEvent.keyboard('{Enter}');
    expect(await screen.findByRole('heading', { level: 1, name: 'Questions' })).toBeInTheDocument();
    await act(async () => {
      await userEvent.keyboard('{Control>}k{/Control}');
    });
    expect(field()).toHaveValue('');
  });

  it('takes Cmd+K on Apple systems and leaves Ctrl+K to the text field', async () => {
    vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Macintosh)');
    server();
    renderApp('/inbox');
    const button = await screen.findByRole('button', { name: /^Search/ });
    expect(button).toHaveAttribute('aria-keyshortcuts', 'Meta+K');
    expect(button).toHaveTextContent('Cmd K');
    await userEvent.keyboard('{Control>}k{/Control}');
    expect(palette()).toBeNull();
    await openWithKeys('{Meta>}k{/Meta}');
  });

  it('does not open over another dialog', async () => {
    server();
    renderApp('/board');
    await userEvent.click(await screen.findByRole('button', { name: 'New ticket' }));
    const dialog = await screen.findByRole('dialog', { name: /New ticket/ });
    await userEvent.keyboard('{Control>}k{/Control}');
    expect(palette()).toBeNull();
    expect(dialog).toBeInTheDocument();
  });

  it('keeps the highlighted row when tickets arrive later', async () => {
    const { api } = server();
    const held = gate();
    api.set('GET /api/v1/cards', async (request) => {
      await held.opened;
      const shown = new URL(request.url).searchParams.get('boardId') === BOARD_ID;
      return json(200, {
        items: shown ? [cardOf(ticket({ number: 9, title: 'Projects cleanup' }))] : [],
      });
    });
    const { router } = renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'projects');
    expect(selected()).toHaveTextContent(/^Projects/);
    await act(async () => {
      held.open();
      await held.opened;
    });
    expect(await results().findByRole('option', { name: /ARC-0009/ })).toBeInTheDocument();
    expect(selected()).toHaveTextContent(/^Projects/);
    await userEvent.keyboard('{Enter}');
    expect(router.state.location.hash).toBe('#projects');
  });

  it('sends a dispatcher command once while it is still running', async () => {
    const { api } = server();
    const held = gate();
    api.set('POST /api/v1/dispatcher/pause', async () => {
      await held.opened;
      return json(200, statusDto({ state: 'paused' }));
    });
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'pause');
    await results().findByRole('option', { name: /Pause the dispatcher/ });
    await userEvent.keyboard('{Enter}');
    expect(selected()).toHaveAttribute('aria-disabled', 'true');
    await userEvent.keyboard('{Enter}');
    held.open();
    await waitFor(() => {
      expect(palette()).toBeNull();
    });
    expect(api.requests('POST /api/v1/dispatcher/pause')).toHaveLength(1);
  });

  it('shows on any page the failure of a command sent before the palette closed', async () => {
    const { api } = server();
    const held = gate();
    api.set('POST /api/v1/dispatcher/pause', async () => {
      await held.opened;
      return problem(409, 'pause-refused', 'The dispatcher is off.');
    });
    const { router } = renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'pause');
    await results().findByRole('option', { name: /Pause the dispatcher/ });
    await userEvent.keyboard('{Enter}');
    await userEvent.keyboard('{Escape}');
    expect(palette()).toBeNull();
    held.open();
    const alert = await screen.findByRole('alert');
    expect(alert).toHaveTextContent('The dispatcher is off.');
    await userEvent.click(within(alert).getByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByRole('alert')).toBeNull();
    await act(() => router.navigate('/board'));
    await screen.findByRole('button', { name: /^Dispatcher:/ });
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('clears a late failure when the next command is sent', async () => {
    const { api } = server();
    const held = gate();
    api.set('POST /api/v1/dispatcher/pause', async () => {
      await held.opened;
      return problem(409, 'pause-refused', 'The dispatcher is off.');
    });
    api.set('POST /api/v1/dispatcher/passes', () => json(200, { started: [], skipped: [] }));
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'pause');
    await results().findByRole('option', { name: /Pause the dispatcher/ });
    await userEvent.keyboard('{Enter}');
    await userEvent.keyboard('{Escape}');
    held.open();
    expect(await screen.findByRole('alert')).toHaveTextContent('The dispatcher is off.');
    await openWithKeys();
    await userEvent.type(field(), 'pass now');
    await results().findByRole('option', { name: /Run a dispatcher pass now/ });
    await userEvent.keyboard('{Enter}');
    await waitFor(() => {
      expect(palette()).toBeNull();
    });
    expect(screen.queryByRole('alert')).toBeNull();
  });

  it('scrolls the highlighted row into view', async () => {
    const scroll = vi.spyOn(Element.prototype, 'scrollIntoView');
    server();
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.keyboard('{ArrowUp}');
    expect(scroll.mock.contexts.at(-1)).toBe(selected());
    expect(scroll).toHaveBeenLastCalledWith({ block: 'nearest' });
  });

  it('moves the highlight with the pointer', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    const third = results().getAllByRole('option')[2];
    if (!third) throw new Error('fewer than three rows');
    fireEvent.mouseMove(third);
    expect(selected()).toBe(third);
    expect(field()).toHaveAttribute('aria-activedescendant', third.id);
  });

  it('says while the tickets load and when a list fails', async () => {
    const { api } = server();
    const held = gate();
    api.set('GET /api/v1/cards', async () => {
      await held.opened;
      return problem(500, 'internal', 'boom');
    });
    renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'login');
    expect(await screen.findByText('Loading tickets...')).toBeInTheDocument();
    held.open();
    expect(
      await screen.findByText('Could not load the tickets of every board.'),
    ).toBeInTheDocument();
    expect(screen.queryByText('Loading tickets...')).toBeNull();
  });

  it('tells a screen reader how many rows match', async () => {
    server();
    renderApp('/inbox');
    await openWithKeys();
    const status = within(palette() ?? document.body).getByRole('status');
    expect(status).toHaveTextContent(/^$/);
    await userEvent.type(field(), 'dispatcher overview');
    await waitFor(() => {
      expect(status).toHaveTextContent('1 result');
    });
  });

  it('still opens pages while a dispatcher command of another view runs', async () => {
    const { api } = server();
    const held = gate();
    api.set('POST /api/v1/dispatcher/passes', async () => {
      await held.opened;
      return json(200, { started: [], skipped: [] });
    });
    const { router, queryClient } = renderApp('/board');
    await userEvent.click(await screen.findByRole('button', { name: /^Dispatcher:/ }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Run pass now' }));
    await openWithKeys();
    await userEvent.type(field(), 'inbox');
    await userEvent.keyboard('{Enter}');
    expect(palette()).toBeNull();
    expect(router.state.location.pathname).toBe('/inbox');
    held.open();
    await waitFor(() => {
      expect(queryClient.isMutating()).toBe(0);
    });
  });

  it('highlights nothing when the highlighted action goes away', async () => {
    const { api } = server();
    const { queryClient } = renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'dispatcher');
    const pause = await results().findByRole('option', { name: /Pause the dispatcher/ });
    fireEvent.mouseMove(pause);
    expect(selected()).toBe(pause);
    api.set('GET /api/v1/dispatcher', () => json(200, statusDto({ state: 'paused' })));
    await act(() => queryClient.invalidateQueries({ queryKey: ['dispatcher', 'status'] }));
    await results().findByRole('option', { name: /Resume the dispatcher/ });
    expect(results().queryByRole('option', { selected: true })).toBeNull();
    expect(field()).not.toHaveAttribute('aria-activedescendant');
    await userEvent.keyboard('{Enter}');
    expect(api.requests('POST /api/v1/dispatcher/resume')).toHaveLength(0);
    expect(palette()).toBeInTheDocument();
    await userEvent.keyboard('{ArrowDown}');
    expect(selected()).toBe(results().getAllByRole('option')[0]);
  });

  it('does not show the failure of a command another view sent', async () => {
    const { api } = server();
    api.set('POST /api/v1/dispatcher/pause', () =>
      problem(409, 'pause-refused', 'The dispatcher is off.'),
    );
    renderApp('/board');
    await userEvent.click(await screen.findByRole('button', { name: /^Dispatcher:/ }));
    await userEvent.click(screen.getByRole('menuitem', { name: 'Pause 1 h' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('The dispatcher is off.');
    await openWithKeys();
    expect(within(palette() ?? document.body).queryByRole('alert')).toBeNull();
  });

  it('shows its own failure once, not in the indicator too', async () => {
    const { api } = server();
    api.set('POST /api/v1/dispatcher/pause', () =>
      problem(409, 'pause-refused', 'The dispatcher is off.'),
    );
    renderApp('/board');
    await screen.findByRole('button', { name: /^Dispatcher:/ });
    await openWithKeys();
    await userEvent.type(field(), 'pause');
    await results().findByRole('option', { name: /Pause the dispatcher/ });
    await userEvent.keyboard('{Enter}');
    const shown = await within(palette() ?? document.body).findByRole('alert');
    expect(shown).toHaveTextContent('The dispatcher is off.');
    expect(screen.getAllByRole('alert')).toHaveLength(1);
  });
});
