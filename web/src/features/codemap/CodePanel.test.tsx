import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import {
  DEPS_ROUTE,
  INDEX_ROUTE,
  MODULES_ROUTE,
  OTHER_REPO,
  OUTLINE_ROUTE,
  REPO,
  STATE_ROUTE,
  SYMBOLS_ROUTE,
  answer,
  codeMapServer,
  dependency,
  deps,
  folderOutline,
  found,
  index,
  mapOf,
  module,
  site,
  symbol,
} from '../../test/codeMapServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { crumbs, depthsOf, joinPath } from './OutlineTab';
import { WATCH_MS } from './queries';

const CODE = '/memory?project=ARC&view=code';
const FOLDERS = `${CODE}&ct=modules`;
// three rounds of reading the state, with a little room
const SETTLE = WATCH_MS * 3 + 500;

function params(request: Request | undefined): URLSearchParams {
  return new URL(request?.url ?? 'http://localhost/').searchParams;
}

function search(router: { state: { location: { search: string } } }): URLSearchParams {
  return new URLSearchParams(router.state.location.search);
}

describe('the code map state', () => {
  it('shows a skeleton while the state loads, then the facts of a ready map', async () => {
    codeMapServer();
    renderApp(CODE);

    expect(await screen.findByText('Ready')).toBeInTheDocument();
    expect(screen.getByText('12 files, 40 symbols, 90 references')).toBeInTheDocument();
    expect(screen.getByText('at 01234567')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Index now' })).toBeEnabled();
  });

  it('says a project without a repository has nothing to map', async () => {
    codeMapServer({
      [STATE_ROUTE]: () => problem(409, 'code-repository-missing', 'no repository'),
    });
    renderApp(CODE);

    expect(await screen.findByText('This project has no repository.')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Index now' })).not.toBeInTheDocument();
  });

  it('shows why the state failed to load and reads it again on retry', async () => {
    let fail = true;
    const api = codeMapServer({
      [STATE_ROUTE]: () => (fail ? problem(500, 'internal', 'boom') : mapOf()),
    });
    renderApp(CODE);

    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Could not load the code map.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    expect(await screen.findByText('Ready')).toBeInTheDocument();
    expect(api.requests(STATE_ROUTE).length).toBeGreaterThanOrEqual(2);
  });

  it('counts one file, one symbol and one reference in the singular', async () => {
    codeMapServer({
      [STATE_ROUTE]: () => mapOf(index({ files: 1, symbols: 1, edges: 1, skipped: 1 })),
    });
    renderApp(CODE);

    expect(
      await screen.findByText('1 file, 1 symbol, 1 reference, 1 file left out'),
    ).toBeInTheDocument();
  });

  it('says the map is not built yet and builds it on Index now', async () => {
    let asked = false;
    let reads = 0;
    const api = codeMapServer({
      [STATE_ROUTE]: () => {
        reads += 1;
        if (!asked) {
          return mapOf(
            index({ state: 'missing', files: 0, symbols: 0, edges: 0, updatedAt: null }),
          );
        }
        return reads < 4
          ? mapOf(index({ state: 'indexing', files: 0, updatedAt: 1_700_000_050_000 }))
          : mapOf(index({ updatedAt: 1_700_000_100_000 }));
      },
      [INDEX_ROUTE]: () => {
        asked = true;
        return json(202, { repositories: [REPO] });
      },
    });
    renderApp(CODE);

    expect(await screen.findByText('Not built yet')).toBeInTheDocument();
    expect(screen.getByText('The code map is not built yet.')).toBeInTheDocument();
    const buttons = screen.getAllByRole('button', { name: 'Index now' });
    expect(buttons).toHaveLength(2);
    await userEvent.click(found(buttons[1]));

    expect(await screen.findByText('Indexing')).toBeInTheDocument();
    expect(screen.getAllByRole('button', { name: 'Indexing...' })[0]).toBeDisabled();
    expect(await screen.findByText('Ready', {}, { timeout: SETTLE })).toBeInTheDocument();
    expect(api.requests(INDEX_ROUTE)).toHaveLength(1);
  });

  it('shows an indexing map with the older answers and a note that they may be old', async () => {
    codeMapServer({ [STATE_ROUTE]: () => mapOf(index({ state: 'indexing' })) });
    renderApp(FOLDERS);

    expect(await screen.findByText('Indexing')).toBeInTheDocument();
    expect(screen.getByText('The map is being rebuilt.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Indexing...' })).toBeDisabled();
    expect(await screen.findByRole('list', { name: 'Folders' })).toBeInTheDocument();
  });

  it('shows the reason an indexing failed and asks again on retry', async () => {
    const api = codeMapServer({
      [STATE_ROUTE]: () =>
        mapOf(index({ state: 'failed', lastError: 'git could not read the tree' })),
    });
    renderApp(CODE);

    expect(await screen.findByText('Failed')).toBeInTheDocument();
    const alert = found(
      screen.getByText('The last indexing failed.').closest<HTMLElement>('[role="alert"]'),
    );
    expect(within(alert).getByText(/git could not read the tree/)).toBeVisible();
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    await waitFor(() => {
      expect(api.requests(INDEX_ROUTE)).toHaveLength(1);
    });
  });

  it('keeps watching a failed map until the new indexing has ended', async () => {
    let asked = false;
    let reads = 0;
    const failed = () => mapOf(index({ state: 'failed', lastError: 'disk full' }));
    codeMapServer({
      [STATE_ROUTE]: () => {
        if (!asked) return failed();
        reads += 1;
        // the worker starts late: the first read after the request still shows the old failure
        if (reads < 2) return failed();
        return reads < 3
          ? mapOf(index({ state: 'indexing', updatedAt: 1_700_000_050_000 }))
          : mapOf(index({ indexedAt: 1_700_000_100_000, updatedAt: 1_700_000_100_000 }));
      },
      [INDEX_ROUTE]: () => {
        asked = true;
        return json(202, { repositories: [REPO] });
      },
    });
    renderApp(CODE);

    const alert = found(
      (await screen.findByText('The last indexing failed.')).closest<HTMLElement>('[role="alert"]'),
    );
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    expect(await screen.findByText('Ready', {}, { timeout: SETTLE })).toBeInTheDocument();
    expect(screen.queryByText('The last indexing failed.')).not.toBeInTheDocument();
  });

  it('shows a retry that fails again just like before as failed as soon as it is read', async () => {
    let asked = false;
    let readsAfter = 0;
    const failed = (updatedAt: number) =>
      mapOf(index({ state: 'failed', lastError: 'disk full', updatedAt }));
    codeMapServer({
      [STATE_ROUTE]: () => {
        if (!asked) return failed(1_700_000_000_000);
        readsAfter += 1;
        return failed(1_700_000_200_000);
      },
      [INDEX_ROUTE]: () => {
        asked = true;
        return json(202, { repositories: [REPO] });
      },
    });
    renderApp(CODE);

    const alert = found(
      (await screen.findByText('The last indexing failed.')).closest<HTMLElement>('[role="alert"]'),
    );
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));
    await waitFor(() => {
      expect(readsAfter).toBeGreaterThan(0);
    });

    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Index now' })).toBeEnabled();
    });
    expect(screen.getByText(/disk full/)).toBeVisible();
  });

  it('says only a person can ask for an indexing when the daemon refuses', async () => {
    codeMapServer({
      [INDEX_ROUTE]: () => problem(403, 'code-index-needs-person', 'agents cannot ask'),
    });
    renderApp(CODE);

    await userEvent.click(await screen.findByRole('button', { name: 'Index now' }));

    expect(
      await screen.findByText('Only the person in the app can ask for a new indexing.'),
    ).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Index now' })).toBeEnabled();
  });

  it('names the repositories left out of the answer', async () => {
    codeMapServer({ [STATE_ROUTE]: () => mapOf(index(), 3) });
    renderApp(CODE);

    expect(await screen.findByText('3 more repositories are not shown.')).toBeInTheDocument();
  });

  it('offers a switch between the repositories and keeps the one chosen in the address', async () => {
    const api = codeMapServer({
      [STATE_ROUTE]: () =>
        json(200, {
          project: 'p',
          omitted: 0,
          repositories: [
            { repository: REPO, map: index() },
            { repository: OTHER_REPO, map: index({ state: 'failed', lastError: 'no disk' }) },
          ],
        }),
      [MODULES_ROUTE]: (request) => {
        const name = params(request).get('repository');
        return json(200, {
          items: [
            {
              repository: name === OTHER_REPO.name ? OTHER_REPO : REPO,
              map: index(),
              modules: [module({ folder: name === OTHER_REPO.name ? 'span' : 'src' })],
              more: false,
              next: null,
            },
          ],
        });
      },
    });
    const { router } = renderApp(`${FOLDERS}&cs=src/lib.rs:10&cq=run`);

    expect(await screen.findByText('src')).toBeInTheDocument();
    expect(screen.getByRole('radio', { name: 'arches' })).toBeChecked();
    await userEvent.click(screen.getByRole('radio', { name: 'bridges' }));

    expect(await screen.findByText('span')).toBeInTheDocument();
    expect(screen.getByText('Failed')).toBeInTheDocument();
    expect(search(router).get('repo')).toBe('bridges');
    // a switch is a filter of the view: it takes the place of the address before
    expect(router.state.historyAction).toBe('REPLACE');
    expect(search(router).has('cs')).toBe(false);
    expect(search(router).has('cq')).toBe(false);
    // the repository is read once: its map did not change, so nothing is read again
    const readOfBridges = api
      .requests(MODULES_ROUTE)
      .filter((request) => params(request).get('repository') === 'bridges');
    expect(readOfBridges).toHaveLength(1);
  });
});

describe('the modules', () => {
  it('lists the folders with what each depends on', async () => {
    codeMapServer({
      [MODULES_ROUTE]: () =>
        answer({
          modules: [
            module({ folder: 'src', files: 1, dependsOn: [{ folder: 'lib', edges: 4 }] }),
            module({ folder: 'lib', files: 5, symbols: 9 }),
          ],
          more: false,
          next: null,
        }),
    });
    renderApp(FOLDERS);

    const list = await screen.findByRole('list', { name: 'Folders' });
    expect(within(list).getByText('1 file, 12 symbols')).toBeInTheDocument();
    expect(within(list).getByText('5 files, 9 symbols')).toBeInTheDocument();
    expect(within(list).getByText('lib (4)')).toBeInTheDocument();
  });

  it('loads the next page of folders after the cursor of the one before', async () => {
    const api = codeMapServer({
      [MODULES_ROUTE]: (request) =>
        params(request).get('after') === 'cursor-1'
          ? answer({ modules: [module({ folder: 'zeta' })], more: false, next: null })
          : answer({ modules: [module({ folder: 'alpha' })], more: true, next: 'cursor-1' }),
    });
    renderApp(FOLDERS);

    expect(await screen.findByText('alpha')).toBeInTheDocument();
    expect(screen.queryByText('zeta')).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Load more' }));

    expect(await screen.findByText('zeta')).toBeInTheDocument();
    expect(screen.getByText('alpha')).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Load more' })).not.toBeInTheDocument();
    const sent = api.requests(MODULES_ROUTE).map((request) => params(request).get('after'));
    expect(sent).toEqual([null, 'cursor-1']);
  });

  it('keeps the folders and offers a retry when a later page fails', async () => {
    let fail = true;
    codeMapServer({
      [MODULES_ROUTE]: (request) => {
        if (params(request).get('after') === null) {
          return answer({ modules: [module({ folder: 'alpha' })], more: true, next: 'c1' });
        }
        return fail
          ? problem(500, 'internal', 'boom')
          : answer({ modules: [module({ folder: 'zeta' })], more: false, next: null });
      },
    });
    renderApp(FOLDERS);

    await userEvent.click(await screen.findByRole('button', { name: 'Load more' }));
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Could not load more folders.')).toBeInTheDocument();
    expect(screen.getByText('alpha')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    expect(await screen.findByText('zeta')).toBeInTheDocument();
  });

  it('shows an empty map, a failure with a retry', async () => {
    let fail = true;
    codeMapServer({
      [MODULES_ROUTE]: () =>
        fail ? problem(500, 'internal', 'boom') : answer({ modules: [], more: false, next: null }),
    });
    renderApp(FOLDERS);

    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Could not load the folders.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    expect(await screen.findByText('The map holds no files.')).toBeInTheDocument();
  });

  it('opens the outline of a folder when it is chosen', async () => {
    const api = codeMapServer({
      [OUTLINE_ROUTE]: () =>
        answer({
          outline: folderOutline(
            [{ name: 'a.rs', folder: false, files: 1, symbols: 3, language: 'rust' }],
            {
              path: 'src',
            },
          ),
        }),
    });
    const { router } = renderApp(FOLDERS);

    await userEvent.click(await screen.findByRole('button', { name: /^src/ }));

    expect(await screen.findByText('a.rs')).toBeInTheDocument();
    expect(search(router).get('ct')).toBe('outline');
    expect(search(router).get('cp')).toBe('src');
    expect(params(api.requests(OUTLINE_ROUTE)[0]).get('path')).toBe('src');
    expect(screen.getByRole('tab', { name: 'Outline' })).toHaveAttribute('aria-selected', 'true');
  });
});

describe('the symbol search', () => {
  it('searches after the typing stops and keeps the text in the address', async () => {
    const api = codeMapServer({
      [SYMBOLS_ROUTE]: () =>
        answer({ symbols: [symbol({ qualifiedName: 'arches::run', line: 30 })], more: false }),
    });
    const { router } = renderApp(FOLDERS);

    await userEvent.click(await screen.findByRole('tab', { name: 'Search' }));
    expect(screen.getByText('Search the symbols of this repository.')).toBeInTheDocument();
    await userEvent.type(screen.getByRole('searchbox', { name: 'Search symbols' }), 'run');

    const row = await screen.findByRole('button', { name: /arches::run/ });
    expect(within(row).getByText('src/lib.rs:30')).toBeInTheDocument();
    expect(within(row).getByText('fn build()')).toBeInTheDocument();
    expect(search(router).get('cq')).toBe('run');
    expect(search(router).get('ct')).toBe('search');
    expect(api.requests(SYMBOLS_ROUTE)).toHaveLength(1);
    expect(params(api.requests(SYMBOLS_ROUTE)[0]).get('q')).toBe('run');
    expect(params(api.requests(SYMBOLS_ROUTE)[0]).get('limit')).toBe('200');
  });

  it('says when nothing matches and when more match than are shown', async () => {
    codeMapServer({ [SYMBOLS_ROUTE]: () => answer({ symbols: [], more: false }) });
    renderApp(`${CODE}&ct=search&cq=zzz`);

    expect(await screen.findByText('No symbol matches "zzz".')).toBeInTheDocument();
  });

  it('notes that more symbols match than the answer holds', async () => {
    codeMapServer({ [SYMBOLS_ROUTE]: () => answer({ symbols: [symbol()], more: true }) });
    renderApp(`${CODE}&ct=search&cq=b`);

    expect(
      await screen.findByText('More than 200 symbols match; narrow the search to see the rest.'),
    ).toBeInTheDocument();
  });

  it('shows a failed search with a retry', async () => {
    let fail = true;
    codeMapServer({
      [SYMBOLS_ROUTE]: () =>
        fail ? problem(500, 'internal', 'boom') : answer({ symbols: [symbol()], more: false }),
    });
    renderApp(`${CODE}&ct=search&cq=b`);

    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Could not load the symbols.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    expect(await screen.findByRole('button', { name: /arches::build/ })).toBeInTheDocument();
  });

  it('cuts the text of a search at the length the daemon takes', async () => {
    codeMapServer();
    renderApp(`${CODE}&ct=search`);

    const box = await screen.findByRole('searchbox', { name: 'Search symbols' });
    await userEvent.click(box);
    await userEvent.paste('x'.repeat(260));

    expect(box).toHaveValue('x'.repeat(200));
  });

  it('keeps what is typed while an older text of the search is still being applied', async () => {
    codeMapServer();
    const { router } = renderApp(`${CODE}&ct=search`);

    const box = await screen.findByRole('searchbox', { name: 'Search symbols' });
    await userEvent.type(box, 'ru');
    await waitFor(() => {
      expect(search(router).get('cq')).toBe('ru');
    });
    await userEvent.type(box, 'n');

    expect(box).toHaveValue('run');
    await waitFor(() => {
      expect(search(router).get('cq')).toBe('run');
    });
    expect(box).toHaveValue('run');
  });

  it('takes the text of another address, such as the back button brings', async () => {
    codeMapServer();
    const { router } = renderApp(`${CODE}&ct=search&cq=first`);

    const box = await screen.findByRole('searchbox', { name: 'Search symbols' });
    await act(async () => {
      await router.navigate(`${CODE}&ct=search&cq=second`);
    });

    expect(box).toHaveValue('second');
  });

  it('selects a symbol into the address and shows its references', async () => {
    const api = codeMapServer({
      [SYMBOLS_ROUTE]: () => answer({ symbols: [symbol()], more: false }),
    });
    const { router } = renderApp(`${CODE}&ct=search&cq=build`);

    const row = await screen.findByRole('button', { name: /arches::build/ });
    await userEvent.click(row);

    expect(search(router).get('cs')).toBe('src/lib.rs:10');
    expect(row).toHaveAttribute('aria-current', 'true');
    expect(await screen.findByRole('heading', { name: 'References' })).toBeInTheDocument();
    expect(params(api.requests(DEPS_ROUTE)[0]).get('symbol')).toBe('src/lib.rs:10');
    // the back button takes the selection back
    await act(async () => {
      await router.navigate(-1);
    });
    expect(search(router).has('cs')).toBe(false);
  });
});

describe('the outline', () => {
  const FILE = {
    kind: 'file',
    path: 'src/lib.rs',
    entries: [],
    more: false,
    next: null,
    others: 0,
    symbols: [
      {
        id: 1,
        kind: 'struct',
        name: 'Arch',
        parent: null,
        signature: 'struct Arch',
        startLine: 3,
        endLine: 30,
      },
      {
        id: 2,
        kind: 'method',
        name: 'open',
        parent: 1,
        signature: 'fn open(&self)',
        startLine: 5,
        endLine: 9,
      },
    ],
  } as const;

  it('lists the files and folders of a folder, with a way back up', async () => {
    codeMapServer({
      [OUTLINE_ROUTE]: () =>
        answer({
          outline: folderOutline(
            [
              { name: 'inner', folder: true, files: 2, symbols: 5, language: null },
              { name: 'a.rs', folder: false, files: 1, symbols: 3, language: 'rust' },
            ],
            { path: 'src/deep' },
          ),
        }),
    });
    const { router } = renderApp(`${CODE}&ct=outline&cp=src/deep`);

    const list = await screen.findByRole('list', { name: 'Files and folders' });
    expect(within(list).getByText('inner/')).toBeInTheDocument();
    expect(within(list).getByText('2 files, 5 symbols')).toBeInTheDocument();
    expect(within(list).getByText('rust')).toBeInTheDocument();
    const trail = screen.getByRole('navigation', { name: 'Path' });
    expect(within(trail).getByRole('button', { name: 'deep' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    await userEvent.click(within(list).getByRole('button', { name: /inner/ }));
    expect(search(router).get('cp')).toBe('src/deep/inner');
  });

  it('goes up to a folder above with the trail of the path', async () => {
    codeMapServer();
    const { router } = renderApp(`${CODE}&ct=outline&cp=src/deep`);

    const trail = await screen.findByRole('navigation', { name: 'Path' });
    await userEvent.click(within(trail).getByRole('button', { name: 'src' }));

    expect(search(router).get('cp')).toBe('src');
  });

  it('keeps the entries read and offers a retry when a later page of a folder fails', async () => {
    let fail = true;
    codeMapServer({
      [OUTLINE_ROUTE]: (request) => {
        if (params(request).get('after') === null) {
          return answer({
            outline: folderOutline(
              [{ name: 'a.rs', folder: false, files: 1, symbols: 3, language: 'rust' }],
              { more: true, next: 'c1' },
            ),
          });
        }
        return fail
          ? problem(500, 'internal', 'boom')
          : answer({
              outline: folderOutline([
                { name: 'z.rs', folder: false, files: 1, symbols: 1, language: 'rust' },
              ]),
            });
      },
    });
    renderApp(`${CODE}&ct=outline&cp=src`);

    await userEvent.click(await screen.findByRole('button', { name: 'Load more' }));
    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Could not load more entries.')).toBeInTheDocument();
    expect(screen.getByText('a.rs')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    expect(await screen.findByText('z.rs')).toBeInTheDocument();
  });

  it('lists the symbols of a file and selects one by path and line', async () => {
    codeMapServer({ [OUTLINE_ROUTE]: () => answer({ outline: FILE }) });
    const { router } = renderApp(`${CODE}&ct=outline&cp=src/lib.rs`);

    const list = await screen.findByRole('list', { name: 'Symbols' });
    expect(within(list).getByText('struct Arch')).toBeInTheDocument();
    await userEvent.click(within(list).getByRole('button', { name: /fn open/ }));

    expect(search(router).get('cs')).toBe('src/lib.rs:5');
  });

  it('opens a path typed into the form', async () => {
    const api = codeMapServer();
    const { router } = renderApp(`${CODE}&ct=outline`);

    const field = await screen.findByRole('textbox', { name: 'Path' });
    await userEvent.clear(field);
    await userEvent.type(field, 'src/lib.rs');
    await userEvent.click(screen.getByRole('button', { name: 'Open' }));

    expect(search(router).get('cp')).toBe('src/lib.rs');
    await waitFor(() => {
      expect(
        api.requests(OUTLINE_ROUTE).some((request) => params(request).get('path') === 'src/lib.rs'),
      ).toBe(true);
    });
  });

  it('says the map has no such path', async () => {
    codeMapServer({
      [OUTLINE_ROUTE]: () => problem(404, 'code-path-unknown', 'no such path'),
    });
    renderApp(`${CODE}&ct=outline&cp=nope`);

    expect(
      await screen.findByText('The map has no such file, folder or symbol.'),
    ).toBeInTheDocument();
  });

  it('says a path with nothing in it holds no symbols', async () => {
    codeMapServer({
      [OUTLINE_ROUTE]: () => answer({ outline: { ...FILE, symbols: [] } }),
    });
    renderApp(`${CODE}&ct=outline&cp=src/lib.rs`);

    expect(await screen.findByText('Nothing is defined below this.')).toBeInTheDocument();
  });

  it('shows a failed outline with a retry', async () => {
    let fail = true;
    codeMapServer({
      [OUTLINE_ROUTE]: () => (fail ? problem(500, 'internal', 'boom') : answer({ outline: FILE })),
    });
    renderApp(`${CODE}&ct=outline&cp=src/lib.rs`);

    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Could not load the outline.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));

    expect(await screen.findByText('struct Arch')).toBeInTheDocument();
  });

  it('computes the path helpers', () => {
    expect(joinPath('.', 'src')).toBe('src');
    expect(joinPath('src', 'a.rs')).toBe('src/a.rs');
    expect(crumbs('src/deep').map((crumb) => crumb.path)).toEqual(['.', 'src', 'src/deep']);
    expect(crumbs('.')).toEqual([{ label: '.', path: '.' }]);
    expect(
      depthsOf([
        { id: 1, kind: 'struct', name: 'A', parent: null, signature: '', startLine: 1, endLine: 9 },
        { id: 2, kind: 'impl', name: 'A', parent: 1, signature: '', startLine: 2, endLine: 8 },
        { id: 3, kind: 'method', name: 'm', parent: 2, signature: '', startLine: 3, endLine: 4 },
        {
          id: 4,
          kind: 'function',
          name: 'f',
          parent: null,
          signature: '',
          startLine: 10,
          endLine: 12,
        },
      ]),
    ).toEqual([0, 1, 2, 0]);
  });
});

describe('the references of a symbol', () => {
  const SELECTED = `${CODE}&ct=search&cq=build&cs=src/lib.rs:10`;
  const byName = dependency({
    resolution: 'by-name',
    from: site({ id: 3, qualifiedName: 'arches::walk', line: 50 }),
    to: site({ id: 9, qualifiedName: 'other::build', path: 'src/other.rs', line: 4 }),
    line: 51,
  });
  const external = dependency({
    end: 'external',
    to: null,
    resolution: null,
    targetName: 'serde::Serialize',
    kind: 'imports',
  });
  const nameOnly = dependency({
    end: 'name-only',
    to: null,
    resolution: null,
    targetName: 'unknown_call',
  });
  const unresolved = dependency({
    end: 'unmatched',
    to: null,
    resolution: null,
    targetName: 'ghost_module',
  });
  const caller = dependency({
    end: 'name-only',
    to: null,
    resolution: null,
    from: site({ id: 7, qualifiedName: 'arches::guess', line: 70 }),
    targetName: 'build',
    line: 71,
  });

  function everything() {
    return codeMapServer({
      [DEPS_ROUTE]: () =>
        answer({
          result: deps({
            dependencies: [dependency(), byName, external, nameOnly, unresolved],
            nameOnly: [caller],
          }),
        }),
    });
  }

  it('keeps exact, external, name-only, unresolved and by-name references visibly apart', async () => {
    everything();
    const { container } = renderApp(SELECTED);

    const panel = await screen.findByRole('heading', { name: 'References' });
    expect(panel).toBeInTheDocument();
    await screen.findByText('Exact references');
    const sections = (id: string) =>
      Array.from(container.querySelectorAll<HTMLElement>(`[data-section="${id}"]`));
    expect(sections('exact')).toHaveLength(1);
    expect(sections('by-name')).toHaveLength(1);
    expect(sections('name-only-callers')).toHaveLength(1);
    expect(sections('name-only')).toHaveLength(1);
    expect(sections('external')).toHaveLength(1);
    expect(sections('unresolved')).toHaveLength(1);
    const exact = within(found(sections('exact')[0]));
    expect(exact.getByRole('button', { name: 'arches::build' })).toBeInTheDocument();
    expect(exact.queryByText('by name')).not.toBeInTheDocument();
    expect(within(found(sections('external')[0])).getByText('serde::Serialize')).toBeVisible();
    expect(within(found(sections('unresolved')[0])).getByText('ghost_module')).toBeVisible();
    expect(within(found(sections('name-only')[0])).getByText('unknown_call')).toBeVisible();
    // a name or an outside target leads nowhere
    expect(screen.queryByRole('button', { name: 'serde::Serialize' })).not.toBeInTheDocument();
  });

  it('marks the by-name and name-only references as not proven and the exact ones as proven', async () => {
    everything();
    const { container } = renderApp(SELECTED);

    await screen.findByText('Exact references');
    const byNameRow = found(container.querySelector<HTMLElement>('[data-section="by-name"]'));
    expect(byNameRow).toHaveClass('unproven');
    expect(within(byNameRow).getByText('by name')).toBeInTheDocument();
    expect(within(byNameRow).getByRole('button', { name: 'other::build' })).toBeInTheDocument();
    const callerRow = found(
      container.querySelector<HTMLElement>('[data-section="name-only-callers"]'),
    );
    expect(callerRow).toHaveClass('unproven');
    expect(within(callerRow).getByText('name only')).toBeInTheDocument();
    expect(container.querySelector('[data-section="exact"]')).not.toHaveClass('unproven');
    expect(container.querySelector('[data-section="external"]')).not.toHaveClass('unproven');
    const headings = screen.getAllByRole('heading', { level: 4 });
    const flagged = headings.filter(
      (heading) => within(heading).queryByText('Not proven') !== null,
    );
    expect(flagged.map((heading) => heading.textContent)).toEqual([
      'Matched by name only 1Not proven',
      'Name-only callers 1Not proven',
      'Name-only references 1Not proven',
    ]);
  });

  it('asks for the direction and depth chosen', async () => {
    const api = everything();
    renderApp(SELECTED);

    await screen.findByText('Exact references');
    await userEvent.click(screen.getByRole('radio', { name: 'Used by' }));

    await waitFor(() => {
      expect(
        api.requests(DEPS_ROUTE).some((request) => params(request).get('direction') === 'in'),
      ).toBe(true);
    });
    expect(params(api.requests(DEPS_ROUTE)[0]).get('direction')).toBe('both');
    expect(params(api.requests(DEPS_ROUTE)[0]).get('depth')).toBe('1');
  });

  it('follows a reference to the symbol it leads to', async () => {
    everything();
    const { router } = renderApp(SELECTED);

    await userEvent.click(
      found((await screen.findAllByRole('button', { name: 'arches::run' }))[0]),
    );

    expect(search(router).get('cs')).toBe('src/lib.rs:30');
  });

  it('offers more references when the answer was cut, up to the limit', async () => {
    const api = codeMapServer({
      [DEPS_ROUTE]: () => answer({ result: deps({ dependencies: [dependency()], more: true }) }),
    });
    renderApp(SELECTED);

    await userEvent.click(await screen.findByRole('button', { name: 'Show more references' }));

    expect(await screen.findByText('More than 200 references exist.')).toBeInTheDocument();
    expect(params(api.requests(DEPS_ROUTE).at(-1)).get('limit')).toBe('200');
  });

  it('lets the person pick one of several symbols that fit', async () => {
    codeMapServer({
      [DEPS_ROUTE]: () =>
        answer({
          result: deps({
            outcome: 'ambiguous',
            symbol: null,
            candidates: [
              symbol({ id: 1, qualifiedName: 'a::build', path: 'src/a.rs', line: 2 }),
              symbol({ id: 2, qualifiedName: 'b::build', path: 'src/b.rs', line: 8 }),
            ],
          }),
        }),
    });
    const { router } = renderApp(SELECTED);

    const list = await screen.findByRole('list', { name: 'Candidates' });
    await userEvent.click(within(list).getByRole('button', { name: /b::build/ }));

    expect(search(router).get('cs')).toBe('src/b.rs:8');
  });

  it('picks a candidate by its id when several symbols of one name start on one line', async () => {
    const twin = (id: number) =>
      symbol({ id, qualifiedName: 'a::build', path: 'src/a.rs', line: 2 });
    const api = codeMapServer({
      [DEPS_ROUTE]: (request) =>
        params(request).get('id') === '2'
          ? answer({ result: deps({ symbol: twin(2) }) })
          : answer({
              result: deps({ outcome: 'ambiguous', symbol: null, candidates: [twin(1), twin(2)] }),
            }),
    });
    const { router } = renderApp(SELECTED);

    const list = await screen.findByRole('list', { name: 'Candidates' });
    const buttons = within(list).getAllByRole('button');
    expect(buttons).toHaveLength(2);
    await userEvent.click(found(buttons[1]));

    expect(search(router).get('cs')).toBe('src/a.rs:2');
    expect(search(router).get('ci')).toBe('2');
    expect(await screen.findByText('No references.')).toBeInTheDocument();
    expect(screen.queryByRole('list', { name: 'Candidates' })).not.toBeInTheDocument();
    const asked = params(api.requests(DEPS_ROUTE).at(-1));
    expect([asked.get('symbol'), asked.get('id')]).toEqual(['src/a.rs:2', '2']);
  });

  it('drops the pick of a symbol once another one is chosen', async () => {
    everything();
    const { router } = renderApp(`${SELECTED.replace('src/lib.rs:10', 'src/a.rs:2')}&ci=2`);

    await userEvent.click(
      found((await screen.findAllByRole('button', { name: 'arches::run' }))[0]),
    );

    expect(search(router).get('cs')).toBe('src/lib.rs:30');
    expect(search(router).has('ci')).toBe(false);
  });

  it('puts a step behind a by-name step into a section of unproven references', async () => {
    codeMapServer({
      [DEPS_ROUTE]: () =>
        answer({
          result: deps({
            dependencies: [
              dependency({ resolution: 'by-name', proven: false }),
              dependency({
                depth: 2,
                from: site({ id: 5, qualifiedName: 'other::helper', line: 3 }),
                to: site({ id: 6, qualifiedName: 'other::leaf', line: 8 }),
                proven: false,
              }),
              dependency({ depth: 2, from: site({ id: 7, qualifiedName: 'other::sure' }) }),
            ],
          }),
        }),
    });
    const { container } = renderApp(SELECTED);

    await screen.findByText('Behind a by-name step');
    const behind = found(container.querySelector<HTMLElement>('[data-section="after-by-name"]'));
    expect(behind).toHaveClass('unproven');
    expect(within(behind).getByText('via by-name step')).toBeInTheDocument();
    expect(within(behind).getByRole('button', { name: 'other::leaf' })).toBeInTheDocument();
    const exact = found(container.querySelector<HTMLElement>('[data-section="exact"]'));
    expect(exact).not.toHaveClass('unproven');
    expect(within(exact).getByRole('button', { name: 'other::sure' })).toBeInTheDocument();
    expect(within(exact).queryByRole('button', { name: 'other::leaf' })).not.toBeInTheDocument();
  });

  it('says the symbol is unknown, as an outcome and as an error', async () => {
    codeMapServer({
      [DEPS_ROUTE]: () => answer({ result: deps({ outcome: 'unknown', symbol: null }) }),
    });
    const first = renderApp(SELECTED);
    expect(await screen.findByText('The map has no such symbol.')).toBeInTheDocument();
    first.unmount();

    codeMapServer({
      [DEPS_ROUTE]: () => problem(404, 'code-symbol-unknown', 'no such symbol'),
    });
    renderApp(SELECTED);
    expect(
      await screen.findByText(/It may have changed since the link was made/),
    ).toBeInTheDocument();
  });

  it('says nothing refers to a symbol that stands alone', async () => {
    codeMapServer();
    renderApp(SELECTED);

    expect(await screen.findByText('No references.')).toBeInTheDocument();
  });

  it('shows failed references with a retry and closes with the close button', async () => {
    let fail = true;
    codeMapServer({
      [DEPS_ROUTE]: () => (fail ? problem(500, 'internal', 'boom') : answer({ result: deps() })),
    });
    const { router } = renderApp(SELECTED);

    const alert = await screen.findByRole('alert');
    expect(within(alert).getByText('Could not load the references.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(alert).getByRole('button', { name: 'Try again' }));
    expect(await screen.findByText('No references.')).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'Close references' }));
    expect(search(router).has('cs')).toBe(false);
    expect(screen.queryByRole('heading', { name: 'References' })).not.toBeInTheDocument();
  });
});

describe('the address', () => {
  it('restores the repository, tab, text and symbol from a link', async () => {
    codeMapServer({
      [SYMBOLS_ROUTE]: () => answer({ symbols: [symbol()], more: false }),
    });
    renderApp(`${CODE}&repo=arches&ct=search&cq=build&cs=src/lib.rs:10`);

    expect(await screen.findByRole('searchbox', { name: 'Search symbols' })).toHaveValue('build');
    expect(screen.getByRole('tab', { name: 'Search' })).toHaveAttribute('aria-selected', 'true');
    expect(await screen.findByRole('button', { name: /arches::build/ })).toHaveAttribute(
      'aria-current',
      'true',
    );
    expect(await screen.findByRole('heading', { name: 'References' })).toBeInTheDocument();
  });

  it('opens the first repository for an address that names none that exists', async () => {
    codeMapServer();
    renderApp(`${CODE}&repo=gone`);

    expect(await screen.findByText('Ready')).toBeInTheDocument();
  });
});

describe('the Memory page views', () => {
  it('offers the code view only for a project and switches with the address', async () => {
    codeMapServer();
    const general = renderApp('/memory');
    expect(await screen.findByRole('button', { name: /Use pnpm/ })).toBeInTheDocument();
    expect(screen.queryByRole('radiogroup', { name: 'Memory view' })).not.toBeInTheDocument();
    general.unmount();

    const { router } = renderApp('/memory?project=ARC');
    await userEvent.click(await screen.findByRole('radio', { name: 'Code' }));

    expect(await screen.findByText('Ready')).toBeInTheDocument();
    expect(search(router).get('view')).toBe('code');
    expect(screen.getByRole('button', { name: 'New entry' })).toBeDisabled();
    await userEvent.click(screen.getByRole('radio', { name: 'Entries' }));
    expect(await screen.findByRole('button', { name: /Use pnpm/ })).toBeInTheDocument();
    expect(search(router).has('view')).toBe(false);
  });

  it('leaves the code view when General is chosen', async () => {
    codeMapServer();
    const { router } = renderApp(`${CODE}&cq=run`);

    await screen.findByText('Ready');
    await userEvent.click(screen.getByRole('button', { name: /General/ }));

    expect(await screen.findByRole('button', { name: /Use pnpm/ })).toBeInTheDocument();
    expect(search(router).has('view')).toBe(false);
    expect(search(router).has('cq')).toBe(false);
    expect(search(router).has('project')).toBe(false);
  });

  it('ignores the code view for General', async () => {
    codeMapServer();
    renderApp('/memory?view=code');

    expect(await screen.findByRole('button', { name: /Use pnpm/ })).toBeInTheDocument();
    expect(screen.queryByText('Ready')).not.toBeInTheDocument();
  });
});

describe('long lists', () => {
  it('draws only the folders in view of a long list and counts them all', async () => {
    // jsdom lays nothing out: the window is 400 pixels high and a row 72
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.classList.contains('cm-window') ? 400 : 0;
    });
    vi.spyOn(HTMLElement.prototype, 'offsetHeight', 'get').mockImplementation(function (
      this: HTMLElement,
    ) {
      return this.tagName === 'LI' ? 72 : 0;
    });
    const total = 200;
    codeMapServer({
      [MODULES_ROUTE]: () =>
        answer({
          modules: Array.from({ length: total }, (_, at) => module({ folder: `dir${String(at)}` })),
          more: false,
          next: null,
        }),
    });
    renderApp(FOLDERS);

    const list = await screen.findByRole('list', { name: 'Folders' });
    const drawn = await within(list).findAllByRole('listitem');
    expect(drawn.length).toBeLessThan(total);
    expect(drawn[0]).toHaveAttribute('aria-setsize', String(total));
    expect(drawn[0]).toHaveAttribute('aria-posinset', '1');
  });

  it('draws a short list whole', async () => {
    codeMapServer({
      [MODULES_ROUTE]: () =>
        answer({
          modules: Array.from({ length: 10 }, (_, at) => module({ folder: `dir${String(at)}` })),
          more: false,
          next: null,
        }),
    });
    renderApp(FOLDERS);

    const list = await screen.findByRole('list', { name: 'Folders' });
    expect(within(list).getAllByRole('listitem')).toHaveLength(10);
  });
});
