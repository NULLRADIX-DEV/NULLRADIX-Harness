import { screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { problem } from '../../test/fakeApi';
import { renderApp } from '../../test/renderApp';

const KEY = 'ARC-0001';
const SECOND = 'ARC-0002';
const TITLE = 'Show the board';
const BASE = `/api/v1/tickets/${KEY}`;

function server() {
  return boardServer({
    entries: [entry(ticket()), entry(ticket({ number: 2, title: 'Serve the API' }))],
  });
}

async function deleteFromPanel(key: string) {
  const backlog = await screen.findByRole('region', { name: 'Backlog' });
  await userEvent.click(await within(backlog).findByRole('button', { name: new RegExp(key) }));
  const panel = within(await screen.findByRole('dialog', { name: `Ticket ${key}` }));
  await panel.findByRole('textbox', { name: 'Title' });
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
});
