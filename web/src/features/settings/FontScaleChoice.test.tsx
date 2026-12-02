import { screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { boardServer } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';
import { fontScaleSetting } from '../../shared/lib/fontScale';

const KEY = 'nullradix-font-scale';

afterEach(() => {
  vi.restoreAllMocks();
  fontScaleSetting.set('default');
  delete document.documentElement.dataset['fontScale'];
});

function root() {
  return document.documentElement.dataset['fontScale'];
}

describe('font size setting', () => {
  it('scales the whole app through the root attribute and remembers the choice', async () => {
    const user = userEvent.setup();
    boardServer();
    const view = renderApp('/settings#appearance');
    expect(await screen.findByRole('radio', { name: 'Default' })).toBeChecked();
    expect(root()).toBe('default');
    await user.click(screen.getByRole('radio', { name: 'Large' }));
    expect(root()).toBe('large');
    expect(window.localStorage.getItem(KEY)).toBe('large');
    view.unmount();
    renderApp('/settings#appearance');
    expect(await screen.findByRole('radio', { name: 'Large' })).toBeChecked();
    expect(root()).toBe('large');
    await user.click(screen.getByRole('radio', { name: 'Small' }));
    expect(root()).toBe('small');
  });

  it('applies a stored choice before any settings page opens', async () => {
    window.localStorage.setItem(KEY, 'small');
    boardServer();
    renderApp('/board');
    await screen.findByRole('region', { name: 'Backlog' });
    expect(root()).toBe('small');
  });

  it('keeps the choice for the visit when the storage refuses it', async () => {
    const user = userEvent.setup();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    boardServer();
    renderApp('/settings#appearance');
    await user.click(await screen.findByRole('radio', { name: 'Large' }));
    expect(root()).toBe('large');
  });
});
