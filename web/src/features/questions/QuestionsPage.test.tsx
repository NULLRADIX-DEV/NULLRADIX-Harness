import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { choose } from '../../test/select';
import { PROJECT_ID } from '../../test/boardServer';
import { FakeEventSource } from '../../test/eventSource';
import { fakeApi, json, problem } from '../../test/fakeApi';
import { knownValueRoutes, optionNames } from '../../test/knownValues';
import { renderApp } from '../../test/renderApp';
import type { Run } from '../runs/queries';
import type { Question, QuestionDetail } from './queries';

const LIST = `/api/v1/projects/${PROJECT_ID}/questions`;
const DETAIL = '/api/v1/questions/ARC-Q0001';
const RUNS = '/api/v1/runs';

function question(overrides: Partial<Question> = {}): Question {
  return {
    key: 'ARC-Q0001',
    id: '0190a0b0-0000-7000-8000-00000000f001',
    projectId: PROJECT_ID,
    number: 1,
    title: 'Which store?',
    description: 'Files or a database',
    state: 'open',
    tags: ['storage'],
    tickets: [{ key: 'ARC-0001', title: 'Login page', status: 'backlog' }],
    dependsOn: [],
    waitingOn: [],
    ready: true,
    originName: 'claude',
    originKind: 'session',
    researched: true,
    optionCount: 2,
    createdById: '0190a0b0-0000-7000-8000-0000000000c1',
    createdAt: 1,
    updatedAt: 1,
    version: 1,
    ...overrides,
  };
}

function detail(overrides: Partial<Question> = {}): QuestionDetail {
  return {
    question: question(overrides),
    research: [
      {
        id: '0190a0b0-0000-7000-8000-00000000e001',
        context: '',
        createdAt: 1,
        options: [
          {
            key: 'O1',
            title: 'File',
            text: 'One JSON file',
            pros: ['simple'],
            cons: [],
            recommended: false,
          },
          {
            key: 'O2',
            title: 'Db',
            text: 'SQLite',
            pros: [],
            cons: ['a migration'],
            recommended: true,
          },
        ],
      },
    ],
    comments: [],
  };
}

function researchRun(overrides: Partial<Run> = {}): Run {
  return {
    id: '0190a0b0-0000-7000-8000-00000000a001',
    label: 'research ARC-Q0001',
    status: 'running',
    createdAt: 1,
    version: 1,
    ...overrides,
  };
}

function server(found: QuestionDetail = detail(), runs: Run[] = []) {
  return fakeApi({
    [`GET ${RUNS}`]: () => json(200, { items: runs }),
    'GET /api/v1/projects': () =>
      json(200, {
        items: [
          { id: PROJECT_ID, key: 'ARC', name: 'Arches', createdAt: 1, updatedAt: 1, version: 1 },
        ],
      }),
    'GET /api/v1/boards': () => json(200, { items: [] }),
    [`GET ${LIST}`]: () =>
      json(200, {
        items: [found.question],
        counts: { open: 1, answered: 2, discarded: 0 },
      }),
    [`GET ${DETAIL}`]: () => json(200, found),
  });
}

describe('QuestionsPage', () => {
  it('offers the tags of the questions of the project when asking and editing', async () => {
    const api = server(detail({ tags: ['storage'] }));
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    renderApp('/questions?question=ARC-Q0001');

    await userEvent.click(await screen.findByRole('button', { name: 'New question' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New question in ARC' }));
    await userEvent.click(dialog.getByRole('combobox', { name: 'Tags' }));
    const asked = dialog.getByRole('listbox', { name: 'Tags' });
    await waitFor(() => {
      expect(optionNames(asked)).toEqual(['arch', 'storage']);
    });
    await userEvent.click(dialog.getByRole('button', { name: 'Cancel' }));

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const form = within(panel.getByRole('form', { name: 'Edit the question' }));
    const tags = form.getByRole('combobox', { name: 'Tags' });
    await userEvent.type(tags, ', ');
    expect(optionNames(form.getByRole('listbox', { name: 'Tags' }))).toEqual(['arch']);
    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(tags).toHaveValue('storage, arch, ');
  });

  it('lists open questions with counts and answers one by an option', async () => {
    const api = server();
    api.set(`POST ${DETAIL}/answer`, () =>
      json(200, detail({ state: 'answered', version: 2, ready: false })),
    );
    renderApp('/questions');

    const tabs = within(await screen.findByRole('tablist', { name: 'State' }));
    expect(await tabs.findByRole('tab', { name: 'Open (1)' })).toHaveAttribute(
      'aria-selected',
      'true',
    );
    expect(tabs.getByRole('tab', { name: 'All (3)' })).toBeInTheDocument();
    expect(api.requests(`GET ${LIST}`)[0]?.url).toContain('state=open');

    await userEvent.click(await screen.findByRole('button', { name: /ARC-Q0001/ }));
    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    expect(panel.getByText('Recommended')).toBeInTheDocument();
    expect(panel.getByText('+ simple')).toBeInTheDocument();
    await userEvent.click(panel.getByRole('radio', { name: /Db/ }));
    await userEvent.type(panel.getByRole('textbox', { name: 'Reason' }), 'Fits');
    await userEvent.click(panel.getByRole('button', { name: 'Answer: O2' }));

    const [sent] = api.requests(`POST ${DETAIL}/answer`);
    expect(await sent?.json()).toEqual({ option: 'O2', version: 1, reason: 'Fits' });
  });

  it('shows why a decision was refused', async () => {
    const api = server();
    api.set(`POST ${DETAIL}/answer`, () => problem(422, 'human-only', 'a person decides'));
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.type(panel.getByRole('textbox', { name: 'Own answer' }), 'Neither');
    await userEvent.click(panel.getByRole('button', { name: 'Answer' }));

    expect(await panel.findByRole('alert')).toHaveTextContent('Only a person decides a question.');
    const [sent] = api.requests(`POST ${DETAIL}/answer`);
    expect(await sent?.json()).toEqual({ text: 'Neither', version: 1 });
  });

  it('shows a decided question with its decision and reopens it', async () => {
    const decided = detail({
      state: 'discarded',
      ready: false,
      decision: { reason: 'moot', byName: 'Ben', at: 2, autopilot: false },
    });
    const api = server(decided);
    api.set(`POST ${DETAIL}/reopen`, () => json(200, detail({ version: 3 })));
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    expect(panel.getByText('Reason: moot')).toBeInTheDocument();
    expect(panel.queryByRole('radiogroup')).not.toBeInTheDocument();
    await userEvent.click(panel.getByRole('button', { name: 'Reopen' }));

    const [sent] = api.requests(`POST ${DETAIL}/reopen`);
    expect(await sent?.json()).toEqual({ version: 1 });
  });

  it('adds a comment and empties the box', async () => {
    const api = server();
    api.set(`POST ${DETAIL}/comments`, () =>
      json(201, {
        id: '0190a0b0-0000-7000-8000-00000000d001',
        questionKey: 'ARC-Q0001',
        authorId: '0190a0b0-0000-7000-8000-0000000000c1',
        authorName: 'Ben',
        authorKind: 'human',
        body: 'Looks good',
        createdAt: 3,
      }),
    );
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    const box = panel.getByRole('textbox', { name: 'New comment' });
    await userEvent.type(box, 'Looks good');
    await userEvent.click(panel.getByRole('button', { name: 'Comment' }));

    const [sent] = api.requests(`POST ${DETAIL}/comments`);
    expect(await sent?.json()).toEqual({ body: 'Looks good' });
    expect(box).toHaveValue('');
  });

  it('keeps a typed answer when a comment arrives and shows a conflict', async () => {
    let current = detail();
    const api = server(current);
    api.set(`GET ${DETAIL}`, () => json(200, current));
    api.set(`POST ${DETAIL}/comments`, () => {
      const note = {
        id: '0190a0b0-0000-7000-8000-00000000d002',
        questionKey: 'ARC-Q0001',
        authorId: '0190a0b0-0000-7000-8000-0000000000c1',
        authorName: 'claude',
        authorKind: 'session' as const,
        body: 'New finding',
        createdAt: 4,
      };
      current = { ...current, question: { ...current.question, version: 2 }, comments: [note] };
      return json(201, note);
    });
    api.set(`POST ${DETAIL}/answer`, () =>
      problem(409, 'version-conflict', 'changed by someone else'),
    );
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.click(panel.getByRole('radio', { name: /File/ }));
    await userEvent.type(panel.getByRole('textbox', { name: 'Reason' }), 'Simple');
    await userEvent.type(panel.getByRole('textbox', { name: 'New comment' }), 'New finding');
    await userEvent.click(panel.getByRole('button', { name: 'Comment' }));
    expect(await panel.findByText('New finding', { selector: 'p' })).toBeInTheDocument();

    expect(panel.getByRole('radio', { name: /File/ })).toBeChecked();
    expect(panel.getByRole('textbox', { name: 'Reason' })).toHaveValue('Simple');
    await userEvent.click(panel.getByRole('button', { name: 'Answer: O1' }));

    expect(await panel.findByRole('alert')).toHaveTextContent(
      'This question changed in the meantime.',
    );
    const [sent] = api.requests(`POST ${DETAIL}/answer`);
    expect(await sent?.json()).toEqual({ option: 'O1', version: 2, reason: 'Simple' });
    expect(panel.getByRole('textbox', { name: 'Reason' })).toHaveValue('Simple');
  });

  it('explains the reserved autopilot reason', async () => {
    const api = server();
    api.set(`POST ${DETAIL}/answer`, () =>
      problem(422, 'autopilot-reason-reserved', 'kept for the dispatcher'),
    );
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.click(panel.getByRole('radio', { name: /Db/ }));
    await userEvent.type(panel.getByRole('textbox', { name: 'Reason' }), 'Autopilot: mine');
    await userEvent.click(panel.getByRole('button', { name: 'Answer: O2' }));

    expect(await panel.findByRole('alert')).toHaveTextContent('kept for the dispatcher. Write it');
  });
  it('starts a research and refuses a second one while it runs', async () => {
    let runs: Run[] = [];
    const api = server();
    api.set(`GET ${RUNS}`, () => json(200, { items: runs }));
    api.set(`POST ${DETAIL}/research-runs`, () => {
      runs = [researchRun()];
      return json(202, runs[0]);
    });
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    const button = await panel.findByRole('button', { name: 'Research' });
    await vi.waitFor(() => {
      expect(button).toBeEnabled();
    });
    expect(api.requests(`GET ${RUNS}`)[0]?.url).toContain('questionKey=ARC-Q0001');
    expect(api.requests(`GET ${RUNS}`)[0]?.url).toContain('kind=research');
    await userEvent.click(button);

    expect(await panel.findByRole('button', { name: 'Researching...' })).toBeDisabled();
    expect(api.requests(`POST ${DETAIL}/research-runs`)).toHaveLength(1);
  });

  it('waits while a finished research is not settled', async () => {
    const unsettled = researchRun({ status: 'succeeded', result: { outcome: null } });
    server(detail(), [unsettled]);
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    expect(await panel.findByRole('button', { name: 'Researching...' })).toBeDisabled();
  });

  it('offers the research again once the run is settled', async () => {
    const settled = researchRun({ status: 'succeeded', result: { outcome: 'research' } });
    server(detail(), [settled]);
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    const button = await panel.findByRole('button', { name: 'Research' });
    await vi.waitFor(() => {
      expect(button).toBeEnabled();
    });
  });

  it('says why a research could not start', async () => {
    const api = server();
    api.set(`POST ${DETAIL}/research-runs`, () =>
      problem(422, 'board-repo-missing', 'no board with a repository'),
    );
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    const button = await panel.findByRole('button', { name: 'Research' });
    await vi.waitFor(() => {
      expect(button).toBeEnabled();
    });
    await userEvent.click(button);

    expect(await panel.findByRole('alert')).toHaveTextContent(
      'Link the question to a ticket of a board with a repository',
    );
    expect(button).toBeEnabled();
    expect(panel.getByRole('link', { name: 'Link a repository' })).toHaveAttribute(
      'href',
      '/setup',
    );
  });

  it('leads a research without a free account to the accounts', async () => {
    const api = server();
    api.set(`POST ${DETAIL}/research-runs`, () => problem(409, 'dispatch-no-account', 'held back'));
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    const button = await panel.findByRole('button', { name: 'Research' });
    await vi.waitFor(() => {
      expect(button).toBeEnabled();
    });
    await userEvent.click(button);

    await panel.findByRole('alert');
    expect(panel.getByRole('link', { name: 'Open accounts' })).toHaveAttribute(
      'href',
      '/settings#accounts',
    );
  });

  it.each([
    ['dispatch-paused', 'The dispatcher is paused'],
    ['dispatch-no-account', 'No Claude account is free'],
  ])('says apart that a research is held back by %s', async (code, text) => {
    const api = server();
    api.set(`POST ${DETAIL}/research-runs`, () => problem(409, code, 'held back'));
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    const button = await panel.findByRole('button', { name: 'Research' });
    await vi.waitFor(() => {
      expect(button).toBeEnabled();
    });
    await userEvent.click(button);

    const alert = await panel.findByRole('alert');
    expect(alert).toHaveTextContent(text);
    expect(alert).not.toHaveTextContent(/paused or no/);
  });

  it('offers no research on a decided question', async () => {
    server(detail({ state: 'answered', ready: false }));
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await panel.findByRole('button', { name: 'Reopen' });
    expect(panel.queryByRole('button', { name: /Research/ })).not.toBeInTheDocument();
  });
});

describe('QuestionsPage editing and links', () => {
  it('asks a new question and opens it', async () => {
    const api = server();
    api.set(`POST ${LIST}`, () =>
      json(201, { ...detail({ key: 'ARC-Q0002', title: 'Which host?' }), research: [] }),
    );
    api.set('GET /api/v1/questions/ARC-Q0002', () =>
      json(200, { ...detail({ key: 'ARC-Q0002', title: 'Which host?' }), research: [] }),
    );
    renderApp('/questions');

    await userEvent.click(await screen.findByRole('button', { name: 'New question' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New question in ARC' }));
    await userEvent.type(dialog.getByRole('textbox', { name: 'Title' }), ' Which host? ');
    await userEvent.type(dialog.getByRole('combobox', { name: 'Tickets' }), 'ARC-0001, arc-2');
    await userEvent.type(dialog.getByRole('combobox', { name: 'Tags' }), 'ops, ');
    await userEvent.click(dialog.getByRole('button', { name: 'Ask' }));

    const [sent] = api.requests(`POST ${LIST}`);
    expect(await sent?.json()).toEqual({
      title: 'Which host?',
      tags: ['ops'],
      tickets: ['ARC-0001', 'arc-2'],
    });
    expect(await screen.findByRole('article', { name: 'Question ARC-Q0002' })).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('shows a refused ticket at the tickets field and keeps the dialog', async () => {
    const api = server();
    api.set(`POST ${LIST}`, () =>
      problem(422, 'question-ticket-other-project', 'ticket ZED-1 belongs to another project', [
        { field: 'tickets', message: 'ticket ZED-1 belongs to another project' },
      ]),
    );
    renderApp('/questions');

    await userEvent.click(await screen.findByRole('button', { name: 'New question' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New question in ARC' }));
    await userEvent.type(dialog.getByRole('textbox', { name: 'Title' }), 'Why?');
    await userEvent.type(dialog.getByRole('combobox', { name: 'Tickets' }), 'ZED-1');
    await userEvent.click(dialog.getByRole('button', { name: 'Ask' }));

    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'A question is only about tickets of its own project.',
    );
    expect(dialog.getByRole('combobox', { name: 'Tickets' })).toHaveAttribute(
      'aria-invalid',
      'true',
    );
  });

  it('edits only the changed fields at the version the form opened on', async () => {
    let current = detail({ occasion: 'planning' });
    const api = server(current);
    api.set(`GET ${DETAIL}`, () => json(200, current));
    api.set(`PATCH ${DETAIL}`, () => {
      current = detail({ title: 'Which database?', tags: ['data'], version: 2 });
      return json(200, current);
    });
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const form = within(panel.getByRole('form', { name: 'Edit the question' }));
    const title = form.getByRole('textbox', { name: 'Title' });
    await userEvent.clear(title);
    await userEvent.type(title, 'Which database?');
    await userEvent.clear(form.getByRole('textbox', { name: 'Occasion' }));
    const tags = form.getByRole('combobox', { name: 'Tags' });
    await userEvent.clear(tags);
    await userEvent.type(tags, 'data');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    const [sent] = api.requests(`PATCH ${DETAIL}`);
    expect(await sent?.json()).toEqual({
      version: 1,
      title: 'Which database?',
      occasion: null,
      tags: ['data'],
    });
    expect(await panel.findByRole('heading', { name: 'Which database?' })).toBeInTheDocument();
    expect(panel.queryByRole('form', { name: 'Edit the question' })).not.toBeInTheDocument();
  });

  it('offers the keys of the project with their titles, without those linked already', async () => {
    const api = server(detail({ dependsOn: ['ARC-Q0002'] }));
    for (const [route, handler] of Object.entries(knownValueRoutes())) api.set(route, handler);
    api.set(`PUT ${DETAIL}/tickets`, () => json(200, detail({ version: 2 })));
    renderApp('/questions?question=ARC-Q0001');

    const rail = within(await screen.findByRole('complementary', { name: 'Links and details' }));
    await userEvent.click(rail.getByRole('combobox', { name: 'Add a ticket' }));
    const tickets = rail.getByRole('listbox', { name: 'Add a ticket' });
    await waitFor(() => {
      expect(optionNames(tickets)).toEqual(['ARC-0002 Serve the API']);
    });
    await userEvent.click(rail.getByRole('combobox', { name: 'Add a dependency' }));
    const depends = rail.getByRole('listbox', { name: 'Add a dependency' });
    expect(optionNames(depends)).toEqual(['ARC-0001 Show the board', 'ARC-0002 Serve the API']);
    await userEvent.type(rail.getByRole('combobox', { name: 'Add a ticket' }), 'serve');
    await userEvent.keyboard('{ArrowDown}{Enter}{Enter}');
    const [linked] = api.requests(`PUT ${DETAIL}/tickets`);
    expect(await linked?.json()).toEqual({ version: 1, tickets: ['ARC-0001', 'ARC-0002'] });

    await userEvent.click(await screen.findByRole('button', { name: 'New question' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New question in ARC' }));
    await userEvent.type(dialog.getByRole('combobox', { name: 'Tickets' }), 'board');
    expect(optionNames(dialog.getByRole('listbox', { name: 'Tickets' }))).toEqual([
      'ARC-0001 Show the board',
    ]);
    await userEvent.keyboard('{ArrowDown}{Enter}');
    expect(dialog.getByRole('combobox', { name: 'Tickets' })).toHaveValue('ARC-0001, ');
    expect(dialog.getByRole('combobox', { name: 'Tickets' })).not.toHaveAccessibleDescription();
  });

  it('adds and removes tickets and dependencies in the rail', async () => {
    const api = server(
      detail({ dependsOn: ['ARC-Q0002'], waitingOn: [{ key: 'ARC-Q0002', state: 'open' }] }),
    );
    api.set(`PUT ${DETAIL}/tickets`, () => json(200, detail({ version: 2 })));
    api.set(`PUT ${DETAIL}/depends`, () => json(200, detail({ version: 2 })));
    renderApp('/questions?question=ARC-Q0001');

    const rail = within(await screen.findByRole('complementary', { name: 'Links and details' }));
    expect(rail.getByText('still open')).toBeInTheDocument();
    await userEvent.type(rail.getByRole('combobox', { name: 'Add a ticket' }), 'arc-2');
    const tickets = within(rail.getByRole('region', { name: 'Tickets' }));
    await userEvent.click(tickets.getByRole('button', { name: 'Add' }));
    const [linked] = api.requests(`PUT ${DETAIL}/tickets`);
    expect(await linked?.json()).toEqual({ version: 1, tickets: ['ARC-0001', 'ARC-2'] });
    await vi.waitFor(() => {
      expect(rail.getByRole('combobox', { name: 'Add a ticket' })).toHaveValue('');
    });

    await userEvent.click(rail.getByRole('button', { name: 'Remove ARC-Q0002' }));
    const [depends] = api.requests(`PUT ${DETAIL}/depends`);
    expect(await depends?.json()).toEqual({ version: 1, dependsOn: [] });
  });

  it('shows a refused circle and why an agent may not let a ticket go', async () => {
    const api = server();
    api.set(`PUT ${DETAIL}/depends`, () =>
      problem(
        422,
        'dependency-cycle',
        'dependencies would run in a circle: ARC-Q0001 -> ARC-Q0002 -> ARC-Q0001',
      ),
    );
    api.set(`PUT ${DETAIL}/tickets`, () =>
      problem(403, 'decision-needs-person', 'letting ARC-0001 go stays with the person'),
    );
    renderApp('/questions?question=ARC-Q0001');

    const rail = within(await screen.findByRole('complementary', { name: 'Links and details' }));
    await userEvent.type(rail.getByRole('combobox', { name: 'Add a dependency' }), 'ARC-Q0002');
    const depends = within(rail.getByRole('region', { name: 'Depends on' }));
    await userEvent.click(depends.getByRole('button', { name: 'Add' }));
    expect(await rail.findByRole('alert')).toHaveTextContent('ARC-Q0001 -> ARC-Q0002 -> ARC-Q0001');
    expect(rail.getByRole('combobox', { name: 'Add a dependency' })).toHaveValue('ARC-Q0002');

    await userEvent.click(rail.getByRole('button', { name: 'Remove ARC-0001' }));
    await vi.waitFor(() => {
      expect(rail.getByRole('alert')).toHaveTextContent(
        'Only a person lets a ticket go from an open question.',
      );
    });
  });

  it('folds the rail and the list and remembers it', async () => {
    server();
    const { unmount } = renderApp('/questions?question=ARC-Q0001');

    const rail = await screen.findByRole('complementary', { name: 'Links and details' });
    await userEvent.click(within(rail).getByRole('button', { name: /Hide links and details/ }));
    expect(
      await screen.findByRole('button', { name: 'Show links and details, 1 ticket waits' }),
    ).toHaveAttribute('aria-expanded', 'false');
    await userEvent.click(screen.getByRole('button', { name: /Hide the list/ }));
    expect(
      screen.getByRole('button', { name: 'Show the question list, 1 question' }),
    ).toBeInTheDocument();
    unmount();

    renderApp('/questions?question=ARC-Q0001');
    const show = await screen.findByRole('button', { name: 'Show the question list, 1 question' });
    await userEvent.click(show);
    await userEvent.click(await screen.findByRole('button', { name: /Show links and details/ }));
    expect(await screen.findByRole('combobox', { name: 'Add a ticket' })).toBeInTheDocument();
  });

  it('searches and filters by tag, ticket and origin', async () => {
    const api = server();
    const other = question({
      key: 'ARC-Q0002',
      id: '0190a0b0-0000-7000-8000-00000000f002',
      title: 'Which host?',
      tags: ['ops'],
      tickets: [],
      originKind: 'human',
    });
    api.set(`GET ${LIST}`, () =>
      json(200, { items: [question(), other], counts: { open: 2, answered: 0, discarded: 0 } }),
    );
    renderApp('/questions');

    const list = within(await screen.findByRole('region', { name: 'Question list' }));
    await list.findByRole('button', { name: /ARC-Q0002/ });
    const search = screen.getByRole('searchbox', { name: 'Search questions' });
    await userEvent.type(search, 'host');
    expect(list.queryByRole('button', { name: /ARC-Q0001/ })).not.toBeInTheDocument();
    await userEvent.clear(search);

    await userEvent.click(screen.getByRole('button', { name: 'Filters' }));
    const filters = within(screen.getByRole('group', { name: 'Filters' }));
    await choose(filters.getByRole('combobox', { name: 'Tag' }), 'storage');
    expect(list.queryByRole('button', { name: /ARC-Q0002/ })).not.toBeInTheDocument();
    expect(list.getByRole('button', { name: /ARC-Q0001/ })).toBeInTheDocument();
    await choose(filters.getByRole('combobox', { name: 'Origin' }), 'Person');
    expect(list.getByText('No questions match these filters.')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Reset filters' }));
    expect(list.getByRole('button', { name: /ARC-Q0002/ })).toBeInTheDocument();
    await choose(filters.getByRole('combobox', { name: 'Ticket' }), 'ARC-0001');
    expect(list.queryByRole('button', { name: /ARC-Q0002/ })).not.toBeInTheDocument();
  });

  it('opens on the questions about a ticket', async () => {
    const api = server();
    const other = question({
      key: 'ARC-Q0002',
      id: '0190a0b0-0000-7000-8000-00000000f002',
      tickets: [],
    });
    api.set(`GET ${LIST}`, () =>
      json(200, { items: [question(), other], counts: { open: 2, answered: 0, discarded: 0 } }),
    );
    renderApp('/questions?ticket=ARC-0001');

    const list = within(await screen.findByRole('region', { name: 'Question list' }));
    expect(await list.findByRole('button', { name: /ARC-Q0001/ })).toBeInTheDocument();
    expect(list.queryByRole('button', { name: /ARC-Q0002/ })).not.toBeInTheDocument();
    expect(screen.getByRole('combobox', { name: 'Ticket' })).toHaveTextContent('ARC-0001');
  });
});

describe('QuestionsPage conflicts, field errors, rail facts and live updates', () => {
  it('offers keeping an edit only once the newer version is loaded', async () => {
    let current = detail();
    let failing = false;
    const api = server(current);
    api.set(`GET ${DETAIL}`, () =>
      failing ? problem(503, 'store-busy', 'try again') : json(200, current),
    );
    api.set(`PATCH ${DETAIL}`, () => problem(409, 'version-conflict', 'changed by someone else'));
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    // another tab saves, and the refetch after the refused save fails
    current = detail({ title: 'Renamed elsewhere', version: 2 });
    failing = true;
    const form = within(panel.getByRole('form', { name: 'Edit the question' }));
    await userEvent.type(form.getByRole('combobox', { name: 'Tags' }), ', mine');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    const choice = within(await form.findByRole('alertdialog', { name: 'Save conflict' }));
    expect(choice.getByRole('status')).toHaveTextContent('Waiting for the newer version...');
    expect(choice.getByRole('button', { name: 'Keep mine' })).toBeDisabled();
    expect(choice.getByRole('button', { name: 'Reload' })).toBeEnabled();
    expect(form.getByRole('combobox', { name: 'Tags' })).toHaveValue('storage, mine');
    expect(panel.getByText('Could not load the newest version.')).toBeInTheDocument();
    failing = false;
    act(() => {
      FakeEventSource.latest().emit('change', { seq: 1, entity: 'question' });
    });

    await vi.waitFor(() => {
      expect(choice.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
    expect(choice.queryByRole('status')).not.toBeInTheDocument();
    expect(panel.queryByText('Could not load the newest version.')).not.toBeInTheDocument();
  });

  it('offers keeping a rail change only once the newer version is loaded', async () => {
    let current = detail();
    let failing = false;
    const api = server(current);
    api.set(`GET ${DETAIL}`, () =>
      failing ? problem(503, 'store-busy', 'try again') : json(200, current),
    );
    api.set(`PUT ${DETAIL}/tickets`, () =>
      problem(409, 'version-conflict', 'changed by someone else'),
    );
    renderApp('/questions?question=ARC-Q0001');

    const rail = within(await screen.findByRole('complementary', { name: 'Links and details' }));
    current = detail({ version: 2 });
    failing = true;
    await userEvent.type(rail.getByRole('combobox', { name: 'Add a ticket' }), 'ARC-0002');
    const tickets = within(rail.getByRole('region', { name: 'Tickets' }));
    await userEvent.click(tickets.getByRole('button', { name: 'Add' }));

    const choice = within(await tickets.findByRole('alertdialog', { name: 'Save conflict' }));
    expect(choice.getByRole('button', { name: 'Keep mine' })).toBeDisabled();
    failing = false;
    act(() => {
      FakeEventSource.latest().emit('change', { seq: 1, entity: 'question' });
    });
    await vi.waitFor(() => {
      expect(choice.getByRole('button', { name: 'Keep mine' })).toBeEnabled();
    });
  });

  it('keeps the version the edit opened on and lets the person keep their edit', async () => {
    let current = detail();
    const api = server(current);
    api.set(`GET ${DETAIL}`, () => json(200, current));
    const sent: unknown[] = [];
    api.set(`PATCH ${DETAIL}`, async (request) => {
      const body = (await request.json()) as { version: number; title?: string };
      sent.push(body);
      if (body.version !== current.question.version) {
        return problem(409, 'version-conflict', 'changed by someone else');
      }
      current = detail({ ...current.question, title: body.title ?? '', version: 3 });
      return json(200, current);
    });
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    // another tab saves a description meanwhile and this page hears of it
    current = detail({ description: 'From the other tab', version: 2 });
    act(() => {
      FakeEventSource.latest().emit('change', { seq: 1, entity: 'question' });
    });
    await vi.waitFor(() => {
      expect(api.requests(`GET ${DETAIL}`).length).toBeGreaterThan(1);
    });
    const form = within(panel.getByRole('form', { name: 'Edit the question' }));
    const title = form.getByRole('textbox', { name: 'Title' });
    await userEvent.clear(title);
    await userEvent.type(title, 'Mine');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    const choice = within(await form.findByRole('alertdialog', { name: 'Save conflict' }));
    expect(sent[0]).toEqual({ version: 1, title: 'Mine' });
    await userEvent.click(choice.getByRole('button', { name: 'Keep mine' }));

    await vi.waitFor(() => {
      expect(sent[1]).toEqual({ version: 2, title: 'Mine' });
    });
    expect(await panel.findByRole('heading', { name: 'Mine' })).toBeInTheDocument();
    expect(panel.getByText('From the other tab')).toBeInTheDocument();
  });

  it('reloads the newest version into the form when the person chooses it', async () => {
    let current = detail();
    const api = server(current);
    api.set(`GET ${DETAIL}`, () => json(200, current));
    api.set(`PATCH ${DETAIL}`, () => problem(409, 'version-conflict', 'changed by someone else'));
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    current = detail({ title: 'Renamed elsewhere', version: 2 });
    const form = within(panel.getByRole('form', { name: 'Edit the question' }));
    await userEvent.type(form.getByRole('combobox', { name: 'Tags' }), ', mine');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));
    const choice = within(await form.findByRole('alertdialog', { name: 'Save conflict' }));
    await vi.waitFor(() => {
      expect(api.requests(`GET ${DETAIL}`).length).toBeGreaterThan(1);
    });
    await userEvent.click(choice.getByRole('button', { name: 'Reload' }));

    expect(form.getByRole('textbox', { name: 'Title' })).toHaveValue('Renamed elsewhere');
    expect(form.getByRole('combobox', { name: 'Tags' })).toHaveValue('storage');
    expect(form.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

  it('shows a refused edit at the field the daemon names', async () => {
    const api = server();
    api.set(`PATCH ${DETAIL}`, () =>
      problem(422, 'value-too-long', 'the occasion has more than 400 characters', [
        { field: 'occasion', message: 'the occasion has more than 400 characters' },
      ]),
    );
    renderApp('/questions?question=ARC-Q0001');

    const panel = within(await screen.findByRole('article', { name: 'Question ARC-Q0001' }));
    await userEvent.click(panel.getByRole('button', { name: 'Edit' }));
    const form = within(panel.getByRole('form', { name: 'Edit the question' }));
    await userEvent.type(form.getByRole('textbox', { name: 'Occasion' }), 'long');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    const alert = await form.findByRole('alert');
    expect(alert).toHaveTextContent('the occasion has more than 400 characters');
    expect(form.getByRole('textbox', { name: 'Occasion' })).toHaveAttribute('aria-invalid', 'true');
    expect(alert.previousElementSibling).toContainElement(
      form.getByRole('textbox', { name: 'Occasion' }),
    );
  });

  it('shows a refused new question at the field the daemon names', async () => {
    const api = server();
    api.set(`POST ${LIST}`, () =>
      problem(422, 'value-too-long', 'label x is too long', [
        { field: 'tags', message: 'label x is too long' },
      ]),
    );
    renderApp('/questions');

    await userEvent.click(await screen.findByRole('button', { name: 'New question' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New question in ARC' }));
    expect(dialog.getByRole('textbox', { name: 'Title' })).toHaveFocus();
    await userEvent.type(dialog.getByRole('textbox', { name: 'Title' }), 'Why?');
    await userEvent.type(dialog.getByRole('combobox', { name: 'Tags' }), 'x');
    await userEvent.click(dialog.getByRole('button', { name: 'Ask' }));

    expect(await dialog.findByRole('alert')).toHaveTextContent('label x is too long');
    expect(dialog.getByRole('combobox', { name: 'Tags' })).toHaveAttribute('aria-invalid', 'true');
    expect(dialog.getByRole('textbox', { name: 'Title' })).toHaveAttribute('aria-invalid', 'false');
  });

  it('keeps a rail change on top of a newer version when the person chooses it', async () => {
    let current = detail();
    const api = server(current);
    api.set(`GET ${DETAIL}`, () => json(200, current));
    const sent: unknown[] = [];
    api.set(`PUT ${DETAIL}/tickets`, async (request) => {
      const body = (await request.json()) as { version: number };
      sent.push(body);
      if (body.version !== current.question.version) {
        return problem(409, 'version-conflict', 'changed by someone else');
      }
      return json(200, current);
    });
    renderApp('/questions?question=ARC-Q0001');

    const rail = within(await screen.findByRole('complementary', { name: 'Links and details' }));
    current = detail({
      version: 2,
      tickets: [
        { key: 'ARC-0001', title: 'Login page', status: 'backlog' },
        { key: 'ARC-0003', title: 'Linked elsewhere', status: 'backlog' },
      ],
    });
    await userEvent.type(rail.getByRole('combobox', { name: 'Add a ticket' }), 'ARC-0002');
    const tickets = within(rail.getByRole('region', { name: 'Tickets' }));
    await userEvent.click(tickets.getByRole('button', { name: 'Add' }));
    const choice = within(await tickets.findByRole('alertdialog', { name: 'Save conflict' }));
    await vi.waitFor(() => {
      expect(rail.getByText('Linked elsewhere')).toBeInTheDocument();
    });
    await userEvent.click(choice.getByRole('button', { name: 'Keep mine' }));

    await vi.waitFor(() => {
      expect(sent[1]).toEqual({ version: 2, tickets: ['ARC-0001', 'ARC-0003', 'ARC-0002'] });
    });
    expect(sent[0]).toEqual({ version: 1, tickets: ['ARC-0001', 'ARC-0002'] });
  });

  it('shows where the question came from, when it was decided and that its tickets are free', async () => {
    server(
      detail({
        state: 'answered',
        ready: false,
        originSession: 's-1',
        decision: { text: 'Db', byName: 'Ben', at: 2, autopilot: false },
      }),
    );
    renderApp('/questions?question=ARC-Q0001');

    const rail = within(await screen.findByRole('complementary', { name: 'Links and details' }));
    expect(rail.getByText('claude (session), session s-1')).toBeInTheDocument();
    expect(rail.getByText('Decided')).toBeInTheDocument();
    expect(rail.getByText('Released; they no longer wait.')).toBeInTheDocument();
    expect(rail.queryByRole('region', { name: 'Research' })).not.toBeInTheDocument();
  });

  it('offers the research command of an open question', async () => {
    server();
    renderApp('/questions?question=ARC-Q0001');

    const rail = within(await screen.findByRole('complementary', { name: 'Links and details' }));
    const research = within(rail.getByRole('region', { name: 'Research' }));
    expect(research.getByText('/nullradix:question ARC-Q0001')).toBeInTheDocument();
  });

  it('refetches the question when one of its tickets changes', async () => {
    let current = detail();
    const api = server(current);
    api.set(`GET ${DETAIL}`, () => json(200, current));
    renderApp('/questions?question=ARC-Q0001');

    const rail = within(await screen.findByRole('complementary', { name: 'Links and details' }));
    expect(rail.getByText('waits')).toBeInTheDocument();
    current = detail({
      tickets: [{ key: 'ARC-0001', title: 'Login page renamed', status: 'done' }],
    });
    act(() => {
      FakeEventSource.latest().emit('change', { seq: 1, entity: 'ticket' });
    });

    expect(await rail.findByText('Login page renamed')).toBeInTheDocument();
  });
});
