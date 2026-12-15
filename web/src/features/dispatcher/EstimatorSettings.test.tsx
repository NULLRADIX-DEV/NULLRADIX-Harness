import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { configView } from '../../test/dispatcherFixture';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { knownValueRoutes } from '../../test/knownValues';
import { renderApp } from '../../test/renderApp';
import { choose } from '../../test/select';
import type { DispatcherConfig, DispatcherConfigView } from './queries';

interface Saved {
  version: number;
  config: DispatcherConfig;
}

function server(change: (config: DispatcherConfig) => DispatcherConfig = (config) => config) {
  const initial = configView();
  let view: DispatcherConfigView = { ...initial, config: change(initial.config) };
  const saves: Saved[] = [];
  const api = fakeApi({
    'GET /api/v1/dispatcher/config': () => json(200, view),
    'PUT /api/v1/dispatcher/config': async (request) => {
      const body = (await request.json()) as Saved;
      saves.push(body);
      if (body.version !== view.version) return problem(409, 'version-conflict', 'stale');
      view = { ...view, config: body.config, version: view.version + 1 };
      return json(200, view);
    },
    'GET /api/v1/accounts': () => json(200, { items: [], accountsDir: '/data/accounts' }),
    ...knownValueRoutes(),
  });
  return { api, saves };
}

async function open(page: string) {
  renderApp(`/settings#dispatcher/${page}`);
  return screen.findByRole('form', { name: 'Dispatcher configuration' });
}

async function save(form: HTMLElement) {
  await userEvent.click(within(form).getByRole('button', { name: 'Save dispatcher settings' }));
}

describe('the estimator block of the dispatcher settings', () => {
  it('sits on the research page with the values of the daemon', async () => {
    server();
    const form = await open('research');

    expect(within(form).getByRole('heading', { name: 'Estimate' })).toBeVisible();
    expect(within(form).getByRole('checkbox', { name: 'Estimate before the build' })).toBeChecked();
    expect(within(form).getByRole('combobox', { name: 'Estimator agent' })).toHaveTextContent(
      /claude/i,
    );
    expect(within(form).getByRole('textbox', { name: 'Parallel estimates (1 to 5)' })).toHaveValue(
      '2',
    );
    expect(within(form).getByRole('textbox', { name: 'Budget buffer (percent)' })).toHaveValue(
      '150',
    );
  });

  it('saves the changed estimator', async () => {
    const fake = server();
    const form = await open('research');
    const buffer = within(form).getByRole('textbox', { name: 'Budget buffer (percent)' });
    await userEvent.clear(buffer);
    await userEvent.type(buffer, '200');
    await userEvent.click(
      within(form).getByRole('checkbox', { name: 'Estimate before the build' }),
    );
    await save(form);

    await waitFor(() => {
      expect(fake.saves).toHaveLength(1);
    });
    expect(fake.saves[0]?.config.estimator).toMatchObject({
      enabled: false,
      bufferPercent: 200,
      wip: 2,
      similarMin: 5,
      timeoutMinutes: 3,
      agent: 'claude',
      model: 'haiku',
    });
  });

  it('refuses a number out of its range before it asks the daemon', async () => {
    const fake = server();
    const form = await open('research');
    const wip = within(form).getByRole('textbox', { name: 'Parallel estimates (1 to 5)' });
    await userEvent.clear(wip);
    await userEvent.type(wip, '9');
    await save(form);

    expect(await within(form).findByText('Enter a whole number from 1 to 5.')).toBeVisible();
    expect(fake.saves).toHaveLength(0);
  });
});

describe('the levels of the dispatcher settings', () => {
  it('names a profile for each level and saves the change', async () => {
    const fake = server();
    const form = await open('profiles');

    const light = within(form).getByRole('combobox', { name: 'Light level profile' });
    expect(light).toHaveTextContent('small');
    await choose(light, 'medium');
    await save(form);

    await waitFor(() => {
      expect(fake.saves).toHaveLength(1);
    });
    expect(fake.saves[0]?.config.levels).toEqual({
      light: 'medium',
      medium: 'medium',
      strong: 'large',
    });
  });
});

describe('the thinking of a profile', () => {
  async function dialogOf(profile: string) {
    const form = await open('profiles');
    await userEvent.click(within(form).getByRole('button', { name: profile }));
    return { form, dialog: within(screen.getByRole('dialog')) };
  }

  it('can be turned off for a Claude profile', async () => {
    const fake = server();
    const { form, dialog } = await dialogOf('Edit profile 1');

    await choose(dialog.getByRole('combobox', { name: 'Thinking' }), 'Off');
    await userEvent.click(dialog.getByRole('button', { name: 'Apply' }));
    await save(form);

    await waitFor(() => {
      expect(fake.saves).toHaveLength(1);
    });
    expect(fake.saves[0]?.config.profiles[0]?.thinking).toBe('off');
  });

  it('cannot be turned off for a Codex profile', async () => {
    server((config) => ({
      ...config,
      profiles: config.profiles.map((profile, at) =>
        at === 0 ? { ...profile, agent: 'codex' as const } : profile,
      ),
    }));
    const { dialog } = await dialogOf('Edit profile 1');

    const thinking = dialog.getByRole('combobox', { name: 'Thinking' });
    await userEvent.click(thinking);
    const off = await screen.findByRole('option', { name: 'Off (not for Codex)' });
    expect(off).toHaveAttribute('aria-disabled', 'true');
    await userEvent.click(off);
    expect(thinking).toHaveTextContent('Default');
  });
});
