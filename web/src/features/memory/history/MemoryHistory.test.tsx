import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { json, problem } from '../../../test/fakeApi';
import { DETAIL, ENTRY_ID, entry, memoryServer } from '../../../test/memoryServer';
import { renderApp } from '../../../test/renderApp';
import type { MemoryVersion, VersionSummary } from './queries';

const VERSIONS = `${DETAIL}/versions`;

function row(overrides: Partial<VersionSummary> = {}): VersionSummary {
  return {
    version: 2,
    change: 'edit',
    by: { kind: 'person', id: null },
    at: Date.UTC(2026, 11, 10, 9, 30),
    title: 'Use npm',
    ...overrides,
  };
}

function detail(overrides: Partial<MemoryVersion> = {}): MemoryVersion {
  return {
    ...row(),
    before: {
      scope: 'global',
      kind: 'rule',
      state: 'active',
      title: 'Use npm',
      body: 'Line one\nRun npm install.\nLine three',
      tags: ['tooling'],
      always: false,
    },
    after: {
      scope: 'global',
      kind: 'rule',
      state: 'active',
      title: 'Use pnpm',
      body: 'Line one\nRun pnpm install.\nLine three',
      tags: ['tooling'],
      always: true,
    },
    ...overrides,
  };
}

function list(items: VersionSummary[], next: string | null = null) {
  return json(200, { items, more: next !== null, next });
}

async function openHistory(user: ReturnType<typeof userEvent.setup>) {
  renderApp(`/memory?entry=${ENTRY_ID}`);
  await user.click(await screen.findByRole('tab', { name: 'History' }));
}

describe('the history of an entry', () => {
  it('lists the versions with kind, who and when', async () => {
    memoryServer({
      [`GET ${VERSIONS}`]: () =>
        list([
          row({ version: 3, change: 'archive', by: { kind: 'session', id: 'claude-code:ARC' } }),
          row({ version: 2, by: { kind: 'agent', id: 'sync:abc' }, change: 'sync' }),
          row({ version: 1 }),
        ]),
    });
    await openHistory(userEvent.setup());

    const versions = within(await screen.findByRole('list', { name: 'Versions' }));
    const buttons = versions.getAllByRole('button');
    expect(buttons).toHaveLength(3);
    expect(buttons[0]).toHaveAccessibleName(/Version 3: Archived by Claude Code \(ARC\), /);
    expect(buttons[1]).toHaveAccessibleName(/Version 2: Synced by Sync, /);
    expect(buttons[2]).toHaveAccessibleName(/Version 1: Edited by Person, /);
  });

  it('says so when the entry has no history yet', async () => {
    memoryServer({ [`GET ${VERSIONS}`]: () => list([]) });
    await openHistory(userEvent.setup());
    expect(await screen.findByText(/No earlier versions yet/)).toBeInTheDocument();
  });

  it('shows the field changes and the lines of the body that changed', async () => {
    memoryServer({
      [`GET ${VERSIONS}`]: () => list([row()]),
      [`GET ${VERSIONS}/2`]: () => json(200, detail()),
    });
    const user = userEvent.setup();
    await openHistory(user);

    await user.click(await screen.findByRole('button', { name: /Version 2/ }));
    const table = await screen.findByRole('table', { name: 'Field changes' });
    expect(within(table).getByRole('row', { name: 'Title Use npm Use pnpm' })).toBeInTheDocument();
    expect(
      within(table).getByRole('row', { name: 'Always in prompts no yes' }),
    ).toBeInTheDocument();
    expect(within(table).queryByRole('row', { name: /^Tags/ })).not.toBeInTheDocument();
    const diff = screen.getByRole('region', { name: 'Body changes' });
    expect(diff).toHaveTextContent('- Run npm install.');
    expect(diff).toHaveTextContent('+ Run pnpm install.');
    expect(diff).toHaveTextContent('Line one');
  });

  it('says so when only fields changed', async () => {
    memoryServer({
      [`GET ${VERSIONS}`]: () => list([row()]),
      [`GET ${VERSIONS}/2`]: () =>
        json(
          200,
          detail({
            after: { ...detail().before, title: 'Renamed' },
          }),
        ),
    });
    const user = userEvent.setup();
    await openHistory(user);
    await user.click(await screen.findByRole('button', { name: /Version 2/ }));
    expect(await screen.findByText('The text did not change.')).toBeInTheDocument();
  });

  it('says the state after a change is unknown when the next version is gone', async () => {
    memoryServer({
      [`GET ${VERSIONS}`]: () => list([row()]),
      [`GET ${VERSIONS}/2`]: () => json(200, detail({ after: null })),
    });
    const user = userEvent.setup();
    await openHistory(user);
    await user.click(await screen.findByRole('button', { name: /Version 2/ }));
    expect(
      await screen.findByText('The state after this change is not kept any more.'),
    ).toBeInTheDocument();
    expect(screen.queryByText('The text did not change.')).not.toBeInTheDocument();
    expect(screen.queryByRole('region', { name: 'Body changes' })).not.toBeInTheDocument();
  });

  it('says lines were added when the entry is a journal day', async () => {
    memoryServer({
      [`GET ${VERSIONS}`]: () => list([row()]),
      [`GET ${VERSIONS}/2`]: () =>
        json(200, detail({ before: { ...detail().before, kind: 'journal' }, after: null })),
    });
    const user = userEvent.setup();
    await openHistory(user);
    await user.click(await screen.findByRole('button', { name: /Version 2/ }));
    expect(await screen.findByText('Lines were added since this version.')).toBeInTheDocument();
    expect(
      screen.queryByText('The state after this change is not kept any more.'),
    ).not.toBeInTheDocument();
  });

  it('restores after a confirmation, from the version the entry has now', async () => {
    const api = memoryServer({
      [`GET ${VERSIONS}`]: () => list([row()]),
      [`GET ${VERSIONS}/2`]: () => json(200, detail()),
      [`POST ${VERSIONS}/2/restore`]: () => json(200, entry({ version: 4, title: 'Use npm' })),
    });
    const user = userEvent.setup();
    await openHistory(user);
    await user.click(await screen.findByRole('button', { name: /Version 2/ }));
    await user.click(await screen.findByRole('button', { name: 'Restore this version' }));

    const dialog = within(await screen.findByRole('dialog', { name: 'Restore version 2' }));
    expect(api.requests(`POST ${VERSIONS}/2/restore`)).toHaveLength(0);
    await user.click(dialog.getByRole('button', { name: 'Restore version' }));

    expect(await screen.findByText('Version 2 restored')).toBeInTheDocument();
    const [sent] = api.requests(`POST ${VERSIONS}/2/restore`);
    expect(await sent?.json()).toEqual({ version: 3 });
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
  });

  it('keeps the dialog open and says why a restore failed', async () => {
    memoryServer({
      [`GET ${VERSIONS}`]: () => list([row()]),
      [`GET ${VERSIONS}/2`]: () => json(200, detail()),
      [`POST ${VERSIONS}/2/restore`]: () =>
        problem(409, 'memory-version-scope-gone', 'the project is gone'),
    });
    const user = userEvent.setup();
    await openHistory(user);
    await user.click(await screen.findByRole('button', { name: /Version 2/ }));
    await user.click(await screen.findByRole('button', { name: 'Restore this version' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'Restore version 2' }));
    await user.click(dialog.getByRole('button', { name: 'Restore version' }));

    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'The project or board of that version no longer exists.',
    );
    await user.click(dialog.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('offers no restore for a rejected entry', async () => {
    memoryServer({
      [`GET ${DETAIL}`]: () => json(200, entry({ state: 'rejected' })),
      [`GET ${VERSIONS}`]: () => list([row()]),
      [`GET ${VERSIONS}/2`]: () => json(200, detail()),
    });
    const user = userEvent.setup();
    await openHistory(user);
    await user.click(await screen.findByRole('button', { name: /Version 2/ }));
    await screen.findByRole('table', { name: 'Field changes' });
    expect(screen.queryByRole('button', { name: 'Restore this version' })).not.toBeInTheDocument();
  });

  it('loads older versions on request', async () => {
    const api = memoryServer({
      [`GET ${VERSIONS}`]: (request) =>
        new URL(request.url).searchParams.get('before') === '2'
          ? list([row({ version: 1, title: 'Oldest' })])
          : list([row({ version: 3 }), row({ version: 2 })], '2'),
    });
    const user = userEvent.setup();
    await openHistory(user);

    await user.click(await screen.findByRole('button', { name: 'Load older versions' }));
    expect(await screen.findByRole('button', { name: /Version 1:/ })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Load older versions' })).not.toBeInTheDocument();
    expect(api.requests(`GET ${VERSIONS}`)).toHaveLength(2);
  });

  it('says so when the history cannot be loaded and tries again', async () => {
    let failing = true;
    memoryServer({
      [`GET ${VERSIONS}`]: () =>
        failing ? problem(500, 'internal', 'boom') : list([row({ title: 'Loaded' })]),
    });
    const user = userEvent.setup();
    await openHistory(user);

    expect(await screen.findByRole('alert')).toHaveTextContent('Could not load the history.');
    failing = false;
    await user.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('list', { name: 'Versions' })).toBeInTheDocument();
  });
});
