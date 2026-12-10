import { act, fireEvent, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { beforeAll, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, FILE, LIST, doc, docsServer, file, sectionsOf } from '../../test/docsServer';
import { json, problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';
import { docKeys } from './queries';

// the document view loads lazily; a cold load must not eat the first test's wait
beforeAll(async () => {
  await Promise.all([import('./DocMarkdown'), import('../markdown/MarkdownEditor')]);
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

interface Put {
  path: string;
  startLine: number;
  endLine: number;
  content: string;
  expectedHash: string;
}

// A daemon that replaces lines like the real one and answers with the new text and hash.
function server(text = TEXT) {
  const api = docsServer({
    items: [doc(SPEC, { title: 'Login design' }), doc('GLOSSARY.md', { title: 'Glossary' })],
    files: new Map([
      [SPEC, file(SPEC, text, { title: 'Login design', hash: HASH })],
      ['GLOSSARY.md', file('GLOSSARY.md', '# Glossary\n\n## Terms\n\nWords.\n')],
    ]),
  });
  let version = 1;
  api.set(`PUT ${SECTION}`, async (request) => {
    const body = (await request.json()) as Put;
    const current = api.state.files.get(body.path);
    if (current === undefined) return problem(404, 'doc-not-found', 'not a document');
    if (body.expectedHash !== current.hash) return problem(409, 'doc-changed', 'changed');
    const lines = current.content.split('\n');
    lines.splice(
      body.startLine - 1,
      body.endLine - body.startLine + 1,
      ...body.content.split('\n'),
    );
    const content = lines.join('\n');
    version += 1;
    const next = {
      ...current,
      content,
      sections: sectionsOf(content),
      hash: String(version).repeat(64).slice(0, 64),
      modifiedAt: current.modifiedAt + version,
    };
    api.state.files.set(body.path, next);
    api.state.items = api.state.items.map((item) =>
      item.path === body.path ? { ...item, modifiedAt: next.modifiedAt } : item,
    );
    return json(200, next);
  });
  return api;
}

const at = (path: string) => `/docs?path=${encodeURIComponent(path)}`;
const textarea = () => screen.getByRole<HTMLTextAreaElement>('textbox', { name: 'Markdown' });
const puts = (api: ReturnType<typeof server>) => api.requests(`PUT ${SECTION}`);

async function openEditor(name: string) {
  await userEvent.click(await screen.findByRole('button', { name: `Edit section: ${name}` }));
  const dialog = await screen.findByRole('dialog', { name: `Edit section: ${name}` });
  await screen.findByRole('textbox', { name: 'Markdown' });
  return dialog;
}

function stubClipboard() {
  const writeText = vi.fn(() => Promise.resolve());
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
  return writeText;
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

describe('the heading buttons', () => {
  it('sit on h2 and h3 headings of an editable document, not on h1', async () => {
    server();
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    const names = (await screen.findAllByRole('button', { name: /^Edit section/ })).map((button) =>
      button.getAttribute('aria-label'),
    );
    expect(names).toEqual(['Edit section: Goals', 'Edit section: Details', 'Edit section: Risks']);
  });

  it('are not there for a read-only document', async () => {
    server();
    renderApp(at('GLOSSARY.md'));
    await screen.findByRole('heading', { name: 'Terms' });
    expect(screen.queryByRole('button', { name: /^Edit section/ })).not.toBeInTheDocument();
  });

  it('are hidden when the rendered headings and the sections differ in number', async () => {
    const api = server();
    api.state.files.set(
      SPEC,
      file(SPEC, TEXT, { hash: HASH, sections: sectionsOf(TEXT).slice(0, 3) }),
    );
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    expect(screen.queryByRole('button', { name: /^Edit section/ })).not.toBeInTheDocument();
  });

  it('open the editor with the lines of the section', async () => {
    server();
    renderApp(at(SPEC));
    const dialog = await openEditor('Goals');
    expect(textarea().value).toBe(GOALS);
    expect(within(dialog).getByText('Lines 5 to 12. Ctrl+Enter saves.')).toBeInTheDocument();
    expect(textarea()).toHaveFocus();
  });
});

describe('saving a section', () => {
  it('sends the range and the hash of the read, closes and shows the new text', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    fireEvent.change(textarea(), { target: { value: '## Goals\n\nSign in fast.\n' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Edit section: Goals' })).not.toBeInTheDocument();
    });
    expect(puts(api)).toHaveLength(1);
    expect(await puts(api)[0]?.json()).toEqual({
      path: SPEC,
      startLine: 5,
      endLine: 12,
      content: '## Goals\n\nSign in fast.\n',
      expectedHash: HASH,
    });
    expect(await screen.findByText('Sign in fast.')).toBeInTheDocument();
    expect(screen.queryByText('More.')).not.toBeInTheDocument();
  });

  it('saves with Ctrl+Enter', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Risks');
    fireEvent.change(textarea(), { target: { value: '## Risks\n\nSome.\n' } });
    fireEvent.keyDown(textarea(), { key: 'Enter', ctrlKey: true });
    await waitFor(() => {
      expect(puts(api)).toHaveLength(1);
    });
    expect(await puts(api)[0]?.json()).toMatchObject({ startLine: 13, endLine: 16 });
    expect(await screen.findByText('Some.')).toBeInTheDocument();
  });

  it('keeps the text box read only while the save runs', async () => {
    const api = server();
    let release: () => void = () => undefined;
    const gate = new Promise<void>((resolve) => {
      release = resolve;
    });
    api.set(`PUT ${SECTION}`, async () => {
      await gate;
      return json(200, file(SPEC, TEXT, { hash: 'b'.repeat(64) }));
    });
    renderApp(at(SPEC));
    await openEditor('Goals');
    expect(textarea().readOnly).toBe(false);
    fireEvent.change(textarea(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(textarea().readOnly).toBe(true);
    });
    release();
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Edit section: Goals' })).not.toBeInTheDocument();
    });
  });

  it('uploads no image that is pasted, since the text goes into a repository file', async () => {
    const api = server();
    api.set('POST /api/v1/images', () => json(200, { url: '/images/x.png' }));
    renderApp(at(SPEC));
    await openEditor('Goals');
    const image = new File(['x'], 'shot.png', { type: 'image/png' });
    fireEvent.paste(textarea(), { clipboardData: { files: [image], getData: () => '' } });
    await act(async () => {
      await Promise.resolve();
    });
    expect(textarea().value).toBe(GOALS);
    expect(api.requests('POST /api/v1/images')).toHaveLength(0);
  });

  it('closes without a request when nothing changed', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Edit section: Goals' })).not.toBeInTheDocument();
    });
    expect(puts(api)).toHaveLength(0);
  });

  it('shows the detail of a range or rights problem and keeps the text', async () => {
    const api = server();
    api.set(`PUT ${SECTION}`, () =>
      problem(422, 'doc-range-invalid', 'The range is past the end.'),
    );
    renderApp(at(SPEC));
    await openEditor('Goals');
    fireEvent.change(textarea(), { target: { value: 'x' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('The range is past the end.')).toBeInTheDocument();
    expect(textarea().value).toBe('x');
    api.set(`PUT ${SECTION}`, () => problem(403, 'forbidden', 'Only a person edits documents.'));
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('Only a person edits documents.')).toBeInTheDocument();
  });

  it('asks before cancelling typed text and keeps it on Keep editing', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    fireEvent.change(textarea(), { target: { value: 'typed' } });
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(await screen.findByText('Discard the input?')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Keep editing' }));
    expect(textarea().value).toBe('typed');
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Discard' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: 'Edit section: Goals' })).not.toBeInTheDocument();
    });
    expect(puts(api)).toHaveLength(0);
  });

  it('cancels at once when nothing was typed', async () => {
    server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    await userEvent.click(screen.getByRole('button', { name: 'Cancel' }));
    expect(screen.queryByRole('dialog', { name: 'Edit section: Goals' })).not.toBeInTheDocument();
  });
});

describe('a document that changed meanwhile', () => {
  // somebody else changed the Goals section and the document hash
  function changeElsewhere(api: ReturnType<typeof server>) {
    const content = TEXT.replace('Sign in.', 'Sign in or up.');
    api.state.files.set(SPEC, file(SPEC, content, { title: 'Login design', hash: 'b'.repeat(64) }));
    api.state.items = [doc(SPEC, { title: 'Login design', modifiedAt: 2000 })];
  }

  it('keeps the typed text, says so and offers Copy text and Reload document', async () => {
    const api = server();
    const writeText = stubClipboard();
    renderApp(at(SPEC));
    await openEditor('Goals');
    changeElsewhere(api);
    fireEvent.change(textarea(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    const choice = await screen.findByRole('alertdialog', { name: 'Save conflict' });
    expect(within(choice).getByText('The document changed meanwhile.')).toBeInTheDocument();
    expect(textarea().value).toBe('my text');
    expect(within(choice).getByRole('button', { name: 'Reload document' })).toHaveFocus();
    expect(screen.getByRole('button', { name: 'Save' })).toBeDisabled();
    await userEvent.click(within(choice).getByRole('button', { name: 'Copy text' }));
    expect(writeText).toHaveBeenCalledWith('my text');
    expect(await screen.findByText('Text copied.')).toBeInTheDocument();
  });

  it('reloads on the same section of the new text after asking, and saves at the new hash', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    changeElsewhere(api);
    fireEvent.change(textarea(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reload document' }));
    expect(await screen.findByText('Discard the input?')).toBeInTheDocument();
    expect(textarea().value).toBe('my text');
    await userEvent.click(screen.getByRole('button', { name: 'Discard' }));
    await waitFor(() => {
      expect(textarea().value).toBe(GOALS.replace('Sign in.', 'Sign in or up.'));
    });
    expect(screen.queryByRole('alertdialog', { name: 'Save conflict' })).not.toBeInTheDocument();
    fireEvent.change(textarea(), { target: { value: '## Goals\n\nNew.\n' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(puts(api)).toHaveLength(2);
    });
    expect(await puts(api)[1]?.json()).toMatchObject({
      expectedHash: 'b'.repeat(64),
      startLine: 5,
      endLine: 12,
    });
  });

  it('answers the discard question on Escape without asking a second one', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    changeElsewhere(api);
    fireEvent.change(textarea(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reload document' }));
    await screen.findByText('Discard the input?');
    await userEvent.keyboard('{Escape}');
    expect(screen.getByRole('alertdialog', { name: 'Save conflict' })).toBeInTheDocument();
    expect(screen.queryByText('Discard the input?')).not.toBeInTheDocument();
    expect(textarea().value).toBe('my text');
  });

  it('shows the detail when the document cannot be reloaded', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    changeElsewhere(api);
    fireEvent.change(textarea(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await screen.findByRole('alertdialog', { name: 'Save conflict' });
    api.set(`GET ${FILE}`, () => problem(404, 'doc-not-found', 'The file was removed.'));
    await userEvent.click(screen.getByRole('button', { name: 'Reload document' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Discard' }));
    expect(await screen.findByText('The file was removed.')).toBeInTheDocument();
    expect(textarea().value).toBe('my text');
  });

  it('keeps the text when Keep editing answers the question', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    changeElsewhere(api);
    fireEvent.change(textarea(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reload document' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Keep editing' }));
    expect(textarea().value).toBe('my text');
    expect(screen.getByRole('alertdialog', { name: 'Save conflict' })).toBeInTheDocument();
  });

  it('keeps the typed text when the section is gone from the new text', async () => {
    const api = server();
    renderApp(at(SPEC));
    await openEditor('Goals');
    api.state.files.set(SPEC, file(SPEC, '# Login design\n\n## Risks\n', { hash: 'b'.repeat(64) }));
    fireEvent.change(textarea(), { target: { value: 'my text' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Reload document' }));
    await userEvent.click(await screen.findByRole('button', { name: 'Discard' }));
    expect(
      await screen.findByText(
        'That part is not in the new text any more. Copy your text before closing.',
      ),
    ).toBeInTheDocument();
    expect(textarea().value).toBe('my text');
  });
});

describe('an editor while the page changes under it', () => {
  async function typeInEditor() {
    const { queryClient } = renderApp(at(SPEC));
    await openEditor('Goals');
    fireEvent.change(textarea(), { target: { value: 'my text' } });
    const refetch = async () => {
      await act(async () => {
        await queryClient.invalidateQueries({ queryKey: docKeys.list(BOARD_ID) });
      });
    };
    return refetch;
  }

  it('keeps the typed text when the document leaves the list, and says why a save fails', async () => {
    const api = server();
    const refetch = await typeInEditor();
    api.state.files.delete(SPEC);
    api.state.items = [doc('GLOSSARY.md', { title: 'Glossary' })];
    await refetch();
    await waitFor(() => {
      expect(document.querySelector('article.docs-doc')).toBeNull();
    });
    expect(textarea().value).toBe('my text');
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByText('not a document')).toBeInTheDocument();
    expect(textarea().value).toBe('my text');
  });

  it('keeps the typed text when the list cannot be loaded', async () => {
    const api = server();
    const refetch = await typeInEditor();
    api.set(`GET ${LIST}`, () => problem(500, 'internal', 'down'));
    await refetch();
    expect(await screen.findByText('Could not load the documents.')).toBeInTheDocument();
    expect(textarea().value).toBe('my text');
  });
});

describe('the selection popover', () => {
  it('offers Edit for a selected passage and edits the block around it', async () => {
    server();
    renderApp(at(SPEC));
    const paragraph = await screen.findByText('More.');
    select(paragraph);
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    await userEvent.click(within(toolbar).getByRole('button', { name: 'Edit' }));
    const dialog = await screen.findByRole('dialog', { name: 'Edit passage: Details' });
    expect(textarea().value).toBe('More.');
    expect(within(dialog).getByText('Lines 11 to 11. Ctrl+Enter saves.')).toBeInTheDocument();
    expect(screen.queryByRole('toolbar', { name: 'Selection' })).not.toBeInTheDocument();
  });

  it('saves a passage with its own range', async () => {
    const api = server();
    renderApp(at(SPEC));
    select(await screen.findByText('Sign in.'));
    await userEvent.click(await screen.findByRole('button', { name: 'Edit' }));
    fireEvent.change(textarea(), { target: { value: 'Sign in twice.' } });
    await userEvent.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => {
      expect(puts(api)).toHaveLength(1);
    });
    expect(await puts(api)[0]?.json()).toMatchObject({
      startLine: 7,
      endLine: 7,
      content: 'Sign in twice.',
    });
  });

  it('edits the text above the first heading', async () => {
    const api = server();
    api.state.files.set(SPEC, file(SPEC, `Preface.\n\n${TEXT}`, { hash: HASH }));
    renderApp(at(SPEC));
    select(await screen.findByText('Preface.'));
    await userEvent.click(await screen.findByRole('button', { name: 'Edit' }));
    expect(
      await screen.findByRole('dialog', { name: 'Edit passage: the start of the document' }),
    ).toBeInTheDocument();
    expect(textarea().value).toBe('Preface.');
  });

  it('closes on Escape and when the selection is gone', async () => {
    server();
    renderApp(at(SPEC));
    select(await screen.findByText('More.'));
    await screen.findByRole('toolbar', { name: 'Selection' });
    fireEvent.keyDown(document, { key: 'Escape' });
    await waitFor(() => {
      expect(screen.queryByRole('toolbar', { name: 'Selection' })).not.toBeInTheDocument();
    });
    select(screen.getByText('More.'));
    await screen.findByRole('toolbar', { name: 'Selection' });
    window.getSelection()?.removeAllRanges();
    fireEvent.mouseUp(screen.getByRole('article'));
    await waitFor(() => {
      expect(screen.queryByRole('toolbar', { name: 'Selection' })).not.toBeInTheDocument();
    });
  });

  it('finds the heading above a selection that starts between elements', async () => {
    server();
    renderApp(at(SPEC));
    const paragraph = await screen.findByText('More.');
    const parent = paragraph.parentElement;
    if (parent === null) throw new Error('no parent');
    const place = Array.from(parent.childNodes).indexOf(paragraph);
    const range = document.createRange();
    range.setStart(parent, place);
    range.setEnd(parent, place + 1);
    window.getSelection()?.removeAllRanges();
    window.getSelection()?.addRange(range);
    fireEvent.mouseUp(screen.getByRole('article'));
    await userEvent.click(await screen.findByRole('button', { name: 'Edit' }));
    expect(
      await screen.findByRole('dialog', { name: 'Edit passage: Details' }),
    ).toBeInTheDocument();
  });

  it('does not come back after Escape while the selection stays', async () => {
    server();
    renderApp(at(SPEC));
    select(await screen.findByText('More.'));
    await screen.findByRole('toolbar', { name: 'Selection' });
    fireEvent.keyDown(document, { key: 'Escape' });
    fireEvent.keyUp(screen.getByRole('article'), { key: 'Escape' });
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.queryByRole('toolbar', { name: 'Selection' })).not.toBeInTheDocument();
  });

  it('goes away when a newer text of the document arrives', async () => {
    const api = server();
    const { queryClient } = renderApp(at(SPEC));
    select(await screen.findByText('Sign in.'));
    await screen.findByRole('toolbar', { name: 'Selection' });
    api.state.files.set(SPEC, file(SPEC, TEXT, { title: 'Login design', hash: 'b'.repeat(64) }));
    api.state.items = [doc(SPEC, { title: 'Login design', modifiedAt: 2000 })];
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: docKeys.list(BOARD_ID) });
    });
    await waitFor(() => {
      expect(screen.queryByRole('toolbar', { name: 'Selection' })).not.toBeInTheDocument();
    });
  });

  it('stays inside the window for a selection near its top', async () => {
    server();
    Object.defineProperty(Range.prototype, 'getBoundingClientRect', {
      configurable: true,
      value: () => ({ top: 3, left: 100, width: 40, height: 10 }),
    });
    renderApp(at(SPEC));
    select(await screen.findByText('More.'));
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    expect(toolbar.style.top).toBe('48px');
    Reflect.deleteProperty(Range.prototype, 'getBoundingClientRect');
  });

  it('offers no Edit for a read-only document', async () => {
    server();
    renderApp(at('GLOSSARY.md'));
    const words = await screen.findByText('Words.');
    const range = document.createRange();
    range.selectNodeContents(words);
    window.getSelection()?.removeAllRanges();
    window.getSelection()?.addRange(range);
    fireEvent.mouseUp(screen.getByRole('article'));
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    expect(within(toolbar).queryByRole('button', { name: 'Edit' })).not.toBeInTheDocument();
    expect(within(toolbar).getByRole('button', { name: 'Comment' })).toBeInTheDocument();
  });

  it('offers no Edit when headings and sections differ in text, not in number', async () => {
    const api = server();
    const shifted = sectionsOf(TEXT).map((section, at) =>
      at === 1 ? { ...section, heading: 'Other' } : section,
    );
    api.state.files.set(SPEC, file(SPEC, TEXT, { hash: HASH, sections: shifted }));
    renderApp(at(SPEC));
    select(await screen.findByText('More.'));
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    expect(within(toolbar).queryByRole('button', { name: 'Edit' })).not.toBeInTheDocument();
    expect(within(toolbar).getByRole('button', { name: 'Comment' })).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /^Edit section/ })).not.toBeInTheDocument();
  });

  it('offers no Edit when the headings cannot be matched to the sections', async () => {
    const api = server();
    api.state.files.set(
      SPEC,
      file(SPEC, TEXT, { hash: HASH, sections: sectionsOf(TEXT).slice(0, 2) }),
    );
    renderApp(at(SPEC));
    select(await screen.findByText('More.'));
    const toolbar = await screen.findByRole('toolbar', { name: 'Selection' });
    expect(within(toolbar).queryByRole('button', { name: 'Edit' })).not.toBeInTheDocument();
    expect(within(toolbar).getByRole('button', { name: 'Comment' })).toBeInTheDocument();
  });
});
