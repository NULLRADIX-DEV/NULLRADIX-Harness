import { act, render, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { board, boardServer, entry, ticket } from '../../test/boardServer';
import { problem } from '../../test/fakeApi';
import { AppProviders } from '../../app/providers';
import { createQueryClient } from '../../app/queryClient';
import { renderApp } from '../../test/renderApp';
import { chooseBoardId } from '../board/useBoardChoice';
import { useScheduleDelete } from './pendingDeletes';
import { pending } from './pendingStore';
import { ticketKeys, type TicketCard } from './queries';

const KEY = 'ARC-0001';
const SECOND = 'ARC-0002';
const TITLE = 'Show the board';
const BASE = `/api/v1/tickets/${KEY}`;

function server() {
  return boardServer({
    entries: [entry(ticket()), entry(ticket({ number: 2, title: 'Serve the API' }))],
  });
}

async function deleteFromPanel(key: string, version?: number) {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: new RegExp(key) }));
  const panel = within(await screen.findByRole('dialog', { name: `Ticket ${key}` }));
  await panel.findByRole('textbox', { name: 'Title' });
  if (version !== undefined) await panel.findByText(new RegExp(`Version ${String(version)}`));
  await userEvent.click(panel.getByRole('button', { name: 'Delete ticket' }));
  const confirm = within(panel.getByRole('alertdialog', { name: `Delete ${key}` }));
  await userEvent.click(confirm.getByRole('button', { name: 'Delete' }));
  await waitFor(() => {
    expect(screen.queryByRole('dialog', { name: `Ticket ${key}` })).not.toBeInTheDocument();
  });
}

function backlog() {
  return within(screen.getByRole('region', { name: 'Backlog' }));
}

function toastOf(message: string) {
  const node = screen.getByText(message).closest('.toast');
  if (!(node instanceof HTMLElement)) throw new Error(`no toast for ${message}`);
  return within(node);
}

function Scheduler() {
  const schedule = useScheduleDelete();
  return (
    <button
      type="button"
      onClick={() => {
        schedule([{ key: KEY, version: 1 }], `${KEY} deleted`);
      }}
    >
      Schedule
    </button>
  );
}

describe('scheduling a delete twice', () => {
  it('sends a ticket that is already pending only once', async () => {
    const { api } = server();
    render(
      <AppProviders queryClient={createQueryClient({ retry: false })}>
        <Scheduler />
      </AppProviders>,
    );
    await userEvent.click(screen.getByRole('button', { name: 'Schedule' }));
    await userEvent.click(screen.getByRole('button', { name: 'Schedule' }));

    expect(screen.getAllByText(`${KEY} deleted`)).toHaveLength(1);
    await userEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
    await waitFor(() => {
      expect(api.requests(`DELETE ${BASE}`)).toHaveLength(1);
    });
    await waitFor(() => {
      expect(pending.size).toBe(0);
    });
    expect(api.requests(`DELETE ${BASE}`)).toHaveLength(1);
  });
});

describe('a deferred ticket delete', () => {
  it('hides the card and sends nothing while the toast with Undo is open', async () => {
    const { api } = server();
    renderApp('/board');
    await deleteFromPanel(KEY);

    await waitFor(() => {
      expect(backlog().queryByText(TITLE)).not.toBeInTheDocument();
    });
    expect(backlog().getByText('Serve the API')).toBeInTheDocument();
    expect(toastOf(`${KEY} deleted`).getByRole('button', { name: 'Undo' })).toBeInTheDocument();
    expect(api.requests(`DELETE ${BASE}`)).toHaveLength(0);
  });

  it('brings the card back on Undo and never sends the delete', async () => {
    const { api } = server();
    renderApp('/board');
    await deleteFromPanel(KEY);
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));

    expect(await backlog().findByText(TITLE)).toBeInTheDocument();
    expect(screen.queryByText(`${KEY} deleted`)).not.toBeInTheDocument();
    expect(api.requests(`DELETE ${BASE}`)).toHaveLength(0);
    window.dispatchEvent(new Event('pagehide'));
    await new Promise((resolve) => setTimeout(resolve, 20));
    expect(api.requests(`DELETE ${BASE}`)).toHaveLength(0);
  });

  it('sends one delete with the version of the card when the toast is closed', async () => {
    const { api } = server();
    renderApp('/board');
    await deleteFromPanel(KEY);
    const cardsBefore = api.requests('GET /api/v1/cards').length;
    await userEvent.click(screen.getByRole('button', { name: 'Dismiss' }));

    await waitFor(() => {
      expect(api.requests('GET /api/v1/cards').length).toBeGreaterThan(cardsBefore);
    });
    const requests = api.requests(`DELETE ${BASE}`);
    expect(requests).toHaveLength(1);
    expect(new URL(requests[0]?.url ?? '').search).toBe('?version=1');
    expect(backlog().queryByText(TITLE)).not.toBeInTheDocument();
  });

  it('shows the card again and says why when the ticket changed meanwhile', async () => {
    const fake = server();
    renderApp('/board');
    await deleteFromPanel(KEY);
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    await userEvent.click(screen.getByRole('button', { name: 'Dismiss' }));

    expect(await screen.findByRole('alert')).toHaveTextContent(
      `${KEY} changed meanwhile and was not deleted.`,
    );
    expect(await backlog().findByText(TITLE)).toBeInTheDocument();
    expect(fake.entries.has(KEY)).toBe(true);

    await deleteFromPanel(KEY, 2);
    await userEvent.click(toastOf(`${KEY} deleted`).getByRole('button', { name: 'Dismiss' }));

    await waitFor(() => {
      expect(fake.api.requests(`DELETE ${BASE}`)).toHaveLength(2);
    });
    expect(new URL(fake.api.requests(`DELETE ${BASE}`)[1]?.url ?? '').search).toBe('?version=2');
    await waitFor(() => {
      expect(fake.entries.has(KEY)).toBe(false);
    });
  });

  it('names the reason of any other refusal and shows the card again', async () => {
    const fake = server();
    fake.api.set(`DELETE ${BASE}`, () =>
      problem(422, 'ticket-delete-refused', 'a run is still working on it'),
    );
    renderApp('/board');
    await deleteFromPanel(KEY);
    await userEvent.click(screen.getByRole('button', { name: 'Dismiss' }));

    expect(await screen.findByRole('alert')).toHaveTextContent(
      `${KEY} was not deleted: a run is still working on it`,
    );
    expect(await backlog().findByText(TITLE)).toBeInTheDocument();
  });

  it('counts a ticket that is already gone as deleted without a danger toast', async () => {
    const fake = server();
    fake.api.set(`DELETE ${BASE}`, () => {
      fake.entries.delete(KEY);
      return problem(404, 'ticket-not-found', 'ticket ARC-0001 does not exist');
    });
    renderApp('/board');
    await deleteFromPanel(KEY);
    const cardsBefore = fake.api.requests('GET /api/v1/cards').length;
    await userEvent.click(screen.getByRole('button', { name: 'Dismiss' }));

    await waitFor(() => {
      expect(fake.api.requests('GET /api/v1/cards').length).toBeGreaterThan(cardsBefore);
    });
    expect(fake.api.requests(`DELETE ${BASE}`)).toHaveLength(1);
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
    expect(backlog().queryByText(TITLE)).not.toBeInTheDocument();
  });

  it('sends the delete with keepalive when the page closes, and only once', async () => {
    const { api } = server();
    renderApp('/board');
    await deleteFromPanel(KEY);
    window.dispatchEvent(new Event('pagehide'));

    await waitFor(() => {
      expect(api.requests(`DELETE ${BASE}`)).toHaveLength(1);
    });
    expect(api.requests(`DELETE ${BASE}`)[0]?.keepalive).toBe(true);
    const cardsBefore = api.requests('GET /api/v1/cards').length;
    await userEvent.click(screen.getByRole('button', { name: 'Dismiss' }));
    await waitFor(() => {
      expect(api.requests('GET /api/v1/cards').length).toBeGreaterThan(cardsBefore);
    });
    expect(api.requests(`DELETE ${BASE}`)).toHaveLength(1);
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('sends only its own delete when one of two toasts is closed', async () => {
    const { api } = server();
    renderApp('/board');
    await deleteFromPanel(KEY);
    await deleteFromPanel(SECOND);
    await userEvent.click(toastOf(`${SECOND} deleted`).getByRole('button', { name: 'Dismiss' }));

    await waitFor(() => {
      expect(api.requests(`DELETE /api/v1/tickets/${SECOND}`)).toHaveLength(1);
    });
    expect(api.requests(`DELETE ${BASE}`)).toHaveLength(0);
    expect(backlog().queryByText(TITLE)).not.toBeInTheDocument();
    expect(toastOf(`${KEY} deleted`).getByRole('button', { name: 'Undo' })).toBeInTheDocument();
  });

  it('says the ticket was already deleted when Undo comes after the page closed', async () => {
    const { api } = server();
    renderApp('/board');
    await deleteFromPanel(KEY);
    window.dispatchEvent(new Event('pagehide'));
    await waitFor(() => {
      expect(api.requests(`DELETE ${BASE}`)).toHaveLength(1);
    });
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));

    expect(await screen.findByText(`${KEY} was already deleted`)).toBeInTheDocument();
    await waitFor(() => {
      expect(pending.size).toBe(0);
    });
    expect(backlog().queryByText(TITLE)).not.toBeInTheDocument();
    expect(backlog().getByText('Serve the API')).toBeInTheDocument();
  });

  it('keeps a deleted card out of a list that was off screen when the toast ended', async () => {
    const { api } = server();
    const { router, queryClient } = renderApp('/board');
    await deleteFromPanel(KEY);
    await act(() => router.navigate('/search'));
    await waitFor(() => {
      expect(screen.queryByRole('region', { name: 'Backlog' })).not.toBeInTheDocument();
    });
    await userEvent.click(toastOf(`${KEY} deleted`).getByRole('button', { name: 'Dismiss' }));

    await waitFor(() => {
      expect(api.requests(`DELETE ${BASE}`)).toHaveLength(1);
    });
    await waitFor(() => {
      expect(pending.size).toBe(0);
    });
    const lists = queryClient
      .getQueriesData<TicketCard[]>({ queryKey: ticketKeys.lists() })
      .flatMap(([, cards]) => (cards === undefined ? [] : [cards]));
    expect(lists).toHaveLength(1);
    expect(lists[0]?.map((card) => card.key)).toEqual([SECOND]);
  });

  it('opens no panel for a ticket waiting to be deleted, by history or by link', async () => {
    server();
    const { router } = renderApp('/board');
    await deleteFromPanel(KEY);
    expect(router.state.location.search).not.toContain('ticket=');

    await act(() => router.navigate(-1));
    expect(router.state.location.search).not.toContain('ticket=');
    await act(() => router.navigate(`/board?ticket=${KEY}`));

    expect(await backlog().findByText('Serve the API')).toBeInTheDocument();
    expect(screen.queryByRole('dialog', { name: `Ticket ${KEY}` })).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Undo' })).toBeInTheDocument();
  });

  it('puts the focus on Undo so the keyboard can take the delete back', async () => {
    const { api } = server();
    renderApp('/board');
    await deleteFromPanel(KEY);

    await waitFor(() => {
      expect(screen.getByRole('button', { name: 'Undo' })).toHaveFocus();
    });
    await userEvent.keyboard('{Enter}');

    expect(await backlog().findByText(TITLE)).toBeInTheDocument();
    expect(api.requests(`DELETE ${BASE}`)).toHaveLength(0);
  });

  it('brings the card back on Undo even when the delete that left with the page was refused', async () => {
    const fake = server();
    renderApp('/board');
    await deleteFromPanel(KEY);
    fake.bumpElsewhere(KEY, { description: 'Changed elsewhere' });
    window.dispatchEvent(new Event('pagehide'));
    await waitFor(() => {
      expect(fake.api.requests(`DELETE ${BASE}`)).toHaveLength(1);
    });
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));

    expect(await backlog().findByText(TITLE)).toBeInTheDocument();
    expect(screen.queryByText(`${KEY} was already deleted`)).not.toBeInTheDocument();
    expect(fake.entries.has(KEY)).toBe(true);
  });

  it('moves the focus to the card that comes back on Undo', async () => {
    server();
    renderApp('/board');
    await deleteFromPanel(KEY);
    await userEvent.click(screen.getByRole('button', { name: 'Undo' }));

    await backlog().findByText(TITLE);
    await waitFor(() => {
      expect(document.activeElement?.closest('[data-key]')).toHaveAttribute('data-key', KEY);
    });
  });

  it('closes the address of a waiting ticket when another board is chosen', async () => {
    const other = board({
      id: '0190a0b0-0000-7000-8000-0000000000b2',
      projectId: '0190a0b0-0000-7000-8000-000000000002',
      projectKey: 'OPS',
      name: 'Ops',
    });
    boardServer({ boards: [board(), other], entries: [entry(ticket())] });
    const { router } = renderApp('/board');
    await deleteFromPanel(KEY);
    await act(() => router.navigate(`/board?ticket=${KEY}`));
    expect(router.state.location.search).toContain('ticket=');
    act(() => {
      chooseBoardId('0190a0b0-0000-7000-8000-0000000000b2');
    });

    await waitFor(() => {
      expect(router.state.location.search).not.toContain('ticket=');
    });
  });
});
