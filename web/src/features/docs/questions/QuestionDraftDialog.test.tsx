import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
  type BoundFunctions,
  type queries,
} from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, TICKETS, doc, docTicket, docsServer, file } from '../../../test/docsServer';
import { json, problem } from '../../../test/fakeApi';
import {
  QUESTION_RUN_ID,
  questionDraftDto,
  questionDraftServer,
  START,
  questionItem,
} from '../../../test/questionDraftServer';
import { renderApp } from '../../../test/renderApp';
import { descriptionRoom } from './create';
import type { QuestionDraft } from './queries';
import { QUESTION_RUN_PREFIX, keepQuestionRun, markQuestionsDone } from './questionStore';

// the answer of the daemon is asked for again quickly, so a test need not wait seconds
vi.mock('../revise/poll', () => ({ REVISE_POLL_MS: 20 }));

// the document view loads lazily; a cold load must not eat the first test's wait
beforeAll(async () => {
  await import('../DocMarkdown');
});

const SPEC = 'docs/superpowers/specs/2026-12-01-login-design.md';
const PLAN = 'docs/superpowers/plans/2026-12-01-login.md';
const TEXT = '# Login design\n\nIntro.\n\n## Goals\n\nSign in.\n\n## Risks\n\nNone.\n';
const KEY = `${QUESTION_RUN_PREFIX}${BOARD_ID}`;
const TITLE = 'Open questions in Login design';

const THREE = [
  questionItem('Which store?', { source: { heading: 'Goals', startLine: 5, endLine: 7 } }),
  questionItem('Who may sign in?', { source: { heading: 'Risks', startLine: 9, endLine: 9 } }),
  questionItem('How long is a session?', { source: { heading: null, startLine: 1, endLine: 3 } }),
];

function server(
  tickets = [docTicket(1, { heading: 'Goals' }), docTicket(2, { heading: 'Risks' })],
) {
  const api = docsServer({
    items: [doc(SPEC, { title: 'Login design' }), doc(PLAN, { title: 'Login plan' })],
    files: new Map([
      [SPEC, file(SPEC, TEXT, { title: 'Login design' })],
      [PLAN, file(PLAN, '# Login plan\n\nSteps.\n')],
    ]),
    tickets: new Map([[SPEC, { items: tickets }]]),
  });
  return { api, q: questionDraftServer(api) };
}

const at = (path: string) => `/docs?path=${encodeURIComponent(path)}`;

// What this browser keeps for a run that was started earlier.
function keep(changes: Record<string, unknown> = {}) {
  window.localStorage.setItem(
    KEY,
    JSON.stringify({
      runId: QUESTION_RUN_ID,
      path: SPEC,
      title: 'Login design',
      startedAt: Date.now() - 5000,
      done: [],
      ...changes,
    }),
  );
}

const tools = () => within(screen.getByRole('complementary', { name: 'Tools' }));
const dialog = () => screen.findByRole('dialog', { name: TITLE }).then((found) => within(found));
const tiles = (box: BoundFunctions<typeof queries>) =>
  within(box.getByRole('list', { name: 'Questions' })).getAllByRole('listitem');

function tileAt(box: BoundFunctions<typeof queries>, index: number): HTMLElement {
  const tile = tiles(box)[index];
  if (tile === undefined) throw new Error(`no tile at ${String(index)}`);
  return tile;
}

async function find() {
  await userEvent.click(await screen.findByRole('button', { name: 'Find open questions' }));
  return dialog();
}

// A dialog that shows the review of the questions Claude found, the three by default.
async function review(setup = server(), found: Partial<QuestionDraft> = { drafts: THREE }) {
  renderApp(at(SPEC));
  const box = await find();
  await box.findByRole('heading', { name: 'Looking for open questions...' });
  setup.q.run = questionDraftDto({ state: 'ready', path: SPEC, ...found });
  await box.findByRole('heading', { name: 'Review the questions' });
  return { ...setup, box };
}

describe('Find open questions', () => {
  it('starts a search of the open document and waits with the elapsed time and Cancel', async () => {
    const { q } = server();
    renderApp(at(SPEC));
    const box = await find();

    expect(
      await box.findByRole('heading', { name: 'Looking for open questions...' }),
    ).toBeInTheDocument();
    expect(box.getByText(/Elapsed/)).toBeInTheDocument();
    expect(box.getByRole('button', { name: 'Cancel' })).toBeInTheDocument();
    expect(q.startBodies).toEqual([{ path: SPEC }]);
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? 'null')).toMatchObject({
      runId: QUESTION_RUN_ID,
      path: SPEC,
      title: 'Login design',
      done: [],
    });
  });

  it('shows the questions as tiles with their lines and the fields of the selected one', async () => {
    const { box } = await review(server(), {
      drafts: THREE,
      dropped: [{ index: 3, reason: 'has no title' }],
    });
    await box.findByText('Suggestion 4: has no title');
    expect(box.getByText('1 suggestion was left out')).toBeInTheDocument();

    expect(tiles(box)).toHaveLength(3);
    expect(within(tileAt(box, 0)).getByText('Lines 5-7')).toBeInTheDocument();
    expect(within(tileAt(box, 0)).getByText('Goals')).toBeInTheDocument();
    expect(within(tileAt(box, 1)).getByText('Line 9')).toBeInTheDocument();
    expect(box.getByRole('textbox', { name: 'Title' })).toHaveValue('Which store?');
    expect(box.getByRole('textbox', { name: 'Description' })).toHaveValue('Why Which store?');
    expect(box.getByRole('textbox', { name: 'Answer (optional)' })).toHaveValue('');

    await userEvent.click(within(tileAt(box, 1)).getByRole('button'));
    expect(box.getByRole('textbox', { name: 'Title' })).toHaveValue('Who may sign in?');
  });

  it('says so when the document has no open question', async () => {
    const { q } = server();
    renderApp(at(SPEC));
    const box = await find();
    q.run = questionDraftDto({ state: 'ready', path: SPEC });
    expect(await box.findByText('No open questions found')).toBeInTheDocument();
    expect(box.queryByRole('button', { name: /^Create/ })).not.toBeInTheDocument();
    await userEvent.click(box.getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('stops the search with Cancel and drops what the browser kept', async () => {
    const { q } = server();
    renderApp(at(SPEC));
    const box = await find();
    await box.findByRole('heading', { name: 'Looking for open questions...' });
    await userEvent.click(box.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(q.cancels).toBe(1);
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('keeps a running search when the dialog is closed, and the page opens it again', async () => {
    const { q } = server();
    renderApp(at(SPEC));
    const box = await find();
    await box.findByRole('heading', { name: 'Looking for open questions...' });
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(q.cancels).toBe(0);
    expect(window.localStorage.getItem(KEY)).not.toBeNull();

    await tools().findByText('Claude is looking for open questions in Login design.');
    await userEvent.click(tools().getByRole('button', { name: 'Find open questions' }));
    const again = await dialog();
    expect(
      await again.findByRole('heading', { name: 'Looking for open questions...' }),
    ).toBeInTheDocument();
    expect(q.startBodies).toHaveLength(1);
  });

  it('shows why a search failed and starts the next one on Try again', async () => {
    const { q } = server();
    renderApp(at(SPEC));
    const box = await find();
    await box.findByRole('heading', { name: 'Looking for open questions...' });
    q.run = questionDraftDto({
      state: 'failed',
      failure: { code: 'question-draft-run-failed', message: 'Claude stopped' },
    });
    expect(await box.findByText('Claude stopped')).toBeInTheDocument();

    await userEvent.click(box.getByRole('button', { name: 'Try again' }));
    await waitFor(() => {
      expect(q.startBodies).toHaveLength(2);
    });
    expect(
      await box.findByRole('heading', { name: 'Looking for open questions...' }),
    ).toBeInTheDocument();
  });

  it('offers the running search of another tab when a start is refused', async () => {
    const { api, q } = server();
    renderApp(at(SPEC));
    await screen.findByRole('button', { name: 'Find open questions' });
    // another tab starts a search of another document just before this start arrives
    api.set(`POST ${START}`, async (request) => {
      q.startBodies.push(await request.json());
      keep({ path: PLAN, title: 'Login plan' });
      q.run = questionDraftDto({ state: 'running', path: PLAN });
      return problem(409, 'question-draft-running', 'one runs');
    });
    const box = await find();
    expect(
      await box.findByRole('heading', { name: 'A search is already running' }),
    ).toBeInTheDocument();
    expect(box.getByText(/looking for open questions in Login plan/)).toBeInTheDocument();

    await userEvent.click(box.getByRole('button', { name: 'Open that search' }));
    const other = await screen.findByRole('dialog', { name: 'Open questions in Login plan' });
    expect(
      await within(other).findByRole('heading', { name: 'Looking for open questions...' }),
    ).toBeInTheDocument();
    expect(q.startBodies).toHaveLength(1);
  });

  it('tries again with the document of the search that was followed', async () => {
    const { api, q } = server();
    renderApp(at(SPEC));
    await screen.findByRole('button', { name: 'Find open questions' });
    api.set(`POST ${START}`, async (request) => {
      q.startBodies.push(await request.json());
      keep({ path: PLAN, title: 'Login plan' });
      q.run = questionDraftDto({ state: 'running', path: PLAN });
      return problem(409, 'question-draft-running', 'one runs');
    });
    const box = await find();
    await userEvent.click(await box.findByRole('button', { name: 'Open that search' }));
    const other = within(
      await screen.findByRole('dialog', { name: 'Open questions in Login plan' }),
    );
    await other.findByRole('heading', { name: 'Looking for open questions...' });
    api.set(`POST ${START}`, async (request) => {
      q.startBodies.push(await request.json());
      return json(202, questionDraftDto({ path: PLAN }));
    });
    q.run = questionDraftDto({
      state: 'failed',
      path: PLAN,
      failure: { code: 'question-draft-run-failed', message: 'Claude stopped' },
    });
    await userEvent.click(await other.findByRole('button', { name: 'Try again' }));
    await waitFor(() => {
      expect(q.startBodies).toHaveLength(2);
    });
    expect(q.startBodies[1]).toEqual({ path: PLAN });
  });

  it('says another search runs when a start is refused and nothing is kept for it', async () => {
    const { q } = server();
    q.refusals.set('start', problem(409, 'question-draft-running', 'one runs'));
    renderApp(at(SPEC));
    const box = await find();
    expect(
      await box.findByText('Questions are already being searched for this board.'),
    ).toBeInTheDocument();
  });

  it('shows the refusal of a start', async () => {
    const { q } = server();
    q.refusals.set('start', problem(422, 'doc-too-large', 'too big'));
    renderApp(at(SPEC));
    const box = await find();
    expect(await box.findByText('This document is too large to search.')).toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });
});

describe('Create the questions', () => {
  it('creates one question per draft in order, with the source line, the occasion and the tickets', async () => {
    const { q, box } = await review();
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });

    expect(q.creates).toEqual([
      {
        title: 'Which store?',
        description: `Why Which store?\n\nSource: ${SPEC} > Goals (lines 5-7)`,
        occasion: `Document ${SPEC}`,
        tickets: ['ARC-0001'],
      },
      {
        title: 'Who may sign in?',
        description: `Why Who may sign in?\n\nSource: ${SPEC} > Risks (lines 9-9)`,
        occasion: `Document ${SPEC}`,
        tickets: ['ARC-0002'],
      },
      {
        title: 'How long is a session?',
        description: `Why How long is a session?\n\nSource: ${SPEC} (lines 1-3)`,
        occasion: `Document ${SPEC}`,
        tickets: [],
      },
    ]);
    expect(q.log).toEqual(['create 1', 'create 2', 'create 3']);
    expect(
      await screen.findByText('Created 3 questions: ARC-Q0001, ARC-Q0002, ARC-Q0003'),
    ).toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('sends the edited title and description, and not the removed draft', async () => {
    const { q, box } = await review();
    fireEvent.change(box.getByRole('textbox', { name: 'Title' }), {
      target: { value: '  Which database? ' },
    });
    fireEvent.change(box.getByRole('textbox', { name: 'Description' }), {
      target: { value: 'SQLite or files.' },
    });
    await userEvent.click(within(tileAt(box, 1)).getByRole('button'));
    await userEvent.click(box.getByRole('button', { name: 'Remove question #2' }));
    expect(tiles(box)).toHaveLength(2);
    expect(box.getByRole('button', { name: 'Create 2 questions' })).toBeInTheDocument();

    await userEvent.click(box.getByRole('button', { name: 'Create 2 questions' }));
    await waitFor(() => {
      expect(q.creates).toHaveLength(2);
    });
    expect(q.creates.map((body) => body.title)).toEqual([
      'Which database?',
      'How long is a session?',
    ]);
    expect(q.creates[0]?.description).toBe(
      `SQLite or files.\n\nSource: ${SPEC} > Goals (lines 5-7)`,
    );
  });

  it('does not create a question without a title', async () => {
    const { q, box } = await review();
    fireEvent.change(box.getByRole('textbox', { name: 'Title' }), { target: { value: '  ' } });
    expect(box.getByText('Give the question a title.')).toBeInTheDocument();
    expect(within(tileAt(box, 0)).getByText('Needs a title')).toBeInTheDocument();
    expect(box.getByRole('button', { name: 'Create 3 questions' })).toBeDisabled();
    expect(q.creates).toEqual([]);
  });

  it('cuts a description that would push the source line over the limit', async () => {
    const { box } = await review();
    const source = { heading: 'Goals', startLine: 5, endLine: 7 };
    const room = descriptionRoom({ id: 0, title: '', description: '', answer: '', source }, SPEC);
    const field = box.getByRole<HTMLTextAreaElement>('textbox', { name: 'Description' });
    fireEvent.change(field, { target: { value: 'x'.repeat(room + 50) } });
    expect(field.value).toHaveLength(room);
    expect(box.getByText(/at its limit/)).toBeInTheDocument();
  });

  it('keeps a refused draft with its message at the field while the others are created', async () => {
    const { q, box } = await review();
    q.createRefusals.set(
      1,
      problem(422, 'question-invalid', 'bad', [{ field: 'title', message: 'The title is taken.' }]),
    );
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));

    expect(await box.findByRole('button', { name: 'Create 1 question' })).toBeInTheDocument();
    expect(q.creates).toHaveLength(3);
    expect(tiles(box)).toHaveLength(1);
    expect(within(tileAt(box, 0)).getByText('Not created')).toBeInTheDocument();
    expect(box.getByRole('textbox', { name: 'Title' })).toHaveValue('Who may sign in?');
    expect(box.getByRole('textbox', { name: 'Title' })).toHaveAttribute('aria-invalid', 'true');
    expect(box.getAllByText('The title is taken.').length).toBeGreaterThan(0);
    const made = within(box.getByRole('region', { name: 'Created questions' }));
    expect(made.getByRole('link', { name: 'ARC-Q0001' })).toHaveAttribute(
      'href',
      '/questions?question=ARC-Q0001',
    );
    expect(made.getByRole('link', { name: 'ARC-Q0003' })).toBeInTheDocument();
    expect(screen.queryByText(/^Created \d questions/)).not.toBeInTheDocument();
    // what was made is not offered again after a reload
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? 'null')).toMatchObject({ done: [0, 2] });

    // the person fixes the title and the last draft is created
    q.createRefusals.clear();
    fireEvent.change(box.getByRole('textbox', { name: 'Title' }), {
      target: { value: 'Who signs in?' },
    });
    await userEvent.click(box.getByRole('button', { name: 'Create 1 question' }));
    expect(
      await screen.findByText('Created 3 questions: ARC-Q0001, ARC-Q0003, ARC-Q0004'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('says the limit of a description includes the source line', async () => {
    const { q, box } = await review();
    q.createRefusals.set(
      0,
      problem(422, 'question-invalid', 'bad', [{ field: 'description', message: 'Too long.' }]),
    );
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));
    expect(
      await box.findAllByText('Too long. The limit includes the source line.'),
    ).not.toHaveLength(0);
  });

  it('shows a refusal that names no field on the draft', async () => {
    const { q, box } = await review();
    q.createRefusals.set(0, problem(422, 'question-ticket-unknown', 'no such ticket'));
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));
    expect(await box.findByRole('button', { name: 'Create 1 question' })).toBeInTheDocument();
    expect(tiles(box)).toHaveLength(1);
  });

  it('sends the answer after its question and creates the question as decided', async () => {
    const { q, box } = await review();
    await userEvent.type(box.getByRole('textbox', { name: 'Answer (optional)' }), ' SQLite ');
    expect(within(tileAt(box, 0)).getByText('Has an answer')).toBeInTheDocument();
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(q.answers).toEqual([{ key: 'ARC-Q0001', body: { version: 1, text: 'SQLite' } }]);
    expect(q.log).toEqual(['create 1', 'answer ARC-Q0001', 'create 2', 'create 3']);
  });

  it('reports an answer that was refused and keeps the question open', async () => {
    const { q, box } = await review(server(), { drafts: [questionItem('Which store?')] });
    await userEvent.type(await box.findByRole('textbox', { name: 'Answer (optional)' }), 'SQLite');
    q.answerRefusals.set('ARC-Q0001', problem(409, 'version-conflict', 'changed'));
    await userEvent.click(box.getByRole('button', { name: 'Create 1 question' }));

    const made = within(await box.findByRole('region', { name: 'Created questions' }));
    expect(made.getByRole('link', { name: 'ARC-Q0001' })).toBeInTheDocument();
    expect(made.getByText('Open')).toBeInTheDocument();
    expect(
      made.getByText(/The answer was not saved and the question is still open/),
    ).toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
    expect(box.getByText('No questions left to create')).toBeInTheDocument();
    expect(screen.queryByText(/^Created 1 question/)).not.toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBeNull();

    await userEvent.click(box.getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('marks each draft as made at once, so a reload in the middle offers only the rest', async () => {
    const { q } = server();
    const view = renderApp(at(SPEC));
    const first = await find();
    await first.findByRole('heading', { name: 'Looking for open questions...' });
    q.run = questionDraftDto({ state: 'ready', path: SPEC, drafts: THREE });
    await first.findByRole('heading', { name: 'Review the questions' });
    // the second question is not answered until it is released
    let release: () => void = () => undefined;
    q.createHolds.set(
      1,
      new Promise<void>((resolve) => {
        release = resolve;
      }),
    );
    await userEvent.click(first.getByRole('button', { name: 'Create 3 questions' }));
    await waitFor(() => {
      expect(JSON.parse(window.localStorage.getItem(KEY) ?? 'null')).toMatchObject({ done: [0] });
    });
    expect(q.log).toEqual(['create 1', 'create 2']);
    view.unmount();

    renderApp(at(SPEC));
    const again = await dialog();
    await again.findByRole('heading', { name: 'Review the questions' });
    expect(tiles(again)).toHaveLength(2);
    expect(again.getByRole('textbox', { name: 'Title' })).toHaveValue('Who may sign in?');
    release();
  });

  it('does not make a draft that another tab of the run made meanwhile', async () => {
    const { q, box } = await review();
    expect(tiles(box)).toHaveLength(3);
    // the other tab made the second draft
    act(() => {
      keepQuestionRun(BOARD_ID, {
        runId: QUESTION_RUN_ID,
        path: SPEC,
        title: 'Login design',
        startedAt: 1,
      });
      markQuestionsDone(BOARD_ID, QUESTION_RUN_ID, [1]);
    });
    await waitFor(() => {
      expect(tiles(box)).toHaveLength(2);
    });
    expect(box.queryByText('Who may sign in?')).not.toBeInTheDocument();
    await userEvent.click(box.getByRole('button', { name: 'Create 2 questions' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(q.creates.map((one) => one.title)).toEqual(['Which store?', 'How long is a session?']);
  });

  it('skips a draft that is stored as made right before its request', async () => {
    const { q, box } = await review();
    let release: () => void = () => undefined;
    q.createHolds.set(
      0,
      new Promise<void>((resolve) => {
        release = resolve;
      }),
    );
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));
    await waitFor(() => {
      expect(q.log).toEqual(['create 1']);
    });
    // another tab made the second draft while the first request was out
    markQuestionsDone(BOARD_ID, QUESTION_RUN_ID, [1]);
    release();
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(q.creates.map((one) => one.title)).toEqual(['Which store?', 'How long is a session?']);
  });

  it('sums up the made questions and focuses them when nothing is left but a lost answer', async () => {
    const { q, box } = await review(server(), { drafts: THREE });
    await userEvent.type(box.getByRole('textbox', { name: 'Answer (optional)' }), 'SQLite');
    q.answerRefusals.set('ARC-Q0001', problem(409, 'version-conflict', 'changed'));
    // the region is there before it has anything to say, so the text set later is announced
    const summary = box.getByRole('status');
    expect(summary).toBeEmptyDOMElement();
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));

    await waitFor(() => {
      expect(summary).toHaveTextContent('3 created, 1 answer not saved');
    });
    expect(box.getByRole('status')).toBe(summary);
    expect(box.getByRole('region', { name: 'Created questions' })).toHaveFocus();
  });

  it('creates nothing when the tickets of the document cannot be read', async () => {
    const { api, q, box } = await review();
    api.set(`GET ${TICKETS}`, () => problem(500, 'internal', 'broken'));
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));
    expect(
      await box.findByText('Could not read the tickets of this document. Try again.'),
    ).toBeInTheDocument();
    expect(q.creates).toEqual([]);
    expect(tiles(box)).toHaveLength(3);
  });

  it('reads the tickets again for the request, so a ticket made meanwhile is linked', async () => {
    const { api, q, box } = await review();
    api.state.tickets.set(SPEC, {
      items: [docTicket(1, { heading: 'Goals' }), docTicket(7, { heading: 'Goals' })],
    });
    await userEvent.click(box.getByRole('button', { name: 'Create 3 questions' }));
    await waitFor(() => {
      expect(q.creates).toHaveLength(3);
    });
    expect(q.creates[0]?.tickets).toEqual(['ARC-0001', 'ARC-0007']);
  });
});

describe('Closing and resuming', () => {
  it('asks before the found questions are thrown away, and keeps editing on request', async () => {
    const { box } = await review();
    fireEvent.change(box.getByRole('textbox', { name: 'Title' }), { target: { value: 'Edited' } });
    await userEvent.click(box.getByRole('button', { name: 'Close' }));
    const prompt = within(
      await screen.findByRole('alertdialog', { name: 'Discard found questions' }),
    );
    expect(prompt.getByRole('button', { name: 'Keep editing' })).toHaveFocus();

    await userEvent.click(prompt.getByRole('button', { name: 'Keep editing' }));
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
    expect(box.getByRole('textbox', { name: 'Title' })).toHaveValue('Edited');
    expect(window.localStorage.getItem(KEY)).not.toBeNull();

    await userEvent.keyboard('{Escape}');
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Discard' }),
    );
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('asks also when nothing was edited, as long as questions are left', async () => {
    const { box } = await review();
    await userEvent.click(box.getByRole('button', { name: 'Close' }));
    expect(await screen.findByRole('alertdialog')).toBeInTheDocument();
    expect(screen.getByRole('dialog', { name: TITLE })).toBeInTheDocument();
  });

  it('resumes a kept run after a reload, with the review of its questions', async () => {
    const { q } = server();
    keep();
    q.run = questionDraftDto({ state: 'ready', path: SPEC, drafts: THREE });
    renderApp(at(SPEC));
    const box = await dialog();
    expect(await box.findByRole('heading', { name: 'Review the questions' })).toBeInTheDocument();
    expect(tiles(box)).toHaveLength(3);
    expect(q.startBodies).toEqual([]);
  });

  it('resumes a search that still runs, with the time since it was started', async () => {
    const { q } = server();
    keep({ startedAt: Date.now() - 65000 });
    q.run = questionDraftDto({ state: 'running', path: SPEC });
    renderApp(at(SPEC));
    const box = await dialog();
    await box.findByRole('heading', { name: 'Looking for open questions...' });
    expect(box.getByText(/Elapsed/).textContent).toMatch(/1m 0\ds/);
    expect(q.startBodies).toEqual([]);
  });

  it('does not offer again the drafts that were made before the reload', async () => {
    const { q } = server();
    keep({ done: [0, 2] });
    q.run = questionDraftDto({ state: 'ready', path: SPEC, drafts: THREE });
    renderApp(at(SPEC));
    const box = await dialog();
    await box.findByRole('heading', { name: 'Review the questions' });
    expect(tiles(box)).toHaveLength(1);
    expect(box.getByRole('textbox', { name: 'Title' })).toHaveValue('Who may sign in?');
  });

  it('says so, and starts nothing, when the kept run is gone', async () => {
    const { q } = server();
    keep();
    renderApp(at(SPEC));
    const box = await dialog();
    expect(
      await box.findByText('This search no longer exists. Search the document again.'),
    ).toBeInTheDocument();
    expect(q.startBodies).toEqual([]);
    await waitFor(() => {
      expect(window.localStorage.getItem(KEY)).toBeNull();
    });
  });
});

describe('The tools of the page', () => {
  it('asks before a search drops found questions nobody reviewed, with opening them as the safe choice', async () => {
    const { q } = server();
    renderApp(at(SPEC));
    await screen.findByRole('button', { name: 'Find open questions' });
    q.run = questionDraftDto({ state: 'ready', path: SPEC, drafts: THREE });
    act(() => {
      keepQuestionRun(BOARD_ID, {
        runId: QUESTION_RUN_ID,
        path: SPEC,
        title: 'Login design',
        startedAt: 1,
      });
    });
    await tools().findByText('The open questions of Login design are ready to review.');

    await userEvent.click(tools().getByRole('button', { name: 'Find open questions' }));
    const ask = within(await screen.findByRole('alertdialog'));
    expect(
      ask.getByText(
        'The open questions of Login design are not reviewed. Starting a new search drops them.',
      ),
    ).toBeInTheDocument();
    expect(ask.getByRole('button', { name: 'Open found questions' })).toHaveFocus();
    expect(q.startBodies).toEqual([]);

    await userEvent.click(ask.getByRole('button', { name: 'Open found questions' }));
    const box = await dialog();
    expect(await box.findByRole('heading', { name: 'Review the questions' })).toBeInTheDocument();
    expect(q.startBodies).toEqual([]);
    await userEvent.keyboard('{Escape}');
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Keep editing' }),
    );
    await userEvent.click(box.getByRole('button', { name: 'Close' }));
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', { name: 'Discard' }),
    );
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('starts a new search over found questions when the person says so', async () => {
    const { q } = server();
    renderApp(at(SPEC));
    await screen.findByRole('button', { name: 'Find open questions' });
    q.run = questionDraftDto({ state: 'ready', path: SPEC, drafts: THREE });
    act(() => {
      keepQuestionRun(BOARD_ID, {
        runId: QUESTION_RUN_ID,
        path: SPEC,
        title: 'Login design',
        startedAt: 1,
      });
    });
    await tools().findByText('The open questions of Login design are ready to review.');
    await userEvent.click(tools().getByRole('button', { name: 'Find open questions' }));
    await userEvent.click(
      within(await screen.findByRole('alertdialog')).getByRole('button', {
        name: 'Start a new search',
      }),
    );
    await dialog();
    await waitFor(() => {
      expect(q.startBodies).toEqual([{ path: SPEC }]);
    });
  });

  it('opens the found questions from the tools', async () => {
    const { q } = server();
    renderApp(at(SPEC));
    await screen.findByRole('button', { name: 'Find open questions' });
    expect(tools().queryByRole('button', { name: 'Open found questions' })).not.toBeInTheDocument();

    q.run = questionDraftDto({ state: 'ready', path: SPEC, drafts: THREE });
    act(() => {
      keepQuestionRun(BOARD_ID, {
        runId: QUESTION_RUN_ID,
        path: SPEC,
        title: 'Login design',
        startedAt: 1,
      });
    });
    await userEvent.click(await tools().findByRole('button', { name: 'Open found questions' }));
    const box = await dialog();
    expect(await box.findByRole('heading', { name: 'Review the questions' })).toBeInTheDocument();
  });

  it('does not search a document that is too large', async () => {
    const api = docsServer({
      items: [doc(SPEC, { title: 'Login design', tooLarge: true })],
    });
    questionDraftServer(api);
    renderApp(at(SPEC));
    expect(await screen.findByRole('button', { name: 'Find open questions' })).toBeDisabled();
  });
});
