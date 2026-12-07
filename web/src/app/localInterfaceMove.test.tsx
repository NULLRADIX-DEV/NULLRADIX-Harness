import { screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, boardServer } from '../test/boardServer';
import { interfaceServer, problem } from '../test/fakeApi';
import { renderApp } from '../test/renderApp';
import { forgetLocalValues, holdsFoldedColumns, readLocalValues } from './localInterfaceMove';

afterEach(() => {
  vi.restoreAllMocks();
});

const GONE = '0190a0b0-0000-7000-8000-0000000000ff';

function keep(values: Record<string, string>) {
  for (const [key, value] of Object.entries(values)) window.localStorage.setItem(key, value);
}

function serve(seed: Parameters<typeof interfaceServer>[0] = {}) {
  const server = interfaceServer(seed);
  const board = boardServer();
  for (const [route, handler] of Object.entries(server.routes)) board.api.set(route, handler);
  return { server, board };
}

describe('readLocalValues', () => {
  it('takes the valid old values and names every key it owns', () => {
    keep({
      'nullradix-density': 'compact',
      'nullradix-font-scale': 'large',
      [`nullradix-folded-${BOARD_ID}`]: '["blocked","blocked","done"]',
      'nullradix-theme': 'dark',
    });
    expect(holdsFoldedColumns()).toBe(true);
    const { patch, keys } = readLocalValues(new Set([BOARD_ID]));
    expect(patch).toEqual({
      density: 'compact',
      fontScale: 'large',
      foldedColumns: { [BOARD_ID]: ['blocked', 'done'] },
    });
    expect(keys.sort()).toEqual(
      ['nullradix-density', 'nullradix-font-scale', `nullradix-folded-${BOARD_ID}`].sort(),
    );
  });

  it('drops values it does not know and boards that no longer exist, but still owns their keys', () => {
    keep({
      'nullradix-density': 'huge',
      'nullradix-font-scale': '3',
      [`nullradix-folded-${GONE}`]: '["done"]',
      [`nullradix-folded-${BOARD_ID}`]: '{oops',
    });
    const { patch, keys } = readLocalValues(new Set([BOARD_ID]));
    expect(patch).toEqual({});
    expect(keys).toHaveLength(4);
  });

  it('finds nothing in an empty browser', () => {
    expect(readLocalValues(new Set())).toEqual({ patch: {}, keys: [] });
    expect(holdsFoldedColumns()).toBe(false);
  });

  it('forgets the keys it is given and leaves the others', () => {
    keep({ 'nullradix-density': 'compact', 'nullradix-theme': 'dark' });
    forgetLocalValues(['nullradix-density']);
    expect(window.localStorage.getItem('nullradix-density')).toBeNull();
    expect(window.localStorage.getItem('nullradix-theme')).toBe('dark');
  });

  it('copes with a storage that throws', () => {
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(Storage.prototype, 'removeItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    expect(readLocalValues(new Set())).toEqual({ patch: {}, keys: [] });
    expect(() => {
      forgetLocalValues(['nullradix-density']);
    }).not.toThrow();
  });
});

describe('the one-time move of the browser values', () => {
  it('sends the old values once while nothing is saved, then forgets the keys', async () => {
    keep({
      'nullradix-density': 'compact',
      'nullradix-font-scale': 'small',
      [`nullradix-folded-${BOARD_ID}`]: '["backlog"]',
      [`nullradix-folded-${GONE}`]: '["done"]',
      'nullradix-theme': 'dark',
    });
    const { server } = serve();
    renderApp('/board');
    await screen.findByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(server.patches).toHaveLength(1);
    });
    expect(server.patches[0]).toEqual({
      density: 'compact',
      fontScale: 'small',
      foldedColumns: { [BOARD_ID]: ['backlog'] },
    });
    await waitFor(() => {
      expect(window.localStorage.getItem('nullradix-density')).toBeNull();
    });
    expect(window.localStorage.getItem('nullradix-font-scale')).toBeNull();
    expect(window.localStorage.getItem(`nullradix-folded-${BOARD_ID}`)).toBeNull();
    expect(window.localStorage.getItem(`nullradix-folded-${GONE}`)).toBeNull();
    expect(window.localStorage.getItem('nullradix-theme')).toBe('dark');
    expect(server.state().saved).toBe(true);
    expect(server.patches).toHaveLength(1);
  });

  it('sends nothing when the daemon already holds saved settings', async () => {
    keep({ 'nullradix-density': 'compact' });
    const { server } = serve({ saved: true });
    renderApp('/board');
    await screen.findByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(server.state().saved).toBe(true);
    });
    expect(server.patches).toEqual([]);
    expect(window.localStorage.getItem('nullradix-density')).toBe('compact');
  });

  it('sends nothing for a browser that holds no old values', async () => {
    const { server } = serve();
    renderApp('/board');
    await screen.findByRole('region', { name: 'Backlog' });
    expect(server.patches).toEqual([]);
  });

  it('only clears the keys when none of the old values is valid', async () => {
    keep({ 'nullradix-density': 'huge', [`nullradix-folded-${GONE}`]: '["done"]' });
    const { server } = serve();
    renderApp('/board');
    await screen.findByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(window.localStorage.getItem('nullradix-density')).toBeNull();
    });
    expect(window.localStorage.getItem(`nullradix-folded-${GONE}`)).toBeNull();
    expect(server.patches).toEqual([]);
  });

  it('keeps the keys when the daemon refuses, so the next visit tries again', async () => {
    keep({ 'nullradix-density': 'compact' });
    const { board } = serve();
    board.api.set('PATCH /api/v1/settings/interface', () =>
      problem(422, 'settings-invalid', 'refused'),
    );
    renderApp('/board');
    await screen.findByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(board.api.requests('PATCH /api/v1/settings/interface')).toHaveLength(1);
    });
    await waitFor(() => {
      expect(document.querySelector('.db-columns')).toHaveAttribute('data-density', 'comfortable');
    });
    expect(window.localStorage.getItem('nullradix-density')).toBe('compact');
  });

  it('drops the old values when another window saved while the boards were loading', async () => {
    keep({
      'nullradix-density': 'compact',
      [`nullradix-folded-${BOARD_ID}`]: '["backlog"]',
    });
    const { server, board } = serve();
    const boards = board.api.get('GET /api/v1/boards');
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    board.api.set('GET /api/v1/boards', async (request) => {
      await gate;
      return boards ? boards(request) : problem(500, 'none', 'none');
    });
    renderApp('/board');
    await waitFor(() => {
      expect(board.api.requests('GET /api/v1/settings/interface')).toHaveLength(1);
    });
    server.saveElsewhere({ fontScale: 'large' });
    release();
    await screen.findByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(window.localStorage.getItem('nullradix-density')).toBeNull();
    });
    expect(window.localStorage.getItem(`nullradix-folded-${BOARD_ID}`)).toBeNull();
    expect(server.patches).toEqual([]);
    expect(server.state().density).toBe('comfortable');
  });

  it('drops the old values when a choice of this window is on its way', async () => {
    const user = userEvent.setup();
    keep({ 'nullradix-font-scale': 'large' });
    const { server, board } = serve();
    const read = board.api.get('GET /api/v1/settings/interface');
    let reads = 0;
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    board.api.set('GET /api/v1/settings/interface', async (request) => {
      reads += 1;
      // the second read is the one just before the move
      if (reads === 2) await gate;
      return read ? read(request) : problem(500, 'none', 'none');
    });
    renderApp('/board');
    await screen.findByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(reads).toBe(2);
    });
    await user.keyboard('d');
    release();
    await waitFor(() => {
      expect(window.localStorage.getItem('nullradix-font-scale')).toBeNull();
    });
    await waitFor(() => {
      expect(server.patches).toEqual([{ density: 'compact' }]);
    });
    expect(server.state().fontScale).toBe('default');
  });
});
