import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { board } from '../../test/boardServer';
import { json, problem } from '../../test/fakeApi';
import {
  DETAIL,
  ENTRY_ID,
  LIST,
  PROJECT_ID,
  entry,
  memoryServer,
  page,
  summary,
} from '../../test/memoryServer';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import { memoryKeys } from './queries';

const OTHER_PROJECT_ID = '0190a0b0-0000-7000-8000-000000000002';

function params(request: Request | undefined): URLSearchParams {
  return new URL(request?.url ?? 'http://localhost/').searchParams;
}

function listRequests(api: ReturnType<typeof memoryServer>): Request[] {
  return api.requests(`GET ${LIST}`).filter((request) => params(request).get('limit') === '500');
}

describe('rules past the first page', () => {
  it('shows a rule found on a later page in the Rules group, first', async () => {
    const old = summary({ id: 'r1', title: 'Old rule', kind: 'rule' });
    const api = memoryServer({
      [`GET ${LIST}`]: (request) =>
        // the rule is older than the newest page
        params(request).get('before') === 'c1'
          ? page([old])
          : page([summary({ id: 'k1', title: 'A fact', kind: 'knowledge' })], 'c1'),
    });
    renderApp('/memory');

    const rules = within(await screen.findByRole('list', { name: 'Rules' }));
    expect(await rules.findByRole('button', { name: /Old rule/ })).toBeInTheDocument();
    expect(
      screen.getAllByRole('heading', { level: 4 }).map((heading) => heading.textContent),
    ).toEqual(['Rules (1)', 'Knowledge (1)']);
    expect(screen.queryByRole('button', { name: 'Load more' })).not.toBeInTheDocument();
    expect(listRequests(api).some((request) => params(request).get('before') === 'c1')).toBe(true);
    expect(params(listRequests(api)[0]).get('limit')).toBe('500');
    expect(screen.getAllByRole('button', { name: /Old rule/ })).toHaveLength(1);
  });

  it('follows the cursor until the daemon has no more', async () => {
    memoryServer({
      [`GET ${LIST}`]: (request) => {
        const before = params(request).get('before');
        if (before === 'c2') return page([summary({ id: 'r3', title: 'Third rule' })]);
        return before === 'c1'
          ? page([summary({ id: 'r2', title: 'Second rule' })], 'c2')
          : page([summary({ id: 'r1', title: 'First rule' })], 'c1');
      },
    });
    renderApp('/memory');

    const rules = within(await screen.findByRole('list', { name: 'Rules' }));
    expect(await rules.findByRole('button', { name: /Third rule/ })).toBeInTheDocument();
    expect(rules.getByRole('button', { name: /Second rule/ })).toBeInTheDocument();
    expect(rules.getByRole('button', { name: /First rule/ })).toBeInTheDocument();
  });

  it('says so when a further page fails and tries it again', async () => {
    let failing = true;
    memoryServer({
      [`GET ${LIST}`]: (request) => {
        if (params(request).get('before') !== 'c1') {
          return page([summary({ id: 'r1', title: 'First rule' })], 'c1');
        }
        return failing
          ? problem(500, 'internal', 'boom')
          : page([summary({ id: 'r2', title: 'Second rule' })]);
      },
    });
    const user = userEvent.setup();
    renderApp('/memory');

    expect(await screen.findByRole('alert')).toHaveTextContent('Could not load more entries.');
    failing = false;
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('button', { name: /Second rule/ })).toBeInTheDocument();
  });
});

describe('live updates', () => {
  it('refetch the entries when a board or project is deleted with its entries', () => {
    expect(liveRegistry['board']).toContainEqual(memoryKeys.all);
    expect(liveRegistry['project']).toContainEqual(memoryKeys.all);
    expect(liveRegistry['memory']).toContainEqual(memoryKeys.all);
  });
});

describe('focus', () => {
  it('moves to the entry when it opens and back to its row when it closes', async () => {
    memoryServer();
    const user = userEvent.setup();
    renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: /Use pnpm/ }));
    const heading = await screen.findByRole('heading', { level: 2, name: 'Use pnpm' });
    await waitFor(() => {
      expect(heading).toHaveFocus();
    });

    await user.click(screen.getByRole('button', { name: 'Close the entry' }));
    await waitFor(() => {
      expect(screen.getByRole('button', { name: /Use pnpm/ })).toHaveFocus();
    });
  });

  it('goes to the list after a delete', async () => {
    memoryServer({ [`DELETE ${DETAIL}`]: () => new Response(null, { status: 204 }) });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Delete' }));
    const dialog = within(await screen.findByRole('alertdialog', { name: 'Delete the entry' }));
    await user.click(dialog.getByRole('button', { name: 'Delete entry' }));

    await waitFor(() => {
      expect(screen.getByRole('region', { name: 'Memory list' })).toHaveFocus();
    });
  });
});

describe('proposals', () => {
  it('counts those of the area in the tab and all of them in the nav entry', async () => {
    memoryServer({
      [`GET ${LIST}`]: (request) => {
        const sent = params(request);
        if (sent.get('state') !== 'proposed') return page([summary()]);
        if (sent.get('project') === 'ARC') return page([summary(), summary({ id: 'p2' })]);
        if (sent.get('scope') === 'global') return page([summary()]);
        return page([1, 2, 3, 4, 5].map((n) => summary({ id: `all-${String(n)}` })));
      },
    });
    const user = userEvent.setup();
    renderApp('/memory?project=ARC');

    expect(await screen.findByRole('tab', { name: 'Proposed 2' })).toBeInTheDocument();
    const link = await screen.findByRole('link', { name: 'Memory' });
    await waitFor(() => {
      expect(link.querySelector('.nav-count')).toHaveTextContent('5');
    });
    await user.click(screen.getByRole('button', { name: /General/ }));
    expect(await screen.findByRole('tab', { name: 'Proposed 1' })).toBeInTheDocument();
  });

  it('shows a refused note at the note field', async () => {
    memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ state: 'proposed', origin: 'agent' })),
      [`POST ${DETAIL}/confirm`]: () =>
        problem(422, 'memory-note-invalid', 'the note is too long', [
          { field: 'note', message: 'the note is too long' },
        ]),
    });
    const user = userEvent.setup();
    renderApp(`/memory?state=proposed&entry=${ENTRY_ID}`);

    const note = await screen.findByRole('textbox', { name: 'Note (optional)' });
    await user.type(note, 'x');
    await user.click(screen.getByRole('button', { name: 'Confirm' }));

    await waitFor(() => {
      expect(note).toHaveAccessibleDescription('the note is too long');
    });
    expect(note).toBeInvalid();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });
});

describe('create dialog', () => {
  it('offers a board of the chosen project when the scope turns to board', async () => {
    memoryServer({
      'GET /api/v1/projects': () =>
        json(200, {
          items: [
            { id: PROJECT_ID, key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 },
            {
              id: OTHER_PROJECT_ID,
              key: 'OTH',
              name: 'Other',
              createdAt: 1,
              updatedAt: 1,
              version: 1,
            },
          ],
        }),
      'GET /api/v1/boards': () =>
        json(200, {
          items: [
            board({
              id: '0190a0b0-0000-7000-8000-0000000000b2',
              projectId: OTHER_PROJECT_ID,
              projectKey: 'OTH',
              name: 'Other board',
            }),
            board(),
          ],
        }),
    });
    const user = userEvent.setup();
    renderApp('/memory');

    await user.click(await screen.findByRole('button', { name: 'New entry' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New memory entry' }));
    await choose(dialog.getByRole('combobox', { name: 'Scope' }), 'Board');

    expect(dialog.getByRole('combobox', { name: 'Board' })).toHaveTextContent('ARC / Main');
  });
});

describe('filters in the address', () => {
  it('sends the tag trimmed and in lower case but keeps what was typed', async () => {
    const api = memoryServer();
    const user = userEvent.setup();
    renderApp('/memory');
    await screen.findByRole('button', { name: /Use pnpm/ });

    const tag = screen.getByRole('searchbox', { name: 'Tag' });
    await user.type(tag, 'Ci ');
    await waitFor(() => {
      expect(params(listRequests(api).at(-1)).get('tag')).toBe('ci');
    });
    expect(tag).toHaveValue('Ci ');
  });

  it('knows a project key in any case and rewrites it to the key of the project', async () => {
    const api = memoryServer();
    const { router } = renderApp('/memory?project=arc');

    const area = await screen.findByRole('button', { name: /ARC/ });
    expect(area).toHaveAttribute('aria-current', 'page');
    expect(await screen.findByRole('combobox', { name: 'Board' })).toBeInTheDocument();
    await waitFor(() => {
      expect(router.state.location.search).toBe('?project=ARC');
    });
    await waitFor(() => {
      expect(params(listRequests(api).at(-1)).get('project')).toBe('ARC');
    });
  });
});

describe('undo', () => {
  it('shows why a restore failed although the entry was closed meanwhile', async () => {
    memoryServer({
      [`POST ${DETAIL}/archive`]: () => json(200, entry({ state: 'archived', version: 4 })),
      [`POST ${DETAIL}/restore`]: () =>
        problem(409, 'memory-state-conflict', 'the entry is not archived'),
    });
    const user = userEvent.setup();
    renderApp(`/memory?entry=${ENTRY_ID}`);

    await user.click(await screen.findByRole('button', { name: 'Archive' }));
    const undo = await screen.findByRole('button', { name: 'Undo' });
    await user.click(screen.getByRole('button', { name: 'Close the entry' }));
    await user.click(undo);

    expect(
      await screen.findByText('The state of this entry does not allow that. It is up to date now.'),
    ).toBeInTheDocument();
  });
});
