import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fakeApi, json, problem, type Handler } from '../../../test/fakeApi';
import { renderApp } from '../../../test/renderApp';
import { choose } from '../../../test/select';
import type { MemoryDiscovery, MemoryImport, MemorySource, MemorySync } from './queries';

const LIST = 'GET /api/v1/memory/sources';
const ID = '0192f7c4-0000-7000-8000-000000000001';

function source(overrides: Partial<MemorySource> = {}): MemorySource {
  return {
    id: ID,
    kind: 'doc-repo',
    path: '/home/anna/docs',
    scope: 'global',
    projectId: null,
    projectKey: null,
    boardId: null,
    entries: { active: 0, archived: 0 },
    lastSyncedAt: null,
    lastError: null,
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    ...overrides,
  };
}

function found(overrides: Partial<MemoryDiscovery> = {}): MemoryDiscovery {
  return {
    origin: 'repository-claude-md',
    from: null,
    enabled: true,
    found: true,
    counted: true,
    pendingProjects: [],
    ...overrides,
  };
}

function sync(overrides: Partial<MemorySync> = {}): MemorySync {
  return {
    added: 2,
    updated: 1,
    unchanged: 3,
    archived: 0,
    restored: 0,
    skipped: 0,
    skippedSecrets: 0,
    truncated: false,
    source: source({ lastSyncedAt: 1_764_411_300_123 }),
    ...overrides,
  };
}

async function section() {
  return within(await screen.findByRole('region', { name: 'Memory sources' }));
}

const PROJECTS = 'GET /api/v1/projects';
const BOARDS = 'GET /api/v1/boards';

// The handlers the import dialog needs for its target choices, with those of the test.
function importApi(handlers: Record<string, Handler>): Record<string, Handler> {
  return {
    [LIST]: () => json(200, { items: [] }),
    [PROJECTS]: () =>
      json(200, {
        items: [{ id: 'p1', key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 }],
      }),
    [BOARDS]: () =>
      json(200, {
        items: [
          {
            id: 'b1',
            name: 'Main',
            projectId: 'p1',
            projectKey: 'ARC',
            ownerId: 'u1',
            ownerName: 'Anna',
            dispatchEnabled: false,
            openTickets: 0,
            createdAt: 1,
            updatedAt: 1,
            version: 1,
          },
        ],
      }),
    ...handlers,
  };
}

function markdown(name: string, text = 'body', path?: string, lastModified = 1): File {
  const file = new File([text], name, { type: 'text/markdown', lastModified });
  // jsdom has no webkitRelativePath; browsers give an empty string for a plain file
  Object.defineProperty(file, 'webkitRelativePath', { value: path ?? '' });
  return file;
}

// Opens the import dialog and chooses the target; null leaves the choice open.
async function openImport(
  panel: Awaited<ReturnType<typeof section>>,
  target: string | null = 'As in the file',
) {
  await userEvent.click(await panel.findByRole('button', { name: 'Import Markdown' }));
  const dialog = within(await screen.findByRole('dialog', { name: 'Import Markdown' }));
  if (target !== null) await choose(dialog.getByRole('combobox', { name: 'Target' }), target);
  return dialog;
}

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('MemorySourcesSection', () => {
  it('says so when there are no sources', async () => {
    fakeApi({ [LIST]: () => json(200, { items: [] }) });
    renderApp('/settings#memory-sources');
    const panel = await section();
    expect(await panel.findByText('No memory sources yet.')).toBeInTheDocument();
  });

  it('lists sources with kind, path, scope, last sync and last error', async () => {
    fakeApi({
      [LIST]: () =>
        json(200, {
          items: [
            source({
              scope: 'project',
              projectId: 'p1',
              projectKey: 'ARC',
              lastSyncedAt: 1_764_411_300_123,
              lastError: '3 files skipped: too large, not plain text or not valid entries.',
            }),
            source({
              id: 'b',
              kind: 'claude-md',
              path: '/home/anna/CLAUDE.md',
              lastError: 'the path does not exist',
            }),
          ],
        }),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    const [docs, claude] = await panel.findAllByRole('listitem');
    expect(docs).toHaveTextContent('/home/anna/docs');
    expect(docs).toHaveTextContent('Folder of Markdown docs');
    expect(docs).toHaveTextContent('Project ARC');
    expect(docs).toHaveTextContent(/Synced .*2025/);
    expect(docs).toHaveTextContent('3 files skipped');
    expect(claude).toHaveTextContent('CLAUDE.md file');
    expect(claude).toHaveTextContent('Everywhere');
    expect(claude).toHaveTextContent('Not synced yet');
    expect(claude).toHaveTextContent('Last sync: the path does not exist');
  });

  it('shows where a discovered source comes from, its counts and its switch', async () => {
    fakeApi({
      [LIST]: () =>
        json(200, {
          items: [
            source({
              kind: 'claude-md',
              path: '/home/anna/.claude/CLAUDE.md',
              discovery: found({ origin: 'user-claude-md' }),
              entries: { active: 2, archived: 0 },
            }),
            source({
              id: 'b',
              kind: 'claude-md',
              path: '/work/arches/CLAUDE.md',
              scope: 'project',
              projectKey: 'ARC',
              discovery: found(),
              entries: { active: 1, archived: 3 },
            }),
            source({
              id: 'c',
              kind: 'claude-md',
              path: '/work/doc/Rules.md',
              discovery: found({ origin: 'import', from: '/work/arches/CLAUDE.md' }),
            }),
            source({
              id: 'd',
              kind: 'claude-memory',
              path: '/home/anna/.claude/projects/arches/memory',
              discovery: found({ origin: 'claude-memory' }),
            }),
            source({
              id: 'e',
              kind: 'doc-repo',
              path: '/work/arches/.remember',
              discovery: found({ origin: 'remember' }),
            }),
            source({
              id: 'f',
              kind: 'skills',
              path: '/work/arches/.claude/skills',
              discovery: found({ origin: 'skills' }),
            }),
          ],
        }),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    const [user, repository, imported, memory, remember, skills] =
      await panel.findAllByRole('listitem');
    expect(user).toHaveTextContent('Your CLAUDE.md');
    expect(user).toHaveTextContent('2 active');
    expect(repository).toHaveTextContent('CLAUDE.md in a repository');
    expect(repository).toHaveTextContent('Project ARC');
    expect(repository).toHaveTextContent('1 active, 3 archived');
    expect(imported).toHaveTextContent('Imported by CLAUDE.md');
    expect(memory).toHaveTextContent('Claude Code memory folder');
    expect(remember).toHaveTextContent('.remember folder');
    expect(skills).toHaveTextContent('Claude Code skills folder');
    expect(
      panel.getByRole('switch', { name: 'Use this source /home/anna/.claude/CLAUDE.md' }),
    ).toBeChecked();
  });

  it('switches a discovered source off and on and sends the choice', async () => {
    let enabled = true;
    const api = fakeApi({
      [LIST]: () =>
        json(200, {
          items: [
            source({
              kind: 'claude-md',
              path: '/work/arches/CLAUDE.md',
              discovery: found({ enabled }),
              entries: enabled ? { active: 1, archived: 0 } : { active: 0, archived: 1 },
            }),
          ],
        }),
      [`PUT /api/v1/memory/sources/${ID}/enabled`]: async (request) => {
        enabled = ((await request.json()) as { enabled: boolean }).enabled;
        return json(
          200,
          source({
            kind: 'claude-md',
            path: '/work/arches/CLAUDE.md',
            discovery: found({ enabled }),
          }),
        );
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    const toggle = await panel.findByRole('switch', {
      name: 'Use this source /work/arches/CLAUDE.md',
    });
    await userEvent.click(toggle);
    expect(
      await panel.findByText(/Switched off: its entries are archived, except ones you restored/),
    ).toBeInTheDocument();
    expect(panel.getByRole('switch', { name: /Use this source/ })).not.toBeChecked();
    expect(panel.getByRole('button', { name: /Sync now/ })).toBeDisabled();
    expect(panel.getByRole('listitem')).toHaveTextContent('0 active, 1 archived');
    await userEvent.click(panel.getByRole('switch', { name: /Use this source/ }));
    await waitFor(() => {
      expect(panel.getByRole('switch', { name: /Use this source/ })).toBeChecked();
    });
    const bodies = await Promise.all(
      api.requests(`PUT /api/v1/memory/sources/${ID}/enabled`).map((r) => r.clone().json()),
    );
    expect(bodies).toEqual([{ enabled: false }, { enabled: true, approve: [] }]);
  });

  it('says which projects an import from outside waits for', async () => {
    fakeApi({
      [LIST]: () =>
        json(200, {
          items: [
            source({
              kind: 'claude-md',
              path: '/work/doc/Rules.md',
              discovery: found({
                origin: 'import',
                enabled: false,
                pendingProjects: ['ARC', 'BRA'],
              }),
            }),
          ],
        }),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    expect(
      await panel.findByText('Imported from outside the repository of ARC, BRA; switch on to use.'),
    ).toBeInTheDocument();
  });

  it('lets the person approve a project that waits for a source that is on', async () => {
    const api = fakeApi({
      [LIST]: () =>
        json(200, {
          items: [
            source({
              kind: 'claude-md',
              path: '/work/arches/CLAUDE.md',
              discovery: found({ pendingProjects: ['BRA'] }),
            }),
          ],
        }),
      [`PUT /api/v1/memory/sources/${ID}/enabled`]: () =>
        json(200, source({ kind: 'claude-md', discovery: found() })),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    expect(
      await panel.findByText(/Also imported from outside the repository of BRA/),
    ).toBeInTheDocument();
    await userEvent.click(panel.getByRole('button', { name: 'Approve' }));
    await waitFor(() => {
      expect(api.requests(`PUT /api/v1/memory/sources/${ID}/enabled`)).toHaveLength(1);
    });
    const bodies = await Promise.all(
      api.requests(`PUT /api/v1/memory/sources/${ID}/enabled`).map((r) => r.clone().json()),
    );
    expect(bodies).toEqual([{ enabled: true, approve: ['BRA'] }]);
  });

  it('says that a source only waiting projects import is not used by anyone', async () => {
    fakeApi({
      [LIST]: () =>
        json(200, {
          items: [
            source({
              kind: 'claude-md',
              path: '/work/arches/docs/x.md',
              discovery: found({ origin: 'import', counted: false, pendingProjects: ['BRA'] }),
            }),
          ],
        }),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    expect(
      await panel.findByText(
        'Not used: only imported from outside the repository of BRA; approve to use it there.',
      ),
    ).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Approve' })).toBeInTheDocument();
  });

  it('sends the waiting projects it showed when the person switches a source on', async () => {
    const api = fakeApi({
      [LIST]: () =>
        json(200, {
          items: [
            source({
              kind: 'claude-md',
              path: '/doc/Rules.md',
              discovery: found({
                origin: 'import',
                enabled: false,
                counted: false,
                pendingProjects: ['ARC', 'BRA'],
              }),
            }),
          ],
        }),
      [`PUT /api/v1/memory/sources/${ID}/enabled`]: () =>
        json(200, source({ kind: 'claude-md', discovery: found() })),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('switch', { name: /Use this source/ }));
    await waitFor(() => {
      expect(api.requests(`PUT /api/v1/memory/sources/${ID}/enabled`)).toHaveLength(1);
    });
    const bodies = await Promise.all(
      api.requests(`PUT /api/v1/memory/sources/${ID}/enabled`).map((r) => r.clone().json()),
    );
    expect(bodies).toEqual([{ enabled: true, approve: ['ARC', 'BRA'] }]);
  });

  it('shows that the switch is updating while the request runs', async () => {
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    fakeApi({
      [LIST]: () => json(200, { items: [source({ kind: 'claude-md', discovery: found() })] }),
      [`PUT /api/v1/memory/sources/${ID}/enabled`]: async () => {
        await gate;
        return json(200, source({ kind: 'claude-md', discovery: found({ enabled: false }) }));
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('switch', { name: /Use this source/ }));
    expect(await panel.findByText('Updating...')).toBeInTheDocument();
    release();
    await waitFor(() => {
      expect(panel.queryByText('Updating...')).toBeNull();
    });
  });

  it('shows why a switch failed', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [source({ kind: 'claude-md', discovery: found() })] }),
      [`PUT /api/v1/memory/sources/${ID}/enabled`]: () =>
        problem(403, 'decision-needs-person', 'person only'),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('switch', { name: /Use this source/ }));
    expect(await panel.findByText('Only the person in the app can do this.')).toBeInTheDocument();
  });

  it('offers to delete a discovered source only once its file is gone', async () => {
    fakeApi({
      [LIST]: () =>
        json(200, {
          items: [
            source({
              id: 'a',
              kind: 'claude-md',
              path: '/work/here/CLAUDE.md',
              discovery: found(),
            }),
            source({
              id: 'b',
              kind: 'claude-md',
              path: '/work/gone/CLAUDE.md',
              discovery: found({ found: false }),
              entries: { active: 0, archived: 1 },
            }),
          ],
        }),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await panel.findAllByRole('listitem');
    expect(panel.queryByRole('button', { name: 'Delete /work/here/CLAUDE.md' })).toBeNull();
    expect(panel.getByRole('button', { name: 'Delete /work/gone/CLAUDE.md' })).toBeInTheDocument();
    expect(panel.getByText(/Not found any more/)).toBeInTheDocument();
  });

  it('has no switch for a source added by hand', async () => {
    fakeApi({ [LIST]: () => json(200, { items: [source()] }) });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await panel.findByRole('listitem');
    expect(panel.queryByRole('switch')).toBeNull();
    expect(panel.getByRole('button', { name: 'Delete /home/anna/docs' })).toBeInTheDocument();
  });

  it('searches for sources on demand and tells what it found', async () => {
    const api = fakeApi({
      [LIST]: () => json(200, { items: [] }),
      'POST /api/v1/memory/sources/discover': () =>
        json(200, {
          found: 7,
          added: 5,
          missing: 1,
          skipped: [{ path: '/home/anna/.claude/CLAUDE.md', reason: 'link' }],
        }),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Find sources' }));
    expect(
      await screen.findByText('Search done: 7 found, 5 new, 1 gone, 1 skipped: 1 link.'),
    ).toBeInTheDocument();
    expect(api.requests('POST /api/v1/memory/sources/discover')).toHaveLength(1);
  });

  it('counts the skipped places by reason', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [] }),
      'POST /api/v1/memory/sources/discover': () =>
        json(200, {
          found: 2,
          added: 0,
          missing: 0,
          skipped: [
            { path: '/tmp/a/memory', reason: 'temp' },
            { path: '/tmp/b/memory', reason: 'temp' },
            { path: '/home/anna/.claude/projects/c/memory', reason: 'empty' },
            { path: '/home/anna/.claude/CLAUDE.md', reason: 'link' },
          ],
        }),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Find sources' }));
    expect(
      await screen.findByText('Search done: 2 found, 0 new, 4 skipped: 2 temp, 1 empty, 1 link.'),
    ).toBeInTheDocument();
  });

  it('turns the search off and offers a reset when the saved switches are damaged', async () => {
    let damaged = true;
    const api = fakeApi({
      [LIST]: () =>
        json(200, {
          items: [source({ kind: 'claude-md', discovery: null })],
          discoveryDamaged: damaged,
        }),
      'POST /api/v1/memory/sources/discovery/reset': () => {
        damaged = false;
        return new Response(null, { status: 204 });
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    expect(
      await panel.findByText('Saved switches are damaged; Find sources is off.'),
    ).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Find sources' })).toBeDisabled();
    await userEvent.click(panel.getByRole('button', { name: 'Reset' }));
    // the dialog says that the switches are lost, and nothing is sent before the person confirms
    const dialog = await screen.findByRole('alertdialog', { name: 'Reset the saved switches' });
    expect(
      within(dialog).getByText(
        /Found sources are removed and found again; your switches are lost, so sources you switched off come back on/,
      ),
    ).toBeVisible();
    expect(within(dialog).getByText(/found sources stay as they are/)).toBeVisible();
    expect(api.requests('POST /api/v1/memory/sources/discovery/reset')).toHaveLength(0);
    await userEvent.click(within(dialog).getByRole('button', { name: 'Reset' }));
    await waitFor(() => {
      expect(panel.queryByText('Saved switches are damaged; Find sources is off.')).toBeNull();
    });
    expect(api.requests('POST /api/v1/memory/sources/discovery/reset')).toHaveLength(1);
    expect(panel.getByRole('button', { name: 'Find sources' })).toBeEnabled();
  });

  it('says when a search is running already', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [] }),
      'POST /api/v1/memory/sources/discover': () =>
        problem(409, 'memory-discovery-running', 'busy'),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Find sources' }));
    expect(
      await panel.findByText('A search for sources is running right now.'),
    ).toBeInTheDocument();
  });

  it('offers a retry when the list cannot be loaded', async () => {
    fakeApi({ [LIST]: () => problem(500, 'internal', 'broken') });
    renderApp('/settings#memory-sources');
    const panel = await section();
    expect(await panel.findByText('Could not load the memory sources.')).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Try again' })).toBeInTheDocument();
  });

  it('adds a source with kind, path and the scope of a project', async () => {
    let items: MemorySource[] = [];
    const api = fakeApi({
      [LIST]: () => json(200, { items }),
      [PROJECTS]: () =>
        json(200, {
          items: [{ id: 'p1', key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 }],
        }),
      [BOARDS]: () => json(200, { items: [] }),
      'POST /api/v1/memory/sources': async (request) => {
        const body = (await request.json()) as { kind: string; path: string };
        items = [source({ kind: body.kind as MemorySource['kind'], path: body.path })];
        return json(201, items[0]);
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Add source' }));
    const form = within(screen.getByRole('dialog', { name: 'Add source' }));
    await choose(form.getByRole('combobox', { name: 'Kind' }), 'CLAUDE.md file');
    await userEvent.type(form.getByRole('textbox', { name: 'Path' }), '/home/anna/CLAUDE.md');
    await choose(form.getByRole('combobox', { name: 'Scope' }), 'ARC - Arches');
    await userEvent.click(form.getByRole('button', { name: 'Add source' }));
    expect(await panel.findByText('/home/anna/CLAUDE.md')).toBeInTheDocument();
    const [request] = api.requests('POST /api/v1/memory/sources');
    expect(await request?.clone().json()).toEqual({
      kind: 'claude-md',
      path: '/home/anna/CLAUDE.md',
      scope: 'project',
      project: 'ARC',
    });
  });

  it('adds a folder of scripts and says what each file becomes', async () => {
    let items: MemorySource[] = [];
    const api = fakeApi({
      [LIST]: () => json(200, { items }),
      [PROJECTS]: () => json(200, { items: [] }),
      [BOARDS]: () => json(200, { items: [] }),
      'POST /api/v1/memory/sources': async (request) => {
        const body = (await request.json()) as { kind: string; path: string };
        items = [source({ kind: body.kind as MemorySource['kind'], path: body.path })];
        return json(201, items[0]);
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Add source' }));
    const form = within(screen.getByRole('dialog', { name: 'Add source' }));
    await choose(form.getByRole('combobox', { name: 'Kind' }), 'Script folders');
    expect(form.getByText(/doc tagged script, with its usage comment/)).toBeInTheDocument();
    await userEvent.type(form.getByRole('textbox', { name: 'Path' }), '/work/arches/scripts');
    await userEvent.click(form.getByRole('button', { name: 'Add source' }));
    expect(await panel.findByText('/work/arches/scripts')).toBeInTheDocument();
    const [request] = api.requests('POST /api/v1/memory/sources');
    expect(await request?.clone().json()).toMatchObject({ kind: 'scripts' });
    expect(panel.getByText('Script folders')).toBeInTheDocument();
  });

  it('shows a refused path at its field and a taken path as a message', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [] }),
      [PROJECTS]: () => json(200, { items: [] }),
      [BOARDS]: () => json(200, { items: [] }),
      'POST /api/v1/memory/sources': async (request) => {
        const body = (await request.json()) as { path: string };
        if (body.path === '//server/share') {
          return problem(422, 'memory-source-path-invalid', 'network paths are refused', [
            { field: 'path', message: 'network paths are refused; use a folder on this computer' },
          ]);
        }
        return problem(409, 'memory-source-exists', 'taken');
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Add source' }));
    const form = within(screen.getByRole('dialog', { name: 'Add source' }));
    const path = form.getByRole('textbox', { name: 'Path' });
    await userEvent.type(path, '//server/share');
    await userEvent.click(form.getByRole('button', { name: 'Add source' }));
    expect(
      await form.findByText('network paths are refused; use a folder on this computer'),
    ).toBeInTheDocument();
    expect(path).toHaveAttribute('aria-invalid', 'true');
    await userEvent.clear(path);
    await userEvent.type(path, '/home/anna/docs');
    await userEvent.click(form.getByRole('button', { name: 'Add source' }));
    expect(await form.findByText('There is already a source for this path.')).toBeInTheDocument();
  });

  it('syncs now and tells what the sync did', async () => {
    let calls = 0;
    const api = fakeApi({
      [LIST]: () =>
        json(200, {
          items: [calls === 0 ? source() : source({ lastSyncedAt: 1_764_411_300_123 })],
        }),
      [`POST /api/v1/memory/sources/${ID}/sync`]: () => {
        calls += 1;
        return json(200, sync({ archived: 1, skipped: 2 }));
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Sync now /home/anna/docs' }));
    expect(
      await screen.findByText('Synced: 2 added, 1 updated, 3 unchanged, 1 archived, 2 skipped.'),
    ).toBeInTheDocument();
    expect(api.requests(`POST /api/v1/memory/sources/${ID}/sync`)).toHaveLength(1);
    await waitFor(() => {
      expect(panel.getByRole('listitem')).toHaveTextContent(/Synced /);
    });
  });

  it('says when a source is being synced already', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [source()] }),
      [`POST /api/v1/memory/sources/${ID}/sync`]: () => problem(409, 'memory-sync-running', 'busy'),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Sync now /home/anna/docs' }));
    expect(await panel.findByText('This source is being synced right now.')).toBeInTheDocument();
  });

  it('asks before it deletes a source and sends its version', async () => {
    let items = [source({ version: 4 })];
    const api = fakeApi({
      [LIST]: () => json(200, { items }),
      [`DELETE /api/v1/memory/sources/${ID}`]: () => {
        items = [];
        return new Response(null, { status: 204 });
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Delete /home/anna/docs' }));
    const dialog = within(screen.getByRole('alertdialog'));
    expect(dialog.getByText(/entries made from it stay/)).toBeInTheDocument();
    expect(api.requests(`DELETE /api/v1/memory/sources/${ID}`)).toHaveLength(0);
    await userEvent.click(dialog.getByRole('button', { name: 'Delete' }));
    expect(await panel.findByText('No memory sources yet.')).toBeInTheDocument();
    const [request] = api.requests(`DELETE /api/v1/memory/sources/${ID}`);
    expect(new URL(request?.url ?? '').searchParams.get('version')).toBe('4');
  });

  it('keeps the source when the person cancels the delete', async () => {
    const api = fakeApi({ [LIST]: () => json(200, { items: [source()] }) });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Delete /home/anna/docs' }));
    await userEvent.click(
      within(screen.getByRole('alertdialog')).getByRole('button', { name: 'Cancel' }),
    );
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(api.requests(`DELETE /api/v1/memory/sources/${ID}`)).toHaveLength(0);
  });

  it('downloads the export with the key of the tab', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const create = vi.fn(() => 'blob:memory');
    vi.stubGlobal('URL', Object.assign(URL, { createObjectURL: create, revokeObjectURL: vi.fn() }));
    const click = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(() => undefined);
    const api = fakeApi({
      [LIST]: () => json(200, { items: [] }),
      'GET /api/v1/memory/export': () =>
        new Response(new Blob(['# NULLRADIX memory']), {
          status: 200,
          headers: { 'content-type': 'text/markdown; charset=utf-8' },
        }),
    });
    renderApp('/settings#memory-sources');
    const user = userEvent.setup({ advanceTimers: (ms) => vi.advanceTimersByTime(ms) });
    const panel = await section();
    await user.click(await panel.findByRole('button', { name: 'Export Markdown' }));
    await waitFor(() => {
      expect(click).toHaveBeenCalledTimes(1);
    });
    expect(api.requests('GET /api/v1/memory/export')).toHaveLength(1);
    expect(create).toHaveBeenCalledTimes(1);
    click.mockRestore();
    vi.useRealTimers();
  });

  it('shows why an export failed', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [] }),
      'GET /api/v1/memory/export': () => problem(500, 'internal', 'broken'),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Export Markdown' }));
    expect(await panel.findByText('Could not export the entries.')).toBeInTheDocument();
  });

  it('names the files a sync left out for a secret', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [source()] }),
      [`POST /api/v1/memory/sources/${ID}/sync`]: () => json(200, sync({ skippedSecrets: 2 })),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Sync now /home/anna/docs' }));
    expect(
      await screen.findByText('Synced: 2 added, 1 updated, 3 unchanged, 2 skipped for secrets.'),
    ).toBeInTheDocument();
  });

  it('says what an import left out for a secret', async () => {
    const done: MemoryImport = {
      added: 1,
      updated: 0,
      unchanged: 0,
      skipped: 0,
      skippedSecrets: 2,
    };
    fakeApi(importApi({ 'POST /api/v1/memory/import': () => json(200, done) }));
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel);
    await userEvent.upload(
      dialog.getByLabelText('Markdown files to import'),
      markdown('memory.md', 'text'),
    );
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(
      await panel.findByText(
        'Imported: 1 added, 0 updated, 0 unchanged, 0 skipped, 2 skipped for secrets.',
      ),
    ).toBeInTheDocument();
    expect(panel.getByText(/Entries skipped for secrets seem to hold/)).toBeInTheDocument();
  });

  it('imports a Markdown file with its name and shows the counts of the import', async () => {
    const done: MemoryImport = {
      added: 2,
      updated: 1,
      unchanged: 4,
      skipped: 1,
      skippedSecrets: 0,
    };
    let seen = '';
    let type = '';
    const api = fakeApi(
      importApi({
        'POST /api/v1/memory/import': async (request) => {
          seen = await request.text();
          type = request.headers.get('content-type') ?? '';
          return json(200, done);
        },
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel);
    await userEvent.upload(
      dialog.getByLabelText('Markdown files to import'),
      markdown('memory.md', '<!-- memory {} -->\nbody\n<!-- /memory -->'),
    );
    expect(dialog.getByText('1 file selected')).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(
      await panel.findByText('Imported: 2 added, 1 updated, 4 unchanged, 1 skipped.'),
    ).toBeInTheDocument();
    expect(panel.getByText(/Skipped entries were damaged/)).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(seen).toContain('<!-- memory {} -->');
    expect(type).toContain('text/markdown');
    const [request] = api.requests('POST /api/v1/memory/import');
    const query = new URL(request?.url ?? '').searchParams;
    expect(query.get('name')).toBe('memory.md');
    expect(query.has('scope')).toBe(false);
  });

  it('imports several files one after another and sums the reports', async () => {
    const reports: Record<string, MemoryImport> = {
      'a.md': { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 },
      'b.md': { added: 0, updated: 2, unchanged: 1, skipped: 0, skippedSecrets: 0 },
      'c.md': { added: 0, updated: 0, unchanged: 0, skipped: 1, skippedSecrets: 0 },
    };
    const api = fakeApi(
      importApi({
        'POST /api/v1/memory/import': (request) =>
          json(200, reports[new URL(request.url).searchParams.get('name') ?? '']),
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel);
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      markdown('a.md'),
      markdown('b.md'),
    ]);
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      markdown('b.md'),
      markdown('c.md'),
    ]);
    expect(dialog.getByText('3 files selected')).toBeInTheDocument();
    expect(dialog.getAllByRole('listitem').map((item) => item.textContent)).toEqual([
      'a.md',
      'b.md',
      'c.md',
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(
      await panel.findByText('Imported: 1 added, 2 updated, 1 unchanged, 1 skipped.'),
    ).toBeInTheDocument();
    const names = api
      .requests('POST /api/v1/memory/import')
      .map((request) => new URL(request.url).searchParams.get('name'));
    expect(names).toEqual(['a.md', 'b.md', 'c.md']);
  });

  it('shows how far a long import is', async () => {
    let release: () => void = () => undefined;
    const second = new Promise<void>((resolve) => {
      release = resolve;
    });
    let calls = 0;
    fakeApi(
      importApi({
        'POST /api/v1/memory/import': async () => {
          calls += 1;
          if (calls === 2) await second;
          return json(200, { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 });
        },
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel);
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      markdown('a.md'),
      markdown('b.md'),
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(await dialog.findByText('Importing 2 of 2')).toBeInTheDocument();
    expect(dialog.getByRole('status')).toHaveTextContent('Importing 2 of 2');
    expect(dialog.getByRole('button', { name: 'Import' })).toBeDisabled();
    expect(dialog.getByRole('combobox', { name: 'Target' })).toHaveAttribute(
      'aria-disabled',
      'true',
    );
    release();
    expect(await panel.findByText(/Imported: 2 added/)).toBeInTheDocument();
  });

  it('sends the chosen project, board or everywhere as the target scope', async () => {
    const api = fakeApi(
      importApi({
        'POST /api/v1/memory/import': () =>
          json(200, { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 }),
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const query = () =>
      Object.fromEntries(
        new URL(api.requests('POST /api/v1/memory/import').at(-1)?.url ?? '').searchParams,
      );
    for (const [label, expected] of [
      ['ARC - Arches', { scope: 'project', project: 'ARC', name: 'a.md' }],
      ['ARC / Main', { scope: 'board', board: 'b1', name: 'a.md' }],
      ['Everywhere', { scope: 'global', name: 'a.md' }],
    ] as const) {
      const dialog = await openImport(panel);
      await choose(dialog.getByRole('combobox', { name: 'Target' }), label);
      await userEvent.upload(dialog.getByLabelText('Markdown files to import'), markdown('a.md'));
      await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
      await waitFor(() => {
        expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      });
      expect(query()).toEqual(expected);
    }
  });

  it('keeps only Markdown files outside .git and node_modules from a folder', async () => {
    const api = fakeApi(
      importApi({
        'POST /api/v1/memory/import': () =>
          json(200, { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 }),
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel);
    await userEvent.upload(dialog.getByLabelText('Folder to import'), [
      markdown('a.md', 'x', 'docs/a.md'),
      markdown('b.md', 'x', 'docs/.git/b.md'),
      markdown('c.md', 'x', 'docs/node_modules/pkg/c.md'),
      markdown('notes.txt', 'x', 'docs/notes.txt'),
      markdown('d.MARKDOWN', 'x', 'docs/sub/d.MARKDOWN'),
      markdown('build.cmd', 'x', 'docs/build.cmd'),
      markdown('x.amd', 'x', 'docs/x.amd'),
    ]);
    expect(dialog.getByText('2 files selected')).toBeInTheDocument();
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(await panel.findByText(/Imported: 2 added/)).toBeInTheDocument();
    const names = api
      .requests('POST /api/v1/memory/import')
      .map((request) => new URL(request.url).searchParams.get('name'));
    expect(names).toEqual(['docs/a.md', 'docs/sub/d.MARKDOWN']);
  });

  it('keeps Import off until files and a target are chosen and clears the list', async () => {
    fakeApi(importApi({}));
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel, null);
    const importButton = dialog.getByRole('button', { name: 'Import' });
    expect(importButton).toBeDisabled();
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), markdown('a.md'));
    expect(importButton).toBeDisabled();
    await choose(dialog.getByRole('combobox', { name: 'Target' }), 'Everywhere');
    expect(importButton).toBeEnabled();
    await userEvent.click(dialog.getByRole('button', { name: 'Clear' }));
    expect(dialog.queryByText('1 file selected')).not.toBeInTheDocument();
    expect(importButton).toBeDisabled();
    expect(dialog.getByRole('status')).toBeEmptyDOMElement();
  });

  it('keeps files of one name from two folders apart and drops a file picked twice', async () => {
    fakeApi(importApi({}));
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel);
    const input = dialog.getByLabelText('Markdown files to import');
    await userEvent.upload(input, markdown('README.md', 'one', undefined, 1));
    await userEvent.upload(input, markdown('README.md', 'two!', undefined, 2));
    expect(dialog.getByText('2 files selected')).toBeInTheDocument();
    await userEvent.upload(input, markdown('README.md', 'one', undefined, 1));
    expect(dialog.getByText('2 files selected')).toBeInTheDocument();
    expect(dialog.getAllByRole('listitem')).toHaveLength(2);
  });

  it('goes on after a file fails and says how many failed and why', async () => {
    const api = fakeApi(
      importApi({
        'POST /api/v1/memory/import': (request) =>
          new URL(request.url).searchParams.get('name') === 'bad.md'
            ? problem(422, 'memory-import-invalid', 'the import is not UTF-8 text')
            : json(200, { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 }),
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel);
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      markdown('bad.md'),
      markdown('ok.md'),
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(
      await panel.findByText('Imported: 1 added, 0 updated, 0 unchanged, 0 skipped.'),
    ).toBeInTheDocument();
    expect(
      panel.getByText('1 of 2 files failed. First error: bad.md: The file is not UTF-8 text.'),
    ).toBeInTheDocument();
    expect(api.requests('POST /api/v1/memory/import')).toHaveLength(2);
  });

  it('counts a file over 64 MiB as failed without sending it', async () => {
    const api = fakeApi(
      importApi({
        'POST /api/v1/memory/import': () =>
          json(200, { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 }),
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel);
    const big = markdown('big.md');
    Object.defineProperty(big, 'size', { value: 64 * 1024 * 1024 + 1 });
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      big,
      markdown('ok.md'),
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(
      await panel.findByText(
        '1 of 2 files failed. First error: big.md: The file is larger than 64 MiB.',
      ),
    ).toBeInTheDocument();
    expect(api.requests('POST /api/v1/memory/import')).toHaveLength(1);
  });

  it('shows a refused target at its field, stops, and clears it on a new choice', async () => {
    const api = fakeApi(
      importApi({
        'POST /api/v1/memory/import': () =>
          problem(422, 'memory-scope-invalid', 'scope', [
            { field: 'project', message: 'there is no project ARC' },
          ]),
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel, 'ARC - Arches');
    const target = dialog.getByRole('combobox', { name: 'Target' });
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      markdown('a.md'),
      markdown('b.md'),
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    const message = await dialog.findByText('there is no project ARC');
    expect(target).toHaveAttribute('aria-invalid', 'true');
    expect(target.getAttribute('aria-describedby')).toContain(message.id);
    expect(api.requests('POST /api/v1/memory/import')).toHaveLength(1);
    expect(dialog.getByRole('button', { name: 'Import' })).toBeEnabled();
    await choose(target, 'Everywhere');
    expect(dialog.queryByText('there is no project ARC')).not.toBeInTheDocument();
    expect(target).not.toHaveAttribute('aria-invalid');
  });

  it('reports what went through before a refused target stopped the import', async () => {
    let calls = 0;
    const api = fakeApi(
      importApi({
        'POST /api/v1/memory/import': () => {
          calls += 1;
          return calls !== 2
            ? json(200, { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 })
            : problem(422, 'memory-scope-invalid', 'scope', [
                { field: 'board', message: 'there is no board' },
              ]);
        },
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel, 'ARC / Main');
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      markdown('a.md'),
      markdown('b.md'),
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(await dialog.findByText('there is no board')).toBeInTheDocument();
    expect(
      await panel.findByText('Imported: 1 added, 0 updated, 0 unchanged, 0 skipped.'),
    ).toBeInTheDocument();
    expect(dialog.getByText('1 file selected')).toBeInTheDocument();
    expect(dialog.getAllByRole('listitem').map((item) => item.textContent)).toEqual(['b.md']);
    await choose(dialog.getByRole('combobox', { name: 'Target' }), 'Everywhere');
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    const names = api
      .requests('POST /api/v1/memory/import')
      .map((request) => new URL(request.url).searchParams.get('name'));
    expect(names).toEqual(['a.md', 'b.md', 'b.md']);
    expect(
      await panel.findByText('Imported: 2 added, 0 updated, 0 unchanged, 0 skipped.'),
    ).toBeInTheDocument();
  });

  it('counts a file that failed before a refused target once after the retry', async () => {
    let refuse = true;
    fakeApi(
      importApi({
        'POST /api/v1/memory/import': (request) => {
          const name = new URL(request.url).searchParams.get('name');
          if (name === 'bad.md') {
            return problem(422, 'memory-import-invalid', 'the import is not UTF-8 text');
          }
          if (name === 'c.md' && refuse) {
            refuse = false;
            return problem(422, 'memory-scope-invalid', 'scope', [
              { field: 'board', message: 'there is no board' },
            ]);
          }
          return json(200, { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 });
        },
      }),
    );
    renderApp('/settings#memory-sources');
    const panel = await section();
    const dialog = await openImport(panel, 'ARC / Main');
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      markdown('bad.md'),
      markdown('b.md'),
      markdown('c.md'),
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(await dialog.findByText('there is no board')).toBeInTheDocument();
    expect(
      await panel.findByText('Imported: 1 added, 0 updated, 0 unchanged, 0 skipped.'),
    ).toBeInTheDocument();
    await choose(dialog.getByRole('combobox', { name: 'Target' }), 'Everywhere');
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    expect(
      await panel.findByText(
        '1 of 3 files failed. First error: bad.md: The file is not UTF-8 text.',
      ),
    ).toBeInTheDocument();
    expect(
      panel.getByText('Imported: 2 added, 0 updated, 0 unchanged, 0 skipped.'),
    ).toBeInTheDocument();
  });

  it('says an export is too large and where to narrow it', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [] }),
      'GET /api/v1/memory/export': () =>
        problem(422, 'memory-export-too-large', 'too large', [
          { field: 'scope', message: 'too large' },
        ]),
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Export Markdown' }));
    expect(
      await panel.findByText(/The export is larger than 64 MiB\. Narrow it with scope/),
    ).toBeInTheDocument();
  });

  it('marks the lists of entries as stale after an import', async () => {
    fakeApi(
      importApi({
        'POST /api/v1/memory/import': () =>
          json(200, { added: 1, updated: 0, unchanged: 0, skipped: 0, skippedSecrets: 0 }),
      }),
    );
    const { queryClient } = renderApp('/settings#memory-sources');
    queryClient.setQueryData(['memory', 'list'], { items: [] });
    const invalidate = vi.spyOn(queryClient, 'invalidateQueries');
    const panel = await section();
    const dialog = await openImport(panel);
    await userEvent.upload(dialog.getByLabelText('Markdown files to import'), [
      markdown('a.md'),
      markdown('b.md'),
    ]);
    await userEvent.click(dialog.getByRole('button', { name: 'Import' }));
    await panel.findByText(/Imported: 2 added/);
    expect(queryClient.getQueryState(['memory', 'list'])?.isInvalidated).toBe(true);
    const memoryCalls = invalidate.mock.calls.filter(
      ([filter]) => filter?.queryKey?.[0] === 'memory',
    );
    expect(memoryCalls).toHaveLength(1);
  });

  it('shows a refused kind and a refused scope at their fields', async () => {
    fakeApi({
      [LIST]: () => json(200, { items: [] }),
      [PROJECTS]: () => json(200, { items: [] }),
      [BOARDS]: () => json(200, { items: [] }),
      'POST /api/v1/memory/sources': async (request) => {
        const body = (await request.json()) as { path: string };
        return body.path === '/kind'
          ? problem(422, 'memory-source-kind-invalid', 'kind', [
              { field: 'kind', message: 'source kind zip is invalid' },
            ])
          : problem(422, 'memory-scope-invalid', 'scope', [
              { field: 'project', message: 'there is no project NOPE' },
            ]);
      },
    });
    renderApp('/settings#memory-sources');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Add source' }));
    const form = within(screen.getByRole('dialog', { name: 'Add source' }));
    const path = form.getByRole('textbox', { name: 'Path' });
    await userEvent.type(path, '/kind');
    await userEvent.click(form.getByRole('button', { name: 'Add source' }));
    const kind = await form.findByText('source kind zip is invalid');
    expect(form.getByRole('combobox', { name: 'Kind' })).toHaveAttribute(
      'aria-describedby',
      kind.id,
    );
    expect(form.getByRole('combobox', { name: 'Kind' })).toHaveAttribute('aria-invalid', 'true');
    await userEvent.clear(path);
    await userEvent.type(path, '/scope');
    await userEvent.click(form.getByRole('button', { name: 'Add source' }));
    const scope = await form.findByText('there is no project NOPE');
    expect(form.getByRole('combobox', { name: 'Scope' })).toHaveAttribute(
      'aria-describedby',
      scope.id,
    );
  });

  it('is found by the filter of the settings', async () => {
    fakeApi({ [LIST]: () => json(200, { items: [] }) });
    renderApp('/settings');
    await userEvent.type(await screen.findByRole('searchbox'), 'markdown');
    expect(await screen.findByRole('link', { name: /Memory sources/ })).toBeInTheDocument();
  });
});
