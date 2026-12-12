import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { json, problem } from '../../test/fakeApi';
import {
  BOARD_ID,
  DETAIL,
  ENTRY_ID,
  LIST,
  OTHER_ID,
  entry,
  memoryServer,
  page,
  summary,
} from '../../test/memoryServer';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import { memoryKeys } from './queries';

// the list requests, not the count of proposals the page asks for as well
function listRequests(api: ReturnType<typeof memoryServer>): Request[] {
  return api.requests(`GET ${LIST}`).filter((request) => params(request).get('limit') === '500');
}

function params(request: Request | undefined): URLSearchParams {
  return new URL(request?.url ?? 'http://localhost/').searchParams;
}

describe('MemoryPage list', () => {
  it('shows one line per entry with the summary, kind, always and source', async () => {
    const api = memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ tags: ['tooling', 'js'], always: true }),
          summary({
            id: OTHER_ID,
            title: 'Keep PRs small',
            kind: 'experience',
            origin: 'agent',
            proposedBy: 'run:abc',
            summary: 'Small PRs merge faster.',
          }),
        ]),
    });
    renderApp('/memory');

    const first = within(await screen.findByRole('button', { name: /Use pnpm/ }));
    expect(first.getByText('Use pnpm')).toBeInTheDocument();
    expect(first.getByText('Run pnpm install before anything else.')).toBeInTheDocument();
    expect(first.getByText('Rule')).toBeInTheDocument();
    expect(first.getByText('Always')).toBeInTheDocument();
    expect(first.getByText('Person')).toBeInTheDocument();
    // tags show in the detail only
    expect(first.queryByText('tooling')).not.toBeInTheDocument();
    const row = screen.getByRole('button', { name: /Use pnpm/ });
    expect(row.textContent).not.toContain('---');
    const second = within(screen.getByRole('button', { name: /Keep PRs small/ }));
    expect(second.getByText('Small PRs merge faster.')).toBeInTheDocument();
    expect(second.getByText('Agent (run:abc)')).toBeInTheDocument();
    const sent = params(listRequests(api)[0]);
    expect(sent.get('state')).toBe('active');
    expect(sent.get('scope')).toBe('global');
  });

  it('shows the summary first for a slug title', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([summary({ title: 'zumble-mute-404', summary: 'Voice mute', kind: 'knowledge' })]),
    });
    renderApp('/memory');

    const row = await screen.findByRole('button', { name: /Voice mute/ });
    const main = within(row).getByText('Voice mute');
    const muted = within(row).getByText('zumble-mute-404');
    expect(main.compareDocumentPosition(muted) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(main).toHaveClass('mem-row-main');
    expect(muted).toHaveClass('mem-row-muted');
  });

  it('keeps a title with spaces first and shows a row without a summary', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ summary: '' }),
          summary({ id: OTHER_ID, title: 'slug-only', summary: '' }),
        ]),
    });
    renderApp('/memory');

    const first = await screen.findByRole('button', { name: /Use pnpm/ });
    expect(within(first).getByText('Use pnpm')).toHaveClass('mem-row-main');
    const second = screen.getByRole('button', { name: /slug-only/ });
    expect(within(second).getByText('slug-only')).toHaveClass('mem-row-main');
  });

  it('renders the hits of a search as marks and the rest as plain text', async () => {
    const api = memoryServer({
      [`GET ${LIST}`]: () =>
        page([summary({ snippet: 'Run \u0002pnpm\u0003 <b>now</b> and \u0002pnpm\u0003 later' })]),
    });
    const { container } = renderApp('/memory?q=pnpm');

    expect(await screen.findByText('<b>now</b>', { exact: false })).toBeInTheDocument();
    const marks = Array.from(container.querySelectorAll('mark')).map((mark) => mark.textContent);
    expect(marks).toEqual(['pnpm', 'pnpm']);
    expect(container.querySelector('b')).toBeNull();
    expect(params(listRequests(api)[0]).get('q')).toBe('pnpm');
  });

  it('renders the hits of a search on a slug-titled row, with the slug in the tooltip', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({
            title: 'zumble-mute-404',
            summary: 'Voice mute',
            snippet: 'Players are \u0002muted\u0003 when the bot joins',
          }),
        ]),
    });
    const { container } = renderApp('/memory?q=muted');

    const row = await screen.findByRole('button', { name: /Voice mute/ });
    expect(Array.from(container.querySelectorAll('mark')).map((mark) => mark.textContent)).toEqual([
      'muted',
    ]);
    expect(within(row).getByText('Voice mute')).toHaveClass('mem-row-main');
    expect(row.querySelector('.mem-row-text')).toHaveAttribute(
      'title',
      'Voice mute Players are muted when the bot joins zumble-mute-404',
    );
  });

  it('keeps the filters in the address and sends them to the daemon', async () => {
    const api = memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp('/memory');
    await screen.findByRole('button', { name: /Use pnpm/ });

    await user.type(screen.getByRole('searchbox', { name: 'Search memory' }), 'pnpm');
    await waitFor(() => {
      expect(router.state.location.search).toContain('q=pnpm');
    });
    await choose(screen.getByRole('combobox', { name: 'Kind' }), 'Rule');
    await user.click(screen.getByRole('tab', { name: 'Archived' }));
    await waitFor(() => {
      expect(router.state.location.search).toContain('state=archived');
    });
    expect(router.state.location.search).toContain('kind=rule');

    await waitFor(() => {
      const sent = params(listRequests(api).at(-1));
      expect(sent.get('state')).toBe('archived');
      expect(sent.get('kind')).toBe('rule');
      expect(sent.get('q')).toBe('pnpm');
    });
  });

  it('asks for the entries of agents, newest first, and keeps the daemon order', async () => {
    const api = memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ id: ENTRY_ID, kind: 'knowledge', title: 'Newer note', origin: 'agent' }),
          summary({ id: OTHER_ID, kind: 'rule', title: 'Older rule', origin: 'agent' }),
        ]),
    });
    const user = userEvent.setup();
    const { router } = renderApp('/memory');
    await screen.findByRole('button', { name: /Newer note/ });
    expect(params(listRequests(api).at(-1)).has('origin')).toBe(false);

    await user.click(screen.getByRole('checkbox', { name: 'New from agents' }));
    await waitFor(() => {
      expect(params(listRequests(api).at(-1)).get('origin')).toBe('agent');
    });
    expect(router.state.location.search).toContain('agents=1');
    // no kind groups: a rule would stand before the knowledge entry in them
    const rows = within(screen.getByRole('list', { name: 'Memory entries' })).getAllByRole(
      'button',
    );
    expect(rows.map((row) => row.textContent)).toEqual([
      expect.stringContaining('Newer note'),
      expect.stringContaining('Older rule'),
    ]);
    expect(screen.queryByRole('heading', { level: 4 })).not.toBeInTheDocument();
  });

  it('starts from an address with the agents filter and clears it', async () => {
    const api = memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp('/memory?agents=1');
    await screen.findByRole('button', { name: /Use pnpm/ });
    expect(screen.getByRole('checkbox', { name: 'New from agents' })).toBeChecked();
    expect(params(listRequests(api)[0]).get('origin')).toBe('agent');

    await user.click(screen.getByRole('button', { name: 'Clear' }));
    await waitFor(() => {
      expect(router.state.location.search).not.toContain('agents');
    });
    expect(screen.getByRole('checkbox', { name: 'New from agents' })).not.toBeChecked();
    await waitFor(() => {
      expect(params(listRequests(api).at(-1)).has('origin')).toBe(false);
    });
  });

  it('starts from the address: kind, tag, project and board', async () => {
    const api = memoryServer();
    renderApp(`/memory?kind=decision&tag=ci&project=ARC&board=${BOARD_ID}&state=proposed`);

    await screen.findByRole('button', { name: /Use pnpm/ });
    const sent = params(listRequests(api)[0]);
    expect(sent.get('kind')).toBe('decision');
    expect(sent.get('tag')).toBe('ci');
    // a board narrows its project: the daemon takes one of the two
    expect(sent.get('board')).toBe(BOARD_ID);
    expect(sent.has('project')).toBe(false);
    expect(sent.has('scope')).toBe(false);
    expect(sent.get('state')).toBe('proposed');
    expect(screen.getByRole('tab', { name: /Proposed/ })).toHaveAttribute('aria-selected', 'true');
  });

  it('loads every page of the area without a button', async () => {
    const api = memoryServer({
      [`GET ${LIST}`]: (request) =>
        params(request).get('before') === 'cursor-1'
          ? page([summary(), summary({ id: OTHER_ID, title: 'Keep PRs small' })])
          : page([summary()], 'cursor-1'),
    });
    renderApp('/memory');

    expect(await screen.findByRole('button', { name: /Keep PRs small/ })).toBeInTheDocument();
    const sent = listRequests(api).map((request) => params(request).get('before'));
    expect(sent).toContain('cursor-1');
    // an entry on both pages is listed once
    expect(screen.getAllByRole('button', { name: /Use pnpm/ })).toHaveLength(1);
    expect(screen.queryByRole('button', { name: 'Load more' })).not.toBeInTheDocument();
  });

  it('keeps a live change that arrives while the further pages still load', async () => {
    let title = 'Old title';
    let slow = true;
    let holding = false;
    let release: (() => void) | null = null;
    const api = memoryServer({
      [`GET ${LIST}`]: (request) => {
        const before = params(request).get('before');
        if (before === 'c2') {
          // the first request for the last page stays open, as a slow page does
          if (slow) {
            slow = false;
            return new Promise<Response>(() => undefined);
          }
          return page([summary({ id: 'p3', title: 'Third page' })]);
        }
        if (before === 'c1') return page([summary({ id: 'p2', title: 'Second page' })], 'c2');
        const first = page([summary({ id: 'p1', title })], 'c1');
        // the refetch of the first page answers when the test lets it
        return holding
          ? new Promise<Response>((resolve) => {
              release = () => {
                resolve(first);
              };
            })
          : first;
      },
    });
    const { queryClient } = renderApp('/memory');

    await screen.findByRole('button', { name: /Old title/ });
    await waitFor(() => {
      expect(
        listRequests(api).filter((request) => params(request).get('before') === 'c2'),
      ).toHaveLength(1);
    });
    title = 'New title';
    holding = true;
    await act(async () => {
      void queryClient.invalidateQueries({ queryKey: memoryKeys.all });
      await Promise.resolve();
    });
    await waitFor(() => {
      expect(release).not.toBeNull();
    });
    // the page is idle and has more to load while the refetch runs: it must not start another
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 50));
    });
    holding = false;
    await act(async () => {
      release?.();
      await Promise.resolve();
    });

    expect(await screen.findByRole('button', { name: /New title/ })).toBeInTheDocument();
    expect(await screen.findByRole('button', { name: /Third page/ })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Old title/ })).not.toBeInTheDocument();
  });

  it('says why the list failed and tries again', async () => {
    let failing = true;
    memoryServer({
      [`GET ${LIST}`]: () =>
        failing ? problem(422, 'memory-query-invalid', 'the query is too long') : page([summary()]),
    });
    const user = userEvent.setup();
    renderApp('/memory');

    expect(await screen.findByRole('alert')).toHaveTextContent('the query is too long');
    failing = false;
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('button', { name: /Use pnpm/ })).toBeInTheDocument();
  });

  it('says so when nothing is there', async () => {
    memoryServer({ [`GET ${LIST}`]: () => page([]) });
    renderApp('/memory');
    expect(await screen.findByText('No active entries.')).toBeInTheDocument();
  });

  it('counts the proposals in the Proposed tab', async () => {
    memoryServer({
      [`GET ${LIST}`]: (request) =>
        params(request).get('state') === 'proposed'
          ? page([summary({ state: 'proposed' }), summary({ id: OTHER_ID, state: 'proposed' })])
          : page([summary()]),
    });
    renderApp('/memory');
    expect(await screen.findByRole('tab', { name: 'Proposed 2' })).toBeInTheDocument();
  });
});

const THREE_FACTS = [
  summary({ id: 'k1', title: 'Fact one', kind: 'knowledge' }),
  summary({ id: 'k2', title: 'Fact two', kind: 'knowledge' }),
  summary({ id: 'k3', title: 'Fact three', kind: 'knowledge' }),
  summary({ id: 'r1', title: 'A rule', kind: 'rule' }),
];

describe('MemoryPage folding', () => {
  it('folds a group and remembers it per area', async () => {
    memoryServer({ [`GET ${LIST}`]: () => page(THREE_FACTS) });
    const user = userEvent.setup();
    const first = renderApp('/memory');

    const header = await screen.findByRole('button', { name: 'Knowledge (3)' });
    expect(header).toHaveAttribute('aria-expanded', 'true');
    await user.click(header);

    expect(screen.getByRole('button', { name: 'Knowledge (3)' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    expect(screen.queryByRole('button', { name: /Fact one/ })).not.toBeInTheDocument();
    expect(screen.queryByRole('list', { name: 'Knowledge' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /A rule/ })).toBeInTheDocument();
    expect(window.localStorage.getItem('nullradix.memory.folded.general')).toBe(
      JSON.stringify(['group:all:knowledge']),
    );

    // a new visit keeps it folded
    first.unmount();
    renderApp('/memory');
    await screen.findByRole('button', { name: /A rule/ });
    expect(screen.getByRole('button', { name: 'Knowledge (3)' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
    expect(screen.queryByRole('button', { name: /Fact one/ })).not.toBeInTheDocument();

    // another area has its own state
    const areas = within(screen.getByRole('navigation', { name: 'Memory areas' }));
    await user.click(await areas.findByRole('button', { name: /ARC/ }));
    expect(await screen.findByRole('button', { name: /Fact one/ })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Knowledge (3)' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    await user.click(areas.getByRole('button', { name: /General/ }));
    await waitFor(() => {
      expect(screen.queryByRole('button', { name: /Fact one/ })).not.toBeInTheDocument();
    });
    expect(screen.getByRole('button', { name: 'Knowledge (3)' })).toHaveAttribute(
      'aria-expanded',
      'false',
    );
  });

  it('unfolds a folded group again', async () => {
    window.localStorage.setItem(
      'nullradix.memory.folded.general',
      JSON.stringify(['group:all:knowledge']),
    );
    memoryServer({ [`GET ${LIST}`]: () => page(THREE_FACTS) });
    const user = userEvent.setup();
    renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: 'Knowledge (3)' }));
    expect(await screen.findByRole('button', { name: /Fact one/ })).toBeInTheDocument();
    expect(window.localStorage.getItem('nullradix.memory.folded.general')).toBe('[]');
  });

  it('folds a board section with its groups', async () => {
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
    const user = userEvent.setup();
    renderApp('/memory?project=ARC');

    await user.click(await screen.findByRole('button', { name: 'Board Main (1)' }));
    expect(screen.queryByRole('button', { name: /Board rule/ })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Project rule/ })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Whole project (1)' })).toHaveAttribute(
      'aria-expanded',
      'true',
    );
    expect(window.localStorage.getItem('nullradix.memory.folded.ARC')).toBe(
      JSON.stringify([`section:board-${BOARD_ID}`]),
    );
  });

  it('starts unfolded when the stored state is broken', async () => {
    window.localStorage.setItem('nullradix.memory.folded.general', '{not json');
    memoryServer({ [`GET ${LIST}`]: () => page(THREE_FACTS) });
    const user = userEvent.setup();
    renderApp('/memory');

    expect(await screen.findByRole('button', { name: /Fact one/ })).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Knowledge (3)' }));
    expect(screen.queryByRole('button', { name: /Fact one/ })).not.toBeInTheDocument();
  });

  it('folds for the visit when the storage is blocked', async () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    memoryServer({ [`GET ${LIST}`]: () => page(THREE_FACTS) });
    const user = userEvent.setup();
    renderApp('/memory');

    expect(await screen.findByRole('button', { name: /Fact one/ })).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Knowledge (3)' }));
    expect(screen.queryByRole('button', { name: /Fact one/ })).not.toBeInTheDocument();
    vi.restoreAllMocks();
  });

  it('shows the hits of a search without groups and folds nothing', async () => {
    window.localStorage.setItem(
      'nullradix.memory.folded.general',
      JSON.stringify(['group:all:knowledge', 'group:all:all', 'section:all']),
    );
    memoryServer({ [`GET ${LIST}`]: () => page(THREE_FACTS) });
    renderApp('/memory?q=fact');

    expect(await screen.findByRole('button', { name: /Fact one/ })).toBeInTheDocument();
    expect(screen.getByRole('list', { name: 'Memory entries' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Knowledge \(\d+\)/ })).not.toBeInTheDocument();
    expect(screen.queryByRole('heading', { level: 4 })).not.toBeInTheDocument();
  });

  it('shows the hits in a folded board section of a project search', async () => {
    window.localStorage.setItem(
      'nullradix.memory.folded.ARC',
      JSON.stringify([`section:board-${BOARD_ID}`, 'section:project']),
    );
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
    renderApp('/memory?project=ARC&q=rule');

    expect(await screen.findByRole('button', { name: /Board rule/ })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: /Project rule/ })).toBeInTheDocument();
    // the section headings stay as plain labels: nothing to fold during a search
    expect(screen.getByRole('heading', { level: 3, name: 'Board Main (1)' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Board Main (1)' })).not.toBeInTheDocument();
  });
});

describe('MemoryPage entry', () => {
  it('moves between rows with the arrow keys and opens one with Enter', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([summary(), summary({ id: OTHER_ID, title: 'Keep PRs small', kind: 'experience' })]),
      [`GET /api/v1/memory/${OTHER_ID}`]: () =>
        json(200, entry({ id: OTHER_ID, title: 'Keep PRs small' })),
    });
    const user = userEvent.setup();
    const { router } = renderApp('/memory?q=pnpm');

    const first = await screen.findByRole('button', { name: /Use pnpm/ });
    const second = screen.getByRole('button', { name: /Keep PRs small/ });
    first.focus();
    await user.keyboard('{ArrowDown}');
    expect(second).toHaveFocus();
    // the ends stay put
    await user.keyboard('{ArrowDown}');
    expect(second).toHaveFocus();
    await user.keyboard('{ArrowUp}');
    expect(first).toHaveFocus();
    await user.keyboard('{ArrowUp}');
    expect(first).toHaveFocus();

    await user.keyboard('{ArrowDown}{Enter}');
    expect(await screen.findByRole('article', { name: /Keep PRs small/ })).toBeInTheDocument();
    expect(router.state.location.search).toContain(`entry=${OTHER_ID}`);
  });

  it('jumps over a folded group between two rows', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ id: 'r1', title: 'A rule', kind: 'rule' }),
          summary({ id: 'k1', title: 'Fact one', kind: 'knowledge' }),
          summary({ id: 'k2', title: 'Fact two', kind: 'knowledge' }),
          summary({ id: 'e1', title: 'An experience', kind: 'experience' }),
        ]),
    });
    const user = userEvent.setup();
    renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: 'Knowledge (2)' }));
    const rule = screen.getByRole('button', { name: /A rule/ });
    const experience = screen.getByRole('button', { name: /An experience/ });
    rule.focus();
    await user.keyboard('{ArrowDown}');
    expect(experience).toHaveFocus();
    await user.keyboard('{ArrowUp}');
    expect(rule).toHaveFocus();
  });

  it('goes from the search box to the first row with Down, and letters stay in the box', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([summary(), summary({ id: OTHER_ID, title: 'Keep PRs small', kind: 'experience' })]),
    });
    const user = userEvent.setup();
    renderApp('/memory');

    const first = await screen.findByRole('button', { name: /Use pnpm/ });
    const search = screen.getByRole('searchbox', { name: 'Search memory' });
    await user.type(search, 'fo');
    expect(search).toHaveFocus();
    expect(search).toHaveValue('fo');
    expect(first).not.toHaveFocus();
    await user.keyboard('{ArrowDown}');
    expect(first).toHaveFocus();
    expect(search).toHaveValue('fo');
    // from there the arrow keys walk the rows as before
    await user.keyboard('{ArrowDown}');
    expect(screen.getByRole('button', { name: /Keep PRs small/ })).toHaveFocus();
  });

  it('keeps Down in the search box when the list has no row', async () => {
    memoryServer({ [`GET ${LIST}`]: () => page([]) });
    const user = userEvent.setup();
    renderApp('/memory');

    await screen.findByText('No active entries.');
    const search = screen.getByRole('searchbox', { name: 'Search memory' });
    await user.type(search, 'a');
    // with no row to go to the key is left unhandled, for the box to do what it does
    expect(fireEvent.keyDown(search, { key: 'ArrowDown' })).toBe(true);
    expect(search).toHaveFocus();
  });

  it('has one tab stop in the list: the open row, else the first', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ id: 'k1', title: 'Fact one', kind: 'knowledge' }),
          summary({ id: 'k2', title: 'Fact two', kind: 'knowledge' }),
          summary({ id: 'r1', title: 'A rule', kind: 'rule' }),
        ]),
      ['GET /api/v1/memory/k2']: () => json(200, entry({ id: 'k2', title: 'Fact two' })),
    });
    const user = userEvent.setup();
    renderApp('/memory');

    const rows = async () => {
      await screen.findByRole('button', { name: /Fact one/ });
      return screen.getAllByRole('button', { name: /Fact|A rule/ });
    };
    // the first row in display order: the rules come first
    expect((await rows()).map((row) => row.getAttribute('tabindex'))).toEqual(['0', '-1', '-1']);
    expect(screen.getByRole('button', { name: /A rule/ })).toHaveAttribute('tabindex', '0');

    // Tab and Shift+Tab pass the list on one row
    const stops = new Set<string>();
    const note = () => {
      const active = document.activeElement;
      if (active instanceof HTMLElement && active.dataset['memoryId'] !== undefined) {
        stops.add(active.dataset['memoryId']);
      }
    };
    screen.getByRole('searchbox', { name: 'Search memory' }).focus();
    for (let step = 0; step < 30; step += 1) {
      await user.tab();
      note();
    }
    for (let step = 0; step < 30; step += 1) {
      await user.tab({ shift: true });
      note();
    }
    expect([...stops]).toEqual(['r1']);

    // the open entry is the stop, wherever it stands
    await user.click(screen.getByRole('button', { name: /Fact two/ }));
    await screen.findByRole('article', { name: /Fact two/ });
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Fact two/ })).toHaveAttribute('tabindex', '0');
    });
    expect(screen.getByRole('button', { name: /Fact one/ })).toHaveAttribute('tabindex', '-1');
    expect(screen.getByRole('button', { name: /A rule/ })).toHaveAttribute('tabindex', '-1');
  });

  it('closes the entry on Escape and returns the focus to its row', async () => {
    memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp('/memory');

    const row = await screen.findByRole('button', { name: /Use pnpm/ });
    await user.click(row);
    await screen.findByRole('article', { name: /Use pnpm/ });
    await user.keyboard('{Escape}');

    await waitFor(() => {
      expect(screen.queryByRole('article', { name: /Use pnpm/ })).not.toBeInTheDocument();
    });
    expect(router.state.location.search).not.toContain('entry=');
    expect(screen.getByRole('button', { name: /Use pnpm/ })).toHaveFocus();
  });

  it('closes the entry on Escape when the focus is on the page after a click on the text', async () => {
    memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp(`/memory?entry=${ENTRY_ID}`);

    const detail = within(await screen.findByRole('article', { name: /Use pnpm/ }));
    // text that takes no focus: the click moves the focus to the body
    await user.click(await detail.findByText('install before anything else.', { exact: false }));
    expect(document.body).toHaveFocus();
    await user.keyboard('{Escape}');

    await waitFor(() => {
      expect(router.state.location.search).not.toContain('entry=');
    });
    expect(screen.queryByRole('article', { name: /Use pnpm/ })).not.toBeInTheDocument();
  });

  it('closes the entry once on Escape', async () => {
    memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: /Use pnpm/ }));
    await screen.findByRole('article', { name: /Use pnpm/ });
    const navigations: string[] = [];
    const stop = router.subscribe((state) => {
      navigations.push(state.location.search);
    });
    await user.keyboard('{Escape}');
    await waitFor(() => {
      expect(router.state.location.search).not.toContain('entry=');
    });
    stop();
    // a second handler for the same key would close it twice
    expect(navigations.filter((search) => !search.includes('entry='))).toHaveLength(1);
  });

  it('keeps the entry open when Escape is pressed in the search box', async () => {
    memoryServer();
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await screen.findByRole('article', { name: /Use pnpm/ });
    const search = screen.getByRole('searchbox', { name: 'Search memory' });
    await user.click(search);
    await user.keyboard('{Escape}');
    expect(screen.getByRole('article', { name: /Use pnpm/ })).toBeInTheDocument();
    // with a word typed the key clears it first, still without closing the entry
    await user.type(search, 'abc');
    await user.keyboard('{Escape}');
    expect(search).toHaveValue('');
    expect(screen.getByRole('article', { name: /Use pnpm/ })).toBeInTheDocument();
  });

  it('opens an entry with its Markdown body and goes to it from the address', async () => {
    memoryServer();
    const user = userEvent.setup();
    const { router } = renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: /Use pnpm/ }));
    const detail = within(await screen.findByRole('article', { name: /Use pnpm/ }));
    expect(await detail.findByText('pnpm', { selector: 'strong' })).toBeInTheDocument();
    expect(router.state.location.search).toContain(`entry=${ENTRY_ID}`);

    await user.click(detail.getByRole('button', { name: 'Close the entry' }));
    expect(router.state.location.search).not.toContain('entry=');
  });

  it('keeps an unsaved edit when Escape is pressed in the edit form', async () => {
    memoryServer();
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = within(await screen.findByRole('form', { name: 'Edit the entry' }));
    const title = form.getByRole('textbox', { name: 'Title' });
    await user.clear(title);
    await user.type(title, 'Use pnpm 9');
    form.getByRole('button', { name: 'Save' }).focus();
    await user.keyboard('{Escape}');

    expect(screen.getByRole('form', { name: 'Edit the entry' })).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Title' })).toHaveValue('Use pnpm 9');
  });

  it('keeps the note of a proposal when Escape is pressed in it', async () => {
    memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ state: 'proposed', origin: 'agent' })),
    });
    const user = userEvent.setup();
    renderApp(`/memory?state=proposed&entry=${ENTRY_ID}`);

    const note = await screen.findByRole('textbox', { name: 'Note (optional)' });
    await user.type(note, 'fits');
    await user.keyboard('{Escape}');

    expect(screen.getByRole('article', { name: /Use pnpm/ })).toBeInTheDocument();
    expect(screen.getByRole('textbox', { name: 'Note (optional)' })).toHaveValue('fits');
  });

  it('leaves Escape to the delete dialog: it closes, the entry stays open', async () => {
    memoryServer();
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Delete' }));
    await screen.findByRole('alertdialog', { name: 'Delete the entry' });
    await user.keyboard('{Escape}');

    await waitFor(() => {
      expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    });
    expect(screen.getByRole('article', { name: /Use pnpm/ })).toBeInTheDocument();
  });

  it('names the file of an entry from a source and marks imports', async () => {
    memoryServer({
      [`GET ${LIST}`]: () =>
        page([
          summary({ origin: 'file', sourcePath: 'docs/sub/guide.md' }),
          summary({ id: OTHER_ID, title: 'From elsewhere', origin: 'import' }),
        ]),
    });
    renderApp('/memory');
    const file = within(await screen.findByRole('button', { name: /Use pnpm/ }));
    expect(file.getByText('File (guide.md)')).toBeInTheDocument();
    const imported = within(screen.getByRole('button', { name: /From elsewhere/ }));
    expect(imported.getByText('Import')).toBeInTheDocument();
  });

  it('tells why a synced entry was archived or kept even without a decision time', async () => {
    memoryServer({
      [`GET ${DETAIL}`]: () =>
        json(
          200,
          entry({
            state: 'archived',
            origin: 'file',
            decisionNote: 'The file is gone from its source.',
          }),
        ),
    });
    const user = userEvent.setup();
    renderApp('/memory');
    await user.click(await screen.findByRole('button', { name: /Use pnpm/ }));
    const detail = within(await screen.findByRole('article', { name: /Use pnpm/ }));
    expect(await detail.findByText('The file is gone from its source.')).toBeInTheDocument();
  });

  it('confirms a proposal with a note', async () => {
    const api = memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ state: 'proposed', origin: 'agent' })),
      [`POST ${DETAIL}/confirm`]: () => json(200, entry({ version: 4 })),
    });
    const user = userEvent.setup();
    renderApp(`/memory?state=proposed&entry=${ENTRY_ID}`);

    const detail = within(await screen.findByRole('article', { name: /Use pnpm/ }));
    await user.type(await detail.findByRole('textbox', { name: 'Note (optional)' }), 'fits');
    await user.click(detail.getByRole('button', { name: 'Confirm' }));

    expect(await screen.findByText('Entry confirmed')).toBeInTheDocument();
    const [sent] = api.requests(`POST ${DETAIL}/confirm`);
    expect(await sent?.json()).toEqual({ version: 3, note: 'fits' });
  });

  it('rejects a proposal without a note', async () => {
    const api = memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ state: 'proposed', origin: 'agent' })),
      [`POST ${DETAIL}/reject`]: () => json(200, entry({ state: 'rejected', version: 4 })),
    });
    const user = userEvent.setup();
    renderApp(`/memory?state=proposed&entry=${ENTRY_ID}`);

    const detail = within(await screen.findByRole('article', { name: /Use pnpm/ }));
    await user.click(await detail.findByRole('button', { name: 'Reject' }));

    expect(await screen.findByText('Entry rejected')).toBeInTheDocument();
    const [sent] = api.requests(`POST ${DETAIL}/reject`);
    expect(await sent?.json()).toEqual({ version: 3 });
  });

  it('archives with an Undo that restores', async () => {
    const api = memoryServer({
      [`POST ${DETAIL}/archive`]: () => json(200, entry({ state: 'archived', version: 4 })),
      [`POST ${DETAIL}/restore`]: () => json(200, entry({ version: 5 })),
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Archive' }));
    await user.click(await screen.findByRole('button', { name: 'Undo' }));

    await waitFor(() => {
      expect(api.requests(`POST ${DETAIL}/restore`)).toHaveLength(1);
    });
    const [sent] = api.requests(`POST ${DETAIL}/restore`);
    expect(await sent?.json()).toEqual({ version: 4 });
  });

  it('restores an archived entry', async () => {
    const api = memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ state: 'archived' })),
      [`POST ${DETAIL}/restore`]: () => json(200, entry({ version: 4 })),
    });
    const user = userEvent.setup();
    renderApp(`/memory?state=archived&entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Restore' }));
    expect(await screen.findByText('Entry restored')).toBeInTheDocument();
    expect(api.requests(`POST ${DETAIL}/restore`)).toHaveLength(1);
  });

  it('deletes only after the confirmation dialog', async () => {
    const api = memoryServer({
      [`DELETE ${DETAIL}`]: () => new Response(null, { status: 204 }),
    });
    const user = userEvent.setup();
    const { router } = renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Delete' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Delete the entry' }));
    expect(api.requests(`DELETE ${DETAIL}`)).toHaveLength(0);
    await user.click(dialog.getByRole('button', { name: 'Delete entry' }));

    await waitFor(() => {
      expect(router.state.location.search).not.toContain('entry=');
    });
    const [sent] = api.requests(`DELETE ${DETAIL}`);
    expect(params(sent).get('version')).toBe('3');
  });

  it('shows the message of a refused action', async () => {
    memoryServer({
      [`POST ${DETAIL}/archive`]: () => problem(409, 'version-conflict', 'the entry changed'),
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Archive' }));
    expect(await screen.findByRole('alert')).toHaveTextContent(
      'This entry changed in the meantime',
    );
  });

  it('offers no edit for a rejected entry', async () => {
    memoryServer({ [`GET ${DETAIL}`]: () => json(200, entry({ state: 'rejected' })) });
    renderApp(`/memory?state=rejected&entry=${ENTRY_ID}`);

    await screen.findByRole('heading', { name: 'Use pnpm' });
    expect(screen.queryByRole('button', { name: 'Edit' })).not.toBeInTheDocument();
  });
});

describe('MemoryPage edit', () => {
  it('sends only the changed fields with the version', async () => {
    const api = memoryServer({
      [`PATCH ${DETAIL}`]: () => json(200, entry({ title: 'Use pnpm 9', version: 4 })),
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = within(await screen.findByRole('form', { name: 'Edit the entry' }));
    const title = form.getByRole('textbox', { name: 'Title' });
    await user.clear(title);
    await user.type(title, 'Use pnpm 9');
    await user.click(form.getByRole('checkbox', { name: /Always/ }));
    await user.click(form.getByRole('button', { name: 'Save' }));

    await waitFor(() => {
      expect(screen.queryByRole('form', { name: 'Edit the entry' })).not.toBeInTheDocument();
    });
    const [sent] = api.requests(`PATCH ${DETAIL}`);
    expect(await sent?.json()).toEqual({ title: 'Use pnpm 9', always: true, version: 3 });
  });

  it('asks to reload after a version conflict and shows the newer text', async () => {
    let current = entry();
    const api = memoryServer({
      [`GET ${DETAIL}`]: () => json(200, current),
      [`PATCH ${DETAIL}`]: () => {
        current = entry({ title: 'Changed elsewhere', version: 4 });
        return problem(409, 'version-conflict', 'the entry changed');
      },
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = within(await screen.findByRole('form', { name: 'Edit the entry' }));
    const title = form.getByRole('textbox', { name: 'Title' });
    await user.clear(title);
    await user.type(title, 'My title');
    await user.click(form.getByRole('button', { name: 'Save' }));

    expect(await form.findByRole('alert')).toHaveTextContent('This entry changed in the meantime');
    await waitFor(() => {
      expect(form.getByRole('button', { name: 'Reload' })).toBeEnabled();
    });
    await user.click(form.getByRole('button', { name: 'Reload' }));

    expect(form.getByRole('textbox', { name: 'Title' })).toHaveValue('Changed elsewhere');
    expect(form.queryByRole('alert')).not.toBeInTheDocument();
    const [sent] = api.requests(`PATCH ${DETAIL}`);
    expect(await sent?.json()).toEqual({ title: 'My title', version: 3 });
  });

  it('puts a refused secret under the body and keeps the text for a fix', async () => {
    const message = 'the body looks like it holds a private key; remove it';
    memoryServer({
      [`PATCH ${DETAIL}`]: () =>
        problem(422, 'memory-secret', message, [{ field: 'body', message }]),
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = within(await screen.findByRole('form', { name: 'Edit the entry' }));
    const body = form.getByRole('textbox', { name: /Body/ });
    await user.clear(body);
    await user.type(body, 'the key follows');
    await user.click(form.getByRole('button', { name: 'Save' }));

    await waitFor(() => {
      expect(body).toHaveAccessibleDescription(message);
    });
    expect(body).toBeInvalid();
    expect(body).toHaveValue('the key follows');
    expect(form.getByRole('textbox', { name: 'Title' })).toBeValid();
    expect(form.getByRole('button', { name: 'Save' })).toBeEnabled();
  });

  it('puts a refusal under the field it names', async () => {
    memoryServer({
      [`PATCH ${DETAIL}`]: () =>
        problem(422, 'memory-tags-invalid', 'bad tag', [
          { field: 'tags', message: 'the tag "A B" has a space' },
        ]),
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Edit' }));
    const form = within(await screen.findByRole('form', { name: 'Edit the entry' }));
    const tags = form.getByRole('textbox', { name: 'Tags' });
    await user.clear(tags);
    await user.type(tags, 'A B');
    await user.click(form.getByRole('button', { name: 'Save' }));

    await waitFor(() => {
      expect(tags).toHaveAccessibleDescription('the tag "A B" has a space');
    });
    expect(tags).toBeInvalid();
    expect(form.getByRole('textbox', { name: 'Title' })).toBeValid();
  });
});

describe('MemoryPage create', () => {
  it('maps a 422 to its field, then creates and opens the entry', async () => {
    let refuse = true;
    const api = memoryServer({
      [`POST ${LIST}`]: () =>
        refuse
          ? problem(422, 'memory-body-invalid', 'body empty', [
              { field: 'body', message: 'the body must not be empty' },
            ])
          : json(201, entry()),
    });
    const user = userEvent.setup();
    const { router } = renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: 'New entry' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New memory entry' }));
    await user.type(dialog.getByRole('textbox', { name: 'Title' }), 'Use pnpm');
    await user.click(dialog.getByRole('button', { name: 'Create' }));

    const body = dialog.getByRole('textbox', { name: /Body/ });
    await waitFor(() => {
      expect(body).toHaveAccessibleDescription('the body must not be empty');
    });
    expect(dialog.getByRole('textbox', { name: 'Title' })).toBeValid();

    refuse = false;
    await user.type(body, 'Run pnpm.');
    await user.click(dialog.getByRole('button', { name: 'Create' }));

    await waitFor(() => {
      expect(router.state.location.search).toContain(`entry=${ENTRY_ID}`);
    });
    expect(screen.queryByRole('dialog', { name: 'New memory entry' })).not.toBeInTheDocument();
    const sent = api.requests(`POST ${LIST}`);
    expect(await sent[1]?.json()).toEqual({
      kind: 'knowledge',
      title: 'Use pnpm',
      body: 'Run pnpm.',
      tags: [],
      always: false,
      scope: 'global',
    });
  });

  it('asks before the typed input is thrown away', async () => {
    memoryServer();
    const user = userEvent.setup();
    renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: 'New entry' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New memory entry' }));
    await user.type(dialog.getByRole('textbox', { name: 'Title' }), 'Draft');
    await user.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(await dialog.findByRole('alertdialog', { name: 'Discard input' })).toBeInTheDocument();
    await user.click(dialog.getByRole('button', { name: 'Discard' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });
});
