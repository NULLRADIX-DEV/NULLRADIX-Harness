import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { board, boardServer, entry, ticket } from '../../test/boardServer';
import { configView, statusDto } from '../../test/dispatcherFixture';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';

const OTHER_BOARD = '0190a0b0-0000-7000-8000-0000000000b9';

function server() {
  const result = boardServer({
    boards: [board(), board({ id: OTHER_BOARD, name: 'Side' })],
    entries: [
      entry(ticket({ number: 7, title: 'Style the login', labels: ['ui'] })),
      entry(ticket({ number: 8, title: 'Price list', boardId: OTHER_BOARD })),
    ],
  });
  result.api.set('GET /api/v1/dispatcher', () => json(200, statusDto()));
  result.api.set('GET /api/v1/dispatcher/config', () => json(200, configView()));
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
    expect(api.requests('GET /api/v1/tickets')).toHaveLength(0);
    await userEvent.type(field(), 'price');
    expect(await results().findByRole('option', { name: /ARC-0008/ })).toHaveTextContent(
      'Side - Backlog',
    );
    const boards = api
      .requests('GET /api/v1/tickets')
      .map((request) => new URL(request.url).searchParams.get('boardId'));
    expect(boards.sort()).toEqual([board().id, OTHER_BOARD].sort());
  });

  it('opens a ticket found by its label with Enter', async () => {
    server();
    const { router } = renderApp('/inbox');
    await openWithKeys();
    await userEvent.type(field(), 'ui');
    await results().findByRole('option', { name: /ARC-0007/ });
    await userEvent.keyboard('{Enter}');
    expect(palette()).toBeNull();
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/board');
    });
    expect(await screen.findByRole('textbox', { name: 'Title' })).toHaveValue('Style the login');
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
      within(form).getByRole('textbox', { name: 'Never tickets with label' }),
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
});
