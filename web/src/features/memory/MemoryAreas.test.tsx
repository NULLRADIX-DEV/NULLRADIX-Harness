import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json } from '../../test/fakeApi';
import {
  BOARD_ID,
  COUNTS,
  ENTRY_ID,
  LIST,
  PROJECT_ID,
  entry,
  memoryServer,
  page,
  summary,
} from '../../test/memoryServer';
import { renderApp } from '../../test/renderApp';
import { memoryKeys, memoryLive } from './queries';
import { choose } from '../../test/select';

function params(request: Request | undefined): URLSearchParams {
  return new URL(request?.url ?? 'http://localhost/').searchParams;
}

// the list requests, not the count of proposals the page asks for as well
function listRequests(api: ReturnType<typeof memoryServer>): Request[] {
  return api.requests(`GET ${LIST}`).filter((request) => params(request).get('limit') === '500');
}

describe('MemoryPage areas', () => {
  it('lists General and the projects, and keeps the area in the address', async () => {
    const api = memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp('/memory');

    const areas = within(await screen.findByRole('navigation', { name: 'Memory areas' }));
    expect(areas.getByRole('button', { name: /General/ })).toHaveAttribute('aria-current', 'page');
    await user.click(await areas.findByRole('button', { name: /ARC/ }));

    await waitFor(() => {
      expect(router.state.location.search).toContain('project=ARC');
    });
    expect(areas.getByRole('button', { name: /ARC/ })).toHaveAttribute('aria-current', 'page');
    await waitFor(() => {
      expect(params(listRequests(api).at(-1)).get('project')).toBe('ARC');
    });
    expect(params(listRequests(api).at(-1)).has('scope')).toBe(false);

    await user.click(areas.getByRole('button', { name: /General/ }));
    await waitFor(() => {
      expect(router.state.location.search).not.toContain('project=');
    });
  });

  it('narrows a project to one board and clears back to the project', async () => {
    const api = memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp('/memory?project=ARC');

    await screen.findByRole('button', { name: /Use pnpm/ });
    await choose(screen.getByRole('combobox', { name: 'Board' }), 'Main');

    await waitFor(() => {
      expect(router.state.location.search).toContain(`board=${BOARD_ID}`);
    });
    await waitFor(() => {
      const sent = params(listRequests(api).at(-1));
      expect(sent.get('board')).toBe(BOARD_ID);
      expect(sent.has('project')).toBe(false);
    });
    await user.click(screen.getByRole('button', { name: 'Clear' }));
    await waitFor(() => {
      expect(router.state.location.search).toBe('?project=ARC');
    });
  });

  it('closes the open entry when another area opens', async () => {
    memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp(`/memory?entry=${ENTRY_ID}`);

    await screen.findByRole('article', { name: /Use pnpm/ });
    await user.click(await screen.findByRole('button', { name: /ARC/ }));
    await waitFor(() => {
      expect(router.state.location.search).toBe('?project=ARC');
    });
  });

  it('shows rules first, then the other kinds, and marks always entries', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ id: '1', title: 'A lesson', kind: 'experience' }),
          summary({ id: '2', title: 'A fact', kind: 'knowledge' }),
          summary({ id: '3', title: 'A limit', kind: 'constraint' }),
          summary({ id: '4', title: 'A rule', kind: 'rule', always: true }),
        ]),
    });
    renderApp('/memory');

    const rule = await screen.findByRole('button', { name: /A rule/ });
    expect(rule).toHaveClass('always');
    expect(within(rule).getByText('Always')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /A fact/ })).not.toHaveClass('always');
    const headings = screen
      .getAllByRole('heading', { level: 4 })
      .map((heading) => heading.textContent);
    expect(headings).toEqual(['Rules (2)', 'Knowledge (1)', 'Experience (1)']);
    const rules = within(screen.getByRole('list', { name: 'Rules' })).getAllByRole('button');
    expect(rules.map((row) => row.textContent)).toEqual([
      expect.stringContaining('A rule'),
      expect.stringContaining('A limit'),
    ]);
  });

  it('keeps the ranking of a search without groups', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ id: '1', title: 'Second kind', kind: 'experience' }),
          summary({ id: '2', title: 'First rule', kind: 'rule' }),
        ]),
    });
    renderApp('/memory?q=kind');

    const list = await screen.findByRole('list', { name: 'Memory entries' });
    const rows = within(list).getAllByRole('button');
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringContaining('Second kind'),
      expect.stringContaining('First rule'),
    ]);
    expect(screen.queryByRole('heading', { level: 4 })).not.toBeInTheDocument();
  });

  it('puts the boards of a project below its own entries', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({
            id: '1',
            title: 'Board rule',
            scope: 'board',
            projectKey: 'ARC',
            boardId: BOARD_ID,
          }),
          summary({ id: '2', title: 'Project rule', scope: 'project', projectKey: 'ARC' }),
        ]),
    });
    renderApp('/memory?project=ARC');

    await screen.findByRole('button', { name: /Project rule/ });
    await waitFor(() => {
      const titles = screen
        .getAllByRole('heading', { level: 3 })
        .map((heading) => heading.textContent);
      expect(titles).toEqual(['Whole project (1)', 'Board Main (1)']);
    });
  });
});

describe('MemoryPage area counts', () => {
  it('shows the entry count of every area, 0 for one the daemon leaves out', async () => {
    memoryServer({
      [`GET ${COUNTS}`]: () =>
        json(200, { items: [{ count: 2 }, { projectKey: 'ARC', count: 3 }] }),
    });
    renderApp('/memory');

    const areas = within(await screen.findByRole('navigation', { name: 'Memory areas' }));
    expect(await areas.findByRole('button', { name: /General.*2/ })).toBeInTheDocument();
    expect(areas.getByRole('button', { name: /ARC.*3/ })).toBeInTheDocument();
  });

  it('matches the project keys of the counts without case', async () => {
    memoryServer({
      [`GET ${COUNTS}`]: () => json(200, { items: [{ projectKey: 'arc', count: 3 }] }),
    });
    renderApp('/memory');

    const areas = within(await screen.findByRole('navigation', { name: 'Memory areas' }));
    expect(await areas.findByRole('button', { name: /ARC.*3/ })).toBeInTheDocument();
  });

  it('shows 0 for an area without entries', async () => {
    memoryServer({ [`GET ${COUNTS}`]: () => json(200, { items: [{ count: 2 }] }) });
    renderApp('/memory');

    const areas = within(await screen.findByRole('navigation', { name: 'Memory areas' }));
    expect(await areas.findByRole('button', { name: /General.*2/ })).toBeInTheDocument();
    expect(areas.getByRole('button', { name: /ARC.*0/ })).toBeInTheDocument();
  });

  it('counts the state the list shows', async () => {
    const api = memoryServer({
      [`GET ${COUNTS}`]: (request) =>
        json(200, {
          items: [
            {
              projectKey: 'ARC',
              count: new URL(request.url).searchParams.get('state') === 'proposed' ? 7 : 3,
            },
          ],
        }),
    });
    const user = userEvent.setup();
    renderApp('/memory');

    const areas = within(await screen.findByRole('navigation', { name: 'Memory areas' }));
    expect(await areas.findByRole('button', { name: /ARC.*3/ })).toBeInTheDocument();
    expect(params(api.requests(`GET ${COUNTS}`)[0]).get('state')).toBe('active');
    await user.click(screen.getByRole('tab', { name: /Proposed/ }));
    expect(await areas.findByRole('button', { name: /ARC.*7/ })).toBeInTheDocument();
    expect(params(api.requests(`GET ${COUNTS}`).at(-1)).get('state')).toBe('proposed');
  });

  it('refreshes with the entries when the daemon reports a change', () => {
    const key = memoryKeys.counts('active');
    for (const entity of ['memory', 'board', 'project']) {
      const prefixes = memoryLive[entity] ?? [];
      expect(prefixes.some((prefix) => prefix.every((part, at) => key[at] === part))).toBe(true);
    }
  });
});

describe('MemoryPage search in all areas', () => {
  const hits = () =>
    page([
      summary({ id: '1', title: 'Global hit' }),
      summary({ id: '2', title: 'Project hit', scope: 'project', projectKey: 'ARC' }),
    ]);

  it('searches every area when the toggle is on, and names the area of each hit', async () => {
    const api = memoryServer({ [`GET ${LIST}`]: hits });
    renderApp('/memory?project=ARC&board=' + BOARD_ID + '&q=hit&all=1');

    const global = await screen.findByRole('button', { name: /Global hit/ });
    const sent = params(listRequests(api).at(-1));
    expect(sent.has('scope')).toBe(false);
    expect(sent.has('project')).toBe(false);
    expect(sent.has('board')).toBe(false);
    expect(sent.get('q')).toBe('hit');
    expect(within(global).getByText('General')).toBeInTheDocument();
    expect(
      within(screen.getByRole('button', { name: /Project hit/ })).getByText('ARC'),
    ).toBeInTheDocument();
  });

  it('keeps the ranking without sections when a project area searches every area', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ id: '1', title: 'Global hit' }),
          summary({
            id: '2',
            title: 'Board hit',
            scope: 'board',
            projectKey: 'ARC',
            boardId: BOARD_ID,
          }),
          summary({ id: '3', title: 'Project hit', scope: 'project', projectKey: 'ARC' }),
        ]),
    });
    renderApp('/memory?project=ARC&q=hit&all=1');

    await screen.findByRole('button', { name: /Board hit/ });
    expect(screen.queryByRole('heading', { level: 3 })).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 4 })).not.toBeInTheDocument();
    const rows = within(screen.getByRole('list', { name: 'Memory entries' })).getAllByRole(
      'button',
    );
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringMatching(/Global hit.*General/),
      expect.stringMatching(/Board hit.*ARC/),
      expect.stringMatching(/Project hit.*ARC/),
    ]);
  });

  it('puts the toggle right after the search box', async () => {
    memoryServer();
    renderApp('/memory');

    const search = await screen.findByRole('searchbox', { name: 'Search memory' });
    const toggle = screen.getByRole('checkbox', { name: 'All areas' });
    const kind = screen.getByRole('combobox', { name: 'Kind' });
    expect(search.compareDocumentPosition(toggle) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(toggle.compareDocumentPosition(kind) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it('keeps the area filter while no search is typed', async () => {
    const api = memoryServer({ [`GET ${LIST}`]: hits });
    renderApp('/memory?project=ARC&all=1&q=%20');

    await screen.findByRole('button', { name: /Global hit/ });
    expect(params(listRequests(api).at(-1)).get('project')).toBe('ARC');
    expect(screen.queryByText('General', { selector: '.mem-row-area' })).not.toBeInTheDocument();
  });

  it('shows no area as current and disables the board while it searches every area', async () => {
    memoryServer({ [`GET ${LIST}`]: hits });
    renderApp(`/memory?project=ARC&board=${BOARD_ID}&q=hit&all=1`);

    await screen.findByRole('button', { name: /Global hit/ });
    const areas = within(screen.getByRole('navigation', { name: 'Memory areas' }));
    for (const area of areas.getAllByRole('button')) {
      expect(area).not.toHaveAttribute('aria-current');
      expect(area).not.toHaveClass('on');
    }
    expect(screen.getByRole('combobox', { name: 'Board' })).toBeDisabled();
  });

  it('shows the area and the board again without a search or without the toggle', async () => {
    memoryServer({ [`GET ${LIST}`]: hits });
    const user = userEvent.setup();
    renderApp('/memory?project=ARC&q=hit&all=1');

    await screen.findByRole('button', { name: /Global hit/ });
    const areas = within(screen.getByRole('navigation', { name: 'Memory areas' }));
    expect(areas.getByRole('button', { name: /ARC/ })).not.toHaveAttribute('aria-current');
    await user.click(screen.getByRole('checkbox', { name: 'All areas' }));
    expect(areas.getByRole('button', { name: /ARC/ })).toHaveAttribute('aria-current', 'page');
    expect(screen.getByRole('combobox', { name: 'Board' })).toBeEnabled();
  });

  it('leaves the search of every area when an area is chosen, and keeps the words', async () => {
    const api = memoryServer({ [`GET ${LIST}`]: hits });
    const user = userEvent.setup();
    const { router } = renderApp('/memory?q=hit&all=1');

    await screen.findByRole('button', { name: /Global hit/ });
    const areas = within(screen.getByRole('navigation', { name: 'Memory areas' }));
    await user.click(await areas.findByRole('button', { name: /ARC/ }));

    await waitFor(() => {
      expect(router.state.location.search).toBe('?q=hit&project=ARC');
    });
    expect(screen.getByRole('checkbox', { name: 'All areas' })).not.toBeChecked();
    expect(areas.getByRole('button', { name: /ARC/ })).toHaveAttribute('aria-current', 'page');
    await waitFor(() => {
      const sent = params(listRequests(api).at(-1));
      expect(sent.get('project')).toBe('ARC');
      expect(sent.get('q')).toBe('hit');
    });
  });

  it('keeps the list when the toggle or a blank changes nothing the daemon is asked', async () => {
    const api = memoryServer();
    const user = userEvent.setup();
    const { router, queryClient } = renderApp('/memory');

    await screen.findByRole('button', { name: /Use pnpm/ });
    const asked = listRequests(api).length;
    // no words: the toggle changes nothing
    await user.click(screen.getByRole('checkbox', { name: 'All areas' }));
    await waitFor(() => {
      expect(router.state.location.search).toContain('all=1');
    });
    expect(screen.getByRole('button', { name: /Use pnpm/ })).toBeInTheDocument();
    // a blank is no search either
    await user.type(screen.getByRole('searchbox', { name: 'Search memory' }), ' ');
    await waitFor(() => {
      expect(router.state.location.search).toMatch(/q=(\+|%20)/);
    });
    expect(screen.getByRole('button', { name: /Use pnpm/ })).toBeInTheDocument();
    expect(listRequests(api)).toHaveLength(asked);
    expect(queryClient.getQueryCache().findAll({ queryKey: memoryKeys.lists() })).toHaveLength(1);
  });

  it('keeps the toggle in the address and clears it with the filters', async () => {
    memoryServer({ [`GET ${LIST}`]: hits });
    const user = userEvent.setup();
    const { router } = renderApp('/memory?q=hit');

    await screen.findByRole('button', { name: /Global hit/ });
    await user.click(screen.getByRole('checkbox', { name: 'All areas' }));
    await waitFor(() => {
      expect(router.state.location.search).toContain('all=1');
    });
    expect(screen.getByRole('checkbox', { name: 'All areas' })).toBeChecked();
    await user.click(screen.getByRole('button', { name: 'Clear' }));
    await waitFor(() => {
      expect(router.state.location.search).toBe('');
    });
    expect(screen.getByRole('checkbox', { name: 'All areas' })).not.toBeChecked();
  });
});

describe('MemoryPage create in an area', () => {
  async function createFrom(path: string) {
    const api = memoryServer({
      [`POST ${LIST}`]: () =>
        json(201, entry({ scope: 'project', projectKey: 'ARC', projectId: PROJECT_ID })),
    });
    const user = userEvent.setup();
    const view = renderApp(path);
    await user.click(await screen.findByRole('button', { name: 'New entry' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New memory entry' }));
    await user.type(dialog.getByRole('textbox', { name: 'Title' }), 'Use pnpm');
    await user.type(dialog.getByRole('textbox', { name: /Body/ }), 'Run pnpm.');
    return { api, user, dialog, ...view };
  }

  it('starts in General when no project is open', async () => {
    const { api, user, dialog } = await createFrom('/memory');
    await user.click(dialog.getByRole('button', { name: 'Create' }));

    await waitFor(() => {
      expect(api.requests(`POST ${LIST}`)).toHaveLength(1);
    });
    const [sent] = api.requests(`POST ${LIST}`);
    expect(await sent?.json()).toMatchObject({ scope: 'global' });
  });

  it('starts in the project of the area and stays there', async () => {
    const { api, user, dialog, router } = await createFrom('/memory?project=ARC');
    await waitFor(() => {
      expect(dialog.getByRole('combobox', { name: 'Scope' })).toHaveTextContent('Project');
    });
    await user.click(dialog.getByRole('button', { name: 'Create' }));

    await waitFor(() => {
      expect(api.requests(`POST ${LIST}`)).toHaveLength(1);
    });
    const [sent] = api.requests(`POST ${LIST}`);
    expect(await sent?.json()).toMatchObject({ scope: 'project', project: PROJECT_ID });
    await waitFor(() => {
      expect(router.state.location.search).toContain('project=ARC');
    });
  });

  it('starts in the board of a narrowed area', async () => {
    const { api, user, dialog } = await createFrom(`/memory?project=ARC&board=${BOARD_ID}`);
    await user.click(dialog.getByRole('button', { name: 'Create' }));

    await waitFor(() => {
      expect(api.requests(`POST ${LIST}`)).toHaveLength(1);
    });
    const [sent] = api.requests(`POST ${LIST}`);
    expect(await sent?.json()).toMatchObject({ scope: 'board', board: BOARD_ID });
  });
});
