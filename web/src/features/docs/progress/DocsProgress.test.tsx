import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { liveRegistry } from '../../../app/liveRegistry';
import {
  PROGRESS,
  TICKETS,
  doc,
  docTicket,
  docsServer,
  file,
  progressRow,
} from '../../../test/docsServer';
import { json, problem } from '../../../test/fakeApi';
import { renderApp } from '../../../test/renderApp';
import { docKeys } from '../queries';
import { NO_TICKETS, TRUNCATED } from './DocTicketsPanel';
import { progressKeys, type DocTicket } from './queries';

// the document view loads lazily; a cold load must not eat the first test's wait
beforeAll(async () => {
  await import('../DocMarkdown');
});

const SPEC = 'docs/superpowers/specs/2026-12-01-login-design.md';
const PLAN = 'docs/superpowers/plans/2026-12-01-login.md';
const ADR = 'docs/adr/0001-store.md';
const NAMES = [SPEC, '2026-12-01-login-design', 'login'];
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

function server(
  tickets: DocTicket[] = [],
  extra: Parameters<typeof docsServer>[1] = {},
  state: Parameters<typeof docsServer>[0] = {},
) {
  return docsServer(
    {
      items: [
        doc(SPEC, { title: 'Login design', specNames: NAMES }),
        doc(PLAN, { title: 'Login plan', specNames: ['login'] }),
        doc(ADR, { title: 'Use SQLite' }),
      ],
      files: new Map([
        [SPEC, file(SPEC, TEXT, { title: 'Login design' })],
        [PLAN, file(PLAN, '# Login plan\n\nSteps.\n')],
      ]),
      tickets: new Map([[SPEC, { items: tickets }]]),
      ...state,
    },
    extra,
  );
}

const at = (path: string) => `/docs?path=${encodeURIComponent(path)}`;
const treeitem = (name: string) => screen.getByRole('treeitem', { name });
const panel = () => screen.getByRole('region', { name: 'Tickets' });

describe('the pie of a document in the tree', () => {
  const rows = [
    progressRow(SPEC, { total: 3, done: 1, waiting: 1, open: 1 }),
    progressRow('login', { total: 2, done: 1, blocked: 1 }),
  ];

  it('shows the added up counts as a pie in place of the icon, named and titled with them', async () => {
    const api = server();
    api.state.progress = rows;
    renderApp('/docs');
    const item = await screen.findByRole('treeitem', {
      name: '2026-12-01-login-design.md, 2 of 5 done, 1 blocked, 1 waiting',
    });
    expect(item.querySelector('.spec-pie')).not.toBeNull();
    expect(item.querySelector('.docs-glyph')).toBeNull();
    expect(within(item).getByTitle('2 of 5 done, 1 blocked, 1 waiting')).toBeInTheDocument();
    const parts = Array.from(item.querySelectorAll('.spec-pie-part'), (part) =>
      part.getAttribute('data-part'),
    );
    expect(parts).toEqual(['done', 'blocked', 'waiting', 'open']);
  });

  it('gives the plan only the rows of its own names', async () => {
    const api = server();
    api.state.progress = rows;
    renderApp('/docs');
    expect(
      await screen.findByRole('treeitem', {
        name: '2026-12-01-login.md, 1 of 2 done, 1 blocked, 0 waiting',
      }),
    ).toBeInTheDocument();
  });

  it('keeps the icon of a document without a row', async () => {
    const api = server();
    api.state.progress = rows;
    renderApp('/docs');
    await screen.findByRole('treeitem', { name: /^2026-12-01-login-design.md, / });
    const item = treeitem('0001-store.md');
    expect(item.querySelector('.spec-pie')).toBeNull();
    expect(item.querySelector('.docs-glyph')).not.toBeNull();
  });

  it('says there are no tickets for a spec that has none counted', async () => {
    const api = server();
    api.state.progress = [progressRow(SPEC)];
    renderApp('/docs');
    expect(
      await screen.findByRole('treeitem', { name: '2026-12-01-login-design.md, No tickets' }),
    ).toBeInTheDocument();
  });

  it('names the tickets that are not needed', async () => {
    const api = server();
    api.state.progress = [progressRow('login', { total: 3, done: 3, notNeeded: 2 })];
    renderApp('/docs');
    const item = await screen.findByRole('treeitem', {
      name: '2026-12-01-login.md, 3 of 3 done, 0 blocked, 0 waiting (2 not needed)',
    });
    expect(
      within(item).getByTitle('3 of 3 done, 0 blocked, 0 waiting (2 not needed)'),
    ).toBeInTheDocument();
  });

  it('keeps the icons when the progress cannot be read', async () => {
    server([], { [`GET ${PROGRESS}`]: () => problem(500, 'internal', 'the daemon failed') });
    renderApp('/docs');
    const item = await screen.findByRole('treeitem', { name: '2026-12-01-login-design.md' });
    await waitFor(() => {
      expect(item.querySelector('.docs-glyph')).not.toBeNull();
    });
    expect(document.querySelector('.spec-pie')).toBeNull();
  });

  it('asks for the specs of the whole project, not of one board', async () => {
    const api = server();
    renderApp('/docs');
    await screen.findByRole('tree', { name: 'Documents' });
    await waitFor(() => {
      expect(api.requests(`GET ${PROGRESS}`)).toHaveLength(1);
    });
    expect(new URL(api.requests(`GET ${PROGRESS}`)[0]?.url ?? '').searchParams.has('boardId')).toBe(
      false,
    );
  });

  it('reads the progress again when a ticket changes', async () => {
    const api = server();
    expect(liveRegistry['ticket']).toContainEqual(progressKeys.all);
    const { queryClient } = renderApp('/docs');
    await screen.findByRole('treeitem', { name: '2026-12-01-login-design.md' });
    api.state.progress = [progressRow(SPEC, { total: 2, done: 2 })];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: progressKeys.all });
    });
    expect(
      await screen.findByRole('treeitem', {
        name: '2026-12-01-login-design.md, 2 of 2 done, 0 blocked, 0 waiting',
      }),
    ).toBeInTheDocument();
  });

  it('reads the progress again when a document, a board or a repository changes', () => {
    for (const entity of ['doc', 'board', 'repository']) {
      expect(liveRegistry[entity]).toContainEqual(docKeys.all);
    }
    expect(progressKeys.all.slice(0, docKeys.all.length)).toEqual(docKeys.all);
  });
});

describe('the tickets panel', () => {
  const MIXED = [
    docTicket(1, { title: 'Sign in form', column: 'planned', heading: 'Goals', startLine: 5 }),
    docTicket(2, { title: 'Wait for keys', column: 'waiting', heading: 'Goals', startLine: 5 }),
    docTicket(3, { title: 'Token store', column: 'in-progress', heading: 'Details', startLine: 9 }),
    docTicket(4, { title: 'Rate limit', column: 'blocked', heading: 'Risks', startLine: 13 }),
    docTicket(5, { title: 'Logout', column: 'done', heading: 'Goals', startLine: 5 }),
    docTicket(6, { title: 'Old idea', column: 'not-needed' }),
  ];

  it('sorts the tickets into Open, Blocked and Done and counts them in the tabs', async () => {
    server(MIXED);
    renderApp(at(SPEC));
    const tabs = await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole(
      'tablist',
      { name: 'Ticket state' },
    );
    expect(
      within(tabs)
        .getAllByRole('tab')
        .map((tab) => tab.textContent),
    ).toEqual(['Open 3', 'Blocked 1', 'Done 2']);
    const list = () =>
      within(panel())
        .getAllByRole('listitem')
        .map((item) => item.textContent);
    expect(list()).toEqual([
      expect.stringContaining('ARC-0001'),
      expect.stringContaining('ARC-0002'),
      expect.stringContaining('ARC-0003'),
    ]);
    await userEvent.click(within(panel()).getByRole('tab', { name: 'Blocked 1' }));
    expect(list()).toEqual([expect.stringContaining('Rate limit')]);
    await userEvent.click(within(panel()).getByRole('tab', { name: 'Done 2' }));
    expect(list()).toEqual([
      expect.stringContaining('Logout'),
      expect.stringContaining('Old idea'),
    ]);
  });

  it('shows key, title and the column of a ticket, and the key opens the ticket', async () => {
    server(MIXED);
    renderApp(at(SPEC));
    await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole('tab', {
      name: 'Open 3',
    });
    const row = within(panel()).getAllByRole('listitem')[1];
    if (row === undefined) throw new Error('no row');
    expect(within(row).getByRole('link', { name: 'ARC-0002' })).toHaveAttribute(
      'href',
      '/open/ticket/ARC-0002',
    );
    expect(within(row).getByText('Waiting')).toBeInTheDocument();
    expect(within(row).getByText('Wait for keys')).toBeInTheDocument();
  });

  it('shows the ring over the tickets that are needed', async () => {
    server(MIXED);
    renderApp(at(SPEC));
    const bar = await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole(
      'progressbar',
      { name: 'Tickets done' },
    );
    expect(bar).toHaveAttribute('aria-valuenow', '1');
    expect(bar).toHaveAttribute('aria-valuemax', '5');
    expect(within(panel()).getByText('1 of 5 done')).toBeInTheDocument();
  });

  it('says what an empty tab is missing', async () => {
    server([docTicket(1, { column: 'planned' })]);
    renderApp(at(SPEC));
    await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole('tab', {
      name: 'Open 1',
    });
    await userEvent.click(within(panel()).getByRole('tab', { name: 'Blocked 0' }));
    expect(within(panel()).getByText('No blocked tickets.')).toBeInTheDocument();
    await userEvent.click(within(panel()).getByRole('tab', { name: 'Done 0' }));
    expect(within(panel()).getByText('No finished tickets.')).toBeInTheDocument();
  });

  it('scrolls to the heading a title came from, and leaves a title without a place as text', async () => {
    server([
      ...MIXED,
      docTicket(7, { title: 'Lost heading', column: 'planned', heading: 'Nowhere', startLine: 2 }),
    ]);
    const scroll = vi.fn();
    Element.prototype.scrollIntoView = scroll;
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: /^Goals/ });
    await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole('tab', {
      name: 'Open 4',
    });
    expect(within(panel()).getByText('Lost heading').tagName).toBe('SPAN');
    expect(within(panel()).getByText('Wait for keys').tagName).toBe('BUTTON');
    await userEvent.click(within(panel()).getByRole('button', { name: 'Token store' }));
    expect(scroll).toHaveBeenCalledTimes(1);
    expect(scroll).toHaveBeenCalledWith({ block: 'start' });
    expect((scroll.mock.contexts[0] as HTMLElement).textContent).toBe('Details');
  });

  it('keeps a title as text while the text of the document is not there', async () => {
    const api = server(MIXED);
    api.state.items = api.state.items.map((item) =>
      item.path === SPEC ? { ...item, tooLarge: true } : item,
    );
    renderApp(at(SPEC));
    await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole('tab', {
      name: 'Open 3',
    });
    expect(within(panel()).getByText('Wait for keys').tagName).toBe('SPAN');
  });

  it('says a document has no tickets', async () => {
    server();
    renderApp(at(SPEC));
    expect(
      await within(await screen.findByRole('region', { name: 'Tickets' })).findByText(NO_TICKETS),
    ).toBeInTheDocument();
    expect(within(panel()).queryByRole('tablist')).not.toBeInTheDocument();
  });

  it('says when the daemon cut the list', async () => {
    const api = server(MIXED);
    api.state.tickets.set(SPEC, { items: MIXED, truncated: true });
    renderApp(at(SPEC));
    expect(
      await within(await screen.findByRole('region', { name: 'Tickets' })).findByText(TRUNCATED),
    ).toBeInTheDocument();
  });

  it('asks only for a document the list names', async () => {
    const api = server(MIXED);
    renderApp(at('docs/missing.md'));
    await screen.findByRole('tree', { name: 'Documents' });
    expect(screen.queryByRole('region', { name: 'Tickets' })).not.toBeInTheDocument();
    expect(api.requests(`GET ${TICKETS}`)).toHaveLength(0);
  });

  it('asks with the path of the open document', async () => {
    const api = server(MIXED);
    renderApp(at(SPEC));
    await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole('tab', {
      name: 'Open 3',
    });
    const asked = api.requests(`GET ${TICKETS}`);
    expect(asked).toHaveLength(1);
    expect(new URL(asked[0]?.url ?? '').searchParams.get('path')).toBe(SPEC);
  });

  it('shows a failed list with a retry', async () => {
    let fail = true;
    server(MIXED, {
      [`GET ${TICKETS}`]: () =>
        fail
          ? problem(500, 'internal', 'the daemon failed')
          : json(200, { items: MIXED, truncated: false }),
    });
    renderApp(at(SPEC));
    expect(await screen.findByText('Could not load the tickets.')).toBeInTheDocument();
    fail = false;
    await userEvent.click(within(panel()).getByRole('button', { name: 'Try again' }));
    expect(await within(panel()).findByRole('tab', { name: 'Open 3' })).toBeInTheDocument();
  });

  it('starts at Open again for another document', async () => {
    const api = server(MIXED);
    api.state.tickets.set(PLAN, { items: [docTicket(9, { column: 'blocked' })] });
    renderApp(at(SPEC));
    await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole('tab', {
      name: 'Open 3',
    });
    await userEvent.click(within(panel()).getByRole('tab', { name: 'Done 2' }));
    await userEvent.click(screen.getByRole('link', { name: '2026-12-01-login.md' }));
    expect(await within(panel()).findByRole('tab', { name: 'Blocked 1' })).toBeInTheDocument();
    expect(within(panel()).getByRole('tab', { name: 'Open 0' })).toHaveAttribute(
      'aria-selected',
      'true',
    );
  });
});

describe('the chips at the headings', () => {
  const heading = (name: string) => screen.getByRole('heading', { name: new RegExp(`^${name}`) });
  const chips = (name: string) => within(heading(name)).queryAllByRole('link');

  const AT_GOALS = Array.from({ length: 7 }, (_, at) =>
    docTicket(at + 1, { title: `Goal ${String(at + 1)}`, column: 'planned', heading: 'Goals' }),
  );

  it('sets a chip only at a heading a ticket came from', async () => {
    server([
      docTicket(1, { title: 'Sign in form', column: 'planned', heading: 'Goals' }),
      docTicket(2, { title: 'Rate limit', column: 'blocked', heading: 'Risks' }),
      docTicket(3, { title: 'Elsewhere', column: 'planned', heading: 'Nowhere' }),
      docTicket(4, { title: 'No source', column: 'planned' }),
    ]);
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: /^Goals/ });
    await waitFor(() => {
      expect(chips('Goals')).toHaveLength(1);
    });
    expect(chips('Risks')).toHaveLength(1);
    expect(chips('Details')).toHaveLength(0);
    expect(chips('Login design')).toHaveLength(0);
    expect(document.querySelectorAll('.docs-ticket-chip')).toHaveLength(2);
  });

  it('opens the ticket from the chip and names its column', async () => {
    server([docTicket(2, { title: 'Rate limit', column: 'blocked', heading: 'Risks' })]);
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: /^Risks/ });
    const chip = await within(heading('Risks')).findByRole('link', { name: 'ARC-0002, Blocked' });
    expect(chip).toHaveAttribute('href', '/open/ticket/ARC-0002');
    expect(chip).toHaveAttribute('title', 'Rate limit (Blocked)');
    expect(chip).toHaveAttribute('data-status', 'blocked');
  });

  it('shows at most five chips and counts the rest', async () => {
    server(AT_GOALS);
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: /^Goals/ });
    await waitFor(() => {
      expect(chips('Goals')).toHaveLength(5);
    });
    expect(chips('Goals').map((chip) => chip.getAttribute('data-key'))).toEqual([
      'ARC-0001',
      'ARC-0002',
      'ARC-0003',
      'ARC-0004',
      'ARC-0005',
    ]);
    const more = within(heading('Goals')).getByRole('img', { name: '2 more tickets' });
    expect(more).toHaveAttribute('data-text', '+2');
  });

  it('shows no count for exactly five', async () => {
    server(AT_GOALS.slice(0, 5));
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: /^Goals/ });
    await waitFor(() => {
      expect(chips('Goals')).toHaveLength(5);
    });
    expect(within(heading('Goals')).queryByRole('img')).not.toBeInTheDocument();
  });

  it('says 1 more ticket for a sixth', async () => {
    server(AT_GOALS.slice(0, 6));
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: /^Goals/ });
    expect(
      await within(heading('Goals')).findByRole('img', { name: '1 more ticket' }),
    ).toHaveAttribute('data-text', '+1');
  });

  it('keeps the text of the heading as it is, so selections and comments still find it', async () => {
    server(AT_GOALS);
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: /^Goals/ });
    await waitFor(() => {
      expect(chips('Goals')).toHaveLength(5);
    });
    expect(heading('Goals').textContent).toBe('Goals');
  });

  it('sets the chips again at the headings of a newer text', async () => {
    const api = server([docTicket(1, { title: 'Plan it', column: 'planned', heading: 'Rollout' })]);
    const { queryClient } = renderApp(at(SPEC));
    await screen.findByRole('heading', { name: /^Goals/ });
    await within(await screen.findByRole('region', { name: 'Tickets' })).findByRole('tab', {
      name: 'Open 1',
    });
    expect(document.querySelectorAll('.docs-ticket-chip')).toHaveLength(0);
    const text = `${TEXT}## Rollout\n\nSteps.\n`;
    api.state.files.set(SPEC, file(SPEC, text, { title: 'Login design', modifiedAt: 2000 }));
    api.state.items = api.state.items.map((item) =>
      item.path === SPEC ? { ...item, modifiedAt: 2000 } : item,
    );
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: docKeys.all });
    });
    expect(
      await within(await screen.findByRole('heading', { name: /^Rollout/ })).findByRole('link', {
        name: 'ARC-0001, Planned',
      }),
    ).toBeInTheDocument();
  });

  it('puts the chips only at the first of two headings with the same text', async () => {
    const api = server([docTicket(1, { column: 'planned', heading: 'Notes' })]);
    const twice = '# Login design\n\n## Notes\n\nOne.\n\n## Notes\n\nTwo.\n';
    api.state.files.set(SPEC, file(SPEC, twice, { title: 'Login design' }));
    renderApp(at(SPEC));
    await screen.findAllByRole('heading', { name: /^Notes/ });
    await waitFor(() => {
      expect(document.querySelectorAll('.docs-ticket-chip')).toHaveLength(1);
    });
    const [first, second] = screen.getAllByRole('heading', { name: /^Notes/ });
    if (first === undefined || second === undefined) throw new Error('no heading');
    expect(within(first).queryAllByRole('link')).toHaveLength(1);
    expect(within(second).queryAllByRole('link')).toHaveLength(0);
  });
});
