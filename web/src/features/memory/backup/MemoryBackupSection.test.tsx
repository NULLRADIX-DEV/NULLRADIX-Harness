import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { fakeApi, json, problem } from '../../../test/fakeApi';
import { renderApp } from '../../../test/renderApp';
import type { MemoryBackup } from './queries';
import { statusText } from './MemoryBackupSection';

const BACKUP = '/api/v1/memory/backup';

function backup(overrides: Partial<MemoryBackup['status']> = {}, path: string | null = null) {
  const value: MemoryBackup = {
    branch: 'nullradix-memory/this-pc-1111aaaa',
    settings: { path, enabled: false, push: false, remote: 'origin' },
    status: {
      pending: false,
      running: false,
      lastRunAt: null,
      lastCommit: null,
      lastCommitAt: null,
      lastPushAt: null,
      lastError: null,
      importFirst: false,
      warning: null,
      entries: 0,
      skippedSecrets: 0,
      ...overrides,
    },
  };
  return value;
}

async function section() {
  return within(await screen.findByRole('region', { name: 'Memory backup' }));
}

describe('MemoryBackupSection', () => {
  it('starts switched off with origin as the remote and no push', async () => {
    fakeApi({ [`GET ${BACKUP}`]: () => json(200, backup()) });
    renderApp('/settings#memory-backup');
    const panel = await section();
    expect(await panel.findByRole('switch', { name: 'Back up memory to git' })).not.toBeChecked();
    expect(panel.getByRole('switch', { name: 'Push after a backup' })).not.toBeChecked();
    expect(panel.getByRole('textbox', { name: 'Remote' })).toHaveValue('origin');
    expect(panel.getByText('No backup yet')).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Back up now' })).toBeDisabled();
    expect(panel.getByRole('button', { name: 'Import from backup' })).toBeDisabled();
  });

  it('saves the folder and the switches', async () => {
    const api = fakeApi({
      [`GET ${BACKUP}`]: () => json(200, backup()),
      [`PUT ${BACKUP}`]: async (request) => {
        const body = (await request.json()) as MemoryBackup['settings'];
        return json(200, { ...backup({ pending: true }), settings: body });
      },
    });
    const user = userEvent.setup();
    renderApp('/settings#memory-backup');
    const panel = await section();
    expect(await panel.findByRole('button', { name: 'Save' })).toBeDisabled();
    await user.type(panel.getByRole('textbox', { name: 'Backup folder' }), 'C:\\work\\mem');
    await user.click(panel.getByRole('switch', { name: 'Back up memory to git' }));
    await user.click(panel.getByRole('button', { name: 'Save' }));
    expect(await panel.findByText('A change waits for its backup')).toBeInTheDocument();
    expect(await api.requests(`PUT ${BACKUP}`)[0]?.clone().json()).toEqual({
      path: 'C:\\work\\mem',
      enabled: true,
      push: false,
      remote: 'origin',
    });
  });

  it('shows the folder problem under the field', async () => {
    fakeApi({
      [`GET ${BACKUP}`]: () => json(200, backup()),
      [`PUT ${BACKUP}`]: () =>
        problem(422, 'memory-backup-invalid', 'the folder is not absolute', [
          { field: 'path', message: 'the folder path is not absolute' },
        ]),
    });
    const user = userEvent.setup();
    renderApp('/settings#memory-backup');
    const panel = await section();
    await user.type(await panel.findByRole('textbox', { name: 'Backup folder' }), 'rel');
    await user.click(panel.getByRole('button', { name: 'Save' }));
    expect(await panel.findByText('the folder path is not absolute')).toBeInTheDocument();
  });

  it('shows the last commit, the last error and backs up now', async () => {
    let state = backup(
      {
        lastRunAt: 1_764_411_300_123,
        lastCommit: 'abcdef0123456789abcdef0123456789abcdef01',
        lastCommitAt: 1_764_411_300_123,
        entries: 12,
        skippedSecrets: 1,
        lastError: 'the commit is made, but the push failed: no such remote',
      },
      '/work/mem',
    );
    const api = fakeApi({
      [`GET ${BACKUP}`]: () => json(200, state),
      [`POST ${BACKUP}/run`]: () => {
        state = backup({ lastRunAt: 1_764_411_400_000, entries: 13 }, '/work/mem');
        return json(200, state);
      },
    });
    const user = userEvent.setup();
    renderApp('/settings#memory-backup');
    const panel = await section();
    expect(await panel.findByText('abcdef0123')).toBeInTheDocument();
    expect(panel.getByText('12, 1 left out for secrets')).toBeInTheDocument();
    expect(panel.getByText(/no such remote/)).not.toHaveAttribute('role');
    expect(panel.getAllByRole('status')).toHaveLength(1);
    expect(panel.getByText('The last backup failed')).toBeInTheDocument();
    await user.click(panel.getByRole('button', { name: 'Back up now' }));
    expect(await panel.findByText('Up to date')).toBeInTheDocument();
    expect(api.requests(`POST ${BACKUP}/run`)).toHaveLength(1);
  });

  it('imports the branch of another computer, by default the newest one, never its own', async () => {
    const api = fakeApi({
      [`GET ${BACKUP}`]: () => json(200, backup({}, '/work/mem')),
      [`GET ${BACKUP}/branches`]: () =>
        json(200, {
          own: 'this-pc-1111aaaa',
          items: [
            { name: 'this-pc-1111aaaa', own: true, lastCommitAt: 1_764_411_500_000, entries: 9 },
            { name: 'laptop-2222bbbb', own: false, lastCommitAt: 1_764_411_400_000, entries: 5 },
            { name: 'desk-3333cccc', own: false, lastCommitAt: 1_764_411_300_000, entries: 4 },
          ],
        }),
      [`POST ${BACKUP}/import`]: () =>
        json(200, { added: 2, updated: 1, unchanged: 5, skipped: 0, skippedSecrets: 0 }),
    });
    const user = userEvent.setup();
    renderApp('/settings#memory-backup');
    const panel = await section();
    await user.click(await panel.findByRole('button', { name: 'Import from backup' }));
    expect(api.requests(`POST ${BACKUP}/import`)).toHaveLength(0);
    expect(await panel.findByText(/entries become active and reach prompts/)).toBeInTheDocument();
    const radios = await panel.findAllByRole('radio');
    expect(radios).toHaveLength(3);
    expect(radios[1]).toBeChecked();
    expect(radios[0]).not.toBeChecked();
    await user.click(await panel.findByRole('button', { name: 'Cancel' }));
    expect(panel.queryByRole('group', { name: 'Confirm the import' })).not.toBeInTheDocument();
    await user.click(panel.getByRole('button', { name: 'Import from backup' }));
    await user.click(await panel.findByRole('radio', { name: /desk-3333cccc/ }));
    await user.click(await panel.findByRole('button', { name: 'Import now' }));
    expect(
      await panel.findByText('Imported: 2 added, 1 updated, 5 unchanged, 0 skipped.'),
    ).toBeInTheDocument();
    const sent = api.requests(`POST ${BACKUP}/import`);
    expect(sent).toHaveLength(1);
    expect(await sent[0]?.clone().json()).toEqual({ branch: 'desk-3333cccc' });
  });

  it('offers the import of its own branch first and preselects it', async () => {
    const api = fakeApi({
      [`GET ${BACKUP}`]: () =>
        json(
          200,
          backup(
            { importFirst: true, lastError: 'import it first', warning: 'Another writes.' },
            '/work/mem',
          ),
        ),
      [`GET ${BACKUP}/branches`]: () =>
        json(200, {
          own: 'this-pc-1111aaaa',
          items: [
            { name: 'this-pc-1111aaaa', own: true, lastCommitAt: 1_764_411_500_000, entries: 9 },
            { name: 'laptop-2222bbbb', own: false, lastCommitAt: 1_764_411_600_000, entries: 5 },
          ],
        }),
      [`POST ${BACKUP}/import`]: () =>
        json(200, { added: 1, updated: 0, unchanged: 8, skipped: 0, skippedSecrets: 0 }),
    });
    const user = userEvent.setup();
    renderApp('/settings#memory-backup');
    const panel = await section();
    expect(await panel.findByText('Another writes.')).toBeInTheDocument();
    await user.click(
      await panel.findByRole('button', { name: 'Import the backup of this computer' }),
    );
    expect(await panel.findByRole('radio', { name: /this-pc-1111aaaa/ })).toBeChecked();
    await user.click(await panel.findByRole('button', { name: 'Import now' }));
    await panel.findByText(/Imported: 1 added/);
    const sent = api.requests(`POST ${BACKUP}/import`);
    expect(await sent[0]?.clone().json()).toEqual({ branch: 'this-pc-1111aaaa' });
  });

  it('backs up anyway only after a confirmation that names what stays behind', async () => {
    const api = fakeApi({
      [`GET ${BACKUP}`]: () => json(200, backup({ importFirst: true }, '/work/mem')),
      [`POST ${BACKUP}/run`]: () => json(200, backup({}, '/work/mem')),
    });
    const user = userEvent.setup();
    renderApp('/settings#memory-backup');
    const panel = await section();
    await user.click(await panel.findByRole('button', { name: 'Back up anyway' }));
    expect(api.requests(`POST ${BACKUP}/run`)).toHaveLength(0);
    expect(await panel.findByText(/stay in the\s+history of the branch/)).toBeInTheDocument();
    const dialog = within(await panel.findByRole('group', { name: 'Confirm backing up anyway' }));
    await user.click(dialog.getByRole('button', { name: 'Back up anyway' }));
    await waitFor(() => {
      expect(api.requests(`POST ${BACKUP}/run`)).toHaveLength(1);
    });
    expect(new URL(api.requests(`POST ${BACKUP}/run`)[0]?.url ?? '').search).toBe('?anyway=true');
  });

  it('cannot import while only this computer has a branch', async () => {
    fakeApi({
      [`GET ${BACKUP}`]: () => json(200, backup({}, '/work/mem')),
      [`GET ${BACKUP}/branches`]: () =>
        json(200, {
          own: 'this-pc-1111aaaa',
          items: [{ name: 'this-pc-1111aaaa', own: true, lastCommitAt: 1, entries: 1 }],
        }),
    });
    const user = userEvent.setup();
    renderApp('/settings#memory-backup');
    const panel = await section();
    await user.click(await panel.findByRole('button', { name: 'Import from backup' }));
    expect(await panel.findByRole('radio')).not.toBeChecked();
    expect(panel.getByText(/this computer, 1 entry,/)).toBeInTheDocument();
    expect(panel.getByRole('button', { name: 'Import now' })).toBeDisabled();
  });

  it('tells how to confirm when a new folder needs a confirmation', async () => {
    fakeApi({
      [`GET ${BACKUP}`]: () => json(200, backup()),
      [`PUT ${BACKUP}`]: () => problem(403, 'step-up-required', 'needs a confirmation first'),
    });
    const user = userEvent.setup();
    renderApp('/settings#memory-backup');
    const panel = await section();
    await user.type(await panel.findByRole('textbox', { name: 'Backup folder' }), 'C:\\work');
    await user.click(panel.getByRole('button', { name: 'Save' }));
    expect(await panel.findByText(/need a confirmation/)).toBeInTheDocument();
  });

  it('names the state of a backup', () => {
    const status = backup().status;
    expect(statusText(status)).toBe('No backup yet');
    expect(statusText({ ...status, lastRunAt: 1 })).toBe('Up to date');
    expect(statusText({ ...status, lastRunAt: 1, lastError: 'x' })).toBe('The last backup failed');
    expect(statusText({ ...status, pending: true })).toBe('A change waits for its backup');
    expect(statusText({ ...status, running: true, pending: true })).toBe('Backing up now');
  });
});
