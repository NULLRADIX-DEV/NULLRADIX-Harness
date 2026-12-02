import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';
import { COPIED_MS } from './TicketWork';

const KEY = 'ARC-0001';
const BRANCH = 'ticket/ARC-0001-show-the-board';
const WORKTREE = 'C:/work/arches-worktrees/ARC-0001';

function started(fields: Partial<Parameters<typeof ticket>[0]> = {}) {
  boardServer({
    entries: [
      entry(
        ticket({
          status: 'in-progress',
          column: 'in-progress',
          branch: BRANCH,
          worktree: WORKTREE,
          ...fields,
        }),
      ),
    ],
  });
}

async function openWork() {
  renderApp('/board');
  const column = await screen.findByRole('region', { name: 'In progress' });
  await userEvent.click(await within(column).findByRole('button', { name: /ARC-0001/ }));
  const panel = within(await screen.findByRole('dialog', { name: `Ticket ${KEY}` }));
  return { panel, work: within(await panel.findByRole('region', { name: 'Work' })) };
}

function stubClipboard(write: (text: string) => Promise<void>) {
  const writeText = vi.fn(write);
  Object.defineProperty(navigator, 'clipboard', { configurable: true, value: { writeText } });
  return writeText;
}

function stubShell(invoke: (command: string, args?: unknown) => Promise<unknown>) {
  const spy = vi.fn(invoke);
  Reflect.set(window, '__TAURI_INTERNALS__', { invoke: spy });
  return spy;
}

afterEach(() => {
  Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
});

describe('TicketWork', () => {
  it('copies the branch name', async () => {
    started();
    const writeText = stubClipboard(() => Promise.resolve());
    const { work } = await openWork();
    await userEvent.click(work.getByRole('button', { name: 'Copy the branch name' }));
    expect(writeText).toHaveBeenCalledWith(BRANCH);
    expect(await work.findByRole('button', { name: 'Copy the branch name' })).toHaveTextContent(
      'Copied',
    );
  });

  it('says again what it copies a moment later', async () => {
    started();
    stubClipboard(() => Promise.resolve());
    const { work } = await openWork();
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      await userEvent.click(work.getByRole('button', { name: 'Copy the branch name' }));
      const button = work.getByRole('button', { name: 'Copy the branch name' });
      await waitFor(() => {
        expect(button).toHaveTextContent('Copied');
      });
      act(() => {
        vi.advanceTimersByTime(COPIED_MS);
      });
      expect(button).toHaveTextContent('Copy branch');
    } finally {
      vi.useRealTimers();
    }
  });

  it('tells how to copy by hand on a page without a clipboard', async () => {
    started();
    stubClipboard(() => Promise.resolve());
    Reflect.deleteProperty(navigator, 'clipboard');
    const { work } = await openWork();
    await userEvent.click(work.getByRole('button', { name: 'Copy the branch name' }));
    expect(await work.findByRole('alert')).toHaveTextContent(
      'This page cannot use the clipboard; select the branch above and copy it.',
    );
  });

  it('says so when the clipboard refuses', async () => {
    started();
    stubClipboard(() => Promise.reject(new Error('denied')));
    const { work } = await openWork();
    await userEvent.click(work.getByRole('button', { name: 'Copy the branch name' }));
    expect(await work.findByRole('alert')).toHaveTextContent('The branch could not be copied.');
  });

  it('shows the diff in the review tab', async () => {
    started();
    const { panel, work } = await openWork();
    expect(panel.getByRole('tab', { name: 'Review' })).toHaveAttribute('aria-selected', 'false');
    await userEvent.click(work.getByRole('button', { name: 'Show diff' }));
    expect(panel.getByRole('tab', { name: 'Review' })).toHaveAttribute('aria-selected', 'true');
  });

  it('offers the folder to copy in a plain browser instead of opening it', async () => {
    started();
    const writeText = stubClipboard(() => Promise.resolve());
    const { work } = await openWork();
    expect(work.getByText(/Open the worktree from the desktop app/)).toBeInTheDocument();
    expect(
      work.queryByRole('button', { name: 'Open the worktree in VS Code' }),
    ).not.toBeInTheDocument();
    await userEvent.click(work.getByRole('button', { name: 'Copy the worktree folder' }));
    expect(writeText).toHaveBeenCalledWith(WORKTREE);
  });

  it('asks the desktop shell to open the worktree by ticket, never by path', async () => {
    started();
    const invoke = stubShell(() => Promise.resolve(null));
    const { work } = await openWork();
    expect(work.queryByText(/Open the worktree from the desktop app/)).not.toBeInTheDocument();
    await userEvent.click(work.getByRole('button', { name: 'Open the worktree in VS Code' }));
    await userEvent.click(work.getByRole('button', { name: 'Open a terminal in the worktree' }));
    await userEvent.click(
      work.getByRole('button', { name: 'Show the worktree in the file manager' }),
    );
    // the app shell asks its own commands on the side
    const opened = invoke.mock.calls.filter(([command]) => command === 'open_worktree');
    expect(opened).toEqual([
      ['open_worktree', { ticket: KEY, target: 'code' }],
      ['open_worktree', { ticket: KEY, target: 'terminal' }],
      ['open_worktree', { ticket: KEY, target: 'folder' }],
    ]);
  });

  it('shows why the shell could not open the worktree', async () => {
    started();
    Reflect.set(window, '__TAURI_INTERNALS__', {
      invoke: vi.fn().mockRejectedValue({
        code: 'not-opened',
        message: 'The worktree folder is gone: C:/work/x',
      }),
    });
    const { work } = await openWork();
    await userEvent.click(work.getByRole('button', { name: 'Open a terminal in the worktree' }));
    expect(await work.findByRole('alert')).toHaveTextContent(
      'The worktree folder is gone: C:/work/x',
    );
  });

  it('says so when this window may not open worktrees', async () => {
    started();
    Reflect.set(window, '__TAURI_INTERNALS__', {
      invoke: vi.fn().mockRejectedValue('open_worktree not allowed on window main'),
    });
    const { work } = await openWork();
    await userEvent.click(work.getByRole('button', { name: 'Open the worktree in VS Code' }));
    expect(await work.findByRole('alert')).toHaveTextContent(
      'Opening the worktree is not available in this window.',
    );
  });

  it('offers no worktree buttons before the ticket has a worktree', async () => {
    started({ worktree: null });
    const { work } = await openWork();
    expect(work.getByRole('button', { name: 'Copy the branch name' })).toBeInTheDocument();
    expect(work.queryByRole('button', { name: /worktree/ })).not.toBeInTheDocument();
  });
});
