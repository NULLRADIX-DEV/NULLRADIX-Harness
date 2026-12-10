import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { liveRegistry } from '../../app/liveRegistry';
import { chooseBoard } from '../../test/boardPick';
import {
  BOARD_ID,
  FILE,
  LIST,
  PROJECT_ID,
  READY,
  SIDE_BOARD_ID,
  doc,
  docsServer,
  file,
  sectionsOf,
} from '../../test/docsServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { BOARD_STORAGE_KEY } from '../board/boardChoice';
import { docKeys } from './queries';

const SPEC = 'docs/superpowers/specs/2026-12-01-login-design.md';
const PLAN = 'docs/superpowers/plans/2026-12-01-login.md';
const ADR = 'docs/adr/0001-store.md';
const TEXT = [
  '# Login design',
  '',
  'Intro text.',
  '',
  '## Goals',
  '',
  'Sign in.',
  '',
  '### Details',
  '',
  'More.',
  '',
  '## Risks',
  '',
  'None.',
  '',
].join('\n');

function server(extra: Parameters<typeof docsServer>[1] = {}) {
  return docsServer(
    {
      items: [
        doc(SPEC, { title: 'Login design' }),
        doc(PLAN, { title: 'Login plan' }),
        doc(ADR, { title: 'Use SQLite' }),
        doc('GLOSSARY.md', { title: 'Glossary' }),
      ],
      files: new Map([
        [SPEC, file(SPEC, TEXT, { title: 'Login design' })],
        [PLAN, file(PLAN, '# Login plan\n\nSteps.\n')],
        ['GLOSSARY.md', file('GLOSSARY.md', '# Glossary\n\nTerms.\n')],
      ]),
    },
    extra,
  );
}

const at = (path: string) => `/docs?path=${encodeURIComponent(path)}`;
const treeitem = (name: string) => screen.getByRole('treeitem', { name });
const openFolders = (boardId = BOARD_ID) => `nullradix-docs-open-${boardId}`;

function names(): string[] {
  return screen
    .getAllByRole('treeitem')
    .map(
      (item) => `${item.getAttribute('aria-level') ?? ''}:${item.getAttribute('aria-label') ?? ''}`,
    );
}

const emptyState = (): HTMLElement => {
  const found = document.querySelector<HTMLElement>('.docs-page .empty-state');
  if (found === null) throw new Error('no empty state');
  return found;
};

describe('the docs page source states', () => {
  it('says the board has no repository and opens Manage boards', async () => {
    const api = server();
    api.state.source = { state: 'no-repository' };
    api.state.items = [];
    renderApp('/docs');
    expect(await screen.findByText('This board has no repository.')).toBeInTheDocument();
    await userEvent.click(within(emptyState()).getByRole('button', { name: 'Manage boards' }));
    expect(await screen.findByRole('dialog', { name: 'Manage boards' })).toBeInTheDocument();
    expect(api.requests(`GET ${FILE}`)).toHaveLength(0);
  });

  it('says the repository has no checkout on this machine', async () => {
    const api = server();
    api.state.source = { state: 'no-checkout', repositoryName: 'arches' };
    api.state.items = [];
    renderApp('/docs');
    expect(
      await screen.findByText('The repository of this board has no checkout on this machine.'),
    ).toBeInTheDocument();
    expect(
      within(emptyState()).queryByRole('button', { name: 'Manage boards' }),
    ).not.toBeInTheDocument();
  });

  it('names the folder that is gone and reads no document', async () => {
    const api = server();
    api.state.source = { state: 'checkout-gone', root: 'C:/work/arches' };
    api.state.items = [];
    renderApp(at('GLOSSARY.md'));
    expect(
      await screen.findByText('The checkout folder of this board is missing: C:/work/arches.'),
    ).toBeInTheDocument();
    expect(api.requests(`GET ${FILE}`)).toHaveLength(0);
  });

  it('says where documents come from when there are none yet', async () => {
    const api = server();
    api.state.items = [];
    renderApp('/docs');
    expect(await screen.findByText('No documents yet.')).toBeInTheDocument();
    expect(
      screen.getByText(
        'Specs and plans go to docs/superpowers, maps to docs/clarification, ADRs to docs/adr, terms to GLOSSARY.md.',
      ),
    ).toBeInTheDocument();
    expect(screen.queryByRole('tree')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Tools' })).not.toBeInTheDocument();
  });

  it('keeps the board picker where there are no documents', async () => {
    const api = server();
    api.state.source = { state: 'no-repository' };
    api.state.items = [];
    renderApp('/docs');
    await screen.findByText('This board has no repository.');
    expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent('ARC / Main');
  });

  it('shows a failed list with a retry', async () => {
    const api = server();
    let fail = true;
    api.set(`GET ${LIST}`, () =>
      fail
        ? problem(500, 'internal', 'the daemon failed')
        : json(200, { source: READY, items: [doc(SPEC)], truncated: false }),
    );
    renderApp('/docs');
    expect(await screen.findByText('Could not load the documents.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('tree', { name: 'Documents' })).toBeInTheDocument();
  });

  it('asks for a board when there is none', async () => {
    server({ 'GET /api/v1/boards': () => json(200, { items: [] }) });
    renderApp('/docs');
    expect(await screen.findByText('There is no board yet.')).toBeInTheDocument();
  });
});

describe('the docs page board', () => {
  const sideList = `/api/v1/projects/${PROJECT_ID}/boards/${SIDE_BOARD_ID}/docs`;
  const side = {
    [`GET ${sideList}`]: () =>
      json(200, {
        source: READY,
        items: [doc('GLOSSARY.md', { title: 'Side terms' })],
        truncated: false,
      }),
  };

  it('lets the address name the board without changing the shared choice', async () => {
    const api = server(side);
    window.localStorage.setItem(BOARD_STORAGE_KEY, BOARD_ID);
    renderApp(`/docs?board=${SIDE_BOARD_ID}`);
    expect(await screen.findByRole('treeitem', { name: 'GLOSSARY.md' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Board' })).toHaveTextContent('ARC / Side');
    expect(api.requests(`GET ${sideList}`)).not.toHaveLength(0);
    // the nav counts the chosen board; the tree shows the board of the address
    expect(screen.queryByRole('treeitem', { name: '2026-12-01-login-design.md' })).toBeNull();
    expect(window.localStorage.getItem(BOARD_STORAGE_KEY)).toBe(BOARD_ID);
  });

  it('follows the shared choice without a board in the address', async () => {
    const api = server(side);
    window.localStorage.setItem(BOARD_STORAGE_KEY, SIDE_BOARD_ID);
    renderApp('/docs');
    expect(await screen.findByRole('treeitem', { name: 'GLOSSARY.md' })).toBeInTheDocument();
    expect(api.requests(`GET ${LIST}`)).toHaveLength(0);
  });

  it('chooses the board for every page and drops what the address held', async () => {
    server(side);
    const { router } = renderApp(`/docs?board=${BOARD_ID}&path=${encodeURIComponent(SPEC)}&q=x`);
    await screen.findByRole('heading', { name: 'Goals' });
    await chooseBoard(screen.getByRole('button', { name: 'Board' }), 'Side');
    expect(await screen.findByRole('treeitem', { name: 'GLOSSARY.md' })).toBeInTheDocument();
    expect(window.localStorage.getItem(BOARD_STORAGE_KEY)).toBe(SIDE_BOARD_ID);
    expect(router.state.location.search).toBe('');
  });
});

describe('the docs page tree', () => {
  it('shows folders from the paths, folders first, with every document as a file', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(names()).toEqual([
      '1:docs',
      '2:adr',
      '3:0001-store.md',
      '2:superpowers',
      '3:plans',
      '4:2026-12-01-login.md',
      '3:specs',
      '4:2026-12-01-login-design.md',
      '1:GLOSSARY.md',
    ]);
    expect(screen.getByText('4 docs')).toBeInTheDocument();
  });

  it('opens a document into the address and marks it as the current one', async () => {
    server();
    const { router } = renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    await userEvent.click(screen.getByRole('link', { name: '2026-12-01-login-design.md' }));
    expect(new URLSearchParams(router.state.location.search).get('path')).toBe(SPEC);
    expect(await screen.findByRole('heading', { name: 'Goals' })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: '2026-12-01-login-design.md' })).toHaveAttribute(
      'aria-current',
      'page',
    );
    expect(screen.getByRole('link', { name: 'GLOSSARY.md' })).not.toHaveAttribute('aria-current');
  });

  it('keeps the other parts of the address when a document opens', async () => {
    server();
    const { router } = renderApp(`/docs?board=${BOARD_ID}`);
    await screen.findByRole('tree', { name: 'Documents' });
    await userEvent.click(screen.getByRole('link', { name: 'GLOSSARY.md' }));
    const params = new URLSearchParams(router.state.location.search);
    expect(params.get('board')).toBe(BOARD_ID);
    expect(params.get('path')).toBe('GLOSSARY.md');
  });

  it('folds and unfolds a folder with a click and keeps that after a remount', async () => {
    server();
    const first = renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    await userEvent.click(screen.getByText('adr'));
    expect(screen.queryByRole('treeitem', { name: '0001-store.md' })).not.toBeInTheDocument();
    expect(treeitem('adr')).toHaveAttribute('aria-expanded', 'false');
    expect(window.localStorage.getItem(openFolders())).toBe('["dir:docs/adr"]');
    first.unmount();

    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(treeitem('adr')).toHaveAttribute('aria-expanded', 'false');
    expect(screen.queryByRole('treeitem', { name: '0001-store.md' })).not.toBeInTheDocument();
    expect(treeitem('superpowers')).toHaveAttribute('aria-expanded', 'true');
  });

  it('keeps the open folders apart for each board', async () => {
    server();
    window.localStorage.setItem(openFolders(SIDE_BOARD_ID), '["dir:docs/adr"]');
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(treeitem('adr')).toHaveAttribute('aria-expanded', 'true');
  });

  it('unfolds the folders above a document opened from outside', async () => {
    server();
    window.localStorage.setItem(openFolders(), JSON.stringify(['dir:docs/adr', 'dir:docs']));
    renderApp(at(ADR));
    expect(await screen.findByRole('treeitem', { name: '0001-store.md' })).toBeInTheDocument();
    expect(treeitem('docs')).toHaveAttribute('aria-expanded', 'true');
    expect(window.localStorage.getItem(openFolders())).toBeNull();
  });

  it('moves over the rows with the arrow keys, Home and End', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    const user = userEvent.setup();
    act(() => {
      treeitem('docs').focus();
    });
    await user.keyboard('{ArrowDown}');
    expect(treeitem('adr')).toHaveFocus();
    await user.keyboard('{ArrowDown}');
    expect(treeitem('0001-store.md')).toHaveFocus();
    await user.keyboard('{ArrowUp}');
    expect(treeitem('adr')).toHaveFocus();
    await user.keyboard('{End}');
    expect(treeitem('GLOSSARY.md')).toHaveFocus();
    await user.keyboard('{ArrowDown}');
    expect(treeitem('GLOSSARY.md')).toHaveFocus();
    await user.keyboard('{Home}');
    expect(treeitem('docs')).toHaveFocus();
  });

  it('folds with the left key, unfolds with the right key and goes to the parent', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    const user = userEvent.setup();
    act(() => {
      treeitem('adr').focus();
    });
    await user.keyboard('{ArrowLeft}');
    expect(treeitem('adr')).toHaveAttribute('aria-expanded', 'false');
    await user.keyboard('{ArrowRight}');
    expect(treeitem('adr')).toHaveAttribute('aria-expanded', 'true');
    await user.keyboard('{ArrowRight}');
    expect(treeitem('0001-store.md')).toHaveFocus();
    await user.keyboard('{ArrowLeft}');
    expect(treeitem('adr')).toHaveFocus();
    await user.keyboard('{ArrowLeft}{ArrowLeft}');
    expect(treeitem('docs')).toHaveFocus();
  });

  it('opens a document with Enter and folds a folder with Space', async () => {
    server();
    const { router } = renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    const user = userEvent.setup();
    act(() => {
      treeitem('adr').focus();
    });
    await user.keyboard(' ');
    expect(treeitem('adr')).toHaveAttribute('aria-expanded', 'false');
    act(() => {
      treeitem('GLOSSARY.md').focus();
    });
    await user.keyboard('{Enter}');
    expect(new URLSearchParams(router.state.location.search).get('path')).toBe('GLOSSARY.md');
    expect(await screen.findByText('Terms.')).toBeInTheDocument();
  });

  it('has the first row as the only tab stop until a row has the focus', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    const stops = screen.getAllByRole('treeitem').filter((item) => item.tabIndex === 0);
    expect(stops).toEqual([treeitem('docs')]);
  });

  it('filters by file name or title, opens every folder of a hit and counts them', async () => {
    server();
    window.localStorage.setItem(openFolders(), JSON.stringify(['dir:docs/superpowers/plans']));
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(screen.queryByRole('treeitem', { name: '2026-12-01-login.md' })).not.toBeInTheDocument();
    await userEvent.type(screen.getByRole('searchbox', { name: 'Filter documents' }), 'LOGIN');
    expect(names()).toEqual([
      '1:docs/superpowers',
      '2:plans',
      '3:2026-12-01-login.md',
      '2:specs',
      '3:2026-12-01-login-design.md',
    ]);
    expect(screen.getByText('2 of 4')).toBeInTheDocument();
    await userEvent.clear(screen.getByRole('searchbox', { name: 'Filter documents' }));
    await userEvent.type(screen.getByRole('searchbox', { name: 'Filter documents' }), 'sqlite');
    expect(names()).toEqual(['1:docs/adr', '2:0001-store.md']);
  });

  it('says when no document matches the filter', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    await userEvent.type(screen.getByRole('searchbox', { name: 'Filter documents' }), 'zzz');
    expect(screen.getByText('No documents match.')).toBeInTheDocument();
    expect(screen.getByText('0 of 4')).toBeInTheDocument();
  });

  it('narrows to a group with the chips', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    const chips = within(screen.getByRole('group', { name: 'Kind' }));
    expect(chips.getAllByRole('button').map((chip) => chip.textContent)).toEqual([
      'All',
      'Specs',
      'Plans',
      'Glossary',
      'ADRs',
    ]);
    await userEvent.click(chips.getByRole('button', { name: 'Plans' }));
    expect(chips.getByRole('button', { name: 'Plans' })).toHaveAttribute('aria-pressed', 'true');
    expect(names()).toEqual(['1:docs/superpowers/plans', '2:2026-12-01-login.md']);
    expect(screen.getByText('1 of 4')).toBeInTheDocument();
    await userEvent.click(chips.getByRole('button', { name: 'All' }));
    expect(screen.getByText('4 docs')).toBeInTheDocument();
  });

  it('has no chips when the documents are of one group', async () => {
    const api = server();
    api.state.items = [doc(SPEC), doc('docs/superpowers/specs/b.md')];
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(screen.queryByRole('group', { name: 'Kind' })).not.toBeInTheDocument();
  });

  it('says that only the first documents are shown', async () => {
    const api = server();
    api.state.truncated = true;
    renderApp('/docs');
    expect(await screen.findByText('Only the first 500 documents are shown.')).toBeInTheDocument();
  });

  it('shows no such line for a complete list', async () => {
    server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    expect(screen.queryByText('Only the first 500 documents are shown.')).not.toBeInTheDocument();
  });

  it('reads the list again when a document, a board or a repository changes', async () => {
    const api = server();
    const { queryClient } = renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    for (const entity of ['doc', 'board', 'repository']) {
      expect(liveRegistry[entity]).toContainEqual(docKeys.all);
    }
    api.state.items = [...api.state.items, doc('docs/clarification/map.md')];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: docKeys.all });
    });
    expect(await screen.findByRole('treeitem', { name: 'map.md' })).toBeInTheDocument();
  });
});

describe('the docs page viewer', () => {
  it('asks to choose a document, and the tools wait for one', async () => {
    server();
    renderApp('/docs');
    expect(await screen.findByText('Choose a document to read.')).toBeInTheDocument();
    expect(screen.getByText('Open a document to see its contents.')).toBeInTheDocument();
  });

  it('shows the path, the rendered text and no note for an editable document', async () => {
    server();
    renderApp(at(SPEC));
    expect(await screen.findByRole('heading', { name: 'Goals', level: 2 })).toBeInTheDocument();
    const article = screen.getByRole('article', { name: 'Login design' });
    expect(within(article).getByText(SPEC)).toBeInTheDocument();
    expect(within(article).getByText('Sign in.')).toBeInTheDocument();
    expect(screen.queryByText('Read only')).not.toBeInTheDocument();
  });

  it('shows code, a table and a diagram of the document', async () => {
    const api = server();
    api.state.files.set(
      SPEC,
      file(SPEC, '# T\n\n```ts\nconst x = 1;\n```\n\n| a | b |\n|---|---|\n| 1 | 2 |\n'),
    );
    renderApp(at(SPEC));
    expect(await screen.findByText('const x = 1;')).toBeInTheDocument();
    expect(screen.getByRole('table')).toBeInTheDocument();
  });

  it('says a document without edit rights is read only', async () => {
    server();
    renderApp(at('GLOSSARY.md'));
    expect(await screen.findByText('Read only')).toBeInTheDocument();
    expect(screen.getByText('Terms.')).toBeInTheDocument();
  });

  it('does not read a document that is too large', async () => {
    const api = server();
    api.state.items = [doc(SPEC, { tooLarge: true })];
    renderApp(at(SPEC));
    expect(
      await screen.findByText('This document is larger than 2 MiB and is not shown.'),
    ).toBeInTheDocument();
    expect(api.requests(`GET ${FILE}`)).toHaveLength(0);
  });

  it('says when the daemon finds the document too large', async () => {
    const api = server();
    api.set(`GET ${FILE}`, () => problem(422, 'doc-too-large', 'too large'));
    renderApp(at(SPEC));
    expect(
      await screen.findByText('This document is larger than 2 MiB and is not shown.'),
    ).toBeInTheDocument();
  });

  it('says when the document is not there any more', async () => {
    const api = server();
    api.state.files.delete(SPEC);
    renderApp(at(SPEC));
    expect(await screen.findByText('This document is not there any more.')).toBeInTheDocument();
  });

  it('shows a failed read with a retry', async () => {
    const api = server();
    let fail = true;
    api.set(`GET ${FILE}`, () =>
      fail ? problem(500, 'internal', 'down') : json(200, file(SPEC, TEXT)),
    );
    renderApp(at(SPEC));
    expect(await screen.findByText('Could not load the document.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(await screen.findByRole('heading', { name: 'Goals' })).toBeInTheDocument();
  });

  it('keeps the text of the document while a newer one loads', async () => {
    const api = server();
    const { queryClient } = renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    api.set(`GET ${FILE}`, async () => {
      await gate;
      return json(200, file(SPEC, '# Login design\n\n## Newer section\n'));
    });
    api.state.items = [doc(SPEC, { title: 'Login design', modifiedAt: 2000 })];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: docKeys.list(BOARD_ID) });
    });
    await waitFor(() => {
      expect(api.requests(`GET ${FILE}`)).toHaveLength(2);
    });
    expect(screen.getByRole('heading', { name: 'Goals' })).toBeInTheDocument();
    release();
    expect(await screen.findByRole('heading', { name: 'Newer section' })).toBeInTheDocument();
    expect(screen.queryByRole('heading', { name: 'Goals' })).not.toBeInTheDocument();
  });

  it('shows nothing of the old document while another one loads', async () => {
    const api = server();
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    api.set(`GET ${FILE}`, () => new Promise<Response>(() => undefined));
    await userEvent.click(screen.getByRole('link', { name: '2026-12-01-login.md' }));
    await waitFor(() => {
      expect(screen.queryByRole('heading', { name: 'Goals' })).not.toBeInTheDocument();
    });
    expect(screen.getByText('Loading the document')).toBeInTheDocument();
  });

  it('gives every rendered heading its position', async () => {
    server();
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    const marks = screen
      .getAllByRole('heading')
      .filter((heading) => heading.hasAttribute('data-section'))
      .map((heading) => `${heading.dataset['section'] ?? ''}:${heading.textContent}`);
    expect(marks).toEqual(['0:Login design', '1:Goals', '2:Details', '3:Risks']);
  });
});

describe('the docs page contents', () => {
  it('lists the sections of the document, indented by level', async () => {
    server();
    renderApp(at(SPEC));
    const contents = within(await screen.findByRole('navigation', { name: 'Contents' }));
    expect(contents.getAllByRole('button').map((button) => button.textContent)).toEqual([
      'Login design',
      'Goals',
      'Details',
      'Risks',
    ]);
    expect(contents.getByRole('button', { name: 'Login design' })).toHaveStyle({
      paddingLeft: '8px',
    });
    expect(contents.getByRole('button', { name: 'Details' })).toHaveStyle({ paddingLeft: '32px' });
  });

  it('says a document has no headings', async () => {
    const api = server();
    api.state.files.set(SPEC, file(SPEC, 'Just text.\n'));
    renderApp(at(SPEC));
    expect(await screen.findByText('This document has no headings.')).toBeInTheDocument();
  });

  it('scrolls to the heading of the section that is clicked', async () => {
    server();
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    await userEvent.click(
      within(screen.getByRole('navigation', { name: 'Contents' })).getByRole('button', {
        name: 'Risks',
      }),
    );
    expect(scroll).toHaveBeenCalledTimes(1);
    expect(scroll).toHaveBeenCalledWith({ block: 'start' });
    expect((scroll.mock.contexts[0] as HTMLElement).textContent).toBe('Risks');
  });

  it('finds a heading by its text when the page draws other headings than the server counts', async () => {
    const api = server();
    api.state.files.set(
      SPEC,
      file(SPEC, TEXT, {
        sections: [{ heading: 'Ghost', level: 2, startLine: 1, endLine: 1 }, ...sectionsOf(TEXT)],
      }),
    );
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    const contents = within(screen.getByRole('navigation', { name: 'Contents' }));
    expect(contents.getByRole('button', { name: 'Ghost' })).toBeInTheDocument();
    await userEvent.click(contents.getByRole('button', { name: 'Goals' }));
    expect((scroll.mock.contexts[0] as HTMLElement).textContent).toBe('Goals');
    await userEvent.click(contents.getByRole('button', { name: 'Ghost' }));
    expect(scroll).toHaveBeenCalledTimes(1);
  });
});

describe('the docs page columns', () => {
  const bench = () => screen.getByRole('complementary', { name: 'Files' }).parentElement;
  const STORED = 'nullradix-docs-widths';

  it('uses the stored widths', async () => {
    server();
    window.localStorage.setItem(STORED, '{"tree":320,"tools":300}');
    renderApp(at(SPEC));
    await screen.findByRole('tree', { name: 'Documents' });
    expect(bench()?.style.getPropertyValue('--docs-tree-w')).toBe('320px');
    expect(bench()?.style.getPropertyValue('--docs-tools-w')).toBe('300px');
  });

  it.each(['junk', '{"tree":199,"tools":521}', '{"tree":"300"}'])(
    'keeps the automatic widths for %j',
    async (raw) => {
      server();
      window.localStorage.setItem(STORED, raw);
      renderApp('/docs');
      await screen.findByRole('tree', { name: 'Documents' });
      expect(bench()?.style.getPropertyValue('--docs-tree-w')).toBe('');
      expect(bench()?.style.getPropertyValue('--docs-tools-w')).toBe('');
    },
  );

  it('widens the tree with the right key and stores it', async () => {
    server();
    window.localStorage.setItem(STORED, '{"tree":300,"tools":null}');
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    act(() => {
      screen.getByRole('separator', { name: 'Resize the file tree' }).focus();
    });
    await userEvent.keyboard('{ArrowRight}');
    expect(window.localStorage.getItem(STORED)).toBe('{"tree":316,"tools":null}');
    expect(bench()?.style.getPropertyValue('--docs-tree-w')).toBe('316px');
  });

  it('widens the tools with the left key and goes back to the automatic width with Enter', async () => {
    server();
    window.localStorage.setItem(STORED, '{"tree":null,"tools":300}');
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    const handle = screen.getByRole('separator', { name: 'Resize the tools' });
    act(() => {
      handle.focus();
    });
    await userEvent.keyboard('{ArrowLeft}');
    expect(window.localStorage.getItem(STORED)).toBe('{"tree":null,"tools":316}');
    await userEvent.keyboard('{Enter}');
    expect(window.localStorage.getItem(STORED)).toBeNull();
    expect(bench()?.style.getPropertyValue('--docs-tools-w')).toBe('');
  });

  it('stops at the bounds of each column', async () => {
    server();
    window.localStorage.setItem(STORED, '{"tree":200,"tools":520}');
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    const tree = screen.getByRole('separator', { name: 'Resize the file tree' });
    expect(tree).toHaveAttribute('aria-valuemin', '200');
    expect(tree).toHaveAttribute('aria-valuemax', '520');
    const tools = screen.getByRole('separator', { name: 'Resize the tools' });
    expect(tools).toHaveAttribute('aria-valuemin', '220');
    expect(tools).toHaveAttribute('aria-valuemax', '520');
  });

  it('writes the width while dragging and stores it on release', async () => {
    server();
    Element.prototype.setPointerCapture = vi.fn();
    window.localStorage.setItem(STORED, '{"tree":300,"tools":null}');
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    const handle = screen.getByRole('separator', { name: 'Resize the file tree' });
    fireEvent.pointerDown(handle, { pointerId: 1, button: 0, isPrimary: true, clientX: 300 });
    fireEvent.pointerMove(handle, { pointerId: 1, clientX: 360 });
    expect(bench()?.style.getPropertyValue('--docs-tree-w')).toBe('360px');
    expect(window.localStorage.getItem(STORED)).toBe('{"tree":300,"tools":null}');
    fireEvent.pointerUp(handle, { pointerId: 1, clientX: 360 });
    expect(window.localStorage.getItem(STORED)).toBe('{"tree":360,"tools":null}');
  });
});

describe('the docs page drawers', () => {
  const bench = () => screen.getByRole('complementary', { name: 'Files' }).parentElement;
  const button = (name: string) => screen.getByRole('button', { name });

  async function ready(path = SPEC) {
    renderApp(at(path));
    await screen.findByRole('tree', { name: 'Documents' });
  }

  it('opens the tree and the tools by their buttons, one at a time', async () => {
    server();
    await ready();
    expect(bench()).toHaveAttribute('data-panel', 'none');
    await userEvent.click(button('Files'));
    expect(bench()).toHaveAttribute('data-panel', 'files');
    expect(button('Files')).toHaveAttribute('aria-pressed', 'true');
    await userEvent.click(button('Tools'));
    expect(bench()).toHaveAttribute('data-panel', 'tools');
    expect(button('Files')).toHaveAttribute('aria-pressed', 'false');
    await userEvent.click(button('Tools'));
    expect(bench()).toHaveAttribute('data-panel', 'none');
  });

  it('closes with Escape and gives the focus back to its button', async () => {
    server();
    await ready();
    await userEvent.click(button('Tools'));
    await userEvent.keyboard('{Escape}');
    expect(bench()).toHaveAttribute('data-panel', 'none');
    expect(button('Tools')).toHaveFocus();
  });

  it('closes on a click outside and stays open on a click inside', async () => {
    server();
    await ready();
    await userEvent.click(button('Files'));
    await userEvent.click(screen.getByRole('searchbox', { name: 'Filter documents' }));
    expect(bench()).toHaveAttribute('data-panel', 'files');
    await userEvent.click(screen.getByRole('region', { name: 'Document' }));
    expect(bench()).toHaveAttribute('data-panel', 'none');
  });

  it('closes after a document is chosen', async () => {
    server();
    await ready();
    await userEvent.click(button('Files'));
    await userEvent.click(screen.getByRole('link', { name: 'GLOSSARY.md' }));
    expect(bench()).toHaveAttribute('data-panel', 'none');
  });

  it('closes after a heading is chosen from the contents', async () => {
    server();
    await ready();
    await screen.findByRole('heading', { name: 'Goals' });
    await userEvent.click(button('Tools'));
    await userEvent.click(
      within(screen.getByRole('navigation', { name: 'Contents' })).getByRole('button', {
        name: 'Goals',
      }),
    );
    expect(bench()).toHaveAttribute('data-panel', 'none');
  });
});

describe('the Docs entry of the navigation', () => {
  it('opens the page and is marked as the current one', async () => {
    server();
    renderApp('/docs');
    expect(await screen.findByRole('heading', { level: 1, name: 'Docs' })).toBeInTheDocument();
    expect(screen.getByRole('link', { name: 'Docs' })).toHaveClass('active');
  });
});
