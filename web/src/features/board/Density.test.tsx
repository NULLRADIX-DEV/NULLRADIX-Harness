import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';
import { densitySetting } from './density';

const KEY = 'nullradix-density';

afterEach(() => {
  vi.restoreAllMocks();
  densitySetting.set('comfortable');
});

async function setup() {
  boardServer({ entries: [entry(ticket({ number: 1, title: 'A rather long card title' }))] });
  const view = renderApp('/board');
  await screen.findByText('A rather long card title');
  return view;
}

function columns() {
  const node = document.querySelector('.db-columns');
  if (node === null) throw new Error('no columns');
  return node;
}

describe('card density', () => {
  it('starts comfortable and switches from the header, kept for the next visit', async () => {
    const user = userEvent.setup();
    const view = await setup();
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
    const group = screen.getByRole('radiogroup', { name: 'Card density' });
    expect(within(group).getByRole('radio', { name: 'Comfortable' })).toBeChecked();
    await user.click(within(group).getByRole('radio', { name: 'Compact' }));
    expect(columns()).toHaveAttribute('data-density', 'compact');
    expect(window.localStorage.getItem(KEY)).toBe('compact');
    expect(screen.getByText('A rather long card title')).toHaveAttribute(
      'title',
      'A rather long card title',
    );
    view.unmount();
    await setup();
    expect(columns()).toHaveAttribute('data-density', 'compact');
    await user.click(screen.getByRole('radio', { name: 'Comfortable' }));
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
    expect(window.localStorage.getItem(KEY)).toBe('comfortable');
  });

  it('toggles with the D key and lists the shortcut under Board', async () => {
    const user = userEvent.setup();
    await setup();
    await user.keyboard('d');
    expect(columns()).toHaveAttribute('data-density', 'compact');
    await user.keyboard('d');
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
    await user.keyboard('?');
    const board = await screen.findByRole('region', { name: 'Board' });
    expect(within(board).getByText('Switch between comfortable and compact cards')).toBeVisible();
    expect(within(board).getByText('Edit the title of the focused card')).toBeVisible();
  });

  it('keeps the choice for the visit when the storage refuses it', async () => {
    const user = userEvent.setup();
    vi.spyOn(Storage.prototype, 'setItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    vi.spyOn(Storage.prototype, 'getItem').mockImplementation(() => {
      throw new Error('blocked');
    });
    await setup();
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
    await user.click(screen.getByRole('radio', { name: 'Compact' }));
    expect(columns()).toHaveAttribute('data-density', 'compact');
  });

  it('ignores a stored value it does not know', async () => {
    window.localStorage.setItem(KEY, 'huge');
    await setup();
    expect(columns()).toHaveAttribute('data-density', 'comfortable');
  });
});
