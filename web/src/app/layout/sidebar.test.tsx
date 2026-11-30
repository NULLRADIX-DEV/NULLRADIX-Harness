import { fireEvent, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { renderApp } from '../../test/renderApp';
import { SIDEBAR_STORAGE_KEY, isSidebarShortcut } from './sidebar';

function daemonOffline() {
  vi.stubGlobal(
    'fetch',
    vi.fn(() => Promise.reject(new TypeError('offline'))),
  );
}

function sidebar(): HTMLElement {
  const aside = screen.getByRole('navigation', { name: 'Main navigation' }).closest('aside');
  if (!aside) throw new Error('no sidebar');
  return aside;
}

describe('sidebar', () => {
  it('shows the full wordmark when expanded and only NR when collapsed', async () => {
    daemonOffline();
    renderApp('/board');
    const brand = sidebar().querySelector('.shell-brand');
    expect(brand).toHaveTextContent(/^NULLRADIX$/);
    expect(brand?.querySelector('svg')).toBeNull();

    await userEvent.click(screen.getByRole('button', { name: 'Collapse sidebar' }));
    const mark = sidebar().querySelector('.shell-brand');
    expect(mark?.querySelector('svg')).not.toBeNull();
    // the full name stays for screen readers only
    expect(within(mark as HTMLElement).getByText('NULLRADIX')).toHaveClass('visually-hidden');
  });

  it('keeps names and tooltips for the icons of the collapsed sidebar', async () => {
    daemonOffline();
    renderApp('/board');
    const nav = screen.getByRole('navigation', { name: 'Main navigation' });
    expect(within(nav).getByRole('link', { name: 'Inbox' })).not.toHaveAttribute('title');

    await userEvent.click(screen.getByRole('button', { name: 'Collapse sidebar' }));
    expect(sidebar()).toHaveClass('collapsed');
    const inbox = within(nav).getByRole('link', { name: 'Inbox' });
    expect(inbox).toHaveAttribute('title', 'Inbox');
    expect(within(inbox).getByText('Inbox')).toHaveClass('visually-hidden');
    expect(screen.getByRole('button', { name: 'Manage boards' })).toHaveAttribute(
      'title',
      'Manage boards',
    );
    expect(screen.getByRole('button', { name: 'Expand sidebar' })).toHaveAttribute(
      'title',
      'Expand sidebar (Ctrl+B)',
    );
    expect(sidebar().querySelector('.shell-status')).not.toBeNull();
  });

  it('remembers the choice for the next visit', async () => {
    daemonOffline();
    const first = renderApp('/board');
    await userEvent.click(screen.getByRole('button', { name: 'Collapse sidebar' }));
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBe('0');
    first.unmount();

    renderApp('/inbox');
    expect(sidebar()).toHaveClass('collapsed');
    await userEvent.click(screen.getByRole('button', { name: 'Expand sidebar' }));
    expect(sidebar()).not.toHaveClass('collapsed');
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBe('1');
  });

  it('toggles on Ctrl+B and Cmd+B but not while typing', async () => {
    daemonOffline();
    renderApp('/board');
    await userEvent.keyboard('{Control>}b{/Control}');
    expect(sidebar()).toHaveClass('collapsed');
    await userEvent.keyboard('{Meta>}b{/Meta}');
    expect(sidebar()).not.toHaveClass('collapsed');

    const field = document.createElement('input');
    document.body.append(field);
    fireEvent.keyDown(field, { key: 'b', ctrlKey: true });
    expect(sidebar()).not.toHaveClass('collapsed');
    field.remove();
  });
});

describe('isSidebarShortcut', () => {
  it('leaves keys alone that another handler took or that carry more modifiers', () => {
    const taken = new KeyboardEvent('keydown', { key: 'b', ctrlKey: true, cancelable: true });
    taken.preventDefault();
    expect(isSidebarShortcut(taken)).toBe(false);
    expect(
      isSidebarShortcut(new KeyboardEvent('keydown', { key: 'b', ctrlKey: true, shiftKey: true })),
    ).toBe(false);
    expect(
      isSidebarShortcut(new KeyboardEvent('keydown', { key: 'b', ctrlKey: true, altKey: true })),
    ).toBe(false);
    expect(isSidebarShortcut(new KeyboardEvent('keydown', { key: 'b' }))).toBe(false);
    expect(isSidebarShortcut(new KeyboardEvent('keydown', { key: 'B', ctrlKey: true }))).toBe(true);
  });
});
