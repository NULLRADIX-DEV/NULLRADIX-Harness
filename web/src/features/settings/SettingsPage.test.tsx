import { act, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { THEME_STORAGE_KEY } from '../../shared/lib/theme';
import { configView } from '../../test/dispatcherFixture';
import { fakeApi, json } from '../../test/fakeApi';
import { mockMatchMedia } from '../../test/matchMedia';
import { renderApp } from '../../test/renderApp';
import { DISPATCHER_PAGES } from '../dispatcher/pages';
import { GROUPS, SECTIONS, sectionMatches, sectionOfHash, subPageOfMatch } from './sections';

function sectionNav() {
  return screen.getByRole('navigation', { name: 'Settings sections' });
}

// Panel names per section; a panel without a heading takes the section name.
const PANELS: Record<string, string[]> = {
  general: ['General'],
  appearance: ['Theme', 'Claude theme'],
  interface: ['Look', 'Board', 'Sidebar'],
  notifications: [
    'Delivery',
    'Events',
    'Quiet hours',
    'Phone and chat',
    'ntfy',
    'Telegram',
    'Discord',
  ],
  themes: ['Installed themes', 'Theme catalog'],
  snippets: ['CSS snippets'],
  projects: ['Projects'],
  'ticket-templates': ['Ticket templates'],
  accounts: ['Accounts'],
  usage: ['Usage'],
  plugin: ['Claude plugin'],
  backups: ['Backups'],
  'memory-sources': ['Memory sources'],
  'memory-backup': ['Memory backup'],
  customizations: ['Customizations'],
  dispatcher: ['Dispatcher'],
  teams: ['Teams'],
  security: ['Security'],
};

const dispatcherRoutes = {
  'GET /api/v1/dispatcher/config': () => json(200, configView()),
  'GET /api/v1/accounts': () => json(200, { items: [], accountsDir: '/data/accounts' }),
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
    const group = screen.getByRole('radiogroup', { name: 'Theme' });
    expect(within(group).getByRole('radio', { name: 'NULLRADIX' })).toBeChecked();
    expect(document.documentElement.dataset['theme']).toBe('dark');

    await userEvent.click(within(group).getByRole('radio', { name: 'Light' }));

    expect(within(group).getByRole('radio', { name: 'Light' })).toBeChecked();
    expect(document.documentElement.dataset['theme']).toBe('light');
    expect(document.documentElement.dataset['themeMode']).toBe('light');
    expect(window.localStorage.getItem(THEME_STORAGE_KEY)).toBe('light');
  });

  it('follows the system scheme in system mode', () => {
    const media = mockMatchMedia(false);
    window.localStorage.setItem(THEME_STORAGE_KEY, 'system');
    renderApp('/settings#appearance');
    expect(screen.getByRole('radio', { name: 'System' })).toBeChecked();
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
      const titles = within(list)
        .getAllByRole('link')
        .filter((link) => !link.closest('.settings-subnav'))
        .map((link) => link.textContent);
      const expected = SECTIONS.filter((section) => section.group === group.id);
      expect(titles).toEqual(expected.map((section) => section.title));
    }
    expect(new Set(SECTIONS.map((section) => section.id)).size).toBe(SECTIONS.length);
  });

  it('opens the first section without an address hash', () => {
    renderApp('/settings');
    expect(screen.getByRole('heading', { level: 1, name: 'Settings' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { level: 2, name: 'General' })).toBeInTheDocument();
    const link = within(sectionNav()).getByRole('link', { name: 'General' });
    expect(link).toHaveAttribute('aria-current', 'page');
    expect(link).toHaveClass('active');
  });

  it.each(SECTIONS.map((section) => [section.id, section] as const))(
    'opens %s from its address and shows its panels',
    (id, section) => {
      fakeApi(dispatcherRoutes);
      renderApp(`/settings#${id}`);
      expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(
        new RegExp(`^${section.title}`),
      );
      expect(within(sectionNav()).getByRole('link', { name: section.title })).toHaveAttribute(
        'aria-current',
        section.subs ? 'true' : 'page',
      );
      const names = PANELS[id] ?? [];
      for (const name of names) {
        expect(
          screen.getByRole('region', { name: (value) => value.startsWith(name) }),
        ).toBeVisible();
      }
      expect(screen.getAllByRole('region')).toHaveLength(names.length);
    },
  );

  it('has a panel list for every section', () => {
    expect(Object.keys(PANELS).sort()).toEqual(SECTIONS.map((section) => section.id).sort());
  });

  it('falls back to the first section for an unknown hash', () => {
    renderApp('/settings#nothing-here');
    expect(screen.getByRole('heading', { level: 2, name: 'General' })).toBeInTheDocument();
  });

  it('opens the first section for the hash of a confirmation link on a fresh load', () => {
    renderApp('/settings#confirm=abc');
    expect(screen.getByRole('heading', { level: 2, name: 'General' })).toBeInTheDocument();
  });

  it('keeps the shown section and its edits when a confirmation link sets the hash', async () => {
    fakeApi(dispatcherRoutes);
    const confirm = vi.spyOn(window, 'confirm');
    const { router } = renderApp('/settings#dispatcher/operation');
    const form = await screen.findByRole('form', { name: 'Dispatcher configuration' });
    const field = within(form).getByRole('textbox', { name: 'Parallel tickets (WIP)' });
    await userEvent.type(field, '7');

    await act(async () => {
      await router.navigate('/settings#confirm=abc');
    });

    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Dispatcher / Operation');
    expect(screen.getByRole('form', { name: 'Dispatcher configuration' })).toBe(form);
    expect(field).toHaveValue('17');
    expect(confirm).not.toHaveBeenCalled();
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
    expect(screen.queryByRole('region', { name: 'General' })).not.toBeInTheDocument();
  });

  it('focuses the heading when the link of the shown section is chosen again', async () => {
    renderApp('/settings#projects');
    await userEvent.click(within(sectionNav()).getByRole('link', { name: 'Projects' }));
    expect(screen.getByRole('heading', { level: 2, name: 'Projects' })).toHaveFocus();
  });

  it('follows typed addresses and the history buttons between sections', async () => {
    const { router } = renderApp('/settings#projects');
    await act(async () => {
      await router.navigate('/settings#accounts');
    });
    expect(screen.getByRole('heading', { level: 2, name: 'Accounts' })).toBeInTheDocument();
    await act(async () => {
      await router.navigate(-1);
    });
    expect(screen.getByRole('heading', { level: 2, name: 'Projects' })).toBeInTheDocument();
    await act(async () => {
      await router.navigate(1);
    });
    expect(screen.getByRole('heading', { level: 2, name: 'Accounts' })).toBeInTheDocument();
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
    fakeApi(dispatcherRoutes);
    renderApp('/settings');
    within(sectionNav()).getByRole('link', { name: 'Dispatcher' }).focus();
    await userEvent.keyboard('{Enter}');
    expect(screen.getByRole('heading', { level: 2 })).toHaveFocus();
    expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(/^Dispatcher/);
  });

  it('draws a plain line icon in front of every section and every sub-page', () => {
    fakeApi(dispatcherRoutes);
    renderApp('/settings#dispatcher');
    const links = within(sectionNav()).getAllByRole('link');
    expect(links.length).toBeGreaterThan(SECTIONS.length);
    for (const link of links) {
      const icon = link.querySelector('svg');
      expect(icon).toHaveClass('nav-icon');
      expect(icon?.querySelector('path')?.getAttribute('d')).toMatch(/^M/);
    }
  });

  it('scrolls the shown link into view', () => {
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp('/settings#projects');
    expect(scroll).toHaveBeenCalledWith({ block: 'nearest', inline: 'nearest' });
    expect(scroll.mock.contexts[0]).toBe(
      within(sectionNav()).getByRole('link', { name: 'Projects' }),
    );
  });

  it('brings the shown link into view again once the web fonts are loaded', async () => {
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    let loaded = (): void => undefined;
    const ready = new Promise<void>((resolve) => {
      loaded = resolve;
    });
    Object.defineProperty(document, 'fonts', { configurable: true, value: { ready } });
    try {
      renderApp('/settings#projects');
      const before = scroll.mock.calls.length;
      await act(async () => {
        loaded();
        await ready;
      });
      expect(scroll.mock.calls.length).toBe(before + 1);
    } finally {
      Reflect.deleteProperty(document, 'fonts');
    }
  });

  it('keeps the shown link in view when the window is resized', () => {
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp('/settings#projects');
    const before = scroll.mock.calls.length;
    act(() => {
      window.dispatchEvent(new Event('resize'));
    });
    expect(scroll.mock.calls.length).toBe(before + 1);
  });

  describe('dispatcher sub-pages', () => {
    beforeEach(() => {
      fakeApi(dispatcherRoutes);
    });

    it('lists the sub-pages under the link of the open section only', () => {
      renderApp('/settings#dispatcher');
      const subnav = within(sectionNav()).getByRole('list', { name: 'Dispatcher pages' });
      expect(
        within(subnav)
          .getAllByRole('link')
          .map((link) => link.textContent),
      ).toEqual(DISPATCHER_PAGES.map((page) => page.label));
    });

    it('has no sub-page list while another section is open', () => {
      renderApp('/settings#projects');
      expect(within(sectionNav()).queryByRole('list', { name: 'Dispatcher pages' })).toBeNull();
    });

    it('opens the first sub-page without one in the address and for an unknown one', () => {
      renderApp('/settings#dispatcher/nothing');
      expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(
        `Dispatcher / ${DISPATCHER_PAGES[0].label}`,
      );
    });

    it.each(DISPATCHER_PAGES.map((page) => [page.id, page] as const))(
      'opens %s from its address with a breadcrumb and its hint',
      (id, page) => {
        renderApp(`/settings#dispatcher/${id}`);
        expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(
          `Dispatcher / ${page.label}`,
        );
        expect(screen.getByText(page.hint)).toBeInTheDocument();
        const link = within(sectionNav()).getByRole('link', { name: page.label });
        expect(link).toHaveAttribute('aria-current', 'page');
        expect(link).toHaveClass('active');
      },
    );

    it('goes to a sub-page with a click and back to the first one with the section link', async () => {
      const { router } = renderApp('/settings#dispatcher');
      await userEvent.click(within(sectionNav()).getByRole('link', { name: 'Profiles and rules' }));
      expect(router.state.location.hash).toBe('#dispatcher/profiles');
      expect(screen.getByRole('heading', { level: 2 })).toHaveFocus();
      await userEvent.click(within(sectionNav()).getByRole('link', { name: 'Dispatcher' }));
      expect(router.state.location.hash).toBe('#dispatcher');
      expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent('Dispatcher / Operation');
    });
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
      expect(within(nav).queryByRole('list', { name: 'App' })).not.toBeInTheDocument();
    });

    it('keeps the message region mounted and fills it when nothing matches', async () => {
      renderApp('/settings');
      const nav = sectionNav();
      const status = within(nav).getByRole('status');
      expect(status).toBeEmptyDOMElement();
      const filter = within(nav).getByRole('searchbox');
      await userEvent.type(filter, 'zzzz');
      expect(within(nav).getByRole('status')).toBe(status);
      expect(status).toHaveTextContent('No settings match.');
      expect(within(nav).queryAllByRole('link')).toHaveLength(0);
      await userEvent.keyboard('{Escape}');
      expect(filter).toHaveValue('');
      expect(status).toBeEmptyDOMElement();
      expect(within(nav).getAllByRole('link').length).toBeGreaterThanOrEqual(SECTIONS.length);
    });

    it('opens the first match with Enter', async () => {
      const { router } = renderApp('/settings');
      await userEvent.type(within(sectionNav()).getByRole('searchbox'), 'catalog{Enter}');
      expect(router.state.location.hash).toBe('#themes');
      expect(screen.getByRole('heading', { level: 2, name: 'Themes' })).toBeInTheDocument();
    });

    it('opens the sub-page that holds the match with Enter', async () => {
      fakeApi(dispatcherRoutes);
      const { router } = renderApp('/settings');
      await userEvent.type(within(sectionNav()).getByRole('searchbox'), 'reserve{Enter}');
      expect(router.state.location.hash).toBe('#dispatcher/accounts');
      expect(screen.getByRole('heading', { level: 2 })).toHaveTextContent(
        'Dispatcher / Account choice',
      );
    });

    it('opens the first sub-page when the words are spread over several pages', async () => {
      fakeApi(dispatcherRoutes);
      const { router } = renderApp('/settings');
      await userEvent.type(
        within(sectionNav()).getByRole('searchbox'),
        'reserve escalation{Enter}',
      );
      expect(router.state.location.hash).toBe('#dispatcher');
    });

    it.each([
      ['reserve', 'accounts'],
      ['escalation', 'profiles'],
      ['allowed tools', 'claude'],
      ['timeout', 'merging'],
      ['label', 'operation'],
      ['template', 'prompts'],
    ])('finds the sub-page of the word %s', (word, page) => {
      const dispatcher = SECTIONS.find((section) => section.id === 'dispatcher');
      expect(dispatcher && subPageOfMatch(dispatcher, word)).toBe(page);
    });

    it('names no sub-page for a section without any', () => {
      const projects = SECTIONS.find((section) => section.id === 'projects');
      expect(projects && subPageOfMatch(projects, 'key')).toBeUndefined();
    });

    it('matches several words in any order and ignores case', () => {
      const dispatcher = SECTIONS.find((section) => section.id === 'dispatcher');
      expect(dispatcher && sectionMatches(dispatcher, 'WIP  window')).toBe(true);
      expect(dispatcher && sectionMatches(dispatcher, 'wip zzzz')).toBe(false);
    });
  });

  describe('the section of an address', () => {
    it('names a section and its first sub-page', () => {
      expect(sectionOfHash('#dispatcher')).toMatchObject({
        section: { id: 'dispatcher' },
        sub: DISPATCHER_PAGES[0].id,
      });
    });

    it('names no sub-page for a section without any', () => {
      expect(sectionOfHash('#projects')).toMatchObject({ section: { id: 'projects' } });
      expect(sectionOfHash('#projects')?.sub).toBeUndefined();
    });

    it('names nothing for other hashes and for broken escapes', () => {
      expect(sectionOfHash('')).toBeNull();
      expect(sectionOfHash('#confirm=abc')).toBeNull();
      expect(sectionOfHash('#%E0%A4%A')).toBeNull();
    });
  });
});
