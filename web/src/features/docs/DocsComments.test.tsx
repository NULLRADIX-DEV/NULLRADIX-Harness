import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest';
import { LIST, doc, docsServer, file } from '../../test/docsServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import type { DocComment } from './comments/queries';
import { docKeys } from './queries';

// the document view loads lazily; a cold load must not eat the first test's wait
beforeAll(async () => {
  await import('./DocMarkdown');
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
const BASE = `${LIST}/comments`;
const at = (path: string) => `/docs?path=${encodeURIComponent(path)}`;

function comment(overrides: Partial<DocComment> = {}): DocComment {
  return {
    id: 'K-00000001',
    path: SPEC,
    status: 'open',
    text: 'Why this way?',
    quote: 'Sign in.',
    heading: 'Goals',
    startLine: 7,
    endLine: 7,
    author: 'Ben',
    createdAt: 1_700_000_000_000,
    version: 1,
    ...overrides,
  };
}

const FIRST = comment();
const SECOND = comment({
  id: 'K-00000002',
  text: 'Add an example.',
  quote: 'More.',
  heading: 'Details',
  startLine: 11,
  endLine: 11,
});
const DONE = comment({
  id: 'K-00000003',
  status: 'resolved',
  text: 'Too short.',
  quote: 'None.',
  heading: 'Risks',
  startLine: 15,
  endLine: 15,
  resolution: 'Added a line.',
  resolvedAt: 1_700_000_100_000,
  resolvedBy: 'Claude',
  version: 3,
});

interface Sent {
  path: string;
  text: string;
  quote: string;
  heading?: string;
  startLine?: number;
  endLine?: number;
}

// A daemon that keeps comments like the real one: versions, status and the answer.
function server(initial: DocComment[] = [FIRST, SECOND, DONE]) {
  const api = docsServer({
    items: [doc(SPEC, { title: 'Login design' }), doc('GLOSSARY.md', { title: 'Glossary' })],
    files: new Map([
      [SPEC, file(SPEC, TEXT, { title: 'Login design' })],
      ['GLOSSARY.md', file('GLOSSARY.md', '# Glossary\n\n## Terms\n\nWords.\n')],
    ]),
  });
  const state = { comments: [...initial], next: 100 };

  function change(id: string, version: number, update: (found: DocComment) => DocComment) {
    const found = state.comments.find((candidate) => candidate.id === id);
    if (found === undefined) return problem(404, 'doc-comment-not-found', 'no such comment');
    if (found.version !== version) return problem(409, 'version-conflict', 'changed');
    const next = { ...update(found), version: found.version + 1 };
    state.comments = state.comments.map((candidate) => (candidate.id === id ? next : candidate));
    return json(200, next);
  }

  function mount(id: string) {
    const route = `${BASE}/${id}`;
    api.set(`PATCH ${route}`, async (request) => {
      const body = (await request.json()) as { version: number; text: string };
      return change(id, body.version, (found) => ({ ...found, text: body.text }));
    });
    api.set(`POST ${route}/resolve`, async (request) => {
      const body = (await request.json()) as { version: number; resolution?: string | null };
      return change(id, body.version, (found) => ({
        ...found,
        status: 'resolved',
        resolvedBy: 'Ben',
        resolvedAt: 1_700_000_200_000,
        ...(body.resolution == null ? {} : { resolution: body.resolution }),
      }));
    });
    api.set(`POST ${route}/reopen`, async (request) => {
      const body = (await request.json()) as { version: number };
      return change(id, body.version, (found) => {
        const next: DocComment = { ...found, status: 'open' };
        delete next.resolution;
        delete next.resolvedAt;
        delete next.resolvedBy;
        return next;
      });
    });
    api.set(`DELETE ${route}`, (request) => {
      const version = Number(new URL(request.url).searchParams.get('version'));
      const found = state.comments.find((candidate) => candidate.id === id);
      if (found?.version !== version) return problem(409, 'version-conflict', 'changed');
      state.comments = state.comments.filter((candidate) => candidate.id !== id);
      return new Response(null, { status: 204 });
    });
  }

  for (const found of state.comments) mount(found.id);
  api.set(`GET ${BASE}`, (request) => {
    const path = new URL(request.url).searchParams.get('path');
    return json(200, {
      items: state.comments.filter((found) => found.path === path),
      truncated: false,
      unreadable: [],
    });
  });
  api.set(`POST ${BASE}`, async (request) => {
    const body = (await request.json()) as Sent;
    state.next += 1;
    const made = comment({
      ...body,
      id: `K-${String(state.next).padStart(8, '0')}`,
      heading: body.heading ?? null,
      startLine: body.startLine ?? null,
      endLine: body.endLine ?? null,
      version: 1,
    });
    state.comments = [...state.comments, made];
    mount(made.id);
    return json(201, made);
  });
  return { ...api, state };
}

type Server = ReturnType<typeof server>;

const bodies = (api: Server, route: string) =>
  Promise.all(api.requests(route).map((request) => request.json() as Promise<unknown>));

// A selection of the text of one rendered element, as a person makes it with the mouse.
function select(element: HTMLElement) {
  const range = document.createRange();
  range.selectNodeContents(element);
  const selection = window.getSelection();
  selection?.removeAllRanges();
  selection?.addRange(range);
  fireEvent.mouseUp(screen.getByRole('article'));
}

async function startComment(text: string) {
  select(await screen.findByText(text, { selector: '.md p' }));
  await userEvent.click(
    within(await screen.findByRole('toolbar', { name: 'Selection' })).getByRole('button', {
      name: 'Comment',
    }),
  );
  return screen.findByRole('form', { name: 'New comment' });
}

const panel = () => screen.getByRole('region', { name: 'Comments' });
const findPanel = () => screen.findByRole('region', { name: 'Comments' });
const row = async (text: string) => {
  const item = (await within(await findPanel()).findByText(text)).closest('li');
  if (item === null) throw new Error(`no comment row for ${text}`);
  return item;
};
const field = (name: string) => screen.getByRole<HTMLTextAreaElement>('textbox', { name });

const scroll = vi.fn();

beforeEach(() => {
  scroll.mockClear();
  Element.prototype.scrollIntoView = scroll;
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe('the comment popover', () => {
  it('offers Comment on a read-only document, and no Edit', async () => {
    server();
    renderApp(at('GLOSSARY.md'));
    select(await screen.findByText('Words.'));
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    expect(within(toolbar).getByRole('button', { name: 'Comment' })).toBeInTheDocument();
    expect(within(toolbar).queryByRole('button', { name: 'Edit' })).not.toBeInTheDocument();
  });

  it('offers Comment next to Edit on an editable one', async () => {
    server();
    renderApp(at(SPEC));
    select(await screen.findByText('Sign in.', { selector: '.md p' }));
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    expect(within(toolbar).getByRole('button', { name: 'Edit' })).toBeInTheDocument();
    expect(within(toolbar).getByRole('button', { name: 'Comment' })).toBeInTheDocument();
  });
});

describe('writing a comment', () => {
  it('sends the quote, the heading and the lines of the selection', async () => {
    const api = server([]);
    renderApp(at(SPEC));
    const form = await startComment('Sign in.');
    expect(within(form).getByText('Sign in.')).toBeInTheDocument();
    expect(field('Comment on this passage')).toHaveFocus();
    fireEvent.change(field('Comment on this passage'), { target: { value: 'Say how.' } });
    await userEvent.click(within(form).getByRole('button', { name: 'Add comment' }));
    await waitFor(() => {
      expect(api.requests(`POST ${BASE}`)).toHaveLength(1);
    });
    expect(await bodies(api, `POST ${BASE}`)).toEqual([
      {
        path: SPEC,
        text: 'Say how.',
        quote: 'Sign in.',
        heading: 'Goals',
        startLine: 7,
        endLine: 7,
      },
    ]);
    expect(await within(await findPanel()).findByText('Say how.')).toBeInTheDocument();
    expect(screen.queryByRole('form', { name: 'New comment' })).not.toBeInTheDocument();
  });

  it('takes the heading above the selection, also the title of the document', async () => {
    const api = server([]);
    renderApp(at(SPEC));
    const form = await startComment('Intro text.');
    fireEvent.change(field('Comment on this passage'), { target: { value: 'Shorter.' } });
    await userEvent.click(within(form).getByRole('button', { name: 'Add comment' }));
    await waitFor(() => {
      expect(api.requests(`POST ${BASE}`)).toHaveLength(1);
    });
    const [sent] = await bodies(api, `POST ${BASE}`);
    expect(sent).toEqual({
      path: SPEC,
      text: 'Shorter.',
      quote: 'Intro text.',
      heading: 'Login design',
      startLine: 3,
      endLine: 3,
    });
  });

  it('saves with Ctrl+Enter, and never an empty text', async () => {
    const api = server([]);
    renderApp(at(SPEC));
    const form = await startComment('Sign in.');
    expect(within(form).getByRole('button', { name: 'Add comment' })).toBeDisabled();
    fireEvent.keyDown(field('Comment on this passage'), { key: 'Enter', ctrlKey: true });
    expect(api.requests(`POST ${BASE}`)).toHaveLength(0);
    fireEvent.change(field('Comment on this passage'), { target: { value: 'Now.' } });
    fireEvent.keyDown(field('Comment on this passage'), { key: 'Enter', ctrlKey: true });
    await waitFor(() => {
      expect(api.requests(`POST ${BASE}`)).toHaveLength(1);
    });
  });

  it('opens the tools drawer of a narrow window', async () => {
    server([]);
    renderApp(at(SPEC));
    await startComment('Sign in.');
    expect(document.querySelector('.docs-bench')).toHaveAttribute('data-panel', 'tools');
  });

  it('puts the focus back on the document when the box is closed', async () => {
    server([]);
    renderApp(at(SPEC));
    const form = await startComment('Sign in.');
    await userEvent.click(within(form).getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('form', { name: 'New comment' })).not.toBeInTheDocument();
    expect(screen.getByRole('article')).toHaveFocus();
  });

  it('closes an empty box with Escape but keeps one with text', async () => {
    server([]);
    renderApp(at(SPEC));
    await startComment('Sign in.');
    fireEvent.change(field('Comment on this passage'), { target: { value: 'Typed.' } });
    await userEvent.keyboard('{Escape}');
    expect(screen.getByRole('form', { name: 'New comment' })).toBeInTheDocument();
    fireEvent.change(field('Comment on this passage'), { target: { value: '' } });
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('form', { name: 'New comment' })).not.toBeInTheDocument();
    expect(screen.getByRole('article')).toHaveFocus();
  });

  it('drops the box when another document is opened', async () => {
    server([]);
    const { router } = renderApp(at(SPEC));
    await startComment('Sign in.');
    await act(async () => {
      await router.navigate(at('GLOSSARY.md'));
    });
    await screen.findByRole('heading', { name: 'Terms' });
    expect(screen.queryByRole('form', { name: 'New comment' })).not.toBeInTheDocument();
  });

  it('maps a field problem to the text box and keeps the typed text', async () => {
    const api = server([]);
    api.set(`POST ${BASE}`, () =>
      problem(422, 'doc-comment-invalid', 'The comment is not valid.', [
        { field: 'text', message: 'The text must not hold control characters.' },
      ]),
    );
    renderApp(at(SPEC));
    const form = await startComment('Sign in.');
    fireEvent.change(field('Comment on this passage'), { target: { value: 'Bad\u0001text' } });
    await userEvent.click(within(form).getByRole('button', { name: 'Add comment' }));
    expect(
      await within(form).findByText('The text must not hold control characters.'),
    ).toBeInTheDocument();
    expect(field('Comment on this passage')).toHaveAttribute('aria-invalid', 'true');
    expect(field('Comment on this passage').value).toBe('Bad\u0001text');
    expect(within(form).queryByText('The comment is not valid.')).not.toBeInTheDocument();
  });

  it('shows the detail of a refusal that names no field', async () => {
    const api = server([]);
    api.set(`POST ${BASE}`, () =>
      problem(403, 'forbidden', 'Agents may not change document comments.'),
    );
    renderApp(at(SPEC));
    const form = await startComment('Sign in.');
    fireEvent.change(field('Comment on this passage'), { target: { value: 'Hello.' } });
    await userEvent.click(within(form).getByRole('button', { name: 'Add comment' }));
    expect(await within(form).findByRole('alert')).toHaveTextContent(
      'Agents may not change document comments.',
    );
    expect(field('Comment on this passage').value).toBe('Hello.');
  });

  it('keeps the text on a conflict and reads the comments again on Load current', async () => {
    const api = server([]);
    api.set(`POST ${BASE}`, () => problem(409, 'doc-comments-changed', 'changed meanwhile'));
    renderApp(at(SPEC));
    const form = await startComment('Sign in.');
    fireEvent.change(field('Comment on this passage'), { target: { value: 'Mine.' } });
    await userEvent.click(within(form).getByRole('button', { name: 'Add comment' }));
    const conflict = await screen.findByRole('alertdialog', { name: 'Comment conflict' });
    expect(within(conflict).getByText('Changed meanwhile.')).toBeInTheDocument();
    expect(field('Comment on this passage').value).toBe('Mine.');
    expect(within(form).getByRole('button', { name: 'Add comment' })).toBeDisabled();
    const reads = api.requests(`GET ${BASE}`).length;
    await userEvent.click(within(conflict).getByRole('button', { name: 'Load current' }));
    await waitFor(() => {
      expect(
        screen.queryByRole('alertdialog', { name: 'Comment conflict' }),
      ).not.toBeInTheDocument();
    });
    expect(api.requests(`GET ${BASE}`).length).toBeGreaterThan(reads);
    expect(field('Comment on this passage').value).toBe('Mine.');
    expect(within(form).getByRole('button', { name: 'Add comment' })).toBeEnabled();
  });
});

describe('the comment panel', () => {
  it('counts the open comments in the header and in the tabs', async () => {
    server();
    renderApp(at(SPEC));
    expect(await within(await findPanel()).findByText('2 open')).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Open 2' })).toHaveAttribute('aria-selected', 'true');
    expect(screen.getByRole('tab', { name: 'Resolved 1' })).toBeInTheDocument();
  });

  it('lists the open comments with passage, text, author and date, and the resolved on the other tab', async () => {
    server();
    renderApp(at(SPEC));
    const first = await row('Why this way?');
    expect(within(first).getByRole('button', { name: 'Sign in.' })).toBeInTheDocument();
    expect(within(first).getByText('In Goals')).toBeInTheDocument();
    expect(within(first).getByText('Ben')).toBeInTheDocument();
    expect(first.querySelector('time')).toHaveAttribute('datetime', '2023-11-14T22:13:20.000Z');
    expect(within(panel()).getByText('Add an example.')).toBeInTheDocument();
    expect(within(panel()).queryByText('Too short.')).not.toBeInTheDocument();
    await userEvent.click(screen.getByRole('tab', { name: 'Resolved 1' }));
    const done = await row('Too short.');
    expect(within(done).getByText('Answer: Added a line.')).toBeInTheDocument();
    expect(within(done).getByText(/Resolved by Claude/)).toBeInTheDocument();
    expect(within(panel()).queryByText('Why this way?')).not.toBeInTheDocument();
  });

  it('says so when a tab is empty', async () => {
    server([FIRST]);
    renderApp(at(SPEC));
    await row('Why this way?');
    await userEvent.click(screen.getByRole('tab', { name: 'Resolved 0' }));
    expect(await within(await findPanel()).findByText('No resolved comments.')).toBeInTheDocument();
  });

  it('explains how to start when there is no comment', async () => {
    server([]);
    renderApp(at(SPEC));
    expect(
      await within(await findPanel()).findByText(
        'No open comments. Select text in the document and choose Comment.',
      ),
    ).toBeInTheDocument();
    expect(within(panel()).getByText('0 open')).toBeInTheDocument();
  });

  it('shows the comments of this document only', async () => {
    server([FIRST, comment({ id: 'K-00000009', path: 'GLOSSARY.md', text: 'Glossary note.' })]);
    renderApp(at(SPEC));
    await row('Why this way?');
    expect(within(panel()).queryByText('Glossary note.')).not.toBeInTheDocument();
  });

  it('says when the comments file cannot be read', async () => {
    const api = server();
    api.set(`GET ${BASE}`, () =>
      problem(422, 'doc-comments-unreadable', 'The comments file is not valid JSON.'),
    );
    renderApp(at(SPEC));
    expect(
      await within(await findPanel()).findByText(
        'The comments file of this document cannot be read.',
      ),
    ).toBeInTheDocument();
  });

  it('offers a retry when the comments cannot be loaded', async () => {
    const api = server();
    api.set(`GET ${BASE}`, () => problem(500, 'internal', 'broken'));
    renderApp(at(SPEC));
    expect(
      await within(await findPanel()).findByText('Could not load the comments.'),
    ).toBeInTheDocument();
    api.set(`GET ${BASE}`, () => json(200, { items: [FIRST], truncated: false, unreadable: [] }));
    await userEvent.click(within(panel()).getByRole('button', { name: 'Try again' }));
    expect(await within(await findPanel()).findByText('Why this way?')).toBeInTheDocument();
  });

  it('reads the comments again when the feed reports a document change', async () => {
    const api = server([FIRST]);
    const { queryClient } = renderApp(at(SPEC));
    await row('Why this way?');
    api.state.comments = [FIRST, comment({ id: 'K-00000007', text: 'From an agent.' })];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: docKeys.all });
    });
    expect(await within(await findPanel()).findByText('From an agent.')).toBeInTheDocument();
  });
});

describe('resolving, reopening and deleting', () => {
  it('resolves with the version and the answer, and moves the comment to Resolved', async () => {
    const api = server();
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Resolve' }));
    fireEvent.change(field('Answer (optional)'), { target: { value: 'Explained in Goals.' } });
    await userEvent.click(within(item).getByRole('button', { name: 'Resolve' }));
    await waitFor(() => {
      expect(within(panel()).queryByText('Why this way?')).not.toBeInTheDocument();
    });
    expect(await bodies(api, `POST ${BASE}/K-00000001/resolve`)).toEqual([
      { version: 1, resolution: 'Explained in Goals.' },
    ]);
    expect(within(panel()).getByText('1 open')).toBeInTheDocument();
    expect(screen.getByRole('tab', { name: 'Resolved 2' })).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: 'Comments' })).toHaveFocus();
    await userEvent.click(screen.getByRole('tab', { name: 'Resolved 2' }));
    expect(
      await within(await findPanel()).findByText('Answer: Explained in Goals.'),
    ).toBeInTheDocument();
  });

  it('resolves without an answer', async () => {
    const api = server();
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Resolve' }));
    await userEvent.click(within(item).getByRole('button', { name: 'Resolve' }));
    await waitFor(() => {
      expect(api.requests(`POST ${BASE}/K-00000001/resolve`)).toHaveLength(1);
    });
    expect(await bodies(api, `POST ${BASE}/K-00000001/resolve`)).toEqual([
      { version: 1, resolution: null },
    ]);
  });

  it('gives the focus back to the button when the answer box is cancelled', async () => {
    server();
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Resolve' }));
    await userEvent.keyboard('{Escape}');
    expect(within(item).queryByRole('textbox')).not.toBeInTheDocument();
    expect(within(item).getByRole('button', { name: 'Resolve' })).toHaveFocus();
  });

  it('reopens with the version and moves the comment back to Open', async () => {
    const api = server();
    renderApp(at(SPEC));
    await row('Why this way?');
    await userEvent.click(screen.getByRole('tab', { name: 'Resolved 1' }));
    const item = await row('Too short.');
    await userEvent.click(within(item).getByRole('button', { name: 'Reopen' }));
    await waitFor(() => {
      expect(within(panel()).queryByText('Too short.')).not.toBeInTheDocument();
    });
    expect(await bodies(api, `POST ${BASE}/K-00000003/reopen`)).toEqual([{ version: 3 }]);
    expect(within(panel()).getByText('3 open')).toBeInTheDocument();
  });

  it('deletes with the version, and Undo makes the comment again with the same data', async () => {
    const api = server();
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Delete' }));
    await waitFor(() => {
      expect(within(panel()).queryByText('Why this way?')).not.toBeInTheDocument();
    });
    expect(api.requests(`DELETE ${BASE}/K-00000001`)).toHaveLength(1);
    expect(new URL(api.requests(`DELETE ${BASE}/K-00000001`)[0]?.url ?? '').search).toBe(
      '?version=1',
    );
    await userEvent.click(await screen.findByRole('button', { name: 'Undo' }));
    expect(await within(await findPanel()).findByText('Why this way?')).toBeInTheDocument();
    expect(await bodies(api, `POST ${BASE}`)).toEqual([
      {
        path: SPEC,
        text: 'Why this way?',
        quote: 'Sign in.',
        heading: 'Goals',
        startLine: 7,
        endLine: 7,
      },
    ]);
  });

  it('says why the comment could not be brought back', async () => {
    const api = server();
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Delete' }));
    api.set(`POST ${BASE}`, () =>
      problem(422, 'doc-comments-full', 'The document has too many comments.'),
    );
    await userEvent.click(await screen.findByRole('button', { name: 'Undo' }));
    expect(await screen.findByText('The document has too many comments.')).toBeInTheDocument();
  });

  it('shows the detail when an action is refused', async () => {
    const api = server();
    api.set(`DELETE ${BASE}/K-00000001`, () =>
      problem(403, 'forbidden', 'Agents may not change document comments.'),
    );
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Delete' }));
    expect(await within(item).findByRole('alert')).toHaveTextContent(
      'Agents may not change document comments.',
    );
  });

  it('offers Load current when a reopen meets a newer version', async () => {
    const api = server();
    renderApp(at(SPEC));
    await row('Why this way?');
    await userEvent.click(screen.getByRole('tab', { name: 'Resolved 1' }));
    const item = await row('Too short.');
    api.state.comments = api.state.comments.map((found) =>
      found.id === 'K-00000003' ? { ...found, version: 4 } : found,
    );
    await userEvent.click(within(item).getByRole('button', { name: 'Reopen' }));
    const conflict = await within(item).findByRole('alertdialog', { name: 'Comment conflict' });
    await userEvent.click(within(conflict).getByRole('button', { name: 'Load current' }));
    await userEvent.click(await within(item).findByRole('button', { name: 'Reopen' }));
    await waitFor(() => {
      expect(within(panel()).queryByText('Too short.')).not.toBeInTheDocument();
    });
    expect(await bodies(api, `POST ${BASE}/K-00000003/reopen`)).toEqual([
      { version: 3 },
      { version: 4 },
    ]);
  });
});

describe('editing a comment', () => {
  it('sends the version and the new text, and returns the focus to Edit', async () => {
    const api = server();
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Edit' }));
    expect(field('Edit comment').value).toBe('Why this way?');
    fireEvent.change(field('Edit comment'), { target: { value: 'Why so?' } });
    await userEvent.click(within(item).getByRole('button', { name: 'Save' }));
    expect(await within(item).findByText('Why so?')).toBeInTheDocument();
    expect(await bodies(api, `PATCH ${BASE}/K-00000001`)).toEqual([
      { version: 1, text: 'Why so?' },
    ]);
    expect(within(item).getByRole('button', { name: 'Edit' })).toHaveFocus();
  });

  it('sends nothing when the text did not change', async () => {
    const api = server();
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Edit' }));
    await userEvent.click(within(item).getByRole('button', { name: 'Save' }));
    expect(api.requests(`PATCH ${BASE}/K-00000001`)).toHaveLength(0);
    expect(within(item).queryByRole('textbox')).not.toBeInTheDocument();
  });

  it('keeps the typed text on a conflict and saves it on the version Load current brought', async () => {
    const api = server();
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Edit' }));
    fireEvent.change(field('Edit comment'), { target: { value: 'My new text.' } });
    api.state.comments = api.state.comments.map((found) =>
      found.id === 'K-00000001' ? { ...found, text: 'Theirs.', version: 2 } : found,
    );
    await userEvent.click(within(item).getByRole('button', { name: 'Save' }));
    const conflict = await within(item).findByRole('alertdialog', { name: 'Comment conflict' });
    expect(within(conflict).getByText('Changed meanwhile.')).toBeInTheDocument();
    expect(field('Edit comment').value).toBe('My new text.');
    await userEvent.click(within(conflict).getByRole('button', { name: 'Load current' }));
    await waitFor(() => {
      expect(
        within(item).queryByRole('alertdialog', { name: 'Comment conflict' }),
      ).not.toBeInTheDocument();
    });
    expect(field('Edit comment').value).toBe('My new text.');
    await userEvent.click(within(item).getByRole('button', { name: 'Save' }));
    expect(await within(item).findByText('My new text.')).toBeInTheDocument();
    expect(await bodies(api, `PATCH ${BASE}/K-00000001`)).toEqual([
      { version: 1, text: 'My new text.' },
      { version: 2, text: 'My new text.' },
    ]);
  });

  it('maps a field problem to the text box of the edit', async () => {
    const api = server();
    api.set(`PATCH ${BASE}/K-00000001`, () =>
      problem(422, 'doc-comment-invalid', 'The comment is not valid.', [
        { field: 'text', message: 'The text is too long.' },
      ]),
    );
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(within(item).getByRole('button', { name: 'Edit' }));
    fireEvent.change(field('Edit comment'), { target: { value: 'Changed.' } });
    await userEvent.click(within(item).getByRole('button', { name: 'Save' }));
    expect(await within(item).findByText('The text is too long.')).toBeInTheDocument();
    expect(field('Edit comment')).toHaveAttribute('aria-invalid', 'true');
  });
});

describe('the passage of a comment', () => {
  class FakeHighlight {
    ranges: Range[];
    priority = 0;
    constructor(...ranges: Range[]) {
      this.ranges = ranges;
    }
  }

  function stubHighlights(): Map<string, FakeHighlight> {
    const registry = new Map<string, FakeHighlight>();
    vi.stubGlobal('CSS', { highlights: registry });
    vi.stubGlobal('Highlight', FakeHighlight);
    return registry;
  }

  it('is marked in the text for open comments only, and the mark goes when it is resolved', async () => {
    const registry = stubHighlights();
    server();
    renderApp(at(SPEC));
    await row('Why this way?');
    await waitFor(() => {
      expect(registry.get('docs-comment')?.ranges.map((range) => range.toString())).toEqual([
        'Sign in.',
        'More.',
      ]);
    });
    const item = await row('Add an example.');
    await userEvent.click(within(item).getByRole('button', { name: 'Resolve' }));
    await userEvent.click(within(item).getByRole('button', { name: 'Resolve' }));
    await waitFor(() => {
      expect(registry.get('docs-comment')?.ranges.map((range) => range.toString())).toEqual([
        'Sign in.',
      ]);
    });
  });

  it('is scrolled to and marked as current on a click, and the drawer closes', async () => {
    const registry = stubHighlights();
    server();
    renderApp(at(SPEC));
    const item = await row('Add an example.');
    await userEvent.click(screen.getByRole('button', { name: 'Tools' }));
    expect(document.querySelector('.docs-bench')).toHaveAttribute('data-panel', 'tools');
    await userEvent.click(within(item).getByRole('button', { name: 'More.' }));
    expect(document.querySelector('.docs-bench')).toHaveAttribute('data-panel', 'none');
    expect(scroll).toHaveBeenCalledWith({ block: 'center' });
    expect(registry.get('docs-comment-current')?.ranges[0]?.toString()).toBe('More.');
    expect(within(item).queryByText('Passage not found any more.')).not.toBeInTheDocument();
  });

  it('is reported as gone when the quote is not in the text any more', async () => {
    server([comment({ quote: 'A sentence that was removed.' })]);
    renderApp(at(SPEC));
    const item = await row('Why this way?');
    await userEvent.click(
      within(item).getByRole('button', { name: 'A sentence that was removed.' }),
    );
    expect(await within(item).findByText('Passage not found any more.')).toBeInTheDocument();
    expect(scroll).not.toHaveBeenCalled();
  });

  it('still works in a browser without the highlight API', async () => {
    server();
    renderApp(at(SPEC));
    const item = await row('Add an example.');
    await userEvent.click(within(item).getByRole('button', { name: 'More.' }));
    expect(scroll).toHaveBeenCalled();
  });

  it('finds the passage of a resolved comment too', async () => {
    server();
    renderApp(at(SPEC));
    await row('Why this way?');
    await userEvent.click(screen.getByRole('tab', { name: 'Resolved 1' }));
    const item = await row('Too short.');
    await userEvent.click(within(item).getByRole('button', { name: 'None.' }));
    expect(scroll).toHaveBeenCalled();
  });
});
