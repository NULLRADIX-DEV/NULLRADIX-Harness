import { screen, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { PROJECT_ID } from '../../test/boardServer';
import { fakeApi, json, problem } from '../../test/fakeApi';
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
    await userEvent.type(dialog.getByRole('textbox', { name: 'Tickets' }), 'ARC-0001, arc-2');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Tags' }), 'ops, ');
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
      problem(422, 'question-ticket-other-project', 'ticket ZED-1 belongs to another project'),
    );
    renderApp('/questions');

    await userEvent.click(await screen.findByRole('button', { name: 'New question' }));
    const dialog = within(await screen.findByRole('dialog', { name: 'New question in ARC' }));
    await userEvent.type(dialog.getByRole('textbox', { name: 'Title' }), 'Why?');
    await userEvent.type(dialog.getByRole('textbox', { name: 'Tickets' }), 'ZED-1');
    await userEvent.click(dialog.getByRole('button', { name: 'Ask' }));

    expect(await dialog.findByRole('alert')).toHaveTextContent(
      'A question is only about tickets of its own project.',
    );
    expect(dialog.getByRole('textbox', { name: 'Tickets' })).toHaveAttribute(
      'aria-invalid',
      'true',
    );
  });

  it('edits title, description, occasion and tags at the version it read', async () => {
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
    const tags = form.getByRole('textbox', { name: 'Tags' });
    await userEvent.clear(tags);
    await userEvent.type(tags, 'data');
    await userEvent.click(form.getByRole('button', { name: 'Save' }));

    const [sent] = api.requests(`PATCH ${DETAIL}`);
    expect(await sent?.json()).toEqual({
      version: 1,
      title: 'Which database?',
      description: 'Files or a database',
      occasion: null,
      tags: ['data'],
    });
    expect(await panel.findByRole('heading', { name: 'Which database?' })).toBeInTheDocument();
    expect(panel.queryByRole('form', { name: 'Edit the question' })).not.toBeInTheDocument();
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
    await userEvent.type(rail.getByRole('textbox', { name: 'Add a ticket' }), 'arc-2');
    const tickets = within(rail.getByRole('region', { name: 'Tickets' }));
    await userEvent.click(tickets.getByRole('button', { name: 'Add' }));
    const [linked] = api.requests(`PUT ${DETAIL}/tickets`);
    expect(await linked?.json()).toEqual({ version: 1, tickets: ['ARC-0001', 'ARC-2'] });
    await vi.waitFor(() => {
      expect(rail.getByRole('textbox', { name: 'Add a ticket' })).toHaveValue('');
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
    await userEvent.type(rail.getByRole('textbox', { name: 'Add a dependency' }), 'ARC-Q0002');
    const depends = within(rail.getByRole('region', { name: 'Depends on' }));
    await userEvent.click(depends.getByRole('button', { name: 'Add' }));
    expect(await rail.findByRole('alert')).toHaveTextContent('ARC-Q0001 -> ARC-Q0002 -> ARC-Q0001');
    expect(rail.getByRole('textbox', { name: 'Add a dependency' })).toHaveValue('ARC-Q0002');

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
    expect(await screen.findByRole('textbox', { name: 'Add a ticket' })).toBeInTheDocument();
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
    await userEvent.selectOptions(filters.getByRole('combobox', { name: 'Tag' }), 'storage');
    expect(list.queryByRole('button', { name: /ARC-Q0002/ })).not.toBeInTheDocument();
    expect(list.getByRole('button', { name: /ARC-Q0001/ })).toBeInTheDocument();
    await userEvent.selectOptions(filters.getByRole('combobox', { name: 'Origin' }), 'human');
    expect(list.getByText('No questions match these filters.')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Reset filters' }));
    expect(list.getByRole('button', { name: /ARC-Q0002/ })).toBeInTheDocument();
    await userEvent.selectOptions(filters.getByRole('combobox', { name: 'Ticket' }), 'ARC-0001');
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
    expect(screen.getByRole('combobox', { name: 'Ticket' })).toHaveValue('ARC-0001');
  });
});
