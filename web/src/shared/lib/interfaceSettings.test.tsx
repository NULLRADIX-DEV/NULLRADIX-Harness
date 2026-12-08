import { QueryClientProvider, type QueryClient } from '@tanstack/react-query';
import { act, renderHook, waitFor } from '@testing-library/react';
import type { ReactNode } from 'react';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { createQueryClient } from '../../app/queryClient';
import { FakeEventSource } from '../../test/eventSource';
import { fakeApi, interfaceServer, json, problem } from '../../test/fakeApi';
import { accountKeys } from '../../features/accounts/queries';
import { ChangeStreamConnection } from '../live/connection';
import {
  INTERFACE_CACHE_KEY,
  INTERFACE_DEFAULTS,
  USAGE_READING_KEY,
  applyPatch,
  interfaceKeys,
  normalizeSettings,
  useInterfaceSettings,
  useUpdateInterface,
  type InterfaceSettings,
} from './interfaceSettings';

afterEach(() => {
  vi.restoreAllMocks();
});

function setup() {
  const queryClient = createQueryClient({ retry: false });
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={queryClient}>{children}</QueryClientProvider>
  );
  const hook = renderHook(
    () => ({ settings: useInterfaceSettings(), update: useUpdateInterface() }),
    { wrapper },
  );
  return { ...hook, queryClient };
}

function cached(): InterfaceSettings | null {
  const raw = window.localStorage.getItem(INTERFACE_CACHE_KEY);
  return raw === null ? null : (JSON.parse(raw) as InterfaceSettings);
}

describe('USAGE_READING_KEY', () => {
  it('lies below the accounts, so their refreshes reach it', () => {
    expect(USAGE_READING_KEY.slice(0, accountKeys.all.length)).toEqual(accountKeys.all);
  });
});

describe('normalizeSettings', () => {
  it('reads a field that is not valid as its default and keeps the valid ones', () => {
    const read = normalizeSettings({
      density: 'huge',
      fontScale: 'large',
      hideNotNeeded: 'yes',
      hideInPlanning: true,
      doneGrouping: 3,
      doneArchiveDays: 366,
      railHover: null,
      claudeUsage: 1,
      foldedColumns: { b1: ['done', 'sideways'], b2: 'done' },
      saved: true,
    });
    expect(read).toEqual({
      ...INTERFACE_DEFAULTS,
      fontScale: 'large',
      hideInPlanning: true,
      foldedColumns: { b1: ['done'] },
      saved: true,
    });
  });

  it('reads anything that is not an object as the defaults', () => {
    for (const junk of [null, undefined, 7, 'text', []]) {
      expect(normalizeSettings(junk)).toEqual(INTERFACE_DEFAULTS);
    }
  });

  it('accepts the days from 0 to 365 and no others', () => {
    for (const [days, expected] of [
      [0, 0],
      [365, 365],
      [366, 0],
      [-1, 0],
      [1.5, 0],
    ] as const) {
      expect(normalizeSettings({ doneArchiveDays: days }).doneArchiveDays).toBe(expected);
    }
  });
});

describe('the setup fields', () => {
  it('read as the defaults when absent or not valid', () => {
    expect(INTERFACE_DEFAULTS.setupDismissed).toBe(false);
    expect(INTERFACE_DEFAULTS.setupSkipped).toEqual([]);
    expect(INTERFACE_DEFAULTS.pluginPromptDismissed).toBe(false);
    const read = normalizeSettings({
      setupDismissed: 'yes',
      pluginPromptDismissed: 1,
      setupSkipped: 'theme',
    });
    expect(read.setupDismissed).toBe(false);
    expect(read.pluginPromptDismissed).toBe(false);
    expect(read.setupSkipped).toEqual([]);
  });

  it('keep known steps once each in the stored order and the other fields', () => {
    const read = normalizeSettings({
      setupDismissed: true,
      pluginPromptDismissed: true,
      setupSkipped: ['theme', 'sideways', 'theme', 3, 'account', 'Account'],
      density: 'compact',
    });
    expect(read.setupSkipped).toEqual(['theme', 'account']);
    expect(read.setupDismissed).toBe(true);
    expect(read.pluginPromptDismissed).toBe(true);
    expect(read.density).toBe('compact');
  });

  it('are set by a patch, which replaces the whole skipped list', () => {
    const base: InterfaceSettings = { ...INTERFACE_DEFAULTS, setupSkipped: ['plugin', 'theme'] };
    const next = applyPatch(base, { setupDismissed: true, setupSkipped: ['board'] });
    expect(next.setupDismissed).toBe(true);
    expect(next.setupSkipped).toEqual(['board']);
    expect(next.pluginPromptDismissed).toBe(false);
    expect(applyPatch(next, { setupSkipped: [] }).setupSkipped).toEqual([]);
    expect(base.setupSkipped).toEqual(['plugin', 'theme']);
  });

  it('show at once and are put back when the daemon refuses the patch', async () => {
    const server = interfaceServer({ setupSkipped: ['plugin'] });
    const api = fakeApi(server.routes);
    let refuse: () => void = () => undefined;
    const held = new Promise<void>((resolve) => {
      refuse = resolve;
    });
    api.set('PATCH /api/v1/settings/interface', async () => {
      await held;
      return problem(422, 'settings-invalid', 'refused');
    });
    const { result } = setup();
    await waitFor(() => {
      expect(result.current.settings.setupSkipped).toEqual(['plugin']);
    });
    act(() => {
      result.current.update({ setupSkipped: ['plugin', 'theme'], setupDismissed: true });
    });
    await waitFor(() => {
      expect(result.current.settings.setupSkipped).toEqual(['plugin', 'theme']);
    });
    expect(result.current.settings.setupDismissed).toBe(true);
    refuse();
    await waitFor(() => {
      expect(result.current.settings.setupSkipped).toEqual(['plugin']);
    });
    expect(result.current.settings.setupDismissed).toBe(false);
  });
});

describe('applyPatch', () => {
  it('changes the named fields and replaces the lists of the named boards only', () => {
    const base: InterfaceSettings = {
      ...INTERFACE_DEFAULTS,
      foldedColumns: { b1: ['done'], b2: ['blocked'] },
    };
    const next = applyPatch(base, { density: 'compact', foldedColumns: { b1: ['planned'] } });
    expect(next.density).toBe('compact');
    expect(next.foldedColumns).toEqual({ b1: ['planned'], b2: ['blocked'] });
    expect(base.density).toBe('comfortable');
  });
});

describe('useInterfaceSettings', () => {
  it('reads the defaults while nothing answered and nothing is cached', () => {
    fakeApi({ 'GET /api/v1/settings/interface': () => new Promise<Response>(() => undefined) });
    const { result } = setup();
    expect(result.current.settings).toEqual(INTERFACE_DEFAULTS);
  });

  it('shows the last answer at once and takes the new one when it arrives', async () => {
    window.localStorage.setItem(
      INTERFACE_CACHE_KEY,
      JSON.stringify({ ...INTERFACE_DEFAULTS, density: 'compact', saved: true }),
    );
    fakeApi(interfaceServer({ density: 'comfortable', fontScale: 'large', saved: true }).routes);
    const { result } = setup();
    expect(result.current.settings.density).toBe('compact');
    await waitFor(() => {
      expect(result.current.settings.fontScale).toBe('large');
    });
    expect(result.current.settings.density).toBe('comfortable');
    expect(cached()?.fontScale).toBe('large');
  });

  it('shows the old browser values until an answer is cached', () => {
    window.localStorage.setItem('nullradix-density', 'compact');
    window.localStorage.setItem('nullradix-font-scale', 'huge');
    fakeApi({ 'GET /api/v1/settings/interface': () => new Promise<Response>(() => undefined) });
    const { result } = setup();
    expect(result.current.settings).toEqual({ ...INTERFACE_DEFAULTS, density: 'compact' });
  });

  it('prefers a cached answer over the old browser values', () => {
    window.localStorage.setItem('nullradix-density', 'compact');
    window.localStorage.setItem(
      INTERFACE_CACHE_KEY,
      JSON.stringify({ ...INTERFACE_DEFAULTS, density: 'comfortable', saved: true }),
    );
    fakeApi({ 'GET /api/v1/settings/interface': () => new Promise<Response>(() => undefined) });
    const { result } = setup();
    expect(result.current.settings.density).toBe('comfortable');
  });

  it('ignores a cache that is junk', () => {
    window.localStorage.setItem(INTERFACE_CACHE_KEY, '{oops');
    fakeApi({ 'GET /api/v1/settings/interface': () => new Promise<Response>(() => undefined) });
    const { result } = setup();
    expect(result.current.settings).toEqual(INTERFACE_DEFAULTS);
  });
});

describe('useUpdateInterface', () => {
  it('shows the patch at once, sends only the named fields and keeps the answer', async () => {
    const server = interfaceServer();
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    const api = fakeApi(server.routes);
    const patch = api.get('PATCH /api/v1/settings/interface');
    api.set('PATCH /api/v1/settings/interface', async (request) => {
      await gate;
      return patch ? patch(request) : problem(500, 'none', 'none');
    });
    const { result } = setup();
    await waitFor(() => {
      expect(api.requests('GET /api/v1/settings/interface')).toHaveLength(1);
    });
    act(() => {
      result.current.update({ density: 'compact' });
    });
    await waitFor(() => {
      expect(result.current.settings.density).toBe('compact');
    });
    expect(server.patches).toEqual([]);
    expect(cached()?.density).toBe('compact');
    release();
    await waitFor(() => {
      expect(server.patches).toEqual([{ density: 'compact' }]);
    });
    await waitFor(() => {
      expect(result.current.settings.saved).toBe(true);
    });
    expect(result.current.settings.density).toBe('compact');
  });

  it('puts back only the fields of the refused patch', async () => {
    const server = interfaceServer();
    const api = fakeApi(server.routes);
    const accept = api.get('PATCH /api/v1/settings/interface');
    api.set('PATCH /api/v1/settings/interface', async (request) => {
      const body = (await request.clone().json()) as Record<string, unknown>;
      if ('density' in body) return problem(422, 'settings-invalid', 'refused');
      return accept ? accept(request) : problem(500, 'none', 'none');
    });
    const { result } = setup();
    await waitFor(() => {
      expect(api.requests('GET /api/v1/settings/interface')).toHaveLength(1);
    });
    act(() => {
      result.current.update({ density: 'compact' });
      result.current.update({ fontScale: 'large' });
    });
    await waitFor(() => {
      expect(result.current.settings.density).toBe('comfortable');
    });
    await waitFor(() => {
      expect(result.current.settings.fontScale).toBe('large');
    });
    expect(cached()?.density).toBe('comfortable');
    expect(server.state().fontScale).toBe('large');
  });

  it('puts back a folded list of a board that had none', async () => {
    const api = fakeApi({
      'PATCH /api/v1/settings/interface': () => problem(422, 'settings-invalid', 'refused'),
    });
    const { result } = setup();
    await waitFor(() => {
      expect(api.requests('GET /api/v1/settings/interface')).toHaveLength(1);
    });
    act(() => {
      result.current.update({ foldedColumns: { b1: ['blocked'] } });
    });
    await waitFor(() => {
      expect(api.requests('PATCH /api/v1/settings/interface')).toHaveLength(1);
    });
    await waitFor(() => {
      expect(result.current.settings.foldedColumns).toEqual({});
    });
  });

  it('sends the patches of a burst one after the other, in the order they were made', async () => {
    const server = interfaceServer();
    fakeApi(server.routes);
    const { result } = setup();
    act(() => {
      result.current.update({ density: 'compact' });
      result.current.update({ fontScale: 'small' });
      result.current.update({ density: 'comfortable' });
    });
    await waitFor(() => {
      expect(server.patches).toHaveLength(3);
    });
    expect(server.patches).toEqual([
      { density: 'compact' },
      { fontScale: 'small' },
      { density: 'comfortable' },
    ]);
    await waitFor(() => {
      expect(result.current.settings.density).toBe('comfortable');
    });
    expect(result.current.settings.fontScale).toBe('small');
  });

  it('calls onSuccess only after the daemon accepted the patch', async () => {
    const server = interfaceServer();
    fakeApi(server.routes);
    const { result } = setup();
    const done = vi.fn();
    act(() => {
      result.current.update({ density: 'compact' }, { onSuccess: done });
    });
    expect(done).not.toHaveBeenCalled();
    await waitFor(() => {
      expect(done).toHaveBeenCalledOnce();
    });
    expect(server.state().density).toBe('compact');
  });

  it('does not call onSuccess for a refused patch', async () => {
    fakeApi({ 'PATCH /api/v1/settings/interface': () => json(422, { code: 'settings-invalid' }) });
    const { result } = setup();
    const done = vi.fn();
    act(() => {
      result.current.update({ density: 'compact' }, { onSuccess: done });
    });
    await waitFor(() => {
      expect(result.current.settings.density).toBe('comfortable');
    });
    expect(done).not.toHaveBeenCalled();
  });
});

describe('the answer of each patch of a burst', () => {
  it('tells a refused patch even when another patch follows it at once', async () => {
    fakeApi({
      'PATCH /api/v1/settings/interface': async (request) => {
        const body = (await request.json()) as { density?: string };
        return body.density === undefined
          ? json(200, { ...INTERFACE_DEFAULTS, ...body, saved: true })
          : problem(422, 'settings-invalid', 'density is refused');
      },
    });
    const { result } = setup();
    const refused = vi.fn();
    const accepted = vi.fn();
    act(() => {
      result.current.update({ density: 'compact' }, { onError: refused });
      result.current.update({ hideNotNeeded: true }, { onSuccess: accepted });
    });
    await waitFor(() => {
      expect(accepted).toHaveBeenCalledOnce();
    });
    expect(refused).toHaveBeenCalledOnce();
    expect(refused.mock.calls[0]?.[0]).toBeInstanceOf(Error);
  });

  it('refreshes the limits reading for a usage patch that another patch follows', async () => {
    const server = interfaceServer();
    fakeApi(server.routes);
    const { result, queryClient } = setup();
    queryClient.setQueryData(USAGE_READING_KEY, { enabled: false, items: [] });
    const done = vi.fn();
    act(() => {
      result.current.update({ claudeUsage: false }, { onSuccess: done });
      result.current.update({ density: 'compact' });
    });
    await waitFor(() => {
      expect(done).toHaveBeenCalledOnce();
    });
    expect(queryClient.getQueryState(USAGE_READING_KEY)?.isInvalidated).toBe(true);
  });

  it('leaves the limits reading alone for a patch without the usage switch', async () => {
    const server = interfaceServer();
    fakeApi(server.routes);
    const { result, queryClient } = setup();
    queryClient.setQueryData(USAGE_READING_KEY, { enabled: false, items: [] });
    const done = vi.fn();
    act(() => {
      result.current.update({ density: 'compact' }, { onSuccess: done });
    });
    await waitFor(() => {
      expect(done).toHaveBeenCalledOnce();
    });
    expect(queryClient.getQueryState(USAGE_READING_KEY)?.isInvalidated).toBe(false);
  });
});

describe('the change feed', () => {
  function connect(queryClient: QueryClient) {
    const connection = new ChangeStreamConnection({
      queryClient,
      registry: liveRegistry,
      onError: () => undefined,
    });
    connection.open();
    return FakeEventSource.latest();
  }

  it('refreshes the settings when another window saved a setting', async () => {
    const server = interfaceServer();
    fakeApi(server.routes);
    const { result, queryClient } = setup();
    await waitFor(() => {
      expect(queryClient.getQueryData(interfaceKeys.all)).toBeDefined();
    });
    expect(result.current.settings.density).toBe('comfortable');
    const source = connect(queryClient);
    server.saveElsewhere({ density: 'compact' });
    act(() => {
      source.emit(
        'change',
        {
          seq: 5,
          entity: 'setting',
          entityId: '6e756c6c-7261-4469-7800-696661636500',
          op: 'update',
          at: 1,
        },
        '5',
      );
    });
    await waitFor(() => {
      expect(result.current.settings.density).toBe('compact');
    });
    expect(result.current.settings.saved).toBe(true);
  });

  it('refreshes the limits reading when another window saved a setting', async () => {
    fakeApi(interfaceServer().routes);
    const { queryClient } = setup();
    queryClient.setQueryData(USAGE_READING_KEY, { enabled: false, items: [] });
    const source = connect(queryClient);
    act(() => {
      source.emit(
        'change',
        {
          seq: 6,
          entity: 'setting',
          entityId: '6e756c6c-7261-4469-7800-696661636500',
          op: 'update',
          at: 1,
        },
        '6',
      );
    });
    await waitFor(() => {
      expect(queryClient.getQueryState(USAGE_READING_KEY)?.isInvalidated).toBe(true);
    });
  });
});
