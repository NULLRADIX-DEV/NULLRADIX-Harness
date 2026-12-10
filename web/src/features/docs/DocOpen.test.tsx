import { screen } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, beforeAll, describe, expect, it, vi } from 'vitest';
import { BOARD_ID, PROJECT_ID, doc, docsServer, file } from '../../test/docsServer';
import { renderApp } from '../../test/renderApp';

// the document view loads lazily; a cold load must not eat the first test's wait
beforeAll(async () => {
  await import('./DocMarkdown');
});

afterEach(() => {
  Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
});

const SPEC = 'docs/superpowers/specs/2026-12-01-login-design.md';
const MENU = 'Open the document in another program';

function server() {
  docsServer({
    items: [doc(SPEC, { title: 'Login design' }), doc('GLOSSARY.md', { title: 'Glossary' })],
    files: new Map([
      [SPEC, file(SPEC, '# Login design\n\n## Goals\n\nSign in.\n')],
      ['GLOSSARY.md', file('GLOSSARY.md', '# Glossary\n\n## Terms\n\nWords.\n')],
    ]),
  });
}

const NO_UPDATE = { available: null, installed: null, installing: false };

// What the shell says when it turns a call down.
function refusing(reason: unknown): () => Promise<unknown> {
  return vi.fn().mockRejectedValue(reason);
}

// The shell of the desktop app: `open` answers open_doc, anything else the app asks has no news.
function shell(open: () => Promise<unknown> = () => Promise.resolve(null)) {
  const invoke = vi.fn((command: string) =>
    command === 'open_doc' ? open() : Promise.resolve(NO_UPDATE),
  );
  Reflect.set(window, '__TAURI_INTERNALS__', { invoke });
  return () => invoke.mock.calls.filter(([command]) => command === 'open_doc');
}

const at = (path: string) => `/docs?path=${encodeURIComponent(path)}`;
const menuButton = () => screen.getByRole('button', { name: MENU });

describe('the open menu of a document', () => {
  it('is not there without the desktop app', async () => {
    server();
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    expect(screen.queryByRole('button', { name: MENU })).not.toBeInTheDocument();
  });

  it('offers VS Code and the file manager in the desktop app', async () => {
    server();
    shell();
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    expect(menuButton()).toHaveAttribute('aria-expanded', 'false');
    await userEvent.click(menuButton());
    expect(menuButton()).toHaveAttribute('aria-expanded', 'true');
    const items = screen.getAllByRole('menuitem').map((item) => item.textContent);
    expect(items).toEqual(['Open in VS Code', 'Show in file manager']);
  });

  it('names project, board, path and place of each item to the shell', async () => {
    server();
    const opened = shell();
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    await userEvent.click(menuButton());
    await userEvent.click(screen.getByRole('menuitem', { name: 'Open in VS Code' }));
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    await userEvent.click(menuButton());
    await userEvent.click(screen.getByRole('menuitem', { name: 'Show in file manager' }));
    const call = (target: string) => [
      'open_doc',
      { project: PROJECT_ID, board: BOARD_ID, path: SPEC, target },
    ];
    expect(opened()).toEqual([call('code'), call('folder')]);
  });

  it('is reached and chosen with the keyboard, and Escape closes it', async () => {
    server();
    const opened = shell();
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    menuButton().focus();
    await userEvent.keyboard('{Enter}');
    expect(screen.getByRole('menuitem', { name: 'Open in VS Code' })).toHaveFocus();
    await userEvent.keyboard('{ArrowDown}');
    expect(screen.getByRole('menuitem', { name: 'Show in file manager' })).toHaveFocus();
    await userEvent.keyboard('{Escape}');
    expect(screen.queryByRole('menu')).not.toBeInTheDocument();
    expect(menuButton()).toHaveFocus();
    expect(opened()).toEqual([]);
  });

  it('shows the message of a refusal and stays', async () => {
    server();
    shell(refusing({ code: 'not-opened', message: 'The document is not on this board.' }));
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    await userEvent.click(menuButton());
    await userEvent.click(screen.getByRole('menuitem', { name: 'Open in VS Code' }));
    expect(await screen.findByText('The document is not on this board.')).toBeInTheDocument();
    expect(menuButton()).toBeInTheDocument();
  });

  it('is gone for the rest of the visit once the shell turns a call down', async () => {
    server();
    shell(refusing('open_doc not allowed on window main'));
    renderApp(at(SPEC));
    await screen.findByRole('heading', { name: 'Goals' });
    await userEvent.click(menuButton());
    await userEvent.click(screen.getByRole('menuitem', { name: 'Show in file manager' }));
    expect(
      await screen.findByText('Opening a document is not available in this window.'),
    ).toBeInTheDocument();
    expect(screen.queryByRole('button', { name: MENU })).not.toBeInTheDocument();
    // the focus stays in the document instead of falling back to the page
    expect(screen.getByRole('article')).toHaveFocus();
    // another document of the visit has no menu either
    await userEvent.click(await screen.findByTitle('Glossary'));
    await screen.findByRole('heading', { name: 'Terms' });
    expect(screen.queryByRole('button', { name: MENU })).not.toBeInTheDocument();
  });
});
