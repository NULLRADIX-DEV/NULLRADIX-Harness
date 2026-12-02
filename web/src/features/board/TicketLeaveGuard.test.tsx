import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';

const KEY = 'ARC-0001';

function server() {
  return boardServer({
    entries: [
      entry(ticket({ description: 'Columns and cards' })),
      entry(ticket({ number: 2, title: 'Serve the API' })),
    ],
  });
}

async function openDirty(dirty = true) {
  const view = renderApp('/board');
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: /ARC-0001/ }));
  const panel = await screen.findByRole('dialog', { name: `Ticket ${KEY}` });
  await within(panel).findByRole('textbox', { name: 'Title' });
  await userEvent.click(within(panel).getByRole('button', { name: 'Edit' }));
  const editor = await within(panel).findByRole('textbox', { name: 'Description' });
  if (dirty) await userEvent.type(editor, ' draft');
  return { ...view, panel: within(panel), editor };
}

const asking = () => screen.queryByRole('alertdialog', { name: 'Leave without saving?' });

describe('ticket leave guard', () => {
  it('asks before the Inbox link leaves a dirty ticket and keeps the draft on Stay', async () => {
    server();
    const { editor, router } = await openDirty();
    await userEvent.click(screen.getByRole('link', { name: 'Inbox' }));

    expect(asking()).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Stay' }));
    expect(asking()).not.toBeInTheDocument();
    expect(editor).toHaveValue('Columns and cards draft');
    expect(router.state.location.pathname).toBe('/board');
  });

  it('leaves for the Inbox once the discard is confirmed', async () => {
    server();
    const { router } = await openDirty();
    await userEvent.click(screen.getByRole('link', { name: 'Inbox' }));
    await userEvent.click(screen.getByRole('button', { name: 'Leave' }));

    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/inbox');
    });
    expect(asking()).not.toBeInTheDocument();
  });

  it('asks for G then I from the panel', async () => {
    server();
    const { router } = await openDirty();
    act(() => {
      if (document.activeElement instanceof HTMLElement) document.activeElement.blur();
    });
    await userEvent.keyboard('gi');
    expect(asking()).toBeInTheDocument();
    expect(router.state.location.pathname).toBe('/board');
    await userEvent.click(screen.getByRole('button', { name: 'Leave' }));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/inbox');
    });
  });

  it('asks for browser back', async () => {
    server();
    const { router } = await openDirty();
    await act(async () => {
      await router.navigate(-1);
    });
    expect(asking()).toBeInTheDocument();
    expect(router.state.location.search).toBe(`?ticket=${KEY}`);
  });

  it('asks when another ticket is opened by a card click', async () => {
    server();
    const { editor } = await openDirty();
    const card = await screen.findByRole('button', { name: /ARC-0002/ });
    await userEvent.click(card);

    expect(asking()).toBeInTheDocument();
    await userEvent.click(screen.getByRole('button', { name: 'Stay' }));
    expect(editor).toHaveValue('Columns and cards draft');
  });

  it('does not ask when only another search parameter changes', async () => {
    server();
    const { router, editor } = await openDirty();
    await act(async () => {
      await router.navigate(`/board?ticket=${KEY}&q=api`);
    });
    expect(asking()).not.toBeInTheDocument();
    expect(editor).toHaveValue('Columns and cards draft');
  });

  it('never asks for a clean panel', async () => {
    server();
    const { router } = await openDirty(false);
    await userEvent.click(screen.getByRole('link', { name: 'Inbox' }));
    await waitFor(() => {
      expect(router.state.location.pathname).toBe('/inbox');
    });
    expect(asking()).not.toBeInTheDocument();
  });

  it('asks once when Close leaves a dirty ticket', async () => {
    server();
    const { panel, router } = await openDirty();
    await userEvent.click(panel.getByRole('button', { name: 'Close' }));
    expect(screen.getAllByRole('alertdialog')).toHaveLength(1);
    await userEvent.click(screen.getByRole('button', { name: 'Leave' }));

    await waitFor(() => {
      expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    });
    expect(asking()).not.toBeInTheDocument();
    expect(router.state.location.search).toBe('');
  });

  it('registers a beforeunload warning only while a draft exists', async () => {
    server();
    const { editor } = await openDirty(false);
    const unload = () => {
      const event = new Event('beforeunload', { cancelable: true });
      window.dispatchEvent(event);
      return event.defaultPrevented;
    };
    expect(unload()).toBe(false);
    await userEvent.type(editor, ' draft');
    expect(unload()).toBe(true);
  });
});
