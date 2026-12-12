import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { QueryClientProvider } from '@tanstack/react-query';
import { MemoryRouter } from 'react-router';
import { afterEach, describe, expect, it, vi } from 'vitest';
import {
  UpdateShellError,
  type UpdateNote,
  type UpdateNotice as Notice,
} from '../../shared/lib/desktop';
import { createQueryClient } from '../../app/queryClient';
import { UpdateNotice } from './UpdateNotice';

const AVAILABLE: UpdateNote = { version: '0.9.0', notes: '## Fixed\n\n- the board **flickered**' };
const NEWER: UpdateNote = { version: '0.10.0', notes: 'Newer notes' };
const INSTALLED: UpdateNote = { version: '0.8.0', notes: 'Edit cards inline' };

// A desktop shell that keeps what the page asked, like the real one.
function fakeShell(start: Partial<Notice> = {}) {
  const state: { notice: Notice; refuse: string | null; hold: Promise<void> | null } = {
    notice: { available: null, installed: null, installing: false, ...start },
    refuse: null,
    hold: null,
  };
  const invoke = vi.fn((command: string, args?: Record<string, unknown>) => {
    if (state.refuse !== null && command !== 'update_notice') {
      return Promise.reject(Object.assign(new Error(state.refuse), { code: 'nothing-found' }));
    }
    switch (command) {
      case 'update_notice':
        // an answer that waits for the test to let it go
        return (state.hold ?? Promise.resolve()).then(() => structuredClone(state.notice));
      case 'install_update':
        // like the shell: only the version it offers installs
        if (state.notice.available?.version !== args?.['version']) {
          return Promise.reject(
            Object.assign(new Error('A newer update came in. Install it or choose Later.'), {
              code: 'newer-offer',
            }),
          );
        }
        state.notice = { ...state.notice, installing: true };
        return Promise.resolve(null);
      case 'dismiss_update':
        if (state.notice.available?.version !== args?.['version']) {
          return Promise.reject(
            Object.assign(new Error('There is no update to act on.'), { code: 'nothing-found' }),
          );
        }
        state.notice = { ...state.notice, available: null };
        return Promise.resolve(null);
      case 'dismiss_whats_new':
        state.notice = { ...state.notice, installed: null };
        return Promise.resolve(null);
      default:
        return Promise.reject(new Error('not allowed'));
    }
  });
  Reflect.set(window, '__TAURI_INTERNALS__', { invoke });
  return { state, invoke };
}

function mount() {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter>
        <UpdateNotice />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

function commandsOf(invoke: ReturnType<typeof fakeShell>['invoke'], name: string) {
  return invoke.mock.calls.filter(([command]) => command === name);
}

describe('UpdateNotice', () => {
  afterEach(() => {
    Reflect.deleteProperty(window, '__TAURI_INTERNALS__');
    vi.useRealTimers();
  });

  it('shows nothing in a plain browser', () => {
    const { container } = mount();
    expect(container).toBeEmptyDOMElement();
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('shows nothing while the shell has nothing to tell', async () => {
    const { invoke } = fakeShell();
    mount();
    await waitFor(() => {
      expect(commandsOf(invoke, 'update_notice')).toHaveLength(1);
    });
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
  });

  it('names the version and shows the release notes as Markdown', async () => {
    fakeShell({ available: AVAILABLE });
    mount();
    const dialog = await screen.findByRole('dialog', { name: 'NULLRADIX 0.9.0 is available' });
    expect(await screen.findByRole('heading', { name: 'Fixed' })).toBeInTheDocument();
    expect(await screen.findByText('flickered')).toBeInTheDocument();
    expect(dialog).toContainElement(screen.getByRole('button', { name: 'Install now' }));
    expect(dialog).toContainElement(screen.getByRole('button', { name: 'Later' }));
  });

  it('does not run the script of a release note', async () => {
    fakeShell({ available: { version: '0.9.0', notes: '<img src=x onerror="alert(1)">hello' } });
    mount();
    await screen.findByText('hello');
    expect(document.querySelector('[onerror]')).toBeNull();
  });

  it('says so when the release has no notes', async () => {
    fakeShell({ available: { version: '0.9.0', notes: '  \n' } });
    mount();
    expect(await screen.findByText('No release notes.')).toBeInTheDocument();
  });

  it('puts the version off with Later and stays away', async () => {
    const { invoke } = fakeShell({ available: AVAILABLE });
    mount();
    await userEvent.click(await screen.findByRole('button', { name: 'Later' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(commandsOf(invoke, 'dismiss_update')).toEqual([
      ['dismiss_update', { version: '0.9.0' }],
    ]);
    expect(commandsOf(invoke, 'install_update')).toHaveLength(0);
  });

  it('puts the version off with Escape too', async () => {
    const { invoke } = fakeShell({ available: AVAILABLE });
    mount();
    await screen.findByRole('dialog');
    await userEvent.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(commandsOf(invoke, 'dismiss_update')).toHaveLength(1);
  });

  it('starts the install, shows it is busy and cannot be put off meanwhile', async () => {
    const { invoke } = fakeShell({ available: AVAILABLE });
    mount();
    await userEvent.click(await screen.findByRole('button', { name: 'Install now' }));
    const busy = await screen.findByRole('button', { name: 'Installing...' });
    expect(busy).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Later' })).toBeDisabled();
    expect(commandsOf(invoke, 'install_update')).toHaveLength(1);
    await userEvent.keyboard('{Escape}');
    expect(commandsOf(invoke, 'dismiss_update')).toHaveLength(0);
    // the shell no longer offers the update while it installs; the dialog stays
    expect(screen.getByRole('dialog', { name: 'NULLRADIX 0.9.0 is available' })).toBeVisible();
  });

  it('shows the refusal of the install inside the dialog and allows another try', async () => {
    const { state } = fakeShell({ available: AVAILABLE });
    state.refuse = 'There is no update to act on.';
    mount();
    await userEvent.click(await screen.findByRole('button', { name: 'Install now' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('There is no update to act on.');
    expect(screen.getByRole('button', { name: 'Install now' })).toBeEnabled();
  });

  it('shows a failed look at the shell with a way to ask again', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    let answer: () => Promise<unknown> = () =>
      Promise.reject(
        Object.assign(new Error('Updates work only in a signed-in window.'), {
          code: 'not-signed-in',
        }),
      );
    const invoke = vi.fn(() => answer());
    Reflect.set(window, '__TAURI_INTERNALS__', { invoke });
    try {
      mount();
      // the region is there before it has text, so a screen reader announces what comes
      const region = screen.getByRole('status');
      await waitFor(() => {
        expect(region).toHaveTextContent('Updates could not be checked');
      });
      expect(region).toHaveTextContent('Updates work only in a signed-in window.');
      expect(screen.getByRole('status')).toBe(region);
      answer = () => Promise.resolve({ available: null, installed: null, installing: false });
      await userEvent.click(screen.getByRole('button', { name: 'Try again' }));
      await waitFor(() => {
        expect(region).toBeEmptyDOMElement();
      });
      expect(invoke).toHaveBeenCalledTimes(2);
    } finally {
      logged.mockRestore();
    }
  });

  it('shows a failed look inside the dialog that is open', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    fakeShell({ available: AVAILABLE });
    mount();
    const dialog = await screen.findByRole('dialog', { name: 'NULLRADIX 0.9.0 is available' });
    const region = within(dialog).getByRole('status');
    expect(region).toBeEmptyDOMElement();
    const busy = Object.assign(new Error('The shell is busy.'), { code: 'busy' });
    Reflect.set(window, '__TAURI_INTERNALS__', { invoke: () => Promise.reject(busy) });
    try {
      fireEvent.focus(window);
      await waitFor(() => {
        expect(region).toHaveTextContent('The shell is busy.');
      });
      expect(within(dialog).getByRole('status')).toBe(region);
    } finally {
      logged.mockRestore();
    }
  });

  it('says calmly that a newer update is on offer, under the title of that update', async () => {
    const { state, invoke } = fakeShell({ available: AVAILABLE });
    mount();
    await screen.findByRole('dialog', { name: 'NULLRADIX 0.9.0 is available' });
    // the shell found a newer update while the dialog was open
    state.notice = { ...state.notice, available: NEWER };
    const asked = commandsOf(invoke, 'update_notice').length;
    let release: () => void = () => undefined;
    state.hold = new Promise<void>((resolve) => {
      release = resolve;
    });
    await userEvent.click(screen.getByRole('button', { name: 'Install now' }));
    await waitFor(() => {
      expect(commandsOf(invoke, 'install_update')).toHaveLength(1);
    });
    // the shell is asked again: the hint waits, so it never sits under the title of the old update
    await act(async () => {
      await Promise.resolve();
    });
    expect(screen.queryByText('A newer update came in. Install it or choose Later.')).toBeNull();
    expect(screen.getByRole('dialog', { name: 'NULLRADIX 0.9.0 is available' })).toBeVisible();
    state.hold = null;
    release();
    const dialog = await screen.findByRole('dialog', { name: 'NULLRADIX 0.10.0 is available' });
    const hint = await within(dialog).findByText(
      'A newer update came in. Install it or choose Later.',
    );
    // a hint in a status region, not a failure
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(hint.closest('[role="status"]')).not.toBeNull();
    expect(screen.queryByText('The update did not install')).not.toBeInTheDocument();
    expect(commandsOf(invoke, 'install_update')).toEqual([
      ['install_update', { version: '0.9.0' }],
    ]);
    expect(commandsOf(invoke, 'update_notice').length).toBeGreaterThan(asked);
    // the focus moves to the hint, so Escape still reaches the dialog
    expect(hint.closest('[role="note"]')).toHaveFocus();
    expect(screen.getByRole('button', { name: 'Install now' })).toBeEnabled();
    // installing what it shows now goes through
    await userEvent.click(screen.getByRole('button', { name: 'Install now' }));
    await screen.findByRole('button', { name: 'Installing...' });
    expect(commandsOf(invoke, 'install_update').at(-1)).toEqual([
      'install_update',
      { version: '0.10.0' },
    ]);
    expect(screen.queryByText('A newer update came in. Install it or choose Later.')).toBeNull();
  });

  it('moves the focus to the message when the install fails, so Escape still works', async () => {
    const { state, invoke } = fakeShell({ available: AVAILABLE });
    state.refuse = 'There is no update to act on.';
    mount();
    await userEvent.click(await screen.findByRole('button', { name: 'Install now' }));
    const problem = await screen.findByRole('alert');
    await waitFor(() => {
      expect(problem).toHaveFocus();
    });
    state.refuse = null;
    await userEvent.keyboard('{Escape}');
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(commandsOf(invoke, 'dismiss_update')).toHaveLength(1);
  });

  it('says so when the install ended without a restart', async () => {
    const { state } = fakeShell({ available: AVAILABLE });
    mount();
    await userEvent.click(await screen.findByRole('button', { name: 'Install now' }));
    await screen.findByRole('button', { name: 'Installing...' });
    // the shell stopped after a failure and offers the update again
    state.notice = { ...state.notice, installing: false, available: AVAILABLE };
    fireEvent.focus(window);
    expect(await screen.findByRole('alert')).toHaveTextContent('The update did not install');
    expect(screen.getByRole('button', { name: 'Install now' })).toBeEnabled();
  });

  it('closes a dialog whose update the shell no longer offers without asking the shell', async () => {
    const { state, invoke } = fakeShell({ available: AVAILABLE });
    mount();
    await userEvent.click(await screen.findByRole('button', { name: 'Install now' }));
    await screen.findByRole('button', { name: 'Installing...' });
    // the install failed and the shell dropped the update
    state.notice = { available: null, installed: null, installing: false };
    fireEvent.focus(window);
    expect(await screen.findByRole('alert')).toHaveTextContent('The update did not install');
    await userEvent.click(screen.getByRole('button', { name: 'Later' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(commandsOf(invoke, 'dismiss_update')).toHaveLength(0);
  });

  it('puts the focus on Later, never on the install action', async () => {
    for (const notes of ['', '[the board](https://example.com)']) {
      fakeShell({ available: { version: '0.9.0', notes } });
      const view = mount();
      await screen.findByRole('dialog');
      expect(screen.getByRole('button', { name: 'Later' })).toHaveFocus();
      expect(screen.getByRole('button', { name: 'Install now' })).not.toHaveFocus();
      view.unmount();
    }
  });

  it('logs a notice the page cannot read instead of ignoring it', async () => {
    const logged = vi.spyOn(console, 'error').mockImplementation(() => undefined);
    Reflect.set(window, '__TAURI_INTERNALS__', { invoke: () => Promise.resolve({ available: 3 }) });
    try {
      mount();
      await waitFor(() => {
        expect(logged).toHaveBeenCalledWith(expect.any(UpdateShellError));
      });
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    } finally {
      logged.mockRestore();
    }
  });

  it('shows what the last update changed until Close', async () => {
    const { invoke } = fakeShell({ installed: INSTALLED });
    mount();
    expect(await screen.findByRole('dialog', { name: 'Updated to 0.8.0' })).toBeVisible();
    expect(await screen.findByText('Edit cards inline')).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    await waitFor(() => {
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });
    expect(commandsOf(invoke, 'dismiss_whats_new')).toHaveLength(1);
  });

  it('keeps the note open and says why when it cannot be put away', async () => {
    const { state } = fakeShell({ installed: INSTALLED });
    mount();
    await screen.findByRole('dialog', { name: 'Updated to 0.8.0' });
    state.refuse = 'The note could not be put away.';
    await userEvent.click(screen.getByRole('button', { name: 'Close' }));
    expect(await screen.findByRole('alert')).toHaveTextContent('The note could not be put away.');
    expect(screen.getByRole('dialog', { name: 'Updated to 0.8.0' })).toBeVisible();
  });

  it('offers the update first and the note of the last update after Later', async () => {
    fakeShell({ available: AVAILABLE, installed: INSTALLED });
    mount();
    await userEvent.click(await screen.findByRole('button', { name: 'Later' }));
    expect(await screen.findByRole('dialog', { name: 'Updated to 0.8.0' })).toBeVisible();
  });

  it('asks again when the window regains the focus or becomes visible', async () => {
    const { state, invoke } = fakeShell();
    mount();
    await waitFor(() => {
      expect(commandsOf(invoke, 'update_notice')).toHaveLength(1);
    });
    state.notice = { ...state.notice, available: AVAILABLE };
    fireEvent.focus(window);
    expect(
      await screen.findByRole('dialog', { name: 'NULLRADIX 0.9.0 is available' }),
    ).toBeVisible();
    expect(commandsOf(invoke, 'update_notice')).toHaveLength(2);
    fireEvent(document, new Event('visibilitychange'));
    await waitFor(() => {
      expect(commandsOf(invoke, 'update_notice')).toHaveLength(3);
    });
  });

  it('asks every ten minutes', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const { invoke } = fakeShell();
    mount();
    await act(async () => {
      await Promise.resolve();
    });
    const asked = () => commandsOf(invoke, 'update_notice').length;
    expect(asked()).toBe(1);
    await act(async () => {
      vi.advanceTimersByTime(10 * 60 * 1000 - 1);
      await Promise.resolve();
    });
    expect(asked()).toBe(1);
    await act(async () => {
      vi.advanceTimersByTime(1);
      await Promise.resolve();
    });
    expect(asked()).toBe(2);
  });

  it('asks every two seconds while an install runs', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval'] });
    const { invoke } = fakeShell({ available: AVAILABLE });
    mount();
    await userEvent.click(await screen.findByRole('button', { name: 'Install now' }));
    await screen.findByRole('button', { name: 'Installing...' });
    const asked = () => commandsOf(invoke, 'update_notice').length;
    const before = asked();
    await act(async () => {
      vi.advanceTimersByTime(2000);
      await Promise.resolve();
    });
    expect(asked()).toBe(before + 1);
  });
});
