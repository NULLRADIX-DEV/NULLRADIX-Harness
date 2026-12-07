import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { board, boardServer, entry, ticket } from '../../test/boardServer';
import { configView, statusDto } from '../../test/dispatcherFixture';
import { json, problem, type Handler } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { COMMENT_ID, SEARCH, answer, hit, marked, params } from '../../test/searchServer';
import { TEXT_DELAY_MS } from './CommandPalette';

// The ticket the title search finds for "login"; its key is the one of the default hit.
function server(search: Handler = () => json(200, answer([]))) {
  const result = boardServer({
    boards: [board()],
    entries: [entry(ticket({ number: 42, title: 'Style the login' }))],
  });
  result.api.set('GET /api/v1/dispatcher', () => json(200, statusDto()));
  result.api.set('GET /api/v1/dispatcher/config', () => json(200, configView()));
  result.api.set('GET /api/v1/me/inbox', () =>
    json(200, {
      items: [],
      counts: { merge: 0, setup: 0, question: 0, accept: 0, blocked: 0, planning: 0, note: 0 },
      total: 0,
      orderVersion: 1,
    }),
  );
  result.api.set('GET /api/v1/runs', () => json(200, { items: [] }));
  result.api.set(`GET ${SEARCH}`, search);
  return result;
}

function field() {
  return screen.getByRole('combobox', { name: 'Search boards, tickets, settings and actions' });
}

function results() {
  return within(screen.getByRole('listbox', { name: 'Results' }));
}

async function open() {
  await screen.findByRole('link', { name: 'Inbox' });
  await userEvent.keyboard('{Control>}k{/Control}');
  expect(screen.getByRole('dialog', { name: 'Search and commands' })).toBeInTheDocument();
}

function asked(api: { requests: (route: string) => Request[] }): string[] {
  return api.requests(`GET ${SEARCH}`).map((request) => params(request).get('q') ?? '');
}

const SETTLED = TEXT_DELAY_MS + 400;

beforeEach(() => {
  vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (Windows NT 10.0)');
});

describe('palette text search', () => {
  it('asks nothing for one character, and asks for tickets, questions and notes from two', async () => {
    const { api } = server();
    renderApp('/inbox');
    await open();
    await userEvent.type(field(), 'l');
    await new Promise((resolve) => setTimeout(resolve, TEXT_DELAY_MS + 100));
    expect(asked(api)).toEqual([]);
    expect(results().queryByRole('group', { name: 'Search' })).toBeNull();

    await userEvent.type(field(), 'o');
    await waitFor(() => {
      expect(asked(api)).toEqual(['lo']);
    });
    const sent = params(api.requests(`GET ${SEARCH}`)[0]);
    expect(sent.get('kinds')).toBe('ticket,question,note');
    expect(sent.get('limit')).toBe('5');
    expect(sent.get('projectId')).toBeNull();
  });

  it('waits until the typing stops and asks once for the words as typed', async () => {
    const { api } = server();
    renderApp('/inbox');
    await open();
    await userEvent.type(field(), '  login  ');
    expect(asked(api)).toEqual([]);
    await waitFor(
      () => {
        expect(asked(api)).toEqual(['login']);
      },
      { timeout: SETTLED },
    );
    await new Promise((resolve) => setTimeout(resolve, TEXT_DELAY_MS + 100));
    expect(asked(api)).toEqual(['login']);
  });

  it('shows "Found in text" with marks, and leaves out the tickets the title search shows', async () => {
    server(() =>
      json(
        200,
        answer([
          hit(),
          hit({
            key: 'ARC-0099',
            title: 'Build the prices',
            field: 'comment',
            commentId: COMMENT_ID,
            snippet: marked('The ', 'login', ' needs a price'),
          }),
          hit({ kind: 'question', key: 'ARC-Q0007', title: 'Which login store?', boardId: null }),
          hit({ kind: 'note', key: null, number: 3, title: 'A login leak', field: 'body' }),
          hit({ kind: 'run', title: 'A run is no palette hit', field: 'error' }),
        ]),
      ),
    );
    renderApp('/inbox');
    await open();
    await userEvent.type(field(), 'login');

    const found = await screen.findByRole('group', { name: 'Found in text' });
    const titled = results().getByRole('group', { name: 'Tickets' });
    expect(within(titled).getAllByRole('option')).toHaveLength(1);
    expect(
      within(found)
        .getAllByRole('option')
        .map((option) => option.getAttribute('aria-label')),
    ).toEqual([
      'Build the prices ARC-0099 Ticket - Comment The login needs a price',
      'Which login store? ARC-Q0007 Question - Description Make the login form calm',
      'A login leak #3 Note - Text Make the login form calm',
    ]);
    const first = within(found).getAllByRole('option')[0];
    expect(within(first ?? document.body).getByText('login', { selector: 'mark' })).toBeVisible();
  });

  it('adds "Search everywhere" and opens the search page on it', async () => {
    const { api } = server();
    const { router } = renderApp('/inbox');
    await open();
    await userEvent.type(field(), 'rate limit');

    const everywhere = await screen.findByRole('option', {
      name: 'Search everywhere for "rate limit"',
    });
    expect(everywhere.closest('[role="group"]')).toHaveAccessibleName('Search');
    await userEvent.click(everywhere);

    expect(router.state.location.pathname).toBe('/search');
    expect(router.state.location.search).toBe('?q=rate+limit');
    expect(await screen.findByRole('heading', { name: 'Search', level: 1 })).toBeVisible();
    expect(screen.queryByRole('dialog', { name: 'Search and commands' })).toBeNull();
    // the page asks for the same words, with its own limits
    await waitFor(() => {
      expect(asked(api)).toContain('rate limit');
    });
  });

  it('opens a hit found in a comment on that comment', async () => {
    server(() =>
      json(
        200,
        answer([
          hit({
            key: 'ARC-0099',
            title: 'Build the prices',
            field: 'comment',
            commentId: COMMENT_ID,
          }),
        ]),
      ),
    );
    const { router } = renderApp('/inbox');
    await open();
    await userEvent.type(field(), 'prices');
    await userEvent.click(await screen.findByRole('option', { name: /Build the prices/ }));
    expect(router.state.location.pathname).toBe('/board');
    expect(router.state.location.search).toContain(`ticket=ARC-0099`);
    expect(router.state.location.search).toContain(`comment=${COMMENT_ID}`);
  });

  it('drops the answer to older words', async () => {
    const slow: { release: (() => void) | null } = { release: null };
    const { api } = server(async (request) => {
      if (params(request).get('q') === 'lo') {
        await new Promise<void>((resolve) => {
          slow.release = resolve;
        });
        return json(200, answer([hit({ key: 'ARC-0050', title: 'Old answer' })]));
      }
      return json(200, answer([hit({ key: 'ARC-0060', title: 'New answer' })]));
    });
    renderApp('/inbox');
    await open();
    await userEvent.type(field(), 'lo');
    await waitFor(() => {
      expect(asked(api)).toEqual(['lo']);
    });
    await userEvent.type(field(), 'gin');
    expect(await screen.findByRole('option', { name: /New answer/ })).toBeVisible();

    slow.release?.();
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(screen.queryByRole('option', { name: /Old answer/ })).toBeNull();
    expect(asked(api)).toEqual(['lo', 'login']);
  });

  it('hides the hits of words that are no longer the ones typed', async () => {
    server(() => json(200, answer([hit({ key: 'ARC-0060', title: 'Text hit' })])));
    renderApp('/inbox');
    await open();
    await userEvent.type(field(), 'login');
    expect(await screen.findByRole('option', { name: /Text hit/ })).toBeVisible();

    await userEvent.type(field(), 's');
    expect(screen.queryByRole('option', { name: /Text hit/ })).toBeNull();
    expect(screen.queryByRole('option', { name: /Search everywhere/ })).toBeNull();
    expect(
      await screen.findByRole('option', { name: 'Search everywhere for "logins"' }),
    ).toBeVisible();
  });

  it('does not search the text inside the scope of the tickets', async () => {
    const { api } = server();
    renderApp('/inbox');
    await open();
    await userEvent.type(field(), '#login');
    await new Promise((resolve) => setTimeout(resolve, TEXT_DELAY_MS + 100));
    expect(asked(api)).toEqual([]);
    expect(screen.queryByRole('option', { name: /Search everywhere/ })).toBeNull();
  });

  it('says so when the search fails, and keeps the way to the search page', async () => {
    server(() => problem(500, 'internal', 'boom'));
    renderApp('/inbox');
    await open();
    await userEvent.type(field(), 'login');
    expect(await screen.findByText('Could not search the text.')).toBeVisible();
    expect(screen.getByRole('option', { name: 'Search everywhere for "login"' })).toBeVisible();
  });

  it('leaves the explanation of refused words to the search page', async () => {
    server(() => problem(422, 'search-query-invalid', 'too many words'));
    renderApp('/inbox');
    await open();
    await userEvent.type(field(), 'a b c');
    expect(
      await screen.findByRole('option', { name: 'Search everywhere for "a b c"' }),
    ).toBeVisible();
    expect(screen.queryByText('Could not search the text.')).toBeNull();
  });
});
