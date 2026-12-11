import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, LIST, doc, docsServer, file, sectionsOf } from '../../../test/docsServer';
import { json, problem } from '../../../test/fakeApi';
import { renderApp } from '../../../test/renderApp';
import { RUN_ID, reviseServer } from '../../../test/reviseServer';
import { INSTRUCTION_MAX } from './messages';
import { REVISION_STORAGE_PREFIX, STORED_MAX, type StoredRevision } from './reviseStore';

// the answer of the daemon is asked for again quickly, so a test need not wait seconds
vi.mock('./poll', () => ({ REVISE_POLL_MS: 20 }));

// the document view loads lazily; a cold load must not eat the first test's wait
beforeAll(async () => {
  await Promise.all([import('../DocMarkdown'), import('../../markdown/MarkdownEditor')]);
});

const SPEC = 'docs/superpowers/specs/2026-12-01-login-design.md';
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
const GOALS = '## Goals\n\nSign in.\n\n### Details\n\nMore.\n';
const SECTION = `${LIST}/section`;
const HASH = 'a'.repeat(64);
const KEY = `${REVISION_STORAGE_PREFIX}${BOARD_ID}`;
const TITLE = 'Change with Claude';
const ASKED = 'Claude is still working. Stop it, or let it keep running?';

interface Put {
  path: string;
  startLine: number;
  endLine: number;
  content: string;
  expectedHash: string;
}

// A daemon that replaces lines like the real one, and refuses a hash that is not the document's.
function setup({ strict = true } = {}) {
  const docs = docsServer({
    items: [doc(SPEC, { title: 'Login design' }), doc('GLOSSARY.md', { title: 'Glossary' })],
    files: new Map([
      [SPEC, file(SPEC, TEXT, { title: 'Login design', hash: HASH })],
      ['GLOSSARY.md', file('GLOSSARY.md', '# Glossary\n\n## Terms\n\nWords.\n')],
    ]),
  });
  const puts: Put[] = [];
  docs.set(`PUT ${SECTION}`, async (request) => {
    const body = (await request.json()) as Put;
    puts.push(body);
    const current = docs.state.files.get(body.path);
    if (current === undefined) return problem(404, 'doc-not-found', 'not a document');
    if (strict && body.expectedHash !== current.hash) {
      return problem(409, 'doc-changed', 'changed');
    }
    const lines = current.content.split('\n');
    lines.splice(
      body.startLine - 1,
      body.endLine - body.startLine + 1,
      ...body.content.split('\n'),
    );
    const content = lines.join('\n');
    const next = {
      ...current,
      content,
      sections: sectionsOf(content),
      hash: 'd'.repeat(64),
      modifiedAt: current.modifiedAt + 1,
    };
    docs.state.files.set(body.path, next);
    docs.state.items = docs.state.items.map((item) =>
      item.path === body.path ? { ...item, modifiedAt: next.modifiedAt } : item,
    );
    return json(200, next);
  });
  return { docs, puts, run: reviseServer(docs) };
}

type Setup = ReturnType<typeof setup>;

// Somebody else changed the document, so it has a new hash.
function change(docs: Setup['docs'], content: string, hash = 'b'.repeat(64)) {
  docs.state.files.set(SPEC, file(SPEC, content, { title: 'Login design', hash }));
  docs.state.items = [
    doc(SPEC, { title: 'Login design', modifiedAt: 2000 }),
    ...docs.state.items.slice(1),
  ];
}

const at = (path: string) => `/docs?path=${encodeURIComponent(path)}`;
const dialog = () => screen.getByRole('dialog', { name: TITLE });
const instructionField = () =>
  screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Instruction' });
const proposalField = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Proposal' });
const waiting = () => screen.findByRole('heading', { name: 'Claude is rewriting these lines...' });
const reviewing = () => screen.findByRole('heading', { name: 'Review the proposal' });
const diffText = () => screen.getByRole('region', { name: 'Changes' }).textContent;

async function openFromHeading(name = 'Goals') {
  await userEvent.click(await screen.findByRole('button', { name: `Change with Claude: ${name}` }));
  await screen.findByRole('dialog', { name: TITLE });
  return dialog();
}

// A selection of the text of one rendered element, as a person makes it with the mouse.
function select(element: HTMLElement) {
  const range = document.createRange();
  range.selectNodeContents(element);
  const selection = window.getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
  fireEvent.mouseUp(screen.getByRole('article'));
}

async function start(instruction = 'Make it shorter') {
  fireEvent.change(instructionField(), { target: { value: instruction } });
  await userEvent.click(screen.getByRole('button', { name: 'Start' }));
}

async function toReview(setupped: Setup, proposal = '## Goals\n\nSign in fast.\n') {
  renderApp(at(SPEC));
  await openFromHeading();
  await start();
  await waiting();
  setupped.run.ready(proposal);
  await reviewing();
}

function record(changes: Partial<StoredRevision> = {}): StoredRevision {
  return {
    runId: RUN_ID,
    path: SPEC,
    startLine: 5,
    endLine: 12,
    hash: HASH,
    original: GOALS,
    instruction: 'Make it shorter',
    startedAt: Date.now(),
    ...changes,
  };
}

function runOf(state: 'running' | 'ready', proposal: string | null = null) {
  return { runId: RUN_ID, boardId: BOARD_ID, state, proposal, failure: null };
}

function stubClipboard() {
  const writeText = vi.fn(() => Promise.resolve());
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
  return writeText;
}

describe('where the dialog opens from', () => {
  it('has a button on h2 and h3 headings of an editable document and opens on the section', async () => {
    setup();
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    const names = (await screen.findAllByRole('button', { name: /^Change with Claude/ })).map(
      (button) => button.getAttribute('aria-label'),
    );
    expect(names).toEqual([
      'Change with Claude: Goals',
      'Change with Claude: Details',
      'Change with Claude: Risks',
    ]);
    const opened = await openFromHeading('Goals');
    expect(within(opened).getByText(/lines 5 to 12/)).toBeInTheDocument();
    expect(within(opened).getByLabelText('Lines to change').textContent).toBe(GOALS);
    expect(instructionField()).toHaveFocus();
  });

  it('is offered for a selected passage and opens on the block around it', async () => {
    setup();
    renderApp(at(SPEC));
    select(await screen.findByText('More.'));
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    await userEvent.click(within(toolbar).getByRole('button', { name: 'Change with Claude' }));
    const opened = await screen.findByRole('dialog', { name: TITLE });
    expect(within(opened).getByText(/lines 11 to 11/)).toBeInTheDocument();
    expect(screen.queryByRole('toolbar', { name: 'Selection' })).not.toBeInTheDocument();
  });

  it('is not offered for a read-only document', async () => {
    setup();
    renderApp(at('GLOSSARY.md'));
    select(await screen.findByText('Words.'));
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    expect(
      within(toolbar).queryByRole('button', { name: 'Change with Claude' }),
    ).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Change with Claude/ })).not.toBeInTheDocument();
  });
});

describe('the instruction', () => {
  it('sends the path, the lines, the trimmed instruction and the hash, and keeps the answer', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    expect(screen.getByRole('button', { name: 'Start' })).toBeDisabled();
    await start('  Make it shorter  ');
    await waiting();
    expect(run.state.starts).toEqual([
      {
        path: SPEC,
        startLine: 5,
        endLine: 12,
        instruction: 'Make it shorter',
        expectedHash: HASH,
      },
    ]);
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? 'null')).toMatchObject({
      runId: RUN_ID,
      path: SPEC,
      startLine: 5,
      endLine: 12,
      hash: HASH,
      original: GOALS,
      instruction: 'Make it shorter',
    });
  });

  it('counts the characters and refuses more than the limit', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    const max = String(INSTRUCTION_MAX);
    fireEvent.change(instructionField(), {
      target: { value: `  ${'x'.repeat(INSTRUCTION_MAX)} ` },
    });
    expect(screen.getByText(`${max} / ${max}`)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Start' })).toBeEnabled();
    fireEvent.change(instructionField(), { target: { value: 'x'.repeat(INSTRUCTION_MAX + 1) } });
    expect(screen.getByText(`${String(INSTRUCTION_MAX + 1)} / ${max}`)).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Start' })).toBeDisabled();
    fireEvent.change(instructionField(), { target: { value: '   ' } });
    expect(screen.getByRole('button', { name: 'Start' })).toBeDisabled();
    expect(run.state.starts).toHaveLength(0);
  });

  it('shows the field refusal at the field and the other refusals in the dialog', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    run.state.refusals.set(
      'start',
      problem(422, 'doc-revision-invalid', 'bad', [
        { field: 'instruction', message: 'Say what to change.' },
      ]),
    );
    await start();
    const message = await screen.findByText('Say what to change.');
    expect(instructionField().getAttribute('aria-describedby')).toContain(message.id);
    expect(instructionField()).toHaveAttribute('aria-invalid', 'true');
    run.state.refusals.set('start', problem(403, 'decision-needs-person', 'ignored'));
    await userEvent.click(screen.getByRole('button', { name: 'Start' }));
    expect(await screen.findByText('Only a person can do this, not an agent.')).toBeInTheDocument();
    run.state.refusals.set(
      'start',
      problem(422, 'doc-range-invalid', 'The range is past the end.'),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Start' }));
    expect(await screen.findByText('The range is past the end.')).toBeInTheDocument();
    expect(instructionField().value).toBe('Make it shorter');
  });

  it('asks before throwing a typed instruction away', async () => {
    setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    await openFromHeading();
    fireEvent.change(instructionField(), { target: { value: 'typed' } });
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(await screen.findByText('Discard the input?')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
    expect(instructionField().value).toBe('typed');
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Discard' }));
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
  });
});

describe('waiting', () => {
  it('says how long it can take, follows the run until it is ready and shows the review', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await start();
    await waiting();
    expect(within(dialog()).getByText(/This can take up to 5 minutes\./)).toBeInTheDocument();
    expect(
      within(dialog()).getByText(/Reloading the page brings the window back here\./),
    ).toBeInTheDocument();
    expect(dialog().querySelector('time')).not.toBeNull();
    await waitFor(() => {
      expect(run.state.reads).toBeGreaterThan(1);
    });
    run.ready('## Goals\n\nSign in fast.\n');
    await reviewing();
    expect(proposalField().value).toBe('## Goals\n\nSign in fast.\n');
    expect(
      screen.queryByRole('heading', { name: 'Claude is rewriting these lines...' }),
    ).not.toBeInTheDocument();
  });

  it('cancels with a DELETE, forgets the run and goes back to the kept instruction', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await start();
    await waiting();
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => {
      expect(instructionField().value).toBe('Make it shorter');
    });
    expect(run.state.cancels).toBe(1);
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('shows the result of a run that ended before it was cancelled', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await start();
    await waiting();
    run.state.refusals.set('cancel', problem(409, 'run-finished', 'the run has ended'));
    run.ready('## Goals\n\nDone.\n');
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await reviewing();
    expect(proposalField().value).toBe('## Goals\n\nDone.\n');
    expect(window.localStorage.getItem(KEY)).not.toBeNull();
  });

  it('asks whether to stop the run or keep it running, and keeps it', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await start();
    await waiting();
    await userEvent.keyboard('{Escape}');
    const question = await screen.findByRole('group', { name: ASKED });
    expect(within(question).getByRole('button', { name: 'Keep it running' })).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('group', { name: ASKED })).not.toBeInTheDocument();
    expect(dialog()).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Keep it running' }));
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    expect(run.state.cancels).toBe(0);
    expect(window.localStorage.getItem(KEY)).not.toBeNull();
    expect(screen.getByRole('button', { name: 'Change with Claude: Goals' })).toHaveFocus();
  });

  it('stops the run when the person closes the window and says so', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await start();
    await waiting();
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Stop the run' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    });
    expect(run.state.cancels).toBe(1);
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('shows a refusal to cancel and stays', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await start();
    await waiting();
    run.state.refusals.set('cancel', problem(403, 'decision-needs-person', 'no'));
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(await screen.findByText('Only a person can do this, not an agent.')).toBeInTheDocument();
    expect(
      screen.getByRole('heading', { name: 'Claude is rewriting these lines...' }),
    ).toBeInTheDocument();
  });

  it('offers the running revision when the board has one that this browser kept', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading('Details');
    run.state.refusals.set('start', problem(409, 'doc-revision-running', 'running'));
    window.localStorage.setItem(KEY, JSON.stringify(record({ startLine: 9, endLine: 12 })));
    run.state.run = runOf('running');
    await start();
    expect(
      await screen.findByText('A revision is already running for this board.'),
    ).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Open the running revision' }));
    await waiting();
    expect(within(dialog()).getByText(/lines 9 to 12/)).toBeInTheDocument();
  });

  it('says that a reload will not bring a revision back when it is too large to keep', async () => {
    const setupped = setup();
    const big = `## Goals\n\n${'x'.repeat(STORED_MAX)}\n\n## Risks\n\nNone.\n`;
    change(setupped.docs, big, HASH);
    renderApp(at(SPEC));
    await openFromHeading();
    await start();
    await waiting();
    expect(window.localStorage.getItem(KEY)).toBeNull();
    expect(within(dialog()).getByText(/too large to come back after a reload/)).toBeInTheDocument();
    expect(within(dialog()).queryByText(/Reloading the page brings/)).not.toBeInTheDocument();
    expect(setupped.run.state.starts).toHaveLength(1);
  });

  it('only says that a revision runs when this browser knows none', async () => {
    const { run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    run.state.refusals.set('start', problem(409, 'doc-revision-running', 'running'));
    await start();
    expect(
      await screen.findByText('A revision is already running for this board.'),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole('button', { name: 'Open the running revision' }),
    ).not.toBeInTheDocument();
  });
});

describe('a run that failed', () => {
  it('shows the message and goes back to the kept instruction on Try again', async () => {
    const setupped = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await start('Rewrite it');
    await waiting();
    setupped.run.fail('Claude gave an empty answer.');
    expect(await screen.findByText('Claude gave an empty answer.')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
    expect(instructionField().value).toBe('Rewrite it');
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });
});

describe('the review', () => {
  it('shows the lines removed and added, and the diff follows the edited proposal', async () => {
    const setupped = setup();
    await toReview(setupped, '## Goals\n\nSign in fast.\n\n### Details\n\nMore.\n');
    expect(diffText()).toContain('- Sign in.\n');
    expect(diffText()).toContain('+ Sign in fast.\n');
    fireEvent.change(proposalField(), {
      target: { value: '## Goals\n\nSign in twice.\n\n### Details\n\nMore.\n' },
    });
    expect(diffText()).toContain('+ Sign in twice.\n');
    expect(diffText()).not.toContain('Sign in fast.');
    fireEvent.change(proposalField(), { target: { value: GOALS } });
    expect(screen.getByText('The proposal changes nothing.')).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Apply' })).toBeDisabled();
  });

  it('sends the lines and the hash of the start answer with the edited text, then closes and shows it', async () => {
    const setupped = setup({ strict: false });
    setupped.run.state.answer = {
      hash: 'c'.repeat(64),
      startLine: 5,
      endLine: 12,
      original: 'Old text.',
    };
    await toReview(setupped);
    expect(diffText()).toContain('- Old text.\n');
    fireEvent.change(proposalField(), { target: { value: '## Goals\n\nSign in at once.\n' } });
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    });
    expect(setupped.puts).toEqual([
      {
        path: SPEC,
        startLine: 5,
        endLine: 12,
        content: '## Goals\n\nSign in at once.\n',
        expectedHash: 'c'.repeat(64),
      },
    ]);
    expect(await screen.findByText('Sign in at once.')).toBeInTheDocument();
    expect(screen.queryByText('More.')).not.toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('keeps the blank lines at the end of the lines it replaces, which the answer lacks', async () => {
    const setupped = setup();
    const answer = '## Goals\n\nSign in fast.\n\n### Details\n\nMore.';
    await toReview(setupped, answer);
    expect(proposalField().value).toBe(`${answer}\n`);
    expect(diffText()).not.toContain('- More.');
    expect(diffText()).toContain('+ Sign in fast.\n');
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await waitFor(() => {
      expect(setupped.puts).toHaveLength(1);
    });
    expect(setupped.puts[0]?.content).toBe(`${answer}\n`);
  });

  it('re-adds only the newlines of the lines, not the spaces their last line ends on', async () => {
    const setupped = setup();
    change(setupped.docs, '## Goals\n\nSign in.  \n\n## Risks\n\nNone.\n', HASH);
    const answer = '## Goals\n\nSign in fast.';
    await toReview(setupped, answer);
    expect(setupped.run.state.starts[0]).toMatchObject({ startLine: 1, endLine: 4 });
    expect(proposalField().value).toBe(`${answer}\n`);
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await waitFor(() => {
      expect(setupped.puts).toHaveLength(1);
    });
    expect(setupped.puts[0]?.content).toBe(`${answer}\n`);
  });

  it('applies the proposal as Claude wrote it with the hash of the read', async () => {
    const setupped = setup();
    await toReview(setupped);
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await waitFor(() => {
      expect(setupped.puts).toHaveLength(1);
    });
    expect(setupped.puts[0]).toMatchObject({
      content: '## Goals\n\nSign in fast.\n',
      expectedHash: HASH,
    });
  });

  it('shows the detail of a refusal and keeps the proposal', async () => {
    const setupped = setup();
    await toReview(setupped);
    setupped.docs.set(`PUT ${SECTION}`, () => problem(403, 'decision-needs-person', 'nope'));
    fireEvent.change(proposalField(), { target: { value: 'mine' } });
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    expect(await screen.findByText('Only a person can do this, not an agent.')).toBeInTheDocument();
    setupped.docs.set(`PUT ${SECTION}`, () =>
      problem(422, 'doc-range-invalid', 'The range is past the end.'),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    expect(await screen.findByText('The range is past the end.')).toBeInTheDocument();
    expect(proposalField().value).toBe('mine');
  });

  it('forgets the run when a finished review is closed, and asks first when the text was edited', async () => {
    const setupped = setup();
    await toReview(setupped);
    fireEvent.change(proposalField(), { target: { value: 'mine' } });
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(await screen.findByText('Discard the input?')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
    expect(proposalField().value).toBe('mine');
    expect(window.localStorage.getItem(KEY)).not.toBeNull();
    fireEvent.change(proposalField(), { target: { value: '## Goals\n\nSign in fast.\n' } });
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('asks again on the kept instruction and forgets the run', async () => {
    const setupped = setup();
    await toReview(setupped);
    await userEvent.click(screen.getByRole('button', { name: 'Ask again' }));
    expect(instructionField().value).toBe('Make it shorter');
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });
});

describe('a document that changed meanwhile', () => {
  const MOVED = `New line.\nAnother.\n${TEXT}`;

  it('keeps the proposal, says so and offers Copy text and Reload document', async () => {
    const setupped = setup();
    const writeText = stubClipboard();
    await toReview(setupped);
    change(setupped.docs, TEXT.replace('None.', 'Some.'));
    fireEvent.change(proposalField(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    const choice = await screen.findByRole('alertdialog', { name: 'Save conflict' });
    expect(within(choice).getByText('The document changed meanwhile.')).toBeInTheDocument();
    expect(proposalField().value).toBe('my text');
    expect(within(choice).getByRole('button', { name: 'Reload document' })).toHaveFocus();
    expect(screen.getByRole('button', { name: 'Apply' })).toBeDisabled();
    await userEvent.click(within(choice).getByRole('button', { name: 'Copy text' }));
    expect(writeText).toHaveBeenCalledWith('my text');
    expect(await screen.findByText('Text copied.')).toBeInTheDocument();
  });

  it('reloads, aims the proposal at the same lines in the new text and applies at the new hash', async () => {
    const setupped = setup();
    await toReview(setupped);
    change(setupped.docs, MOVED);
    fireEvent.change(proposalField(), { target: { value: '## Goals\n\nNew.\n' } });
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reload document' }));
    expect(await screen.findByText(/These are now lines 7 to 14\./)).toBeInTheDocument();
    expect(screen.queryByRole('alertdialog', { name: 'Save conflict' })).not.toBeInTheDocument();
    expect(proposalField().value).toBe('## Goals\n\nNew.\n');
    expect(dialog().querySelector('.revise-where')).toHaveTextContent(/lines 7 to 14/);
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await waitFor(() => {
      expect(setupped.puts).toHaveLength(2);
    });
    expect(setupped.puts[1]).toMatchObject({
      startLine: 7,
      endLine: 14,
      expectedHash: 'b'.repeat(64),
    });
  });

  it('keeps the new lines and hash for a reload of the page', async () => {
    const setupped = setup();
    await toReview(setupped);
    change(setupped.docs, MOVED);
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reload document' }));
    await screen.findByText(/These are now lines 7 to 14\./);
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? '{}')).toMatchObject({
      startLine: 7,
      endLine: 14,
      hash: 'b'.repeat(64),
    });
  });

  it('keeps the proposal for copying when its lines are gone from the new text', async () => {
    const setupped = setup();
    await toReview(setupped);
    change(setupped.docs, TEXT.replace('Sign in.', 'Sign in or up.'));
    fireEvent.change(proposalField(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reload document' }));
    expect(
      await screen.findByText(
        'Those lines are not in the new text any more. Copy the text before closing.',
      ),
    ).toBeInTheDocument();
    expect(proposalField().value).toBe('my text');
    expect(screen.getByRole('button', { name: 'Apply' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Copy text' })).toBeInTheDocument();
  });

  it('keeps the proposal and does not re-aim when its lines are in the new text twice', async () => {
    const setupped = setup();
    await toReview(setupped);
    change(setupped.docs, `${TEXT}${GOALS}`);
    fireEvent.change(proposalField(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reload document' }));
    expect(
      await screen.findByText('These lines are in the document more than once; select them again.'),
    ).toBeInTheDocument();
    expect(screen.queryByText(/These are now lines/)).not.toBeInTheDocument();
    expect(proposalField().value).toBe('my text');
    expect(screen.getByRole('button', { name: 'Apply' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Copy text' })).toBeInTheDocument();
    expect(JSON.parse(window.localStorage.getItem(KEY) ?? '{}')).toMatchObject({
      startLine: 5,
      endLine: 12,
      hash: HASH,
    });
  });

  it('shows the detail when the document cannot be reloaded', async () => {
    const setupped = setup();
    await toReview(setupped);
    change(setupped.docs, MOVED);
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await screen.findByRole('alertdialog', { name: 'Save conflict' });
    setupped.docs.set(`GET ${LIST}/file`, () =>
      problem(404, 'doc-not-found', 'The file was removed.'),
    );
    await userEvent.click(screen.getByRole('button', { name: 'Reload document' }));
    expect(await screen.findByText('The file was removed.')).toBeInTheDocument();
  });

  it('answers a stale hash at the start with the same choice and keeps the instruction', async () => {
    const { docs, run } = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    run.state.refusals.set('start', problem(409, 'doc-changed', 'changed'));
    change(docs, MOVED);
    await start();
    const choice = await screen.findByRole('alertdialog', { name: 'Save conflict' });
    expect(within(choice).queryByRole('button', { name: 'Copy text' })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Start' })).toBeDisabled();
    await userEvent.click(within(choice).getByRole('button', { name: 'Reload document' }));
    await screen.findByText(/These are now lines 7 to 14\./);
    expect(instructionField().value).toBe('Make it shorter');
    await userEvent.click(screen.getByRole('button', { name: 'Start' }));
    await waiting();
    expect(run.state.starts[1]).toMatchObject({
      startLine: 7,
      endLine: 14,
      expectedHash: 'b'.repeat(64),
    });
  });
});

describe('a revision that the browser kept', () => {
  it('resumes after a remount with the hash, lines and original of the start answer', async () => {
    const setupped = setup({ strict: false });
    window.localStorage.setItem(
      KEY,
      JSON.stringify(record({ hash: 'e'.repeat(64), startLine: 5, endLine: 12 })),
    );
    setupped.run.state.run = runOf('ready', '## Goals\n\nSign in fast.\n');
    renderApp(at(SPEC));
    await reviewing();
    expect(within(dialog()).getByText(/lines 5 to 12/)).toBeInTheDocument();
    expect(diffText()).toContain('- Sign in.\n');
    await userEvent.click(screen.getByRole('button', { name: 'Apply' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    });
    expect(setupped.puts).toEqual([
      {
        path: SPEC,
        startLine: 5,
        endLine: 12,
        content: '## Goals\n\nSign in fast.\n',
        expectedHash: 'e'.repeat(64),
      },
    ]);
    expect(window.localStorage.getItem(KEY)).toBeNull();
  });

  it('resumes a running revision with the time it was started', async () => {
    const setupped = setup();
    window.localStorage.setItem(KEY, JSON.stringify(record({ startedAt: Date.now() - 125_000 })));
    setupped.run.state.run = runOf('running');
    renderApp(at(SPEC));
    await waiting();
    expect(dialog().querySelector('time')?.textContent).toMatch(/^2m 0\ds$/);
  });

  it('forgets a run the daemon does not know and shows the instruction step', async () => {
    setup();
    window.localStorage.setItem(KEY, JSON.stringify(record()));
    renderApp(at(SPEC));
    expect(await screen.findByRole('textbox', { name: 'Instruction' })).toHaveValue(
      'Make it shorter',
    );
    await waitFor(() => {
      expect(window.localStorage.getItem(KEY)).toBeNull();
    });
  });

  it('comes back with a button once the window was closed while it runs', async () => {
    const setupped = setup();
    setupped.run.state.run = runOf('running');
    window.localStorage.setItem(KEY, JSON.stringify(record()));
    renderApp(at(SPEC));
    await waiting();
    await userEvent.keyboard('{Escape}');
    await userEvent.click(await screen.findByRole('button', { name: 'Keep it running' }));
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Open revision' }));
    await waiting();
    expect(screen.queryByRole('button', { name: 'Open revision' })).not.toBeInTheDocument();
  });

  it('keeps the revision of another board out of this one', async () => {
    setup();
    window.localStorage.setItem(`${REVISION_STORAGE_PREFIX}other-board`, JSON.stringify(record()));
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    expect(screen.queryByRole('dialog', { name: TITLE })).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: 'Open revision' })).not.toBeInTheDocument();
  });
});

describe('the keyboard', () => {
  it('keeps the focus in the dialog and gives it back to the document when it closes', async () => {
    setup();
    renderApp(at(SPEC));
    await openFromHeading();
    const buttons = within(dialog()).getAllByRole('button');
    expect(buttons.map((button) => button.textContent)).toEqual(['Start', 'Cancel']);
    fireEvent.change(instructionField(), { target: { value: 'x' } });
    const last = screen.getByRole('button', { name: 'Cancel' });
    last.focus();
    await userEvent.tab();
    expect(within(dialog()).getByLabelText('Lines to change')).toHaveFocus();
    await userEvent.tab({ shift: true });
    expect(last).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    await userEvent.click(await screen.findByRole('button', { name: 'Discard' }));
    expect(screen.getByRole('button', { name: 'Change with Claude: Goals' })).toHaveFocus();
  });

  it('leaves the focus on the document when the popover that opened the dialog is gone', async () => {
    setup();
    renderApp(at(SPEC));
    select(await screen.findByText('More.'));
    await userEvent.click(await screen.findByRole('button', { name: 'Change with Claude' }));
    await screen.findByRole('dialog', { name: TITLE });
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await waitFor(() => {
      expect(screen.getByRole('article')).toHaveFocus();
    });
  });

  it('moves the focus to the heading of each step', async () => {
    const setupped = setup();
    renderApp(at(SPEC));
    await openFromHeading();
    await start();
    expect(await waiting()).toHaveFocus();
    await act(async () => {
      setupped.run.ready('## Goals\n\nSign in fast.\n');
      await Promise.resolve();
    });
    expect(await reviewing()).toHaveFocus();
  });
});
