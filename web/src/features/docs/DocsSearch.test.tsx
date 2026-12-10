import { act, fireEvent, screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  BOARD_ID,
  LIST,
  READY,
  doc,
  docsServer,
  file,
  type DocsState,
} from '../../test/docsServer';
import type { Handler } from '../../test/fakeApi';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { HIGHLIGHT_NAME } from './docHighlight';
import { docKeys, type DocHit } from './queries';

const SEARCH = `${LIST}/search`;
const SPEC = 'docs/superpowers/specs/2026-12-01-login-design.md';
const PLAN = 'docs/superpowers/plans/2026-12-01-login.md';
const ADR = 'docs/adr/0001-store.md';
const TEXT = ['# Login design', '', 'Sign in with a login form.', '', 'Then sign out.', ''].join(
  '\n',
);
const SEEN = `nullradix-docs-seen-${BOARD_ID}`;

const HITS: DocHit[] = [
  { path: SPEC, line: 3, excerpt: 'Sign in with a login form.' },
  { path: PLAN, line: 7, excerpt: 'Build the login page' },
];

function server(
  hits: Handler | DocHit[] = HITS,
  initial: Partial<DocsState> = {},
  extra: Record<string, Handler> = {},
) {
  return docsServer(
    {
      items: [
        doc(SPEC, { title: 'Login design' }),
        doc(PLAN, { title: 'Login plan' }),
        doc(ADR, { title: 'Use SQLite' }),
      ],
      files: new Map([
        [SPEC, file(SPEC, TEXT, { title: 'Login design' })],
        [PLAN, file(PLAN, '# Login plan\n\nSteps.\n')],
      ]),
      ...initial,
    },
    {
      [`GET ${SEARCH}`]:
        typeof hits === 'function' ? hits : () => json(200, { items: hits, truncated: false }),
      ...extra,
    },
  );
}

function hitLink(list: HTMLElement, index: number): HTMLElement {
  const found = within(list).getAllByRole('link')[index];
  if (found === undefined) throw new Error('no such hit');
  return found;
}

// The text of the element the first call scrolled to.
function scrolled(scroll: { mock: { contexts: unknown[] } }): string | null {
  const [context] = scroll.mock.contexts;
  return context instanceof HTMLElement ? context.textContent : null;
}

const queries = (api: ReturnType<typeof server>) =>
  api.requests(`GET ${SEARCH}`).map((request) => new URL(request.url).searchParams.get('q'));

const searchBox = () => screen.getByRole('searchbox', { name: 'Search document text' });
const treeitem = (name: string) => screen.getByRole('treeitem', { name });

function searchMode() {
  fireEvent.click(screen.getByRole('radio', { name: 'Search text' }));
}

function type(value: string) {
  fireEvent.change(searchBox(), { target: { value } });
}

class FakeHighlight extends Set<Range> {
  constructor(...ranges: Range[]) {
    super(ranges);
  }
}

function stubHighlights() {
  const highlights = new Map<string, FakeHighlight>();
  vi.stubGlobal('CSS', { highlights });
  vi.stubGlobal('Highlight', FakeHighlight);
  return highlights;
}

const marked = (highlights: Map<string, FakeHighlight>) =>
  [...(highlights.get(HIGHLIGHT_NAME) ?? [])].map((range) => range.toString());

afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

describe('the docs search', () => {
  it('swaps the field to a text search and leaves the chips to the names', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(screen.getByRole('searchbox', { name: 'Filter documents' })).toBeInTheDocument();
    expect(screen.getByRole('group', { name: 'Kind' })).toBeInTheDocument();
    searchMode();
    expect(searchBox()).toHaveAttribute('maxlength', '200');
    expect(screen.queryByRole('tree')).not.toBeInTheDocument();
    expect(screen.queryByRole('group', { name: 'Kind' })).not.toBeInTheDocument();
    expect(screen.getByText('Type at least 2 characters.')).toBeInTheDocument();
    fireEvent.click(screen.getByRole('radio', { name: 'Names' }));
    expect(await screen.findByRole('tree', { name: 'Documents' })).toBeInTheDocument();
  });

  it('keeps the name filter and the typed search apart', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    fireEvent.change(screen.getByRole('searchbox', { name: 'Filter documents' }), {
      target: { value: 'store' },
    });
    searchMode();
    expect(searchBox()).toHaveValue('');
    type('login');
    fireEvent.click(screen.getByRole('radio', { name: 'Names' }));
    expect(screen.getByRole('searchbox', { name: 'Filter documents' })).toHaveValue('store');
  });

  it('asks only after a pause, never below two characters, and trims the text', async () => {
    const api = server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] });
    searchMode();
    type('a');
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1000);
    });
    expect(queries(api)).toEqual([]);
    expect(screen.getByText('Type at least 2 characters.')).toBeInTheDocument();

    for (const text of ['lo', 'log', ' login ']) {
      type(text);
      await act(async () => {
        await vi.advanceTimersByTimeAsync(100);
      });
    }
    await act(async () => {
      await vi.advanceTimersByTimeAsync(149);
    });
    expect(queries(api)).toEqual([]);
    expect(screen.getByText('Searching...')).toBeInTheDocument();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(queries(api)).toEqual(['login']);
  });

  it('stops a search at once when the text becomes too short', async () => {
    const api = server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('login');
    expect(await screen.findByRole('list', { name: 'Search hits' })).toBeInTheDocument();
    type('l');
    expect(screen.queryByRole('list', { name: 'Search hits' })).not.toBeInTheDocument();
    expect(screen.getByText('Type at least 2 characters.')).toBeInTheDocument();
    expect(queries(api)).toEqual(['login']);
  });

  it('lists the hits as path and line with the term marked in the excerpt', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('Login');
    const list = await screen.findByRole('list', { name: 'Search hits' });
    expect(screen.getByText('2 hits')).toBeInTheDocument();
    expect(hitLink(list, 0)).toHaveTextContent(`${SPEC}:3Sign in with a login form.`);
    for (const index of [0, 1]) {
      expect(within(hitLink(list, index)).getByText('login', { selector: 'mark' })).toBeVisible();
    }
  });

  it('says there are no hits', async () => {
    server([]);
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('zzz');
    expect(await screen.findByText('No hits.')).toBeInTheDocument();
    expect(screen.queryByRole('list', { name: 'Search hits' })).not.toBeInTheDocument();
  });

  it('says when the first hits are all that is shown', async () => {
    server(() => json(200, { items: HITS, truncated: true }));
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('login');
    expect(await screen.findByText('Showing the first 100 hits.')).toBeInTheDocument();
  });

  it('shows no such line for a complete answer', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('login');
    await screen.findByRole('list', { name: 'Search hits' });
    expect(screen.queryByText('Showing the first 100 hits.')).not.toBeInTheDocument();
  });

  it('shows what the daemon says about the field under the field', async () => {
    server(() =>
      problem(422, 'doc-query-invalid', 'the text is not valid', [
        { field: 'q', message: 'Use 2 to 200 characters.' },
      ]),
    );
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('login');
    expect(await screen.findByText('Use 2 to 200 characters.')).toBeInTheDocument();
    expect(searchBox()).toBeInvalid();
    expect(searchBox()).toHaveAccessibleDescription('Use 2 to 200 characters.');
    expect(screen.queryByText('Could not search the documents.')).not.toBeInTheDocument();
  });

  it('offers a retry when the search fails for another reason', async () => {
    let fail = true;
    server(() =>
      fail
        ? problem(500, 'internal', 'the daemon failed')
        : json(200, { items: HITS, truncated: false }),
    );
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('login');
    expect(await screen.findByText('Could not search the documents.')).toBeInTheDocument();
    expect(searchBox()).not.toBeInvalid();
    fail = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('list', { name: 'Search hits' })).toBeInTheDocument();
  });

  it('opens the document of a hit with the term in the address', async () => {
    server();
    const { router } = renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('  login ');
    const list = await screen.findByRole('list', { name: 'Search hits' });
    await userEvent.click(hitLink(list, 0));
    const params = new URLSearchParams(router.state.location.search);
    expect(params.get('path')).toBe(SPEC);
    expect(params.get('q')).toBe('login');
    expect(await screen.findByRole('article', { name: 'Login design' })).toBeInTheDocument();
    expect(screen.getByRole('list', { name: 'Search hits' })).toBeInTheDocument();
  });

  it('marks the hit of the document that is open', async () => {
    server();
    renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=login`);
    const list = await screen.findByRole('list', { name: 'Search hits' });
    expect(hitLink(list, 0)).toHaveAttribute('aria-current', 'page');
    expect(hitLink(list, 1)).not.toHaveAttribute('aria-current');
  });

  it('marks no hit after the term of the address was typed over', async () => {
    const api = server();
    renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=login`);
    await screen.findByRole('list', { name: 'Search hits' });
    type('form');
    await vi.waitFor(() => {
      expect(queries(api)).toContain('form');
    });
    const list = await screen.findByRole('list', { name: 'Search hits' });
    expect(hitLink(list, 0)).not.toHaveAttribute('aria-current');
  });

  it('opens in the text search when the address holds a term', async () => {
    const api = server();
    renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=login`);
    expect(await screen.findByRole('list', { name: 'Search hits' })).toBeInTheDocument();
    expect(searchBox()).toHaveValue('login');
    expect(queries(api)).toEqual(['login']);
  });

  it('drops the term when a document is chosen by name', async () => {
    server();
    const { router } = renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=login`);
    await screen.findByRole('list', { name: 'Search hits' });
    fireEvent.click(screen.getByRole('radio', { name: 'Names' }));
    await userEvent.click(await screen.findByRole('link', { name: '0001-store.md' }));
    const params = new URLSearchParams(router.state.location.search);
    expect(params.get('path')).toBe(ADR);
    expect(params.has('q')).toBe(false);
  });

  it('closes the drawer when a hit is chosen', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('login');
    const list = await screen.findByRole('list', { name: 'Search hits' });
    const bench = screen.getByRole('complementary', { name: 'Files' }).parentElement;
    await userEvent.click(screen.getByRole('button', { name: 'Files' }));
    expect(bench).toHaveAttribute('data-panel', 'files');
    await userEvent.click(hitLink(list, 0));
    expect(bench).toHaveAttribute('data-panel', 'none');
  });
});

describe('the term marked in the document', () => {
  it('marks every place in the rendered text and scrolls to the first', async () => {
    server();
    const highlights = stubHighlights();
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=login`);
    await screen.findByRole('article', { name: 'Login design' });
    expect(marked(highlights)).toEqual(['Login', 'login']);
    expect(scroll).toHaveBeenCalledTimes(1);
    expect(scroll).toHaveBeenCalledWith({ block: 'center' });
    expect(scrolled(scroll)).toBe('Login design');
  });

  it('marks nothing for a term of one character', async () => {
    server();
    const highlights = stubHighlights();
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=l`);
    await screen.findByRole('article', { name: 'Login design' });
    expect(highlights.has(HIGHLIGHT_NAME)).toBe(false);
    expect(scroll).not.toHaveBeenCalled();
  });

  it('marks nothing and scrolls nowhere without a term', async () => {
    server();
    const highlights = stubHighlights();
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp(`/docs?path=${encodeURIComponent(SPEC)}`);
    await screen.findByRole('article', { name: 'Login design' });
    expect(highlights.size).toBe(0);
    expect(scroll).not.toHaveBeenCalled();
  });

  it('scrolls where the browser cannot mark', async () => {
    server();
    vi.stubGlobal('CSS', {});
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=login`);
    await screen.findByRole('article', { name: 'Login design' });
    expect(scroll).toHaveBeenCalledTimes(1);
  });

  it('removes the marks when another document is opened', async () => {
    server();
    const highlights = stubHighlights();
    renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=login`);
    await screen.findByRole('article', { name: 'Login design' });
    expect(marked(highlights)).toHaveLength(2);
    fireEvent.click(screen.getByRole('radio', { name: 'Names' }));
    await userEvent.click(await screen.findByRole('link', { name: '0001-store.md' }));
    expect(highlights.has(HIGHLIGHT_NAME)).toBe(false);
  });

  it('marks the new text again after a refresh but does not scroll again', async () => {
    const api = server();
    const highlights = stubHighlights();
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    const { queryClient } = renderApp(`/docs?path=${encodeURIComponent(SPEC)}&q=login`);
    await screen.findByRole('article', { name: 'Login design' });
    expect(scroll).toHaveBeenCalledTimes(1);

    const next = ['# Login design', '', 'A text.', '', 'Login here, login there.', ''];
    api.state.items = api.state.items.map((item) =>
      item.path === SPEC ? { ...item, modifiedAt: 2000 } : item,
    );
    api.state.files.set(
      SPEC,
      file(SPEC, next.join('\n'), { title: 'Login design', modifiedAt: 2000 }),
    );
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: docKeys.all });
    });
    expect(await screen.findByText('A text.')).toBeInTheDocument();
    expect(marked(highlights)).toEqual(['Login', 'Login', 'login']);
    expect(scroll).toHaveBeenCalledTimes(1);
  });

  it('scrolls again when the same hit is chosen again', async () => {
    server();
    stubHighlights();
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    searchMode();
    type('login');
    const list = await screen.findByRole('list', { name: 'Search hits' });
    const hit = hitLink(list, 0);
    await userEvent.click(hit);
    await screen.findByRole('article', { name: 'Login design' });
    expect(scroll).toHaveBeenCalledTimes(1);
    await userEvent.click(hit);
    expect(scroll).toHaveBeenCalledTimes(2);
  });
});

describe('the new markers', () => {
  const stamped = (spec: number, rest: number): Partial<DocsState> => ({
    items: [
      doc(SPEC, { title: 'Login design', modifiedAt: spec }),
      doc(PLAN, { title: 'Login plan', modifiedAt: rest }),
      doc(ADR, { title: 'Use SQLite', modifiedAt: rest }),
    ],
  });

  // the time is saved once the list is no longer being read again
  async function savedAs(time: string) {
    await vi.waitFor(() => {
      expect(window.localStorage.getItem(SEEN)).toBe(time);
    });
  }

  it('marks nothing on a first visit and remembers the newest time', async () => {
    server(HITS, stamped(2000, 1000));
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    await savedAs('2000');
    expect(document.querySelector('.docs-new-dot')).toBeNull();
  });

  it('marks the documents newer than the time of the last visit', async () => {
    server(HITS, stamped(2000, 1000));
    window.localStorage.setItem(SEEN, '1500');
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(treeitem('2026-12-01-login-design.md, new')).toBeInTheDocument();
    expect(treeitem('2026-12-01-login.md')).toBeInTheDocument();
    expect(treeitem('0001-store.md')).toBeInTheDocument();
    expect(document.querySelectorAll('.docs-new-dot')).toHaveLength(1);
  });

  it('keeps the dots for the whole visit while the newest time is saved', async () => {
    server(HITS, stamped(2000, 1000));
    window.localStorage.setItem(SEEN, '1500');
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    await savedAs('2000');
    expect(treeitem('2026-12-01-login-design.md, new')).toBeInTheDocument();
  });

  it('shows the dot on a folded folder that hides a new document', async () => {
    server(HITS, stamped(2000, 1000));
    window.localStorage.setItem(SEEN, '1500');
    window.localStorage.setItem(
      `nullradix-docs-open-${BOARD_ID}`,
      JSON.stringify(['dir:docs/superpowers/specs', 'dir:docs/adr']),
    );
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(treeitem('specs, has new documents')).toBeInTheDocument();
    expect(treeitem('adr')).toBeInTheDocument();
    expect(screen.queryByRole('treeitem', { name: '2026-12-01-login-design.md, new' })).toBeNull();
  });

  it('marks a document that arrives while a first visit is open', async () => {
    const api = server(HITS, stamped(2000, 1000));
    const { queryClient } = renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    await savedAs('2000');
    api.state.items = [...api.state.items, doc('docs/clarification/map.md', { modifiedAt: 3000 })];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: docKeys.all });
    });
    expect(await screen.findByRole('treeitem', { name: 'map.md, new' })).toBeInTheDocument();
    await savedAs('3000');
  });

  it('marks nothing when the checkout comes after a first visit that had none', async () => {
    const api = server(HITS, {
      source: { state: 'no-checkout', repositoryName: 'arches' },
      items: [],
    });
    const { queryClient } = renderApp('/docs');
    await screen.findByText('The repository of this board has no checkout on this machine.');
    await vi.waitFor(() => {
      expect(queryClient.isFetching()).toBe(0);
    });
    // the page renders again once the observers are told
    await act(async () => {
      await Promise.resolve();
    });
    expect(window.localStorage.getItem(SEEN)).toBeNull();
    api.state.source = READY;
    api.state.items = stamped(2000, 1000).items ?? [];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: docKeys.all });
    });
    await screen.findByRole('tree', { name: 'Documents' });
    await savedAs('2000');
    expect(document.querySelector('.docs-new-dot')).toBeNull();
    expect(screen.getByRole('link', { name: 'Docs' }).querySelector('.nav-count')).toBeNull();
  });

  it('marks nothing on a first visit although the nav read an older, empty list before', async () => {
    const api = server(HITS, { items: [] });
    const { router } = renderApp('/dashboard');
    const lists = () => api.requests(`GET ${LIST}`).length;
    await vi.waitFor(() => {
      expect(lists()).toBe(1);
    });
    api.state.items = stamped(2000, 1000).items ?? [];
    await act(async () => {
      await router.navigate('/docs');
    });
    await screen.findByRole('tree', { name: 'Documents' });
    expect(document.querySelector('.docs-new-dot')).toBeNull();
    expect(window.localStorage.getItem(SEEN)).toBe('2000');
  });
});

describe('the live refresh', () => {
  // only the interval is faked: the page and the nav set theirs when they mount
  async function watch(path = '/docs') {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const api = server(HITS, { items: [doc(SPEC, { title: 'Login design' })] });
    const view = renderApp(path);
    await screen.findByRole('tree', { name: 'Documents' });
    const lists = () => api.requests(`GET ${LIST}`).length;
    return { api, view, lists };
  }

  async function advance(ms: number) {
    await act(async () => {
      await vi.advanceTimersByTimeAsync(ms);
    });
  }

  it('reads the list when the page opens, though the nav has just read it', async () => {
    const api = server(HITS, { items: [doc(SPEC, { title: 'Login design' })] });
    const { router } = renderApp('/dashboard');
    const lists = () => api.requests(`GET ${LIST}`).length;
    await vi.waitFor(() => {
      expect(lists()).toBe(1);
    });
    await act(async () => {
      await router.navigate('/docs');
    });
    await screen.findByRole('tree', { name: 'Documents' });
    expect(lists()).toBe(2);
  });

  it('reads the list every 15 seconds while the page is open', async () => {
    const { lists } = await watch();
    const before = lists();
    await advance(14_999);
    expect(lists()).toBe(before);
    await advance(1);
    expect(lists()).toBe(before + 1);
    await advance(15_000);
    expect(lists()).toBe(before + 2);
  });

  it('stops reading when the page is left, though the nav keeps the list', async () => {
    const { view, lists } = await watch();
    await act(async () => {
      await view.router.navigate('/dashboard');
    });
    await advance(1000);
    const before = lists();
    await advance(60_000);
    expect(lists()).toBe(before);
  });

  it('does not read while the window is hidden', async () => {
    const { lists } = await watch();
    vi.spyOn(document, 'visibilityState', 'get').mockReturnValue('hidden');
    const before = lists();
    await advance(60_000);
    expect(lists()).toBe(before);
  });

  it('shows a changed document and a new one and keeps the folders as the person left them', async () => {
    const { api, lists } = await watch(`/docs?path=${encodeURIComponent(SPEC)}`);
    expect(await screen.findByText('Sign in with a login form.')).toBeInTheDocument();
    await userEvent.click(screen.getByText('docs/superpowers/specs'));
    expect(treeitem('docs/superpowers/specs')).toHaveAttribute('aria-expanded', 'false');

    api.state.items = [
      doc(SPEC, { title: 'Login design', modifiedAt: 2000 }),
      doc('docs/clarification/map.md'),
    ];
    api.state.files.set(
      SPEC,
      file(SPEC, '# Login design\n\nA newer text.\n', { title: 'Login design', modifiedAt: 2000 }),
    );
    const before = lists();
    await advance(15_000);
    expect(lists()).toBe(before + 1);
    expect(await screen.findByText('A newer text.')).toBeInTheDocument();
    expect(screen.getByRole('treeitem', { name: 'map.md' })).toBeInTheDocument();
    expect(treeitem('superpowers/specs, has new documents')).toHaveAttribute(
      'aria-expanded',
      'false',
    );
  });
});
