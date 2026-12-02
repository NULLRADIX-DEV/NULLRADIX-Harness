import { act, screen, waitFor, within } from '@testing-library/react';
import { userEvent } from '@testing-library/user-event';
import { describe, expect, it } from 'vitest';
import { boardServer, entry, ticket } from '../../test/boardServer';
import { renderApp } from '../../test/renderApp';

function server() {
  return boardServer({
    entries: [
      entry(ticket({ number: 1, title: 'Fix login', labels: ['auth'], priority: 'urgent' })),
      entry(ticket({ number: 2, title: 'Write docs', labels: ['docs'], assignee: 'Ana' })),
      entry(ticket({ number: 3, title: 'Login page', labels: ['ui'] })),
    ],
  });
}

describe('board filter', () => {
  it('narrows the cards, shows the counts and clears', async () => {
    server();
    const user = userEvent.setup();
    const { router } = renderApp('/board');
    const backlog = await screen.findByRole('region', { name: 'Backlog' });
    expect(await within(backlog).findByText('Fix login')).toBeInTheDocument();
    expect(within(backlog).getByText('3')).toBeInTheDocument();

    await user.type(screen.getByRole('searchbox', { name: 'Filter tickets' }), 'login');
    await waitFor(() => {
      expect(within(backlog).queryByText('Write docs')).not.toBeInTheDocument();
    });
    expect(within(backlog).getByText('2 of 3')).toBeInTheDocument();
    expect(router.state.location.search).toContain('q=login');

    await user.click(screen.getByRole('button', { name: 'Clear' }));
    expect(await within(backlog).findByText('Write docs')).toBeInTheDocument();
    expect(router.state.location.search).toBe('');
  });

  it('starts from the address, keeps it with an open ticket and removes chips', async () => {
    server();
    const user = userEvent.setup();
    const { router } = renderApp('/board?label=docs&priority=normal');
    const backlog = await screen.findByRole('region', { name: 'Backlog' });
    expect(await within(backlog).findByText('Write docs')).toBeInTheDocument();
    expect(within(backlog).queryByText('Fix login')).not.toBeInTheDocument();
    expect(within(backlog).getByText('1 of 3')).toBeInTheDocument();

    await user.click(within(backlog).getByText('Write docs'));
    await waitFor(() => {
      expect(router.state.location.search).toContain('ticket=ARC-0002');
    });
    expect(router.state.location.search).toContain('label=docs');

    await act(async () => {
      await router.navigate('/board?label=docs&priority=normal');
    });
    await user.click(screen.getByRole('button', { name: 'Remove Label: docs' }));
    expect(router.state.location.search).toBe('?priority=normal');
  });

  it('picks values in a multi filter', async () => {
    server();
    const user = userEvent.setup();
    const { router } = renderApp('/board');
    await screen.findByText('Fix login');
    await user.click(screen.getByRole('button', { name: 'Label' }));
    await user.click(screen.getByRole('checkbox', { name: 'auth' }));
    await user.click(screen.getByRole('checkbox', { name: 'ui' }));
    expect(router.state.location.search).toBe('?label=auth&label=ui');
    const backlog = screen.getByRole('region', { name: 'Backlog' });
    expect(within(backlog).queryByText('Write docs')).not.toBeInTheDocument();
    expect(within(backlog).getByText('2 of 3')).toBeInTheDocument();
  });

  it('says so when nothing matches and offers to clear', async () => {
    server();
    const user = userEvent.setup();
    renderApp('/board?q=zzz');
    expect(await screen.findByText('No tickets match these filters')).toBeInTheDocument();
    await user.click(screen.getByRole('button', { name: 'Clear filters' }));
    expect(await screen.findByText('Fix login')).toBeInTheDocument();
  });

  it('focuses the box on F', async () => {
    server();
    const user = userEvent.setup();
    renderApp('/board');
    await screen.findByText('Fix login');
    await user.keyboard('f');
    expect(screen.getByRole('searchbox', { name: 'Filter tickets' })).toHaveFocus();
  });

  it('copies the ticket key from the panel and says so', async () => {
    server();
    const user = userEvent.setup();
    renderApp('/board?ticket=ARC-0002');
    await screen.findByRole('combobox', { name: 'Status' });
    await user.click(screen.getByRole('button', { name: 'Copy ID' }));
    expect(await screen.findByText('ARC-0002 copied')).toBeInTheDocument();
    expect(await navigator.clipboard.readText()).toBe('ARC-0002');
  });
});
