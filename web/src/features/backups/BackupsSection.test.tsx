import { cleanup, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { KEY_MISSING_AFTER_RESTORE, KEY_NOT_IN_BACKUPS, sizeText } from './BackupsSection';
import type { Backups } from './queries';

const LIST = 'GET /api/v1/backups';
const NAME = 'nullradix-20261129-101500-123-manual.db';

function overview(changes: Partial<Backups> = {}): Backups {
  return {
    settings: {
      enabled: true,
      intervalHours: 24,
      keep: 7,
      keepSafety: 7,
      folder: null,
      version: null,
    },
    folder: '/data/backups',
    items: [{ name: NAME, reason: 'manual', createdAt: 1_764_411_300_123, size: 2048 }],
    nextDue: 1_764_497_700_123,
    lastRestore: null,
    lastFailure: null,
    folderProblem: null,
    restoring: false,
    ...changes,
  };
}

async function section() {
  return within(await screen.findByRole('region', { name: 'Backups' }));
}

afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

describe('BackupsSection', () => {
  it('lists the backups with their reason and size', async () => {
    fakeApi({ [LIST]: () => json(200, overview()) });
    renderApp('/settings#backups');
    const panel = await section();
    expect(await panel.findByText('Manual')).toBeInTheDocument();
    expect(panel.getByText('2.0 KB')).toBeInTheDocument();
    expect(panel.getByText('/data/backups')).toBeInTheDocument();
  });

  it('says when there is no backup yet', async () => {
    fakeApi({ [LIST]: () => json(200, overview({ items: [] })) });
    renderApp('/settings#backups');
    const panel = await section();
    expect(await panel.findByText('No backups yet.')).toBeInTheDocument();
  });

  it('backs up now and lists the new one', async () => {
    let items = overview().items;
    const api = fakeApi({
      [LIST]: () => json(200, overview({ items })),
      'POST /api/v1/backups': () => {
        const made = {
          name: 'nullradix-20261129-111500-000-manual.db',
          reason: 'manual' as const,
          createdAt: 1_764_414_900_000,
          size: 4096,
        };
        items = [made, ...items];
        return json(201, made);
      },
    });
    renderApp('/settings#backups');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: 'Back up now' }));
    expect(await panel.findByText('4.0 KB')).toBeInTheDocument();
    expect(api.requests('POST /api/v1/backups')).toHaveLength(1);
  });

  it('restores only after the name is typed and waits for the restart', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let restoring = false;
    let lastRestore: NonNullable<Backups['lastRestore']> | null = null;
    const api = fakeApi({
      [LIST]: () => json(200, overview({ restoring, lastRestore })),
      'POST /api/v1/backups/restore': () => {
        restoring = true;
        return json(202, { source: NAME, schema: 20261129000000 });
      },
    });
    renderApp('/settings#backups');
    const user = userEvent.setup({ advanceTimers: (ms) => vi.advanceTimersByTime(ms) });
    const panel = await section();
    await user.click(await panel.findByRole('button', { name: `Restore ${NAME}` }));
    const confirm = within(screen.getByRole('group', { name: `Restore ${NAME}` }));
    const go = confirm.getByRole('button', { name: 'Restore and restart' });
    expect(go).toBeDisabled();
    await user.type(confirm.getByRole('textbox'), 'nullradix');
    expect(go).toBeDisabled();
    await user.clear(confirm.getByRole('textbox'));
    await user.type(confirm.getByRole('textbox'), NAME);
    expect(go).toBeEnabled();
    await user.click(go);
    expect(await panel.findByRole('status')).toHaveTextContent('Restoring');
    expect(await api.requests('POST /api/v1/backups/restore')[0]?.clone().json()).toEqual({
      file: NAME,
      confirm: NAME,
    });
    restoring = false;
    lastRestore = {
      at: Date.now() + 1000,
      source: NAME,
      outcome: 'restored',
      detail: 'restored; the dispatcher stays off until you turn it on',
      safety: 'nullradix-20261129-111600-000-pre-restore.db',
    };
    await vi.advanceTimersByTimeAsync(1000);
    expect(await panel.findByText(/The replaced database is kept as/)).toBeInTheDocument();
  });

  it('says before a restore that the data key is not part of a backup', async () => {
    fakeApi({ [LIST]: () => json(200, overview()) });
    renderApp('/settings#backups');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: `Restore ${NAME}` }));
    const confirm = within(screen.getByRole('group', { name: `Restore ${NAME}` }));
    expect(confirm.getByText(KEY_NOT_IN_BACKUPS)).toBeInTheDocument();
    expect(confirm.getByText(/boards, tickets, settings and browser sessions/)).toBeInTheDocument();
  });

  it('warns after a restore only when this machine lacks the data key', async () => {
    const restored = {
      at: 1_764_411_300_123,
      source: NAME,
      outcome: 'restored' as const,
      detail: 'restored',
      safety: null,
    };
    let lastRestore: NonNullable<Backups['lastRestore']> = { ...restored, vaultKeyPresent: true };
    fakeApi({ [LIST]: () => json(200, overview({ lastRestore })) });
    renderApp('/settings#backups');
    const panel = await section();
    expect(await panel.findByText(/Restored/)).toBeInTheDocument();
    expect(panel.queryByText(new RegExp(KEY_MISSING_AFTER_RESTORE))).not.toBeInTheDocument();
    cleanup();
    lastRestore = { ...restored, vaultKeyPresent: false };
    renderApp('/settings#backups');
    expect(await screen.findByText(new RegExp(KEY_MISSING_AFTER_RESTORE))).toBeInTheDocument();
  });

  it('tells how to confirm when the session needs a step-up', async () => {
    fakeApi({
      [LIST]: () => json(200, overview()),
      'POST /api/v1/backups/restore': () =>
        problem(403, 'step-up-required', 'needs a confirmation first'),
    });
    renderApp('/settings#backups');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: `Restore ${NAME}` }));
    const confirm = within(screen.getByRole('group', { name: `Restore ${NAME}` }));
    await userEvent.type(confirm.getByRole('textbox'), NAME);
    await userEvent.click(confirm.getByRole('button', { name: 'Restore and restart' }));
    expect(await confirm.findByText(/A restore needs a confirmation/)).toBeInTheDocument();
  });

  it('says why running work blocks a restore', async () => {
    fakeApi({
      [LIST]: () => json(200, overview()),
      'POST /api/v1/backups/restore': () =>
        problem(409, 'backup-restore-runs-active', '1 run(s) still write'),
    });
    renderApp('/settings#backups');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: `Restore ${NAME}` }));
    const confirm = within(screen.getByRole('group', { name: `Restore ${NAME}` }));
    await userEvent.type(confirm.getByRole('textbox'), NAME);
    await userEvent.click(confirm.getByRole('button', { name: 'Restore and restart' }));
    expect(await confirm.findByText(/Runs still write to the database/)).toBeInTheDocument();
  });

  it('saves the settings and shows a field error where it belongs', async () => {
    const api = fakeApi({
      [LIST]: () => json(200, overview()),
      'PUT /api/v1/settings/backups': () =>
        new Response(
          JSON.stringify({
            type: 'about:blank',
            title: 'Error',
            status: 422,
            code: 'backup-settings-invalid',
            detail: 'between 1 and 100 backups can be kept',
            errors: [{ field: 'keep', message: 'between 1 and 100 backups can be kept' }],
          }),
          { status: 422, headers: { 'content-type': 'application/problem+json' } },
        ),
    });
    renderApp('/settings#backups');
    const panel = await section();
    const keep = await panel.findByLabelText('Backups to keep');
    await userEvent.clear(keep);
    await userEvent.type(keep, '0');
    await userEvent.click(panel.getByRole('button', { name: 'Save backup settings' }));
    await waitFor(() => {
      expect(keep).toHaveAttribute('aria-invalid', 'true');
    });
    expect(await api.requests('PUT /api/v1/settings/backups')[0]?.clone().json()).toEqual({
      enabled: true,
      intervalHours: 24,
      keep: 0,
      keepSafety: 7,
      folder: null,
    });
  });

  it('downloads a backup with the key of the tab and lets the browser read it first', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const create = vi.fn(() => 'blob:backup');
    const revoke = vi.fn();
    vi.stubGlobal('URL', Object.assign(URL, { createObjectURL: create, revokeObjectURL: revoke }));
    // jsdom cannot follow the link; the browser saves the file
    const click = vi
      .spyOn(HTMLAnchorElement.prototype, 'click')
      .mockImplementation(() => undefined);
    const api = fakeApi({
      [LIST]: () => json(200, overview()),
      [`GET /api/v1/backups/${NAME}/file`]: () =>
        new Response(new Blob(['SQLite format 3']), {
          status: 200,
          headers: { 'content-type': 'application/vnd.sqlite3' },
        }),
    });
    renderApp('/settings#backups');
    const user = userEvent.setup({ advanceTimers: (ms) => vi.advanceTimersByTime(ms) });
    const panel = await section();
    await user.click(await panel.findByRole('button', { name: `Download ${NAME}` }));
    await waitFor(() => {
      expect(click).toHaveBeenCalledTimes(1);
    });
    expect(revoke).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(revoke).toHaveBeenCalledWith('blob:backup');
    expect(api.requests(`GET /api/v1/backups/${NAME}/file`)).toHaveLength(1);
    click.mockRestore();
  });

  it('shows a folder it does not use and a scheduled backup that failed', async () => {
    fakeApi({
      [LIST]: () =>
        json(
          200,
          overview({
            items: [],
            folderProblem: '//nas/backups is on another machine',
            lastFailure: { at: 1_764_411_300_123, detail: 'the disk is full' },
          }),
        ),
    });
    renderApp('/settings#backups');
    const panel = await section();
    expect(await panel.findByText(/The folder is not used: \/\/nas\/backups/)).toBeInTheDocument();
    expect(panel.getByText(/failed: the disk is full/)).toBeInTheDocument();
    expect(panel.queryByText('No backups yet.')).not.toBeInTheDocument();
  });

  it('deletes a backup after asking and says when a confirmation is needed', async () => {
    let deleted = 0;
    fakeApi({
      [LIST]: () => json(200, overview(deleted > 1 ? { items: [] } : {})),
      [`DELETE /api/v1/backups/${NAME}`]: () => {
        deleted += 1;
        return deleted === 1
          ? problem(403, 'step-up-required', 'needs a confirmation first')
          : new Response(null, { status: 204 });
      },
    });
    renderApp('/settings#backups');
    const panel = await section();
    await userEvent.click(await panel.findByRole('button', { name: `Delete ${NAME}` }));
    const confirm = within(screen.getByRole('group', { name: `Delete ${NAME}` }));
    await userEvent.click(confirm.getByRole('button', { name: 'Delete backup' }));
    expect(await confirm.findByText(/Deleting a backup needs a confirmation/)).toBeInTheDocument();
    await userEvent.click(confirm.getByRole('button', { name: 'Delete backup' }));
    expect(await panel.findByText('No backups yet.')).toBeInTheDocument();
  });

  it('keeps waiting for a large database and says why it takes long', async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    let restoring = false;
    let lastRestore: NonNullable<Backups['lastRestore']> | null = null;
    fakeApi({
      [LIST]: () =>
        restoring ? Promise.reject(new TypeError('offline')) : json(200, overview({ lastRestore })),
      'POST /api/v1/backups/restore': () => {
        restoring = true;
        return json(202, { source: NAME, schema: 20261129000000 });
      },
    });
    renderApp('/settings#backups');
    const user = userEvent.setup({ advanceTimers: (ms) => vi.advanceTimersByTime(ms) });
    const panel = await section();
    await user.click(await panel.findByRole('button', { name: `Restore ${NAME}` }));
    const confirm = within(screen.getByRole('group', { name: `Restore ${NAME}` }));
    await user.type(confirm.getByRole('textbox'), NAME);
    await user.click(confirm.getByRole('button', { name: 'Restore and restart' }));
    expect(await panel.findByRole('status')).toHaveTextContent('Restoring');
    await vi.advanceTimersByTimeAsync(4 * 60_000);
    // the clock also moves with real time; four minutes read as 240 s or a little more
    expect(panel.getByRole('status')).toHaveTextContent(/Restoring for 24\d s/);
    expect(panel.getByText(/A large database takes a while/)).toBeInTheDocument();
    restoring = false;
    lastRestore = {
      at: Date.now(),
      source: NAME,
      outcome: 'restored',
      detail: 'the dispatcher stays off until you turn it on',
      safety: null,
    };
    await vi.advanceTimersByTimeAsync(1000);
    expect(await panel.findByText(new RegExp(`Restored ${NAME}`))).toBeInTheDocument();
    expect(panel.queryByRole('status')).not.toBeInTheDocument();
  });

  it('sends the count of safety backups apart from the others', async () => {
    const api = fakeApi({
      [LIST]: () => json(200, overview()),
      'PUT /api/v1/settings/backups': () => json(200, overview()),
    });
    renderApp('/settings#backups');
    const panel = await section();
    const safety = await panel.findByLabelText('Safety backups to keep');
    await userEvent.clear(safety);
    await userEvent.type(safety, '3');
    await userEvent.click(panel.getByRole('button', { name: 'Save backup settings' }));
    await waitFor(() => {
      expect(api.requests('PUT /api/v1/settings/backups')).toHaveLength(1);
    });
    expect(await api.requests('PUT /api/v1/settings/backups')[0]?.clone().json()).toMatchObject({
      keep: 7,
      keepSafety: 3,
    });
  });

  it('marks unsaved settings for the page', async () => {
    fakeApi({ [LIST]: () => json(200, overview()) });
    renderApp('/settings#backups');
    const panel = await section();
    const keep = await panel.findByLabelText('Backups to keep');
    await userEvent.clear(keep);
    await userEvent.type(keep, '9');
    await userEvent.click(screen.getByRole('link', { name: 'Projects' }));
    expect(await screen.findByRole('alertdialog')).toBeInTheDocument();
  });

  it('formats sizes like a file manager', () => {
    expect(sizeText(512)).toBe('512 B');
    expect(sizeText(1536)).toBe('1.5 KB');
    expect(sizeText(5 * 1024 * 1024)).toBe('5.0 MB');
  });
});
