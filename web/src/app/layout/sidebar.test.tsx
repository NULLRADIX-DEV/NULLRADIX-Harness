import { fireEvent, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { INTERFACE_CACHE_KEY, INTERFACE_DEFAULTS } from '../../shared/lib/interfaceSettings';
import { mockMatchMedia } from '../../test/matchMedia';
import { renderApp } from '../../test/renderApp';
import {
  LAPTOP_QUERY,
  NARROW_QUERY,
  SIDEBAR_STORAGE_KEY,
  isSidebarShortcut,
  sidebarShortcutKeys,
  sidebarShortcutLabel,
} from './sidebar';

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
    window.localStorage.setItem(
      INTERFACE_CACHE_KEY,
      JSON.stringify({ ...INTERFACE_DEFAULTS, railHover: 'icons', saved: true }),
    );
    daemonOffline();
    renderApp('/board');
    const nav = screen.getByRole('navigation', { name: 'Main navigation' });
    expect(within(nav).getByRole('link', { name: 'Inbox' })).not.toHaveAttribute('title');
    const toggle = screen.getByRole('button', { name: 'Collapse sidebar' });
    expect(toggle).toHaveAttribute('aria-expanded', 'true');

    await userEvent.click(toggle);
    expect(sidebar()).toHaveClass('collapsed');
    expect(within(nav).getByRole('link', { name: 'Inbox' })).toHaveAttribute('title', 'Inbox');
    expect(screen.getByRole('button', { name: 'Manage boards' })).toHaveAttribute(
      'title',
      'Manage boards',
    );
    const expand = screen.getByRole('button', { name: 'Expand sidebar' });
    expect(expand).toHaveAttribute('aria-expanded', 'false');
    expect(expand).toHaveAttribute('title', 'Expand sidebar (Ctrl+B)');
    expect(sidebar().querySelector('.shell-status')).not.toBeNull();
  });

  it('remembers a choice for the next visit', async () => {
    daemonOffline();
    const first = renderApp('/board');
    await userEvent.click(screen.getByRole('button', { name: 'Collapse sidebar' }));
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBe('collapsed');
    first.unmount();

    renderApp('/inbox');
    expect(sidebar()).toHaveClass('collapsed');
    // back to what the width gives: the choice is dropped
    await userEvent.click(screen.getByRole('button', { name: 'Expand sidebar' }));
    expect(sidebar()).not.toHaveClass('collapsed');
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBeNull();
  });

  it('starts collapsed on a laptop width and keeps only an expanded choice there', async () => {
    mockMatchMedia((query) => query === LAPTOP_QUERY);
    daemonOffline();
    renderApp('/board');
    expect(sidebar()).toHaveClass('collapsed');
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBeNull();

    await userEvent.click(screen.getByRole('button', { name: 'Expand sidebar' }));
    expect(sidebar()).not.toHaveClass('collapsed');
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBe('expanded');
  });

  it('never collapses the bar of a narrow window and offers no toggle there', async () => {
    window.localStorage.setItem(SIDEBAR_STORAGE_KEY, 'collapsed');
    mockMatchMedia((query) => query === NARROW_QUERY);
    daemonOffline();
    renderApp('/board');
    expect(sidebar()).not.toHaveClass('collapsed');
    expect(sidebar().querySelector('.shell-brand')).toHaveTextContent(/^NULLRADIX$/);
    expect(screen.queryByRole('button', { name: /sidebar/ })).not.toBeInTheDocument();
    await userEvent.keyboard('{Control>}b{/Control}');
    expect(window.localStorage.getItem(SIDEBAR_STORAGE_KEY)).toBe('collapsed');
  });

  it('toggles on Ctrl+B outside of Apple systems but not while typing', async () => {
    daemonOffline();
    renderApp('/board');
    await userEvent.keyboard('{Control>}b{/Control}');
    expect(sidebar()).toHaveClass('collapsed');
    await userEvent.keyboard('{Meta>}b{/Meta}');
    expect(sidebar()).toHaveClass('collapsed');
    await userEvent.keyboard('{Control>}b{/Control}');
    expect(sidebar()).not.toHaveClass('collapsed');

    const field = document.createElement('input');
    document.body.append(field);
    fireEvent.keyDown(field, { key: 'b', ctrlKey: true });
    expect(sidebar()).not.toHaveClass('collapsed');
    field.remove();

    const box = document.createElement('input');
    box.type = 'checkbox';
    document.body.append(box);
    fireEvent.keyDown(box, { key: 'b', ctrlKey: true });
    expect(sidebar()).toHaveClass('collapsed');
    box.remove();
  });
});

describe('isSidebarShortcut', () => {
  it('leaves keys alone that another handler took, repeat or carry more modifiers', () => {
    const key = (init: KeyboardEventInit) => new KeyboardEvent('keydown', { key: 'b', ...init });
    const taken = new KeyboardEvent('keydown', { key: 'b', ctrlKey: true, cancelable: true });
    taken.preventDefault();
    expect(isSidebarShortcut(taken, false)).toBe(false);
    expect(isSidebarShortcut(key({ ctrlKey: true, repeat: true }), false)).toBe(false);
    expect(isSidebarShortcut(key({ ctrlKey: true, shiftKey: true }), false)).toBe(false);
    expect(isSidebarShortcut(key({ ctrlKey: true, altKey: true }), false)).toBe(false);
    expect(isSidebarShortcut(key({}), false)).toBe(false);
    expect(isSidebarShortcut(key({ key: 'B', ctrlKey: true }), false)).toBe(true);
    expect(isSidebarShortcut(key({ metaKey: true }), false)).toBe(false);
    expect(isSidebarShortcut(key({ metaKey: true }), true)).toBe(true);
    expect(isSidebarShortcut(key({ ctrlKey: true }), true)).toBe(false);
  });

  it('names the key of the platform', () => {
    expect(sidebarShortcutLabel(true)).toBe('Cmd+B');
    expect(sidebarShortcutKeys(true)).toBe('Meta+B');
    expect(sidebarShortcutLabel(false)).toBe('Ctrl+B');
    expect(sidebarShortcutKeys(false)).toBe('Control+B');
  });
});
