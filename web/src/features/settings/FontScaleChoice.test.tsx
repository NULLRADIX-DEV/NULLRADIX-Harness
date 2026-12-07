import { screen, waitFor } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { boardServer } from '../../test/boardServer';
import { interfaceServer } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';

afterEach(() => {
  vi.restoreAllMocks();
  delete document.documentElement.dataset['fontScale'];
});

function root() {
  return document.documentElement.dataset['fontScale'];
}

function serve(seed: Parameters<typeof interfaceServer>[0] = {}) {
  const server = interfaceServer(seed);
  const board = boardServer();
  for (const [route, handler] of Object.entries(server.routes)) board.api.set(route, handler);
  return server;
}

describe('font size setting', () => {
  it('scales the whole app through the root attribute and keeps the choice on the daemon', async () => {
    const user = userEvent.setup();
    const server = serve();
    const view = renderApp('/settings#appearance');
    expect(await screen.findByRole('radio', { name: 'Default' })).toBeChecked();
    expect(root()).toBe('default');
    await user.click(screen.getByRole('radio', { name: 'Large' }));
    expect(root()).toBe('large');
    await waitFor(() => {
      expect(server.state().fontScale).toBe('large');
    });
    view.unmount();
    renderApp('/settings#appearance');
    await waitFor(() => {
      expect(screen.getByRole('radio', { name: 'Large' })).toBeChecked();
    });
    expect(root()).toBe('large');
    await user.click(screen.getByRole('radio', { name: 'Small' }));
    expect(root()).toBe('small');
  });

  it('applies the saved choice before any settings page opens', async () => {
    serve({ fontScale: 'small', saved: true });
    renderApp('/board');
    await screen.findByRole('region', { name: 'Backlog' });
    await waitFor(() => {
      expect(root()).toBe('small');
    });
  });

  it('applies the last answer at once, before the daemon answers again', async () => {
    window.localStorage.setItem(
      'nullradix-interface-cache',
      JSON.stringify({ fontScale: 'large', saved: true }),
    );
    serve({ fontScale: 'large', saved: true });
    renderApp('/board');
    expect(root()).toBe('large');
    await screen.findByRole('region', { name: 'Backlog' });
  });

  it('keeps the choice for the visit when the storage refuses it', async () => {
    const user = userEvent.setup();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    serve();
    renderApp('/settings#appearance');
    await user.click(await screen.findByRole('radio', { name: 'Large' }));
    expect(root()).toBe('large');
  });
});
