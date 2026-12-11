import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeAll, describe, expect, it } from 'vitest';
import { BOARD_ID, TICKETS, doc, docTicket, docsServer, file } from '../../test/docsServer';
import { FakeEventSource } from '../../test/eventSource';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { DRAFT_RUN_ID, draftDto, draftItem, ticketDraftServer } from '../../test/ticketDraftServer';
import { manyTicketsMessage, waitingMessage } from './DocTools';
import { DRAFT_STORAGE_PREFIX } from '../ticketDrafts/draftStore';
import { failedMessage, readyMessage } from '../ticketDrafts/DraftReadyToasts';
import { GONE_MESSAGE, RUNNING_MESSAGE } from '../ticketDrafts/messages';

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
    const ask = within(await screen.findByRole('alertdialog'));
    expect(ask.getByText(/The drafts for Login design are dropped/)).toBeInTheDocument();
    await userEvent.click(ask.getByRole('button', { name: 'Cancel' }));
    expect(window.localStorage.getItem(STORAGE_KEY)).not.toBeNull();

    await userEvent.click(tools().getByRole('button', { name: 'Discard drafts' }));
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Discard drafts',
      }),
    );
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
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Discard drafts',
      }),
    );
    await waitFor(() => {
      expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    });
    expect(drafts.cancels).toBe(1);
  });

  it('does not start a new run when the draft of an open dialog is gone, until the person asks', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'running' });
    renderApp(at(SPEC));
    await toolsColumn();
    await userEvent.click(await tools().findByRole('button', { name: 'Open drafts' }));
    const box = await dialog();
    await box.findByRole('heading', { name: 'Writing tickets...' });

    drafts.draft = undefined;
    runChanged();
    expect(await box.findByText(GONE_MESSAGE)).toBeInTheDocument();
    expect(drafts.startBodies).toEqual([]);

    await userEvent.click(box.getByRole('button', { name: 'Try again' }));
    await waitFor(() => {
      expect(drafts.startBodies).toEqual([{ document: { path: SPEC } }]);
    });
  });

  it('keeps drafts of other documents out of this one', async () => {
    server();
    keep({ path: PLAN, title: 'Login plan' });
    renderApp(at(SPEC));
    await screen.findByRole('button', { name: 'Create tickets' });
    expect(screen.getByRole('region', { name: 'Claude' })).toBeInTheDocument();
    expect(tools().queryByRole('button', { name: 'Open drafts' })).not.toBeInTheDocument();
  });
});

describe('what a new draft would drop', () => {
  const PLAN_DOCUMENT = { path: PLAN, title: 'Login plan' };

  it('asks before a new draft drops one that waits for review, and opens it as the safe choice', async () => {
    const { drafts } = server();
    keep(PLAN_DOCUMENT);
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    renderApp(at(SPEC));
    const create = await screen.findByRole('button', { name: 'Create tickets' });
    await waitFor(() => {
      expect(create).toBeEnabled();
    });
    await waitFor(() => {
      expect(tools().getByRole('button', { name: 'Create tickets' })).toBeEnabled();
    });
    await userEvent.click(create);
    const ask = within(await screen.findByRole('alertdialog'));
    expect(ask.getByText(waitingMessage('Login plan'))).toBeInTheDocument();
    expect(waitingMessage('Login plan')).toBe(
      'Drafts for Login plan are waiting for review. Starting a new draft drops them.',
    );
    expect(ask.getByRole('button', { name: 'Open drafts' })).toHaveFocus();
    expect(drafts.startBodies).toEqual([]);
    expect(window.localStorage.getItem(STORAGE_KEY)).toContain(PLAN);

    await userEvent.click(ask.getByRole('button', { name: 'Open drafts' }));
    const box = await dialog('Tickets from Login plan');
    expect(await box.findByRole('heading', { name: 'Review the tickets' })).toBeInTheDocument();
    expect(drafts.startBodies).toEqual([]);
    await userEvent.keyboard('{Escape}');

    await userEvent.click(screen.getByRole('button', { name: 'Create tickets' }));
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Start a new draft',
      }),
    );
    await dialog();
    expect(drafts.startBodies).toEqual([{ document: { path: SPEC } }]);
  });

  it('does not ask when the waiting draft is still writing or failed', async () => {
    const { drafts } = server();
    keep(PLAN_DOCUMENT);
    drafts.draft = draftDto({ state: 'failed', failure: { code: 'x', message: 'it broke' } });
    renderApp(at(SPEC));
    const create = await screen.findByRole('button', { name: 'Create tickets' });
    await waitFor(() => {
      expect(create).toBeEnabled();
    });
    await userEvent.click(create);
    await dialog();
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

  it('asks about earlier tickets when the tickets of the document cannot be read', async () => {
    const { api, drafts } = server();
    api.set(`GET ${TICKETS}`, () => problem(500, 'internal', 'broken'));
    renderApp(at(SPEC));
    const create = await screen.findByRole('button', { name: 'Create tickets' });
    await waitFor(() => {
      expect(create).toBeEnabled();
    });
    await userEvent.click(create);
    const ask = within(await screen.findByRole('alertdialog'));
    expect(ask.getByText(manyTicketsMessage(null))).toBeInTheDocument();
    expect(drafts.startBodies).toEqual([]);
    await userEvent.click(ask.getByRole('button', { name: 'Create more' }));
    await dialog();
    expect(drafts.startBodies).toHaveLength(1);
  });
});

describe('a start that another draft refuses', () => {
  it('shows the plain message when the kept draft is not writing any more', async () => {
    const { drafts } = server();
    keep({ path: PLAN, title: 'Login plan' });
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    drafts.refusals.set('start', problem(409, 'ticket-draft-running', 'one runs'));
    renderApp(at(SPEC));
    const create = await screen.findByRole('button', { name: 'Create tickets' });
    await waitFor(() => {
      expect(create).toBeEnabled();
    });
    await userEvent.click(create);
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Start a new draft',
      }),
    );
    const box = await dialog();
    expect(await box.findByText(RUNNING_MESSAGE)).toBeInTheDocument();
    expect(box.queryByRole('button', { name: 'Open that draft' })).not.toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).toContain(PLAN);
  });

  it('creates the tickets for its own document after the kept draft of another was opened', async () => {
    const { drafts } = server();
    keep({ path: PLAN, title: 'Login plan' });
    drafts.draft = draftDto({ state: 'running' });
    drafts.refusals.set('start', problem(409, 'ticket-draft-running', 'one runs'));
    renderApp(at(SPEC));
    await userEvent.click(await screen.findByRole('button', { name: 'Create tickets' }));
    const box = await dialog();
    await userEvent.click(await box.findByRole('button', { name: 'Open that draft' }));
    drafts.draft = draftDto({ state: 'failed', failure: { code: 'x', message: 'it broke' } });
    runChanged();
    await userEvent.click(await box.findByRole('button', { name: 'Try again' }));
    await box.findByRole('heading', { name: 'Writing tickets...' });
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    runChanged();
    await userEvent.click(await box.findByRole('button', { name: 'Create 2 tickets' }));
    await waitFor(() => {
      expect(drafts.acceptBodies).toHaveLength(1);
    });
    expect(drafts.acceptBodies[0]).toEqual(expect.objectContaining({ document: { path: SPEC } }));
  });
});

describe('leaving a waiting draft', () => {
  it('ends the run when Cancel is pressed in document mode', async () => {
    const { drafts } = server();
    renderApp(at(SPEC));
    await userEvent.click(await screen.findByRole('button', { name: 'Create tickets' }));
    const box = await dialog();
    await userEvent.click(await box.findByRole('button', { name: 'Cancel' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(drafts.cancels).toBe(1);
    expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
  });

  it('shows the result of a run that finished before Cancel, instead of forgetting it', async () => {
    const { drafts } = server();
    renderApp(at(SPEC));
    await userEvent.click(await screen.findByRole('button', { name: 'Create tickets' }));
    const box = await dialog();
    const cancel = await box.findByRole('button', { name: 'Cancel' });
    drafts.refusals.set('cancel', problem(409, 'run-finished', 'the run has ended'));
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    await userEvent.click(cancel);
    expect(await box.findByRole('heading', { name: 'Review the tickets' })).toBeInTheDocument();
    expect(window.localStorage.getItem(STORAGE_KEY)).not.toBeNull();
  });

  it('names a failed run with a state heading', async () => {
    const { drafts } = server();
    renderApp(at(SPEC));
    await userEvent.click(await screen.findByRole('button', { name: 'Create tickets' }));
    const box = await dialog();
    await box.findByRole('heading', { name: 'Writing tickets...' });
    drafts.draft = draftDto({ state: 'failed', failure: { code: 'x', message: 'it broke' } });
    runChanged();
    expect(await box.findByRole('heading', { name: 'The draft failed' })).toBeInTheDocument();
    expect(box.getByText('it broke')).toBeInTheDocument();
  });
});

describe('the draft link of the address', () => {
  it('opens the drafts once and is dropped with a replace, so Back does not open them again', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    const { router } = renderApp('/guide');
    await router.navigate(`${at(SPEC)}&drafts=1`);
    const box = await dialog();
    await box.findByRole('heading', { name: 'Review the tickets' });
    await waitFor(() => {
      expect(new URLSearchParams(router.state.location.search).has('drafts')).toBe(false);
    });
    await userEvent.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });

    await act(async () => {
      await router.navigate(-1);
    });
    expect(router.state.location.pathname).toBe('/guide');
    await act(async () => {
      await router.navigate(1);
    });
    await screen.findByRole('button', { name: 'Create tickets' });
    expect(router.state.location.pathname).toBe('/docs');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });
});

describe('a kept draft whose document left the tree', () => {
  it('drops the chip and forgets the draft', async () => {
    const { drafts } = server();
    keep({ path: 'docs/superpowers/specs/gone.md', title: 'Gone' });
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    renderApp(at(SPEC));
    await screen.findByRole('treeitem', { name: '2026-12-01-login-design.md' });
    await waitFor(() => {
      expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    });
    expect(screen.queryByRole('button', { name: 'Drafts' })).not.toBeInTheDocument();
  });

  it('keeps the draft while the list is cut off and cannot tell', async () => {
    const { api, drafts } = server();
    api.state.truncated = true;
    keep({ path: 'docs/superpowers/specs/gone.md', title: 'Gone' });
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    renderApp(at(SPEC));
    await screen.findByText('Only the first 500 documents are shown.');
    expect(window.localStorage.getItem(STORAGE_KEY)).not.toBeNull();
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

  it('says when a draft failed, and opens its dialog', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'running' });
    renderApp('/guide');
    await waitFor(() => {
      expect(drafts.reads).toBeGreaterThan(0);
    });
    drafts.draft = draftDto({ state: 'failed', failure: { code: 'x', message: 'it broke' } });
    runChanged();
    expect(await screen.findByText(failedMessage('Login design'))).toBeInTheDocument();
    expect(failedMessage('Login design')).toBe('Ticket drafts for Login design failed');
    await userEvent.click(screen.getByRole('button', { name: 'Open' }));
    const box = await dialog();
    expect(await box.findByRole('heading', { name: 'The draft failed' })).toBeInTheDocument();
  });

  it('forgets a draft the daemon does not know any more', async () => {
    server();
    keep();
    renderApp('/guide');
    await waitFor(() => {
      expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    });
  });

  it('forgets a cancelled draft', async () => {
    const { drafts } = server();
    keep();
    drafts.draft = draftDto({ state: 'cancelled' });
    renderApp('/guide');
    await waitFor(() => {
      expect(window.localStorage.getItem(STORAGE_KEY)).toBeNull();
    });
  });

  it('watches a draft another tab keeps', async () => {
    const { drafts } = server();
    drafts.draft = draftDto({ state: 'running' });
    renderApp('/guide');
    await screen.findByRole('heading', { name: 'Guide' });
    expect(drafts.reads).toBe(0);

    keep();
    act(() => {
      window.dispatchEvent(new StorageEvent('storage', { key: STORAGE_KEY }));
    });
    await waitFor(() => {
      expect(drafts.reads).toBeGreaterThan(0);
    });
    drafts.draft = draftDto({ state: 'ready', drafts: SOURCES });
    runChanged();
    expect(await screen.findByText(readyMessage('Login design'))).toBeInTheDocument();
  });
});
