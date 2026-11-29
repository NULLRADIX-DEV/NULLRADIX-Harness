import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { THEME_STORAGE_KEY } from '../../shared/lib/theme';
import { configView } from '../../test/dispatcherFixture';
import { fakeApi, json } from '../../test/fakeApi';
import { mockMatchMedia } from '../../test/matchMedia';
import { renderApp } from '../../test/renderApp';
import { GROUPS, SECTIONS, sectionMatches } from './sections';

function sectionNav() {
  return screen.getByRole('navigation', { name: 'Settings sections' });
}

// One heading per panel of each section; a missing one means a dropped setting.
const PANELS: Record<string, string[]> = {
  general: ['Start at login'],
  appearance: ['Theme', 'Claude theme'],
  themes: ['Installed themes', 'Theme catalog'],
  snippets: ['CSS snippets'],
  projects: ['Projects'],
  accounts: ['Claude accounts'],
  customizations: ['Customizations'],
  dispatcher: ['Dispatcher'],
  security: ['Confirmation'],
};

describe('SettingsPage', () => {
  beforeEach(() => {
    vi.stubGlobal(
      'fetch',
      vi.fn(() => Promise.reject(new TypeError('offline'))),
    );
  });

  afterEach(() => {
    vi.restoreAllMocks();
  });

  it('applies and stores the selected theme', async () => {
    renderApp('/settings#appearance');
    const select = screen.getByRole('combobox', { name: 'Theme' });
    expect(select).toHaveValue('nullradix');
    expect(document.documentElement.dataset['theme']).toBe('dark');

    await userEvent.selectOptions(select, 'light');

    expect(document.documentElement.dataset['theme']).toBe('light');
    expect(document.documentElement.dataset['themeMode']).toBe('light');
    expect(window.localStorage.getItem(THEME_STORAGE_KEY)).toBe('light');
  });

  it('follows the system scheme in system mode', () => {
    const media = mockMatchMedia(false);
    window.localStorage.setItem(THEME_STORAGE_KEY, 'system');
    renderApp('/settings#appearance');
    expect(screen.getByRole('combobox', { name: 'Theme' })).toHaveValue('system');
    expect(document.documentElement.dataset['theme']).toBe('light');

    act(() => {
      media.setMatches(true);
    });

    expect(document.documentElement.dataset['theme']).toBe('dark');
  });

  it('lists every section under its group in the navigation', () => {
    renderApp('/settings');
    const nav = sectionNav();
    for (const group of GROUPS) {
      const list = within(nav).getByRole('list', { name: group.title });
      const expected = SECTIONS.filter((section) => section.group === group.id);
      const titles = within(list)
        .getAllByRole('link')
        .map((link) => link.textContent);
      expect(titles).toEqual(expected.map((section) => section.title));
    }
    expect(new Set(SECTIONS.map((section) => section.id)).size).toBe(SECTIONS.length);
  });

  it('opens the first section without an address hash', () => {
    renderApp('/settings');
    expect(screen.getByRole('heading', { level: 1, name: 'Settings' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 2, name: 'General' })).toBeInTheDocument();
    expect(within(sectionNav()).getByRole('link', { name: 'General' })).toHaveAttribute(
      'aria-current',
      'page',
    );
  });

  it.each(SECTIONS.map((section) => [section.id, section.title] as const))(
    'opens %s from its address and shows its panels',
    (id, title) => {
      renderApp(`/settings#${id}`);
      expect(screen.getByRole('heading', { level: 2, name: title })).toBeInTheDocument();
      expect(within(sectionNav()).getByRole('link', { name: title })).toHaveAttribute(
        'aria-current',
        'page',
      );
      for (const panel of PANELS[id] ?? []) {
        expect(screen.getByRole('heading', { level: 3, name: panel })).toBeInTheDocument();
      }
    },
  );

  it('has a panel list for every section', () => {
    expect(Object.keys(PANELS).sort()).toEqual(SECTIONS.map((section) => section.id).sort());
  });

  it('falls back to the first section for an unknown hash', () => {
    renderApp('/settings#nothing-here');
    expect(screen.getByRole('heading', { level: 2, name: 'General' })).toBeInTheDocument();
  });

  it('keeps the first section for the hash of a confirmation link', () => {
    renderApp('/settings#confirm=abc');
    expect(screen.getByRole('heading', { level: 2, name: 'General' })).toBeInTheDocument();
  });

  it('switches the section and the address on a click and focuses the heading', async () => {
    const { router } = renderApp('/settings');
    await userEvent.click(within(sectionNav()).getByRole('link', { name: 'Projects' }));
    expect(router.state.location.hash).toBe('#projects');
    expect(router.state.location.pathname).toBe('/settings');
    expect(screen.getByRole('heading', { level: 2, name: 'Projects' })).toHaveFocus();
    expect(within(sectionNav()).getByRole('link', { name: 'Projects' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    expect(screen.queryByRole('heading', { name: 'Start at login' })).not.toBeInTheDocument();
  });

  it('follows the back button between sections', async () => {
    const { router } = renderApp('/settings#projects');
    await act(async () => {
      await router.navigate('/settings#accounts');
    });
    expect(screen.getByRole('heading', { level: 2, name: 'Accounts' })).toBeInTheDocument();
    await act(async () => {
      await router.navigate(-1);
    });
    expect(screen.getByRole('heading', { level: 2, name: 'Projects' })).toBeInTheDocument();
  });

  it('keeps the query of the address on every link', () => {
    renderApp('/settings?safe-theme#appearance');
    expect(within(sectionNav()).getByRole('link', { name: 'Projects' })).toHaveAttribute(
      'href',
      '/settings?safe-theme#projects',
    );
  });

  it('moves between the links with the arrow keys and back to the filter', async () => {
    renderApp('/settings');
    const nav = sectionNav();
    const filter = within(nav).getByRole('searchbox', { name: 'Filter settings' });
    filter.focus();
    await userEvent.keyboard('{ArrowDown}');
    expect(within(nav).getByRole('link', { name: 'General' })).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(within(nav).getByRole('link', { name: 'Appearance' })).toHaveFocus();
    await userEvent.keyboard('{End}');
    expect(within(nav).getByRole('link', { name: 'Security' })).toHaveFocus();
    await userEvent.keyboard('{Home}');
    expect(within(nav).getByRole('link', { name: 'General' })).toHaveFocus();
    await userEvent.keyboard('{ArrowUp}');
    expect(filter).toHaveFocus();
  });

  it('opens a section with the keyboard alone', async () => {
    renderApp('/settings');
    within(sectionNav()).getByRole('link', { name: 'Dispatcher' }).focus();
    await userEvent.keyboard('{Enter}');
    expect(screen.getByRole('heading', { level: 2, name: 'Dispatcher' })).toHaveFocus();
  });

  describe('filter', () => {
    it('keeps the sections that hold a matching setting', async () => {
      renderApp('/settings');
      const nav = sectionNav();
      await userEvent.type(within(nav).getByRole('searchbox'), 'wip');
      const titles = within(nav)
        .getAllByRole('link')
        .map((link) => link.textContent);
      expect(titles).toEqual(['Dispatcher']);
      expect(within(nav).queryByRole('list', { name: 'General' })).not.toBeInTheDocument();
    });

    it('says so when nothing matches and clears with Escape', async () => {
      renderApp('/settings');
      const nav = sectionNav();
      const filter = within(nav).getByRole('searchbox');
      await userEvent.type(filter, 'zzzz');
      expect(within(nav).getByText('No settings match.')).toBeInTheDocument();
      expect(within(nav).queryAllByRole('link')).toHaveLength(0);
      await userEvent.keyboard('{Escape}');
      expect(filter).toHaveValue('');
      expect(within(nav).getAllByRole('link')).toHaveLength(SECTIONS.length);
    });

    it('opens the first match with Enter', async () => {
      const { router } = renderApp('/settings');
      await userEvent.type(within(sectionNav()).getByRole('searchbox'), 'catalog{Enter}');
      expect(router.state.location.hash).toBe('#themes');
      expect(screen.getByRole('heading', { level: 2, name: 'Themes' })).toBeInTheDocument();
    });

    it('matches several words in any order and ignores case', () => {
      const dispatcher = SECTIONS.find((section) => section.id === 'dispatcher');
      expect(dispatcher && sectionMatches(dispatcher, 'WIP  window')).toBe(true);
      expect(dispatcher && sectionMatches(dispatcher, 'wip zzzz')).toBe(false);
    });
  });

  describe('unsaved changes', () => {
    function dispatcher() {
      fakeApi({
        'GET /api/v1/dispatcher/config': () => json(200, configView()),
        'GET /api/v1/accounts': () => json(200, { items: [], accountsDir: '/data/accounts' }),
      });
    }

    async function edit() {
      const form = await screen.findByRole('form', { name: 'Dispatcher configuration' });
      const field = within(form).getByRole('textbox', { name: 'Never tickets with label' });
      await userEvent.type(field, 'x');
    }

    it('asks before leaving a form with edits and stays on no', async () => {
      dispatcher();
      const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
      const { router } = renderApp('/settings#dispatcher');
      await edit();
      await userEvent.click(within(sectionNav()).getByRole('link', { name: 'Projects' }));
      expect(confirm).toHaveBeenCalledOnce();
      expect(router.state.location.hash).toBe('#dispatcher');
      expect(screen.getByRole('form', { name: 'Dispatcher configuration' })).toBeInTheDocument();
    });

    it('leaves on yes', async () => {
      dispatcher();
      vi.spyOn(window, 'confirm').mockReturnValue(true);
      renderApp('/settings#dispatcher');
      await edit();
      await userEvent.click(within(sectionNav()).getByRole('link', { name: 'Projects' }));
      expect(screen.getByRole('heading', { level: 2, name: 'Projects' })).toBeInTheDocument();
    });

    it('does not ask when nothing was edited', async () => {
      dispatcher();
      const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false);
      renderApp('/settings#dispatcher');
      await screen.findByRole('form', { name: 'Dispatcher configuration' });
      await userEvent.click(within(sectionNav()).getByRole('link', { name: 'Projects' }));
      await waitFor(() => {
        expect(screen.getByRole('heading', { level: 2, name: 'Projects' })).toBeInTheDocument();
      });
      expect(confirm).not.toHaveBeenCalled();
    });
  });
});
