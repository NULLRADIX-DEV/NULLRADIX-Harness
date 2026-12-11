import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeAll, describe, expect, it } from 'vitest';
import { BOARD_ID, doc, docTicket, docsServer, file } from '../../test/docsServer';
import { FakeEventSource } from '../../test/eventSource';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { DRAFT_RUN_ID, draftDto, draftItem, ticketDraftServer } from '../../test/ticketDraftServer';
import { manyTicketsMessage } from './DocTools';
import { DRAFT_STORAGE_PREFIX } from '../ticketDrafts/draftStore';
import { readyMessage } from '../ticketDrafts/DraftReadyToasts';
import { GONE_MESSAGE } from '../ticketDrafts/messages';

// the document view loads lazily; a cold load must not eat the first test's wait
beforeAll(async () => {
  await import('./DocMarkdown');
});

const SPEC = 'docs/superpowers/specs/2026-12-01-login-design.md';
const PLAN = 'docs/superpowers/plans/2026-12-01-login.md';
const ADR = 'docs/adr/0001-store.md';
const TEXT = '# Login design\n\nIntro.\n\n## Goals\n\nSign in.\n\n## Risks\n\nNone.\n';
const STORAGE_KEY = `${DRAFT_STORAGE_PREFIX}${BOARD_ID}`;
const SPEC_DOCUMENT = { path: SPEC, title: 'Login design' };

function server(tickets = 0) {
  const api = docsServer({
    items: [
      doc(SPEC, { title: 'Login design' }),
      doc(PLAN, { title: 'Login plan' }),
      doc(ADR, { title: 'Use SQLite' }),
    ],
    files: new Map([
      [SPEC, file(SPEC, TEXT, { title: 'Login design' })],
      [PLAN, file(PLAN, '# Login plan\n\nSteps.\n')],
    ]),
    tickets: new Map([
      [SPEC, { items: Array.from({ length: tickets }, (_, at) => docTicket(at + 1)) }],
    ]),
  });
  return { api, drafts: ticketDraftServer(api) };
}

const at = (path: string) => `/docs?path=${encodeURIComponent(path)}`;

// A kept draft of a document, as the dialog leaves it in the browser.
function keep(document = SPEC_DOCUMENT) {
  window.localStorage.setItem(STORAGE_KEY, JSON.stringify({ runId: DRAFT_RUN_ID, document }));
}

const toolsColumn = () => screen.findByRole('complementary', { name: 'Tools' });
const tools = () => within(screen.getByRole('complementary', { name: 'Tools' }));
const dialog = (title = 'Tickets from Login design') =>
  screen.findByRole('dialog', { name: title }).then((found) => within(found));

function tileAt(tiles: HTMLElement[], at: number): HTMLElement {
  const tile = tiles[at];
  if (tile === undefined) throw new Error(`no tile at ${String(at)}`);
  return tile;
}

let sequence = 0;
function runChanged() {
  sequence += 1;
  act(() => {
    FakeEventSource.latest().emit(
      'change',
      { seq: sequence, entity: 'run', entityId: 'x', op: 'update', at: 1 },
      String(sequence),
    );
  });
}

const SOURCES = [
  draftItem('Add the login form', { source: { heading: 'Goals', startLine: 5, endLine: 7 } }),
  draftItem('Name the risks', { source: { heading: null, startLine: 9, endLine: 9 } }),
];

describe('Create tickets on a document', () => {
  it('skips the text step and sends the document on start and on accept', async () => {
    const { drafts } = server();
    renderApp(at(SPEC));
    await userEvent.click(await screen.findByRole('button', { name: 'Create tickets' }));
    const box = await dialog();

    expect(await box.findByRole('heading', { name: 'Writing tickets...' })).toBeInTheDocument();
    expect(box.queryByRole('textbox', { name: 'Description' })).not.toBeInTheDocument();
    expect(drafts.startBodies).toEqual([{ document: { path: SPEC } }]);
    expect(JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? 'null')).toEqual({
      runId: DRAFT_RUN_ID,
      document: SPEC_DOCUMENT,
    });

    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    runChanged();
    await userEvent.click(await box.findByRole('button', { name: 'Create 2 tickets' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(drafts.acceptBodies).toEqual([
      {
        document: { path: SPEC },
        drafts: [
          expect.objectContaining({
            title: 'Add the login form',
            source: { heading: 'Goals', startLine: 5, endLine: 7 },
          }),
          expect.objectContaining({
            title: 'Name the risks',
            source: { heading: null, startLine: 9, endLine: 9 },
          }),
        ],
      },
    ]);
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it('shows the lines and the heading of each draft', async () => {
    const { drafts } = server();
    renderApp(at(SPEC));
    await userEvent.click(await screen.findByRole('button', { name: 'Create tickets' }));
    const box = await dialog();
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    runChanged();
    const tiles = within(await box.findByRole('list', { name: 'Tickets' })).getAllByRole(
      'listitem',
    );
    expect(within(tileAt(tiles, 0)).getByText('Lines 5-7')).toBeInTheDocument();
    expect(within(tileAt(tiles, 0)).getByText('Goals')).toBeInTheDocument();
    expect(within(tileAt(tiles, 1)).getByText('Line 9')).toBeInTheDocument();
  });

  it('asks first when tickets already came from the document', async () => {
    const { drafts } = server(2);
    renderApp(at(SPEC));
    const create = await screen.findByRole('button', { name: 'Create tickets' });
    await waitFor(() => {
      expect(create).toBeEnabled();
    });
    await userEvent.click(create);
    const ask = within(await screen.findByRole('alertdialog'));
    expect(ask.getByText(manyTicketsMessage(2))).toBeInTheDocument();
    expect(manyTicketsMessage(2)).toBe('2 tickets already came from this document. Create more?');

    await userEvent.click(ask.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(drafts.startBodies).toEqual([]);

    await userEvent.click(screen.getByRole('button', { name: 'Create tickets' }));
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Create more' }),
    );
    await dialog();
    await waitFor(() => {
      expect(drafts.startBodies).toHaveLength(1);
    });
  });

  it('starts at once when no ticket came from the document yet', async () => {
    const { drafts } = server(0);
    renderApp(at(SPEC));
    const create = await screen.findByRole('button', { name: 'Create tickets' });
    await waitFor(() => {
      expect(create).toBeEnabled();
    });
    await userEvent.click(create);
    await dialog();
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(drafts.startBodies).toHaveLength(1);
  });

  it('offers the draft of another document when one is already being written', async () => {
    const { drafts } = server();
    keep({ path: PLAN, title: 'Login plan' });
    drafts.draft = draftDto({ state: 'running' });
    drafts.refusals.set('start', problem(409, 'ticket-draft-running', 'one runs'));
    renderApp(at(SPEC));
    await userEvent.click(await screen.findByRole('button', { name: 'Create tickets' }));
    const box = await dialog();
    expect(
      await box.findByText(/Tickets for Login plan are being written for this board\./),
    ).toBeInTheDocument();

    await userEvent.click(box.getByRole('button', { name: 'Open that draft' }));
    expect(await dialog('Tickets from Login plan')).toBeTruthy();
    expect(screen.getByRole('heading', { name: 'Writing tickets...' })).toBeInTheDocument();
  });

  it('opens a kept draft without starting a new run, and discards it', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    renderApp(at(SPEC));
    await toolsColumn();
    await userEvent.click(await tools().findByRole('button', { name: 'Open drafts' }));
    const box = await dialog();
    expect(await box.findByRole('heading', { name: 'Review the tickets' })).toBeInTheDocument();
    expect(drafts.startBodies).toEqual([]);
    await userEvent.keyboard('{Escape}');
    expect(window.localStorage.getItem(STORAGE_KEY)).not.toBeNull();

    await userEvent.click(tools().getByRole('button', { name: 'Discard drafts' }));
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    expect(tools().queryByRole('button', { name: 'Open drafts' })).not.toBeInTheDocument();
    expect(tools().queryByRole('button', { name: 'Discard drafts' })).not.toBeInTheDocument();
  });

  it('stops a running draft when its drafts are discarded', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'running' });
    renderApp(at(SPEC));
    await toolsColumn();
    await tools().findByText('Claude is writing tickets for this document.');
    await userEvent.click(tools().getByRole('button', { name: 'Discard drafts' }));
    await waitFor(() => {
      expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    });
    expect(drafts.cancels).toBe(1);
  });

  it('does not start a new run when the kept draft is gone, until the person asks', async () => {
    const { drafts } = server();
    keep();
    renderApp(`${at(SPEC)}&drafts=1`);
    const box = await dialog();
    expect(await box.findByText(GONE_MESSAGE)).toBeInTheDocument();
    expect(drafts.startBodies).toEqual([]);

    await userEvent.click(box.getByRole('button', { name: 'Try again' }));
    expect(await box.findByRole('heading', { name: 'Writing tickets...' })).toBeInTheDocument();
    expect(drafts.startBodies).toEqual([{ document: { path: SPEC } }]);
  });

  it('keeps drafts of other documents out of this one', async () => {
    server();
    keep({ path: PLAN, title: 'Login plan' });
    renderApp(at(SPEC));
    await screen.findByRole('button', { name: 'Create tickets' });
    expect(tools().queryByRole('button', { name: 'Open drafts' })).not.toBeInTheDocument();
  });
});

describe('the tree while Claude writes tickets', () => {
  it('marks the running document and the Drafts chip shows only it', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'running' });
    renderApp(at(PLAN));
    const marked = await screen.findByRole('treeitem', {
      name: '2026-12-01-login-design.md, Claude is writing tickets',
    });
    expect(marked.querySelector('.docs-claude')).not.toBeNull();
    expect(screen.getByRole('treeitem', { name: '2026-12-01-login.md' })).toBeInTheDocument();

    const chip = screen.getByRole('button', { name: 'Drafts' });
    expect(chip).toHaveAttribute('aria-pressed', 'false');
    await userEvent.click(chip);
    expect(chip).toHaveAttribute('aria-pressed', 'true');
    expect(screen.queryByRole('treeitem', { name: '2026-12-01-login.md' })).not.toBeInTheDocument();
    expect(screen.queryByRole('treeitem', { name: '0001-store.md' })).not.toBeInTheDocument();
    expect(
      screen.getByRole('treeitem', {
        name: '2026-12-01-login-design.md, Claude is writing tickets',
      }),
    ).toBeInTheDocument();

    await userEvent.click(screen.getByRole('button', { name: 'All' }));
    expect(screen.getByRole('treeitem', { name: '2026-12-01-login.md' })).toBeInTheDocument();
  });

  it('has no mark and no chip without a kept draft, and no mark once it is ready', async () => {
    const { drafts } = server();
    renderApp(at(SPEC));
    await screen.findByRole('treeitem', { name: '2026-12-01-login-design.md' });
    expect(document.querySelector('.docs-claude')).toBeNull();
    expect(screen.queryByRole('button', { name: 'Drafts' })).not.toBeInTheDocument();

    keep();
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    renderApp(at(SPEC));
    expect(await screen.findAllByRole('button', { name: 'Drafts' })).not.toHaveLength(0);
    expect(document.querySelector('.docs-claude')).toBeNull();
  });
});

describe('the ready toast', () => {
  it('appears on another page and opens the drafts of the document', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'running' });
    const { router } = renderApp('/guide');
    await waitFor(() => {
      expect(drafts.reads).toBeGreaterThan(0);
    });

    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    runChanged();
    expect(await screen.findByText(readyMessage('Login design'))).toBeInTheDocument();
    expect(readyMessage('Login design')).toBe('Ticket drafts for Login design are ready');

    await userEvent.click(screen.getByRole('button', { name: 'Open' }));
    const box = await dialog();
    expect(await box.findByRole('heading', { name: 'Review the tickets' })).toBeInTheDocument();
    expect(router.state.location.pathname).toBe('/docs');
    const search = new URLSearchParams(router.state.location.search);
    expect(search.get('path')).toBe(SPEC);
    await waitFor(() => {
      expect(new URLSearchParams(router.state.location.search).has('drafts')).toBe(false);
    });
    expect(drafts.startBodies).toEqual([]);
  });

  it('stays away while a dialog shows the run', async () => {
    const { drafts } = server();
    renderApp(at(SPEC));
    await userEvent.click(await screen.findByRole('button', { name: 'Create tickets' }));
    const box = await dialog();
    await box.findByRole('heading', { name: 'Writing tickets...' });

    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    runChanged();
    await box.findByRole('heading', { name: 'Review the tickets' });
    expect(screen.queryByText(readyMessage('Login design'))).not.toBeInTheDocument();
  });

  it('does not announce a draft that was ready when the app opened', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    renderApp('/guide');
    await waitFor(() => {
      expect(drafts.reads).toBeGreaterThan(0);
    });
    runChanged();
    await waitFor(() => {
      expect(drafts.reads).toBeGreaterThan(1);
    });
    expect(screen.queryByText(readyMessage('Login design'))).not.toBeInTheDocument();
  });
});
