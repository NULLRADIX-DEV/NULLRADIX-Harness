import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, PROJECT_ID, boardServer } from '../../../test/boardServer';
import { doc, progressRow } from '../../../test/docsServer';
import { json, problem } from '../../../test/fakeApi';
import { renderApp } from '../../../test/renderApp';
import type { DependencyGraph } from '../../dependencies/queries';
import { NO_SPECS } from './SpecsDialog';
import type { SpecProgress } from './queries';

const PROGRESS = `/api/v1/projects/${PROJECT_ID}/spec-progress`;
const GRAPH = `/api/v1/projects/${PROJECT_ID}/dependency-graph`;
const DOCS = `/api/v1/projects/${PROJECT_ID}/boards/${BOARD_ID}/docs`;
const LOGIN = 'docs/superpowers/specs/2026-12-01-login-design.md';

const ROWS: SpecProgress[] = [
  progressRow(LOGIN, { total: 4, done: 1, blocked: 1, waiting: 1, open: 1, notNeeded: 1 }),
  progressRow('billing', { total: 2, done: 2 }),
  progressRow('empty'),
];

const GRAPH_ANSWER: DependencyGraph = {
  nodes: [
    {
      key: 'ARC-0001',
      title: 'Ticket 1',
      status: 'planned',
      column: 'planned',
      boardId: BOARD_ID,
      boardName: 'Main',
      spec: LOGIN,
      stepsDone: 0,
      stepsTotal: 0,
      external: false,
    },
  ],
  edges: [],
  criticalPath: [],
  cycleEdges: [],
  hiddenWithoutEdges: 0,
  hiddenDone: 0,
};

function serve(rows: SpecProgress[] = ROWS) {
  const { api } = boardServer();
  api.set(`GET ${PROGRESS}`, () => json(200, { items: rows }));
  api.set(`GET ${DOCS}`, () =>
    json(200, {
      source: { state: 'ready' },
      items: [
        doc('docs/superpowers/plans/2026-12-01-other.md', { specNames: ['other'] }),
        doc(LOGIN, { specNames: [LOGIN, '2026-12-01-login-design', 'login'] }),
      ],
      truncated: false,
    }),
  );
  api.set(`GET ${GRAPH}`, () => json(200, GRAPH_ANSWER));
  return api;
}

async function openSpecs() {
  renderApp('/board');
  await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(screen.getByRole('button', { name: 'Boards' }));
  await userEvent.click(screen.getByRole('menuitem', { name: 'Specs' }));
  return screen.findByRole('dialog', { name: 'Specs' });
}

// jsdom lays nothing out; the stage of the graph gets the size of a window
beforeEach(() => {
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(function (
    this: HTMLElement,
  ) {
    return this.classList.contains('graph-stage') ? new DOMRect(0, 0, 1200, 700) : new DOMRect();
  });
});

describe('the Specs dialog of the board', () => {
  it('lists the specs of this board with their counts, in the order the daemon sends', async () => {
    const api = serve();
    const dialog = await openSpecs();
    const list = await within(dialog).findByRole('list', { name: 'Specs' });
    const items = within(list).getAllByRole('listitem');
    expect(items).toHaveLength(3);
    const [login] = items;
    if (login === undefined) throw new Error('no item');
    expect(within(login).getByRole('button', { name: LOGIN })).toBeInTheDocument();
    expect(items[0]).toHaveTextContent(
      '1 of 4 done, 1 blocked, 1 waiting, 0 in progress, 1 open (1 not needed)',
    );
    expect(items[1]).toHaveTextContent(
      'billing2 of 2 done, 0 blocked, 0 waiting, 0 in progress, 0 open',
    );
    expect(items[2]).toHaveTextContent('emptyNo tickets');
    const asked = new URL(api.requests(`GET ${PROGRESS}`)[0]?.url ?? '').searchParams;
    expect(asked.get('boardId')).toBe(BOARD_ID);
  });

  it('draws the bar from the counts, in the colours of the groups', async () => {
    serve();
    const dialog = await openSpecs();
    const item = (await within(dialog).findAllByRole('listitem'))[0];
    const parts = Array.from(item?.querySelectorAll('.spec-progress-bar > span') ?? [], (part) => [
      part.getAttribute('data-part'),
      (part as HTMLElement).style.width,
    ]);
    expect(parts).toEqual([
      ['done', '25%'],
      ['blocked', '25%'],
      ['waiting', '25%'],
      ['open', '25%'],
    ]);
  });

  it('says when no ticket belongs to a spec', async () => {
    serve([]);
    const dialog = await openSpecs();
    expect(await within(dialog).findByText(NO_SPECS)).toBeInTheDocument();
    expect(within(dialog).queryByRole('list')).not.toBeInTheDocument();
  });

  it('shows a failed read with a retry', async () => {
    const api = serve();
    let fail = true;
    api.set(`GET ${PROGRESS}`, () =>
      fail ? problem(500, 'internal', 'the daemon failed') : json(200, { items: ROWS }),
    );
    const dialog = await openSpecs();
    expect(await within(dialog).findByText('Could not load the specs.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(dialog).getByRole('button', { name: 'Try again' }));
    expect(await within(dialog).findByRole('button', { name: 'billing' })).toBeInTheDocument();
  });

  it('opens the dependency graph of the spec that is clicked, with the raw spec as scope', async () => {
    const api = serve();
    const dialog = await openSpecs();
    await userEvent.click(await within(dialog).findByRole('button', { name: LOGIN }));
    const graph = await screen.findByRole('dialog', { name: 'Dependencies' });
    expect(await within(graph).findByText('1 ticket')).toBeInTheDocument();
    const asked = new URL(api.requests(`GET ${GRAPH}`)[0]?.url ?? '').searchParams;
    expect(asked.get('spec')).toBe(LOGIN);
    expect(asked.has('boardId')).toBe(false);
    expect(screen.getByRole('dialog', { name: 'Specs' })).toBeInTheDocument();
  });

  it('closes the graph with Escape first and gives the focus back to the spec', async () => {
    serve();
    const dialog = await openSpecs();
    const spec = await within(dialog).findByRole('button', { name: 'billing' });
    await userEvent.click(spec);
    await screen.findByRole('dialog', { name: 'Dependencies' });
    await userEvent.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Dependencies' })).not.toBeInTheDocument();
    });
    expect(screen.getByRole('dialog', { name: 'Specs' })).toBeInTheDocument();
    expect(spec).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog', { name: 'Specs' })).not.toBeInTheDocument();
  });

  it('opens a ticket of the graph and closes both dialogs', async () => {
    serve();
    const dialog = await openSpecs();
    await userEvent.click(await within(dialog).findByRole('button', { name: LOGIN }));
    const graph = await screen.findByRole('dialog', { name: 'Dependencies' });
    await userEvent.click(await within(graph).findByRole('button', { name: /^ARC-0001 Ticket 1/ }));
    expect(await screen.findByRole('dialog', { name: 'Ticket ARC-0001' })).toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: 'Specs' })).not.toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: 'Dependencies' })).not.toBeInTheDocument();
  });

  it('offers the document next to a spec that a document of the board names', async () => {
    serve();
    const dialog = await openSpecs();
    const link = await within(dialog).findByRole('link', { name: `Open document of ${LOGIN}` });
    expect(link).toHaveTextContent('Open document');
    const target = new URL(link.getAttribute('href') ?? '', 'http://x');
    expect(target.pathname).toBe('/docs');
    expect(target.searchParams.get('board')).toBe(BOARD_ID);
    expect(target.searchParams.get('path')).toBe(LOGIN);
    expect(within(dialog).getAllByRole('link')).toHaveLength(1);
  });

  it('opens the document in the docs page and closes the dialog', async () => {
    serve();
    const dialog = await openSpecs();
    await userEvent.click(await within(dialog).findByRole('link', { name: /^Open document of / }));
    expect(screen.queryByRole('dialog', { name: 'Specs' })).not.toBeInTheDocument();
    expect(await screen.findByRole('heading', { name: 'Docs' })).toBeInTheDocument();
  });

  it('shows the specs without links when the documents cannot be read', async () => {
    const api = serve();
    api.set(`GET ${DOCS}`, () => problem(500, 'internal', 'the daemon failed'));
    const dialog = await openSpecs();
    expect(await within(dialog).findByRole('button', { name: LOGIN })).toBeInTheDocument();
    await waitFor(() => {
      expect(api.requests(`GET ${DOCS}`).length).toBeGreaterThan(0);
    });
    expect(within(dialog).queryByRole('link')).not.toBeInTheDocument();
  });

  it('closes with the button', async () => {
    serve();
    const dialog = await openSpecs();
    await userEvent.click(within(dialog).getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog', { name: 'Specs' })).not.toBeInTheDocument();
  });
});
