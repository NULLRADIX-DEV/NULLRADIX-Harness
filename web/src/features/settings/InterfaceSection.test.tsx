import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { fakeApi, interfaceServer, json, problem } from '../../test/fakeApi';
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

// The controls unlock once the daemon has said what is set.
async function ready() {
  await waitFor(() => {
    expect(screen.getByRole('radio', { name: 'Compact' })).toBeEnabled();
  });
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
    await ready();
    await userEvent.click(screen.getByRole('radio', { name: 'Compact' }));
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
    await ready();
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

  it('locks every control until the daemon answered, and when it never does', async () => {
    const server = interfaceServer({ saved: true, hideInPlanning: true });
    let answer: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      answer = resolve;
    });
    fakeApi({
      ...server.routes,
      'GET /api/v1/settings/interface': async () => {
        await gate;
        return json(200, server.state());
      },
    });
    renderApp('/settings#interface');
    const planning = await screen.findByRole('switch', { name: 'Hide the In planning column' });
    expect(planning).toBeDisabled();
    expect(screen.getByRole('radio', { name: 'Compact' })).toBeDisabled();
    expect(archive()).toBeDisabled();
    answer();
    await waitFor(() => {
      expect(planning).toBeEnabled();
    });
    expect(planning).toBeChecked();
    expect(screen.getByRole('radio', { name: 'Compact' })).toBeEnabled();
    expect(archive()).toBeEnabled();
  });

  it('keeps the controls locked and says so when the daemon cannot be asked', async () => {
    fakeApi({ 'GET /api/v1/settings/interface': () => problem(500, 'internal', 'down') });
    renderApp('/settings#interface');
    expect(await screen.findByText('Could not load the interface settings.')).toBeVisible();
    expect(screen.getByRole('radio', { name: 'Compact' })).toBeDisabled();
    expect(screen.getByRole('switch', { name: 'Hide the Not needed column' })).toBeDisabled();
  });

  it('links each choice group to its label, its hint and its refusal', async () => {
    const server = interfaceServer({ saved: true });
    fakeApi({
      ...server.routes,
      'PATCH /api/v1/settings/interface': () =>
        problem(422, 'settings-invalid', 'density is refused'),
    });
    renderApp('/settings#interface');
    await ready();
    const group = screen.getByRole('radiogroup', { name: 'Density' });
    const hint = screen.getByText('Compact cards fold their labels and show fewer badges.');
    expect(group.getAttribute('aria-describedby')).toContain(hint.id);
    expect(group).not.toHaveAttribute('aria-invalid');
    await userEvent.click(screen.getByRole('radio', { name: 'Compact' }));
    const refusal = await screen.findByText('density is refused');
    expect(group).toHaveAttribute('aria-invalid', 'true');
    expect(group.getAttribute('aria-describedby')).toContain(refusal.id);
  });

  it('shows the refusal of a patch although another patch followed it at once', async () => {
    const server = interfaceServer({ saved: true });
    let refuse: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      refuse = resolve;
    });
    fakeApi({
      ...server.routes,
      'PATCH /api/v1/settings/interface': async (request) => {
        const body = (await request.json()) as { density?: string };
        if (body.density === undefined)
          return json(200, { ...server.state(), ...body, saved: true });
        await held;
        return problem(422, 'settings-invalid', 'density is refused');
      },
    });
    renderApp('/settings#interface');
    await ready();
    await userEvent.click(screen.getByRole('radio', { name: 'Compact' }));
    await userEvent.click(screen.getByRole('switch', { name: 'Hide the Not needed column' }));
    refuse();
    expect(await screen.findByText('density is refused')).toBeVisible();
    expect(screen.getByRole('radio', { name: 'Comfortable' })).toBeChecked();
  });
});
