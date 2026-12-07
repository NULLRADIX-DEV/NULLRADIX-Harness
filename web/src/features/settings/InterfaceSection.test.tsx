import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { fakeApi, interfaceServer, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { archiveOptions } from './InterfaceSection';

function serve(seed: Parameters<typeof interfaceServer>[0] = { saved: true }) {
  const server = interfaceServer(seed);
  const api = fakeApi(server.routes);
  return { server, api };
}

function archive() {
  return screen.getByRole('combobox', { name: 'Archive done tickets' });
}

async function pick(name: string) {
  await userEvent.click(archive());
  await userEvent.click(await screen.findByRole('option', { name }));
}

describe('archiveOptions', () => {
  it('offers never, 7, 14 and 30 days', () => {
    expect(archiveOptions(0)).toEqual([
      { value: '0', label: 'Never' },
      { value: '7', label: 'After 7 days' },
      { value: '14', label: 'After 14 days' },
      { value: '30', label: 'After 30 days' },
    ]);
  });

  it('adds a stored value outside the choices in its place, once', () => {
    expect(archiveOptions(10).map((option) => option.label)).toEqual([
      'Never',
      'After 7 days',
      'After 10 days',
      'After 14 days',
      'After 30 days',
    ]);
    expect(archiveOptions(1).map((option) => option.label)).toEqual([
      'Never',
      'After 1 day',
      'After 7 days',
      'After 14 days',
      'After 30 days',
    ]);
    expect(archiveOptions(14)).toHaveLength(4);
  });
});

describe('Interface settings', () => {
  it('shows what the daemon keeps', async () => {
    serve({
      saved: true,
      density: 'compact',
      fontScale: 'large',
      hideNotNeeded: true,
      doneArchiveDays: 10,
      railHover: 'icons',
    });
    renderApp('/settings#interface');
    await waitFor(() => {
      expect(screen.getByRole('radio', { name: 'Compact' })).toBeChecked();
    });
    expect(screen.getByRole('radio', { name: 'Large' })).toBeChecked();
    expect(screen.getByRole('radio', { name: 'Icons only' })).toBeChecked();
    expect(screen.getByRole('switch', { name: 'Hide the Not needed column' })).toBeChecked();
    expect(screen.getByRole('switch', { name: 'Hide the In planning column' })).not.toBeChecked();
    expect(archive()).toHaveTextContent('After 10 days');
  });

  it('saves the density, the hover pill and each hidden column at once', async () => {
    const { server } = serve();
    renderApp('/settings#interface');
    await userEvent.click(await screen.findByRole('radio', { name: 'Compact' }));
    expect(screen.getByRole('radio', { name: 'Compact' })).toBeChecked();
    await userEvent.click(screen.getByRole('radio', { name: 'Icons only' }));
    await userEvent.click(screen.getByRole('switch', { name: 'Hide the Not needed column' }));
    await userEvent.click(screen.getByRole('switch', { name: 'Hide the In planning column' }));
    await waitFor(() => {
      expect(server.state()).toMatchObject({
        density: 'compact',
        railHover: 'icons',
        hideNotNeeded: true,
        hideInPlanning: true,
      });
    });
    expect(server.patches).toEqual([
      { density: 'compact' },
      { railHover: 'icons' },
      { hideNotNeeded: true },
      { hideInPlanning: true },
    ]);
  });

  it('saves the archive days from the choices and shows a stored other value', async () => {
    const { server } = serve({ saved: true, doneArchiveDays: 21 });
    renderApp('/settings#interface');
    await waitFor(() => {
      expect(archive()).toHaveTextContent('After 21 days');
    });
    await userEvent.click(archive());
    const list = await screen.findByRole('listbox', { name: 'Archive done tickets' });
    expect(
      within(list)
        .getAllByRole('option')
        .map((option) => option.textContent),
    ).toEqual(['Never', 'After 7 days', 'After 14 days', 'After 21 days', 'After 30 days']);
    await userEvent.click(within(list).getByRole('option', { name: 'After 14 days' }));
    await waitFor(() => {
      expect(server.state().doneArchiveDays).toBe(14);
    });
    await pick('Never');
    await waitFor(() => {
      expect(server.state().doneArchiveDays).toBe(0);
    });
    expect(server.patches).toEqual([{ doneArchiveDays: 14 }, { doneArchiveDays: 0 }]);
  });

  it('puts a refused value back and says why next to the setting', async () => {
    const server = interfaceServer({ saved: true });
    fakeApi({
      ...server.routes,
      'PATCH /api/v1/settings/interface': () =>
        problem(422, 'settings-invalid', 'doneArchiveDays must be between 0 and 365'),
    });
    renderApp('/settings#interface');
    await waitFor(() => {
      expect(archive()).toHaveTextContent('Never');
    });
    await pick('After 7 days');
    expect(await screen.findByText('doneArchiveDays must be between 0 and 365')).toBeVisible();
    await waitFor(() => {
      expect(archive()).toHaveTextContent('Never');
    });
    expect(screen.getByRole('radio', { name: 'Comfortable' })).toBeChecked();
  });

  it('says so when the daemon does not answer', async () => {
    fakeApi({ 'GET /api/v1/settings/interface': () => problem(500, 'internal', 'down') });
    renderApp('/settings#interface');
    expect(await screen.findByText('Could not load the interface settings.')).toBeVisible();
  });
});
